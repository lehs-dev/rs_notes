// SPDX-License-Identifier: GPL-3.0-or-later
use chrono::{DateTime, SecondsFormat, Utc};
use sha2::{Digest, Sha256};
use std::{fmt, str::FromStr};
use unicode_normalization::UnicodeNormalization;

/// Pure validation errors. No input content is embedded in the error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationError {
    InvalidId,
    InvalidName,
    InvalidBody,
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
pub struct Timestamp(DateTime<Utc>);

impl Timestamp {
    /// Reads the system UTC clock. Tests can inject a private Clock implementation.
    pub fn now() -> Self {
        SystemClock.now()
    }

    /// Canonical persistence representation, UTC with millisecond precision.
    pub fn to_rfc3339(self) -> String {
        self.0.to_rfc3339_opts(SecondsFormat::Millis, true)
    }

    /// Prevents local body edits from decreasing a previously committed timestamp.
    pub fn nondecreasing(self, previous: Self) -> Self {
        self.max(previous)
    }
}

impl FromStr for Timestamp {
    type Err = ValidationError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        DateTime::parse_from_rfc3339(input)
            .map(|value| Self(value.with_timezone(&Utc)))
            .map_err(|_| ValidationError::InvalidTimestamp)
    }
}

trait Clock {
    fn now(&self) -> Timestamp;
}

struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp(Utc::now())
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
        Err(ValidationError::InvalidBody)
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
