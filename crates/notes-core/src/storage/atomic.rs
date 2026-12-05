// SPDX-License-Identifier: GPL-3.0-or-later
//! Atomic publication and no-replace moves. A successful receipt follows
//! file and parent-directory sync; failures after publication are uncertain.
use super::paths::{Dir, Identity, Name, open_regular, regular, same_stat};
use super::{failure, io_error, os_error, rename_error, uncertain};
use crate::domain::{OperationId, Revision};
use crate::error::{CoreError, Effect, ErrorCode, RecoveryHint};
use rustix::fs::{self, AtFlags, Mode, OFlags, RenameFlags, Stat};
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct FileStamp {
    parent: Identity,
    name: Name,
    pub(crate) identity: Identity,
    pub(crate) revision: Revision,
    mode: Mode,
    size: i64,
    modified: (i64, u64),
    changed: (i64, u64),
}

impl FileStamp {
    pub(super) fn is_private(&self) -> bool {
        self.mode == (Mode::RUSR | Mode::WUSR)
    }

    fn new(parent: &Dir, name: &Name, stat: &Stat, revision: Revision) -> Self {
        Self {
            parent: parent.identity(),
            name: name.clone(),
            identity: Identity::of(stat),
            revision,
            mode: Mode::from_raw_mode(stat.st_mode),
            size: stat.st_size,
            modified: (stat.st_mtime, stat.st_mtime_nsec),
            changed: (stat.st_ctime, stat.st_ctime_nsec),
        }
    }
}

pub(crate) struct FileSnapshot {
    pub(crate) bytes: Vec<u8>,
    pub(crate) stamp: FileStamp,
}

