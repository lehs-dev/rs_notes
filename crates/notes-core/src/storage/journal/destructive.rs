// SPDX-License-Identifier: GPL-3.0-or-later
//! Journalled single-note transitions. Only canonical folder IDs and fixed
//! names are persisted; no arbitrary mutation path. Each replay verifies
//! origin, parents, source/destination and exact file identity/digest.
//! An unbound stage or inconsistent evidence blocks without guessing.

use super::{
    Evidence, LockedLibrary, StableLock, blocked, optional_child, partial, publish, required,
    subset_names,
};
use crate::{
    api::{
        CoreError, ErrorCode, FolderId, LibraryId, NoteId, NoteLocation, NoteVersion, OperationId,
        Timestamp, VersionedNote,
    },
    storage::{
        atomic::{
            FileSnapshot, FileStamp, WriteExpectation, inspect, move_directory, move_file,
            remove_verified,
        },
        codec::{
            invalid,
            manifests::{FolderManifest, LibraryManifest, TrashManifest},
            note::NoteDocument,
            record::{exact_keys, field, object, parse_id},
        },
        failure, io_error, os_error,
        paths::{Dir, Name, open_regular},
        recovery::Origin,
        uncertain,
    },
};
use rustix::fs::{self, AtFlags, OFlags};
use std::io;
use toml::{Table, Value};

pub(crate) mod batch;

const INTENT: &str = "destructive.intent";
const STAGE_PREFIX: &str = "destructive-";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Trash,
    Restore,
    Purge,
}

impl Kind {
    fn text(self) -> &'static str {
        match self {
            Self::Trash => "trash-note",
            Self::Restore => "restore-note",
            Self::Purge => "purge-note",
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

#[derive(Clone)]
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
        let path = self
            .folder_path
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("/");
        TrashManifest::create(
            self.note,
            folder,
            self.deleted_at,
            &format!("folders/{path}/{}.md", self.note),
        )?
        .bytes()
    }

    fn bytes(&self) -> Result<Vec<u8>, CoreError> {
        let table = Table::from_iter([
            ("schema_version".into(), Value::Integer(1)),
            ("type".into(), Value::String(self.kind.text().into())),
            ("operation_id".into(), Value::String(self.op.to_string())),
            ("origin".into(), Value::Table(self.origin.table())),
            ("library_id".into(), Value::String(self.library.to_string())),
            ("note_id".into(), Value::String(self.note.to_string())),
            (
                "folder_path".into(),
                Value::Array(
                    self.folder_path
                        .iter()
                        .map(|id| Value::String(id.to_string()))
                        .collect(),
                ),
            ),
            ("folder".into(), Value::Table(self.folder.table())),
            ("trash".into(), Value::Table(self.trash.table())),
            ("note_file".into(), Value::Table(self.note_file.table())),
            (
                "entry".into(),
                Value::Table(self.entry.map(EntryEvidence::table).unwrap_or_default()),
            ),
            (
                "deleted_at".into(),
                Value::String(self.deleted_at.to_rfc3339()),
            ),
            ("progress".into(), Value::Integer(i64::from(self.progress))),
        ]);
        toml::to_string(&table)
            .map(String::into_bytes)
            .map_err(|_| invalid())
    }

