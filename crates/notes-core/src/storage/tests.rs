// SPDX-License-Identifier: GPL-3.0-or-later
//! Synthetic disposable roots only. Normal CI exercises the primitives;
//! the G3A reference-host run supplies a verified ext4 root and distinct
//! device explicitly, and captures process-lock evidence.
use super::atomic::*;
use super::lock::StableLock;
use super::paths::{Dir, Name, XdgPaths};
use crate::domain::{LibraryId, OperationId, Revision};
use crate::error::{CoreError, Effect, ErrorCode};
use rustix::fs::{self as rfs, Mode};
use std::{
    env, fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        Self::at(&env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from))
    }
    fn at(base: &Path) -> Self {
        let path = base.join(format!(
            "rs-notes-core003-{}",
            OperationId::generate().unwrap()
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        fs::write(
            path.join(".fixture-marker"),
            b"CORE-003 synthetic fixture\n",
        )
        .unwrap();
        Self(path)
    }
    fn root(&self) -> Dir {
        Dir::open_root(&self.0).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        // The unique directory was exclusively created by this test.
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn name(value: &str) -> Name {
    Name::new(value).unwrap()
}
fn write(dir: &Dir, name: &Name, bytes: &[u8]) -> FileStamp {
    atomic_write(dir, name, bytes, WriteExpectation::NoReplace, |_| Ok(())).unwrap()
}
fn err<T>(result: Result<T, CoreError>, expected: ErrorCode) -> CoreError {
    match result {
        Err(error) => {
            assert_eq!(error.code, expected);
            error
        }
        Ok(_) => panic!("expected {expected:?}"),
    }
}
fn injected() -> io::Error {
    io::Error::other("synthetic fault")
}
fn assert_no_stages(path: &Path) {
    assert!(!fs::read_dir(path).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".rs-notes-stage-")
    }));
}

#[test]
fn xdg_absolute_paths_and_invalid_environment_fallbacks() {
    let xdg = XdgPaths::resolve(
        Some("/home/fixture".into()),
        Some("relative".into()),
        Some("/sandbox/config".into()),
        Some("".into()),
        Some("/sandbox/cache".into()),
    )
    .unwrap();
    assert_eq!(
        xdg.default_library(),
        Path::new("/home/fixture/.local/share/rs-notes/library")
    );
    assert_eq!(
        xdg.settings(),
        Path::new("/sandbox/config/rs-notes/settings.toml")
    );
    assert_eq!(xdg.state, Path::new("/home/fixture/.local/state/rs-notes"));
    let id: LibraryId = "751b5471-13df-4c96-bd19-8b1287facdb5".parse().unwrap();
    assert_eq!(
        xdg.index(id),
        Path::new("/sandbox/cache/rs-notes/751b5471-13df-4c96-bd19-8b1287facdb5/index.sqlite3")
    );
    err(
        XdgPaths::resolve(None, None, None, None, None),
        ErrorCode::InvalidPath,
    );
}

#[test]
fn names_and_traversal_reject_invalid_paths_without_following_symlinks() {
    for invalid in ["", ".", "..", "a/b", "/tmp", "x\0y"] {
        err(Name::new(invalid), ErrorCode::InvalidPath);
    }
    let fixture = Fixture::new();
    let outside = Fixture::new();
    fs::write(outside.0.join("secret"), b"untouched").unwrap();
    symlink(&outside.0, fixture.0.join("alias")).unwrap();
    symlink(outside.0.join("secret"), fixture.0.join("file-alias")).unwrap();
    let root = fixture.root();
    assert!(root.child(&name("alias")).is_err());
    assert!(Dir::open_root(&fixture.0.join("alias")).is_err());
    err(
        Dir::open_root(&fixture.0.join("../")),
        ErrorCode::InvalidPath,
    );
    err(inspect(&root, &name("file-alias")), ErrorCode::InvalidPath);
    assert!(
        atomic_write(
            &root,
            &name("file-alias"),
            b"bad",
            WriteExpectation::NoReplace,
            |_| Ok(())
        )
        .is_err()
    );
    assert_eq!(fs::read(outside.0.join("secret")).unwrap(), b"untouched");
}

