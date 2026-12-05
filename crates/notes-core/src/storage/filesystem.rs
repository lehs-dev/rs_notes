// SPDX-License-Identifier: GPL-3.0-or-later
//! Concrete worker-side StoragePort. Own recovery lock before library
//! lock; never update SQLite or expose intermediate journal state.
//! Services/runtime own command validation, scheduling and token lifecycle.

use super::{
    atomic::{FileSnapshot, FileStamp, WriteExpectation, atomic_write, inspect, move_file},
    catalog::Catalog,
    codec::note::NoteDocument,
    export_guard::inspect_direct,
    failure,
    journal::{LockedLibrary, initialize_empty, open_existing},
    os_error,
    paths::{Dir, Name, XdgPaths, normalized_absolute, open_regular},
    recovery::{Origin, RecoveryRecord, RecoveryStore, private_file},
    settings, uncertain,
};
use crate::{
    api::{
        AppSettings, CoreError, DraftSnapshot, ErrorCode, FolderId, FolderInfo, LibraryAccess,
        LibraryId, LibraryIssue, NoteId, NoteLocation, NoteVersion, OpenMode, RecoveryDraft,
        RecoveryId, RecoveryKey, RecoverySummary, RecoveryVersion, Timestamp, VersionedNote,
    },
    ports::storage::{ExportObservation, LibraryScan, NoteHeader, StoragePort},
};
use rustix::fs::{self, OFlags};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub(crate) struct FilesystemStorage {
    // Drop active library before the recovery lock (declaration order).
    active: Option<LockedLibrary>,
    recovery: RecoveryStore,
    config: Dir,
    paths: XdgPaths,
    known: BTreeSet<PathBuf>,
}

impl FilesystemStorage {
    pub(crate) fn new(
        config: Dir,
        state: &Dir,
        paths: XdgPaths,
        known: impl IntoIterator<Item = PathBuf>,
    ) -> Result<Self, CoreError> {
        config.require_private()?;
        state.require_private()?;
        if config.native_path() != normalized_absolute(&paths.config)?
            || state.native_path() != normalized_absolute(&paths.state)?
        {
            return Err(failure(ErrorCode::InvalidPath));
        }
        let known = known
            .into_iter()
            .map(|path| normalized_absolute(&path))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let recovery = RecoveryStore::open(state)?;
        Ok(Self {
            active: None,
            recovery,
            config,
            paths,
            known,
        })
    }

    fn active_mut(&mut self) -> Result<&mut LockedLibrary, CoreError> {
        self.active
            .as_mut()
            .ok_or_else(|| failure(ErrorCode::NotFound))
    }

    fn observed_origin(&self) -> Option<(LibraryId, Origin)> {
        let library = self.active.as_ref()?;
        let origin = Origin::capture(&library.root).ok()?;
        Some((library.catalog.manifest.id, origin))
    }

    fn protected_roots(&self) -> Result<Vec<PathBuf>, CoreError> {
        let mut roots = self.known.clone();
        roots.extend([
            self.paths.data.clone(),
            self.paths.default_library(),
            self.paths.config.clone(),
            self.paths.state.clone(),
            self.paths.cache.clone(),
        ]);
        if let Some(path) = self.read_settings()?.active_library_path {
            roots.insert(path);
        }
        if let Some(library) = &self.active {
            roots.insert(library.root.native_path());
        }
        Ok(roots.into_iter().collect())
    }

    fn replace_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        transform: impl FnOnce(&NoteDocument) -> Result<NoteDocument, CoreError>,
    ) -> Result<VersionedNote, CoreError> {
        let library = self.active_mut()?;
        let (directory, name, current, document) = checked_note(library, id, expected)?;
        let next = transform(&document)?;
        library.check_lock()?;
        if next.original() == current.bytes {
            durable_existing(&directory, &name, &current.stamp)?;
            return library
                .catalog
                .notes
                .get(&id)
                .ok_or_else(|| failure(ErrorCode::NotFound))?
                .read(id);
        }
        let stamp = atomic_write(
            &directory,
            &name,
            next.original(),
            WriteExpectation::Replace(current.stamp),
            |_| Ok(()),
        )?;
        read_after_publication(library, id, &stamp)
    }
}