    fn parse(bytes: &[u8]) -> Result<Self, CoreError> {
        if bytes.len() > 1024 * 1024 {
            return Err(invalid());
        }
        let table = std::str::from_utf8(bytes)
            .map_err(|_| invalid())?
            .parse::<Table>()
            .map_err(|_| invalid())?;
        exact_keys(
            &table,
            &[
                "schema_version",
                "type",
                "operation_id",
                "origin",
                "library_id",
                "note_id",
                "folder_path",
                "folder",
                "trash",
                "note_file",
                "entry",
                "deleted_at",
                "progress",
            ],
        )?;
        if table.get("schema_version").and_then(Value::as_integer) != Some(1) {
            return Err(failure(ErrorCode::UnsupportedSchema));
        }
        let kind = match field(&table, "type")? {
            "trash-note" => Kind::Trash,
            "restore-note" => Kind::Restore,
            "purge-note" => Kind::Purge,
            _ => return Err(blocked()),
        };
        let folder_path = table
            .get("folder_path")
            .and_then(Value::as_array)
            .ok_or_else(invalid)?
            .iter()
            .map(|value| parse_id::<FolderId>(value.as_str().ok_or_else(invalid)?))
            .collect::<Result<Vec<_>, _>>()?;
        if folder_path.is_empty() || folder_path.len() > 128 {
            return Err(invalid());
        }
        let progress = table
            .get("progress")
            .and_then(Value::as_integer)
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| {
                *n <= match kind {
                    Kind::Trash => 2,
                    Kind::Restore => 3,
                    Kind::Purge => 4,
                }
            })
            .ok_or_else(invalid)?;
        let entry_table = object(&table, "entry")?;
        let entry = if entry_table.is_empty() {
            None
        } else {
            Some(EntryEvidence::parse(entry_table)?)
        };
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
            deleted_at: field(&table, "deleted_at")?
                .parse()
                .map_err(|_| invalid())?,
            progress,
        })
    }
}

fn journal(root: &Dir) -> Result<Dir, CoreError> {
    root.child(&Name::new(".rs-notes")?)?
        .child(&Name::new("journal")?)
}

fn load(dir: &Dir) -> Result<Option<(Record, FileStamp)>, CoreError> {
    let found = inspect(dir, &Name::new(INTENT)?)?
        .map(|file| Ok::<_, CoreError>((Record::parse(&file.bytes)?, file.stamp)))
        .transpose()?;
    for name in dir.names()? {
        if name
            .as_os_str()
            .to_str()
            .is_some_and(|name| name.starts_with(STAGE_PREFIX))
            && found.as_ref().is_none_or(|(record, _)| {
                record.kind == Kind::Restore || record.stage_name().ok().as_ref() != Some(&name)
            })
        {
            return Err(blocked());
        }
    }
    Ok(found)
}

pub(super) fn pending(dir: &Dir) -> Result<bool, CoreError> {
    Ok(load(dir)?.is_some() || batch::pending(dir)?)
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
    let relative = path
        .strip_prefix(root.native_path().join("folders"))
        .map_err(|_| blocked())?;
    let ids = relative
        .components()
        .map(|part| parse_id::<FolderId>(part.as_os_str().to_str().ok_or_else(blocked)?))
        .collect::<Result<Vec<_>, _>>()?;
    if ids.is_empty() || ids.len() > 128 || open_folder(root, &ids)?.identity() != dir.identity() {
        return Err(blocked());
    }
    Ok(ids)
}