pub(crate) fn inspect(dir: &Dir, name: &Name) -> Result<Option<FileSnapshot>, CoreError> {
    let Some((fd, before)) = open_regular(dir, name, OFlags::RDONLY)? else {
        return Ok(None);
    };
    let mut file = File::from(fd);
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(io_error)?;
    let after = fs::fstat(&file).map_err(os_error)?;
    regular(&after)?;
    dir.revalidate()?;
    let Some((_current_fd, current)) = dir.entry(name)? else {
        return Err(failure(ErrorCode::RevisionConflict));
    };
    if !same_stat(&before, &after)
        || !same_stat(&after, &current)
        || u64::try_from(after.st_size).ok() != u64::try_from(bytes.len()).ok()
    {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    let stamp = FileStamp::new(dir, name, &after, Revision::of_bytes(&bytes));
    Ok(Some(FileSnapshot { bytes, stamp }))
}

#[derive(Clone)]
pub(crate) enum WriteExpectation {
    NoReplace,
    Replace(FileStamp),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WriteStage {
    BeforeStage,
    BeforeWrite,
    AfterWrite,
    BeforeFileSync,
    AfterFileSync,
    BeforeRecheck,
    BeforeRename,
    AfterRename,
    BeforeDirectorySync,
    AfterDirectorySync,
}

fn check_expected(dir: &Dir, name: &Name, expected: &WriteExpectation) -> Result<(), CoreError> {
    dir.revalidate()?;
    match expected {
        WriteExpectation::NoReplace => {
            if dir.entry(name)?.is_some() {
                return Err(failure(ErrorCode::NameCollision));
            }
        }
        WriteExpectation::Replace(stamp) => {
            if stamp.parent != dir.identity() || &stamp.name != name {
                return Err(failure(ErrorCode::RevisionConflict));
            }
            let observed =
                inspect(dir, name)?.ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
            if observed.stamp != *stamp {
                return Err(failure(ErrorCode::RevisionConflict));
            }
        }
    }
    Ok(())
}

struct Staged {
    name: Name,
    identity: Identity,
    file: File,
    synced: Option<Stat>,
}

impl Staged {
    fn create(dir: &Dir) -> Result<Self, CoreError> {
        let name = Name::new(format!(".rs-notes-stage-{}", OperationId::generate()?))?;
        dir.revalidate()?;
        let fd = dir
            .open_entry(
                &name,
                OFlags::RDWR | OFlags::CREATE | OFlags::EXCL,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(os_error)?;
        let stat = fs::fstat(&fd).map_err(|error| {
            let mut error = os_error(error);
            // Without an identity, never attempt to unlink the path.
            error.recovery = RecoveryHint::ReopenLibrary;
            error
        })?;
        regular(&stat)?;
        Ok(Self {
            name,
            identity: Identity::of(&stat),
            file: File::from(fd),
            synced: None,
        })
    }

    fn verify(&self, dir: &Dir) -> Result<Stat, CoreError> {
        dir.revalidate()?;
        let stat = fs::fstat(&self.file).map_err(os_error)?;
        regular(&stat)?;
        let Some((_held, current)) = dir.entry(&self.name)? else {
            return Err(failure(ErrorCode::RevisionConflict));
        };
        if Identity::of(&stat) != self.identity || !same_stat(&stat, &current) {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        Ok(stat)
    }

    fn verify_contents(&mut self, dir: &Dir, bytes: &[u8]) -> Result<Stat, CoreError> {
        let before = self.verify(dir)?;
        self.file.rewind().map_err(io_error)?;
        let mut buffer = [0_u8; 8192];
        for chunk in bytes.chunks(buffer.len()) {
            let actual = &mut buffer[..chunk.len()];
            self.file.read_exact(actual).map_err(io_error)?;
            if actual != chunk {
                return Err(failure(ErrorCode::RevisionConflict));
            }
        }
        if self.file.read(&mut buffer[..1]).map_err(io_error)? != 0 {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        let after = self.verify(dir)?;
        if !same_stat(&before, &after) {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        Ok(after)
    }

    fn verify_synced(&self, dir: &Dir) -> Result<(), CoreError> {
        let current = self.verify(dir)?;
        if self
            .synced
            .as_ref()
            .is_none_or(|expected| !same_stat(expected, &current))
        {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        Ok(())
    }

    fn discard(&self, dir: &Dir) -> Result<(), CoreError> {
        // Do not remove a substituted temp or an object under a detached
        // parent; leave ambiguous evidence for explicit reconciliation.
        let current = self.verify(dir)?;
        if self
            .synced
            .as_ref()
            .is_some_and(|expected| !same_stat(expected, &current))
        {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        fs::unlinkat(dir.fd(), self.name.as_os_str(), AtFlags::empty()).map_err(os_error)?;
        dir.sync()?;
        Ok(())
    }

    fn prepublication_failure(&self, dir: &Dir, mut error: CoreError) -> CoreError {
        if self.discard(dir).is_err() {
            error.recovery = RecoveryHint::ReopenLibrary;
        }
        error
    }
}

/// Fault hook is a private deterministic test seam, not a second writer.
/// Production callers supply |_| Ok(()). All stage errors before rename
/// are NoChange to the authoritative object; after rename, Unknown until
/// an explicit reread/reconciliation. Never retry a failed rename blindly.
pub(crate) fn atomic_write(
    dir: &Dir,
    name: &Name,
    bytes: &[u8],
    expected: WriteExpectation,
    mut fault: impl FnMut(WriteStage) -> io::Result<()>,
) -> Result<FileStamp, CoreError> {
    dir.mutable_name(name)?;
    check_expected(dir, name, &expected)?;
    fault(WriteStage::BeforeStage).map_err(io_error)?;
    let mut staged = Staged::create(dir)?;
    let prepublication = (|| {
        fault(WriteStage::BeforeWrite).map_err(io_error)?;
        staged.file.write_all(bytes).map_err(io_error)?;
        fault(WriteStage::AfterWrite).map_err(io_error)?;
        // Preserve ordinary existing permission bits, never special bits.
        let mode = match &expected {
            WriteExpectation::NoReplace => Mode::RUSR | Mode::WUSR,
            WriteExpectation::Replace(stamp) => stamp.mode & (Mode::RWXU | Mode::RWXG | Mode::RWXO),
        };
        fs::fchmod(&staged.file, mode).map_err(os_error)?;
        fault(WriteStage::BeforeFileSync).map_err(io_error)?;
        let verified = staged.verify_contents(dir, bytes)?;
        // Bind the complete checked stage to the synced inode/metadata.
        staged.synced = Some(verified);
        fs::fsync(&staged.file).map_err(os_error)?;
        staged.verify_synced(dir)?;
        fault(WriteStage::AfterFileSync).map_err(io_error)?;
        fault(WriteStage::BeforeRecheck).map_err(io_error)?;
        check_expected(dir, name, &expected)?;
        staged.verify_synced(dir)?;
        fault(WriteStage::BeforeRename).map_err(io_error)?;
        // Revalidate the source stage and parent immediately before rename.
        // NoReplace remains atomic even if destination appeared meanwhile.
        staged.verify_synced(dir)?;
        Ok(())
    })();
    if let Err(error) = prepublication {
        return Err(staged.prepublication_failure(dir, error));
    }

    let published = match expected {
        WriteExpectation::NoReplace => fs::renameat_with(
            dir.fd(),
            staged.name.as_os_str(),
            dir.fd(),
            name.as_os_str(),
            RenameFlags::NOREPLACE,
        ),
        WriteExpectation::Replace(_) => fs::renameat(
            dir.fd(),
            staged.name.as_os_str(),
            dir.fd(),
            name.as_os_str(),
        ),
    };
    if let Err(errno) = published {
        let error = rename_error(errno);
        if error.effect == Effect::Unknown {
            return Err(error);
        }
        return Err(staged.prepublication_failure(dir, error));
    }

    let finish = (|| {
        fault(WriteStage::AfterRename).map_err(io_error)?;
        fault(WriteStage::BeforeDirectorySync).map_err(io_error)?;
        dir.sync()?;
        fault(WriteStage::AfterDirectorySync).map_err(io_error)?;
        let current = inspect(dir, name)?.ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
        if current.stamp.identity != staged.identity
            || current.stamp.revision != Revision::of_bytes(bytes)
        {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        Ok(current.stamp)
    })();
    finish.map_err(uncertain)
}

fn same_root(source: &Dir, destination: &Dir) -> Result<(), CoreError> {
    if source.identity().device != destination.identity().device {
        return Err(failure(ErrorCode::UnsupportedFilesystem));
    }
    if source.root_identity() != destination.root_identity() {
        return Err(failure(ErrorCode::InvalidPath));
    }
    source.revalidate()?;
    destination.revalidate()?;
    Ok(())
}

fn sync_move(source: &Dir, destination: &Dir) -> Result<(), CoreError> {
    destination.sync()?;
    if source.identity() != destination.identity() {
        source.sync()?;
    }
    source.revalidate()?;
    destination.revalidate()?;
    Ok(())
}

pub(crate) fn move_file(
    source: &Dir,
    name: &Name,
    expected: &FileStamp,
    destination: &Dir,
    new_name: &Name,
) -> Result<FileStamp, CoreError> {
    same_root(source, destination)?;
    source.mutable_name(name)?;
    destination.mutable_name(new_name)?;
    check_expected(source, name, &WriteExpectation::Replace(expected.clone()))?;
    check_expected(destination, new_name, &WriteExpectation::NoReplace)?;
    source.revalidate()?;
    destination.revalidate()?;
    fs::renameat_with(
        source.fd(),
        name.as_os_str(),
        destination.fd(),
        new_name.as_os_str(),
        RenameFlags::NOREPLACE,
    )
    .map_err(rename_error)?;
    let finish = (|| {
        sync_move(source, destination)?;
        if source.entry(name)?.is_some() {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        let snapshot =
            inspect(destination, new_name)?.ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
        if snapshot.stamp.identity != expected.identity
            || snapshot.stamp.revision != expected.revision
        {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        Ok(snapshot.stamp)
    })();
    finish.map_err(uncertain)
}

pub(crate) fn move_directory(
    source: &Dir,
    name: &Name,
    expected: &Dir,
    destination: &Dir,
    new_name: &Name,
) -> Result<Dir, CoreError> {
    same_root(source, destination)?;
    source.mutable_name(name)?;
    destination.mutable_name(new_name)?;
    if name.as_os_str() == ".rs-notes" || new_name.as_os_str() == ".rs-notes" {
        return Err(failure(ErrorCode::InvalidPath));
    }
    expected.revalidate()?;
    let child = source.child(name)?;
    if child.identity() != expected.identity() {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    if destination.includes(child.identity()) {
        return Err(failure(ErrorCode::FolderCycle));
    }
    check_expected(destination, new_name, &WriteExpectation::NoReplace)?;
    source.revalidate()?;
    destination.revalidate()?;
    child.revalidate()?;
    fs::renameat_with(
        source.fd(),
        name.as_os_str(),
        destination.fd(),
        new_name.as_os_str(),
        RenameFlags::NOREPLACE,
    )
    .map_err(rename_error)?;
    let finish = (|| {
        let moved = destination.child(new_name)?;
        if moved.identity() != child.identity() || source.entry(name)?.is_some() {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        moved.sync()?;
        sync_move(source, destination)?;
        Ok(moved)
    })();
    finish.map_err(uncertain)
}

/// Remove only a caller-identified regular file with exact observed stamp.
/// Journal/recovery callers establish ownership and authorization first.
pub(super) fn remove_verified(
    dir: &Dir,
    name: &Name,
    expected: &FileStamp,
) -> Result<(), CoreError> {
    dir.mutable_name(name)?;
    check_expected(dir, name, &WriteExpectation::Replace(expected.clone()))?;
    fs::unlinkat(dir.fd(), name.as_os_str(), AtFlags::empty()).map_err(rename_error)?;
    let result = (|| {
        dir.sync()?;
        dir.revalidate()?;
        if dir.entry(name)?.is_some() {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        Ok(())
    })();
    result.map_err(uncertain)
}
