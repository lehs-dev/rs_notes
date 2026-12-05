// SPDX-License-Identifier: GPL-3.0-or-later
//! Shared export inspection and publication for direct filesystems.
//! Reject protected roots and mappings with unverifiable backing ancestry.
//! Reinspect before publication; ordinary rename is not external CAS.

use super::{
    atomic::{FileStamp, WriteExpectation, WriteStage, atomic_write, inspect},
    failure, os_error,
    paths::{Dir, Identity, Name, normalized_absolute},
};
use crate::{
    api::{CoreError, ErrorCode, ExportDurability, ExportReceipt, Revision},
    ports::storage::{ExistingDestination, ExportAuthorization, ExportObservation},
};
use rustix::fs::{FileType, FsWord, fstatfs};
use std::{
    collections::BTreeSet,
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

const MAX_DIRECTORIES: usize = 100_000;
const MAX_DEPTH: usize = 128;
// Linux UAPI <linux/magic.h>. There is no distinct magic for fuse.portal.
const FUSE_SUPER_MAGIC: FsWord = 0x6573_5546;

pub(crate) struct ExportInspection {
    pub(crate) parent: Dir,
    pub(crate) name: Name,
    pub(crate) existing: Option<FileStamp>,
    path: PathBuf,
}

fn denied() -> CoreError {
    failure(ErrorCode::InvalidPath)
}

fn identity_key(identity: Identity) -> (u64, u64) {
    (identity.device, identity.inode)
}

fn fingerprint(path: &Path, identity: Identity) -> [u8; 32] {
    let mut bytes = b"rs-notes:export:v1\0".to_vec();
    bytes.extend_from_slice(&identity.device.to_be_bytes());
    bytes.extend_from_slice(&identity.inode.to_be_bytes());
    bytes.extend_from_slice(path.as_os_str().as_bytes());
    *Revision::of_bytes(&bytes).as_bytes()
}

fn collect(
    dir: &Dir,
    identities: &mut BTreeSet<(u64, u64)>,
    depth: usize,
) -> Result<(), CoreError> {
    if depth > MAX_DEPTH || identities.len() >= MAX_DIRECTORIES {
        return Err(denied());
    }
    if !identities.insert(identity_key(dir.identity())) {
        return Ok(());
    }
    for name in dir.names()? {
        let Some((_fd, stat)) = dir.entry(&name)? else {
            return Err(denied());
        };
        if FileType::from_raw_mode(stat.st_mode) == FileType::Directory {
            let child = dir.child(&name)?;
            if child.identity() != Identity::of(&stat) {
                return Err(denied());
            }
            collect(&child, identities, depth + 1)?;
        }
    }
    dir.revalidate()
}

/// Known roots include default, active and previously known libraries and
/// every private config/cache/state root. A nonexistent root remains a
/// protected lexical path. Existing protected directory identities are
/// collected to catch direct bind aliases of their descendants as well.
/// Any inaccessible/unverified existing root aborts inspection.
pub(crate) fn inspect_direct(
    path: &Path,
    protected: &[PathBuf],
) -> Result<ExportInspection, CoreError> {
    let path = normalized_absolute(path)?;
    let name = Name::new(path.file_name().ok_or_else(denied)?)?;
    let parent_path = path.parent().ok_or_else(denied)?;
    let parent = Dir::open_root(parent_path)?;
    // The documents portal may give a protected backing object a different
    // device/inode and hide its ancestors. Without a verified mapping, FUSE
    // identities cannot establish that a destination is outside protected data.
    // Test the open descriptors so aliases of the mount are covered too.
    let require_direct = |dir: &Dir| {
        if fstatfs(dir.fd()).map_err(os_error)?.f_type == FUSE_SUPER_MAGIC {
            return Err(failure(ErrorCode::UnsupportedFilesystem));
        }
        Ok(())
    };
    require_direct(&parent)?;
    let mut identities = BTreeSet::new();
    for root in protected {
        let root = normalized_absolute(root)?;
        if path.starts_with(&root) {
            return Err(denied());
        }
        match Dir::open_root(&root) {
            Ok(dir) => collect(&dir, &mut identities, 0)?,
            Err(error) if error.code == ErrorCode::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    for ancestor in parent_path.ancestors() {
        if ancestor == Path::new("/") {
            continue;
        }
        let dir = if ancestor == parent_path {
            parent.clone()
        } else {
            let dir = Dir::open_root(ancestor)?;
            require_direct(&dir)?;
            dir
        };
        if identities.contains(&identity_key(dir.identity())) {
            return Err(denied());
        }
        // Even a malformed manifest is not a safe basis for treating
        // this ancestor as external. Do not auto-repair or adopt it.
        if dir.entry(&Name::new("library.toml")?)?.is_some() {
            return Err(denied());
        }
    }
    let existing = inspect(&parent, &name)?.map(|file| file.stamp);
    parent.revalidate()?;
    Ok(ExportInspection {
        parent,
        name,
        existing,
        path,
    })
}

/// Shared note/draft publication. NoReplace is atomic even if an external
/// file appears after inspection. Confirmed overwrite is not external CAS.
pub(crate) fn publish(
    path: &Path,
    protected: &[PathBuf],
    authorization: &ExportAuthorization,
    bytes: &[u8],
    fault: impl FnMut(WriteStage) -> io::Result<()>,
) -> Result<ExportReceipt, CoreError> {
    let bytes_written = u64::try_from(bytes.len()).map_err(|_| failure(ErrorCode::InvalidInput))?;
    let checked = inspect_direct(path, protected)?;
    let expectation = match authorization {
        ExportAuthorization::NoReplace => {
            if checked.existing.is_some() {
                return Err(failure(ErrorCode::NameCollision));
            }
            WriteExpectation::NoReplace
        }
        ExportAuthorization::Confirmed(observation) => {
            if checked.observation() != *observation {
                return Err(failure(ErrorCode::ConfirmationStale));
            }
            WriteExpectation::Replace(
                checked
                    .existing
                    .ok_or_else(|| failure(ErrorCode::ConfirmationStale))?,
            )
        }
    };
    atomic_write(&checked.parent, &checked.name, bytes, expectation, fault)?;
    Ok(ExportReceipt {
        destination: checked.path,
        bytes_written,
        durability: ExportDurability::Durable,
    })
}

impl ExportInspection {
    pub(crate) fn observation(&self) -> ExportObservation {
        ExportObservation {
            path: self.path.clone(),
            parent_identity: fingerprint(&self.parent.native_path(), self.parent.identity()),
            existing: self.existing.as_ref().map(|stamp| ExistingDestination {
                revision: stamp.revision,
                identity: fingerprint(&self.path, stamp.identity),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Effect, OperationId};
    use std::{env, ffi::OsStr, fs, os::unix::fs::symlink, process::Command};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let base =
                env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from);
            let path = base.join(format!(
                "rs-notes-export-{}",
                OperationId::generate().unwrap()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn protects_private_known_and_recognizable_roots_without_active_library() {
        let fixture = Fixture::new();
        let state = fixture.0.join("state");
        let library = fixture.0.join("known");
        let other = fixture.0.join("other");
        let external = fixture.0.join("external");
        for path in [&state, &library, &other, &external] {
            fs::create_dir(path).unwrap();
        }
        fs::write(other.join("library.toml"), b"schema_version=1").unwrap();
        let protected = vec![
            state.clone(),
            library.clone(),
            fixture.0.join("absent-default"),
        ];
        for path in [
            state.join("export.md"),
            library.join("export.md"),
            other.join("export.md"),
            fixture.0.join("absent-default/export.md"),
        ] {
            assert!(inspect_direct(&path, &protected).is_err());
        }
        let path = external.join("export.md");
        let absent = inspect_direct(&path, &protected).unwrap().observation();
        assert!(absent.existing.is_none());
        fs::write(&path, b"existing").unwrap();
        let observed = inspect_direct(&path, &protected).unwrap().observation();
        assert_eq!(
            observed.existing.unwrap().revision,
            Revision::of_bytes(b"existing")
        );
        assert_eq!(fs::read(path).unwrap(), b"existing");
    }

    #[test]
    fn rejects_symlink_hardlink_and_unverifiable_protected_root() {
        let fixture = Fixture::new();
        let state = fixture.0.join("state");
        let external = fixture.0.join("external");
        fs::create_dir(&state).unwrap();
        fs::create_dir(&external).unwrap();
        fs::write(state.join("private"), b"keep").unwrap();
        symlink(&state, fixture.0.join("alias")).unwrap();
        fs::hard_link(state.join("private"), external.join("alias")).unwrap();
        assert!(
            inspect_direct(
                &fixture.0.join("alias/output"),
                std::slice::from_ref(&state)
            )
            .is_err()
        );
        assert!(inspect_direct(&external.join("alias"), std::slice::from_ref(&state)).is_err());
        assert!(inspect_direct(&external.join("output"), &[fixture.0.join("alias")]).is_err());
        assert_eq!(fs::read(state.join("private")).unwrap(), b"keep");
    }

    #[test]
    fn publishes_to_direct_paths_and_rejects_protected_destinations() {
        let fixture = Fixture::new();
        let state = fixture.0.join("state");
        fs::create_dir(&state).unwrap();
        let protected = [state.clone()];
        let external = fixture.0.join("output.md");
        let private = state.join("private.md");
        fs::write(&private, b"protected").unwrap();

        publish(
            &external,
            &protected,
            &ExportAuthorization::NoReplace,
            b"first",
            |_| Ok(()),
        )
        .unwrap();
        let prior = inspect_direct(&external, &protected).unwrap().observation();
        publish(
            &external,
            &protected,
            &ExportAuthorization::Confirmed(prior.clone()),
            b"second",
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read(&external).unwrap(), b"second");

        for authorization in [
            ExportAuthorization::NoReplace,
            ExportAuthorization::Confirmed(prior),
        ] {
            let error = publish(&private, &protected, &authorization, b"blocked", |_| {
                panic!("protected path reached staging")
            })
            .err()
            .expect("publication must be rejected");
            assert_eq!(
                (error.code, error.effect),
                (ErrorCode::InvalidPath, Effect::NoChange)
            );
        }
        assert_eq!(
            Revision::of_bytes(&fs::read(private).unwrap()),
            Revision::of_bytes(b"protected")
        );
    }

    struct TransientGrant(PathBuf);

    impl TransientGrant {
        fn export(path: &Path) -> Self {
            let output = Command::new("flatpak")
                .args(["document-export", "--transient", "--unique"])
                .arg(path)
                .output()
                .unwrap();
            assert!(output.status.success(), "synthetic document export failed");
            let bytes = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
            Self(PathBuf::from(OsStr::from_bytes(bytes)))
        }
    }

    impl Drop for TransientGrant {
        fn drop(&mut self) {
            let id = self.0.parent().and_then(Path::file_name).unwrap();
            let result = Command::new("flatpak")
                .args(["document-unexport", "--doc-id"])
                .arg(id)
                .status();
            if !std::thread::panicking() {
                assert!(
                    result.unwrap().success(),
                    "synthetic document unexport failed"
                );
            }
        }
    }

    #[test]
    #[ignore = "requires an actual host document portal and Flatpak CLI"]
    fn rejects_document_portal_directory_and_file_grants() {
        let fixture = Fixture::new();
        let managed = fixture.0.join("managed");
        let state = fixture.0.join("state");
        for root in [&managed, &state] {
            fs::create_dir(root).unwrap();
            fs::write(root.join("protected.md"), b"synthetic protected body\n").unwrap();
        }
        fs::write(managed.join("library.toml"), b"schema_version=1").unwrap();

        for root in [&managed, &state] {
            let direct = root.join("protected.md");
            let before = Revision::of_bytes(&fs::read(&direct).unwrap());
            let directory = TransientGrant::export(root);
            let file = TransientGrant::export(&direct);
            let protected = [managed.clone(), state.clone()];
            for alias in [file.0.clone(), directory.0.join("protected.md")] {
                assert_eq!(Revision::of_bytes(&fs::read(&alias).unwrap()), before);
                let error = inspect_direct(&alias, &protected)
                    .err()
                    .expect("unverified alias was accepted");
                assert_eq!(
                    (error.code, error.effect),
                    (ErrorCode::UnsupportedFilesystem, Effect::NoChange)
                );

                // Model a matching observation from a caller predating the guard.
                let parent = Dir::open_root(alias.parent().unwrap()).unwrap();
                let name = Name::new(alias.file_name().unwrap()).unwrap();
                let prior = ExportInspection {
                    existing: Some(inspect(&parent, &name).unwrap().unwrap().stamp),
                    parent,
                    name,
                    path: alias.clone(),
                }
                .observation();
                for authorization in [
                    ExportAuthorization::NoReplace,
                    ExportAuthorization::Confirmed(prior),
                ] {
                    let error = publish(&alias, &protected, &authorization, b"blocked", |_| {
                        panic!("portal alias reached staging")
                    })
                    .err()
                    .expect("publication must be rejected");
                    assert_eq!(
                        (error.code, error.effect),
                        (ErrorCode::UnsupportedFilesystem, Effect::NoChange)
                    );
                }
                assert_eq!(Revision::of_bytes(&fs::read(&direct).unwrap()), before);
            }
            let absent = directory.0.join("absent.md");
            let error = publish(
                &absent,
                &protected,
                &ExportAuthorization::NoReplace,
                b"blocked",
                |_| panic!("portal alias reached staging"),
            )
            .err()
            .expect("publication must be rejected");
            assert_eq!(
                (error.code, error.effect),
                (ErrorCode::UnsupportedFilesystem, Effect::NoChange)
            );
            assert!(!root.join("absent.md").exists());
        }
    }

    #[test]
    fn publication_faults_preserve_old_bytes_or_report_uncertainty() {
        let fixture = Fixture::new();
        let path = fixture.0.join("result.md");
        fs::write(&path, b"old").unwrap();
        let prior = inspect_direct(&path, &[]).unwrap().observation();
        let result = publish(
            &path,
            &[],
            &ExportAuthorization::Confirmed(prior),
            b"new",
            |stage| {
                if stage == WriteStage::BeforeRename {
                    Err(io::Error::other("synthetic prepublication fault"))
                } else {
                    Ok(())
                }
            },
        );
        assert!(matches!(result, Err(error) if error.effect == Effect::NoChange));
        assert_eq!(fs::read(&path).unwrap(), b"old");
        let prior = inspect_direct(&path, &[]).unwrap().observation();
        let result = publish(
            &path,
            &[],
            &ExportAuthorization::Confirmed(prior),
            b"new",
            |stage| {
                if stage == WriteStage::BeforeDirectorySync {
                    Err(io::Error::other("synthetic postpublication fault"))
                } else {
                    Ok(())
                }
            },
        );
        assert!(
            matches!(result, Err(error) if error.code == ErrorCode::OutcomeUncertain && error.effect == Effect::Unknown)
        );
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }
}