#[test]
fn special_files_and_hardlink_aliases_are_rejected_without_io() {
    let fixture = Fixture::new();
    let root = fixture.root();
    rfs::mkfifoat(root.fd(), "fifo", Mode::RUSR | Mode::WUSR).unwrap();
    err(inspect(&root, &name("fifo")), ErrorCode::InvalidPath);
    fs::write(fixture.0.join("original"), b"original").unwrap();
    fs::hard_link(fixture.0.join("original"), fixture.0.join("alias")).unwrap();
    err(inspect(&root, &name("alias")), ErrorCode::InvalidPath);
    err(inspect(&root, &name("original")), ErrorCode::InvalidPath);
}

#[test]
fn directory_identity_and_private_new_ancestor_sync() {
    let fixture = Fixture::new();
    let root = fixture.root();
    let parent = root.create_child(&name("parent")).unwrap();
    let nested = parent.create_child(&name("nested")).unwrap();
    assert_eq!(
        fs::metadata(fixture.0.join("parent/nested"))
            .unwrap()
            .mode()
            & 0o777,
        0o700
    );
    err(root.create_child(&name("parent")), ErrorCode::NameCollision);
    fs::rename(fixture.0.join("parent"), fixture.0.join("moved")).unwrap();
    fs::create_dir(fixture.0.join("parent")).unwrap();
    fs::create_dir(fixture.0.join("parent/nested")).unwrap();
    err(nested.revalidate(), ErrorCode::RevisionConflict);
    err(
        atomic_write(
            &nested,
            &name("new"),
            b"bad",
            WriteExpectation::NoReplace,
            |_| Ok(()),
        ),
        ErrorCode::RevisionConflict,
    );
    assert!(!fixture.0.join("moved/nested/new").exists());
    assert!(!fixture.0.join("parent/nested/new").exists());
}

#[test]
fn no_replace_and_replace_publish_complete_bytes_and_preserve_modes() {
    let fixture = Fixture::new();
    let root = fixture.root();
    let target = name("note.md");
    let old = write(&root, &target, b"old\r\n");
    assert_eq!(old.revision, Revision::of_bytes(b"old\r\n"));
    assert_eq!(
        fs::metadata(fixture.0.join("note.md")).unwrap().mode() & 0o777,
        0o600
    );
    err(
        atomic_write(
            &root,
            &target,
            b"collision",
            WriteExpectation::NoReplace,
            |_| Ok(()),
        ),
        ErrorCode::NameCollision,
    );
    fs::set_permissions(fixture.0.join("note.md"), fs::Permissions::from_mode(0o640)).unwrap();
    let current = inspect(&root, &target).unwrap().unwrap();
    let next = atomic_write(
        &root,
        &target,
        b"new complete",
        WriteExpectation::Replace(current.stamp),
        |_| Ok(()),
    )
    .unwrap();
    assert_ne!(old.identity, next.identity);
    assert_eq!(
        inspect(&root, &target).unwrap().unwrap().bytes,
        b"new complete"
    );
    assert_eq!(
        fs::metadata(fixture.0.join("note.md")).unwrap().mode() & 0o777,
        0o640
    );
    err(
        atomic_write(
            &root,
            &target,
            b"stale",
            WriteExpectation::Replace(old),
            |_| Ok(()),
        ),
        ErrorCode::RevisionConflict,
    );
    assert_no_stages(&fixture.0);
}

#[test]
fn every_prepublication_fault_preserves_old_authoritative_bytes() {
    for stage in [
        WriteStage::BeforeStage,
        WriteStage::BeforeWrite,
        WriteStage::AfterWrite,
        WriteStage::BeforeFileSync,
        WriteStage::AfterFileSync,
        WriteStage::BeforeRecheck,
        WriteStage::BeforeRename,
    ] {
        let fixture = Fixture::new();
        let root = fixture.root();
        let target = name("note.md");
        let old = write(&root, &target, b"old complete");
        let result = atomic_write(
            &root,
            &target,
            b"new complete",
            WriteExpectation::Replace(old.clone()),
            |at| if at == stage { Err(injected()) } else { Ok(()) },
        );
        let error = err(result, ErrorCode::IoFailure);
        assert_eq!(error.effect, Effect::NoChange, "{stage:?}");
        let observed = inspect(&root, &target).unwrap().unwrap();
        assert_eq!(observed.bytes, b"old complete");
        assert!(observed.stamp == old);
        assert_no_stages(&fixture.0);
    }
}

