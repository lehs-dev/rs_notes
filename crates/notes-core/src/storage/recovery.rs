// SPDX-License-Identifier: GPL-3.0-or-later
//! Private recovery snapshot v1. A recovery record is not note authority.
//! The store owns its stable application lock; runtime owns epoch admission,
//! session lifecycle/watermarks and lock ordering against active libraries.

use super::codec::record::{digest, exact_keys, field, hex, object, parse_id, parse_u64, unhex};
use super::{
    atomic::{
        FileSnapshot, FileStamp, WriteExpectation, WriteStage, atomic_write, inspect,
        remove_verified,
    },
    failure,
    lock::StableLock,
    os_error,
    paths::{Dir, Identity, Name},
    uncertain,
};
use crate::api::{
    AffectedIdentity, CoreError, DraftGeneration, EditorSessionId, ErrorCode, ErrorContext,
    FolderId, LibraryId, LibraryIssue, NoteId, NoteLocation, RecoveryDraft, RecoveryId,
    RecoveryKey, RecoveryOriginStatus, RecoverySummary, RecoveryVersion, Revision, Timestamp,
    validate_body,
};
use rustix::fs::{self, Mode};
use std::{io, os::unix::ffi::OsStrExt};
use toml::{Table, Value};

fn invalid() -> CoreError {
    failure(ErrorCode::CorruptMetadata)
}

/// Native path bytes are stored losslessly, never interpreted as a
/// capability. A moved/unverifiable root or copied library is unresolved.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Origin {
    native_path: Vec<u8>,
    identity: Identity,
}

impl Origin {
    pub(crate) fn capture(root: &Dir) -> Result<Self, CoreError> {
        root.revalidate()?;
        let native_path = root.native_path().as_os_str().as_bytes().to_vec();
        Ok(Self {
            native_path,
            identity: root.identity(),
        })
    }

    pub(super) fn parse(table: &Table) -> Result<Self, CoreError> {
        exact_keys(table, &["path_hex", "device", "inode"])?;
        let native_path = unhex(field(table, "path_hex")?)?;
        if native_path.first() != Some(&b'/')
            || native_path.len() < 2
            || native_path[1..]
                .split(|&byte| byte == b'/')
                .any(|part| part.is_empty() || matches!(part, b"." | b"..") || part.contains(&0))
        {
            return Err(invalid());
        }
        let identity = Identity {
            device: parse_u64(field(table, "device")?)?,
            inode: parse_u64(field(table, "inode")?)?,
        };
        if identity.inode == 0 {
            return Err(invalid());
        }
        Ok(Self {
            native_path,
            identity,
        })
    }

