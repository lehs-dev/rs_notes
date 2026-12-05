// SPDX-License-Identifier: GPL-3.0-or-later
use sha2::{Digest, Sha256};
use std::{fmt, str::FromStr};
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};
use unicode_normalization::UnicodeNormalization;

/// Pure validation errors. No input content is embedded in the error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationError {
    InvalidId,
    InvalidName,
    InvalidBody,
    InvalidMetadata,
    InvalidLocation,
    InvalidTimestamp,
    CounterExhausted,
    EntropyUnavailable,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for ValidationError {}

/// SHA-256 of exact persisted bytes. Not an edit counter or authorization token.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Revision([u8; 32]);

impl Revision {
    pub fn of_bytes(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }

    /// Decode a syntactically validated persisted SHA-256 digest. This
    /// alone is never proof of current file identity or write authority.
    pub(crate) const fn from_persisted_digest(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Revision(..)")
    }
}

/// UTC wall-clock timestamp, independent of revisions and monotonic counters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(OffsetDateTime);

impl Timestamp {
    /// Reads the system UTC clock. Tests can inject a private Clock implementation.
    pub fn now() -> Self {
        Self::now_with(&SystemClock)
    }

    pub(crate) fn now_with(clock: &dyn Clock) -> Self {
        clock.now()
    }

    /// Canonical persistence representation, UTC with millisecond precision.
    pub fn to_rfc3339(self) -> String {
        let value = self.0;
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            value.year(),
            value.month() as u8,
            value.day(),
            value.hour(),
            value.minute(),
            value.second(),
            value.millisecond(),
        )
    }

    /// Checked wall-clock arithmetic for retention and plan expiry.
    /// Not a monotonic clock or an authorization source.
    pub(crate) fn checked_add_seconds(self, seconds: i64) -> Result<Self, ValidationError> {
        let value = self
            .0
            .checked_add(time::Duration::seconds(seconds))
            .filter(|value| (0..=9999).contains(&value.year()))
            .ok_or(ValidationError::InvalidTimestamp)?;
        Ok(Self(value))
    }

    /// Prevents local body edits from decreasing a previously committed timestamp.
    pub fn nondecreasing(self, previous: Self) -> Self {
        self.max(previous)
    }
}

impl FromStr for Timestamp {
    type Err = ValidationError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let value = OffsetDateTime::parse(input, &Rfc3339)
            .map_err(|_| ValidationError::InvalidTimestamp)?
            .checked_to_offset(UtcOffset::UTC)
            .ok_or(ValidationError::InvalidTimestamp)?;
        if !(0..=9999).contains(&value.year()) {
            return Err(ValidationError::InvalidTimestamp);
        }
        Ok(Self(value))
    }
}

pub(crate) trait Clock {
    fn now(&self) -> Timestamp;
}

pub(crate) struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp(OffsetDateTime::now_utc())
    }
}

/// Validated NFC display name and accent-sensitive Unicode default casefold key.
#[derive(Clone, PartialEq, Eq)]
pub struct FolderName {
    display: String,
    collision_key: String,
}

impl FolderName {
    pub fn new(input: &str) -> Result<Self, ValidationError> {
        // Reject controls before trimming, including controls at either edge.
        if input
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
        {
            return Err(ValidationError::InvalidName);
        }
        let display: String = input.trim().nfc().collect();
        if display.is_empty() || display == "." || display == ".." || display.len() > 255 {
            return Err(ValidationError::InvalidName);
        }
        let collision_key = caseless::default_case_fold_str(&display).nfc().collect();
        Ok(Self {
            display,
            collision_key,
        })
    }

    pub fn display(&self) -> &str {
        &self.display
    }

    /// Compare within the same physical parent; this is not a search key.
    pub fn collision_key(&self) -> &str {
        &self.collision_key
    }
}

/// Empty UTF-8 bodies are valid. Never normalize or rewrite untouched Markdown.
pub fn validate_body(body: &str) -> Result<(), ValidationError> {
    if body.contains('\0') {
        Err(ValidationError::InvalidBody)
    } else {
        Ok(())
    }
}

/// Validate metadata text without changing it.
pub fn validate_metadata_text(text: &str) -> Result<(), ValidationError> {
    if text.contains('\0') {
        Err(ValidationError::InvalidMetadata)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FixedClock(Timestamp);

    impl Clock for FixedClock {
        fn now(&self) -> Timestamp {
            self.0
        }
    }

    #[test]
    fn clock_regression_cannot_reduce_body_timestamp() {
        let previous = "2026-01-02T00:00:00Z".parse().unwrap();
        let clock = FixedClock("2026-01-01T00:00:00Z".parse().unwrap());
        assert_eq!(clock.now().nondecreasing(previous), previous);
    }
}

/// Identifies a declared MVP capability. Only implemented handlers may be advertised.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Capability {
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
}

/// Mutually exclusive logical locations. Physical identity is version-bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoteLocation {
    Active(super::FolderId),
    Trash,
}

impl NoteLocation {
    pub const fn folder_id(self) -> Option<super::FolderId> {
        match self {
            Self::Active(folder) => Some(folder),
            Self::Trash => None,
        }
    }
}

/// Stable editor-mode preference; projection and execution are provisional.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorMode {
    #[default]
    Rich,
    Source,
}

/// Half-open byte range. Validate against the correct UTF-8 snapshot before use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRange {
    pub start: usize,
    pub end: usize,
}

impl ByteRange {
    pub fn is_valid_for(self, text: &str) -> bool {
        self.start <= self.end
            && text.is_char_boundary(self.start)
            && text.is_char_boundary(self.end)
    }
}
