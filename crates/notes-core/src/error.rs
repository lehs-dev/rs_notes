// SPDX-License-Identifier: GPL-3.0-or-later
//! Stable typed failure vocabulary. No note body, SQL or token values in diagnostics.

use crate::domain::{
    AttachmentId, FolderId, LibraryId, NoteId, OperationId, RecoveryId, ValidationError,
};
use std::{fmt, io, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    InvalidInput,
    InvalidName,
    InvalidPath,
    UnsupportedScheme,
    NotFound,
    WrongLocation,
    DuplicateId,
    NameCollision,
    ProtectedFolder,
    FolderCycle,
    RevisionConflict,
    StaleEpoch,
    ConfirmationStale,
    LibraryLocked,
    PermissionDenied,
    DiskFull,
    IoFailure,
    UnsupportedFilesystem,
    InvalidFormat,
    UnsupportedSchema,
    CorruptMetadata,
    OutcomeUncertain,
    RecoveryRequired,
    PartialOperation,
    IndexUnavailable,
    InvalidSearchQuery,
    UnsupportedEdit,
    ProtectedRange,
    StaleProjection,
    InvalidSelection,
    CapabilityUnavailable,
    Busy,
    Canceled,
    WorkerUnavailable,
    InternalInvariant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    NoChange,
    Partial,
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecoveryHint {
    RetryAfterCheck,
    ReloadOrExportDraft,
    ReopenLibrary,
    RebuildIndex,
    ChooseAnotherLocation,
    Reconfirm,
    ReadOnlyExport,
    ReportIssue,
    #[default]
    None,
}

/// Typed affected identities; paths are user-facing only, never included in Debug.
#[derive(Clone, Default)]
pub struct ErrorContext {
    pub library_id: Option<LibraryId>,
    pub note_id: Option<NoteId>,
    pub folder_id: Option<FolderId>,
    pub attachment_id: Option<AttachmentId>,
    pub recovery_id: Option<RecoveryId>,
    pub operation_id: Option<OperationId>,
    pub expected_revision: Option<crate::domain::Revision>,
    pub observed_revision: Option<crate::domain::Revision>,
    pub io_kind: Option<io::ErrorKind>,
    pub diagnostic_id: Option<u64>,
    /// Stable capability identifier, never user-supplied text.
    pub capability: Option<crate::domain::Capability>,
    pub user_path: Option<PathBuf>,
}

impl fmt::Debug for ErrorContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ErrorContext(..)")
    }
}

#[derive(Clone, Debug)]
pub struct CoreError {
    pub code: ErrorCode,
    pub effect: Effect,
    pub context: ErrorContext,
    pub recovery: RecoveryHint,
}

impl CoreError {
    pub fn unavailable(capability: crate::domain::Capability) -> Self {
        Self {
            code: ErrorCode::CapabilityUnavailable,
            effect: Effect::NoChange,
            context: ErrorContext {
                capability: Some(capability),
                ..ErrorContext::default()
            },
            recovery: RecoveryHint::None,
        }
    }

    /// Caller supplies the actual mutation effect; an I/O error alone cannot establish it.
    pub fn from_io(error: &io::Error, effect: Effect) -> Self {
        let kind = error.kind();
        let code = match effect {
            Effect::Unknown => ErrorCode::OutcomeUncertain,
            Effect::Partial => ErrorCode::PartialOperation,
            Effect::NoChange => match kind {
                io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
                io::ErrorKind::StorageFull => ErrorCode::DiskFull,
                io::ErrorKind::NotFound => ErrorCode::NotFound,
                _ => ErrorCode::IoFailure,
            },
        };
        Self {
            code,
            effect,
            context: ErrorContext {
                io_kind: Some(kind),
                ..ErrorContext::default()
            },
            recovery: RecoveryHint::RetryAfterCheck,
        }
    }
}

impl From<ValidationError> for CoreError {
    fn from(value: ValidationError) -> Self {
        let code = match value {
            ValidationError::InvalidName => ErrorCode::InvalidName,
            ValidationError::EntropyUnavailable | ValidationError::CounterExhausted => {
                ErrorCode::InternalInvariant
            }
            _ => ErrorCode::InvalidInput,
        };
        Self {
            code,
            effect: Effect::NoChange,
            context: ErrorContext::default(),
            recovery: RecoveryHint::None,
        }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} ({:?})", self.code, self.effect)
    }
}

impl std::error::Error for CoreError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarningCode {
    IndexDegraded,
    RestoreFallback,
    RecoverableIssue,
    RecoverySnapshotFailed,
    ExternalChangeLimitation,
}

#[derive(Clone, Debug)]
pub struct CoreWarning {
    pub code: WarningCode,
    pub context: ErrorContext,
}
