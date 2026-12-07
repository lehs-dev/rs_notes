// SPDX-License-Identifier: GPL-3.0-or-later
//! Synchronous lifecycle coordinator; runtime owns epoch/admission and
//! composes the two private ports. A durable storage receipt is never
//! rolled back or turned into a failed save by derived-index errors.

use super::{
    destructive::{self, PlannedAction},
    recovery::{self, RecoveryStreams},
};
use crate::{
    api::{
        AffectedIdentity, AffectedVersion, AppSettings, CatalogGeneration, CatalogSnapshot,
        CoreError, CoreWarning, DestructiveIntent, DraftGeneration, DraftSnapshot, Effect,
        ErrorCode, ExportDraftSource, ExportReceipt, FolderId, FolderInfo, FolderName,
        FolderVersion, ImportItem, ImportReport, IndexStatus, LibraryIssue, ListScope,
        MutationReceipt, NoteId, NoteList, NoteLocation, NoteLocationKind, NoteSummary,
        NoteVersion, OpenMode, OperationId, OperationReport, OperationState, RecoveryDraft,
        RecoveryHint, RecoveryId, RecoveryKey, RecoverySummary, RecoveryVersion, RestoreReceipt,
        SaveBodyReceipt, SaveBodyRequest, SearchQuery, SearchResults, SettingsPatch, SortDirection,
        SortField, SortSpec, Timestamp, TrashInfo, VersionedNote, WarningCode, validate_body,
    },
    markdown::{self, DerivedText},
    ports::{
        search::{IndexBinding, IndexChange, SearchIndexPort},
        storage::{BatchAction, ExportAuthorization, ExportObservation, LibraryScan, StoragePort},
    },
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

fn error(code: ErrorCode) -> CoreError {
    CoreError {
        code,
        effect: Effect::NoChange,
        context: Default::default(),
        recovery: RecoveryHint::RetryAfterCheck,
    }
}

fn index_warning() -> CoreWarning {
    CoreWarning {
        code: WarningCode::IndexDegraded,
        context: Default::default(),
    }
}

fn derived(body: &str) -> Result<Option<DerivedText>, CoreError> {
    markdown::derive_text(body).map_err(|_| error(ErrorCode::InvalidInput))
}

fn summary_issue(id: NoteId) -> LibraryIssue {
    LibraryIssue {
        code: ErrorCode::UnsupportedEdit,
        context: crate::api::ErrorContext {
            affected: vec![AffectedIdentity::Note(id)],
            ..Default::default()
        },
    }
}

#[derive(Clone)]
struct DisplayText {
    title: Option<String>,
    preview: String,
}

fn summary(note: &VersionedNote, text: Option<&DisplayText>) -> Result<NoteSummary, CoreError> {
    let folder_id = note
        .note
        .location
        .folder_id()
        .ok_or_else(|| error(ErrorCode::WrongLocation))?;
    Ok(NoteSummary {
        id: note.note.id,
        folder_id,
        title: text.and_then(|text| text.title.clone()),
        preview: text.map_or_else(String::new, |text| text.preview.clone()),
        created_at: note.note.created_at,
        updated_at: note.note.updated_at,
        pinned: note.note.pinned,
        tags: note.note.tags.clone(),
        version: note.version.clone(),
    })
}

fn binding(scan: &LibraryScan) -> IndexBinding {
    IndexBinding {
        library: scan.id,
        root_fingerprint: scan.root_fingerprint,
    }
}

fn same_scan(left: &LibraryScan, right: &LibraryScan) -> bool {
    binding(left) == binding(right)
        && left.access == right.access
        && left.default_folder_id == right.default_folder_id
        && left.issues.is_empty() == right.issues.is_empty()
        && left.folders.len() == right.folders.len()
        && left.notes.len() == right.notes.len()
        && left
            .folders
            .iter()
            .zip(&right.folders)
            .all(|(a, b)| a.id == b.id && a.version == b.version)
        && left
            .notes
            .iter()
            .zip(&right.notes)
            .all(|(a, b)| a.id == b.id && a.version == b.version)
}

struct View {
    scan: LibraryScan,
    notes: BTreeMap<NoteId, VersionedNote>,
    summaries: BTreeMap<NoteId, Option<DisplayText>>,
}

fn capture(storage: &mut dyn StoragePort, previous: Option<&View>) -> Result<View, CoreError> {
    let before = storage.scan()?;
    let mut notes = BTreeMap::new();
    for note in storage.committed_notes()? {
        if note.note.location.folder_id().is_none() || notes.insert(note.note.id, note).is_some() {
            return Err(error(ErrorCode::InternalInvariant));
        }
    }
    let after = storage.scan()?;
    if !same_scan(&before, &after) {
        return Err(error(ErrorCode::RevisionConflict));
    }
    let mut count = 0;
    for header in &after.notes {
        if header.location.folder_id().is_some() {
            count += 1;
            if !notes
                .get(&header.id)
                .is_some_and(|note| note.version == header.version)
            {
                return Err(error(ErrorCode::RevisionConflict));
            }
        }
    }
    if count != notes.len() {
        return Err(error(ErrorCode::RevisionConflict));
    }
    let mut summaries = BTreeMap::new();
    for (id, note) in &notes {
        // Keep only display metadata, not another full visible-body copy.
        // Revision-bound reuse avoids reparsing every unaffected document
        // when one note is saved or the catalog is refreshed.
        let text = if let Some(previous) = previous
            && previous
                .notes
                .get(id)
                .is_some_and(|old| old.version == note.version)
        {
            previous
                .summaries
                .get(id)
                .ok_or_else(|| error(ErrorCode::InternalInvariant))?
                .clone()
        } else {
            derived(&note.note.body)?.map(|text| DisplayText {
                title: text.title,
                preview: text.preview,
            })
        };
        summaries.insert(*id, text);
    }
    Ok(View {
        scan: after,
        notes,
        summaries,
    })
}

pub(crate) struct Lifecycle {
    storage: Box<dyn StoragePort>,
    index: Box<dyn SearchIndexPort>,
    view: Option<View>,
    generation: CatalogGeneration,
    index_ok: bool,
    recovery_streams: RecoveryStreams,
    // Trash bodies are loaded lazily by ListTrash. Retain only observed
    // summary failures, bound to the exact version; they never affect
    // storage access or authorize a destructive operation.
    unavailable_trash_summaries: BTreeMap<NoteId, NoteVersion>,
}

impl Lifecycle {
    pub(crate) fn new(storage: Box<dyn StoragePort>, index: Box<dyn SearchIndexPort>) -> Self {
        Self {
            storage,
            index,
            view: None,
            generation: CatalogGeneration::default(),
            index_ok: false,
            recovery_streams: RecoveryStreams::default(),
            unavailable_trash_summaries: BTreeMap::new(),
        }
    }

    pub(crate) fn generation(&self) -> CatalogGeneration {
        self.generation
    }

    pub(crate) fn index_status(&self) -> IndexStatus {
        if self.index_ok {
            self.index.status(self.generation)
        } else {
            IndexStatus::Unavailable
        }
    }

    pub(crate) fn open(
        &mut self,
        path: &Path,
        mode: OpenMode,
        now: Timestamp,
    ) -> Result<MutationReceipt<LibraryScan>, CoreError> {
        let next = self.generation.checked_next()?;
        let mut scan = self.storage.open(path, mode, now)?;
        // From this point storage has switched. Never serve old-root
        // snapshots even if a scan or derived-index activation fails.
        self.view = None;
        self.index_ok = false;
        self.generation = next;
        self.unavailable_trash_summaries.clear();
        if let Ok(view) = capture(self.storage.as_mut(), None)
            && binding(&view.scan) == binding(&scan)
        {
            let snapshots = view.notes.values().cloned().collect::<Vec<_>>();
            self.index_ok = self
                .index
                .activate(binding(&view.scan), next, &snapshots)
                .is_ok();
            scan = view.scan.clone();
            scan.issues = self.catalog_issues(&view);
            self.view = Some(view);
        }
        Ok(MutationReceipt {
            value: scan,
            catalog_generation: next,
            warnings: if self.index_ok {
                Vec::new()
            } else {
                vec![index_warning()]
            },
        })
    }

    // Refresh from authority before any read/mutation. Do not assume an
    // old catalog or an index generation is proof of current file identity.
    fn refresh(&mut self) -> Result<(), CoreError> {
        let next_view = match capture(self.storage.as_mut(), self.view.as_ref()) {
            Ok(view) => view,
            Err(failure) => {
                self.view = None;
                self.index_ok = false;
                return Err(failure);
            }
        };
        if self
            .view
            .as_ref()
            .is_some_and(|view| same_scan(&view.scan, &next_view.scan))
        {
            self.view = Some(next_view);
            return Ok(());
        }
        let next = self.generation.checked_next()?;
        self.publish_view(next_view, next);
        Ok(())
    }

    fn publish_view(&mut self, view: View, next: CatalogGeneration) {
        self.unavailable_trash_summaries.retain(|id, version| {
            view.scan.notes.iter().any(|note| {
                note.id == *id && note.location == NoteLocation::Trash && note.version == *version
            })
        });
        let previous = self.generation;
        let root = binding(&view.scan);
        let result = match self.view.as_ref() {
            Some(old) if self.index_ok && binding(&old.scan) == root => {
                let mut changes = Vec::new();
                for id in old.notes.keys() {
                    if !view.notes.contains_key(id) {
                        changes.push(IndexChange::Remove(*id));
                    }
                }
                for (id, note) in &view.notes {
                    if old
                        .notes
                        .get(id)
                        .is_none_or(|old| old.version != note.version)
                    {
                        changes.push(IndexChange::Upsert(note));
                    }
                }
                self.index.apply(previous, next, &changes)
            }
            _ => {
                let notes = view.notes.values().cloned().collect::<Vec<_>>();
                self.index.activate(root, next, &notes)
            }
        };
        self.generation = next;
        self.index_ok = result.is_ok();
        self.view = Some(view);
    }

    fn prepare_mutation(&mut self) -> Result<CatalogGeneration, CoreError> {
        self.refresh()?;
        self.generation.checked_next().map_err(Into::into)
    }

    fn mutation_result<T>(&mut self, result: Result<T, CoreError>) -> Result<T, CoreError> {
        if let Err(failure) = &result
            && (failure.effect != Effect::NoChange
                || matches!(
                    failure.code,
                    ErrorCode::RevisionConflict | ErrorCode::RecoveryRequired
                ))
        {
            // A possibly committed mutation or stale expected token
            // invalidates cached reads until authority is reconciled.
            self.view = None;
            self.index_ok = false;
        }
        result
    }

    fn finish<T>(
        &mut self,
        value: T,
        next: CatalogGeneration,
        changed: bool,
    ) -> MutationReceipt<T> {
        // Storage has already acknowledged durability. Refresh errors
        // invalidate the view/index, but the durable receipt survives.
        match capture(self.storage.as_mut(), self.view.as_ref()) {
            Ok(view)
                if changed
                    || self
                        .view
                        .as_ref()
                        .is_none_or(|old| !same_scan(&old.scan, &view.scan)) =>
            {
                self.publish_view(view, next);
            }
            Ok(view) => self.view = Some(view),
            Err(_) => {
                self.view = None;
                self.index_ok = false;
                self.generation = next;
            }
        }
        MutationReceipt {
            value,
            catalog_generation: self.generation,
            warnings: if self.index_ok {
                Vec::new()
            } else {
                vec![index_warning()]
            },
        }
    }

    fn view(&self) -> Result<&View, CoreError> {
        self.view.as_ref().ok_or_else(|| error(ErrorCode::NotFound))
    }

    fn catalog_issues(&self, view: &View) -> Vec<LibraryIssue> {
        let mut issues = view.scan.issues.clone();
        issues.extend(
            view.summaries
                .iter()
                .filter(|(_, text)| text.is_none())
                .map(|(id, _)| summary_issue(*id)),
        );
        issues.extend(
            view.scan
                .notes
                .iter()
                .filter(|note| {
                    note.location == NoteLocation::Trash
                        && self.unavailable_trash_summaries.get(&note.id) == Some(&note.version)
                })
                .map(|note| summary_issue(note.id)),
        );
        issues
    }

    pub(crate) fn catalog(&mut self) -> Result<CatalogSnapshot, CoreError> {
        self.refresh()?;
        let view = self.view()?;
        let active_total =
            u64::try_from(view.notes.len()).map_err(|_| error(ErrorCode::InternalInvariant))?;
        let trash_total = u64::try_from(
            view.scan
                .notes
                .iter()
                .filter(|note| note.location == NoteLocation::Trash)
                .count(),
        )
        .map_err(|_| error(ErrorCode::InternalInvariant))?;
        Ok(CatalogSnapshot {
            generation: self.generation,
            folders: view.scan.folders.clone(),
            active_total,
            trash_total,
            issues: self.catalog_issues(view),
        })
    }

    pub(crate) fn list(&mut self, scope: ListScope, sort: SortSpec) -> Result<NoteList, CoreError> {
        self.refresh()?;
        let view = self.view()?;
        if let ListScope::Folder(id) = scope
            && !view.scan.folders.iter().any(|folder| folder.id == id)
        {
            return Err(error(ErrorCode::NotFound));
        }
        let mut rows = Vec::new();
        for note in view.notes.values() {
            if matches!(scope, ListScope::Folder(id) if note.note.folder_id != Some(id)) {
                continue;
            }
            // Missing derived text is an explicit catalog issue, not an
            // empty body or a reason to hide the note and its siblings.
            let text = view
                .summaries
                .get(&note.note.id)
                .ok_or_else(|| error(ErrorCode::InternalInvariant))?
                .as_ref();
            rows.push(summary(note, text)?);
        }
        rows.sort_by(|a, b| {
            let ordering = match sort.field {
                SortField::CreatedAt => a.created_at.cmp(&b.created_at),
                SortField::UpdatedAt => a.updated_at.cmp(&b.updated_at),
                SortField::Title => a
                    .title
                    .as_ref()
                    .map(|text| caseless::default_case_fold_str(text))
                    .cmp(
                        &b.title
                            .as_ref()
                            .map(|text| caseless::default_case_fold_str(text)),
                    ),
            };
            let ordering = match sort.direction {
                SortDirection::Asc => ordering,
                SortDirection::Desc => ordering.reverse(),
            };
            b.pinned.cmp(&a.pinned).then(ordering).then(a.id.cmp(&b.id))
        });
        Ok(NoteList {
            generation: self.generation,
            rows,
        })
    }

    pub(crate) fn read_note(
        &mut self,
        id: NoteId,
        location: NoteLocationKind,
    ) -> Result<VersionedNote, CoreError> {
        let note = self.storage.read_note(id, None)?;
        if !matches!(
            (location, note.note.location),
            (NoteLocationKind::Active, NoteLocation::Active(_))
                | (NoteLocationKind::Trash, NoteLocation::Trash)
        ) {
            return Err(error(ErrorCode::WrongLocation));
        }
        Ok(note)
    }

    pub(crate) fn create_note(
        &mut self,
        folder: FolderId,
        body: &str,
        now: Timestamp,
    ) -> Result<MutationReceipt<VersionedNote>, CoreError> {
        validate_body(body)?;
        let next = self.prepare_mutation()?;
        let outcome = self
            .storage
            .create_note(folder, NoteId::generate()?, body, now);
        let note = self.mutation_result(outcome)?;
        Ok(self.finish(note, next, true))
    }

    pub(crate) fn save_body(
        &mut self,
        request: SaveBodyRequest,
        now: Timestamp,
    ) -> Result<MutationReceipt<SaveBodyReceipt>, CoreError> {
        // Source storage is independent of rich-parser resource limits.
        // A missing derived summary is explicitly marked in the receipt.
        validate_body(&request.body)?;
        let text = derived(&request.body)?;
        let folder_id = request
            .expected
            .location()
            .folder_id()
            .ok_or_else(|| error(ErrorCode::WrongLocation))?;
        let next = self.prepare_mutation()?;
        let root = binding(&self.view()?.scan);
        self.recovery_streams.validate_save(root, &request)?;
        let outcome = self
            .storage
            .write_body(request.id, &request.expected, &request.body, now);
        let note = self.mutation_result(outcome)?;
        let changed = request.expected != note.version;
        let summary_unavailable = text.is_none();
        // The approved receipt has a mandatory summary. On parser failure
        // its metadata/version are real, but title/preview are absent;
        // RecoverableIssue identifies the affected note. Never use this
        // placeholder as a successful parser output or search result.
        let (title, preview) = text
            .map(|text| (text.title, text.preview))
            .unwrap_or_default();
        let receipt = SaveBodyReceipt {
            id: request.id,
            session_id: request.session_id,
            generation: request.generation,
            recovery_id: request.recovery_id,
            version: note.version.clone(),
            updated_at: note.note.updated_at,
            summary: NoteSummary {
                id: note.note.id,
                folder_id,
                title,
                preview,
                created_at: note.note.created_at,
                updated_at: note.note.updated_at,
                pinned: note.note.pinned,
                tags: note.note.tags,
                version: note.version,
            },
            changed,
        };
        // Acknowledge only after storage confirms durability, including
        // durable no-op. Cleanup uses exact observed record version/origin.
        let cleanup = self
            .recovery_streams
            .acknowledge(self.storage.as_ref(), root, &request);
        let mut result = self.finish(receipt, next, changed);
        if cleanup.is_err() {
            result.warnings.push(CoreWarning {
                code: WarningCode::RecoverySnapshotFailed,
                context: crate::api::ErrorContext {
                    affected: vec![AffectedIdentity::Note(request.id)],
                    ..Default::default()
                },
            });
        }
        if summary_unavailable {
            result.warnings.push(CoreWarning {
                code: WarningCode::RecoverableIssue,
                context: crate::api::ErrorContext {
                    affected: vec![AffectedIdentity::Note(request.id)],
                    ..Default::default()
                },
            });
        }
        Ok(result)
    }

    pub(crate) fn pin(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        pinned: bool,
    ) -> Result<MutationReceipt<VersionedNote>, CoreError> {
        let next = self.prepare_mutation()?;
        let outcome = self.storage.set_pinned(id, expected, pinned);
        let note = self.mutation_result(outcome)?;
        let changed = note.version != *expected;
        Ok(self.finish(note, next, changed))
    }

    pub(crate) fn move_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        folder: FolderId,
    ) -> Result<MutationReceipt<VersionedNote>, CoreError> {
        let next = self.prepare_mutation()?;
        let outcome = self.storage.move_note(id, expected, folder);
        let note = self.mutation_result(outcome)?;
        let changed = note.version != *expected;
        Ok(self.finish(note, next, changed))
    }

    pub(crate) fn create_folder(
        &mut self,
        parent: Option<FolderId>,
        name: &str,
        now: Timestamp,
    ) -> Result<MutationReceipt<FolderInfo>, CoreError> {
        let name = FolderName::new(name)?;
        let next = self.prepare_mutation()?;
        let outcome = self
            .storage
            .create_folder(parent, FolderId::generate()?, name, now);
        let folder = self.mutation_result(outcome)?;
        Ok(self.finish(folder, next, true))
    }

    pub(crate) fn rename_folder(
        &mut self,
        id: FolderId,
        expected: &FolderVersion,
        name: &str,
    ) -> Result<MutationReceipt<FolderInfo>, CoreError> {
        let name = FolderName::new(name)?;
        let next = self.prepare_mutation()?;
        let outcome = self.storage.rename_folder(id, expected, name);
        let folder = self.mutation_result(outcome)?;
        let changed = folder.version != *expected;
        Ok(self.finish(folder, next, changed))
    }

    pub(crate) fn move_folder(
        &mut self,
        id: FolderId,
        expected: &FolderVersion,
        parent: Option<FolderId>,
    ) -> Result<MutationReceipt<FolderInfo>, CoreError> {
        let next = self.prepare_mutation()?;
        let outcome = self.storage.move_folder(id, expected, parent);
        let folder = self.mutation_result(outcome)?;
        let changed = folder.version != *expected;
        Ok(self.finish(folder, next, changed))
    }

    pub(crate) fn settings(&self) -> Result<AppSettings, CoreError> {
        self.storage.read_settings()
    }

    pub(crate) fn patch_settings(
        &mut self,
        patch: SettingsPatch,
    ) -> Result<AppSettings, CoreError> {
        let mut settings = self.storage.read_settings()?;
        if let Some(theme) = patch.theme {
            settings.theme = theme;
        }
        if let Some(locale) = patch.locale {
            settings.locale = locale;
        }
        if let Some(mode) = patch.editor_mode {
            settings.editor_mode = mode;
        }
        if let Some(enabled) = patch.shell_search_enabled {
            settings.shell_search_enabled = enabled;
        }
        self.storage.write_settings(&settings)?;
        Ok(settings)
    }

    pub(crate) fn search(&mut self, query: &SearchQuery) -> Result<SearchResults, CoreError> {
        // Search reads the last committed worker view. Opening a hit still
        // revalidates its authoritative version through StoragePort.
        if self.view.is_none() || !self.index_ok {
            return Err(error(ErrorCode::IndexUnavailable));
        }
        let outcome = self.index.query(self.generation, query);
        if matches!(&outcome, Err(failure) if failure.code == ErrorCode::IndexUnavailable) {
            self.index_ok = false;
        }
        outcome
    }

    pub(crate) fn rebuild_index(&mut self) -> Result<IndexStatus, CoreError> {
        self.refresh()?;
        let view = self.view()?;
        let root = binding(&view.scan);
        let snapshots = view.notes.values().cloned().collect::<Vec<_>>();
        let generation = self.generation;
        self.index_ok = false;
        self.index
            .rebuild(root, generation, generation, &snapshots)?;
        self.index_ok = true;
        Ok(self.index_status())
    }
    pub(crate) fn import(
        &mut self,
        sources: Vec<PathBuf>,
        folder: FolderId,
        preserve_tags: bool,
        now: Timestamp,
    ) -> Result<MutationReceipt<ImportReport>, CoreError> {
        let next = self.prepare_mutation()?;
        if !self
            .view()?
            .scan
            .folders
            .iter()
            .any(|item| item.id == folder)
        {
            return Err(error(ErrorCode::NotFound));
        }
        let mut items = Vec::with_capacity(sources.len());
        let mut changed = false;
        let mut state = OperationState::Complete;
        for source in sources {
            let outcome = if state == OperationState::RecoveryRequired {
                Err(error(ErrorCode::RecoveryRequired))
            } else {
                NoteId::generate().map_err(CoreError::from).and_then(|id| {
                    self.storage
                        .import_note(&source, folder, id, preserve_tags, now)
                        .map(|note| note.note.id)
                })
            };
            match &outcome {
                Ok(_) => changed = true,
                Err(failure) if failure.effect != Effect::NoChange => {
                    state = OperationState::RecoveryRequired;
                    changed = true;
                }
                Err(_) if state == OperationState::Complete => state = OperationState::Partial,
                Err(_) => {}
            }
            items.push(ImportItem { source, outcome });
        }
        Ok(self.finish(ImportReport { state, items }, next, changed))
    }

    pub(crate) fn inspect_export(&self, path: &Path) -> Result<ExportObservation, CoreError> {
        self.storage.inspect_export(path)
    }

    pub(crate) fn export_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        destination: &Path,
        include_metadata: bool,
        authorization: &ExportAuthorization,
    ) -> Result<ExportReceipt, CoreError> {
        self.storage
            .export_note(id, expected, destination, include_metadata, authorization)
    }

    pub(crate) fn export_body(
        &self,
        body: &str,
        destination: &Path,
        authorization: &ExportAuthorization,
    ) -> Result<ExportReceipt, CoreError> {
        self.storage.export_body(body, destination, authorization)
    }
    pub(crate) fn plan_destructive(
        &mut self,
        intent: DestructiveIntent,
    ) -> Result<PlannedAction, CoreError> {
        self.refresh()?;
        destructive::plan(&self.view()?.scan, self.generation, intent)
    }

    pub(crate) fn revalidate_destructive(&mut self, plan: &PlannedAction) -> Result<(), CoreError> {
        self.refresh()?;
        plan.revalidate(&self.view()?.scan, self.generation)
    }

    /// Called only with an already consumed, validated runtime token.
    pub(crate) fn execute_destructive(
        &mut self,
        plan: &PlannedAction,
        now: Timestamp,
    ) -> Result<MutationReceipt<OperationReport>, CoreError> {
        self.revalidate_destructive(plan)?;
        match &plan.intent {
            DestructiveIntent::TrashNote { id, .. } => {
                self.execute_batch(BatchAction::TrashNote(*id), &plan.affected, now)
            }
            DestructiveIntent::PurgeNote { id, .. } => {
                self.execute_batch(BatchAction::PurgeNote(*id), &plan.affected, now)
            }
            DestructiveIntent::DeleteFolder { id, .. } => {
                self.execute_batch(BatchAction::DeleteFolder(*id), &plan.affected, now)
            }
            DestructiveIntent::EmptyTrash => {
                self.execute_batch(BatchAction::EmptyTrash, &plan.affected, now)
            }
        }
    }

    fn execute_batch(
        &mut self,
        action: BatchAction,
        affected: &[AffectedVersion],
        now: Timestamp,
    ) -> Result<MutationReceipt<OperationReport>, CoreError> {
        let next = self.prepare_mutation()?;
        let outcome = self.storage.execute_batch(action, affected, now);
        let report = self.mutation_result(outcome)?;
        if report.state == OperationState::RecoveryRequired {
            // Do not serve a stale view or query during a blocked intent,
            // even when no completed step has yet been acknowledged.
            self.view = None;
            self.index_ok = false;
            self.generation = next;
            return Ok(MutationReceipt {
                value: report,
                catalog_generation: self.generation,
                warnings: vec![
                    index_warning(),
                    CoreWarning {
                        code: WarningCode::RecoverableIssue,
                        context: Default::default(),
                    },
                ],
            });
        }
        let changed = !report.completed.is_empty();
        Ok(self.finish(report, next, changed))
    }

    /// Runtime supplies a trusted clock sample; an observed discontinuity
    /// skips all automatic destructive work rather than expiring by guess.
    pub(crate) fn cleanup_expired(
        &mut self,
        now: Timestamp,
        clock_trusted: bool,
    ) -> Result<MutationReceipt<OperationReport>, CoreError> {
        self.refresh()?;
        let scan = &self.view()?.scan;
        let mut affected = Vec::new();
        let mut skipped_clock = !clock_trusted;
        for note in &scan.notes {
            if let Some(trash) = note.trash {
                if now < trash.deleted_at || destructive::expires_at(trash.deleted_at).is_err() {
                    skipped_clock = true;
                }
                if destructive::eligible(trash.deleted_at, now, clock_trusted) {
                    affected.push(AffectedVersion::Note {
                        id: note.id,
                        version: note.version.clone(),
                    });
                }
            }
        }
        affected.sort_by_key(|item| match item {
            AffectedVersion::Note { id, .. } => Some(*id),
            AffectedVersion::Folder { .. } => None,
        });
        let mut receipt = if affected.is_empty() {
            MutationReceipt {
                value: OperationReport {
                    operation_id: OperationId::generate()?,
                    state: OperationState::Complete,
                    completed: Vec::new(),
                    pending: Vec::new(),
                    failures: Vec::new(),
                },
                catalog_generation: self.generation,
                warnings: Vec::new(),
            }
        } else {
            self.execute_batch(BatchAction::Expired, &affected, now)?
        };
        if skipped_clock {
            receipt.warnings.push(CoreWarning {
                code: WarningCode::RecoverableIssue,
                context: Default::default(),
            });
        }
        Ok(receipt)
    }

    pub(crate) fn list_trash(&mut self) -> Result<(CatalogGeneration, Vec<TrashInfo>), CoreError> {
        self.refresh()?;
        let generation = self.generation;
        let headers = self.view()?.scan.notes.clone();
        let mut entries = Vec::new();
        for header in headers {
            if header.location != NoteLocation::Trash {
                continue;
            }
            let metadata = header
                .trash
                .ok_or_else(|| error(ErrorCode::InternalInvariant))?;
            let note = self.storage.read_note(header.id, Some(&header.version))?;
            let text = derived(&note.note.body)?;
            if text.is_none() {
                self.unavailable_trash_summaries
                    .insert(header.id, note.version.clone());
            } else {
                self.unavailable_trash_summaries.remove(&header.id);
            }
            entries.push(TrashInfo {
                note_id: header.id,
                title: text.and_then(|text| text.title),
                deleted_at: metadata.deleted_at,
                original_folder_id: metadata.original_folder_id,
                expires_at: destructive::expires_at(metadata.deleted_at)?,
                version: note.version,
            });
        }
        entries.sort_by_key(|entry| (std::cmp::Reverse(entry.deleted_at), entry.note_id));
        Ok((generation, entries))
    }

    /// Only the destructive plan executor may call this worker-side seam.
    pub(crate) fn trash_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        now: Timestamp,
    ) -> Result<MutationReceipt<VersionedNote>, CoreError> {
        let next = self.prepare_mutation()?;
        let outcome = self.storage.trash_note(id, expected, now);
        let note = self.mutation_result(outcome)?;
        Ok(self.finish(note, next, true))
    }

    pub(crate) fn restore_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
    ) -> Result<MutationReceipt<RestoreReceipt>, CoreError> {
        let next = self.prepare_mutation()?;
        let outcome = self.storage.restore_note(id, expected);
        let restored = self.mutation_result(outcome)?;
        let used_fallback = restored.used_fallback;
        let mut receipt = self.finish(restored, next, true);
        if used_fallback {
            receipt.warnings.push(CoreWarning {
                code: WarningCode::RestoreFallback,
                context: crate::api::ErrorContext {
                    affected: vec![AffectedIdentity::Note(id)],
                    ..Default::default()
                },
            });
        }
        Ok(receipt)
    }

    /// Only the confirmed or expiry-validated executor may call this.
    pub(crate) fn purge_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
    ) -> Result<MutationReceipt<()>, CoreError> {
        let next = self.prepare_mutation()?;
        let outcome = self.storage.purge_note(id, expected);
        self.mutation_result(outcome)?;
        Ok(self.finish((), next, true))
    }

    pub(crate) fn save_recovery(
        &mut self,
        draft: &DraftSnapshot,
        id: Option<RecoveryId>,
    ) -> Result<RecoverySummary, CoreError> {
        // Conflict with the authoritative note is legal here. Check the
        // active root without requiring a writable or fresh note version.
        let scan = self.storage.scan()?;
        self.recovery_streams
            .save(self.storage.as_ref(), binding(&scan), draft, id)
    }

    pub(crate) fn list_recovery(
        &self,
    ) -> Result<(Vec<RecoverySummary>, Vec<LibraryIssue>), CoreError> {
        self.storage.list_recovery()
    }

    pub(crate) fn read_recovery(
        &self,
        key: RecoveryKey,
        expected: &RecoveryVersion,
    ) -> Result<RecoveryDraft, CoreError> {
        self.storage.read_recovery(key, expected)
    }

    pub(crate) fn discard_recovery(
        &mut self,
        key: RecoveryKey,
        expected: &RecoveryVersion,
        generation: DraftGeneration,
    ) -> Result<(), CoreError> {
        self.recovery_streams
            .discard(self.storage.as_ref(), key, expected, generation)
    }

    pub(crate) fn export_draft(
        &self,
        source: &ExportDraftSource,
        destination: &Path,
        authorization: &ExportAuthorization,
    ) -> Result<ExportReceipt, CoreError> {
        recovery::export_draft(self.storage.as_ref(), source, destination, authorization)
    }
    /// Settle already-admitted journal work before dropping authority.
    /// A blocked intent stays on disk with its evidence intact.
    pub(crate) fn settle_shutdown(&mut self, active: bool) -> Result<(), CoreError> {
        if active {
            self.storage.recover()?;
        }
        Ok(())
    }
}
