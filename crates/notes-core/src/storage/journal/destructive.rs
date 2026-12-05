// SPDX-License-Identifier: GPL-3.0-or-later
//! Journalled single-note transitions. Only canonical folder IDs and fixed
//! names are persisted; no arbitrary mutation path. Each replay verifies
//! origin, parents, source/destination and exact file identity/digest.
//! An unbound stage or inconsistent evidence blocks without guessing.

use super::{
    Evidence, LockedLibrary, StableLock, blocked, optional_child, partial, publish,
    required, subset_names,
};
use crate::{
    api::{CoreError, ErrorCode, FolderId, LibraryId, NoteId, NoteLocation, NoteVersion,
        OperationId, Timestamp, VersionedNote},
    storage::{
        atomic::{FileSnapshot, FileStamp, WriteExpectation, inspect, move_directory, move_file, remove_verified},
        codec::{invalid, manifests::{FolderManifest, LibraryManifest, TrashManifest}, note::NoteDocument,
            record::{exact_keys, field, object, parse_id}},
        failure, io_error, os_error,
        paths::{Dir, Name, open_regular},
        recovery::Origin,
        uncertain,
    },
};
use rustix::fs::{self, AtFlags, OFlags};
use std::io;
use toml::{Table, Value};

const INTENT: &str = "destructive.intent";
const STAGE_PREFIX: &str = "destructive-";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Trash,
    Restore,
}