#[test]
fn postpublication_faults_are_unknown_not_durable_acknowledgements() {
    for stage in [
        WriteStage::AfterRename,
        WriteStage::BeforeDirectorySync,
        WriteStage::AfterDirectorySync,
    ] {
        let fixture = Fixture::new();
        let root = fixture.root();
        let target = name("note.md");
        let old = write(&root, &target, b"old complete");
        let result = atomic_write(
            &root,
            &target,
            b"new complete",
            WriteExpectation::Replace(old),
            |at| if at == stage { Err(injected()) } else { Ok(()) },
        );
        let error = err(result, ErrorCode::OutcomeUncertain);
        assert_eq!(error.effect, Effect::Unknown);
        assert_eq!(
            inspect(&root, &target).unwrap().unwrap().bytes,
            b"new complete"
        );
        assert_no_stages(&fixture.0);
    }
}

#[test]
fn target_appearing_after_recheck_cannot_be_overwritten() {
    let fixture = Fixture::new();
    let root = fixture.root();
    let target = name("export.md");
    let result = atomic_write(
        &root,
        &target,
        b"ours",
        WriteExpectation::NoReplace,
        |stage| {
            if stage == WriteStage::BeforeRename {
                fs::write(fixture.0.join("export.md"), b"external")?;
            }
            Ok(())
        },
    );
    let error = err(result, ErrorCode::NameCollision);
    assert_eq!(error.effect, Effect::NoChange);
    assert_eq!(fs::read(fixture.0.join("export.md")).unwrap(), b"external");
    assert_no_stages(&fixture.0);
}

#[test]
fn replace_rechecks_revision_and_inode_not_just_file_name() {
    let fixture = Fixture::new();
    let root = fixture.root();
    let target = name("note.md");
    let old = write(&root, &target, b"old");
    let result = atomic_write(
        &root,
        &target,
        b"ours",
        WriteExpectation::Replace(old),
        |stage| {
            if stage == WriteStage::BeforeRecheck {
                fs::rename(fixture.0.join("note.md"), fixture.0.join("saved-old"))?;
                fs::write(fixture.0.join("note.md"), b"old")?;
            }
            Ok(())
        },
    );
    err(result, ErrorCode::RevisionConflict);
    assert_eq!(fs::read(fixture.0.join("note.md")).unwrap(), b"old");
    assert_eq!(fs::read(fixture.0.join("saved-old")).unwrap(), b"old");
    assert_no_stages(&fixture.0);
    let current = inspect(&root, &target).unwrap().unwrap();
    let result = atomic_write(
        &root,
        &target,
        b"ours",
        WriteExpectation::Replace(current.stamp),
        |stage| {
            if stage == WriteStage::BeforeRecheck {
                fs::write(fixture.0.join("note.md"), b"changed")?;
            }
            Ok(())
        },
    );
    err(result, ErrorCode::RevisionConflict);
    assert_eq!(fs::read(fixture.0.join("note.md")).unwrap(), b"changed");
    assert_no_stages(&fixture.0);
}

#[test]
fn substituted_stage_is_never_deleted_or_published() {
    let fixture = Fixture::new();
    let root = fixture.root();
    let target = name("note.md");
    let old = write(&root, &target, b"old");
    let result = atomic_write(
        &root,
        &target,
        b"ours",
        WriteExpectation::Replace(old),
        |stage| {
            if stage == WriteStage::BeforeRename {
                let temp = fs::read_dir(&fixture.0)?
                    .find_map(|entry| {
                        let entry = entry.ok()?;
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with(".rs-notes-stage-")
                            .then(|| entry.path())
                    })
                    .ok_or_else(injected)?;
                fs::rename(&temp, fixture.0.join("original-stage"))?;
                fs::write(temp, b"unowned replacement")?;
            }
            Ok(())
        },
    );
    let error = err(result, ErrorCode::RevisionConflict);
    assert_eq!(error.recovery, crate::error::RecoveryHint::ReopenLibrary);
    assert_eq!(fs::read(fixture.0.join("note.md")).unwrap(), b"old");
    assert_eq!(fs::read(fixture.0.join("original-stage")).unwrap(), b"ours");
    let remaining = fs::read_dir(&fixture.0)
        .unwrap()
        .find_map(|entry| {
            let entry = entry.unwrap();
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".rs-notes-stage-")
                .then(|| entry.path())
        })
        .unwrap();
    assert_eq!(fs::read(remaining).unwrap(), b"unowned replacement");
}