fn scan_view(catalog: &Catalog) -> LibraryScan {
    let mut counts = BTreeMap::<FolderId, u64>::new();
    let notes = catalog
        .notes
        .iter()
        .map(|(&id, record)| {
            if let NoteLocation::Active(folder) = record.location {
                *counts.entry(folder).or_default() += 1;
            }
            NoteHeader {
                id,
                location: record.location,
                version: record.version.clone(),
                created_at: record.created_at,
                updated_at: record.updated_at,
                pinned: record.pinned,
                tags: record.tags.clone(),
            }
        })
        .collect();
    let folders = catalog
        .folders
        .iter()
        .map(|(&id, record)| FolderInfo {
            id,
            parent_id: record.parent,
            name: record.manifest.name.display().to_owned(),
            direct_note_count: counts.get(&id).copied().unwrap_or(0),
            protected: id == catalog.manifest.default_folder_id,
            version: record.version.clone(),
        })
        .collect();
    LibraryScan {
        id: catalog.manifest.id,
        default_folder_id: catalog.manifest.default_folder_id,
        access: if catalog.issues.is_empty() {
            LibraryAccess::Ready
        } else {
            LibraryAccess::RecoveryRequired
        },
        folders,
        notes,
        issues: catalog.issues.clone(),
    }
}

