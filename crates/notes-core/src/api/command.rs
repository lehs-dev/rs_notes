// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestScope {
    App,
    Library(LibraryEpoch),
}

#[derive(Clone)]
pub struct Request {
    pub id: RequestId,
    pub scope: RequestScope,
    pub command: Command,
}

impl Request {
    /// Validates scope kind only. Runtime must additionally verify current library epoch.
    pub fn validate_scope(&self) -> Result<(), SubmitError> {
        if self.command.is_app_scoped() == matches!(self.scope, RequestScope::App) {
            Ok(())
        } else {
            Err(SubmitError::InvalidRequest)
        }
    }
}

#[derive(Clone)]
#[allow(clippy::large_enum_variant)] // Approved owned request variants; no runtime execution here.
pub enum Command {
    GetSettings,
    GetCapabilities,
    InspectExportDestination {
        path: PathBuf,
    },
    PatchSettings(SettingsPatch),
    OpenLibrary {
        path: PathBuf,
        mode: OpenMode,
    },
    GetCatalog,
    ListNotes {
        scope: ListScope,
        sort: SortSpec,
    },
    GetNote {
        id: NoteId,
        location: NoteLocationKind,
    },
    CreateNote {
        folder: FolderId,
        initial_body: String,
    },
    SaveBody(SaveBodyRequest),
    SetPinned {
        id: NoteId,
        expected: NoteVersion,
        pinned: bool,
    },
    MoveNote {
        id: NoteId,
        expected: NoteVersion,
        destination: FolderId,
    },
    CreateFolder {
        parent: Option<FolderId>,
        name: String,
    },
    RenameFolder {
        id: FolderId,
        expected: FolderVersion,
        name: String,
    },
    MoveFolder {
        id: FolderId,
        expected: FolderVersion,
        parent: Option<FolderId>,
    },
    PlanDestructive(DestructiveIntent),
    ExecuteDestructive {
        token: ConfirmationToken,
    },
    ListTrash,
    RestoreNote {
        id: NoteId,
        expected: NoteVersion,
    },
    CleanupExpired,
    Search(SearchQuery),
    RebuildIndex,
    ImportMarkdown {
        sources: Vec<PathBuf>,
        folder: FolderId,
        preserve_tags: bool,
    },
    ExportMarkdown {
        id: NoteId,
        expected: NoteVersion,
        destination: PathBuf,
        include_metadata: bool,
        overwrite: ExportPolicy,
    },
    ExportDraft {
        source: ExportDraftSource,
        destination: PathBuf,
        overwrite: ExportPolicy,
    },
    SaveRecoveryDraft {
        draft: DraftSnapshot,
        recovery_id: Option<RecoveryId>,
    },
    ListRecoveryDrafts,
    GetRecoveryDraft {
        key: RecoveryKey,
        expected: RecoveryVersion,
    },
    DiscardRecoveryDraft {
        key: RecoveryKey,
        expected: RecoveryVersion,
        expected_generation: DraftGeneration,
    },
    Shutdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyKind {
    Settings,
    Capabilities,
    ExportDestination,
    LibraryOpened,
    Catalog,
    Notes,
    Note,
    NoteChanged,
    BodySaved,
    FolderChanged,
    DestructivePlan,
    Operation,
    Trash,
    Restored,
    SearchResults,
    IndexRebuilt,
    Imported,
    Exported,
    RecoverySaved,
    RecoverySummaries,
    RecoveryDraft,
    RecoveryDiscarded,
    Stopped,
}

impl Command {
    pub fn capability(&self) -> Capability {
        match self {
            Self::GetSettings => Capability::GetSettings,
            Self::GetCapabilities => Capability::GetCapabilities,
            Self::InspectExportDestination { .. } => Capability::InspectExportDestination,
            Self::PatchSettings(..) => Capability::PatchSettings,
            Self::OpenLibrary { .. } => Capability::OpenLibrary,
            Self::GetCatalog => Capability::GetCatalog,
            Self::ListNotes { .. } => Capability::ListNotes,
            Self::GetNote { .. } => Capability::GetNote,
            Self::CreateNote { .. } => Capability::CreateNote,
            Self::SaveBody(..) => Capability::SaveBody,
            Self::SetPinned { .. } => Capability::SetPinned,
            Self::MoveNote { .. } => Capability::MoveNote,
            Self::CreateFolder { .. } => Capability::CreateFolder,
            Self::RenameFolder { .. } => Capability::RenameFolder,
            Self::MoveFolder { .. } => Capability::MoveFolder,
            Self::PlanDestructive(..) => Capability::PlanDestructive,
            Self::ExecuteDestructive { .. } => Capability::ExecuteDestructive,
            Self::ListTrash => Capability::ListTrash,
            Self::RestoreNote { .. } => Capability::RestoreNote,
            Self::CleanupExpired => Capability::CleanupExpired,
            Self::Search(..) => Capability::Search,
            Self::RebuildIndex => Capability::RebuildIndex,
            Self::ImportMarkdown { .. } => Capability::ImportMarkdown,
            Self::ExportMarkdown { .. } => Capability::ExportMarkdown,
            Self::ExportDraft { .. } => Capability::ExportDraft,
            Self::SaveRecoveryDraft { .. } => Capability::SaveRecoveryDraft,
            Self::ListRecoveryDrafts => Capability::ListRecoveryDrafts,
            Self::GetRecoveryDraft { .. } => Capability::GetRecoveryDraft,
            Self::DiscardRecoveryDraft { .. } => Capability::DiscardRecoveryDraft,
            Self::Shutdown => Capability::Shutdown,
        }
    }