#[test]
fn same_filesystem_moves_are_no_replace_and_preserve_identity() {
    let fixture = Fixture::new();
    let root = fixture.root();
    let source = root.create_child(&name("source")).unwrap();
    let destination = root.create_child(&name("destination")).unwrap();
    let target = name("note.md");
    let old = write(&source, &target, b"body\r\n");
    write(&destination, &target, b"collision");
    err(
        move_file(&source, &target, &old, &destination, &target),
        ErrorCode::NameCollision,
    );
    let moved_name = name("moved.md");
    let moved = move_file(&source, &target, &old, &destination, &moved_name).unwrap();
    assert_eq!(old.identity, moved.identity);
    assert_eq!(old.revision, moved.revision);
    assert!(inspect(&source, &target).unwrap().is_none());
    assert_eq!(
        inspect(&destination, &target).unwrap().unwrap().bytes,
        b"collision"
    );
    assert_eq!(
        inspect(&destination, &moved_name).unwrap().unwrap().bytes,
        b"body\r\n"
    );
    let child = source.create_child(&name("child")).unwrap();
    let inner = child.create_child(&name("inner")).unwrap();
    err(
        move_directory(&source, &name("child"), &child, &inner, &name("cycle")),
        ErrorCode::FolderCycle,
    );
    let moved = move_directory(
        &source,
        &name("child"),
        &child,
        &destination,
        &name("child"),
    )
    .unwrap();
    assert_eq!(moved.identity(), child.identity());
    assert!(child.revalidate().is_err());
    assert!(moved.child(&name("inner")).is_ok());
}

#[test]
fn cross_device_move_rejected_without_copy_delete_fallback() {
    let fixture = Fixture::new();
    let explicit = env::var_os("RS_NOTES_CROSS_DEVICE_ROOT");
    let alternate = explicit
        .clone()
        .map_or_else(|| PathBuf::from("/dev/shm"), PathBuf::from);
    if !alternate.is_dir()
        || fs::metadata(&alternate).unwrap().dev() == fs::metadata(&fixture.0).unwrap().dev()
    {
        assert!(
            explicit.is_none(),
            "explicit cross-device root must be a different device"
        );
        eprintln!(
            "CORE003 cross-device fixture unavailable; reference-host run must supply distinct device"
        );
        return;
    }
    let other = Fixture::at(&alternate);
    let source = fixture.root();
    let destination = other.root();
    let target = name("note.md");
    let stamp = write(&source, &target, b"retain");
    err(
        move_file(&source, &target, &stamp, &destination, &target),
        ErrorCode::UnsupportedFilesystem,
    );
    assert_eq!(inspect(&source, &target).unwrap().unwrap().bytes, b"retain");
    assert!(inspect(&destination, &target).unwrap().is_none());
    eprintln!("CORE003 cross-device rejection verified: distinct source and destination devices");
}

