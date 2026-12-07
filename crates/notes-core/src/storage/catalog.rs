// SPDX-License-Identifier: GPL-3.0-or-later
//! Read-only directory-relative scan. No adoption, migration, repair or
//! deletion. A catalog with any managed-object ambiguity is not writable.
//! Version evidence is rechecked against the authoritative file on read;
//! the coordinator must rescan/revalidate before mutations.

use super::{
    atomic::{FileSnapshot, FileStamp, inspect},
    codec::{
        manifests::{FolderManifest, LibraryManifest, TrashManifest},
        note::NoteDocument,
    },
    failure,
    paths::{Dir, Identity, Name},
};
use crate::api::{
    AffectedIdentity, CoreError, ErrorCode, ErrorContext, FolderId, FolderVersion, LibraryIssue,
    NoteId, NoteLocation, NoteSnapshot, NoteVersion, Revision, Timestamp, VersionedNote,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::ffi::OsStrExt,
};

const MAX_DEPTH: usize = 128;
const MAX_MANAGED_ENTRIES: usize = 100_000;

pub(crate) struct FolderRecord {
    pub(crate) directory: Dir,
    pub(crate) manifest: FolderManifest,
    pub(crate) parent: Option<FolderId>,
    pub(crate) stamp: FileStamp,
    pub(crate) version: FolderVersion,
}

pub(crate) struct NoteRecord {
    pub(crate) directory: Dir,
    pub(crate) name: Name,
    pub(crate) stamp: FileStamp,
    pub(crate) location: NoteLocation,
    pub(crate) version: NoteVersion,
    pub(crate) trash: Option<TrashManifest>,
    pub(crate) trash_stamp: Option<FileStamp>,
    pub(crate) created_at: Timestamp,
    pub(crate) updated_at: Timestamp,
    pub(crate) pinned: bool,
    pub(crate) tags: Vec<String>,
}