fn parents(root: &Dir, record: &Record) -> Result<(Dir, Dir), CoreError> {
    if Origin::capture(root)? != record.origin
        || LibraryManifest::parse(&required(root, &Name::new("library.toml")?)?.bytes)?.id
            != record.library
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

fn exact_file(
    dir: &Dir,
    name: &Name,
    expected: Evidence,
) -> Result<Option<FileSnapshot>, CoreError> {
    let file = inspect(dir, name)?;
    if file
        .as_ref()
        .is_some_and(|file| !expected.matches_file(file))
    {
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
    EntryStage,
    EntryStageProgress,
    NoteRemove,
    NoteRemoveProgress,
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
    publish(
        journal,
        &Name::new(INTENT)?,
        &record.bytes()?,
        WriteExpectation::Replace(stamp.clone()),
    )
}

fn advance(
    journal: &Dir,
    record: &mut Record,
    stamp: &mut FileStamp,
    step: u8,
) -> Result<(), CoreError> {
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
    match (
        exact_file(source, source_name, record.note_file)?,
        exact_file(destination, destination_name, record.note_file)?,
    ) {
        (Some(file), None) if record.progress == 0 => {
            NoteDocument::parse(&file.bytes, record.note)?;
            move_file(
                source,
                source_name,
                &file.stamp,
                destination,
                destination_name,
            )?;
            fault(Point::NoteMove).map_err(io_error)?;
        }
        (None, Some(file)) => {
            NoteDocument::parse(&file.bytes, record.note)?;
        }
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
        if journal.entry(&stage_name)?.is_some()
            || trash.entry(&entry_name)?.is_some()
            || exact_file(&folder, &note_name, record.note_file)?.is_none()
        {
            return Err(blocked());
        }
        let stage = journal.create_child(&stage_name)?;
        fault(Point::StageCreate).map_err(io_error)?;
        publish(
            &stage,
            &manifest_name,
            &record.manifest_bytes()?,
            WriteExpectation::NoReplace,
        )?;
        let file = required(&stage, &manifest_name)?;
        record.entry = Some(EntryEvidence {
            directory: Evidence::directory(&stage),
            manifest: Evidence::file(&file),
        });
        *stamp = persist(journal, record, stamp)?;
        fault(Point::Prepared).map_err(io_error)?;
    }
    lock.check()?;
    ensure_intent(journal, stamp)?;
    match (
        optional_child(journal, &stage_name)?,
        optional_child(&trash, &entry_name)?,
    ) {
        (Some(stage), None) if record.progress <= 1 => {
            checked_entry(&stage, record, true)?;
            transfer_note(&folder, &note_name, &stage, &trash_note, record, fault)?;
            advance(journal, record, stamp, 1)?;
            fault(Point::NoteProgress).map_err(io_error)?;
            lock.check()?;
            ensure_intent(journal, stamp)?;
            checked_entry(&stage, record, true)?;
            if exact_file(&stage, &trash_note, record.note_file)?.is_none()
                || folder.entry(&note_name)?.is_some()
            {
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
    sync_file(
        &entry,
        &manifest_name,
        record.entry.ok_or_else(blocked)?.manifest,
    )?;
    folder.sync()?;
    trash.sync()?;
    journal.sync()?;
    advance(journal, record, stamp, 2)?;
    fault(Point::EntryProgress).map_err(io_error)?;
    Ok(())
}

fn remove_empty_entry(
    parent: &Dir,
    name: &Name,
    entry: &Dir,
    evidence: Evidence,
) -> Result<(), CoreError> {
    let current = parent.child(name)?;
    if !evidence.matches_dir(&current)
        || entry.identity() != current.identity()
        || !current.names()?.is_empty()
    {
        return Err(blocked());
    }
    current.revalidate()?;
    fs::unlinkat(parent.fd(), name.as_os_str(), AtFlags::REMOVEDIR)
        .map_err(crate::storage::rename_error)?;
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

/// Attachments are outside the v0.1/v0.2 implementation. Refuse to
/// purge if an owned asset directory exists rather than orphaning or
/// guessing about v0.3 attachment ownership.
fn no_owned_assets(root: &Dir, note: NoteId) -> Result<(), CoreError> {
    let name = Name::new("attachments")?;
    if let Some(assets) = optional_child(root, &name)?
        && assets.entry(&Name::new(note.to_string())?)?.is_some()
    {
        return Err(blocked());
    }
    Ok(())
}

fn replay_purge(
    root: &Dir,
    journal: &Dir,
    lock: &StableLock,
    record: &mut Record,
    stamp: &mut FileStamp,
    fault: &mut impl FnMut(Point) -> io::Result<()>,
) -> Result<(), CoreError> {
    let (_, trash) = parents(root, record)?;
    no_owned_assets(root, record.note)?;
    let entry_name = record.entry_name()?;
    let stage_name = record.stage_name()?;
    let note_name = Name::new("note.md")?;
    let manifest_name = Name::new("entry.toml")?;
    let evidence = record.entry.ok_or_else(blocked)?;
    lock.check()?;
    ensure_intent(journal, stamp)?;
    let stage = match (
        optional_child(&trash, &entry_name)?,
        optional_child(journal, &stage_name)?,
    ) {
        (Some(entry), None) if record.progress == 0 => {
            checked_entry(&entry, record, true)?;
            if exact_file(&entry, &note_name, record.note_file)?.is_none() {
                return Err(blocked());
            }
            let moved = move_directory(&trash, &entry_name, &entry, journal, &stage_name)?;
            fault(Point::EntryStage).map_err(io_error)?;
            Some(moved)
        }
        (None, Some(stage)) if record.progress <= 3 => Some(stage),
        (None, None) if record.progress >= 3 => None,
        _ => return Err(blocked()),
    };
    if let Some(stage) = stage {
        checked_entry(&stage, record, record.progress < 2)?;
        if record.progress == 0 && exact_file(&stage, &note_name, record.note_file)?.is_none() {
            return Err(blocked());
        }
        stage.sync()?;
        journal.sync()?;
        trash.sync()?;
        advance(journal, record, stamp, 1)?;
        fault(Point::EntryStageProgress).map_err(io_error)?;
        lock.check()?;
        ensure_intent(journal, stamp)?;
        no_owned_assets(root, record.note)?;
        checked_entry(&stage, record, record.progress < 2)?;
        if let Some(note) = exact_file(&stage, &note_name, record.note_file)? {
            if record.progress > 1 {
                return Err(blocked());
            }
            NoteDocument::parse(&note.bytes, record.note)?;
            remove_verified(&stage, &note_name, &note.stamp)?;
            fault(Point::NoteRemove).map_err(io_error)?;
        }
        stage.sync()?;
        advance(journal, record, stamp, 2)?;
        fault(Point::NoteRemoveProgress).map_err(io_error)?;
        lock.check()?;
        ensure_intent(journal, stamp)?;
        checked_entry(&stage, record, false)?;
        if stage.entry(&note_name)?.is_some() {
            return Err(blocked());
        }
        if let Some(manifest) = exact_file(&stage, &manifest_name, evidence.manifest)? {
            if record.progress > 2 {
                return Err(blocked());
            }
            remove_verified(&stage, &manifest_name, &manifest.stamp)?;
            fault(Point::ManifestRemove).map_err(io_error)?;
        }
        stage.sync()?;
        advance(journal, record, stamp, 3)?;
        fault(Point::ManifestProgress).map_err(io_error)?;
        lock.check()?;
        ensure_intent(journal, stamp)?;
        remove_empty_entry(journal, &stage_name, &stage, evidence.directory)?;
        fault(Point::DirectoryRemove).map_err(io_error)?;
    }
    if trash.entry(&entry_name)?.is_some() || journal.entry(&stage_name)?.is_some() {
        return Err(blocked());
    }
    journal.sync()?;
    trash.sync()?;
    advance(journal, record, stamp, 4)?;
    fault(Point::DirectoryProgress).map_err(io_error)?;
    Ok(())
}

fn replay_with_completion(
    root: &Dir,
    journal: &Dir,
    lock: &StableLock,
    mut record: Record,
    mut stamp: FileStamp,
    mut fault: impl FnMut(Point) -> io::Result<()>,
    before_remove: impl FnOnce() -> Result<(), CoreError>,
) -> Result<(), CoreError> {
    let result = (|| {
        match record.kind {
            Kind::Trash => replay_trash(root, journal, lock, &mut record, &mut stamp, &mut fault)?,
            Kind::Restore => {
                replay_restore(root, journal, lock, &mut record, &mut stamp, &mut fault)?
            }
            Kind::Purge => replay_purge(root, journal, lock, &mut record, &mut stamp, &mut fault)?,
        }
        lock.check()?;
        ensure_intent(journal, &stamp)?;
        // Only expose a stable catalog after the final state is recognized.
        let catalog = super::Catalog::scan(root)?;
        catalog.ensure_writable()?;
        if record.kind == Kind::Purge {
            if catalog.notes.contains_key(&record.note) {
                return Err(blocked());
            }
        } else {
            let note = catalog.notes.get(&record.note).ok_or_else(blocked)?;
            let expected = if record.kind == Kind::Trash {
                NoteLocation::Trash
            } else {
                NoteLocation::Active(*record.folder_path.last().ok_or_else(blocked)?)
            };
            if note.location != expected
                || note.stamp.identity != record.note_file.identity
                || Some(note.stamp.revision) != record.note_file.revision
            {
                return Err(blocked());
            }
        }
        before_remove()?;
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

fn replay(
    root: &Dir,
    journal: &Dir,
    lock: &StableLock,
    record: Record,
    stamp: FileStamp,
    fault: impl FnMut(Point) -> io::Result<()>,
) -> Result<(), CoreError> {
    replay_with_completion(root, journal, lock, record, stamp, fault, || Ok(()))
}

pub(super) fn recover(root: &Dir, journal: &Dir, lock: &StableLock) -> Result<(), CoreError> {
    if batch::pending(journal)? {
        return batch::recover(root, journal, lock);
    }
    if let Some((record, stamp)) = load(journal)? {
        replay(root, journal, lock, record, stamp, |_| Ok(()))?;
    }
    Ok(())
}

fn start_operation(
    library: &mut LockedLibrary,
    record: Record,
    mut fault: impl FnMut(Point) -> io::Result<()>,
) -> Result<(), CoreError> {
    let dir = journal(&library.root)?;
    if pending(&dir)? {
        return Err(blocked());
    }
    library.check_lock()?;
    let op = record.op;
    let stamp = publish(
        &dir,
        &Name::new(INTENT)?,
        &record.bytes()?,
        WriteExpectation::NoReplace,
    )?;
    fault(Point::Intent).map_err(io_error).map_err(|error| {
        let mut error = partial(error);
        error.context.operation_id = Some(op);
        error
    })?;
    replay(&library.root, &dir, &library.lock, record, stamp, fault)?;
    library.scan_committed().map_err(uncertain)
}

fn start(
    library: &mut LockedLibrary,
    record: Record,
    fault: impl FnMut(Point) -> io::Result<()>,
) -> Result<VersionedNote, CoreError> {
    let id = record.note;
    start_operation(library, record, fault)?;
    library
        .catalog
        .notes
        .get(&id)
        .ok_or_else(blocked)
        .and_then(|record| record.read(id))
        .map_err(uncertain)
}

fn prepare_trash(
    library: &LockedLibrary,
    id: NoteId,
    expected: &NoteVersion,
    now: Timestamp,
) -> Result<Record, CoreError> {
    let note = library
        .catalog
        .notes
        .get(&id)
        .ok_or_else(|| failure(ErrorCode::NotFound))?;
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
    Ok(Record {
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
    })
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
    let record = prepare_trash(library, id, expected, now)?;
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
    let note = library
        .catalog
        .notes
        .get(&id)
        .ok_or_else(|| failure(ErrorCode::NotFound))?;
    if &note.version != expected {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    if note.location != NoteLocation::Trash {
        return Err(failure(ErrorCode::WrongLocation));
    }
    let manifest = note.trash.as_ref().ok_or_else(blocked)?;
    let folder_id = if library
        .catalog
        .folders
        .contains_key(&manifest.original_folder_id)
    {
        manifest.original_folder_id
    } else {
        library.catalog.manifest.default_folder_id
    };
    let fallback = folder_id != manifest.original_folder_id;
    let folder = &library
        .catalog
        .folders
        .get(&folder_id)
        .ok_or_else(blocked)?
        .directory;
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
    if note.trash_stamp.as_ref() != Some(&manifest_file.stamp) {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    let observed = TrashManifest::parse(&manifest_file.bytes, id)?;
    if observed.original_folder_id != manifest.original_folder_id
        || observed.deleted_at != manifest.deleted_at
    {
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
        entry: Some(EntryEvidence {
            directory: Evidence::directory(&entry),
            manifest: Evidence::file(&manifest_file),
        }),
        deleted_at: manifest.deleted_at,
        progress: 0,
    };
    start(library, record, fault).map(|note| (note, fallback))
}

fn prepare_purge(
    library: &LockedLibrary,
    id: NoteId,
    expected: &NoteVersion,
) -> Result<Record, CoreError> {
    let note = library
        .catalog
        .notes
        .get(&id)
        .ok_or_else(|| failure(ErrorCode::NotFound))?;
    if &note.version != expected {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    if note.location != NoteLocation::Trash {
        return Err(failure(ErrorCode::WrongLocation));
    }
    no_owned_assets(&library.root, id)?;
    let manifest = note.trash.as_ref().ok_or_else(blocked)?;
    let trash = library.root.child(&Name::new("trash")?)?;
    let entry = trash.child(&Name::new(id.to_string())?)?;
    if entry.identity() != note.directory.identity() {
        return Err(blocked());
    }
    super::only_names(&entry, &["entry.toml", "note.md"])?;
    let file = required(&entry, &Name::new("note.md")?)?;
    let manifest_file = required(&entry, &Name::new("entry.toml")?)?;
    if file.stamp != note.stamp || note.trash_stamp.as_ref() != Some(&manifest_file.stamp) {
        return Err(failure(ErrorCode::RevisionConflict));
    }
    NoteDocument::parse(&file.bytes, id)?;
    TrashManifest::parse(&manifest_file.bytes, id)?;
    // Anchor the unchanged protected default directory as an additional
    // root-layout check. Purge never writes to this folder.
    let folder = &library
        .catalog
        .folders
        .get(&library.catalog.manifest.default_folder_id)
        .ok_or_else(blocked)?
        .directory;
    Ok(Record {
        kind: Kind::Purge,
        op: OperationId::generate()?,
        origin: Origin::capture(&library.root)?,
        library: library.catalog.manifest.id,
        note: id,
        folder_path: folder_path(&library.root, folder)?,
        folder: Evidence::directory(folder),
        trash: Evidence::directory(&trash),
        note_file: Evidence::file(&file),
        entry: Some(EntryEvidence {
            directory: Evidence::directory(&entry),
            manifest: Evidence::file(&manifest_file),
        }),
        deleted_at: manifest.deleted_at,
        progress: 0,
    })
}

pub(crate) fn purge_note(
    library: &mut LockedLibrary,
    id: NoteId,
    expected: &NoteVersion,
    fault: impl FnMut(Point) -> io::Result<()>,
) -> Result<(), CoreError> {
    library.scan_committed()?;
    library.catalog.ensure_writable()?;
    let record = prepare_purge(library, id, expected)?;
    start_operation(library, record, fault)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::journal::{initialize_empty, open_existing};
    use std::{
        env, fs as stdfs,
        io::{BufRead, BufReader, Write},
        os::unix::{fs::DirBuilderExt, process::ExitStatusExt},
        path::PathBuf,
        process::{Command, Stdio},
    };

    const BODY: &str = "\r\n# Điện thoại 😀\r\n";
    const MARKER: &[u8] = b"CORE008 synthetic destructive journal fixture\n";

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let base =
                env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from);
            let path = base.join(format!(
                "rs-notes-destructive-{}",
                OperationId::generate().unwrap()
            ));
            stdfs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            stdfs::write(path.join(".fixture"), MARKER).unwrap();
            stdfs::DirBuilder::new()
                .mode(0o700)
                .create(path.join("library"))
                .unwrap();
            Self(path)
        }

        fn root(&self) -> Dir {
            Dir::open_root(&self.0.join("library")).unwrap()
        }

        fn prepare(&self, kind: Kind) -> NoteId {
            let root = self.root();
            let mut library = initialize_empty(&root, now(), |_| Ok(())).unwrap();
            let id = NoteId::generate().unwrap();
            let folder =
                &library.catalog.folders[&library.catalog.manifest.default_folder_id].directory;
            let document = NoteDocument::create(id, now(), BODY).unwrap();
            publish(
                folder,
                &Name::new(format!("{id}.md")).unwrap(),
                document.original(),
                WriteExpectation::NoReplace,
            )
            .unwrap();
            library.scan_committed().unwrap();
            if kind != Kind::Trash {
                let expected = library.catalog.notes[&id].version.clone();
                trash_note(&mut library, id, &expected, now(), |_| Ok(())).unwrap();
            }
            id
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            stdfs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn now() -> Timestamp {
        "2026-12-05T00:00:00Z".parse().unwrap()
    }

    fn kill_at(kind: Kind, point: Point) {
        let fixture = Fixture::new();
        let id = fixture.prepare(kind);
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "storage::journal::destructive::tests::kill_probe",
                "--ignored",
                "--nocapture",
            ])
            .env("RS_NOTES_DESTRUCTIVE_CRASH_ROOT", &fixture.0)
            .env("RS_NOTES_DESTRUCTIVE_CRASH_ID", id.to_string())
            .env("RS_NOTES_DESTRUCTIVE_CRASH_KIND", kind.text())
            .env("RS_NOTES_DESTRUCTIVE_CRASH_POINT", format!("{point:?}"))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let ready = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok)
            .any(|line| line.contains("CORE008_DESTRUCTIVE_KILL_READY"));
        if !ready {
            let _ = child.kill();
            let _ = child.wait();
            panic!("child did not reach {point:?}");
        }
        child.kill().unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(9));
        let root = fixture.root();
        if kind == Kind::Trash && point == Point::StageCreate {
            // Stage identity was never durably bound; no guessing allowed.
            assert!(
                matches!(open_existing(&root), Err(error) if error.code == ErrorCode::RecoveryRequired)
            );
            let catalog = super::super::Catalog::scan(&root).unwrap();
            assert_eq!(catalog.notes[&id].read(id).unwrap().note.body, BODY);
            assert!(matches!(
                catalog.notes[&id].location,
                NoteLocation::Active(_)
            ));
        } else {
            let library = open_existing(&root).unwrap();
            library.catalog.ensure_writable().unwrap();
            if kind == Kind::Purge {
                assert!(!library.catalog.notes.contains_key(&id));
            } else {
                let record = &library.catalog.notes[&id];
                let note = record.read(id).unwrap();
                assert_eq!(note.note.body, BODY);
                assert_eq!(
                    note.note.revision,
                    NoteDocument::create(id, now(), BODY).unwrap().revision
                );
                let expected = if kind == Kind::Trash {
                    NoteLocation::Trash
                } else {
                    NoteLocation::Active(library.catalog.manifest.default_folder_id)
                };
                assert_eq!(note.note.location, expected);
            }
            assert!(journal(&root).unwrap().names().unwrap().is_empty());
        }
        eprintln!(
            "CORE008 {} SIGKILL/restart verified at {point:?}",
            kind.text()
        );
    }

    #[test]
    fn trash_and_restore_process_kill_boundaries() {
        for point in [
            Point::Intent,
            Point::StageCreate,
            Point::Prepared,
            Point::NoteMove,
            Point::NoteProgress,
            Point::EntryPublish,
            Point::EntryProgress,
            Point::JournalRemove,
        ] {
            kill_at(Kind::Trash, point);
        }
        for point in [
            Point::Intent,
            Point::NoteMove,
            Point::NoteProgress,
            Point::ManifestRemove,
            Point::ManifestProgress,
            Point::DirectoryRemove,
            Point::DirectoryProgress,
            Point::JournalRemove,
        ] {
            kill_at(Kind::Restore, point);
        }
    }

    #[test]
    fn purge_process_kill_boundaries() {
        for point in [
            Point::Intent,
            Point::EntryStage,
            Point::EntryStageProgress,
            Point::NoteRemove,
            Point::NoteRemoveProgress,
            Point::ManifestRemove,
            Point::ManifestProgress,
            Point::DirectoryRemove,
            Point::DirectoryProgress,
            Point::JournalRemove,
        ] {
            kill_at(Kind::Purge, point);
        }
    }

    #[test]
    #[ignore = "child-only crash probe invoked by parent process-kill fixture"]
    fn kill_probe() {
        let path = PathBuf::from(
            env::var_os("RS_NOTES_DESTRUCTIVE_CRASH_ROOT").expect("synthetic fixture"),
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("rs-notes-destructive-")
        );
        assert_eq!(stdfs::read(path.join(".fixture")).unwrap(), MARKER);
        let root = Dir::open_root(&path.join("library")).unwrap();
        let mut library = open_existing(&root).unwrap();
        let id: NoteId = env::var("RS_NOTES_DESTRUCTIVE_CRASH_ID")
            .unwrap()
            .parse()
            .unwrap();
        let expected = library.catalog.notes[&id].version.clone();
        let selected = env::var("RS_NOTES_DESTRUCTIVE_CRASH_POINT").unwrap();
        let fault = |point: Point| {
            if format!("{point:?}") == selected {
                println!("CORE008_DESTRUCTIVE_KILL_READY");
                io::stdout().flush().unwrap();
                std::thread::sleep(std::time::Duration::from_secs(30));
                panic!("parent did not kill crash probe");
            }
            Ok(())
        };
        match env::var("RS_NOTES_DESTRUCTIVE_CRASH_KIND")
            .unwrap()
            .as_str()
        {
            "trash-note" => {
                trash_note(&mut library, id, &expected, now(), fault).unwrap();
            }
            "restore-note" => {
                restore_note(&mut library, id, &expected, fault).unwrap();
            }
            "purge-note" => {
                purge_note(&mut library, id, &expected, fault).unwrap();
            }
            _ => panic!("invalid synthetic kind"),
        }
        panic!("crash point not reached");
    }

    #[test]
    fn restore_never_overwrites_new_destination_or_deletes_unknown_entry() {
        let fixture = Fixture::new();
        let id = fixture.prepare(Kind::Restore);
        let root = fixture.root();
        let mut library = open_existing(&root).unwrap();
        let version = library.catalog.notes[&id].version.clone();
        let entry = root.native_path().join("trash").join(id.to_string());
        let extra = entry.join("unknown.txt");
        stdfs::write(&extra, b"keep").unwrap();
        assert!(restore_note(&mut library, id, &version, |_| Ok(())).is_err());
        assert_eq!(stdfs::read(&extra).unwrap(), b"keep");
        stdfs::remove_file(&extra).unwrap();
        let folder =
            &library.catalog.folders[&library.catalog.manifest.default_folder_id].directory;
        let name = folder.native_path().join(format!("{id}.md"));
        stdfs::write(&name, b"external").unwrap();
        assert!(restore_note(&mut library, id, &version, |_| Ok(())).is_err());
        assert_eq!(stdfs::read(&name).unwrap(), b"external");
        assert!(entry.join("note.md").exists());
    }
    #[test]
    fn purge_refuses_unknown_files_assets_and_active_note() {
        let fixture = Fixture::new();
        let id = fixture.prepare(Kind::Purge);
        let root = fixture.root();
        let mut library = open_existing(&root).unwrap();
        let version = library.catalog.notes[&id].version.clone();
        let entry = root.native_path().join("trash").join(id.to_string());
        let extra = entry.join("unknown.txt");
        stdfs::write(&extra, b"keep").unwrap();
        assert!(purge_note(&mut library, id, &version, |_| Ok(())).is_err());
        assert_eq!(stdfs::read(&extra).unwrap(), b"keep");
        stdfs::remove_file(&extra).unwrap();
        let assets = root.native_path().join("attachments").join(id.to_string());
        stdfs::create_dir_all(&assets).unwrap();
        stdfs::write(assets.join("unknown"), b"asset").unwrap();
        assert!(purge_note(&mut library, id, &version, |_| Ok(())).is_err());
        assert_eq!(stdfs::read(assets.join("unknown")).unwrap(), b"asset");
        stdfs::remove_file(assets.join("unknown")).unwrap();
        stdfs::remove_dir(&assets).unwrap();
        let restored = restore_note(&mut library, id, &version, |_| Ok(()))
            .unwrap()
            .0;
        assert!(purge_note(&mut library, id, &restored.version, |_| Ok(())).is_err());
        assert_eq!(library.catalog.notes[&id].read(id).unwrap().note.body, BODY);
    }
}