impl Kind {
    fn text(self) -> &'static str {
        match self {
            Self::Trash => "trash-note",
            Self::Restore => "restore-note",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct EntryEvidence {
    directory: Evidence,
    manifest: Evidence,
}

impl EntryEvidence {
    fn table(self) -> Table {
        Table::from_iter([
            ("directory".into(), Value::Table(self.directory.table())),
            ("manifest".into(), Value::Table(self.manifest.table())),
        ])
    }

    fn parse(table: &Table) -> Result<Self, CoreError> {
        exact_keys(table, &["directory", "manifest"])?;
        Ok(Self {
            directory: Evidence::parse(object(table, "directory")?, false)?,
            manifest: Evidence::parse(object(table, "manifest")?, true)?,
        })
    }
}

struct Record {
    kind: Kind,
    op: OperationId,
    origin: Origin,
    library: LibraryId,
    note: NoteId,
    folder_path: Vec<FolderId>,
    folder: Evidence,
    trash: Evidence,
    note_file: Evidence,
    entry: Option<EntryEvidence>,
    deleted_at: Timestamp,
    progress: u8,
}

impl Record {
    fn stage_name(&self) -> Result<Name, CoreError> {
        Name::new(format!("{STAGE_PREFIX}{}", self.op))
    }

    fn entry_name(&self) -> Result<Name, CoreError> {
        Name::new(self.note.to_string())
    }

    fn active_name(&self) -> Result<Name, CoreError> {
        Name::new(format!("{}.md", self.note))
    }

    fn manifest_bytes(&self) -> Result<Vec<u8>, CoreError> {
        let folder = *self.folder_path.last().ok_or_else(blocked)?;
        let path = self.folder_path.iter().map(ToString::to_string).collect::<Vec<_>>().join("/");
        TrashManifest::create(self.note, folder, self.deleted_at, &format!("folders/{path}/{}.md", self.note))?.bytes()
    }

    fn bytes(&self) -> Result<Vec<u8>, CoreError> {
        let table = Table::from_iter([
            ("schema_version".into(), Value::Integer(1)),
            ("type".into(), Value::String(self.kind.text().into())),
            ("operation_id".into(), Value::String(self.op.to_string())),
            ("origin".into(), Value::Table(self.origin.table())),
            ("library_id".into(), Value::String(self.library.to_string())),
            ("note_id".into(), Value::String(self.note.to_string())),
            ("folder_path".into(), Value::Array(self.folder_path.iter().map(|id| Value::String(id.to_string())).collect())),
            ("folder".into(), Value::Table(self.folder.table())),
            ("trash".into(), Value::Table(self.trash.table())),
            ("note_file".into(), Value::Table(self.note_file.table())),
            ("entry".into(), Value::Table(self.entry.map(EntryEvidence::table).unwrap_or_default())),
            ("deleted_at".into(), Value::String(self.deleted_at.to_rfc3339())),
            ("progress".into(), Value::Integer(i64::from(self.progress))),
        ]);
        toml::to_string(&table).map(String::into_bytes).map_err(|_| invalid())
    }

    fn parse(bytes: &[u8]) -> Result<Self, CoreError> {
        if bytes.len() > 1024 * 1024 {
            return Err(invalid());
        }
        let table = std::str::from_utf8(bytes).map_err(|_| invalid())?.parse::<Table>().map_err(|_| invalid())?;
        exact_keys(&table, &["schema_version", "type", "operation_id", "origin", "library_id", "note_id", "folder_path", "folder", "trash", "note_file", "entry", "deleted_at", "progress"])?;
        if table.get("schema_version").and_then(Value::as_integer) != Some(1) {
            return Err(failure(ErrorCode::UnsupportedSchema));
        }
        let kind = match field(&table, "type")? {
            "trash-note" => Kind::Trash,
            "restore-note" => Kind::Restore,
            _ => return Err(blocked()),
        };
        let folder_path = table.get("folder_path").and_then(Value::as_array).ok_or_else(invalid)?
            .iter().map(|value| parse_id::<FolderId>(value.as_str().ok_or_else(invalid)?))
            .collect::<Result<Vec<_>, _>>()?;
        if folder_path.is_empty() || folder_path.len() > 128 {
            return Err(invalid());
        }
        let progress = table.get("progress").and_then(Value::as_integer).and_then(|n| u8::try_from(n).ok()).filter(|n| *n <= if kind == Kind::Trash { 2 } else { 3 }).ok_or_else(invalid)?;
        let entry_table = object(&table, "entry")?;
        let entry = if entry_table.is_empty() { None } else { Some(EntryEvidence::parse(entry_table)?) };
        if entry.is_none() && (kind != Kind::Trash || progress != 0) {
            return Err(invalid());
        }
        Ok(Self {
            kind,
            op: parse_id(field(&table, "operation_id")?)?,
            origin: Origin::parse(object(&table, "origin")?)?,
            library: parse_id(field(&table, "library_id")?)?,
            note: parse_id(field(&table, "note_id")?)?,
            folder_path,
            folder: Evidence::parse(object(&table, "folder")?, false)?,
            trash: Evidence::parse(object(&table, "trash")?, false)?,
            note_file: Evidence::parse(object(&table, "note_file")?, true)?,
            entry,
            deleted_at: field(&table, "deleted_at")?.parse().map_err(|_| invalid())?,
            progress,
        })
    }
}

fn journal(root: &Dir) -> Result<Dir, CoreError> {
    root.child(&Name::new(".rs-notes")?)?.child(&Name::new("journal")?)
}

fn load(dir: &Dir) -> Result<Option<(Record, FileStamp)>, CoreError> {
    let found = inspect(dir, &Name::new(INTENT)?)?
        .map(|file| Ok::<_, CoreError>((Record::parse(&file.bytes)?, file.stamp)))
        .transpose()?;
    for name in dir.names()? {
        if name.as_os_str().to_str().is_some_and(|name| name.starts_with(STAGE_PREFIX))
            && found.as_ref().is_none_or(|(record, _)| record.kind != Kind::Trash || record.stage_name().ok().as_ref() != Some(&name))
        {
            return Err(blocked());
        }
    }
    Ok(found)
}

pub(super) fn pending(dir: &Dir) -> Result<bool, CoreError> {
    Ok(load(dir)?.is_some())
}

fn open_folder(root: &Dir, path: &[FolderId]) -> Result<Dir, CoreError> {
    let mut dir = root.child(&Name::new("folders")?)?;
    for id in path {
        dir = dir.child(&Name::new(id.to_string())?)?;
        FolderManifest::parse(&required(&dir, &Name::new(".folder.toml")?)?.bytes, *id)?;
    }
    Ok(dir)
}

fn folder_path(root: &Dir, dir: &Dir) -> Result<Vec<FolderId>, CoreError> {
    let path = dir.native_path();
    let relative = path.strip_prefix(root.native_path().join("folders")).map_err(|_| blocked())?;
    let ids = relative.components().map(|part| parse_id::<FolderId>(part.as_os_str().to_str().ok_or_else(blocked)?)).collect::<Result<Vec<_>, _>>()?;
    if ids.is_empty() || ids.len() > 128 || open_folder(root, &ids)?.identity() != dir.identity() {
        return Err(blocked());
    }
    Ok(ids)
}

fn parents(root: &Dir, record: &Record) -> Result<(Dir, Dir), CoreError> {
    if Origin::capture(root)? != record.origin
        || LibraryManifest::parse(&required(root, &Name::new("library.toml")?)?.bytes)?.id != record.library
    {
        return Err(blocked());
    }
    let folder = open_folder(root, &record.folder_path)?;
    let trash = root.child(&Name::new("trash")?)?;
    if !record.folder.matches_dir(&folder) || !record.trash.matches_dir(&trash) {
        return Err(blocked());
    }
    Ok((folder, trash))
}

fn exact_file(dir: &Dir, name: &Name, expected: Evidence) -> Result<Option<FileSnapshot>, CoreError> {
    let file = inspect(dir, name)?;
    if file.as_ref().is_some_and(|file| !expected.matches_file(file)) {
        return Err(blocked());
    }
    Ok(file)
}

fn sync_file(dir: &Dir, name: &Name, evidence: Evidence) -> Result<(), CoreError> {
    let before = exact_file(dir, name, evidence)?.ok_or_else(blocked)?;
    let (fd, _) = open_regular(dir, name, OFlags::RDONLY)?.ok_or_else(blocked)?;
    fs::fsync(&fd).map_err(os_error)?;
    dir.sync()?;
    if exact_file(dir, name, evidence)?.is_none_or(|file| file.stamp != before.stamp) {
        return Err(blocked());
    }
    Ok(())
}

fn checked_entry(dir: &Dir, record: &Record, require_manifest: bool) -> Result<(), CoreError> {
    let evidence = record.entry.ok_or_else(blocked)?;
    if !evidence.directory.matches_dir(dir) {
        return Err(blocked());
    }
    subset_names(dir, &["entry.toml", "note.md"])?;
    let manifest = exact_file(dir, &Name::new("entry.toml")?, evidence.manifest)?;
    if let Some(file) = manifest {
        TrashManifest::parse(&file.bytes, record.note)?;
        if record.kind == Kind::Trash && file.bytes != record.manifest_bytes()? {
            return Err(blocked());
        }
    } else if require_manifest {
        return Err(blocked());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Point {
    Intent,
    StageCreate,
    Prepared,
    NoteMove,
    NoteProgress,
    EntryPublish,
    EntryProgress,
    ManifestRemove,
    ManifestProgress,
    DirectoryRemove,
    DirectoryProgress,
    JournalRemove,
}

fn ensure_intent(journal: &Dir, stamp: &FileStamp) -> Result<(), CoreError> {
    if inspect(journal, &Name::new(INTENT)?)?.is_none_or(|file| file.stamp != *stamp) {
        return Err(blocked());
    }
    Ok(())
}

fn persist(journal: &Dir, record: &Record, stamp: &FileStamp) -> Result<FileStamp, CoreError> {
    publish(journal, &Name::new(INTENT)?, &record.bytes()?, WriteExpectation::Replace(stamp.clone()))
}

fn advance(journal: &Dir, record: &mut Record, stamp: &mut FileStamp, step: u8) -> Result<(), CoreError> {
    if record.progress < step {
        record.progress = step;
        *stamp = persist(journal, record, stamp)?;
    }
    Ok(())
}

fn transfer_note(
    source: &Dir,
    source_name: &Name,
    destination: &Dir,
    destination_name: &Name,
    record: &Record,
    fault: &mut impl FnMut(Point) -> io::Result<()>,
) -> Result<(), CoreError> {
    match (exact_file(source, source_name, record.note_file)?, exact_file(destination, destination_name, record.note_file)?) {
        (Some(file), None) if record.progress == 0 => {
            NoteDocument::parse(&file.bytes, record.note)?;
            move_file(source, source_name, &file.stamp, destination, destination_name)?;
            fault(Point::NoteMove).map_err(io_error)?;
        }
        (None, Some(file)) => { NoteDocument::parse(&file.bytes, record.note)?; }
        _ => return Err(blocked()),
    }
    sync_file(destination, destination_name, record.note_file)?;
    source.sync()?;
    if source.entry(source_name)?.is_some() {
        return Err(blocked());
    }
    Ok(())
}

fn replay_trash(
    root: &Dir,
    journal: &Dir,
    lock: &StableLock,
    record: &mut Record,
    stamp: &mut FileStamp,
    fault: &mut impl FnMut(Point) -> io::Result<()>,
) -> Result<(), CoreError> {
    let (folder, trash) = parents(root, record)?;
    let stage_name = record.stage_name()?;
    let entry_name = record.entry_name()?;
    let note_name = record.active_name()?;
    let manifest_name = Name::new("entry.toml")?;
    let trash_note = Name::new("note.md")?;
    lock.check()?;
    ensure_intent(journal, stamp)?;
    if record.entry.is_none() {
        if journal.entry(&stage_name)?.is_some() || trash.entry(&entry_name)?.is_some()
            || exact_file(&folder, &note_name, record.note_file)?.is_none()
        {
            return Err(blocked());
        }
        let stage = journal.create_child(&stage_name)?;
        fault(Point::StageCreate).map_err(io_error)?;
        publish(&stage, &manifest_name, &record.manifest_bytes()?, WriteExpectation::NoReplace)?;
        let file = required(&stage, &manifest_name)?;
        record.entry = Some(EntryEvidence { directory: Evidence::directory(&stage), manifest: Evidence::file(&file) });
        *stamp = persist(journal, record, stamp)?;
        fault(Point::Prepared).map_err(io_error)?;
    }
    lock.check()?;
    ensure_intent(journal, stamp)?;
    match (optional_child(journal, &stage_name)?, optional_child(&trash, &entry_name)?) {
        (Some(stage), None) if record.progress <= 1 => {
            checked_entry(&stage, record, true)?;
            transfer_note(&folder, &note_name, &stage, &trash_note, record, fault)?;
            advance(journal, record, stamp, 1)?;
            fault(Point::NoteProgress).map_err(io_error)?;
            lock.check()?;
            ensure_intent(journal, stamp)?;
            checked_entry(&stage, record, true)?;
            if exact_file(&stage, &trash_note, record.note_file)?.is_none() || folder.entry(&note_name)?.is_some() {
                return Err(blocked());
            }
            move_directory(journal, &stage_name, &stage, &trash, &entry_name)?;
            fault(Point::EntryPublish).map_err(io_error)?;
        }
        (None, Some(_)) if record.progress >= 1 => {}
        _ => return Err(blocked()),
    }
    let entry = trash.child(&entry_name)?;
    checked_entry(&entry, record, true)?;
    if folder.entry(&note_name)?.is_some() || journal.entry(&stage_name)?.is_some() {
        return Err(blocked());
    }
    sync_file(&entry, &trash_note, record.note_file)?;
    sync_file(&entry, &manifest_name, record.entry.ok_or_else(blocked)?.manifest)?;
    folder.sync()?;
    trash.sync()?;
    journal.sync()?;
    advance(journal, record, stamp, 2)?;
    fault(Point::EntryProgress).map_err(io_error)?;
    Ok(())
}

fn remove_empty_entry(parent: &Dir, name: &Name, entry: &Dir, evidence: Evidence) -> Result<(), CoreError> {
    let current = parent.child(name)?;
    if !evidence.matches_dir(&current) || entry.identity() != current.identity() || !current.names()?.is_empty() {
        return Err(blocked());
    }
    current.revalidate()?;
    fs::unlinkat(parent.fd(), name.as_os_str(), AtFlags::REMOVEDIR).map_err(crate::storage::rename_error)?;
    parent.sync().map_err(uncertain)
}

fn replay_restore(
    root: &Dir,
    journal: &Dir,
    lock: &StableLock,
    record: &mut Record,
    stamp: &mut FileStamp,
    fault: &mut impl FnMut(Point) -> io::Result<()>,
) -> Result<(), CoreError> {
    let (folder, trash) = parents(root, record)?;
    let entry_name = record.entry_name()?;
    let note_name = record.active_name()?;
    let trash_note = Name::new("note.md")?;
    let manifest_name = Name::new("entry.toml")?;
    let evidence = record.entry.ok_or_else(blocked)?;
    lock.check()?;
    ensure_intent(journal, stamp)?;
    if let Some(entry) = optional_child(&trash, &entry_name)? {
        if record.progress > 2 {
            return Err(blocked());
        }
        checked_entry(&entry, record, record.progress == 0)?;
        transfer_note(&entry, &trash_note, &folder, &note_name, record, fault)?;
        advance(journal, record, stamp, 1)?;
        fault(Point::NoteProgress).map_err(io_error)?;
        lock.check()?;
        ensure_intent(journal, stamp)?;
        checked_entry(&entry, record, false)?;
        if entry.entry(&trash_note)?.is_some() {
            return Err(blocked());
        }
        if let Some(manifest) = exact_file(&entry, &manifest_name, evidence.manifest)? {
            if record.progress > 1 {
                return Err(blocked());
            }
            remove_verified(&entry, &manifest_name, &manifest.stamp)?;
            fault(Point::ManifestRemove).map_err(io_error)?;
        }
        entry.sync()?;
        advance(journal, record, stamp, 2)?;
        fault(Point::ManifestProgress).map_err(io_error)?;
        lock.check()?;
        ensure_intent(journal, stamp)?;
        remove_empty_entry(&trash, &entry_name, &entry, evidence.directory)?;
        fault(Point::DirectoryRemove).map_err(io_error)?;
    } else if record.progress < 2 {
        return Err(blocked());
    }
    sync_file(&folder, &note_name, record.note_file)?;
    trash.sync()?;
    if trash.entry(&entry_name)?.is_some() {
        return Err(blocked());
    }
    advance(journal, record, stamp, 3)?;
    fault(Point::DirectoryProgress).map_err(io_error)?;
    Ok(())
}

fn replay(
    root: &Dir,
    journal: &Dir,
    lock: &StableLock,
    mut record: Record,
    mut stamp: FileStamp,
    mut fault: impl FnMut(Point) -> io::Result<()>,
) -> Result<(), CoreError> {
    let result = (|| {
        match record.kind {
            Kind::Trash => replay_trash(root, journal, lock, &mut record, &mut stamp, &mut fault)?,
            Kind::Restore => replay_restore(root, journal, lock, &mut record, &mut stamp, &mut fault)?,
        }
        lock.check()?;
        ensure_intent(journal, &stamp)?;
        // Only expose a stable catalog after the final state is recognized.
        let catalog = super::Catalog::scan(root)?;
        catalog.ensure_writable()?;
        let note = catalog.notes.get(&record.note).ok_or_else(blocked)?;
        let expected = match record.kind {
            Kind::Trash => NoteLocation::Trash,
            Kind::Restore => NoteLocation::Active(*record.folder_path.last().ok_or_else(blocked)?),
        };
        if note.location != expected || note.stamp.identity != record.note_file.identity
            || Some(note.stamp.revision) != record.note_file.revision
        {
            return Err(blocked());
        }
        remove_verified(journal, &Name::new(INTENT)?, &stamp)?;
        fault(Point::JournalRemove).map_err(io_error)?;
        lock.check()?;
        Ok(())
    })();
    result.map_err(|error| {
        let mut error = partial(error);
        error.context.operation_id = Some(record.op);
        error
    })
}

pub(super) fn recover(root: &Dir, journal: &Dir, lock: &StableLock) -> Result<(), CoreError> {
    if let Some((record, stamp)) = load(journal)? {
        replay(root, journal, lock, record, stamp, |_| Ok(()))?;
    }
    Ok(())
}

fn start(
    library: &mut LockedLibrary,
    record: Record,
    mut fault: impl FnMut(Point) -> io::Result<()>,
) -> Result<VersionedNote, CoreError> {
    let dir = journal(&library.root)?;
    if pending(&dir)? {
        return Err(blocked());
    }
    library.check_lock()?;
    let id = record.note;
    let op = record.op;
    let stamp = publish(&dir, &Name::new(INTENT)?, &record.bytes()?, WriteExpectation::NoReplace)?;
    fault(Point::Intent).map_err(io_error).map_err(|error| {
        let mut error = partial(error);
        error.context.operation_id = Some(op);
        error
    })?;
    replay(&library.root, &dir, &library.lock, record, stamp, fault)?;
    library.scan_committed().map_err(uncertain)?;
    library.catalog.notes.get(&id).ok_or_else(blocked).and_then(|record| record.read(id)).map_err(uncertain)
}

pub(crate) fn trash_note(
    library: &mut LockedLibrary,
    id: NoteId,
    expected: &NoteVersion,
    now: Timestamp,
    fault: impl FnMut(Point) -> io::Result<()>,
) -> Result<VersionedNote, CoreError> {
    library.scan_committed()?;
    library.catalog.ensure_writable()?;
    let note = library.catalog.notes.get(&id).ok_or_else(|| failure(ErrorCode::NotFound))?;
    if &note.version != expected {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    let NoteLocation::Active(folder_id) = note.location else {
        return Err(failure(ErrorCode::WrongLocation));
    };
    let folder_path = folder_path(&library.root, &note.directory)?;
    if folder_path.last() != Some(&folder_id) {
        return Err(blocked());
    }
    let file = required(&note.directory, &note.name)?;
    if file.stamp != note.stamp {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    NoteDocument::parse(&file.bytes, id)?;
    let trash = library.root.child(&Name::new("trash")?)?;
    if trash.entry(&Name::new(id.to_string())?)?.is_some() {
        return Err(failure(ErrorCode::NameCollision));
    }
    let record = Record {
        kind: Kind::Trash,
        op: OperationId::generate()?,
        origin: Origin::capture(&library.root)?,
        library: library.catalog.manifest.id,
        note: id,
        folder_path,
        folder: Evidence::directory(&note.directory),
        trash: Evidence::directory(&trash),
        note_file: Evidence::file(&file),
        entry: None,
        deleted_at: now.to_rfc3339().parse().map_err(|_| invalid())?,
        progress: 0,
    };
    start(library, record, fault)
}

pub(crate) fn restore_note(
    library: &mut LockedLibrary,
    id: NoteId,
    expected: &NoteVersion,
    fault: impl FnMut(Point) -> io::Result<()>,
) -> Result<(VersionedNote, bool), CoreError> {
    library.scan_committed()?;
    library.catalog.ensure_writable()?;
    let note = library.catalog.notes.get(&id).ok_or_else(|| failure(ErrorCode::NotFound))?;
    if &note.version != expected {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    if note.location != NoteLocation::Trash {
        return Err(failure(ErrorCode::WrongLocation));
    }
    let manifest = note.trash.as_ref().ok_or_else(blocked)?;
    let folder_id = if library.catalog.folders.contains_key(&manifest.original_folder_id) {
        manifest.original_folder_id
    } else {
        library.catalog.manifest.default_folder_id
    };
    let fallback = folder_id != manifest.original_folder_id;
    let folder = &library.catalog.folders.get(&folder_id).ok_or_else(blocked)?.directory;
    let trash = library.root.child(&Name::new("trash")?)?;
    if folder.entry(&Name::new(format!("{id}.md"))?)?.is_some() {
        return Err(failure(ErrorCode::NameCollision));
    }
    let entry = trash.child(&Name::new(id.to_string())?)?;
    if entry.identity() != note.directory.identity() {
        return Err(blocked());
    }
    super::only_names(&entry, &["entry.toml", "note.md"])?;
    let file = required(&entry, &Name::new("note.md")?)?;
    if file.stamp != note.stamp {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    let manifest_file = required(&entry, &Name::new("entry.toml")?)?;
    let observed = TrashManifest::parse(&manifest_file.bytes, id)?;
    if observed.original_folder_id != manifest.original_folder_id || observed.deleted_at != manifest.deleted_at {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    let record = Record {
        kind: Kind::Restore,
        op: OperationId::generate()?,
        origin: Origin::capture(&library.root)?,
        library: library.catalog.manifest.id,
        note: id,
        folder_path: folder_path(&library.root, folder)?,
        folder: Evidence::directory(folder),
        trash: Evidence::directory(&trash),
        note_file: Evidence::file(&file),
        entry: Some(EntryEvidence { directory: Evidence::directory(&entry), manifest: Evidence::file(&manifest_file) }),
        deleted_at: manifest.deleted_at,
        progress: 0,
    };
    start(library, record, fault).map(|note| (note, fallback))
}