    pub(super) fn table(&self) -> Table {
        Table::from_iter([
            ("path_hex".into(), Value::String(hex(&self.native_path))),
            (
                "device".into(),
                Value::String(self.identity.device.to_string()),
            ),
            (
                "inode".into(),
                Value::String(self.identity.inode.to_string()),
            ),
        ])
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RecoveryRecord {
    pub(crate) key: RecoveryKey,
    pub(crate) origin: Origin,
    pub(crate) generation: DraftGeneration,
    pub(crate) base_revision: Revision,
    pub(crate) base_location: NoteLocation,
    pub(crate) captured_at: Timestamp,
    pub(crate) body: String,
}

impl RecoveryRecord {
    fn parse(
        bytes: &[u8],
        library: LibraryId,
        note: NoteId,
        recovery: RecoveryId,
    ) -> Result<Self, CoreError> {
        let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
        if text.contains('\0') {
            return Err(invalid());
        }
        let table = text.parse::<Table>().map_err(|_| invalid())?;
        match table.get("schema_version").and_then(Value::as_integer) {
            Some(1) => {}
            Some(_) => return Err(failure(ErrorCode::UnsupportedSchema)),
            None => return Err(invalid()),
        }
        exact_keys(
            &table,
            &[
                "schema_version",
                "recovery_id",
                "library_id",
                "library_origin",
                "note_id",
                "editor_session_id",
                "generation",
                "base_revision",
                "base_location",
                "captured_at",
                "body",
                "body_sha256",
            ],
        )?;
        let key = RecoveryKey {
            library_id: parse_id(field(&table, "library_id")?)?,
            note_id: parse_id(field(&table, "note_id")?)?,
            session_id: parse_id::<EditorSessionId>(field(&table, "editor_session_id")?)?,
            recovery_id: parse_id(field(&table, "recovery_id")?)?,
        };
        if key.library_id != library || key.note_id != note || key.recovery_id != recovery {
            return Err(failure(ErrorCode::WrongLocation));
        }
        let origin = Origin::parse(object(&table, "library_origin")?)?;
        let generation = table
            .get("generation")
            .and_then(Value::as_integer)
            .and_then(|value| u64::try_from(value).ok())
            .map(DraftGeneration::new)
            .ok_or_else(invalid)?;
        let base_revision = digest(field(&table, "base_revision")?)?;
        let location = object(&table, "base_location")?;
        let base_location = match field(location, "kind")? {
            "active" => {
                exact_keys(location, &["kind", "folder_id"])?;
                NoteLocation::Active(parse_id::<FolderId>(field(location, "folder_id")?)?)
            }
            "trash" => {
                exact_keys(location, &["kind"])?;
                NoteLocation::Trash
            }
            _ => return Err(invalid()),
        };
        let captured_at = field(&table, "captured_at")?
            .parse()
            .map_err(|_| invalid())?;
        let body = field(&table, "body")?.to_owned();
        validate_body(&body)?;
        if digest(field(&table, "body_sha256")?)? != Revision::of_bytes(body.as_bytes()) {
            return Err(invalid());
        }
        Ok(Self {
            key,
            origin,
            generation,
            base_revision,
            base_location,
            captured_at,
            body,
        })
    }

    fn bytes(&self) -> Result<Vec<u8>, CoreError> {
        validate_body(&self.body)?;
        let generation =
            i64::try_from(self.generation.get()).map_err(|_| failure(ErrorCode::InvalidInput))?;
        let location = match self.base_location {
            NoteLocation::Active(id) => Table::from_iter([
                ("kind".into(), Value::String("active".into())),
                ("folder_id".into(), Value::String(id.to_string())),
            ]),
            NoteLocation::Trash => {
                Table::from_iter([("kind".into(), Value::String("trash".into()))])
            }
        };
        let table = Table::from_iter([
            ("schema_version".into(), Value::Integer(1)),
            (
                "recovery_id".into(),
                Value::String(self.key.recovery_id.to_string()),
            ),
            (
                "library_id".into(),
                Value::String(self.key.library_id.to_string()),
            ),
            ("library_origin".into(), Value::Table(self.origin.table())),
            (
                "note_id".into(),
                Value::String(self.key.note_id.to_string()),
            ),
            (
                "editor_session_id".into(),
                Value::String(self.key.session_id.to_string()),
            ),
            ("generation".into(), Value::Integer(generation)),
            (
                "base_revision".into(),
                Value::String(hex(self.base_revision.as_bytes())),
            ),
            ("base_location".into(), Value::Table(location)),
            (
                "captured_at".into(),
                Value::String(self.captured_at.to_rfc3339()),
            ),
            ("body".into(), Value::String(self.body.clone())),
            (
                "body_sha256".into(),
                Value::String(hex(Revision::of_bytes(self.body.as_bytes()).as_bytes())),
            ),
        ]);
        let bytes = toml::to_string(&table).map_err(|_| invalid())?.into_bytes();
        let parsed = Self::parse(
            &bytes,
            self.key.library_id,
            self.key.note_id,
            self.key.recovery_id,
        )?;
        if parsed.key != self.key
            || parsed.origin != self.origin
            || parsed.generation != self.generation
            || parsed.base_revision != self.base_revision
            || parsed.base_location != self.base_location
            || parsed.body != self.body
            || parsed.captured_at.to_rfc3339() != self.captured_at.to_rfc3339()
        {
            return Err(invalid());
        }
        Ok(bytes)
    }
}

pub(crate) struct StoredRecovery {
    pub(crate) record: RecoveryRecord,
    pub(crate) version: RecoveryVersion,
    stamp: FileStamp,
}

impl StoredRecovery {
    fn from_file(
        file: FileSnapshot,
        dir: &Dir,
        library: LibraryId,
        note: NoteId,
        recovery: RecoveryId,
    ) -> Result<Self, CoreError> {
        let record = RecoveryRecord::parse(&file.bytes, library, note, recovery)?;
        let mut evidence = b"rs-notes:recovery:v1\0".to_vec();
        evidence.extend_from_slice(&dir.root_identity().device.to_be_bytes());
        evidence.extend_from_slice(&dir.root_identity().inode.to_be_bytes());
        evidence.extend_from_slice(&dir.identity().device.to_be_bytes());
        evidence.extend_from_slice(&dir.identity().inode.to_be_bytes());
        evidence.extend_from_slice(&file.stamp.identity.device.to_be_bytes());
        evidence.extend_from_slice(&file.stamp.identity.inode.to_be_bytes());
        evidence.extend_from_slice(file.stamp.revision.as_bytes());
        evidence.extend_from_slice(dir.native_path().as_os_str().as_bytes());
        let version =
            RecoveryVersion::from_verified_bytes(*Revision::of_bytes(&evidence).as_bytes());
        Ok(Self {
            record,
            version,
            stamp: file.stamp,
        })
    }

    pub(crate) fn summary(&self, observed: Option<(LibraryId, &Origin)>) -> RecoverySummary {
        let origin_status = match observed {
            Some((id, origin)) if id == self.record.key.library_id => {
                if origin == &self.record.origin {
                    RecoveryOriginStatus::Matching
                } else {
                    RecoveryOriginStatus::Unresolved
                }
            }
            _ => RecoveryOriginStatus::Unavailable,
        };
        RecoverySummary {
            key: self.record.key,
            version: self.version.clone(),
            generation: self.record.generation,
            captured_at: self.record.captured_at,
            origin_status,
            base_revision: self.record.base_revision,
            base_location: self.record.base_location,
            issue: None,
        }
    }

    pub(crate) fn draft(&self, observed: Option<(LibraryId, &Origin)>) -> RecoveryDraft {
        RecoveryDraft {
            summary: self.summary(observed),
            body: self.record.body.clone(),
            body_sha256: Revision::of_bytes(self.record.body.as_bytes()),
        }
    }
}

pub(crate) struct RecoveryListing {
    pub(crate) entries: Vec<RecoverySummary>,
    pub(crate) issues: Vec<LibraryIssue>,
}

/// Owns the state-root lock until drop. No other writer or library resource
/// should be acquired before this store by the runtime composition root.
pub(crate) struct RecoveryStore {
    root: Dir,
    lock: StableLock,
}

fn child_private(parent: &Dir, name: &Name, create: bool) -> Result<Dir, CoreError> {
    let child = match parent.child(name) {
        Ok(child) => child,
        Err(error) if error.code == ErrorCode::NotFound && create => parent.create_child(name)?,
        Err(error) => return Err(error),
    };
    child.require_private()?;
    Ok(child)
}

pub(super) fn private_file(dir: &Dir, name: &Name) -> Result<Option<FileSnapshot>, CoreError> {
    let Some((_held, stat)) = dir.entry(name)? else {
        return Ok(None);
    };
    if Mode::from_raw_mode(stat.st_mode) != (Mode::RUSR | Mode::WUSR) {
        return Err(failure(ErrorCode::PermissionDenied));
    }
    let file = inspect(dir, name)?.ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
    if file.stamp.identity != Identity::of(&stat) || !file.stamp.is_private() {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    Ok(Some(file))
}

fn filename(id: RecoveryId) -> Result<Name, CoreError> {
    Name::new(format!("{id}.toml"))
}

impl RecoveryStore {
    pub(crate) fn open(state: &Dir) -> Result<Self, CoreError> {
        state.require_private()?;
        let lock = StableLock::acquire_recovery(state)?;
        let root = child_private(state, &Name::new("recovery")?, true)?;
        lock.check()?;
        Ok(Self { root, lock })
    }

    fn directory(&self, library: LibraryId, note: NoteId, create: bool) -> Result<Dir, CoreError> {
        self.lock.check()?;
        self.root.require_private()?;
        let library_dir = child_private(&self.root, &Name::new(library.to_string())?, create)?;
        child_private(&library_dir, &Name::new(note.to_string())?, create)
    }

    fn stored(
        dir: &Dir,
        library: LibraryId,
        note: NoteId,
        id: RecoveryId,
    ) -> Result<Option<StoredRecovery>, CoreError> {
        private_file(dir, &filename(id)?)?
            .map(|file| StoredRecovery::from_file(file, dir, library, note, id))
            .transpose()
    }

    pub(crate) fn read(
        &self,
        key: RecoveryKey,
        expected: &RecoveryVersion,
    ) -> Result<StoredRecovery, CoreError> {
        let dir = self.directory(key.library_id, key.note_id, false)?;
        let stored = Self::stored(&dir, key.library_id, key.note_id, key.recovery_id)?
            .ok_or_else(|| failure(ErrorCode::NotFound))?;
        if stored.record.key != key || &stored.version != expected {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        self.lock.check()?;
        Ok(stored)
    }

    /// Exact version binds the record bytes, stored origin, and file identity.
    /// Explicit app-scoped discard does not need a currently open library.
    pub(crate) fn discard(
        &self,
        key: RecoveryKey,
        expected: &RecoveryVersion,
        generation: DraftGeneration,
        required_origin: Option<&Origin>,
    ) -> Result<(), CoreError> {
        let dir = self.directory(key.library_id, key.note_id, false)?;
        let stored = Self::stored(&dir, key.library_id, key.note_id, key.recovery_id)?
            .ok_or_else(|| failure(ErrorCode::NotFound))?;
        if stored.record.key != key
            || &stored.version != expected
            || stored.record.generation != generation
            || required_origin.is_some_and(|origin| origin != &stored.record.origin)
        {
            return Err(failure(ErrorCode::RevisionConflict));
        }
        self.lock.check()?;
        remove_verified(&dir, &filename(key.recovery_id)?, &stored.stamp)?;
        self.lock.check().map_err(uncertain)
    }

    pub(crate) fn save(
        &self,
        record: &RecoveryRecord,
        fault: impl FnMut(WriteStage) -> io::Result<()>,
    ) -> Result<StoredRecovery, CoreError> {
        let bytes = record.bytes()?;
        let key = record.key;
        let dir = self.directory(key.library_id, key.note_id, true)?;
        let name = filename(key.recovery_id)?;
        let old = Self::stored(&dir, key.library_id, key.note_id, key.recovery_id)?;
        let expectation = if let Some(old) = old {
            if old.record.key != key
                || old.record.origin != record.origin
                || old.record.generation > record.generation
            {
                return Err(failure(ErrorCode::RevisionConflict));
            }
            if old.record.generation == record.generation {
                if old.record.body != record.body
                    || old.record.base_revision != record.base_revision
                    || old.record.base_location != record.base_location
                {
                    return Err(failure(ErrorCode::RevisionConflict));
                }
                // Existing durable generation. Do not rewrite just to update
                // captured_at. Re-sync file and directory before acknowledging.
                let Some((fd, _)) = super::paths::open_regular(&dir, &name, fs::OFlags::RDONLY)?
                else {
                    return Err(failure(ErrorCode::RevisionConflict));
                };
                fs::fsync(&fd).map_err(os_error)?;
                dir.sync()?;
                let verified = Self::stored(&dir, key.library_id, key.note_id, key.recovery_id)?
                    .ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
                if verified.stamp != old.stamp {
                    return Err(failure(ErrorCode::RevisionConflict));
                }
                self.lock.check()?;
                return Ok(verified);
            }
            WriteExpectation::Replace(old.stamp)
        } else {
            // The runtime owns stream lifecycle; reject accidental second
            // live record for the same session at the persistent boundary.
            for entry in dir.names()? {
                let Some(raw) = entry
                    .as_os_str()
                    .to_str()
                    .and_then(|name| name.strip_suffix(".toml"))
                else {
                    continue;
                };
                let Ok(id) = parse_id::<RecoveryId>(raw) else {
                    continue;
                };
                let existing = Self::stored(&dir, key.library_id, key.note_id, id)?
                    .ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
                if existing.record.key.session_id == key.session_id {
                    return Err(failure(ErrorCode::RevisionConflict));
                }
            }
            WriteExpectation::NoReplace
        };
        self.lock.check()?;
        let stamp = atomic_write(&dir, &name, &bytes, expectation, fault)?;
        let result = (|| {
            self.lock.check()?;
            let stored = Self::stored(&dir, key.library_id, key.note_id, key.recovery_id)?
                .ok_or_else(|| failure(ErrorCode::RevisionConflict))?;
            if stored.stamp != stamp {
                return Err(failure(ErrorCode::RevisionConflict));
            }
            Ok(stored)
        })();
        result.map_err(uncertain)
    }

    pub(crate) fn list(
        &self,
        observed: Option<(LibraryId, &Origin)>,
    ) -> Result<RecoveryListing, CoreError> {
        self.lock.check()?;
        self.root.require_private()?;
        let mut listing = RecoveryListing {
            entries: Vec::new(),
            issues: Vec::new(),
        };
        for library_name in self.root.names()? {
            let Some(library) = library_name
                .as_os_str()
                .to_str()
                .and_then(|value| parse_id::<LibraryId>(value).ok())
            else {
                continue;
            };
            let library_dir = match child_private(&self.root, &library_name, false) {
                Ok(dir) => dir,
                Err(error) => {
                    listing.issue(error.code, AffectedIdentity::Library(library));
                    continue;
                }
            };
            for note_name in library_dir.names()? {
                let Some(note) = note_name
                    .as_os_str()
                    .to_str()
                    .and_then(|value| parse_id::<NoteId>(value).ok())
                else {
                    continue;
                };
                let dir = match child_private(&library_dir, &note_name, false) {
                    Ok(dir) => dir,
                    Err(error) => {
                        listing.issue(error.code, AffectedIdentity::Note(note));
                        continue;
                    }
                };
                for name in dir.names()? {
                    let Some(id) = name
                        .as_os_str()
                        .to_str()
                        .and_then(|value| value.strip_suffix(".toml"))
                        .and_then(|value| parse_id::<RecoveryId>(value).ok())
                    else {
                        continue;
                    };
                    match Self::stored(&dir, library, note, id) {
                        Ok(Some(stored)) => listing.entries.push(stored.summary(observed)),
                        Ok(None) => listing
                            .issue(ErrorCode::RevisionConflict, AffectedIdentity::Recovery(id)),
                        Err(error) => listing.issue(error.code, AffectedIdentity::Recovery(id)),
                    }
                }
            }
        }
        self.lock.check()?;
        Ok(listing)
    }
}

impl RecoveryListing {
    fn issue(&mut self, code: ErrorCode, affected: AffectedIdentity) {
        self.issues.push(LibraryIssue {
            code,
            context: ErrorContext {
                affected: vec![affected],
                ..Default::default()
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{domain::OperationId, error::Effect};
    use std::{
        env, fs as stdfs,
        io::{BufRead, BufReader, Write},
        os::unix::{
            fs::{DirBuilderExt, MetadataExt},
            process::ExitStatusExt,
        },
        path::PathBuf,
        process::{Command, Stdio},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let base =
                env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from);
            let path = base.join(format!(
                "rs-notes-recovery-{}",
                OperationId::generate().unwrap()
            ));
            stdfs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            Self(path)
        }
        fn root(&self) -> Dir {
            Dir::open_root(&self.0).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            stdfs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn record(origin: Origin) -> RecoveryRecord {
        RecoveryRecord {
            key: RecoveryKey {
                library_id: LibraryId::generate().unwrap(),
                note_id: NoteId::generate().unwrap(),
                session_id: EditorSessionId::generate().unwrap(),
                recovery_id: RecoveryId::generate().unwrap(),
            },
            origin,
            generation: DraftGeneration::new(1),
            base_revision: Revision::of_bytes(b"original note"),
            base_location: NoteLocation::Active(FolderId::generate().unwrap()),
            captured_at: "2026-12-05T00:00:00Z".parse().unwrap(),
            body: "\r\nTiếng Việt 😀\r\n\t tail  \r\n".into(),
        }
    }

    #[test]
    fn exact_body_restart_and_private_lock_modes() {
        let fixture = Fixture::new();
        let library = Fixture::new();
        let root = fixture.root();
        let record = record(Origin::capture(&library.root()).unwrap());
        let store = RecoveryStore::open(&root).unwrap();
        let saved = store.save(&record, |_| Ok(())).unwrap();
        let lock_meta = stdfs::metadata(fixture.0.join("recovery.lock")).unwrap();
        assert_eq!(lock_meta.mode() & 0o777, 0o600);
        assert!(
            matches!(RecoveryStore::open(&root), Err(error) if error.code == ErrorCode::LibraryLocked)
        );
        let file = fixture
            .0
            .join("recovery")
            .join(record.key.library_id.to_string())
            .join(record.key.note_id.to_string())
            .join(format!("{}.toml", record.key.recovery_id));
        assert_eq!(stdfs::metadata(&file).unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            stdfs::metadata(file.parent().unwrap()).unwrap().mode() & 0o777,
            0o700
        );
        drop(store);
        let reopened = RecoveryStore::open(&root).unwrap();
        let loaded = reopened.read(record.key, &saved.version).unwrap();
        assert_eq!(loaded.record.body.as_bytes(), record.body.as_bytes());
        assert_eq!(loaded.record.generation, record.generation);
        assert_eq!(
            stdfs::metadata(fixture.0.join("recovery.lock"))
                .unwrap()
                .ino(),
            lock_meta.ino()
        );
        assert_eq!(
            loaded.draft(None).body_sha256,
            Revision::of_bytes(record.body.as_bytes())
        );
        assert_eq!(reopened.list(None).unwrap().entries.len(), 1);
    }

    #[test]
    fn independent_sessions_and_copied_origins_never_share_stream() {
        let fixture = Fixture::new();
        let library = Fixture::new();
        let copied = Fixture::new();
        let origin = Origin::capture(&library.root()).unwrap();
        let copied_origin = Origin::capture(&copied.root()).unwrap();
        let store = RecoveryStore::open(&fixture.root()).unwrap();
        let first = record(origin.clone());
        let one = store.save(&first, |_| Ok(())).unwrap();
        let mut second = first.clone();
        second.key.session_id = EditorSessionId::generate().unwrap();
        second.key.recovery_id = RecoveryId::generate().unwrap();
        second.generation = DraftGeneration::new(100);
        second.body = "other session".into();
        store.save(&second, |_| Ok(())).unwrap();
        let listed = store.list(Some((first.key.library_id, &origin))).unwrap();
        assert_eq!(listed.entries.len(), 2);
        assert!(
            listed
                .entries
                .iter()
                .all(|entry| entry.origin_status == RecoveryOriginStatus::Matching)
        );
        assert!(
            store
                .list(Some((first.key.library_id, &copied_origin)))
                .unwrap()
                .entries
                .iter()
                .all(|entry| entry.origin_status == RecoveryOriginStatus::Unresolved)
        );
        let mut wrong = first.clone();
        wrong.origin = copied_origin;
        wrong.generation = DraftGeneration::new(101);
        assert!(
            matches!(store.save(&wrong, |_| Ok(())), Err(error) if error.code == ErrorCode::RevisionConflict)
        );
        assert_eq!(
            store.read(first.key, &one.version).unwrap().record.body,
            first.body
        );
        let mut collision = first.clone();
        collision.key.recovery_id = RecoveryId::generate().unwrap();
        assert!(store.save(&collision, |_| Ok(())).is_err());
    }

    #[test]
    fn generation_order_and_publication_faults_are_explicit() {
        let fixture = Fixture::new();
        let library = Fixture::new();
        let store = RecoveryStore::open(&fixture.root()).unwrap();
        let old = record(Origin::capture(&library.root()).unwrap());
        let first = store.save(&old, |_| Ok(())).unwrap();
        assert_eq!(store.save(&old, |_| Ok(())).unwrap().version, first.version);
        let mut changed = old.clone();
        changed.body = "new".into();
        assert!(store.save(&changed, |_| Ok(())).is_err());
        changed.generation = DraftGeneration::new(2);
        let failure = store.save(&changed, |stage| {
            if stage == WriteStage::BeforeRename {
                Err(io::Error::other("fixture fault"))
            } else {
                Ok(())
            }
        });
        assert!(matches!(failure, Err(error) if error.effect == Effect::NoChange));
        assert_eq!(
            store.read(old.key, &first.version).unwrap().record.body,
            old.body
        );
        let failure = store.save(&changed, |stage| {
            if stage == WriteStage::AfterRename {
                Err(io::Error::other("fixture fault"))
            } else {
                Ok(())
            }
        });
        assert!(matches!(failure, Err(error) if error.effect == Effect::Unknown));
        assert!(store.read(old.key, &first.version).is_err());
        let listed = store.list(None).unwrap();
        let entry = &listed.entries[0];
        assert_eq!(entry.generation, changed.generation);
        assert_eq!(
            store.read(changed.key, &entry.version).unwrap().record.body,
            "new"
        );
        assert!(store.save(&old, |_| Ok(())).is_err());
    }

    #[test]
    fn malformed_or_future_record_is_listed_as_issue_and_preserved() {
        let fixture = Fixture::new();
        let library = Fixture::new();
        let store = RecoveryStore::open(&fixture.root()).unwrap();
        let record = record(Origin::capture(&library.root()).unwrap());
        store.save(&record, |_| Ok(())).unwrap();
        let dir = store
            .directory(record.key.library_id, record.key.note_id, false)
            .unwrap();
        let path = dir
            .native_path()
            .join(format!("{}.toml", record.key.recovery_id));
        let bytes = b"schema_version = 9\n";
        stdfs::write(&path, bytes).unwrap();
        let list = store.list(None).unwrap();
        assert!(list.entries.is_empty());
        assert_eq!(list.issues.len(), 1);
        assert_eq!(list.issues[0].code, ErrorCode::UnsupportedSchema);
        assert!(store.save(&record, |_| Ok(())).is_err());
        assert_eq!(stdfs::read(path).unwrap(), bytes);
    }
    #[test]
    fn process_kill_at_every_snapshot_publication_stage_keeps_complete_record() {
        for stage in [
            WriteStage::BeforeStage,
            WriteStage::BeforeWrite,
            WriteStage::AfterWrite,
            WriteStage::BeforeFileSync,
            WriteStage::AfterFileSync,
            WriteStage::BeforeRecheck,
            WriteStage::BeforeRename,
            WriteStage::AfterRename,
            WriteStage::BeforeDirectorySync,
            WriteStage::AfterDirectorySync,
        ] {
            let fixture = Fixture::new();
            let library = Fixture::new();
            let root = fixture.root();
            let initial = record(Origin::capture(&library.root()).unwrap());
            {
                let store = RecoveryStore::open(&root).unwrap();
                store.save(&initial, |_| Ok(())).unwrap();
            }
            let mut candidate = initial.clone();
            candidate.generation = DraftGeneration::new(2);
            candidate.body = "new complete\r\nTiếng Việt 😀".into();
            stdfs::write(
                fixture.0.join(".crash-fixture"),
                b"CORE004 synthetic recovery fixture\n",
            )
            .unwrap();
            stdfs::write(fixture.0.join("candidate.toml"), candidate.bytes().unwrap()).unwrap();
            let mut child = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "storage::recovery::tests::recovery_kill_probe",
                    "--ignored",
                    "--nocapture",
                ])
                .env("RS_NOTES_RECOVERY_CRASH_ROOT", &fixture.0)
                .env("RS_NOTES_RECOVERY_CRASH_STAGE", format!("{stage:?}"))
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let ready = BufReader::new(child.stdout.take().unwrap())
                .lines()
                .map_while(Result::ok)
                .any(|line| line.contains("CORE004_RECOVERY_KILL_READY"));
            if !ready {
                let _ = child.kill();
                let _ = child.wait();
                panic!("child did not reach {stage:?}");
            }
            child.kill().unwrap();
            assert_eq!(child.wait().unwrap().signal(), Some(9));
            let store = RecoveryStore::open(&root).unwrap();
            let list = store.list(None).unwrap();
            assert!(list.issues.is_empty(), "{stage:?}");
            assert_eq!(list.entries.len(), 1);
            let item = &list.entries[0];
            let reopened = store.read(initial.key, &item.version).unwrap();
            let expected = if matches!(
                stage,
                WriteStage::AfterRename
                    | WriteStage::BeforeDirectorySync
                    | WriteStage::AfterDirectorySync
            ) {
                &candidate
            } else {
                &initial
            };
            assert_eq!(reopened.record.generation, expected.generation, "{stage:?}");
            assert_eq!(reopened.record.body, expected.body, "{stage:?}");
            eprintln!("CORE004 recovery SIGKILL/restart verified at {stage:?}");
        }
    }

    #[test]
    #[ignore = "child-only crash probe invoked by parent process-kill fixture"]
    fn recovery_kill_probe() {
        let path = PathBuf::from(
            env::var_os("RS_NOTES_RECOVERY_CRASH_ROOT").expect("synthetic parent fixture"),
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("rs-notes-recovery-")
        );
        assert_eq!(
            stdfs::read(path.join(".crash-fixture")).unwrap(),
            b"CORE004 synthetic recovery fixture\n"
        );
        let bytes = stdfs::read(path.join("candidate.toml")).unwrap();
        let table = std::str::from_utf8(&bytes)
            .unwrap()
            .parse::<Table>()
            .unwrap();
        let library = parse_id::<LibraryId>(field(&table, "library_id").unwrap()).unwrap();
        let note = parse_id::<NoteId>(field(&table, "note_id").unwrap()).unwrap();
        let id = parse_id::<RecoveryId>(field(&table, "recovery_id").unwrap()).unwrap();
        let record = RecoveryRecord::parse(&bytes, library, note, id).unwrap();
        let stage = env::var("RS_NOTES_RECOVERY_CRASH_STAGE").unwrap();
        let store = RecoveryStore::open(&Dir::open_root(&path).unwrap()).unwrap();
        let _ = store.save(&record, |at| {
            if format!("{at:?}") == stage {
                println!("CORE004_RECOVERY_KILL_READY");
                io::stdout().flush().unwrap();
                std::thread::sleep(std::time::Duration::from_secs(30));
                panic!("parent did not kill crash probe");
            }
            Ok(())
        });
        panic!("requested crash stage not reached");
    }
}
