// SPDX-License-Identifier: GPL-3.0-or-later
use super::{NoteLocation, Revision};
use std::fmt;

/// Runtime-resolved revision and location. The physical path identity is private.
/// UI can carry and compare the token but cannot construct one.
///
/// ```compile_fail
/// use notes_core::api::{NoteVersion, NoteLocation, Revision};
/// let _ = NoteVersion { revision: Revision::of_bytes(b""), location: NoteLocation::Trash, path_identity: [0; 32] };
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct NoteVersion {
    revision: Revision,
    location: NoteLocation,
    path_identity: [u8; 32],
}

impl NoteVersion {
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    pub const fn location(&self) -> NoteLocation {
        self.location
    }

    // Owned by CORE-002; first real caller will be storage in CORE-004.
    #[allow(dead_code)]
    pub(crate) const fn from_verified_parts(
        revision: Revision,
        location: NoteLocation,
        path_identity: [u8; 32],
    ) -> Self {
        Self {
            revision,
            location,
            path_identity,
        }
    }
}

impl fmt::Debug for NoteVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NoteVersion(..)")
    }
}

macro_rules! opaque_token {
    ($name:ident) => {
        /// Core-issued opaque value. Possession alone does not authorize mutation.
        #[derive(Clone, PartialEq, Eq, Hash)]
        pub struct $name([u8; 32]);

        impl $name {
            // Consumer ownership: storage/recovery/runtime tasks create real bindings.
            #[allow(dead_code)]
            pub(crate) const fn from_verified_bytes(bytes: [u8; 32]) -> Self {
                Self(bytes)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "(..)"))
            }
        }
    };
}

opaque_token!(FolderVersion);
opaque_token!(RecoveryVersion);
opaque_token!(DestinationToken);
opaque_token!(ConfirmationToken);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_identity_changes_version_even_with_equal_content_and_location() {
        let revision = Revision::of_bytes(b"unchanged");
        let a = NoteVersion::from_verified_parts(revision, NoteLocation::Trash, [1; 32]);
        let b = NoteVersion::from_verified_parts(revision, NoteLocation::Trash, [2; 32]);
        assert_ne!(a, b);
        assert_eq!(a.revision(), b.revision());
        assert_eq!(a.location(), b.location());
        assert_eq!(format!("{a:?}"), "NoteVersion(..)");
    }
}
