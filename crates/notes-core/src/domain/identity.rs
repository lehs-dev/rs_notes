// SPDX-License-Identifier: GPL-3.0-or-later
use super::ValidationError;
use std::{fmt, str::FromStr};
use uuid::Uuid;

// Private entropy seam: errors are typed, and no insecure fallback is permitted.
pub(crate) trait IdSource {
    fn fill(&mut self, bytes: &mut [u8; 16]) -> Result<(), ValidationError>;
}

pub(crate) struct OsIdSource;

impl IdSource for OsIdSource {
    fn fill(&mut self, bytes: &mut [u8; 16]) -> Result<(), ValidationError> {
        getrandom::fill(bytes).map_err(|_| ValidationError::EntropyUnavailable)
    }
}

fn generate_uuid(source: &mut dyn IdSource) -> Result<Uuid, ValidationError> {
    let mut bytes = [0; 16];
    source.fill(&mut bytes)?;
    // RFC 9562 version 4 and RFC variant; uniqueness is checked at insertion.
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(Uuid::from_bytes(bytes))
}

macro_rules! id_type {
    ($($name:ident),+ $(,)?) => {$(
        /// A distinct persistent or session UUID identity, never a revision token.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(Uuid);

        impl $name {
            /// Generates an OS-random UUID v4. The owning store must reject collisions.
            pub fn generate() -> Result<Self, ValidationError> {
                Self::generate_with(&mut OsIdSource)
            }

            pub(crate) fn generate_with(source: &mut dyn IdSource) -> Result<Self, ValidationError> {
                generate_uuid(source).map(Self)
            }

            /// Canonical UUID bytes, used for deterministic ordering.
            pub fn as_bytes(&self) -> &[u8; 16] {
                self.0.as_bytes()
            }
        }

        impl FromStr for $name {
            type Err = ValidationError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                let uuid = Uuid::parse_str(value).map_err(|_| ValidationError::InvalidId)?;
                if uuid.is_nil() {
                    return Err(ValidationError::InvalidId);
                }
                Ok(Self(uuid))
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0.hyphenated(), f)
            }
        }
    )+};
}

id_type!(
    LibraryId,
    NoteId,
    FolderId,
    AttachmentId,
    SectionId,
    SmartFolderId,
    OperationId,
    EditorSessionId,
    RecoveryId,
);

macro_rules! counter_type {
    ($($name:ident),+ $(,)?) => {$(
        /// A counter whose owner must advance it using checked arithmetic.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u64);

        impl $name {
            pub const fn new(value: u64) -> Self {
                Self(value)
            }

            pub const fn get(self) -> u64 {
                self.0
            }

            /// Fails without wrapping when the counter is exhausted.
            pub fn checked_next(self) -> Result<Self, ValidationError> {
                self.0.checked_add(1).map(Self).ok_or(ValidationError::CounterExhausted)
            }
        }
    )+};
}

counter_type!(
    LibraryEpoch,
    RequestId,
    CatalogGeneration,
    DraftGeneration,
    QueryGeneration,
    ProjectionGeneration,
);

#[cfg(test)]
mod tests {
    use super::*;

    struct FixedEntropy(Result<[u8; 16], ValidationError>);

    impl IdSource for FixedEntropy {
        fn fill(&mut self, bytes: &mut [u8; 16]) -> Result<(), ValidationError> {
            *bytes = self.0?;
            Ok(())
        }
    }

    #[test]
    fn deterministic_entropy_sets_uuid_bits_and_propagates_failure() {
        let uuid = generate_uuid(&mut FixedEntropy(Ok([0xff; 16]))).unwrap();
        assert_eq!(uuid.to_string(), "ffffffff-ffff-4fff-bfff-ffffffffffff");
        assert_eq!(
            generate_uuid(&mut FixedEntropy(Err(ValidationError::EntropyUnavailable))),
            Err(ValidationError::EntropyUnavailable)
        );
    }
}
