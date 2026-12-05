// SPDX-License-Identifier: GPL-3.0-or-later
//! Only the fixed index.sqlite3 file below a checked private per-library
//! cache directory may be read or published. SQLite receives no paths.

use super::{
    atomic::{FileSnapshot, WriteExpectation, atomic_write},
    failure,
    paths::{Dir, Name, normalized_absolute},
    recovery::private_file,
};
use crate::{
    api::{CoreError, ErrorCode, LibraryId},
    ports::search::{IndexCachePort, MAX_CACHE_IMAGE_BYTES},
};
use std::path::Path;

pub(crate) struct FsIndexCache {
    root: Dir,
}

impl FsIndexCache {
    pub(crate) fn new(root: Dir, expected_path: &Path) -> Result<Self, CoreError> {
        root.require_private()?;
        if root.native_path() != normalized_absolute(expected_path)? {
            return Err(failure(ErrorCode::InvalidPath));
        }
        Ok(Self { root })
    }

    fn directory(&self, library: LibraryId, create: bool) -> Result<Option<Dir>, CoreError> {
        self.root.require_private()?;
        let name = Name::new(library.to_string())?;
        let child = match self.root.child(&name) {
            Ok(child) => child,
            Err(error) if error.code == ErrorCode::NotFound && create => {
                self.root.create_child(&name)?
            }
            Err(error) if error.code == ErrorCode::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        child.require_private()?;
        Ok(Some(child))
    }
}

fn read_image(dir: &Dir, name: &Name) -> Result<Option<FileSnapshot>, CoreError> {
    dir.require_private()?;
    if let Some((_held, stat)) = dir.entry(name)?
        && usize::try_from(stat.st_size).map_or(true, |size| size > MAX_CACHE_IMAGE_BYTES)
    {
        return Err(failure(ErrorCode::IndexUnavailable));
    }
    let file = private_file(dir, name)?;
    if file
        .as_ref()
        .is_some_and(|file| file.bytes.len() > MAX_CACHE_IMAGE_BYTES)
    {
        return Err(failure(ErrorCode::IndexUnavailable));
    }
    Ok(file)
}

impl IndexCachePort for FsIndexCache {
    fn load(&self, library: LibraryId) -> Result<Option<Vec<u8>>, CoreError> {
        let Some(dir) = self.directory(library, false)? else {
            return Ok(None);
        };
        Ok(read_image(&dir, &Name::new("index.sqlite3")?)?.map(|file| file.bytes))
    }

    fn publish(&self, library: LibraryId, image: &[u8]) -> Result<(), CoreError> {
        if image.len() > MAX_CACHE_IMAGE_BYTES {
            return Err(failure(ErrorCode::IndexUnavailable));
        }
        let dir = self
            .directory(library, true)?
            .ok_or_else(|| failure(ErrorCode::InternalInvariant))?;
        let name = Name::new("index.sqlite3")?;
        let expected = match read_image(&dir, &name)? {
            Some(file) if file.bytes == image => return Ok(()),
            Some(file) => WriteExpectation::Replace(file.stamp),
            None => WriteExpectation::NoReplace,
        };
        atomic_write(&dir, &name, image, expected, |_| Ok(()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::OperationId;
    use std::{
        env, fs,
        os::unix::fs::{PermissionsExt, symlink},
        path::PathBuf,
    };

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let parent =
                env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from);
            let path = parent.join(format!(
                "rs-notes-cache-{}",
                OperationId::generate().unwrap()
            ));
            fs::create_dir(&path).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            Self(path)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn private_cache_replaces_corrupt_bytes_and_never_follows_aliases() {
        let fixture = Fixture::new();
        let cache = FsIndexCache::new(Dir::open_root(&fixture.0).unwrap(), &fixture.0).unwrap();
        let id = LibraryId::generate().unwrap();
        assert!(cache.load(id).unwrap().is_none());
        cache.publish(id, b"corrupt").unwrap();
        let path = fixture.0.join(id.to_string()).join("index.sqlite3");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        cache.publish(id, b"complete new image").unwrap();
        assert_eq!(cache.load(id).unwrap().unwrap(), b"complete new image");
        fs::remove_file(&path).unwrap();
        let outside = fixture.0.join("synthetic-authoritative");
        fs::write(&outside, b"untouched").unwrap();
        symlink(&outside, &path).unwrap();
        assert!(cache.load(id).is_err());
        assert!(cache.publish(id, b"must not write").is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"untouched");
    }
}
