// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoteLocation {
    Active(FolderId),
    Trash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteLocationKind {
    Active,
    Trash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryAccess {
    Ready,
    ReadOnly,
    RecoveryRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexStatus {
    Ready,
    Stale,
    Rebuilding { processed: u64, total: Option<u64> },
    Unavailable,
}

#[derive(Clone, Debug)]
pub struct LibraryIssue {
    pub code: ErrorCode,
    pub context: ErrorContext,
}

#[derive(Clone)]
pub struct LibraryInfo {
    pub id: LibraryId,
    pub default_folder_id: FolderId,
    pub display_root: PathBuf,
    pub epoch: LibraryEpoch,
    pub access: LibraryAccess,
    pub catalog_generation: CatalogGeneration,
    pub index_status: IndexStatus,
    pub issues: Vec<LibraryIssue>,
}

#[derive(Clone)]
pub struct NoteSnapshot {
    pub id: NoteId,
    pub folder_id: Option<FolderId>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub pinned: bool,
    pub tags: Vec<String>,
    pub body: String,
    pub revision: Revision,
    pub location: NoteLocation,
}

impl NoteSnapshot {
    /// Validates pure snapshot invariants, not physical disk identity.
    pub fn validate(&self) -> Result<(), CoreError> {
        validate_body(&self.body)?;
        for tag in &self.tags {
            validate_metadata_text(tag)?;
        }
        let expected_folder = match self.location {
            NoteLocation::Active(folder) => Some(folder),
            NoteLocation::Trash => None,
        };
        if self.folder_id != expected_folder || self.updated_at < self.created_at {
            return Err(ValidationError::InvalidBody.into());
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct VersionedNote {
    pub note: NoteSnapshot,
    pub version: NoteVersion,
}

#[derive(Clone)]
pub struct NoteSummary {
    pub id: NoteId,
    pub folder_id: FolderId,
    pub title: Option<String>,
    pub preview: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub pinned: bool,
    pub tags: Vec<String>,
    pub version: NoteVersion,
}

#[derive(Clone)]
pub struct FolderInfo {
    pub id: FolderId,
    pub parent_id: Option<FolderId>,
    pub name: String,
    pub direct_note_count: u64,
    pub protected: bool,
    pub version: FolderVersion,
}

#[derive(Clone)]
pub struct TrashInfo {
    pub note_id: NoteId,
    pub title: Option<String>,
    pub deleted_at: Timestamp,
    pub original_folder_id: FolderId,
    pub expires_at: Timestamp,
    pub version: NoteVersion,
}

#[derive(Clone)]
pub struct CatalogSnapshot {
    pub generation: CatalogGeneration,
    pub folders: Vec<FolderInfo>,
    pub active_total: u64,
    pub trash_total: u64,
    pub issues: Vec<LibraryIssue>,
}

#[derive(Clone)]
pub struct NoteList {
    pub generation: CatalogGeneration,
    pub rows: Vec<NoteSummary>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListScope {
    AllActive,
    Folder(FolderId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortField {
    CreatedAt,
    UpdatedAt,
    Title,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    Desc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortSpec {
    pub field: SortField,
    pub direction: SortDirection,
}

#[derive(Clone)]
pub struct SearchQuery {
    pub text: String,
    pub scope: ListScope,
    pub generation: QueryGeneration,
}

#[derive(Clone)]
pub struct SearchHit {
    pub note_id: NoteId,
    pub title: Option<String>,
    pub snippet: String,
    pub highlight_ranges: Vec<crate::editor::ByteRange>,
    pub version: NoteVersion,
    pub rank: u64,
}

#[derive(Clone)]
pub struct SearchResults {
    pub generation: QueryGeneration,
    pub catalog_generation: CatalogGeneration,
    pub index_status: IndexStatus,
    pub hits: Vec<SearchHit>,
    pub issues: Vec<LibraryIssue>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    #[default]
    System,
    English,
    Vietnamese,
}

#[derive(Clone, Default)]
pub struct AppSettings {
    pub active_library_path: Option<PathBuf>,
    pub theme: Theme,
    pub locale: Locale,
    pub editor_mode: EditorMode,
    pub shell_search_enabled: bool,
}

#[derive(Clone, Default)]
pub struct SettingsPatch {
    pub theme: Option<Theme>,
    pub locale: Option<Locale>,
    pub editor_mode: Option<EditorMode>,
    pub shell_search_enabled: Option<bool>,
}

#[derive(Clone)]
pub struct DraftSnapshot {
    pub library_id: LibraryId,
    pub note_id: NoteId,
    pub session_id: EditorSessionId,
    pub expected: NoteVersion,
    pub generation: DraftGeneration,
    pub body: String,
    pub captured_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RecoveryKey {
    pub library_id: LibraryId,
    pub note_id: NoteId,
    pub session_id: EditorSessionId,
    pub recovery_id: RecoveryId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryOriginStatus {
    Matching,
    Unavailable,
    Unresolved,
}

#[derive(Clone)]
pub struct RecoverySummary {
    pub key: RecoveryKey,
    pub version: RecoveryVersion,
    pub generation: DraftGeneration,
    pub captured_at: Timestamp,
    pub origin_status: RecoveryOriginStatus,
    pub base_revision: Revision,
    pub base_location: NoteLocation,
    pub issue: Option<LibraryIssue>,
}

#[derive(Clone)]
pub struct RecoveryDraft {
    pub summary: RecoverySummary,
    pub body: String,
    pub body_sha256: Revision,
}

#[derive(Clone)]
pub struct ExportDestination {
    pub exists: bool,
    pub overwrite_token: Option<DestinationToken>,
}

#[derive(Clone)]
pub enum ExportPolicy {
    NoReplace,
    ConfirmedOverwrite(DestinationToken),
}

#[derive(Clone)]
#[allow(clippy::large_enum_variant)] // Preserve the approved owned DTO variants.
pub enum ExportDraftSource {
    Live(DraftSnapshot),
    Recovery {
        key: RecoveryKey,
        expected: RecoveryVersion,
    },
}

/// A capability declaration is not evidence of an implemented handler.
/// Only the runtime may populate the set from actual handlers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilitySet(BTreeSet<Capability>);

impl CapabilitySet {
    pub fn contains(&self, capability: Capability) -> bool {
        self.0.contains(&capability)
    }

    pub fn iter(&self) -> impl Iterator<Item = Capability> + '_ {
        self.0.iter().copied()
    }

    #[allow(dead_code)] // Runtime composition is CORE-009.
    pub(crate) fn from_implemented(capabilities: impl IntoIterator<Item = Capability>) -> Self {
        Self(capabilities.into_iter().collect())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeState {
    Running,
    Draining,
    Stopped,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    Existing,
    CreateEmpty,
}

#[derive(Clone)]
pub struct SaveBodyRequest {
    pub id: NoteId,
    pub expected: NoteVersion,
    pub session_id: EditorSessionId,
    pub generation: DraftGeneration,
    pub recovery_id: Option<RecoveryId>,
    pub body: String,
}

#[derive(Clone)]
pub struct SaveBodyReceipt {
    pub id: NoteId,
    pub session_id: EditorSessionId,
    pub generation: DraftGeneration,
    pub recovery_id: Option<RecoveryId>,
    pub version: NoteVersion,
    pub updated_at: Timestamp,
    pub summary: NoteSummary,
    pub changed: bool,
}

#[derive(Clone)]
pub struct MutationReceipt<T> {
    pub value: T,
    pub catalog_generation: CatalogGeneration,
    pub warnings: Vec<CoreWarning>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationState {
    Complete,
    Partial,
    RecoveryRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AffectedItem {
    Note(NoteId),
    Folder(FolderId),
    Attachment(AttachmentId),
}

#[derive(Clone, Debug)]
pub struct ItemFailure {
    pub item: AffectedItem,
    pub error: CoreError,
}

#[derive(Clone, Debug)]
pub struct OperationReport {
    pub operation_id: OperationId,
    pub state: OperationState,
    pub completed: Vec<AffectedItem>,
    pub pending: Vec<AffectedItem>,
    pub failures: Vec<ItemFailure>,
}

#[derive(Clone)]
pub enum DestructiveIntent {
    TrashNote {
        id: NoteId,
        expected: NoteVersion,
    },
    DeleteFolder {
        id: FolderId,
        expected: FolderVersion,
    },
    PurgeNote {
        id: NoteId,
        expected: NoteVersion,
    },
    EmptyTrash,
}

#[derive(Clone)]
pub enum AffectedVersion {
    Note {
        id: NoteId,
        version: NoteVersion,
    },
    Folder {
        id: FolderId,
        version: FolderVersion,
    },
}

#[derive(Clone)]
pub struct ConfirmationPlan {
    pub token: ConfirmationToken,
    pub affected_note_count: u64,
    pub affected_folder_count: u64,
    pub affected: Vec<AffectedVersion>,
    pub catalog_generation: CatalogGeneration,
    pub action: DestructiveIntent,
    pub irreversible: bool,
    pub expires_at: Timestamp,
}

#[derive(Clone)]
pub struct RestoreReceipt {
    pub note: VersionedNote,
    pub actual_folder: FolderId,
    pub used_fallback: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportDurability {
    Durable,
}

#[derive(Clone)]
pub struct ExportReceipt {
    pub destination: PathBuf,
    pub bytes_written: u64,
    pub durability: ExportDurability,
}

#[derive(Clone)]
pub struct ImportItem {
    pub source: PathBuf,
    pub outcome: Result<NoteId, CoreError>,
}

#[derive(Clone)]
pub struct ImportReport {
    pub state: OperationState,
    pub items: Vec<ImportItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    QueueFull,
    ShuttingDown,
    Closed,
    DuplicateRequestId,
    InvalidRequest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiveError {
    Closed,
    WorkerFailed,
}

#[derive(Clone, Debug)]
pub struct StartupError {
    pub error: CoreError,
}

/// Runtime queue configuration only. No XDG I/O occurs in CORE-002.
#[derive(Clone)]
pub struct CoreConfig {
    pub queue_capacity: std::num::NonZeroUsize,
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            queue_capacity: std::num::NonZeroUsize::new(64).unwrap_or(std::num::NonZeroUsize::MIN),
        }
    }
}