#[test]
fn stable_lock_blocks_independent_process_and_keeps_inode_on_release() {
    let fixture = Fixture::new();
    let root = fixture.root();
    let control = root.create_child(&name(".rs-notes")).unwrap();
    let lock = StableLock::acquire(&control).unwrap();
    let path = fixture.0.join(".rs-notes/lock");
    let initial = fs::metadata(&path).unwrap();
    assert_eq!(initial.mode() & 0o777, 0o600);
    lock.check().unwrap();
    err(StableLock::acquire(&control), ErrorCode::LibraryLocked);
    let invoke = |expected: &str| {
        let output = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "storage::tests::process_lock_probe",
                "--ignored",
                "--nocapture",
            ])
            .env("RS_NOTES_LOCK_FIXTURE", &fixture.0)
            .env("RS_NOTES_LOCK_EXPECTED", expected)
            .output()
            .unwrap();
        assert!(output.status.success(), "child lock fixture failed");
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "child fixture did not execute"
        );
    };
    invoke("blocked");
    drop(lock);
    invoke("available");
    let next = StableLock::acquire(&control).unwrap();
    next.check().unwrap();
    assert_eq!(fs::metadata(&path).unwrap().ino(), initial.ino());
    fs::rename(&path, fixture.0.join(".rs-notes/old-lock")).unwrap();
    fs::write(&path, b"replacement").unwrap();
    err(next.check(), ErrorCode::RevisionConflict);
    eprintln!("CORE003 independent-process contention, release and stable inode verified");
}

#[test]
#[ignore = "child-only fixture invoked explicitly by stable_lock_blocks_independent_process_and_keeps_inode_on_release"]
fn process_lock_probe() {
    let path = PathBuf::from(env::var_os("RS_NOTES_LOCK_FIXTURE").expect("parent test fixture"));
    assert!(
        path.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("rs-notes-core003-")
    );
    assert_eq!(
        fs::read(path.join(".fixture-marker")).unwrap(),
        b"CORE-003 synthetic fixture\n"
    );
    assert!(path.join(".rs-notes/lock").is_file());
    let control = Dir::open_root(&path)
        .unwrap()
        .child(&name(".rs-notes"))
        .unwrap();
    match env::var("RS_NOTES_LOCK_EXPECTED").unwrap().as_str() {
        "blocked" => {
            err(StableLock::acquire(&control), ErrorCode::LibraryLocked);
        }
        "available" => {
            StableLock::acquire(&control).unwrap().check().unwrap();
        }
        _ => panic!("invalid child expectation"),
    }
}

#[test]
fn modified_synced_stage_is_not_published_or_discarded() {
    let fixture = Fixture::new();
    let root = fixture.root();
    let target = name("note.md");
    let old = write(&root, &target, b"old");
    let result = atomic_write(
        &root,
        &target,
        b"ours",
        WriteExpectation::Replace(old),
        |stage| {
            if stage == WriteStage::BeforeRename {
                let path = fs::read_dir(&fixture.0)?
                    .find_map(|entry| {
                        let entry = entry.ok()?;
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with(".rs-notes-stage-")
                            .then(|| entry.path())
                    })
                    .ok_or_else(injected)?;
                fs::write(path, b"externally modified stage")?;
            }
            Ok(())
        },
    );
    let error = err(result, ErrorCode::RevisionConflict);
    assert_eq!(error.effect, Effect::NoChange);
    assert_eq!(error.recovery, crate::error::RecoveryHint::ReopenLibrary);
    assert_eq!(inspect(&root, &target).unwrap().unwrap().bytes, b"old");
    let stage = fs::read_dir(&fixture.0)
        .unwrap()
        .find_map(|entry| {
            let entry = entry.unwrap();
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".rs-notes-stage-")
                .then(|| entry.path())
        })
        .unwrap();
    assert_eq!(fs::read(stage).unwrap(), b"externally modified stage");
}

#[test]
fn generic_publication_cannot_replace_or_move_stable_lock() {
    let fixture = Fixture::new();
    let root = fixture.root();
    let control = root.create_child(&name(".rs-notes")).unwrap();
    let lock = StableLock::acquire(&control).unwrap();
    let target = name("lock");
    let old = inspect(&control, &target).unwrap().unwrap();
    err(
        atomic_write(
            &control,
            &target,
            b"replacement",
            WriteExpectation::Replace(old.stamp.clone()),
            |_| Ok(()),
        ),
        ErrorCode::InvalidPath,
    );
    err(
        move_file(&control, &target, &old.stamp, &root, &name("moved")),
        ErrorCode::InvalidPath,
    );
    err(
        move_directory(&root, &name(".rs-notes"), &control, &root, &name("moved")),
        ErrorCode::InvalidPath,
    );
    lock.check().unwrap();
    assert_eq!(
        inspect(&control, &target).unwrap().unwrap().stamp.identity,
        old.stamp.identity
    );
}
