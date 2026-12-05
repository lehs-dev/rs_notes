// SPDX-License-Identifier: GPL-3.0-or-later
//! Worker composition and typed command routing. The UI never receives
//! storage handles, SQLite connections, or raw authorization evidence.

use super::tokens::Tokens;
use crate::{
    api::*,
    ports::storage::{ExportAuthorization, LibraryScan},
    search::fts::FtsIndex,
    services::{destructive::RetentionClock, lifecycle::Lifecycle},
    storage::{
        filesystem::FilesystemStorage,
        index_cache::FsIndexCache,
        paths::{XdgPaths, ensure_private_root},
    },
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

pub(super) fn error(code: ErrorCode) -> CoreError {
    CoreError {
        code,
        effect: Effect::NoChange,
        context: Default::default(),
        recovery: RecoveryHint::RetryAfterCheck,
    }
}

pub(super) struct Worker {
    lifecycle: Lifecycle,
    tokens: Tokens,
    epoch: LibraryEpoch,
    active: bool,
    clock: RetentionClock,
    started: Instant,
    next_cleanup: Instant,
}

const CLEANUP_INTERVAL: Duration = Duration::from_secs(3600);

impl Worker {
    pub(super) fn compose(paths: XdgPaths) -> Result<Self, CoreError> {
        let config = ensure_private_root(&paths.config)?;
        let state = ensure_private_root(&paths.state)?;
        let cache = ensure_private_root(&paths.cache)?;
        let _data = ensure_private_root(&paths.data)?;
        let index = FsIndexCache::new(cache, &paths.cache)?;
        let storage = FilesystemStorage::new(config, &state, paths, [])?;
        Ok(Self::new(Lifecycle::new(
            Box::new(storage),
            Box::new(FtsIndex::with_cache(Box::new(index))),
        )))
    }

    fn new(lifecycle: Lifecycle) -> Self {
        let started = Instant::now();
        Self {
            lifecycle,
            tokens: Tokens::default(),
            epoch: LibraryEpoch::default(),
            active: false,
            clock: RetentionClock::default(),
            started,
            next_cleanup: started,
        }
    }

    pub(super) fn epoch(&self) -> Option<LibraryEpoch> {
        self.active.then_some(self.epoch)
    }
    pub(super) fn generation(&self) -> CatalogGeneration {
        self.lifecycle.generation()
    }
    pub(super) fn status(&self) -> IndexStatus {
        self.lifecycle.index_status()
    }

    fn capabilities() -> CapabilitySet {
        use Capability::*;
        CapabilitySet::from_implemented([
            GetSettings,
            GetCapabilities,
            InspectExportDestination,
            PatchSettings,
            OpenLibrary,
            GetCatalog,
            ListNotes,
            GetNote,
            CreateNote,
            SaveBody,
            SetPinned,
            MoveNote,
            CreateFolder,
            RenameFolder,
            MoveFolder,
            PlanDestructive,
            ExecuteDestructive,
            ListTrash,
            RestoreNote,
            CleanupExpired,
            Search,
            RebuildIndex,
            ImportMarkdown,
            ExportMarkdown,
            ExportDraft,
            SaveRecoveryDraft,
            ListRecoveryDrafts,
            GetRecoveryDraft,
            DiscardRecoveryDraft,
            Shutdown,
        ])
    }

    fn authorization(
        &mut self,
        policy: ExportPolicy,
        now: Instant,
    ) -> Result<ExportAuthorization, CoreError> {
        match policy {
            ExportPolicy::NoReplace => Ok(ExportAuthorization::NoReplace),
            ExportPolicy::ConfirmedOverwrite(token) => self.tokens.consume_destination(token, now),
        }
    }

    fn sample(&mut self, now: Instant, wall: Timestamp) -> bool {
        self.clock
            .observe(wall, now.saturating_duration_since(self.started))
    }

    pub(super) fn maintenance_delay(&self) -> Duration {
        if !self.active {
            CLEANUP_INTERVAL
        } else {
            self.next_cleanup.saturating_duration_since(Instant::now())
        }
    }

    pub(super) fn maintenance(
        &mut self,
    ) -> Option<Result<MutationReceipt<OperationReport>, CoreError>> {
        let now = Instant::now();
        let wall = Timestamp::now();
        let trusted = self.sample(now, wall);
        if !self.active || now < self.next_cleanup {
            return None;
        }
        self.next_cleanup = now + CLEANUP_INTERVAL;
        Some(self.lifecycle.cleanup_expired(wall, trusted))
    }

    fn opened(&mut self, scan: LibraryScan, root: PathBuf, generation: CatalogGeneration) -> Reply {
        let active_total = scan
            .notes
            .iter()
            .filter(|n| n.location.folder_id().is_some())
            .count() as u64;
        let trash_total = scan
            .notes
            .iter()
            .filter(|n| n.location == NoteLocation::Trash)
            .count() as u64;
        let info = LibraryInfo {
            id: scan.id,
            default_folder_id: scan.default_folder_id,
            display_root: root,
            epoch: self.epoch,
            access: scan.access,
            catalog_generation: generation,
            index_status: self.status(),
            issues: scan.issues.clone(),
        };
        Reply::LibraryOpened(
            info,
            CatalogSnapshot {
                generation,
                folders: scan.folders,
                active_total,
                trash_total,
                issues: scan.issues,
            },
        )
    }

    pub(super) fn dispatch(
        &mut self,
        scope: RequestScope,
        command: Command,
    ) -> Result<Reply, CoreError> {
        if command.is_app_scoped() != matches!(scope, RequestScope::App) {
            return Err(error(ErrorCode::InvalidInput));
        }
        if let RequestScope::Library(epoch) = scope
            && self.epoch() != Some(epoch)
        {
            return Err(error(ErrorCode::StaleEpoch));
        }
        let now = Instant::now();
        let wall = Timestamp::now();
        let trusted = self.sample(now, wall);
        match command {
            Command::GetSettings => self.lifecycle.settings().map(Reply::Settings),
            Command::GetCapabilities => Ok(Reply::Capabilities(Self::capabilities())),
            Command::InspectExportDestination { path } => {
                let observation = self.lifecycle.inspect_export(&path)?;
                self.tokens
                    .destination(observation, Instant::now())
                    .map(Reply::ExportDestination)
            }
            Command::PatchSettings(patch) => {
                self.lifecycle.patch_settings(patch).map(Reply::Settings)
            }
            Command::OpenLibrary { path, mode } => {
                let next = self.epoch.checked_next()?;
                let receipt = self.lifecycle.open(&path, mode, wall)?;
                self.epoch = next;
                self.active = true;
                self.tokens.invalidate();
                self.next_cleanup = now;
                Ok(self.opened(receipt.value, path, receipt.catalog_generation))
            }
            Command::GetCatalog => self.lifecycle.catalog().map(Reply::Catalog),
            Command::ListNotes { scope, sort } => {
                self.lifecycle.list(scope, sort).map(Reply::Notes)
            }
            Command::GetNote { id, location } => {
                self.lifecycle.read_note(id, location).map(Reply::Note)
            }
            Command::CreateNote {
                folder,
                initial_body,
            } => self
                .lifecycle
                .create_note(folder, &initial_body, wall)
                .map(Reply::NoteChanged),
            Command::SaveBody(request) => self
                .lifecycle
                .save_body(request, wall)
                .map(Reply::BodySaved),
            Command::SetPinned {
                id,
                expected,
                pinned,
            } => self
                .lifecycle
                .pin(id, &expected, pinned)
                .map(Reply::NoteChanged),
            Command::MoveNote {
                id,
                expected,
                destination,
            } => self
                .lifecycle
                .move_note(id, &expected, destination)
                .map(Reply::NoteChanged),
            Command::CreateFolder { parent, name } => self
                .lifecycle
                .create_folder(parent, &name, wall)
                .map(Reply::FolderChanged),
            Command::RenameFolder { id, expected, name } => self
                .lifecycle
                .rename_folder(id, &expected, &name)
                .map(Reply::FolderChanged),
            Command::MoveFolder {
                id,
                expected,
                parent,
            } => self
                .lifecycle
                .move_folder(id, &expected, parent)
                .map(Reply::FolderChanged),
            Command::PlanDestructive(intent) => {
                let plan = self.lifecycle.plan_destructive(intent)?;
                self.tokens
                    .plan(self.epoch, plan, Instant::now(), Timestamp::now())
                    .map(Reply::DestructivePlan)
            }
            Command::ExecuteDestructive { token } => {
                let plan = self.tokens.consume_plan(token, self.epoch, now)?;
                self.lifecycle
                    .execute_destructive(&plan, wall)
                    .map(Reply::Operation)
            }
            Command::ListTrash => {
                let (generation, entries) = self.lifecycle.list_trash()?;
                Ok(Reply::Trash {
                    generation,
                    entries,
                })
            }
            Command::RestoreNote { id, expected } => self
                .lifecycle
                .restore_note(id, &expected)
                .map(Reply::Restored),
            Command::CleanupExpired => self
                .lifecycle
                .cleanup_expired(wall, trusted)
                .map(Reply::Operation),
            Command::Search(query) => self.lifecycle.search(&query).map(Reply::SearchResults),
            Command::RebuildIndex => {
                let status = self.lifecycle.rebuild_index()?;
                let catalog = self.lifecycle.catalog()?;
                Ok(Reply::IndexRebuilt {
                    generation: catalog.generation,
                    status,
                    issues: catalog.issues,
                })
            }
            Command::ImportMarkdown {
                sources,
                folder,
                preserve_tags,
            } => self
                .lifecycle
                .import(sources, folder, preserve_tags, wall)
                .map(Reply::Imported),
            Command::ExportMarkdown {
                id,
                expected,
                destination,
                include_metadata,
                overwrite,
            } => {
                let authorization = self.authorization(overwrite, now)?;
                self.lifecycle
                    .export_note(
                        id,
                        &expected,
                        &destination,
                        include_metadata,
                        &authorization,
                    )
                    .map(Reply::Exported)
            }
            Command::ExportDraft {
                source,
                destination,
                overwrite,
            } => {
                let authorization = self.authorization(overwrite, now)?;
                self.lifecycle
                    .export_draft(&source, &destination, &authorization)
                    .map(Reply::Exported)
            }
            Command::SaveRecoveryDraft { draft, recovery_id } => {
                let saved = self.lifecycle.save_recovery(&draft, recovery_id)?;
                Ok(Reply::RecoverySaved {
                    key: saved.key,
                    version: saved.version,
                    generation: saved.generation,
                })
            }
            Command::ListRecoveryDrafts => {
                let (entries, issues) = self.lifecycle.list_recovery()?;
                Ok(Reply::RecoverySummaries { entries, issues })
            }
            Command::GetRecoveryDraft { key, expected } => self
                .lifecycle
                .read_recovery(key, &expected)
                .map(Reply::RecoveryDraft),
            Command::DiscardRecoveryDraft {
                key,
                expected,
                expected_generation,
            } => {
                self.lifecycle
                    .discard_recovery(key, &expected, expected_generation)?;
                Ok(Reply::RecoveryDiscarded)
            }
            Command::Shutdown => Err(error(ErrorCode::InternalInvariant)),
        }
    }

    /// Consumes worker; all owned index/storage/locks are dropped before
    /// the caller can construct a Stopped completion.
    pub(super) fn shutdown(mut self) -> Result<(), CoreError> {
        self.tokens.invalidate();
        self.lifecycle.settle_shutdown(self.active)?;
        Ok(())
    }
}
