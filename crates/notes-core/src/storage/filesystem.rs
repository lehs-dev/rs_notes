// SPDX-License-Identifier: GPL-3.0-or-later
//! Concrete worker-side StoragePort. Own recovery lock before library
//! lock; never update SQLite or expose intermediate journal state.
//! Services/runtime own command validation, scheduling and token lifecycle.

use super::{
    atomic::{
        FileSnapshot, FileStamp, WriteExpectation, atomic_write, inspect, move_directory, move_file,
    },
    codec::{manifests::FolderManifest, note::NoteDocument},
    export_guard::{self, inspect_direct},
    failure,
    journal::{LockedLibrary, destructive, initialize_empty, open_existing},
    os_error,
    paths::{Dir, Name, XdgPaths, normalized_absolute, open_regular},
    recovery::{Origin, RecoveryRecord, RecoveryStore, private_file},
    settings, uncertain,
};
use crate::{
    api::{
        AffectedVersion, AppSettings, CoreError, DraftGeneration, DraftSnapshot, Effect, ErrorCode,
        ExportReceipt, FolderId, FolderInfo, FolderName, FolderVersion, LibraryAccess, LibraryId,
        LibraryIssue, NoteId, NoteLocation, NoteVersion, OpenMode, OperationId, OperationReport,
        RecoveryDraft, RecoveryId, RecoveryKey, RecoverySummary, RecoveryVersion, RestoreReceipt,
        Revision, Timestamp, VersionedNote, validate_body,
    },
    ports::storage::{
        BatchAction, ExportAuthorization, ExportObservation, LibraryScan, NoteHeader, StoragePort,
        TrashMetadata,
    },
};
use rustix::fs::{self, OFlags};
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::ffi::OsStrExt,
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