impl NoteRecord {
    pub(crate) fn read(&self, id: NoteId) -> Result<VersionedNote, CoreError> {
        let current = required(&self.directory, &self.name)?;
        if current.stamp != self.stamp {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        if let Some(expected) = &self.trash_stamp
            && required(&self.directory, &Name::new("entry.toml")?)?.stamp != *expected
        {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        let document = NoteDocument::parse(&current.bytes, id)?;
        let note = NoteSnapshot {
            id,
            folder_id: self.location.folder_id(),
            created_at: document.created_at,
            updated_at: document.updated_at,
            pinned: document.pinned,
            tags: document.tags,
            body: document.body,
            revision: document.revision,
            location: self.location,
        };
        note.validate()?;
        Ok(VersionedNote {
            note,
            version: self.version.clone(),
        })
    }
}

pub(crate) struct Catalog {
    pub(crate) manifest: LibraryManifest,
    pub(crate) folders: BTreeMap<FolderId, FolderRecord>,
    pub(crate) notes: BTreeMap<NoteId, NoteRecord>,
    pub(crate) issues: Vec<LibraryIssue>,
    seen_folders: BTreeSet<FolderId>,
    seen_notes: BTreeSet<NoteId>,
    inspected: usize,
}

fn required(dir: &Dir, name: &Name) -> Result<FileSnapshot, CoreError> {
    inspect(dir, name)?.ok_or_else(|| failure(ErrorCode::NotFound))
}

fn append_identity(bytes: &mut Vec<u8>, id: Identity) {
    bytes.extend_from_slice(&id.device.to_be_bytes());
    bytes.extend_from_slice(&id.inode.to_be_bytes());
}

fn fingerprint(dir: &Dir, stamp: &FileStamp, name: &Name) -> [u8; 32] {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"rs-notes:path:v1\0");
    append_identity(&mut bytes, dir.root_identity());
    append_identity(&mut bytes, dir.identity());
    append_identity(&mut bytes, stamp.identity);
    let path = dir.native_path();
    bytes.extend_from_slice(path.as_os_str().as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(name.as_os_str().as_bytes());
    *Revision::of_bytes(&bytes).as_bytes()
}

fn folder_id(name: &Name) -> Option<FolderId> {
    let raw = name.as_os_str().to_str()?;
    let id = raw.parse::<FolderId>().ok()?;
    (id.to_string() == raw).then_some(id)
}

fn note_id(raw: &str) -> Option<NoteId> {
    let id = raw.parse::<NoteId>().ok()?;
    (id.to_string() == raw).then_some(id)
}

impl Catalog {
    /// Called after any required journal reconciliation. This function alone
    /// does not authorize writable open or prove a lock is held.
    pub(crate) fn scan(root: &Dir) -> Result<Self, CoreError> {
        let manifest = LibraryManifest::parse(&required(root, &Name::new("library.toml")?)?.bytes)?;
        let folders = root.child(&Name::new("folders")?)?;
        let trash = root.child(&Name::new("trash")?)?;
        let mut catalog = Self {
            manifest,
            folders: BTreeMap::new(),
            notes: BTreeMap::new(),
            issues: Vec::new(),
            seen_folders: BTreeSet::new(),
            seen_notes: BTreeSet::new(),
            inspected: 0,
        };
        catalog.scan_folders(&folders, None, 0)?;
        catalog.scan_trash(&trash)?;
        if !catalog
            .folders
            .get(&catalog.manifest.default_folder_id)
            .is_some_and(|folder| folder.parent.is_none())
        {
            catalog.issue(
                ErrorCode::ProtectedFolder,
                Some(AffectedIdentity::Folder(catalog.manifest.default_folder_id)),
            );
        }
        root.revalidate()?;
        Ok(catalog)
    }

    pub(crate) fn ensure_writable(&self) -> Result<(), CoreError> {
        if self.issues.is_empty() {
            Ok(())
        } else {
            Err(failure(ErrorCode::RecoveryRequired))
        }
    }

    fn count(&mut self) -> Result<(), CoreError> {
        self.inspected = self
            .inspected
            .checked_add(1)
            .ok_or_else(|| failure(ErrorCode::InvalidFormat))?;
        if self.inspected > MAX_MANAGED_ENTRIES {
            return Err(failure(ErrorCode::InvalidFormat));
        }
        Ok(())
    }

    fn issue(&mut self, code: ErrorCode, identity: Option<AffectedIdentity>) {
        self.issues.push(LibraryIssue {
            code,
            context: ErrorContext {
                affected: identity.into_iter().collect(),
                ..ErrorContext::default()
            },
        });
    }

    fn scan_folders(
        &mut self,
        parent_dir: &Dir,
        parent: Option<FolderId>,
        depth: usize,
    ) -> Result<(), CoreError> {
        if depth > MAX_DEPTH {
            return Err(failure(ErrorCode::InvalidFormat));
        }
        let mut sibling_names = BTreeSet::new();
        for name in parent_dir.names()? {
            self.count()?;
            if let Some(id) = folder_id(&name) {
                let unique = self.seen_folders.insert(id);
                if !unique {
                    self.folders.remove(&id);
                    self.issue(ErrorCode::DuplicateId, Some(AffectedIdentity::Folder(id)));
                }
                let result = (|| {
                    let directory = parent_dir.child(&name)?;
                    let manifest_name = Name::new(".folder.toml")?;
                    let file = required(&directory, &manifest_name)?;
                    let manifest = FolderManifest::parse(&file.bytes, id)?;
                    let mut evidence =
                        fingerprint(&directory, &file.stamp, &manifest_name).to_vec();
                    evidence.extend_from_slice(file.stamp.revision.as_bytes());
                    let version = FolderVersion::from_verified_bytes(
                        *Revision::of_bytes(&evidence).as_bytes(),
                    );
                    Ok::<_, CoreError>(FolderRecord {
                        directory,
                        manifest,
                        parent,
                        stamp: file.stamp,
                        version,
                    })
                })();
                match result {
                    Ok(record) => {
                        if !sibling_names.insert(record.manifest.name.collision_key().to_owned()) {
                            self.issue(
                                ErrorCode::NameCollision,
                                Some(AffectedIdentity::Folder(id)),
                            );
                        }
                        // Traverse physical children even when a folder ID is
                        // duplicated, but never allow ambiguous catalog writes.
                        let directory = record.directory.clone();
                        if unique {
                            self.folders.insert(id, record);
                        }
                        self.scan_folders(&directory, Some(id), depth + 1)?;
                    }
                    Err(error) => self.issue(error.code, Some(AffectedIdentity::Folder(id))),
                }
            } else if let Some(id) = name
                .as_os_str()
                .to_str()
                .and_then(|raw| raw.strip_suffix(".md"))
                .and_then(note_id)
            {
                if let Some(parent) = parent {
                    self.scan_note(parent_dir, name, id, NoteLocation::Active(parent), None);
                } else {
                    self.issue(ErrorCode::WrongLocation, Some(AffectedIdentity::Note(id)));
                }
            }
            // Unknown files/directories are not traversed, adopted or removed.
        }
        Ok(())
    }

    fn scan_note(
        &mut self,
        dir: &Dir,
        name: Name,
        id: NoteId,
        location: NoteLocation,
        trash: Option<(TrashManifest, FileStamp)>,
    ) {
        let unique = self.seen_notes.insert(id);
        if !unique {
            self.notes.remove(&id);
            self.issue(ErrorCode::DuplicateId, Some(AffectedIdentity::Note(id)));
        }
        let result = (|| {
            let file = required(dir, &name)?;
            let document = NoteDocument::parse(&file.bytes, id)?;
            let mut path_identity = fingerprint(dir, &file.stamp, &name);
            let (trash, trash_stamp) = if let Some((manifest, stamp)) = trash {
                let current = required(dir, &Name::new("entry.toml")?)?;
                if current.stamp != stamp {
                    return Err(failure(ErrorCode::RevisionConflict));
                }
                let mut evidence = b"rs-notes:trash-version:v1\0".to_vec();
                evidence.extend_from_slice(&path_identity);
                append_identity(&mut evidence, stamp.identity);
                evidence.extend_from_slice(stamp.revision.as_bytes());
                path_identity = *Revision::of_bytes(&evidence).as_bytes();
                (Some(manifest), Some(stamp))
            } else {
                (None, None)
            };
            let version =
                NoteVersion::from_verified_parts(document.revision, location, path_identity);
            Ok::<_, CoreError>(NoteRecord {
                directory: dir.clone(),
                name,
                stamp: file.stamp,
                location,
                version,
                trash,
                trash_stamp,
                created_at: document.created_at,
                updated_at: document.updated_at,
                pinned: document.pinned,
                tags: document.tags,
            })
        })();
        match result {
            Ok(record) if unique => {
                self.notes.insert(id, record);
            }
            Ok(_) => {}
            Err(error) => self.issue(error.code, Some(AffectedIdentity::Note(id))),
        }
    }

    fn scan_trash(&mut self, root: &Dir) -> Result<(), CoreError> {
        for name in root.names()? {
            self.count()?;
            let Some(id) = name.as_os_str().to_str().and_then(note_id) else {
                continue;
            };
            let result = (|| {
                let entry = root.child(&name)?;
                let file = required(&entry, &Name::new("entry.toml")?)?;
                let manifest = TrashManifest::parse(&file.bytes, id)?;
                Ok::<_, CoreError>((entry, (manifest, file.stamp)))
            })();
            match result {
                Ok((entry, manifest)) => self.scan_note(
                    &entry,
                    Name::new("note.md")?,
                    id,
                    NoteLocation::Trash,
                    Some(manifest),
                ),
                Err(error) => {
                    if !self.seen_notes.insert(id) {
                        self.notes.remove(&id);
                        self.issue(ErrorCode::DuplicateId, Some(AffectedIdentity::Note(id)));
                    }
                    self.issue(error.code, Some(AffectedIdentity::Note(id)));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::{FolderName, LibraryId, OperationId, Timestamp},
        storage::atomic::{WriteExpectation, atomic_write},
    };
    use std::{env, fs, os::unix::fs::symlink, path::PathBuf};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let base =
                env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from);
            let path = base.join(format!(
                "rs-notes-catalog-{}",
                OperationId::generate().unwrap()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn root(&self) -> Dir {
            Dir::open_root(&self.0).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn time() -> Timestamp {
        "2026-12-05T00:00:00Z".parse().unwrap()
    }
    fn write(dir: &Dir, name: &str, bytes: &[u8]) {
        atomic_write(
            dir,
            &Name::new(name).unwrap(),
            bytes,
            WriteExpectation::NoReplace,
            |_| Ok(()),
        )
        .unwrap();
    }
    fn folder(parent: &Dir, id: FolderId, display: &str) -> Dir {
        let directory = parent
            .create_child(&Name::new(id.to_string()).unwrap())
            .unwrap();
        let manifest =
            FolderManifest::create(id, FolderName::new(display).unwrap(), time()).unwrap();
        write(&directory, ".folder.toml", &manifest.bytes().unwrap());
        directory
    }
    fn library(root: &Dir) -> (FolderId, Dir, Dir, Dir) {
        let id = LibraryId::generate().unwrap();
        let default = FolderId::generate().unwrap();
        write(
            root,
            "library.toml",
            &LibraryManifest::create(id, default)
                .unwrap()
                .bytes()
                .unwrap(),
        );
        let folders = root.create_child(&Name::new("folders").unwrap()).unwrap();
        let trash = root.create_child(&Name::new("trash").unwrap()).unwrap();
        let notes = folder(&folders, default, "Notes");
        (default, folders, notes, trash)
    }
    fn note(dir: &Dir, id: NoteId, body: &str) {
        write(
            dir,
            &format!("{id}.md"),
            NoteDocument::create(id, time(), body).unwrap().original(),
        );
    }

    #[test]
    fn nested_scan_and_versioned_read_never_modify_unknown_files() {
        let fixture = Fixture::new();
        let root = fixture.root();
        let (default, _, notes, _) = library(&root);
        let child_id = FolderId::generate().unwrap();
        let child = folder(&notes, child_id, "Nested");
        let id = NoteId::generate().unwrap();
        note(&child, id, "\n# Tiếng Việt\r\n");
        fs::write(child.native_path().join("unknown.md"), b"# external").unwrap();
        fs::create_dir(child.native_path().join("unknown-directory")).unwrap();
        fs::write(child.native_path().join("unknown-directory/keep"), b"keep").unwrap();
        let catalog = Catalog::scan(&root).unwrap();
        catalog.ensure_writable().unwrap();
        assert_eq!(catalog.manifest.default_folder_id, default);
        assert_eq!(catalog.folders[&child_id].parent, Some(default));
        assert_eq!(catalog.notes.len(), 1);
        let record = &catalog.notes[&id];
        let snapshot = record.read(id).unwrap();
        assert_eq!(snapshot.note.body, "\n# Tiếng Việt\r\n");
        assert_eq!(snapshot.note.folder_id, Some(child_id));
        assert_eq!(
            fs::read(child.native_path().join("unknown.md")).unwrap(),
            b"# external"
        );
        assert_eq!(
            fs::read(child.native_path().join("unknown-directory/keep")).unwrap(),
            b"keep"
        );
        fs::write(
            child.native_path().join(format!("{id}.md")),
            b"external changed",
        )
        .unwrap();
        assert!(matches!(record.read(id), Err(error) if error.code == ErrorCode::RevisionConflict));
    }

    #[test]
    fn duplicate_active_trash_identity_is_not_picked_arbitrarily() {
        let fixture = Fixture::new();
        let root = fixture.root();
        let (default, _, notes, trash) = library(&root);
        let id = NoteId::generate().unwrap();
        note(&notes, id, "active");
        let entry = trash
            .create_child(&Name::new(id.to_string()).unwrap())
            .unwrap();
        write(
            &entry,
            "note.md",
            NoteDocument::create(id, time(), "trashed")
                .unwrap()
                .original(),
        );
        let manifest =
            TrashManifest::create(id, default, time(), &format!("folders/{default}/{id}.md"))
                .unwrap();
        write(&entry, "entry.toml", &manifest.bytes().unwrap());
        let catalog = Catalog::scan(&root).unwrap();
        assert!(!catalog.notes.contains_key(&id));
        assert!(
            catalog
                .issues
                .iter()
                .any(|issue| issue.code == ErrorCode::DuplicateId)
        );
        assert!(catalog.ensure_writable().is_err());
        assert!(notes.native_path().join(format!("{id}.md")).is_file());
        assert!(entry.native_path().join("note.md").is_file());
    }

    #[test]
    fn duplicate_folders_casefold_collision_and_managed_symlink_block_writes() {
        let fixture = Fixture::new();
        let root = fixture.root();
        let (_, folders, notes, _) = library(&root);
        let first = FolderId::generate().unwrap();
        let a = folder(&folders, first, "Việt");
        let b = folder(&folders, FolderId::generate().unwrap(), "VIỆT");
        folder(&b, first, "Duplicate");
        let id = NoteId::generate().unwrap();
        let outside = fixture.0.join("outside.md");
        fs::write(&outside, b"untouched").unwrap();
        symlink(&outside, notes.native_path().join(format!("{id}.md"))).unwrap();
        let catalog = Catalog::scan(&root).unwrap();
        assert!(!catalog.folders.contains_key(&first));
        assert!(!catalog.notes.contains_key(&id));
        assert!(
            catalog
                .issues
                .iter()
                .any(|issue| issue.code == ErrorCode::NameCollision)
        );
        assert!(
            catalog
                .issues
                .iter()
                .any(|issue| issue.code == ErrorCode::DuplicateId)
        );
        assert!(catalog.ensure_writable().is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"untouched");
        assert!(a.native_path().is_dir());
    }

    #[test]
    fn moved_ancestor_changes_version_even_when_note_bytes_and_inode_match() {
        let fixture = Fixture::new();
        let root = fixture.root();
        let (_, folders, notes, _) = library(&root);
        let child_id = FolderId::generate().unwrap();
        let child = folder(&notes, child_id, "Nested");
        let id = NoteId::generate().unwrap();
        note(&child, id, "body");
        let before = Catalog::scan(&root).unwrap();
        let old = &before.notes[&id];
        let moved = super::super::atomic::move_directory(
            &notes,
            &Name::new(child_id.to_string()).unwrap(),
            &child,
            &folders,
            &Name::new(child_id.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(moved.identity(), child.identity());
        let after = Catalog::scan(&root).unwrap();
        after.ensure_writable().unwrap();
        let new = &after.notes[&id];
        assert_eq!(old.stamp.identity, new.stamp.identity);
        assert_eq!(old.stamp.revision, new.stamp.revision);
        assert_ne!(old.version, new.version);
        assert!(old.read(id).is_err());
    }
}
