// SPDX-License-Identifier: GPL-3.0-or-later
//! Stable, cooperative OS lock. Never truncate, replace or unlink lock.
use super::paths::{Dir, Identity, Name, open_regular, regular};
use super::{failure, os_error, uncertain};
use crate::error::{CoreError, ErrorCode};
use rustix::fd::OwnedFd;
use rustix::fs::{self, FlockOperation, Mode, OFlags};
use rustix::io::Errno;

const PRIVATE: Mode = Mode::RUSR.union(Mode::WUSR);

pub(crate) struct StableLock {
    directory: Dir,
    name: Name,
    fd: OwnedFd,
    identity: Identity,
}

impl StableLock {
    /// Caller owns recognized/initializing control directory. The lock file
    /// is persistent even after failure or release. A competing process
    /// opens the same inode and receives LibraryLocked, not force unlock.
    pub(crate) fn acquire(directory: &Dir) -> Result<Self, CoreError> {
        Self::acquire_named(directory, "lock")
    }

    /// Fixed application-level lock, acquired before any library lock.
    pub(crate) fn acquire_recovery(directory: &Dir) -> Result<Self, CoreError> {
        Self::acquire_named(directory, "recovery.lock")
    }

    fn acquire_named(directory: &Dir, filename: &str) -> Result<Self, CoreError> {
        let name = Name::new(filename)?;
        directory.revalidate()?;
        let fd = match directory.open_entry(
            &name,
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL,
            PRIVATE,
        ) {
            Ok(fd) => {
                let finish = (|| {
                    regular(&fs::fstat(&fd).map_err(os_error)?)?;
                    fs::fchmod(&fd, PRIVATE).map_err(os_error)?;
                    fs::fsync(&fd).map_err(os_error)?;
                    directory.sync()?;
                    Ok(fd)
                })();
                finish.map_err(uncertain)?
            }
            Err(Errno::EXIST) => {
                open_regular(directory, &name, OFlags::RDWR)?
                    .ok_or_else(|| failure(ErrorCode::RevisionConflict))?
                    .0
            }
            Err(error) => return Err(os_error(error)),
        };
        let stat = fs::fstat(&fd).map_err(os_error)?;
        regular(&stat)?;
        if Mode::from_raw_mode(stat.st_mode) != PRIVATE {
            return Err(failure(ErrorCode::PermissionDenied));
        }
        fs::flock(&fd, FlockOperation::NonBlockingLockExclusive).map_err(|error| {
            if error == Errno::AGAIN {
                failure(ErrorCode::LibraryLocked)
            } else {
                os_error(error)
            }
        })?;
        let lock = Self {
            directory: directory.clone(),
            name,
            identity: Identity::of(&stat),
            fd,
        };
        lock.check()?;
        Ok(lock)
    }

    /// Verify the stable path still identifies the held inode before a
    /// mutation. Dropping the descriptor releases only this process's lock.
    pub(crate) fn check(&self) -> Result<(), CoreError> {
        self.directory.revalidate()?;
        let Some((_held, path)) = self.directory.entry(&self.name)? else {
            return Err(failure(ErrorCode::RevisionConflict));
        };
        let fd = fs::fstat(&self.fd).map_err(os_error)?;
        regular(&path)?;
        regular(&fd)?;
        if Identity::of(&path) != self.identity
            || Identity::of(&fd) != self.identity
            || Mode::from_raw_mode(path.st_mode) != PRIVATE
        {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        Ok(())
    }
}

impl Drop for StableLock {
    fn drop(&mut self) {
        // Explicitly unlock this open file description before closing it.
        // A concurrently forked child may temporarily inherit a CLOEXEC
        // descriptor until exec. Dropping the last parent descriptor alone
        // need not release the kernel lock immediately in that interval.
        // Never unlink or replace the persistent lock file.
        let _ = fs::flock(&self.fd, FlockOperation::Unlock);
    }
}
