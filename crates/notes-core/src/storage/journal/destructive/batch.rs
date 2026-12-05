// SPDX-License-Identifier: GPL-3.0-or-later
//! Durable outer intent for a confirmed set of notes/folders. A child
//! intent is removed only AFTER the outer completion cursor is durable.
//! Unknown contents stop the operation; no recursive deletion or guessing.

use super::{
    Evidence, INTENT, Kind, LockedLibrary, Record, StableLock, blocked, exact_file, folder_path,
    journal, load, open_folder, optional_child, partial, prepare_purge, prepare_trash, publish,
    remove_empty_entry, replay_with_completion, required, sync_file,
};
use crate::{
    api::{
        AffectedItem, AffectedVersion, CoreError, ErrorCode, FolderId, ItemFailure, LibraryId,
        NoteLocation, OperationId, OperationReport, OperationState, Timestamp,
    },
    ports::storage::BatchAction,
    storage::{
        atomic::{FileStamp, WriteExpectation, inspect, move_directory, remove_verified},
        catalog::Catalog,
        codec::{
            invalid,
            manifests::{FolderManifest, LibraryManifest},
            record::{exact_keys, field, object, parse_id},
        },
        failure, io_error,
        paths::{Dir, Name},
        recovery::Origin,
        uncertain,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};
use toml::{Table, Value};

const BATCH: &str = "batch.intent";
const FOLDER_STAGE: &str = "batch-folder-";
const MAX_RECORD_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone)]
struct FolderStep {
    path: Vec<FolderId>,
    parent: Evidence,
    directory: Evidence,
    manifest: Evidence,
}

impl FolderStep {
    fn id(&self) -> FolderId {
        // Construction and parsing require a nonempty path.
        self.path[self.path.len() - 1]
    }

    fn table(&self) -> Table {
        Table::from_iter([
            (
                "path".into(),
                Value::Array(
                    self.path
                        .iter()
                        .map(|id| Value::String(id.to_string()))
                        .collect(),
                ),
            ),
            ("parent".into(), Value::Table(self.parent.table())),
            ("directory".into(), Value::Table(self.directory.table())),
            ("manifest".into(), Value::Table(self.manifest.table())),
        ])
    }

    fn parse(table: &Table) -> Result<Self, CoreError> {
        exact_keys(table, &["path", "parent", "directory", "manifest"])?;
        let path = table
            .get("path")
            .and_then(Value::as_array)
            .ok_or_else(invalid)?
            .iter()
            .map(|value| parse_id::<FolderId>(value.as_str().ok_or_else(invalid)?))
            .collect::<Result<Vec<_>, _>>()?;
        if path.is_empty()
            || path.len() > 128
            || path.iter().collect::<BTreeSet<_>>().len() != path.len()
        {
            return Err(invalid());
        }
        Ok(Self {
            path,
            parent: Evidence::parse(object(table, "parent")?, false)?,
            directory: Evidence::parse(object(table, "directory")?, false)?,
            manifest: Evidence::parse(object(table, "manifest")?, true)?,
        })
    }
}

#[derive(Clone)]
enum Step {
    Note(Box<Record>),
    Folder(FolderStep),
}

impl Step {
    fn item(&self) -> AffectedItem {
        match self {
            Self::Note(record) => AffectedItem::Note(record.note),
            Self::Folder(folder) => AffectedItem::Folder(folder.id()),
        }
    }

    fn table(&self) -> Result<Table, CoreError> {
        Ok(match self {
            Self::Note(record) => Table::from_iter([(
                "note".into(),
                Value::String(String::from_utf8(record.bytes()?).map_err(|_| invalid())?),
            )]),
            Self::Folder(folder) => {
                Table::from_iter([("folder".into(), Value::Table(folder.table()))])
            }
        })
    }

    fn parse(table: &Table) -> Result<Self, CoreError> {
        if table.contains_key("note") {
            exact_keys(table, &["note"])?;
            let record = Record::parse(field(table, "note")?.as_bytes())?;
            if record.kind == Kind::Restore
                || record.progress != 0
                || (record.kind == Kind::Trash && record.entry.is_some())
            {
                return Err(invalid());
            }
            Ok(Self::Note(Box::new(record)))
        } else {
            exact_keys(table, &["folder"])?;
            Ok(Self::Folder(FolderStep::parse(object(table, "folder")?)?))
        }
    }
}