fn scan_view(library: &LockedLibrary) -> LibraryScan {
    let catalog = &library.catalog;
    let identity = library.root.identity();
    let mut evidence = b"rs-notes:library-root:v1\0".to_vec();
    evidence.extend_from_slice(&identity.device.to_be_bytes());
    evidence.extend_from_slice(&identity.inode.to_be_bytes());
    evidence.extend_from_slice(library.root.native_path().as_os_str().as_bytes());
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
                trash: record.trash.as_ref().map(|manifest| TrashMetadata {
                    original_folder_id: manifest.original_folder_id,
                    deleted_at: manifest.deleted_at,
                }),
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
        root_fingerprint: Revision::of_bytes(&evidence),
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

fn folder_parent(library: &LockedLibrary, parent: Option<FolderId>) -> Result<Dir, CoreError> {
    if let Some(id) = parent {
        return library
            .catalog
            .folders
            .get(&id)
            .map(|record| record.directory.clone())
            .ok_or_else(|| failure(ErrorCode::NotFound));
    }
    library.root.child(&Name::new("folders")?)
}

fn check_folder_name(
    library: &LockedLibrary,
    parent: Option<FolderId>,
    except: Option<FolderId>,
    name: &FolderName,
) -> Result<(), CoreError> {
    if library.catalog.folders.iter().any(|(id, record)| {
        Some(*id) != except
            && record.parent == parent
            && record.manifest.name.collision_key() == name.collision_key()
    }) {
        return Err(failure(ErrorCode::NameCollision));
    }
    Ok(())
}

fn checked_folder(
    library: &mut LockedLibrary,
    id: FolderId,
    expected: &FolderVersion,
) -> Result<(), CoreError> {
    library.scan_committed()?;
    library.catalog.ensure_writable()?;
    let folder = library
        .catalog
        .folders
        .get(&id)
        .ok_or_else(|| failure(ErrorCode::NotFound))?;
    if &folder.version != expected {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    if id == library.catalog.manifest.default_folder_id {
        return Err(failure(ErrorCode::ProtectedFolder));
    }
    library.check_lock()
}

fn folder_view(library: &LockedLibrary, id: FolderId) -> Result<FolderInfo, CoreError> {
    scan_view(library)
        .folders
        .into_iter()
        .find(|folder| folder.id == id)
        .ok_or_else(|| failure(ErrorCode::NotFound))
}

fn folder_after_publication(
    library: &mut LockedLibrary,
    id: FolderId,
    directory: &Dir,
    manifest_revision: Revision,
) -> Result<FolderInfo, CoreError> {
    (|| {
        library.scan_committed()?;
        library.catalog.ensure_writable()?;
        let record = library
            .catalog
            .folders
            .get(&id)
            .ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
        if record.directory.identity() != directory.identity()
            || record.stamp.revision != manifest_revision
        {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        folder_view(library, id)
    })()
    .map_err(uncertain)
}

fn publish_note(
    active: &mut LockedLibrary,
    folder: FolderId,
    document: &NoteDocument,
) -> Result<VersionedNote, CoreError> {
    active.scan_committed()?;
    active.catalog.ensure_writable()?;
    let id = document.id;
    if active.catalog.notes.contains_key(&id) {
        return Err(failure(ErrorCode::DuplicateId));
    }
    let target = active
        .catalog
        .folders
        .get(&folder)
        .ok_or_else(|| failure(ErrorCode::NotFound))?;
    active.check_lock()?;
    let stamp = atomic_write(
        &target.directory,
        &Name::new(format!("{id}.md"))?,
        document.original(),
        WriteExpectation::NoReplace,
        |_| Ok(()),
    )?;
    read_after_publication(active, id, &stamp)
}

/// Persist selection while both old and candidate locks are held. A
/// prepublication failure leaves the previous selection and library intact.
fn persist_selection(config: &Dir, path: &Path) -> Result<(), CoreError> {
    config.require_private()?;
    let name = Name::new("settings.toml")?;
    let prior = private_file(config, &name)?;
    let mut settings = prior
        .as_ref()
        .map(|file| settings::parse(&file.bytes))
        .transpose()?
        .unwrap_or_default();
    settings.active_library_path = Some(path.to_owned());
    let bytes = settings::encode(&settings)?;
    let expected = match prior {
        Some(old) if old.bytes == bytes => return durable_existing(config, &name, &old.stamp),
        Some(old) => WriteExpectation::Replace(old.stamp),
        None => WriteExpectation::NoReplace,
    };
    atomic_write(config, &name, &bytes, expected, |_| Ok(()))?;
    Ok(())
}

impl StoragePort for FilesystemStorage {
    fn open(
        &mut self,
        path: &Path,
        mode: OpenMode,
        now: Timestamp,
    ) -> Result<LibraryScan, CoreError> {
        let native = normalized_absolute(path)?;
        // Reject private destinations before creating even an empty root.
        for private in [&self.paths.config, &self.paths.state, &self.paths.cache] {
            if native.starts_with(normalized_absolute(private)?) {
                return Err(failure(ErrorCode::InvalidPath));
            }
        }
        let (root, created_root) = match Dir::open_root(&native) {
            Ok(root) => (root, false),
            Err(error)
                if error.code == ErrorCode::NotFound
                    && mode == OpenMode::CreateEmpty
                    && native == normalized_absolute(&self.paths.default_library())? =>
            {
                // The runtime already established this private XDG data
                // directory. Only the exact default-library child may be
                // bootstrapped; arbitrary chooser paths must already exist.
                // create_child refuses races/aliases and syncs both dirs.
                let data = Dir::open_root(&self.paths.data)?;
                data.require_private()?;
                (data.create_child(&Name::new("library")?)?, true)
            }
            Err(error) => return Err(error),
        };
        if let Some(active) = &mut self.active
            && active.root.identity() == root.identity()
        {
            if active.root.native_path() != native || mode != OpenMode::Existing {
                return Err(failure(ErrorCode::InvalidPath));
            }
            active.recover_pending()?;
            persist_selection(&self.config, &native)?;
            return Ok(scan_view(active));
        }
        // Keep the old active library and its lock until the candidate
        // has been prepared and checked, and the selection is durable.
        let prepared = match mode {
            OpenMode::Existing => open_existing(&root),
            OpenMode::CreateEmpty => initialize_empty(&root, now, |_| Ok(())),
        }
        .map_err(|mut error| {
            if created_root && error.effect == Effect::NoChange {
                // Preserve the newly created directory for an explicit
                // retry; its durable creation is already a partial effect.
                error.effect = Effect::Partial;
            }
            error
        })?;
        if let Err(mut failure) = prepared
            .check_lock()
            .and_then(|()| persist_selection(&self.config, &native))
        {
            // Creation of a candidate library may already be durable;
            // keep it intact and report that partial operation explicitly.
            if mode == OpenMode::CreateEmpty && failure.effect == Effect::NoChange {
                failure.effect = Effect::Partial;
            }
            return Err(failure);
        }
        let view = scan_view(&prepared);
        self.known.insert(native);
        self.active = Some(prepared);
        Ok(view)
    }

    fn scan(&mut self) -> Result<LibraryScan, CoreError> {
        let active = self.active_mut()?;
        active.scan_committed()?;
        Ok(scan_view(active))
    }

    fn recover(&mut self) -> Result<LibraryScan, CoreError> {
        let active = self.active_mut()?;
        active.recover_pending()?;
        Ok(scan_view(active))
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

    fn committed_notes(&mut self) -> Result<Vec<VersionedNote>, CoreError> {
        let active = self.active_mut()?;
        active.scan_committed()?;
        active
            .catalog
            .notes
            .iter()
            .filter(|(_, record)| matches!(record.location, NoteLocation::Active(_)))
            .map(|(&id, record)| record.read(id))
            .collect()
    }

    fn create_note(
        &mut self,
        folder: FolderId,
        id: NoteId,
        body: &str,
        now: Timestamp,
    ) -> Result<VersionedNote, CoreError> {
        let document = NoteDocument::create(id, now, body)?;
        publish_note(self.active_mut()?, folder, &document)
    }

    fn create_folder(
        &mut self,
        parent: Option<FolderId>,
        id: FolderId,
        name: FolderName,
        now: Timestamp,
    ) -> Result<FolderInfo, CoreError> {
        let active = self.active_mut()?;
        active.scan_committed()?;
        active.catalog.ensure_writable()?;
        if active.catalog.folders.contains_key(&id) {
            return Err(failure(ErrorCode::DuplicateId));
        }
        check_folder_name(active, parent, None, &name)?;
        let target = folder_parent(active, parent)?;
        let final_name = Name::new(id.to_string())?;
        if target.entry(&final_name)?.is_some() {
            return Err(failure(ErrorCode::NameCollision));
        }
        let bytes = FolderManifest::create(id, name, now)?.bytes()?;
        active.check_lock()?;
        // Only the final no-replace rename exposes the recognized UUID
        // directory. An interrupted private stage is never adopted as a
        // folder or recursively deleted. It contains no user note data.
        let control = active.root.child(&Name::new(".rs-notes")?)?;
        let stage_name = Name::new(format!("folder-stage-{}", OperationId::generate()?))?;
        let stage = control.create_child(&stage_name)?;
        atomic_write(
            &stage,
            &Name::new(".folder.toml")?,
            &bytes,
            WriteExpectation::NoReplace,
            |_| Ok(()),
        )?;
        active.check_lock()?;
        let moved = move_directory(&control, &stage_name, &stage, &target, &final_name)?;
        folder_after_publication(active, id, &moved, Revision::of_bytes(&bytes))
    }

    fn rename_folder(
        &mut self,
        id: FolderId,
        expected: &FolderVersion,
        name: FolderName,
    ) -> Result<FolderInfo, CoreError> {
        let active = self.active_mut()?;
        checked_folder(active, id, expected)?;
        let record = active
            .catalog
            .folders
            .get(&id)
            .ok_or_else(|| failure(ErrorCode::NotFound))?;
        check_folder_name(active, record.parent, Some(id), &name)?;
        let directory = record.directory.clone();
        let filename = Name::new(".folder.toml")?;
        if record.manifest.name == name {
            durable_existing(&directory, &filename, &record.stamp)?;
            return folder_view(active, id);
        }
        let bytes = record.manifest.renamed(name)?.bytes()?;
        let stamp = atomic_write(
            &directory,
            &filename,
            &bytes,
            WriteExpectation::Replace(record.stamp.clone()),
            |_| Ok(()),
        )?;
        folder_after_publication(active, id, &directory, stamp.revision)
    }

    fn move_folder(
        &mut self,
        id: FolderId,
        expected: &FolderVersion,
        parent: Option<FolderId>,
    ) -> Result<FolderInfo, CoreError> {
        let active = self.active_mut()?;
        checked_folder(active, id, expected)?;
        let record = active
            .catalog
            .folders
            .get(&id)
            .ok_or_else(|| failure(ErrorCode::NotFound))?;
        let source = folder_parent(active, record.parent)?;
        let destination = folder_parent(active, parent)?;
        check_folder_name(active, parent, Some(id), &record.manifest.name)?;
        if destination.includes(record.directory.identity()) {
            return Err(failure(ErrorCode::FolderCycle));
        }
        let directory = record.directory.clone();
        let name = Name::new(id.to_string())?;
        if record.parent == parent {
            durable_existing(&directory, &Name::new(".folder.toml")?, &record.stamp)?;
            directory.sync()?;
            source.sync()?;
            return folder_view(active, id);
        }
        let revision = record.stamp.revision;
        let moved = move_directory(&source, &name, &directory, &destination, &name)?;
        folder_after_publication(active, id, &moved, revision)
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

    fn trash_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        now: Timestamp,
    ) -> Result<VersionedNote, CoreError> {
        destructive::trash_note(self.active_mut()?, id, expected, now, |_| Ok(()))
    }

    fn restore_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
    ) -> Result<RestoreReceipt, CoreError> {
        let (note, used_fallback) =
            destructive::restore_note(self.active_mut()?, id, expected, |_| Ok(()))?;
        let actual_folder = note
            .note
            .location
            .folder_id()
            .ok_or_else(|| uncertain(failure(ErrorCode::InternalInvariant)))?;
        Ok(RestoreReceipt {
            note,
            actual_folder,
            used_fallback,
        })
    }

    fn purge_note(&mut self, id: NoteId, expected: &NoteVersion) -> Result<(), CoreError> {
        destructive::purge_note(self.active_mut()?, id, expected, |_| Ok(()))
    }

    fn execute_batch(
        &mut self,
        action: BatchAction,
        affected: &[AffectedVersion],
        now: Timestamp,
    ) -> Result<OperationReport, CoreError> {
        destructive::batch::execute(self.active_mut()?, action, affected, now, |_| Ok(()))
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

    fn discard_recovery(
        &self,
        key: RecoveryKey,
        expected: &RecoveryVersion,
        generation: DraftGeneration,
    ) -> Result<(), CoreError> {
        self.recovery.discard(key, expected, generation, None)
    }

    fn cleanup_recovery(
        &self,
        key: RecoveryKey,
        expected: &RecoveryVersion,
        generation: DraftGeneration,
    ) -> Result<(), CoreError> {
        let (library, origin) = self
            .observed_origin()
            .ok_or_else(|| failure(ErrorCode::WrongLocation))?;
        if library != key.library_id {
            return Err(failure(ErrorCode::WrongLocation));
        }
        self.recovery
            .discard(key, expected, generation, Some(&origin))
    }

    fn import_note(
        &mut self,
        source: &Path,
        folder: FolderId,
        id: NoteId,
        preserve_tags: bool,
        now: Timestamp,
    ) -> Result<VersionedNote, CoreError> {
        let source = normalized_absolute(source)?;
        if source.extension().and_then(|ext| ext.to_str()) != Some("md") {
            return Err(failure(ErrorCode::InvalidFormat));
        }
        let parent = Dir::open_root(
            source
                .parent()
                .ok_or_else(|| failure(ErrorCode::InvalidPath))?,
        )?;
        let name = Name::new(
            source
                .file_name()
                .ok_or_else(|| failure(ErrorCode::InvalidPath))?,
        )?;
        let file = inspect(&parent, &name)?.ok_or_else(|| failure(ErrorCode::NotFound))?;
        let document = NoteDocument::imported(&file.bytes, id, now, preserve_tags)?;
        publish_note(self.active_mut()?, folder, &document)
    }

    fn export_note(
        &mut self,
        id: NoteId,
        expected: &NoteVersion,
        destination: &Path,
        include_metadata: bool,
        authorization: &ExportAuthorization,
    ) -> Result<ExportReceipt, CoreError> {
        let protected = self.protected_roots()?;
        let active = self.active_mut()?;
        active.scan_committed()?;
        let record = active
            .catalog
            .notes
            .get(&id)
            .ok_or_else(|| failure(ErrorCode::NotFound))?;
        if &record.version != expected {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        let file = inspect(&record.directory, &record.name)?
            .ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
        if file.stamp != record.stamp {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        let document = NoteDocument::parse(&file.bytes, id)?;
        active.check_lock()?;
        let bytes = if include_metadata {
            document.original()
        } else {
            document.body.as_bytes()
        };
        export_guard::publish(destination, &protected, authorization, bytes, |_| Ok(()))
    }

    fn export_body(
        &self,
        body: &str,
        destination: &Path,
        authorization: &ExportAuthorization,
    ) -> Result<ExportReceipt, CoreError> {
        validate_body(body)?;
        export_guard::publish(
            destination,
            &self.protected_roots()?,
            authorization,
            body.as_bytes(),
            |_| Ok(()),
        )
    }

    fn inspect_export(&self, path: &Path) -> Result<ExportObservation, CoreError> {
        // App-scoped; the same guard also runs at publication.
        Ok(inspect_direct(path, &self.protected_roots()?)?.observation())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{DraftGeneration, EditorSessionId, RecoveryOriginStatus, Theme};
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
    fn default_library_bootstrap_is_explicit_private_and_persists_selection() {
        use std::os::unix::fs::PermissionsExt;

        let fixture = Fixture::new();
        let mut storage = fixture.storage();
        let default = fixture.0.join("data/library");
        assert!(!default.exists());
        let missing = storage
            .open(&default, OpenMode::Existing, now())
            .err()
            .unwrap();
        assert_eq!(missing.code, ErrorCode::NotFound);
        assert_eq!(missing.effect, Effect::NoChange);
        assert!(!default.exists());
        let unrelated = fixture.0.join("missing-custom-library");
        assert_eq!(
            storage
                .open(&unrelated, OpenMode::CreateEmpty, now())
                .err()
                .unwrap()
                .code,
            ErrorCode::NotFound
        );
        assert!(!unrelated.exists());
        let opened = storage
            .open(&default, OpenMode::CreateEmpty, now())
            .unwrap();
        assert!(opened.notes.is_empty());
        assert_eq!(
            fs::metadata(&default).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            storage.read_settings().unwrap().active_library_path,
            Some(default.clone())
        );
        let note = storage
            .create_note(
                opened.default_folder_id,
                NoteId::generate().unwrap(),
                "First note",
                now(),
            )
            .unwrap();
        drop(storage);
        let mut storage = fixture.storage();
        assert_eq!(
            storage
                .open(&default, OpenMode::Existing, now())
                .unwrap()
                .id,
            opened.id
        );
        assert_eq!(
            storage.read_note(note.note.id, None).unwrap().note.body,
            "First note"
        );
    }

    #[test]
    fn default_library_bootstrap_preserves_unknown_data_and_rejects_aliases() {
        use std::os::unix::fs::symlink;

        let fixture = Fixture::new();
        let mut storage = fixture.storage();
        let default = fixture.0.join("data/library");
        fs::DirBuilder::new().mode(0o700).create(&default).unwrap();
        fs::write(default.join("keep.txt"), b"unrelated user data").unwrap();
        assert!(
            storage
                .open(&default, OpenMode::CreateEmpty, now())
                .is_err()
        );
        assert_eq!(
            fs::read(default.join("keep.txt")).unwrap(),
            b"unrelated user data"
        );
        assert!(!default.join("library.toml").exists());
        assert!(
            storage
                .read_settings()
                .unwrap()
                .active_library_path
                .is_none()
        );
        // Move the synthetic occupied directory aside and substitute an
        // alias. A default path must not grant access through a symlink.
        let occupied = fixture.0.join("occupied");
        fs::rename(&default, &occupied).unwrap();
        symlink(&occupied, &default).unwrap();
        assert!(
            storage
                .open(&default, OpenMode::CreateEmpty, now())
                .is_err()
        );
        assert_eq!(
            fs::read(occupied.join("keep.txt")).unwrap(),
            b"unrelated user data"
        );
        assert!(!occupied.join("library.toml").exists());
        // Overlapping XDG configuration must be rejected before mkdir.
        storage.paths.data = fixture.0.join("config");
        let private_default = fixture.0.join("config/library");
        assert_eq!(
            storage
                .open(&private_default, OpenMode::CreateEmpty, now())
                .err()
                .unwrap()
                .code,
            ErrorCode::InvalidPath
        );
        assert!(!private_default.exists());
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
    #[test]
    fn create_rename_move_folder_and_note_preserve_identity_and_reject_conflicts() {
        let fixture = Fixture::new();
        let mut storage = fixture.storage();
        let view = storage
            .open(&fixture.0.join("library"), OpenMode::CreateEmpty, now())
            .unwrap();
        let id = FolderId::generate().unwrap();
        let folder = storage
            .create_folder(None, id, FolderName::new("Việt").unwrap(), now())
            .unwrap();
        assert!(matches!(
            storage.create_folder(None, FolderId::generate().unwrap(), FolderName::new("VIỆT").unwrap(), now()),
            Err(error) if error.code == ErrorCode::NameCollision
        ));
        let nested = storage
            .create_folder(
                Some(id),
                FolderId::generate().unwrap(),
                FolderName::new("Nested").unwrap(),
                now(),
            )
            .unwrap();
        assert!(matches!(
            storage.move_folder(id, &folder.version, Some(nested.id)),
            Err(error) if error.code == ErrorCode::FolderCycle
        ));
        let note_id = NoteId::generate().unwrap();
        let note = storage
            .create_note(nested.id, note_id, "original\r\n", now())
            .unwrap();
        assert!(
            storage
                .create_note(nested.id, note_id, "overwrite", now())
                .is_err()
        );
        let renamed = storage
            .rename_folder(id, &folder.version, FolderName::new("Renamed").unwrap())
            .unwrap();
        assert_ne!(renamed.version, folder.version);
        assert!(
            storage
                .move_folder(id, &folder.version, Some(view.default_folder_id))
                .is_err()
        );
        let moved = storage
            .move_folder(id, &renamed.version, Some(view.default_folder_id))
            .unwrap();
        assert_eq!(moved.id, id);
        assert_eq!(moved.parent_id, Some(view.default_folder_id));
        assert!(
            storage
                .write_body(note_id, &note.version, "stale", now())
                .is_err()
        );
        let current = storage.read_note(note_id, None).unwrap();
        assert_eq!(current.note.body, note.note.body);
        assert_eq!(current.note.revision, note.note.revision);
        assert_eq!(current.note.updated_at, note.note.updated_at);
        let default = storage
            .scan()
            .unwrap()
            .folders
            .into_iter()
            .find(|f| f.id == view.default_folder_id)
            .unwrap();
        assert!(matches!(
            storage.rename_folder(default.id, &default.version, FolderName::new("Other").unwrap()),
            Err(error) if error.code == ErrorCode::ProtectedFolder
        ));
        assert_eq!(storage.committed_notes().unwrap().len(), 1);
    }
}
