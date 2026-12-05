// SPDX-License-Identifier: GPL-3.0-or-later
//! Synchronous worker-only storage port. No concrete filesystem handles,
//! search index, runtime, GTK, or generic arbitrary-path mutation surface.
//! Destructive plans/cleanup and runtime admission are downstream tasks.

use crate::api::{
    AffectedVersion, AppSettings, CoreError, DraftGeneration, DraftSnapshot, ExportReceipt,
    FolderId, FolderInfo, FolderName, FolderVersion, LibraryAccess, LibraryId, LibraryIssue,
    NoteId, NoteLocation, NoteVersion, OpenMode, OperationReport, RecoveryDraft, RecoveryId,
    RecoveryKey, RecoverySummary, RecoveryVersion, RestoreReceipt, Revision, Timestamp,
    VersionedNote,
};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub(crate) struct NoteHeader {
    pub(crate) id: NoteId,
    pub(crate) location: NoteLocation,
    pub(crate) version: NoteVersion,
    pub(crate) created_at: Timestamp,
    pub(crate) updated_at: Timestamp,
    pub(crate) pinned: bool,
    pub(crate) tags: Vec<String>,
    pub(crate) trash: Option<TrashMetadata>,
}

#[derive(Clone, Copy)]
pub(crate) struct TrashMetadata {
    pub(crate) original_folder_id: FolderId,
    pub(crate) deleted_at: Timestamp,
}

#[derive(Clone)]
pub(crate) struct LibraryScan {
    pub(crate) id: LibraryId,
    pub(crate) root_fingerprint: Revision,
    pub(crate) default_folder_id: FolderId,
    pub(crate) access: LibraryAccess,
    pub(crate) folders: Vec<FolderInfo>,
    pub(crate) notes: Vec<NoteHeader>,
    pub(crate) issues: Vec<LibraryIssue>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ExistingDestination {
    pub(crate) revision: Revision,
    pub(crate) identity: [u8; 32],
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ExportObservation {
    pub(crate) path: PathBuf,
    pub(crate) parent_identity: [u8; 32],
    pub(crate) existing: Option<ExistingDestination>,
}

/// Runtime validates/consumes its one-use token before producing this
/// private authorization. Storage independently rechecks the observation.
pub(crate) enum ExportAuthorization {
    NoReplace,
    Confirmed(ExportObservation),
}

#[derive(Clone, Copy)]
pub(crate) enum BatchAction {
    TrashNote(NoteId),
    PurgeNote(NoteId),
    DeleteFolder(FolderId),
    EmptyTrash,
    Expired,
}

pub(crate) trait StoragePort {
    fn open(
        &mut self,
        path: &Path,
        mode: OpenMode,
        now: Timestamp,
    ) -> Result<LibraryScan, CoreError>;
    fn scan(&mut self) -> Result<LibraryScan, CoreError>;
    fn recover(&mut self) -> Result<LibraryScan, CoreError>;
    fn read_note(
        &mut self,
        id: NoteId,
        expected: Option<&NoteVersion>,
    ) -> Result<VersionedNote, CoreError>;
    /// Return committed active notes from a single checked catalog.
    fn committed_notes(&mut self) -> Result<Vec<VersionedNote>, CoreError>;
    fn create_note(
        &mut self,
        folder: FolderId,
        id: NoteId,
        body: &str,
        now: Timestamp,
    ) -> Result<VersionedNote, CoreError>;
    fn create_folder(
        &mut self,
        parent: Option<FolderId>,
        id: FolderId,
        name: FolderName,
        now: Timestamp,
    ) -> Result<FolderInfo, CoreError>;
    fn rename_folder(
        &mut self,
        id: FolderId,
        expected: &FolderVersion,
        name: FolderName,
    ) -> Result<FolderInfo, CoreError>;
    fn move_folder(
        &mut self,
        id: FolderId,
        expected: &FolderVersion,
        parent: Option<FolderId>,
    ) -> Result<FolderInfo, CoreError>;
    fn write_body(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        body: &str,
        now: Timestamp,
    ) -> Result<VersionedNote, CoreError>;
    fn set_pinned(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        pinned: bool,
    ) -> Result<VersionedNote, CoreError>;
    fn move_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        destination: FolderId,
    ) -> Result<VersionedNote, CoreError>;
    fn trash_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        now: Timestamp,
    ) -> Result<VersionedNote, CoreError>;
    fn restore_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
    ) -> Result<RestoreReceipt, CoreError>;
    fn purge_note(&mut self, id: NoteId, expected: &NoteVersion) -> Result<(), CoreError>;
    fn execute_batch(
        &mut self,
        action: BatchAction,
        affected: &[AffectedVersion],
        now: Timestamp,
    ) -> Result<OperationReport, CoreError>;
    fn read_settings(&self) -> Result<AppSettings, CoreError>;
    fn write_settings(&mut self, settings: &AppSettings) -> Result<(), CoreError>;
    fn save_recovery(
        &self,
        draft: &DraftSnapshot,
        id: RecoveryId,
    ) -> Result<RecoverySummary, CoreError>;
    fn list_recovery(&self) -> Result<(Vec<RecoverySummary>, Vec<LibraryIssue>), CoreError>;
    fn read_recovery(
        &self,
        key: RecoveryKey,
        expected: &RecoveryVersion,
    ) -> Result<RecoveryDraft, CoreError>;
    fn discard_recovery(
        &self,
        key: RecoveryKey,
        expected: &RecoveryVersion,
        generation: DraftGeneration,
    ) -> Result<(), CoreError>;
    /// Cleanup may only use a record observed in the same active origin.
    fn cleanup_recovery(
        &self,
        key: RecoveryKey,
        expected: &RecoveryVersion,
        generation: DraftGeneration,
    ) -> Result<(), CoreError>;
    fn import_note(
        &mut self,
        source: &Path,
        folder: FolderId,
        id: NoteId,
        preserve_tags: bool,
        now: Timestamp,
    ) -> Result<VersionedNote, CoreError>;
    fn inspect_export(&self, path: &Path) -> Result<ExportObservation, CoreError>;
    fn export_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        destination: &Path,
        include_metadata: bool,
        authorization: &ExportAuthorization,
    ) -> Result<ExportReceipt, CoreError>;
    fn export_body(
        &self,
        body: &str,
        destination: &Path,
        authorization: &ExportAuthorization,
    ) -> Result<ExportReceipt, CoreError>;
}