    pub fn is_app_scoped(&self) -> bool {
        matches!(
            self.capability(),
            Capability::GetSettings
                | Capability::PatchSettings
                | Capability::OpenLibrary
                | Capability::GetCapabilities
                | Capability::InspectExportDestination
                | Capability::ExportDraft
                | Capability::ListRecoveryDrafts
                | Capability::GetRecoveryDraft
                | Capability::DiscardRecoveryDraft
                | Capability::Shutdown
        )
    }

    pub fn expected_reply(&self) -> ReplyKind {
        match self {
            Self::GetSettings => ReplyKind::Settings,
            Self::GetCapabilities => ReplyKind::Capabilities,
            Self::InspectExportDestination { .. } => ReplyKind::ExportDestination,
            Self::PatchSettings(..) => ReplyKind::Settings,
            Self::OpenLibrary { .. } => ReplyKind::LibraryOpened,
            Self::GetCatalog => ReplyKind::Catalog,
            Self::ListNotes { .. } => ReplyKind::Notes,
            Self::GetNote { .. } => ReplyKind::Note,
            Self::CreateNote { .. } => ReplyKind::NoteChanged,
            Self::SaveBody(..) => ReplyKind::BodySaved,
            Self::SetPinned { .. } => ReplyKind::NoteChanged,
            Self::MoveNote { .. } => ReplyKind::NoteChanged,
            Self::CreateFolder { .. } => ReplyKind::FolderChanged,
            Self::RenameFolder { .. } => ReplyKind::FolderChanged,
            Self::MoveFolder { .. } => ReplyKind::FolderChanged,
            Self::PlanDestructive(..) => ReplyKind::DestructivePlan,
            Self::ExecuteDestructive { .. } => ReplyKind::Operation,
            Self::ListTrash => ReplyKind::Trash,
            Self::RestoreNote { .. } => ReplyKind::Restored,
            Self::CleanupExpired => ReplyKind::Operation,
            Self::Search(..) => ReplyKind::SearchResults,
            Self::RebuildIndex => ReplyKind::IndexRebuilt,
            Self::ImportMarkdown { .. } => ReplyKind::Imported,
            Self::ExportMarkdown { .. } => ReplyKind::Exported,
            Self::ExportDraft { .. } => ReplyKind::Exported,
            Self::SaveRecoveryDraft { .. } => ReplyKind::RecoverySaved,
            Self::ListRecoveryDrafts => ReplyKind::RecoverySummaries,
            Self::GetRecoveryDraft { .. } => ReplyKind::RecoveryDraft,
            Self::DiscardRecoveryDraft { .. } => ReplyKind::RecoveryDiscarded,
            Self::Shutdown => ReplyKind::Stopped,
        }
    }
}

#[derive(Clone)]
#[allow(clippy::large_enum_variant)] // Preserve approved owned reply payloads; measure runtime queue later.
pub enum Reply {
    Settings(AppSettings),
    Capabilities(CapabilitySet),
    ExportDestination(ExportDestination),
    LibraryOpened(LibraryInfo, CatalogSnapshot),
    Catalog(CatalogSnapshot),
    Notes(NoteList),
    Note(VersionedNote),
    NoteChanged(MutationReceipt<VersionedNote>),
    BodySaved(MutationReceipt<SaveBodyReceipt>),
    FolderChanged(MutationReceipt<FolderInfo>),
    DestructivePlan(ConfirmationPlan),
    Operation(MutationReceipt<OperationReport>),
    Trash {
        generation: CatalogGeneration,
        entries: Vec<TrashInfo>,
    },
    Restored(MutationReceipt<RestoreReceipt>),
    SearchResults(SearchResults),
    IndexRebuilt {
        generation: CatalogGeneration,
        status: IndexStatus,
        issues: Vec<LibraryIssue>,
    },
    Imported(MutationReceipt<ImportReport>),
    Exported(ExportReceipt),
    RecoverySaved {
        key: RecoveryKey,
        version: RecoveryVersion,
        generation: DraftGeneration,
    },
    RecoverySummaries {
        entries: Vec<RecoverySummary>,
        issues: Vec<LibraryIssue>,
    },
    RecoveryDraft(RecoveryDraft),
    RecoveryDiscarded,
    Stopped,
}

impl Reply {
    pub fn kind(&self) -> ReplyKind {
        match self {
            Self::Settings(..) => ReplyKind::Settings,
            Self::Capabilities(..) => ReplyKind::Capabilities,
            Self::ExportDestination(..) => ReplyKind::ExportDestination,
            Self::LibraryOpened(..) => ReplyKind::LibraryOpened,
            Self::Catalog(..) => ReplyKind::Catalog,
            Self::Notes(..) => ReplyKind::Notes,
            Self::Note(..) => ReplyKind::Note,
            Self::NoteChanged(..) => ReplyKind::NoteChanged,
            Self::BodySaved(..) => ReplyKind::BodySaved,
            Self::FolderChanged(..) => ReplyKind::FolderChanged,
            Self::DestructivePlan(..) => ReplyKind::DestructivePlan,
            Self::Operation(..) => ReplyKind::Operation,
            Self::Trash { .. } => ReplyKind::Trash,
            Self::Restored(..) => ReplyKind::Restored,
            Self::SearchResults(..) => ReplyKind::SearchResults,
            Self::IndexRebuilt { .. } => ReplyKind::IndexRebuilt,
            Self::Imported(..) => ReplyKind::Imported,
            Self::Exported(..) => ReplyKind::Exported,
            Self::RecoverySaved { .. } => ReplyKind::RecoverySaved,
            Self::RecoverySummaries { .. } => ReplyKind::RecoverySummaries,
            Self::RecoveryDraft(..) => ReplyKind::RecoveryDraft,
            Self::RecoveryDiscarded => ReplyKind::RecoveryDiscarded,
            Self::Stopped => ReplyKind::Stopped,
        }
    }
}

#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
pub enum CoreMessage {
    Completed(Completion),
    Event(CoreEvent),
}

#[derive(Clone)]
pub struct Completion {
    pub id: RequestId,
    pub request_scope: RequestScope,
    pub outcome: Result<Reply, CoreError>,
}

#[derive(Clone)]
pub struct CoreEvent {
    pub epoch: Option<LibraryEpoch>,
    pub sequence: u64,
    pub kind: EventKind,
}

#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
pub enum EventKind {
    LibraryChanged(LibraryInfo),
    CatalogChanged {
        generation: CatalogGeneration,
        affected: Vec<AffectedItem>,
    },
    IndexChanged(IndexStatus),
    OperationProgress {
        operation_id: OperationId,
        completed: u64,
        total: Option<u64>,
    },
    RecoveryRequired {
        operation_id: OperationId,
        affected: Vec<AffectedItem>,
    },
    WorkerFailed(ErrorCode),
}
