// SPDX-License-Identifier: GPL-3.0-or-later
//! Versioned initialization journal. Fixed typed steps only; no persisted
//! arbitrary path is treated as mutation authority. CORE-008 extends this
//! private journal boundary with destructive operation-specific plans.
//! A preparing record with an unbound stage is deliberately blocked rather
//! than claiming ownership after an interrupted mkdir. Explicit resolution
//! is required; unknown bytes are never recursively removed.

use super::{
    atomic::{
        FileSnapshot, FileStamp, WriteExpectation, atomic_write, inspect, move_directory,
        move_file, remove_verified,
    },
    catalog::Catalog,
    codec::{
        invalid,
        manifests::{FolderManifest, LibraryManifest},
        record::{digest, exact_keys, field, hex, object, parse_id, parse_u64},
    },
    failure, io_error,
    lock::StableLock,
    os_error,
    paths::{Dir, Identity, Name, open_regular},
    recovery::Origin,
    uncertain,
};
use crate::api::{
    CoreError, Effect, ErrorCode, FolderId, FolderName, LibraryId, OperationId, Revision, Timestamp,
};
use rustix::fs::{self, AtFlags, OFlags};
use std::io;
use toml::{Table, Value};

pub(crate) mod destructive;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Evidence {
    identity: Identity,
    revision: Option<Revision>,
}

