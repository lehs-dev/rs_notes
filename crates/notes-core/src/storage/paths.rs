// SPDX-License-Identifier: GPL-3.0-or-later
//! Native path components, XDG resolution, and stable directory anchors.
use super::{failure, os_error, uncertain};
use crate::domain::LibraryId;
use crate::error::{CoreError, ErrorCode};
use rustix::fd::OwnedFd;
use rustix::fs::{self, CWD, FileType, Mode, OFlags, ResolveFlags, Stat};
use rustix::io::Errno;
use std::{
    env,
    ffi::{OsStr, OsString},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Name(OsString);

impl Name {
    pub(crate) fn new(value: impl AsRef<OsStr>) -> Result<Self, CoreError> {
        let value = value.as_ref();
        let bytes = value.as_bytes();
        if bytes.is_empty()
            || matches!(bytes, b"." | b"..")
            || bytes.contains(&b'/')
            || bytes.contains(&0)
        {
            return Err(failure(ErrorCode::InvalidPath));
        }
        Ok(Self(value.to_owned()))
    }

    pub(super) fn as_os_str(&self) -> &OsStr {
        &self.0
    }
}

pub(super) fn absolute_components(path: &Path) -> Result<Vec<Name>, CoreError> {
    if !path.is_absolute() {
        return Err(failure(ErrorCode::InvalidPath));
    }
    path.as_os_str()
        .as_bytes()
        .split(|&byte| byte == b'/')
        .filter(|part| !part.is_empty())
        .map(|part| Name::new(OsStr::from_bytes(part)))
        .collect()
}

pub(super) fn normalized_absolute(path: &Path) -> Result<PathBuf, CoreError> {
    let names = absolute_components(path)?;
    if names.is_empty() {
        return Err(failure(ErrorCode::InvalidPath));
    }
    let mut normalized = PathBuf::from("/");
    for name in names {
        normalized.push(name.as_os_str());
    }
    Ok(normalized)
}

/// No environment mutation. Invalid/relative XDG entries use the standard
/// fallback; never infer a home from the working directory.
pub(crate) struct XdgPaths {
    pub(crate) data: PathBuf,
    pub(crate) config: PathBuf,
    pub(crate) state: PathBuf,
    pub(crate) cache: PathBuf,
}

impl XdgPaths {
    pub(crate) fn from_env() -> Result<Self, CoreError> {
        Self::resolve(
            env::var_os("HOME"),
            env::var_os("XDG_DATA_HOME"),
            env::var_os("XDG_CONFIG_HOME"),
            env::var_os("XDG_STATE_HOME"),
            env::var_os("XDG_CACHE_HOME"),
        )
    }

    pub(crate) fn resolve(
        home: Option<OsString>,
        data: Option<OsString>,
        config: Option<OsString>,
        state: Option<OsString>,
        cache: Option<OsString>,
    ) -> Result<Self, CoreError> {
        let home = home
            .map(PathBuf::from)
            .filter(|path| path.is_absolute() && absolute_components(path).is_ok());
        let choose = |value: Option<OsString>, fallback: &str| -> Result<PathBuf, CoreError> {
            if let Some(path) = value
                .map(PathBuf::from)
                .filter(|path| path.is_absolute() && absolute_components(path).is_ok())
            {
                Ok(path.join("rs-notes"))
            } else {
                Ok(home
                    .as_ref()
                    .ok_or_else(|| failure(ErrorCode::InvalidPath))?
                    .join(fallback)
                    .join("rs-notes"))
            }
        };
        Ok(Self {
            data: choose(data, ".local/share")?,
            config: choose(config, ".config")?,
            state: choose(state, ".local/state")?,
            cache: choose(cache, ".cache")?,
        })
    }

    pub(crate) fn default_library(&self) -> PathBuf {
        self.data.join("library")
    }
    pub(crate) fn settings(&self) -> PathBuf {
        self.config.join("settings.toml")
    }
    pub(crate) fn index(&self, id: LibraryId) -> PathBuf {
        self.cache.join(id.to_string()).join("index.sqlite3")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    pub(crate) device: u64,
    pub(crate) inode: u64,
}

impl Identity {
    pub(super) fn of(stat: &Stat) -> Self {
        Self {
            device: stat.st_dev,
            inode: stat.st_ino,
        }
    }
}

const DIRECTORY_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const RESOLVE: ResolveFlags = ResolveFlags::BENEATH
    .union(ResolveFlags::NO_SYMLINKS)
    .union(ResolveFlags::NO_XDEV);

struct Root {
    path: PathBuf,
    fd: OwnedFd,
    identity: Identity,
}

#[derive(Clone)]
struct Step {
    name: Name,
    fd: Arc<OwnedFd>,
    identity: Identity,
}

/// Keep all ancestor descriptors alive to avoid inode reuse while a handle
/// is held. Reopen the anchored path before access/publication and compare
/// each identity. openat2 forbids mount crossings (including bind mounts)
/// beneath the chosen root and refuses symlinks/magic links.
/// A malicious same-user rename between revalidation and syscall remains
/// outside the cooperative consistency guarantee.
#[derive(Clone)]
pub(crate) struct Dir {
    root: Arc<Root>,
    chain: Vec<Step>,
}

fn open_absolute(path: &Path) -> Result<OwnedFd, CoreError> {
    let components = absolute_components(path)?;
    if components.is_empty() {
        return Err(failure(ErrorCode::InvalidPath));
    }
    let mut fd = fs::openat(CWD, "/", DIRECTORY_FLAGS, Mode::empty()).map_err(os_error)?;
    // Mount crossings before the explicitly chosen root are legitimate.
    for name in components {
        fd = fs::openat(&fd, name.as_os_str(), DIRECTORY_FLAGS, Mode::empty()).map_err(os_error)?;
    }
    Ok(fd)
}

fn identity(fd: &OwnedFd) -> Result<Identity, CoreError> {
    fs::fstat(fd)
        .map(|stat| Identity::of(&stat))
        .map_err(os_error)
}

impl Dir {
    pub(crate) fn open_root(path: &Path) -> Result<Self, CoreError> {
        let fd = open_absolute(path)?;
        let id = identity(&fd)?;
        let dir = Self {
            root: Arc::new(Root {
                path: path.to_owned(),
                fd,
                identity: id,
            }),
            chain: Vec::new(),
        };
        dir.revalidate()?;
        Ok(dir)
    }

    pub(super) fn fd(&self) -> &OwnedFd {
        self.chain.last().map_or(&self.root.fd, |step| &step.fd)
    }
    pub(crate) fn identity(&self) -> Identity {
        self.chain
            .last()
            .map_or(self.root.identity, |step| step.identity)
    }
    pub(super) fn root_identity(&self) -> Identity {
        self.root.identity
    }

    pub(super) fn includes(&self, identity: Identity) -> bool {
        self.root.identity == identity || self.chain.iter().any(|step| step.identity == identity)
    }

    pub(crate) fn revalidate(&self) -> Result<(), CoreError> {
        let mut fd = open_absolute(&self.root.path)?;
        if identity(&fd)? != self.root.identity {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        for step in &self.chain {
            fd = fs::openat2(
                &fd,
                step.name.as_os_str(),
                DIRECTORY_FLAGS,
                Mode::empty(),
                RESOLVE,
            )
            .map_err(os_error)?;
            if identity(&fd)? != step.identity {
                return Err(failure(ErrorCode::RevisionConflict));
            }
        }
        if identity(self.fd())? != self.identity() {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        Ok(())
    }

    pub(super) fn open_entry(
        &self,
        name: &Name,
        flags: OFlags,
        mode: Mode,
    ) -> Result<OwnedFd, Errno> {
        fs::openat2(
            self.fd(),
            name.as_os_str(),
            flags | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            mode,
            RESOLVE,
        )
    }

    /// O_PATH identifies objects without opening FIFOs/devices for I/O.
    pub(super) fn entry(&self, name: &Name) -> Result<Option<(OwnedFd, Stat)>, CoreError> {
        let fd = match self.open_entry(name, OFlags::PATH, Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(None),
            Err(error) => return Err(os_error(error)),
        };
        let stat = fs::fstat(&fd).map_err(os_error)?;
        if Identity::of(&stat).device != self.root.identity.device {
            return Err(failure(ErrorCode::UnsupportedFilesystem));
        }
        Ok(Some((fd, stat)))
    }

    pub(crate) fn child(&self, name: &Name) -> Result<Self, CoreError> {
        self.revalidate()?;
        let fd = self
            .open_entry(name, DIRECTORY_FLAGS, Mode::empty())
            .map_err(os_error)?;
        let id = identity(&fd)?;
        if id.device != self.root.identity.device {
            return Err(failure(ErrorCode::UnsupportedFilesystem));
        }
        let mut result = self.clone();
        result.chain.push(Step {
            name: name.clone(),
            fd: Arc::new(fd),
            identity: id,
        });
        result.revalidate()?;
        Ok(result)
    }

    /// Never adopts an existing directory as if it had just been created.
    /// Each newly created ancestor is synced together with its parent.
    pub(crate) fn create_child(&self, name: &Name) -> Result<Self, CoreError> {
        self.revalidate()?;
        fs::mkdirat(self.fd(), name.as_os_str(), Mode::RWXU).map_err(os_error)?;
        let result = (|| {
            let child = self.child(name)?;
            fs::fchmod(child.fd(), Mode::RWXU).map_err(os_error)?;
            fs::fsync(child.fd()).map_err(os_error)?;
            fs::fsync(self.fd()).map_err(os_error)?;
            child.revalidate()?;
            Ok(child)
        })();
        result.map_err(uncertain)
    }

    pub(super) fn mutable_name(&self, name: &Name) -> Result<(), CoreError> {
        let control = self.chain.last().map_or_else(
            || self.root.path.file_name() == Some(OsStr::new(".rs-notes")),
            |step| step.name.as_os_str() == OsStr::new(".rs-notes"),
        );
        if (control && name.as_os_str() == OsStr::new("lock"))
            || name.as_os_str().as_bytes().starts_with(b".rs-notes-stage-")
        {
            return Err(failure(ErrorCode::InvalidPath));
        }
        Ok(())
    }

    /// Verify the private directory mode without changing existing data.
    pub(super) fn require_private(&self) -> Result<(), CoreError> {
        self.revalidate()?;
        let stat = fs::fstat(self.fd()).map_err(os_error)?;
        if Mode::from_raw_mode(stat.st_mode) != Mode::RWXU {
            return Err(failure(ErrorCode::PermissionDenied));
        }
        Ok(())
    }

    /// Native path for version/origin evidence, not an I/O authority.
    pub(super) fn native_path(&self) -> PathBuf {
        let mut path = PathBuf::from("/");
        for component in self.root.path.components() {
            if let std::path::Component::Normal(name) = component {
                path.push(name);
            }
        }
        for step in &self.chain {
            path.push(step.name.as_os_str());
        }
        path
    }

    /// Enumerate the held directory, never follow a directory entry during
    /// enumeration. Opening a returned component still requires validation.
    pub(super) fn names(&self) -> Result<Vec<Name>, CoreError> {
        self.revalidate()?;
        let mut entries = fs::Dir::read_from(self.fd()).map_err(os_error)?;
        let mut result = Vec::new();
        while let Some(entry) = entries.read() {
            let entry = entry.map_err(os_error)?;
            let bytes = entry.file_name().to_bytes();
            if matches!(bytes, b"." | b"..") {
                continue;
            }
            if result.len() >= 100_000 {
                return Err(failure(ErrorCode::InvalidFormat));
            }
            result.push(Name::new(OsStr::from_bytes(bytes))?);
        }
        result.sort_by(|left, right| {
            left.as_os_str()
                .as_bytes()
                .cmp(right.as_os_str().as_bytes())
        });
        self.revalidate()?;
        Ok(result)
    }

    pub(super) fn sync(&self) -> Result<(), CoreError> {
        fs::fsync(self.fd()).map_err(os_error)
    }
}

pub(super) fn regular(stat: &Stat) -> Result<(), CoreError> {
    // Reject hard-link aliases as well as symlinks and special objects.
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile || stat.st_nlink != 1 {
        return Err(failure(ErrorCode::InvalidPath));
    }
    Ok(())
}

pub(super) fn same_stat(a: &Stat, b: &Stat) -> bool {
    Identity::of(a) == Identity::of(b)
        && a.st_mode == b.st_mode
        && a.st_nlink == b.st_nlink
        && a.st_size == b.st_size
        && a.st_mtime == b.st_mtime
        && a.st_mtime_nsec == b.st_mtime_nsec
        && a.st_ctime == b.st_ctime
        && a.st_ctime_nsec == b.st_ctime_nsec
}

/// Check the opened object against a held O_PATH identity, not a path
/// string. O_NONBLOCK/O_NOCTTY prevent blocking FIFO/terminal opens if an
/// uncooperative actor replaces an entry between checks.
pub(super) fn open_regular(
    dir: &Dir,
    name: &Name,
    flags: OFlags,
) -> Result<Option<(OwnedFd, Stat)>, CoreError> {
    dir.revalidate()?;
    let Some((_held, prior)) = dir.entry(name)? else {
        return Ok(None);
    };
    regular(&prior)?;
    let fd = dir
        .open_entry(
            name,
            flags | OFlags::NONBLOCK | OFlags::NOCTTY,
            Mode::empty(),
        )
        .map_err(os_error)?;
    let observed = fs::fstat(&fd).map_err(os_error)?;
    regular(&observed)?;
    if !same_stat(&prior, &observed) {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    dir.revalidate()?;
    Ok(Some((fd, observed)))
}

pub(crate) fn ensure_private_root(path: &Path) -> Result<Dir, CoreError> {
    let components = absolute_components(path)?;
    if components.is_empty() {
        return Err(failure(ErrorCode::InvalidPath));
    }
    let mut prefix = PathBuf::from("/");
    for name in components {
        let parent = prefix.clone();
        prefix.push(name.as_os_str());
        match Dir::open_root(&prefix) {
            Ok(_) => {}
            Err(error) if error.code == ErrorCode::NotFound => {
                // An absent top-level system directory is not ours to create.
                let parent = Dir::open_root(&parent)?;
                parent.create_child(&name)?;
            }
            Err(error) => return Err(error),
        }
    }
    let dir = Dir::open_root(path)?;
    dir.require_private()?;
    Ok(dir)
}