fn checked_note(
    library: &mut LockedLibrary,
    id: NoteId,
    expected: &NoteVersion,
) -> Result<(Dir, Name, FileSnapshot, NoteDocument), CoreError> {
    library.scan_committed()?;
    library.catalog.ensure_writable()?;
    let record = library
        .catalog
        .notes
        .get(&id)
        .ok_or_else(|| failure(ErrorCode::NotFound))?;
    if &record.version != expected {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    if !matches!(record.location, NoteLocation::Active(_)) {
        return Err(failure(ErrorCode::WrongLocation));
    }
    let current = inspect(&record.directory, &record.name)?
        .ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
    if current.stamp != record.stamp {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    let document = NoteDocument::parse(&current.bytes, id)?;
    Ok((
        record.directory.clone(),
        record.name.clone(),
        current,
        document,
    ))
}

fn durable_existing(directory: &Dir, name: &Name, expected: &FileStamp) -> Result<(), CoreError> {
    let (fd, _) = open_regular(directory, name, OFlags::RDONLY)?
        .ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
    fs::fsync(&fd).map_err(os_error)?;
    directory.sync()?;
    if inspect(directory, name)?.is_none_or(|file| file.stamp != *expected) {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    Ok(())
}

fn read_after_publication(
    library: &mut LockedLibrary,
    id: NoteId,
    expected: &FileStamp,
) -> Result<VersionedNote, CoreError> {
    let result = (|| {
        library.scan_committed()?;
        library.catalog.ensure_writable()?;
        let record = library
            .catalog
            .notes
            .get(&id)
            .ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
        if record.stamp != *expected {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        record.read(id)
    })();
    result.map_err(uncertain)
}

impl StoragePort for FilesystemStorage {
    fn open(
        &mut self,
        path: &Path,
        mode: OpenMode,
        now: Timestamp,
    ) -> Result<LibraryScan, CoreError> {
        let root = Dir::open_root(path)?;
        let native = root.native_path();
        for private in [&self.paths.config, &self.paths.state, &self.paths.cache] {
            if native.starts_with(normalized_absolute(private)?) {
                return Err(failure(ErrorCode::InvalidPath));
            }
        }
        if let Some(active) = &mut self.active
            && active.root.identity() == root.identity()
        {
            if active.root.native_path() != native || mode != OpenMode::Existing {
                return Err(failure(ErrorCode::InvalidPath));
            }
            active.recover_pending()?;
            return Ok(scan_view(&active.catalog));
        }
        // Keep the old active library and its lock until the candidate
        // has been prepared and checked. Config publication is separate.
        let prepared = match mode {
            OpenMode::Existing => open_existing(&root)?,
            OpenMode::CreateEmpty => initialize_empty(&root, now, |_| Ok(()))?,
        };
        prepared.check_lock()?;
        let view = scan_view(&prepared.catalog);
        self.known.insert(native);
        self.active = Some(prepared);
        Ok(view)
    }

    fn scan(&mut self) -> Result<LibraryScan, CoreError> {
        let active = self.active_mut()?;
        active.scan_committed()?;
        Ok(scan_view(&active.catalog))
    }

    fn recover(&mut self) -> Result<LibraryScan, CoreError> {
        let active = self.active_mut()?;
        active.recover_pending()?;
        Ok(scan_view(&active.catalog))
    }

    fn read_note(
        &mut self,
        id: NoteId,
        expected: Option<&NoteVersion>,
    ) -> Result<VersionedNote, CoreError> {
        let active = self.active_mut()?;
        active.scan_committed()?;
        let record = active
            .catalog
            .notes
            .get(&id)
            .ok_or_else(|| failure(ErrorCode::NotFound))?;
        if expected.is_some_and(|version| version != &record.version) {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        record.read(id)
    }

    fn write_body(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        body: &str,
        now: Timestamp,
    ) -> Result<VersionedNote, CoreError> {
        self.replace_note(id, expected, |document| document.with_body(body, now))
    }

    fn set_pinned(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        pinned: bool,
    ) -> Result<VersionedNote, CoreError> {
        self.replace_note(id, expected, |document| document.with_pinned(pinned))
    }

    fn move_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        destination: FolderId,
    ) -> Result<VersionedNote, CoreError> {
        let active = self.active_mut()?;
        let (source, name, current, _) = checked_note(active, id, expected)?;
        let target = active
            .catalog
            .folders
            .get(&destination)
            .ok_or_else(|| failure(ErrorCode::NotFound))?;
        active.check_lock()?;
        if expected.location() == NoteLocation::Active(destination) {
            durable_existing(&source, &name, &current.stamp)?;
            return active
                .catalog
                .notes
                .get(&id)
                .ok_or_else(|| failure(ErrorCode::NotFound))?
                .read(id);
        }
        let stamp = move_file(&source, &name, &current.stamp, &target.directory, &name)?;
        read_after_publication(active, id, &stamp)
    }

    fn read_settings(&self) -> Result<AppSettings, CoreError> {
        self.config.require_private()?;
        private_file(&self.config, &Name::new("settings.toml")?)?
            .map(|file| settings::parse(&file.bytes))
            .transpose()
            .map(|value| value.unwrap_or_default())
    }

    fn write_settings(&mut self, settings: &AppSettings) -> Result<(), CoreError> {
        self.config.require_private()?;
        let name = Name::new("settings.toml")?;
        let old = private_file(&self.config, &name)?;
        let prior = old
            .as_ref()
            .map(|file| settings::parse(&file.bytes))
            .transpose()?
            .unwrap_or_default();
        let requested = settings
            .active_library_path
            .as_ref()
            .map(|path| normalized_absolute(path))
            .transpose()?;
        if requested != prior.active_library_path {
            let active = self
                .active
                .as_ref()
                .ok_or_else(|| failure(ErrorCode::WrongLocation))?;
            active.check_lock()?;
            if requested.as_ref() != Some(&active.root.native_path()) {
                return Err(failure(ErrorCode::WrongLocation));
            }
        }
        let bytes = settings::encode(settings)?;
        let expectation = if let Some(old) = old {
            if old.bytes == bytes {
                return durable_existing(&self.config, &name, &old.stamp);
            }
            WriteExpectation::Replace(old.stamp)
        } else {
            WriteExpectation::NoReplace
        };
        atomic_write(&self.config, &name, &bytes, expectation, |_| Ok(()))?;
        if let Some(path) = requested {
            self.known.insert(path);
        }
        Ok(())
    }

    fn save_recovery(
        &self,
        draft: &DraftSnapshot,
        id: RecoveryId,
    ) -> Result<RecoverySummary, CoreError> {
        let library = self
            .active
            .as_ref()
            .ok_or_else(|| failure(ErrorCode::WrongLocation))?;
        if library.catalog.manifest.id != draft.library_id {
            return Err(failure(ErrorCode::WrongLocation));
        }
        let origin = Origin::capture(&library.root)?;
        let record = RecoveryRecord {
            key: RecoveryKey {
                library_id: draft.library_id,
                note_id: draft.note_id,
                session_id: draft.session_id,
                recovery_id: id,
            },
            origin: origin.clone(),
            generation: draft.generation,
            base_revision: draft.expected.revision(),
            base_location: draft.expected.location(),
            captured_at: draft.captured_at,
            body: draft.body.clone(),
        };
        // Conflicted base revisions are legal for recovery only. Runtime
        // must enforce epoch, stream admission and closed-stream watermark.
        let stored = self.recovery.save(&record, |_| Ok(()))?;
        Ok(stored.summary(Some((draft.library_id, &origin))))
    }

    fn list_recovery(&self) -> Result<(Vec<RecoverySummary>, Vec<LibraryIssue>), CoreError> {
        let origin = self.observed_origin();
        let list = self
            .recovery
            .list(origin.as_ref().map(|(id, origin)| (*id, origin)))?;
        Ok((list.entries, list.issues))
    }

    fn read_recovery(
        &self,
        key: RecoveryKey,
        expected: &RecoveryVersion,
    ) -> Result<RecoveryDraft, CoreError> {
        let origin = self.observed_origin();
        let record = self.recovery.read(key, expected)?;
        Ok(record.draft(origin.as_ref().map(|(id, origin)| (*id, origin))))
    }

    fn inspect_export(&self, path: &Path) -> Result<ExportObservation, CoreError> {
        // App-scoped; no active library is necessary. Portal aliases are
        // not accepted here: runtime must establish supported mapping.
        Ok(inspect_direct(path, &self.protected_roots()?)?.observation())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{
            DraftGeneration, EditorSessionId, FolderName, OperationId, RecoveryOriginStatus, Theme,
        },
        storage::codec::manifests::FolderManifest,
    };
    use std::{env, fs, os::unix::fs::DirBuilderExt};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let base =
                env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from);
            let path = base.join(format!(
                "rs-notes-port-{}",
                OperationId::generate().unwrap()
            ));
            fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            for child in [
                "config", "state", "data", "cache", "library", "unknown", "external",
            ] {
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(path.join(child))
                    .unwrap();
            }
            Self(path)
        }
        fn storage(&self) -> FilesystemStorage {
            let paths = XdgPaths {
                data: self.0.join("data"),
                config: self.0.join("config"),
                state: self.0.join("state"),
                cache: self.0.join("cache"),
            };
            FilesystemStorage::new(
                Dir::open_root(&paths.config).unwrap(),
                &Dir::open_root(&paths.state).unwrap(),
                paths,
                [],
            )
            .unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn now() -> Timestamp {
        "2026-12-05T00:00:00Z".parse().unwrap()
    }

    fn fixture_note(storage: &FilesystemStorage, id: NoteId) {
        let library = storage.active.as_ref().unwrap();
        let folder =
            &library.catalog.folders[&library.catalog.manifest.default_folder_id].directory;
        let note = NoteDocument::create(id, now(), "original\r\n").unwrap();
        atomic_write(
            folder,
            &Name::new(format!("{id}.md")).unwrap(),
            note.original(),
            WriteExpectation::NoReplace,
            |_| Ok(()),
        )
        .unwrap();
    }

    #[test]
    fn concrete_port_preserves_old_library_on_failed_switch_and_rejects_stale_writes() {
        let fixture = Fixture::new();
        let mut storage = fixture.storage();
        let view = storage
            .open(&fixture.0.join("library"), OpenMode::CreateEmpty, now())
            .unwrap();
        let id = NoteId::generate().unwrap();
        fixture_note(&storage, id);
        let original = storage.read_note(id, None).unwrap();
        let edited = storage
            .write_body(id, &original.version, "Tiếng Việt\r\n", now())
            .unwrap();
        assert!(
            storage
                .write_body(id, &original.version, "stale", now())
                .is_err()
        );
        let pinned = storage.set_pinned(id, &edited.version, true).unwrap();
        assert!(pinned.note.pinned);
        assert_eq!(pinned.note.body, "Tiếng Việt\r\n");
        assert_eq!(pinned.note.updated_at, edited.note.updated_at);
        let library = storage.active.as_ref().unwrap();
        let folders = library.root.child(&Name::new("folders").unwrap()).unwrap();
        let destination = FolderId::generate().unwrap();
        let child = folders
            .create_child(&Name::new(destination.to_string()).unwrap())
            .unwrap();
        let manifest =
            FolderManifest::create(destination, FolderName::new("Other").unwrap(), now()).unwrap();
        atomic_write(
            &child,
            &Name::new(".folder.toml").unwrap(),
            &manifest.bytes().unwrap(),
            WriteExpectation::NoReplace,
            |_| Ok(()),
        )
        .unwrap();
        let moved = storage.move_note(id, &pinned.version, destination).unwrap();
        assert_eq!(moved.note.body, pinned.note.body);
        assert_eq!(moved.version.revision(), pinned.version.revision());
        assert_eq!(moved.version.location(), NoteLocation::Active(destination));
        assert_ne!(moved.version, pinned.version);
        let settings = AppSettings {
            active_library_path: Some(fixture.0.join("library")),
            theme: Theme::Dark,
            ..Default::default()
        };
        storage.write_settings(&settings).unwrap();
        fs::write(fixture.0.join("unknown/keep"), b"unknown").unwrap();
        assert!(
            storage
                .open(&fixture.0.join("unknown"), OpenMode::Existing, now())
                .is_err()
        );
        assert_eq!(storage.scan().unwrap().id, view.id);
        assert_eq!(
            storage.read_settings().unwrap().active_library_path,
            settings.active_library_path
        );
        assert_eq!(
            fs::read(fixture.0.join("unknown/keep")).unwrap(),
            b"unknown"
        );
    }

    #[test]
    fn app_scope_recovery_and_export_are_available_without_active_library() {
        let fixture = Fixture::new();
        let mut storage = fixture.storage();
        let external = fixture.0.join("external/target.md");
        assert!(
            storage
                .inspect_export(&external)
                .unwrap()
                .existing
                .is_none()
        );
        assert!(
            storage
                .inspect_export(&fixture.0.join("state/target.md"))
                .is_err()
        );
        let view = storage
            .open(&fixture.0.join("library"), OpenMode::CreateEmpty, now())
            .unwrap();
        let id = NoteId::generate().unwrap();
        fixture_note(&storage, id);
        let note = storage.read_note(id, None).unwrap();
        let draft = DraftSnapshot {
            library_id: view.id,
            note_id: id,
            session_id: EditorSessionId::generate().unwrap(),
            expected: note.version,
            generation: DraftGeneration::new(5),
            body: "unsaved\r\n".into(),
            captured_at: now(),
        };
        let saved = storage
            .save_recovery(&draft, RecoveryId::generate().unwrap())
            .unwrap();
        assert_eq!(saved.origin_status, RecoveryOriginStatus::Matching);
        assert!(
            storage
                .inspect_export(&fixture.0.join("library/target.md"))
                .is_err()
        );
        drop(storage);
        let storage = fixture.storage();
        let port: &dyn StoragePort = &storage;
        let (entries, issues) = port.list_recovery().unwrap();
        assert!(issues.is_empty());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].origin_status, RecoveryOriginStatus::Unavailable);
        let recovered = port.read_recovery(saved.key, &saved.version).unwrap();
        assert_eq!(recovered.body, draft.body);
        assert_eq!(
            fs::read_to_string(
                fixture
                    .0
                    .join("library/folders")
                    .join(view.default_folder_id.to_string())
                    .join(format!("{id}.md"))
            )
            .unwrap()
            .split_once("\n---\n")
            .unwrap()
            .1,
            "original\r\n"
        );
        assert!(port.inspect_export(&external).is_ok());
    }
}