impl Evidence {
    fn directory(dir: &Dir) -> Self {
        Self {
            identity: dir.identity(),
            revision: None,
        }
    }
    fn file(file: &FileSnapshot) -> Self {
        Self {
            identity: file.stamp.identity,
            revision: Some(file.stamp.revision),
        }
    }
    fn table(self) -> Table {
        let mut table = Table::from_iter([
            (
                "device".into(),
                Value::String(self.identity.device.to_string()),
            ),
            (
                "inode".into(),
                Value::String(self.identity.inode.to_string()),
            ),
        ]);
        if let Some(revision) = self.revision {
            table.insert("sha256".into(), Value::String(hex(revision.as_bytes())));
        }
        table
    }
    fn parse(table: &Table, file: bool) -> Result<Self, CoreError> {
        exact_keys(
            table,
            if file {
                &["device", "inode", "sha256"]
            } else {
                &["device", "inode"]
            },
        )?;
        let identity = Identity {
            device: parse_u64(field(table, "device")?)?,
            inode: parse_u64(field(table, "inode")?)?,
        };
        if identity.inode == 0 {
            return Err(invalid());
        }
        let revision = if file {
            Some(digest(field(table, "sha256")?)?)
        } else {
            None
        };
        Ok(Self { identity, revision })
    }
    fn matches_dir(self, dir: &Dir) -> bool {
        self == Self::directory(dir)
    }
    fn matches_file(self, file: &FileSnapshot) -> bool {
        self == Self::file(file)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Prepared {
    stage: Evidence,
    folders: Evidence,
    default_folder: Evidence,
    folder_manifest: Evidence,
    trash: Evidence,
    library_manifest: Evidence,
}

impl Prepared {
    fn table(&self) -> Table {
        Table::from_iter([
            ("stage".into(), Value::Table(self.stage.table())),
            ("folders".into(), Value::Table(self.folders.table())),
            (
                "default_folder".into(),
                Value::Table(self.default_folder.table()),
            ),
            (
                "folder_manifest".into(),
                Value::Table(self.folder_manifest.table()),
            ),
            ("trash".into(), Value::Table(self.trash.table())),
            (
                "library_manifest".into(),
                Value::Table(self.library_manifest.table()),
            ),
        ])
    }
    fn parse(table: &Table) -> Result<Self, CoreError> {
        exact_keys(
            table,
            &[
                "stage",
                "folders",
                "default_folder",
                "folder_manifest",
                "trash",
                "library_manifest",
            ],
        )?;
        Ok(Self {
            stage: Evidence::parse(object(table, "stage")?, false)?,
            folders: Evidence::parse(object(table, "folders")?, false)?,
            default_folder: Evidence::parse(object(table, "default_folder")?, false)?,
            folder_manifest: Evidence::parse(object(table, "folder_manifest")?, true)?,
            trash: Evidence::parse(object(table, "trash")?, false)?,
            library_manifest: Evidence::parse(object(table, "library_manifest")?, true)?,
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
struct InitRecord {
    op: OperationId,
    library: LibraryId,
    default_folder: FolderId,
    created_at: Timestamp,
    origin: Origin,
    progress: u8,
    prepared: Option<Prepared>,
}

impl InitRecord {
    fn name(&self) -> Result<Name, CoreError> {
        Name::new(format!("{}.toml", self.op))
    }
    fn stage_name(&self) -> Result<Name, CoreError> {
        Name::new(format!("{}-stage", self.op))
    }

    fn parse(bytes: &[u8], expected: OperationId) -> Result<Self, CoreError> {
        if bytes.len() > 1024 * 1024 {
            return Err(invalid());
        }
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
        let prepared = if table.contains_key("prepared") {
            exact_keys(
                &table,
                &[
                    "schema_version",
                    "type",
                    "operation_id",
                    "library_id",
                    "default_folder_id",
                    "created_at",
                    "origin",
                    "progress",
                    "prepared",
                ],
            )?;
            Some(Prepared::parse(object(&table, "prepared")?)?)
        } else {
            exact_keys(
                &table,
                &[
                    "schema_version",
                    "type",
                    "operation_id",
                    "library_id",
                    "default_folder_id",
                    "created_at",
                    "origin",
                    "progress",
                ],
            )?;
            None
        };
        if field(&table, "type")? != "initialize" {
            return Err(failure(ErrorCode::RecoveryRequired));
        }
        let op = parse_id::<OperationId>(field(&table, "operation_id")?)?;
        if op != expected {
            return Err(failure(ErrorCode::WrongLocation));
        }
        let progress = table
            .get("progress")
            .and_then(Value::as_integer)
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| *n <= 3)
            .ok_or_else(invalid)?;
        if prepared.is_none() && progress != 0 {
            return Err(invalid());
        }
        Ok(Self {
            op,
            library: parse_id(field(&table, "library_id")?)?,
            default_folder: parse_id(field(&table, "default_folder_id")?)?,
            created_at: field(&table, "created_at")?
                .parse()
                .map_err(|_| invalid())?,
            origin: Origin::parse(object(&table, "origin")?)?,
            progress,
            prepared,
        })
    }

    fn bytes(&self) -> Result<Vec<u8>, CoreError> {
        let mut table = Table::from_iter([
            ("schema_version".into(), Value::Integer(1)),
            ("type".into(), Value::String("initialize".into())),
            ("operation_id".into(), Value::String(self.op.to_string())),
            ("library_id".into(), Value::String(self.library.to_string())),
            (
                "default_folder_id".into(),
                Value::String(self.default_folder.to_string()),
            ),
            (
                "created_at".into(),
                Value::String(self.created_at.to_rfc3339()),
            ),
            ("origin".into(), Value::Table(self.origin.table())),
            ("progress".into(), Value::Integer(i64::from(self.progress))),
        ]);
        if let Some(prepared) = &self.prepared {
            table.insert("prepared".into(), Value::Table(prepared.table()));
        }
        let bytes = toml::to_string(&table).map_err(|_| invalid())?.into_bytes();
        if Self::parse(&bytes, self.op)? != *self {
            return Err(invalid());
        }
        Ok(bytes)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InitPoint {
    Control,
    Intent,
    StageCreate,
    Prepared,
    Move(u8),
    Progress(u8),
    StageRemoval,
    JournalRemoval,
}

pub(crate) struct LockedLibrary {
    pub(crate) root: Dir,
    lock: StableLock,
    pub(crate) catalog: Catalog,
}

impl LockedLibrary {
    pub(crate) fn check_lock(&self) -> Result<(), CoreError> {
        self.lock.check()
    }

    pub(crate) fn scan_committed(&mut self) -> Result<(), CoreError> {
        self.lock.check()?;
        let control = self.root.child(&Name::new(".rs-notes")?)?;
        let journal = control.child(&Name::new("journal")?)?;
        if load_record(&journal)?.is_some() || destructive::pending(&journal)? {
            return Err(blocked());
        }
        self.catalog = Catalog::scan(&self.root)?;
        self.lock.check()
    }

    pub(crate) fn recover_pending(&mut self) -> Result<(), CoreError> {
        self.lock.check()?;
        let control = self.root.child(&Name::new(".rs-notes")?)?;
        let journal = control.child(&Name::new("journal")?)?;
        self.catalog = if let Some((record, stamp)) = load_record(&journal)? {
            if destructive::pending(&journal)? {
                return Err(blocked());
            }
            replay(&self.root, &journal, &self.lock, record, stamp, |_| Ok(())).map_err(partial)?
        } else {
            destructive::recover(&self.root, &journal, &self.lock)?;
            Catalog::scan(&self.root)?
        };
        self.lock.check()
    }
}

fn blocked() -> CoreError {
    failure(ErrorCode::RecoveryRequired)
}

fn partial(mut error: CoreError) -> CoreError {
    if error.effect == Effect::NoChange {
        error.effect = Effect::Partial;
    }
    error
}

fn required(dir: &Dir, name: &Name) -> Result<FileSnapshot, CoreError> {
    inspect(dir, name)?.ok_or_else(blocked)
}

fn optional_child(dir: &Dir, name: &Name) -> Result<Option<Dir>, CoreError> {
    if dir.entry(name)?.is_none() {
        Ok(None)
    } else {
        dir.child(name).map(Some)
    }
}

fn only_names(dir: &Dir, expected: &[&str]) -> Result<(), CoreError> {
    let names = dir.names()?;
    if names.len() != expected.len()
        || names
            .iter()
            .any(|name| !expected.iter().any(|value| name.as_os_str() == *value))
    {
        return Err(blocked());
    }
    Ok(())
}

fn subset_names(dir: &Dir, allowed: &[&str]) -> Result<(), CoreError> {
    if dir
        .names()?
        .iter()
        .any(|name| !allowed.iter().any(|value| name.as_os_str() == *value))
    {
        return Err(blocked());
    }
    Ok(())
}

fn publish(
    dir: &Dir,
    name: &Name,
    bytes: &[u8],
    expected: WriteExpectation,
) -> Result<FileStamp, CoreError> {
    atomic_write(dir, name, bytes, expected, |_| Ok(()))
}

fn save_record(
    journal: &Dir,
    record: &InitRecord,
    expected: WriteExpectation,
) -> Result<FileStamp, CoreError> {
    publish(journal, &record.name()?, &record.bytes()?, expected)
}

fn load_record(journal: &Dir) -> Result<Option<(InitRecord, FileStamp)>, CoreError> {
    let mut found = None;
    let mut stages = Vec::new();
    for name in journal.names()? {
        let Some(raw) = name.as_os_str().to_str() else {
            continue;
        };
        if let Some(op) = raw.strip_suffix(".toml") {
            if found.is_some() {
                return Err(blocked());
            }
            let id = parse_id::<OperationId>(op)?;
            let file = required(journal, &name)?;
            found = Some((InitRecord::parse(&file.bytes, id)?, file.stamp));
        } else if raw.ends_with("-stage") {
            stages.push(name);
        }
    }
    for stage in stages {
        if found
            .as_ref()
            .is_none_or(|(record, _)| record.stage_name().ok().as_ref() != Some(&stage))
        {
            return Err(blocked());
        }
    }
    Ok(found)
}

fn verify_origin(root: &Dir, record: &InitRecord) -> Result<(), CoreError> {
    if Origin::capture(root)? != record.origin {
        return Err(blocked());
    }
    subset_names(root, &[".rs-notes", "folders", "trash", "library.toml"])
}

fn prepare(
    root: &Dir,
    journal: &Dir,
    record: &mut InitRecord,
    stamp: FileStamp,
    fault: &mut impl FnMut(InitPoint) -> io::Result<()>,
) -> Result<FileStamp, CoreError> {
    verify_origin(root, record)?;
    only_names(root, &[".rs-notes"])?;
    // A stage that predates the durable prepared evidence cannot be adopted.
    // Preserve it and require explicit resolution instead of guessing.
    if journal.entry(&record.stage_name()?)?.is_some() {
        return Err(blocked());
    }
    let stage = journal.create_child(&record.stage_name()?)?;
    fault(InitPoint::StageCreate).map_err(io_error)?;
    let folders = stage.create_child(&Name::new("folders")?)?;
    let default = folders.create_child(&Name::new(record.default_folder.to_string())?)?;
    let trash = stage.create_child(&Name::new("trash")?)?;
    let folder = FolderManifest::create(
        record.default_folder,
        FolderName::new("Notes")?,
        record.created_at,
    )?;
    let library = LibraryManifest::create(record.library, record.default_folder)?;
    publish(
        &default,
        &Name::new(".folder.toml")?,
        &folder.bytes()?,
        WriteExpectation::NoReplace,
    )?;
    publish(
        &stage,
        &Name::new("library.toml")?,
        &library.bytes()?,
        WriteExpectation::NoReplace,
    )?;
    let folder_file = required(&default, &Name::new(".folder.toml")?)?;
    let library_file = required(&stage, &Name::new("library.toml")?)?;
    record.prepared = Some(Prepared {
        stage: Evidence::directory(&stage),
        folders: Evidence::directory(&folders),
        default_folder: Evidence::directory(&default),
        folder_manifest: Evidence::file(&folder_file),
        trash: Evidence::directory(&trash),
        library_manifest: Evidence::file(&library_file),
    });
    validate_places(root, journal, record)?;
    let stamp = save_record(journal, record, WriteExpectation::Replace(stamp))?;
    fault(InitPoint::Prepared).map_err(io_error)?;
    Ok(stamp)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Stage,
    Root,
}

const STEPS: [&str; 3] = ["folders", "trash", "library.toml"];

fn verify_object(
    parent: &Dir,
    step: usize,
    record: &InitRecord,
    prepared: &Prepared,
) -> Result<(), CoreError> {
    let name = Name::new(STEPS[step])?;
    match step {
        0 => {
            let folders = parent.child(&name)?;
            if !prepared.folders.matches_dir(&folders) {
                return Err(blocked());
            }
            let id = record.default_folder.to_string();
            only_names(&folders, &[&id])?;
            let default = folders.child(&Name::new(&id)?)?;
            if !prepared.default_folder.matches_dir(&default) {
                return Err(blocked());
            }
            only_names(&default, &[".folder.toml"])?;
            let file = required(&default, &Name::new(".folder.toml")?)?;
            if !prepared.folder_manifest.matches_file(&file) {
                return Err(blocked());
            }
            let manifest = FolderManifest::parse(&file.bytes, record.default_folder)?;
            if manifest.name.display() != "Notes" || manifest.created_at != record.created_at {
                return Err(blocked());
            }
        }
        1 => {
            let trash = parent.child(&name)?;
            if !prepared.trash.matches_dir(&trash) {
                return Err(blocked());
            }
            only_names(&trash, &[])?;
        }
        2 => {
            let file = required(parent, &name)?;
            if !prepared.library_manifest.matches_file(&file) {
                return Err(blocked());
            }
            let manifest = LibraryManifest::parse(&file.bytes)?;
            if manifest.id != record.library || manifest.default_folder_id != record.default_folder
            {
                return Err(blocked());
            }
        }
        _ => return Err(failure(ErrorCode::InternalInvariant)),
    }
    Ok(())
}

fn validate_places(
    root: &Dir,
    journal: &Dir,
    record: &InitRecord,
) -> Result<(Option<Dir>, [Place; 3]), CoreError> {
    verify_origin(root, record)?;
    let prepared = record.prepared.as_ref().ok_or_else(blocked)?;
    let stage = optional_child(journal, &record.stage_name()?)?;
    if let Some(stage) = &stage {
        if !prepared.stage.matches_dir(stage) {
            return Err(blocked());
        }
        subset_names(stage, &STEPS)?;
    } else if record.progress != 3 {
        return Err(blocked());
    }
    let mut places = [Place::Stage; 3];
    for (index, step) in STEPS.iter().enumerate() {
        let name = Name::new(step)?;
        let in_stage = match &stage {
            Some(stage) => stage.entry(&name)?.is_some(),
            None => false,
        };
        let in_root = root.entry(&name)?.is_some();
        let parent = match (in_stage, in_root) {
            (true, false) => stage.as_ref().ok_or_else(blocked)?,
            (false, true) => {
                places[index] = Place::Root;
                root
            }
            _ => return Err(blocked()),
        };
        verify_object(parent, index, record, prepared)?;
    }
    // A valid published prefix, with progress advisory but never ahead
    // of actual verified identities. Do not execute later steps early.
    let completed = places
        .iter()
        .take_while(|place| **place == Place::Root)
        .count();
    if places[completed..].contains(&Place::Root) || usize::from(record.progress) > completed {
        return Err(blocked());
    }
    Ok((stage, places))
}

fn sync_object(root: &Dir, step: usize, record: &InitRecord) -> Result<(), CoreError> {
    let prepared = record.prepared.as_ref().ok_or_else(blocked)?;
    verify_object(root, step, record, prepared)?;
    if step == 0 {
        let folders = root.child(&Name::new("folders")?)?;
        let default = folders.child(&Name::new(record.default_folder.to_string())?)?;
        let (fd, _) = open_regular(&default, &Name::new(".folder.toml")?, OFlags::RDONLY)?
            .ok_or_else(blocked)?;
        fs::fsync(&fd).map_err(os_error)?;
        default.sync()?;
        folders.sync()?;
    } else if step == 1 {
        root.child(&Name::new("trash")?)?.sync()?;
    } else if step == 2 {
        let (fd, _) =
            open_regular(root, &Name::new("library.toml")?, OFlags::RDONLY)?.ok_or_else(blocked)?;
        fs::fsync(&fd).map_err(os_error)?;
    }
    root.sync()?;
    verify_object(root, step, record, prepared)
}

fn remove_stage(journal: &Dir, stage: &Dir, record: &InitRecord) -> Result<(), CoreError> {
    let prepared = record.prepared.as_ref().ok_or_else(blocked)?;
    let name = record.stage_name()?;
    let observed = journal.child(&name)?;
    if observed.identity() != stage.identity() || !prepared.stage.matches_dir(&observed) {
        return Err(blocked());
    }
    only_names(&observed, &[])?;
    observed.revalidate()?;
    fs::unlinkat(journal.fd(), name.as_os_str(), AtFlags::REMOVEDIR)
        .map_err(super::rename_error)?;
    journal.sync().map_err(uncertain)
}

fn replay(
    root: &Dir,
    journal: &Dir,
    lock: &StableLock,
    mut record: InitRecord,
    mut stamp: FileStamp,
    mut fault: impl FnMut(InitPoint) -> io::Result<()>,
) -> Result<Catalog, CoreError> {
    lock.check()?;
    verify_origin(root, &record)?;
    if record.prepared.is_none() {
        stamp = prepare(root, journal, &mut record, stamp, &mut fault)?;
    }
    for (index, step) in STEPS.iter().enumerate() {
        lock.check()?;
        let (stage, places) = validate_places(root, journal, &record)?;
        if places[index] == Place::Stage {
            let stage = stage.as_ref().ok_or_else(blocked)?;
            let name = Name::new(step)?;
            if index == 2 {
                let file = required(stage, &name)?;
                if !record
                    .prepared
                    .as_ref()
                    .ok_or_else(blocked)?
                    .library_manifest
                    .matches_file(&file)
                {
                    return Err(blocked());
                }
                move_file(stage, &name, &file.stamp, root, &name)?;
            } else {
                let child = stage.child(&name)?;
                verify_object(
                    stage,
                    index,
                    &record,
                    record.prepared.as_ref().ok_or_else(blocked)?,
                )?;
                move_directory(stage, &name, &child, root, &name)?;
            }
            fault(InitPoint::Move((index + 1) as u8)).map_err(io_error)?;
        }
        sync_object(root, index, &record)?;
        if let Some(stage) = &stage {
            stage.sync()?;
        }
        validate_places(root, journal, &record)?;
        let progress = (index + 1) as u8;
        if record.progress < progress {
            record.progress = progress;
            stamp = save_record(journal, &record, WriteExpectation::Replace(stamp))?;
            fault(InitPoint::Progress(progress)).map_err(io_error)?;
        }
    }
    let (stage, places) = validate_places(root, journal, &record)?;
    if places != [Place::Root; 3] || record.progress != 3 {
        return Err(blocked());
    }
    let catalog = Catalog::scan(root)?;
    catalog.ensure_writable()?;
    lock.check()?;
    if let Some(stage) = stage {
        remove_stage(journal, &stage, &record)?;
        fault(InitPoint::StageRemoval).map_err(io_error)?;
    }
    remove_verified(journal, &record.name()?, &stamp)?;
    fault(InitPoint::JournalRemoval).map_err(io_error)?;
    lock.check()?;
    Ok(catalog)
}

pub(crate) fn initialize_empty(
    root: &Dir,
    created_at: Timestamp,
    mut fault: impl FnMut(InitPoint) -> io::Result<()>,
) -> Result<LockedLibrary, CoreError> {
    if !root.names()?.is_empty() {
        return Err(failure(ErrorCode::InvalidFormat));
    }
    let record = InitRecord {
        op: OperationId::generate()?,
        library: LibraryId::generate()?,
        default_folder: FolderId::generate()?,
        created_at: created_at.to_rfc3339().parse().map_err(|_| invalid())?,
        origin: Origin::capture(root)?,
        progress: 0,
        prepared: None,
    };
    let control = root.create_child(&Name::new(".rs-notes")?)?;
    let result = (|| {
        let lock = StableLock::acquire(&control)?;
        let journal = control.create_child(&Name::new("journal")?)?;
        fault(InitPoint::Control).map_err(io_error)?;
        only_names(root, &[".rs-notes"])?;
        let stamp = save_record(&journal, &record, WriteExpectation::NoReplace)?;
        fault(InitPoint::Intent).map_err(io_error)?;
        let catalog = replay(root, &journal, &lock, record, stamp, fault)?;
        Ok(LockedLibrary {
            root: root.clone(),
            lock,
            catalog,
        })
    })();
    result.map_err(partial)
}

pub(crate) fn open_existing(root: &Dir) -> Result<LockedLibrary, CoreError> {
    // Preflight before any possible stable-lock creation. Unknown roots
    // or unsupported schemas are never silently adopted or modified.
    let manifest_name = Name::new("library.toml")?;
    let recognized = inspect(root, &manifest_name)?
        .map(|file| LibraryManifest::parse(&file.bytes))
        .transpose()?
        .is_some();
    let control = root.child(&Name::new(".rs-notes")?)?;
    let journal = control.child(&Name::new("journal")?)?;
    let pending = load_record(&journal)?;
    if pending.is_some() && destructive::pending(&journal)? {
        return Err(blocked());
    }
    if !recognized && pending.is_none() {
        return Err(blocked());
    }
    if let Some((record, _)) = &pending {
        verify_origin(root, record)?;
    }
    let lock = StableLock::acquire(&control)?;
    let catalog = if let Some((record, stamp)) = load_record(&journal)? {
        replay(root, &journal, &lock, record, stamp, |_| Ok(())).map_err(partial)?
    } else {
        destructive::recover(root, &journal, &lock)?;
        Catalog::scan(root)?
    };
    lock.check()?;
    Ok(LockedLibrary {
        root: root.clone(),
        lock,
        catalog,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        env, fs as stdfs,
        io::{BufRead, BufReader, Write},
        os::unix::{fs::DirBuilderExt, process::ExitStatusExt},
        path::PathBuf,
        process::{Command, Stdio},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let base =
                env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from);
            let path = base.join(format!(
                "rs-notes-journal-{}",
                OperationId::generate().unwrap()
            ));
            stdfs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            stdfs::write(
                path.join(".fixture"),
                b"CORE004 synthetic journal fixture\n",
            )
            .unwrap();
            stdfs::DirBuilder::new()
                .mode(0o700)
                .create(path.join("library"))
                .unwrap();
            Self(path)
        }
        fn root(&self) -> Dir {
            Dir::open_root(&self.0.join("library")).unwrap()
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

    #[test]
    fn init_creates_recognized_library_and_never_adopts_unknown_root() {
        let fixture = Fixture::new();
        let root = fixture.root();
        stdfs::write(root.native_path().join("unknown"), b"keep").unwrap();
        assert!(initialize_empty(&root, now(), |_| Ok(())).is_err());
        assert_eq!(
            stdfs::read(root.native_path().join("unknown")).unwrap(),
            b"keep"
        );
        stdfs::remove_file(root.native_path().join("unknown")).unwrap();
        let library = initialize_empty(&root, now(), |_| Ok(())).unwrap();
        let id = library.catalog.manifest.id;
        library.check_lock().unwrap();
        assert!(open_existing(&root).is_err());
        drop(library);
        let reopened = open_existing(&root).unwrap();
        assert_eq!(reopened.catalog.manifest.id, id);
        assert_eq!(reopened.catalog.folders.len(), 1);
        assert!(reopened.catalog.notes.is_empty());
        assert!(
            root.child(&Name::new(".rs-notes").unwrap())
                .unwrap()
                .child(&Name::new("journal").unwrap())
                .unwrap()
                .names()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn interrupted_init_preserves_ambiguous_stage_and_both_destinations() {
        let fixture = Fixture::new();
        let root = fixture.root();
        let result = initialize_empty(&root, now(), |point| {
            if point == InitPoint::StageCreate {
                Err(io::Error::other("stop"))
            } else {
                Ok(())
            }
        });
        assert!(matches!(result, Err(error) if error.effect == Effect::Partial));
        assert!(
            matches!(open_existing(&root), Err(error) if error.code == ErrorCode::RecoveryRequired)
        );
        let journal = root
            .child(&Name::new(".rs-notes").unwrap())
            .unwrap()
            .child(&Name::new("journal").unwrap())
            .unwrap();
        assert_eq!(journal.names().unwrap().len(), 2);

        let fixture = Fixture::new();
        let root = fixture.root();
        let result = initialize_empty(&root, now(), |point| {
            if point == InitPoint::Move(1) {
                stdfs::create_dir(root.native_path().join("trash"))?;
                stdfs::write(root.native_path().join("trash/unknown"), b"keep")?;
                return Err(io::Error::other("stop"));
            }
            Ok(())
        });
        assert!(result.is_err());
        assert!(
            matches!(open_existing(&root), Err(error) if error.code == ErrorCode::RecoveryRequired)
        );
        assert_eq!(
            stdfs::read(root.native_path().join("trash/unknown")).unwrap(),
            b"keep"
        );
        assert!(!root.native_path().join("library.toml").exists());
    }

    #[test]
    fn process_kill_at_init_boundaries_resumes_or_blocks_without_guessing() {
        for point in [
            InitPoint::Control,
            InitPoint::Intent,
            InitPoint::StageCreate,
            InitPoint::Prepared,
            InitPoint::Move(1),
            InitPoint::Progress(1),
            InitPoint::Move(2),
            InitPoint::Progress(2),
            InitPoint::Move(3),
            InitPoint::Progress(3),
            InitPoint::StageRemoval,
            InitPoint::JournalRemoval,
        ] {
            let fixture = Fixture::new();
            let mut child = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "storage::journal::tests::init_kill_probe",
                    "--ignored",
                    "--nocapture",
                ])
                .env("RS_NOTES_INIT_CRASH_ROOT", &fixture.0)
                .env("RS_NOTES_INIT_CRASH_POINT", format!("{point:?}"))
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let ready = BufReader::new(child.stdout.take().unwrap())
                .lines()
                .map_while(Result::ok)
                .any(|line| line.contains("CORE004_INIT_KILL_READY"));
            if !ready {
                let _ = child.kill();
                let _ = child.wait();
                panic!("child did not reach {point:?}");
            }
            child.kill().unwrap();
            assert_eq!(child.wait().unwrap().signal(), Some(9));
            let root = fixture.root();
            if matches!(point, InitPoint::Control | InitPoint::StageCreate) {
                assert!(
                    matches!(open_existing(&root), Err(error) if error.code == ErrorCode::RecoveryRequired)
                );
                assert!(!root.native_path().join("library.toml").exists());
            } else {
                let library = open_existing(&root).unwrap();
                library.catalog.ensure_writable().unwrap();
                assert_eq!(library.catalog.folders.len(), 1);
                assert!(library.catalog.notes.is_empty());
                let journal = root
                    .child(&Name::new(".rs-notes").unwrap())
                    .unwrap()
                    .child(&Name::new("journal").unwrap())
                    .unwrap();
                assert!(journal.names().unwrap().is_empty());
            }
            eprintln!("CORE004 init SIGKILL/restart verified at {point:?}");
        }
    }

    #[test]
    #[ignore = "child-only crash probe invoked by parent process-kill fixture"]
    fn init_kill_probe() {
        let path = PathBuf::from(
            env::var_os("RS_NOTES_INIT_CRASH_ROOT").expect("synthetic parent fixture"),
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("rs-notes-journal-")
        );
        assert_eq!(
            stdfs::read(path.join(".fixture")).unwrap(),
            b"CORE004 synthetic journal fixture\n"
        );
        let root = Dir::open_root(&path.join("library")).unwrap();
        let expected = env::var("RS_NOTES_INIT_CRASH_POINT").unwrap();
        let _ = initialize_empty(&root, now(), |point| {
            if format!("{point:?}") == expected {
                println!("CORE004_INIT_KILL_READY");
                io::stdout().flush().unwrap();
                std::thread::sleep(std::time::Duration::from_secs(30));
                panic!("parent did not kill crash probe");
            }
            Ok(())
        });
        panic!("requested crash point not reached");
    }
}