#[derive(Clone)]
struct Batch {
    op: OperationId,
    origin: Origin,
    library: LibraryId,
    steps: Vec<Step>,
    cursor: usize,
    folder_phase: u8,
}

impl Batch {
    fn bytes(&self) -> Result<Vec<u8>, CoreError> {
        let table = Table::from_iter([
            ("schema_version".into(), Value::Integer(1)),
            ("type".into(), Value::String("destructive-batch".into())),
            ("operation_id".into(), Value::String(self.op.to_string())),
            ("origin".into(), Value::Table(self.origin.table())),
            ("library_id".into(), Value::String(self.library.to_string())),
            (
                "cursor".into(),
                Value::Integer(i64::try_from(self.cursor).map_err(|_| invalid())?),
            ),
            (
                "folder_phase".into(),
                Value::Integer(i64::from(self.folder_phase)),
            ),
            (
                "steps".into(),
                Value::Array(
                    self.steps
                        .iter()
                        .map(|step| step.table().map(Value::Table))
                        .collect::<Result<Vec<_>, _>>()?,
                ),
            ),
        ]);
        let bytes = toml::to_string(&table)
            .map(String::into_bytes)
            .map_err(|_| invalid())?;
        if bytes.len() > MAX_RECORD_BYTES {
            return Err(failure(ErrorCode::InvalidInput));
        }
        Ok(bytes)
    }

    fn parse(bytes: &[u8]) -> Result<Self, CoreError> {
        if bytes.len() > MAX_RECORD_BYTES {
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
                "cursor",
                "folder_phase",
                "steps",
            ],
        )?;
        if table.get("schema_version").and_then(Value::as_integer) != Some(1)
            || field(&table, "type")? != "destructive-batch"
        {
            return Err(failure(ErrorCode::UnsupportedSchema));
        }
        let steps = table
            .get("steps")
            .and_then(Value::as_array)
            .ok_or_else(invalid)?
            .iter()
            .map(|value| Step::parse(value.as_table().ok_or_else(invalid)?))
            .collect::<Result<Vec<_>, _>>()?;
        let cursor = table
            .get("cursor")
            .and_then(Value::as_integer)
            .and_then(|value| usize::try_from(value).ok())
            .filter(|value| *value <= steps.len())
            .ok_or_else(invalid)?;
        let folder_phase = table
            .get("folder_phase")
            .and_then(Value::as_integer)
            .and_then(|value| u8::try_from(value).ok())
            .filter(|value| *value <= 2)
            .ok_or_else(invalid)?;
        if folder_phase != 0 && !matches!(steps.get(cursor), Some(Step::Folder(_))) {
            return Err(invalid());
        }
        let origin = Origin::parse(object(&table, "origin")?)?;
        let library = parse_id(field(&table, "library_id")?)?;
        let mut ids = std::collections::HashSet::new();
        let mut child_ops = BTreeSet::new();
        let mut folders_started = false;
        let mut note_kind = None;
        let mut prior_depth = usize::MAX;
        for step in &steps {
            if !ids.insert(step.item()) {
                return Err(invalid());
            }
            match step {
                Step::Note(record) => {
                    if folders_started
                        || record.origin != origin
                        || record.library != library
                        || !child_ops.insert(record.op)
                        || note_kind.is_some_and(|kind| kind != record.kind)
                    {
                        return Err(invalid());
                    }
                    note_kind = Some(record.kind);
                }
                Step::Folder(folder) => {
                    if note_kind == Some(Kind::Purge) || folder.path.len() > prior_depth {
                        return Err(invalid());
                    }
                    folders_started = true;
                    prior_depth = folder.path.len();
                }
            }
        }
        Ok(Self {
            op: parse_id(field(&table, "operation_id")?)?,
            origin,
            library,
            steps,
            cursor,
            folder_phase,
        })
    }

    fn stage_name(&self) -> Result<Name, CoreError> {
        Name::new(format!("{FOLDER_STAGE}{}", self.op))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Point {
    Intent,
    ChildIntent,
    Child(super::Point),
    ChildCommitted,
    ChildRemoved,
    FolderStaged,
    FolderStageProgress,
    FolderManifestRemoved,
    FolderManifestProgress,
    FolderRemoved,
    FolderProgress,
    JournalRemoved,
}

fn load_batch(dir: &Dir) -> Result<Option<(Batch, FileStamp)>, CoreError> {
    let found = inspect(dir, &Name::new(BATCH)?)?
        .map(|file| Ok::<_, CoreError>((Batch::parse(&file.bytes)?, file.stamp)))
        .transpose()?;
    for name in dir.names()? {
        if name
            .as_os_str()
            .to_str()
            .is_some_and(|name| name.starts_with(FOLDER_STAGE))
            && found.as_ref().is_none_or(|(batch, _)| {
                batch.stage_name().ok().as_ref() != Some(&name)
                    || !matches!(batch.steps.get(batch.cursor), Some(Step::Folder(_)))
            })
        {
            return Err(blocked());
        }
    }
    Ok(found)
}

pub(super) fn pending(dir: &Dir) -> Result<bool, CoreError> {
    Ok(load_batch(dir)?.is_some())
}

fn ensure_batch(dir: &Dir, stamp: &FileStamp) -> Result<(), CoreError> {
    if inspect(dir, &Name::new(BATCH)?)?.is_none_or(|file| file.stamp != *stamp) {
        return Err(blocked());
    }
    Ok(())
}

fn progress(
    dir: &Dir,
    batch: &mut Batch,
    stamp: &mut FileStamp,
    cursor: usize,
    phase: u8,
) -> Result<(), CoreError> {
    ensure_batch(dir, stamp)?;
    let mut next = batch.clone();
    next.cursor = cursor;
    next.folder_phase = phase;
    let written = publish(
        dir,
        &Name::new(BATCH)?,
        &next.bytes()?,
        WriteExpectation::Replace(stamp.clone()),
    )?;
    *stamp = written;
    batch.cursor = cursor;
    batch.folder_phase = phase;
    Ok(())
}

fn same_child(original: &Record, actual: &Record) -> Result<bool, CoreError> {
    let mut normalized = actual.clone();
    normalized.progress = 0;
    if original.kind == Kind::Trash {
        normalized.entry = None;
    }
    Ok(original.bytes()? == normalized.bytes()?)
}

fn verify_origin(root: &Dir, batch: &Batch) -> Result<LibraryManifest, CoreError> {
    let manifest = LibraryManifest::parse(&required(root, &Name::new("library.toml")?)?.bytes)?;
    if Origin::capture(root)? != batch.origin || manifest.id != batch.library {
        return Err(blocked());
    }
    Ok(manifest)
}

fn replay_folder(
    root: &Dir,
    dir: &Dir,
    lock: &StableLock,
    batch: &mut Batch,
    stamp: &mut FileStamp,
    step: &FolderStep,
    fault: &mut impl FnMut(Point) -> io::Result<()>,
) -> Result<(), CoreError> {
    let manifest = verify_origin(root, batch)?;
    if step.id() == manifest.default_folder_id {
        return Err(failure(ErrorCode::ProtectedFolder));
    }
    let parent = open_folder(root, &step.path[..step.path.len() - 1])?;
    if !step.parent.matches_dir(&parent) {
        return Err(blocked());
    }
    let name = Name::new(step.id().to_string())?;
    let stage_name = batch.stage_name()?;
    let manifest_name = Name::new(".folder.toml")?;
    lock.check()?;
    ensure_batch(dir, stamp)?;
    let stage = match (
        optional_child(&parent, &name)?,
        optional_child(dir, &stage_name)?,
    ) {
        (Some(folder), None) if batch.folder_phase == 0 => {
            if !step.directory.matches_dir(&folder) {
                return Err(blocked());
            }
            // Other known children were processed first. Unknown content
            // remains in place, never moved or deleted as part of a batch.
            super::super::only_names(&folder, &[".folder.toml"])?;
            let file = exact_file(&folder, &manifest_name, step.manifest)?.ok_or_else(blocked)?;
            FolderManifest::parse(&file.bytes, step.id())?;
            let moved = move_directory(&parent, &name, &folder, dir, &stage_name)?;
            fault(Point::FolderStaged).map_err(io_error)?;
            Some(moved)
        }
        (None, Some(stage)) => Some(stage),
        (None, None) if batch.folder_phase == 2 => None,
        _ => return Err(blocked()),
    };
    if let Some(stage) = stage {
        if !step.directory.matches_dir(&stage) {
            return Err(blocked());
        }
        super::super::subset_names(&stage, &[".folder.toml"])?;
        if batch.folder_phase == 0 {
            sync_file(&stage, &manifest_name, step.manifest)?;
            dir.sync()?;
            parent.sync()?;
            let cursor = batch.cursor;
            progress(dir, batch, stamp, cursor, 1)?;
            fault(Point::FolderStageProgress).map_err(io_error)?;
        }
        lock.check()?;
        ensure_batch(dir, stamp)?;
        if let Some(file) = exact_file(&stage, &manifest_name, step.manifest)? {
            if batch.folder_phase != 1 {
                return Err(blocked());
            }
            FolderManifest::parse(&file.bytes, step.id())?;
            remove_verified(&stage, &manifest_name, &file.stamp)?;
            fault(Point::FolderManifestRemoved).map_err(io_error)?;
        }
        stage.sync()?;
        let cursor = batch.cursor;
        progress(dir, batch, stamp, cursor, 2)?;
        fault(Point::FolderManifestProgress).map_err(io_error)?;
        lock.check()?;
        ensure_batch(dir, stamp)?;
        remove_empty_entry(dir, &stage_name, &stage, step.directory)?;
        fault(Point::FolderRemoved).map_err(io_error)?;
    }
    if parent.entry(&name)?.is_some() || dir.entry(&stage_name)?.is_some() {
        return Err(blocked());
    }
    parent.sync()?;
    dir.sync()?;
    let next = batch.cursor + 1;
    progress(dir, batch, stamp, next, 0)?;
    fault(Point::FolderProgress).map_err(io_error)?;
    Ok(())
}

struct ChildRun {
    original: Box<Record>,
    child: Record,
    stamp: FileStamp,
    index: usize,
}

fn run_child(
    root: &Dir,
    dir: &Dir,
    lock: &StableLock,
    batch: &mut Batch,
    stamp: &mut FileStamp,
    run: ChildRun,
    fault: &mut impl FnMut(Point) -> io::Result<()>,
) -> Result<(), CoreError> {
    let ChildRun {
        original,
        child,
        stamp: child_stamp,
        index,
    } = run;
    if !same_child(&original, &child)? || batch.folder_phase != 0 {
        return Err(blocked());
    }
    // Callback runs after terminal disk verification, before child removal.
    // Both callbacks run synchronously and never overlap. RefCell keeps
    // the shared injected fault seam separate from production authority.
    let fault = std::cell::RefCell::new(fault);
    replay_with_completion(
        root,
        dir,
        lock,
        child,
        child_stamp,
        |point| (fault.borrow_mut())(Point::Child(point)),
        || {
            if batch.cursor == index {
                progress(dir, batch, stamp, index + 1, 0)?;
                (fault.borrow_mut())(Point::ChildCommitted).map_err(io_error)?;
            } else if batch.cursor != index + 1 {
                return Err(blocked());
            }
            Ok(())
        },
    )?;
    (fault.into_inner())(Point::ChildRemoved).map_err(io_error)?;
    Ok(())
}

fn replay(
    root: &Dir,
    dir: &Dir,
    lock: &StableLock,
    batch: &mut Batch,
    stamp: &mut FileStamp,
    mut fault: impl FnMut(Point) -> io::Result<()>,
) -> Result<(), CoreError> {
    verify_origin(root, batch)?;
    lock.check()?;
    ensure_batch(dir, stamp)?;
    if let Some((child, child_stamp)) = load(dir)? {
        let index = if matches!(batch.steps.get(batch.cursor), Some(Step::Note(record)) if record.op == child.op)
        {
            batch.cursor
        } else if batch.cursor > 0
            && matches!(batch.steps.get(batch.cursor-1), Some(Step::Note(record)) if record.op == child.op)
        {
            batch.cursor - 1
        } else {
            return Err(blocked());
        };
        let Step::Note(original) = batch.steps[index].clone() else {
            return Err(blocked());
        };
        run_child(
            root,
            dir,
            lock,
            batch,
            stamp,
            ChildRun {
                original,
                child,
                stamp: child_stamp,
                index,
            },
            &mut fault,
        )?;
    }
    while let Some(step) = batch.steps.get(batch.cursor).cloned() {
        lock.check()?;
        ensure_batch(dir, stamp)?;
        verify_origin(root, batch)?;
        match step {
            Step::Note(original) => {
                let index = batch.cursor;
                if batch.folder_phase != 0 || load(dir)?.is_some() {
                    return Err(blocked());
                }
                // The original record was bound before the first mutation.
                let child_stamp = publish(
                    dir,
                    &Name::new(INTENT)?,
                    &original.bytes()?,
                    WriteExpectation::NoReplace,
                )?;
                fault(Point::ChildIntent).map_err(io_error)?;
                run_child(
                    root,
                    dir,
                    lock,
                    batch,
                    stamp,
                    ChildRun {
                        original: original.clone(),
                        child: *original,
                        stamp: child_stamp,
                        index,
                    },
                    &mut fault,
                )?;
            }
            Step::Folder(folder) => {
                replay_folder(root, dir, lock, batch, stamp, &folder, &mut fault)?
            }
        }
    }
    let catalog = Catalog::scan(root)?;
    catalog.ensure_writable()?;
    for step in &batch.steps {
        match step {
            Step::Note(record) if record.kind == Kind::Trash => {
                let note = catalog.notes.get(&record.note).ok_or_else(blocked)?;
                if note.location != NoteLocation::Trash
                    || note.stamp.identity != record.note_file.identity
                    || Some(note.stamp.revision) != record.note_file.revision
                {
                    return Err(blocked());
                }
            }
            Step::Note(record) => {
                if catalog.notes.contains_key(&record.note) {
                    return Err(blocked());
                }
            }
            Step::Folder(folder) => {
                if catalog.folders.contains_key(&folder.id()) {
                    return Err(blocked());
                }
            }
        }
    }
    ensure_batch(dir, stamp)?;
    remove_verified(dir, &Name::new(BATCH)?, stamp)?;
    fault(Point::JournalRemoved).map_err(io_error)?;
    lock.check()
}

pub(super) fn recover(root: &Dir, dir: &Dir, lock: &StableLock) -> Result<(), CoreError> {
    let (mut batch, mut stamp) = load_batch(dir)?.ok_or_else(blocked)?;
    replay(root, dir, lock, &mut batch, &mut stamp, |_| Ok(())).map_err(partial)
}

fn subtree(catalog: &Catalog, root: FolderId) -> Result<BTreeMap<FolderId, usize>, CoreError> {
    let mut result = BTreeMap::new();
    let mut children = BTreeMap::<FolderId, Vec<FolderId>>::new();
    for (&id, folder) in &catalog.folders {
        if let Some(parent) = folder.parent {
            children.entry(parent).or_default().push(id);
        }
    }
    let mut stack = vec![(root, 0)];
    while let Some((id, depth)) = stack.pop() {
        if !catalog.folders.contains_key(&id) {
            return Err(failure(ErrorCode::NotFound));
        }
        if id == catalog.manifest.default_folder_id {
            return Err(failure(ErrorCode::ProtectedFolder));
        }
        if result.insert(id, depth).is_some() || depth > 128 {
            return Err(blocked());
        }
        if let Some(children) = children.get(&id) {
            stack.extend(children.iter().map(|id| (*id, depth + 1)));
        }
    }
    Ok(result)
}

fn prepare(
    library: &LockedLibrary,
    action: BatchAction,
    affected: &[AffectedVersion],
    now: Timestamp,
) -> Result<Batch, CoreError> {
    let catalog = &library.catalog;
    let folders = if let BatchAction::DeleteFolder(id) = action {
        subtree(catalog, id)?
    } else {
        BTreeMap::new()
    };
    let mut expected = Vec::new();
    for (&id, note) in &catalog.notes {
        let selected = match action {
            BatchAction::TrashNote(selected) => {
                id == selected && matches!(note.location, NoteLocation::Active(_))
            }
            BatchAction::PurgeNote(selected) => {
                id == selected && note.location == NoteLocation::Trash
            }
            BatchAction::DeleteFolder(_) => note
                .location
                .folder_id()
                .is_some_and(|id| folders.contains_key(&id)),
            BatchAction::EmptyTrash => note.location == NoteLocation::Trash,
            BatchAction::Expired => note.trash.as_ref().is_some_and(|manifest| {
                now >= manifest.deleted_at
                    && manifest
                        .deleted_at
                        .checked_add_seconds(30 * 24 * 60 * 60)
                        .is_ok_and(|expiry| now >= expiry)
            }),
        };
        if selected {
            expected.push(AffectedVersion::Note {
                id,
                version: note.version.clone(),
            });
        }
    }
    if matches!(
        action,
        BatchAction::TrashNote(_) | BatchAction::PurgeNote(_)
    ) && expected.len() != 1
    {
        return Err(failure(ErrorCode::ConfirmationStale));
    }
    let mut folder_ids = folders.keys().copied().collect::<Vec<_>>();
    folder_ids.sort_by_key(|id| (std::cmp::Reverse(folders[id]), *id));
    for id in folder_ids {
        expected.push(AffectedVersion::Folder {
            id,
            version: catalog.folders[&id].version.clone(),
        });
    }
    if affected.len() != expected.len()
        || !affected.iter().zip(&expected).all(|(a, b)| match (a, b) {
            (
                AffectedVersion::Note { id: a, version: av },
                AffectedVersion::Note { id: b, version: bv },
            ) => a == b && av == bv,
            (
                AffectedVersion::Folder { id: a, version: av },
                AffectedVersion::Folder { id: b, version: bv },
            ) => a == b && av == bv,
            _ => false,
        })
    {
        return Err(failure(ErrorCode::ConfirmationStale));
    }
    let mut steps = Vec::with_capacity(expected.len());
    for item in expected {
        match item {
            AffectedVersion::Note { id, version } => {
                let record = if matches!(
                    action,
                    BatchAction::DeleteFolder(_) | BatchAction::TrashNote(_)
                ) {
                    prepare_trash(library, id, &version, now)?
                } else {
                    prepare_purge(library, id, &version)?
                };
                steps.push(Step::Note(Box::new(record)));
            }
            AffectedVersion::Folder { id, .. } => {
                let folder = &catalog.folders[&id];
                let path = folder_path(&library.root, &folder.directory)?;
                let parent = open_folder(&library.root, &path[..path.len() - 1])?;
                let manifest = required(&folder.directory, &Name::new(".folder.toml")?)?;
                if manifest.stamp != folder.stamp {
                    return Err(failure(ErrorCode::RevisionConflict));
                }
                steps.push(Step::Folder(FolderStep {
                    path,
                    parent: Evidence::directory(&parent),
                    directory: Evidence::directory(&folder.directory),
                    manifest: Evidence::file(&manifest),
                }));
            }
        }
    }
    Ok(Batch {
        op: OperationId::generate()?,
        origin: Origin::capture(&library.root)?,
        library: catalog.manifest.id,
        steps,
        cursor: 0,
        folder_phase: 0,
    })
}

pub(crate) fn execute(
    library: &mut LockedLibrary,
    action: BatchAction,
    affected: &[AffectedVersion],
    now: Timestamp,
    mut fault: impl FnMut(Point) -> io::Result<()>,
) -> Result<OperationReport, CoreError> {
    library.scan_committed()?;
    library.catalog.ensure_writable()?;
    let mut batch = prepare(library, action, affected, now)?;
    let op = batch.op;
    if batch.steps.is_empty() {
        return Ok(OperationReport {
            operation_id: op,
            state: OperationState::Complete,
            completed: Vec::new(),
            pending: Vec::new(),
            failures: Vec::new(),
        });
    }
    let dir = journal(&library.root)?;
    let mut stamp = publish(
        &dir,
        &Name::new(BATCH)?,
        &batch.bytes()?,
        WriteExpectation::NoReplace,
    )?;
    let result = fault(Point::Intent).map_err(io_error).and_then(|()| {
        replay(
            &library.root,
            &dir,
            &library.lock,
            &mut batch,
            &mut stamp,
            fault,
        )
    });
    let completed = batch.steps[..batch.cursor].iter().map(Step::item).collect();
    let pending = batch.steps[batch.cursor..]
        .iter()
        .map(Step::item)
        .collect::<Vec<_>>();
    if let Err(mut error) = result {
        error.context.operation_id = Some(op);
        // Only durable outer progress counts as completed. A failed item
        // might already have changed; pending is not a no-change promise.
        let Some(item) = pending
            .first()
            .copied()
            .or_else(|| batch.steps.last().map(Step::item))
        else {
            return Err(uncertain(error));
        };
        return Ok(OperationReport {
            operation_id: op,
            state: OperationState::RecoveryRequired,
            completed,
            pending,
            failures: vec![ItemFailure {
                item,
                error: partial(error),
            }],
        });
    }
    library.scan_committed().map_err(uncertain)?;
    Ok(OperationReport {
        operation_id: op,
        state: OperationState::Complete,
        completed,
        pending,
        failures: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{FolderName, NoteId},
        storage::{
            codec::note::NoteDocument,
            journal::{initialize_empty, open_existing},
        },
    };
    use std::{
        env, fs,
        io::{BufRead, BufReader, Write},
        os::unix::{fs::DirBuilderExt, process::ExitStatusExt},
        path::PathBuf,
        process::{Command, Stdio},
    };

    const MARKER: &[u8] = b"CORE008 synthetic batch fixture\n";

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let base =
                env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from);
            let path = base.join(format!(
                "rs-notes-batch-{}",
                OperationId::generate().unwrap()
            ));
            fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            fs::write(path.join(".fixture"), MARKER).unwrap();
            fs::DirBuilder::new()
                .mode(0o700)
                .create(path.join("library"))
                .unwrap();
            Self(path)
        }
        fn root(&self) -> Dir {
            Dir::open_root(&self.0.join("library")).unwrap()
        }
        fn prepare(&self) -> (FolderId, NoteId) {
            let root = self.root();
            let mut library = initialize_empty(&root, now(), |_| Ok(())).unwrap();
            let folder_id = FolderId::generate().unwrap();
            let id = NoteId::generate().unwrap();
            let folders = root.child(&Name::new("folders").unwrap()).unwrap();
            let folder = folders
                .create_child(&Name::new(folder_id.to_string()).unwrap())
                .unwrap();
            let manifest =
                FolderManifest::create(folder_id, FolderName::new("Batch").unwrap(), now())
                    .unwrap()
                    .bytes()
                    .unwrap();
            publish(
                &folder,
                &Name::new(".folder.toml").unwrap(),
                &manifest,
                WriteExpectation::NoReplace,
            )
            .unwrap();
            let note = NoteDocument::create(id, now(), "exact\r\n").unwrap();
            publish(
                &folder,
                &Name::new(format!("{id}.md")).unwrap(),
                note.original(),
                WriteExpectation::NoReplace,
            )
            .unwrap();
            library.scan_committed().unwrap();
            (folder_id, id)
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

    fn kill_at(point: Point, purge: bool) {
        let fixture = Fixture::new();
        let (folder, note) = fixture.prepare();
        let mut notes = vec![note];
        if purge {
            let root = fixture.root();
            let mut library = open_existing(&root).unwrap();
            let other = NoteId::generate().unwrap();
            let directory = &library.catalog.folders[&folder].directory;
            let document = NoteDocument::create(other, now(), "other note").unwrap();
            publish(
                directory,
                &Name::new(format!("{other}.md")).unwrap(),
                document.original(),
                WriteExpectation::NoReplace,
            )
            .unwrap();
            library.scan_committed().unwrap();
            notes.push(other);
            for id in &notes {
                let expected = library.catalog.notes[id].version.clone();
                super::super::trash_note(&mut library, *id, &expected, now(), |_| Ok(())).unwrap();
            }
        }
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "storage::journal::destructive::batch::tests::kill_probe",
                "--ignored",
                "--nocapture",
            ])
            .env("RS_NOTES_BATCH_CRASH_ROOT", &fixture.0)
            .env("RS_NOTES_BATCH_CRASH_FOLDER", folder.to_string())
            .env("RS_NOTES_BATCH_CRASH_NOTE", note.to_string())
            .env("RS_NOTES_BATCH_CRASH_POINT", format!("{point:?}"))
            .env(
                "RS_NOTES_BATCH_CRASH_KIND",
                if purge { "purge" } else { "folder" },
            )
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let ready = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok)
            .any(|line| line.contains("CORE008_BATCH_KILL_READY"));
        if !ready {
            let _ = child.kill();
            let _ = child.wait();
            panic!("child did not reach {point:?}");
        }
        child.kill().unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(9));
        let root = fixture.root();
        if !purge && point == Point::Child(super::super::Point::StageCreate) {
            assert!(
                matches!(open_existing(&root), Err(error) if error.code == ErrorCode::RecoveryRequired)
            );
            let catalog = Catalog::scan(&root).unwrap();
            assert_eq!(
                catalog.notes[&note].read(note).unwrap().note.body,
                "exact\r\n"
            );
            assert_eq!(catalog.notes[&note].location, NoteLocation::Active(folder));
        } else {
            let library = open_existing(&root).unwrap();
            if purge {
                assert!(library.catalog.folders.contains_key(&folder));
                assert!(
                    notes
                        .iter()
                        .all(|id| !library.catalog.notes.contains_key(id))
                );
            } else {
                assert!(!library.catalog.folders.contains_key(&folder));
                let record = &library.catalog.notes[&note];
                assert_eq!(record.location, NoteLocation::Trash);
                assert_eq!(record.read(note).unwrap().note.body, "exact\r\n");
            }
            assert!(journal(&root).unwrap().names().unwrap().is_empty());
        }
        eprintln!(
            "CORE008 {} batch SIGKILL/restart verified at {point:?}",
            if purge { "purge" } else { "folder" }
        );
    }

    #[test]
    fn folder_batch_process_kill_boundaries() {
        use super::super::Point as Child;
        for point in [
            Point::Intent,
            Point::ChildIntent,
            Point::Child(Child::StageCreate),
            Point::Child(Child::Prepared),
            Point::Child(Child::NoteMove),
            Point::Child(Child::EntryPublish),
            Point::ChildCommitted,
            Point::Child(Child::JournalRemove),
            Point::ChildRemoved,
            Point::FolderStaged,
            Point::FolderStageProgress,
            Point::FolderManifestRemoved,
            Point::FolderManifestProgress,
            Point::FolderRemoved,
            Point::FolderProgress,
            Point::JournalRemoved,
        ] {
            kill_at(point, false);
        }
    }

    #[test]
    fn purge_batch_process_kill_boundaries() {
        use super::super::Point as Child;
        for point in [
            Point::Intent,
            Point::ChildIntent,
            Point::Child(Child::EntryStage),
            Point::Child(Child::NoteRemove),
            Point::Child(Child::ManifestRemove),
            Point::ChildCommitted,
            Point::Child(Child::JournalRemove),
            Point::ChildRemoved,
            Point::JournalRemoved,
        ] {
            kill_at(point, true);
        }
    }

    #[test]
    #[ignore = "child-only crash probe invoked by parent process-kill fixture"]
    fn kill_probe() {
        let path =
            PathBuf::from(env::var_os("RS_NOTES_BATCH_CRASH_ROOT").expect("synthetic fixture"));
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("rs-notes-batch-")
        );
        assert_eq!(fs::read(path.join(".fixture")).unwrap(), MARKER);
        let root = Dir::open_root(&path.join("library")).unwrap();
        let mut library = open_existing(&root).unwrap();
        let folder: FolderId = env::var("RS_NOTES_BATCH_CRASH_FOLDER")
            .unwrap()
            .parse()
            .unwrap();
        let note: NoteId = env::var("RS_NOTES_BATCH_CRASH_NOTE")
            .unwrap()
            .parse()
            .unwrap();
        let purge = env::var("RS_NOTES_BATCH_CRASH_KIND").unwrap() == "purge";
        let (action, affected) = if purge {
            (
                BatchAction::EmptyTrash,
                library
                    .catalog
                    .notes
                    .iter()
                    .filter(|(_, record)| record.location == NoteLocation::Trash)
                    .map(|(&id, record)| AffectedVersion::Note {
                        id,
                        version: record.version.clone(),
                    })
                    .collect::<Vec<_>>(),
            )
        } else {
            (
                BatchAction::DeleteFolder(folder),
                vec![
                    AffectedVersion::Note {
                        id: note,
                        version: library.catalog.notes[&note].version.clone(),
                    },
                    AffectedVersion::Folder {
                        id: folder,
                        version: library.catalog.folders[&folder].version.clone(),
                    },
                ],
            )
        };
        let selected = env::var("RS_NOTES_BATCH_CRASH_POINT").unwrap();
        execute(&mut library, action, &affected, now(), |point| {
            if format!("{point:?}") == selected {
                println!("CORE008_BATCH_KILL_READY");
                io::stdout().flush().unwrap();
                std::thread::sleep(std::time::Duration::from_secs(30));
                panic!("parent did not kill crash probe");
            }
            Ok(())
        })
        .unwrap();
        panic!("crash point not reached");
    }
}
