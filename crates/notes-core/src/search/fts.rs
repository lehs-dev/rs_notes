// SPDX-License-Identifier: GPL-3.0-or-later
//! SQLite FTS5 engine over committed snapshots. All SQL is fixed except
//! bound data. No library paths or filesystem handles enter this module.
//! Cache images are validated and published through the private cache port.

use super::query::{compile_match, normalize};
use crate::{
    api::{
        AffectedIdentity, CatalogGeneration, CoreError, Effect, ErrorCode, FolderId, IndexStatus,
        LibraryIssue, ListScope, NoteId, NoteLocation, NoteVersion, RecoveryHint, Revision,
        SearchHit, SearchQuery, SearchResults, Timestamp, VersionedNote,
    },
    markdown,
    ports::search::{
        IndexBinding, IndexCachePort, IndexChange, MAX_CACHE_IMAGE_BYTES, SearchIndexPort,
    },
};
use rusqlite::{Connection, MAIN_DB, Transaction, params};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Cursor,
};
use unicode_segmentation::UnicodeSegmentation;

const SCHEMA: &str = "
    PRAGMA temp_store = MEMORY;
    PRAGMA trusted_schema = OFF;
    CREATE TABLE index_meta (
        schema_version INTEGER NOT NULL,
        normalization TEXT NOT NULL,
        library_id TEXT NOT NULL,
        root_fingerprint BLOB NOT NULL,
        catalog_digest BLOB NOT NULL
    );
    CREATE TABLE note_index (
        rowid INTEGER PRIMARY KEY,
        note_id TEXT NOT NULL UNIQUE,
        folder_id TEXT NOT NULL,
        revision BLOB NOT NULL,
        title TEXT,
        preview TEXT NOT NULL,
        plain_body TEXT NOT NULL,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        pinned INTEGER NOT NULL
    );
    CREATE VIRTUAL TABLE note_fts USING fts5(
        title, body, tokenize = 'unicode61 remove_diacritics 2'
    );
";

fn unavailable() -> CoreError {
    CoreError {
        code: ErrorCode::IndexUnavailable,
        effect: Effect::NoChange,
        context: Default::default(),
        recovery: RecoveryHint::RebuildIndex,
    }
}

fn sql_error(_: rusqlite::Error) -> CoreError {
    // SQLite errors may include query data. Never retain them in diagnostics.
    unavailable()
}

struct Row {
    id: NoteId,
    folder: FolderId,
    version: NoteVersion,
    created: Timestamp,
    updated: Timestamp,
    pinned: bool,
    title: Option<String>,
    preview: String,
    plain: String,
    summary_unavailable: bool,
}

impl Row {
    fn from_note(item: &VersionedNote) -> Result<Option<Self>, CoreError> {
        let note = &item.note;
        if note.validate().is_err()
            || item.version.revision() != note.revision
            || item.version.location() != note.location
        {
            return Err(unavailable());
        }
        let NoteLocation::Active(folder) = note.location else {
            return Ok(None);
        };
        let derived = markdown::derive_text(&note.body).map_err(|_| unavailable())?;
        let summary_unavailable = derived.is_none();
        // A metadata-only row keeps identity/revision tracking complete.
        // Never index raw Source as a guessed rendered fallback; queries
        // report every omitted note through their scoped issues list.
        let derived = derived.unwrap_or_default();
        Ok(Some(Self {
            id: note.id,
            folder,
            version: item.version.clone(),
            created: note.created_at,
            updated: note.updated_at,
            pinned: note.pinned,
            title: derived.title,
            preview: derived.preview,
            plain: derived.visible_text,
            summary_unavailable,
        }))
    }

    fn insert(&self, transaction: &Transaction<'_>) -> Result<(), CoreError> {
        transaction
            .execute(
                "INSERT INTO note_index
                 (note_id, folder_id, revision, title, preview, plain_body,
                  created_at, updated_at, pinned)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    self.id.to_string(),
                    self.folder.to_string(),
                    self.version.revision().as_bytes().as_slice(),
                    self.title.as_deref(),
                    &self.preview,
                    &self.plain,
                    self.created.to_rfc3339(),
                    self.updated.to_rfc3339(),
                    self.pinned,
                ],
            )
            .map_err(sql_error)?;
        transaction
            .execute(
                "INSERT INTO note_fts (rowid, title, body) VALUES (?1, ?2, ?3)",
                params![
                    transaction.last_insert_rowid(),
                    normalize(self.title.as_deref().unwrap_or_default()),
                    normalize(&self.plain),
                ],
            )
            .map_err(sql_error)?;
        Ok(())
    }
}

fn remove(transaction: &Transaction<'_>, id: NoteId) -> Result<(), CoreError> {
    let id = id.to_string();
    transaction
        .execute(
            "DELETE FROM note_fts WHERE rowid IN
             (SELECT rowid FROM note_index WHERE note_id = ?1)",
            [&id],
        )
        .map_err(sql_error)?;
    transaction
        .execute("DELETE FROM note_index WHERE note_id = ?1", [&id])
        .map_err(sql_error)?;
    Ok(())
}

const SCHEMA_VERSION: i64 = 1;
const NORMALIZATION: &str = "comrak-1.3.0/casefold-nfd-d-v1";

fn collect_rows(committed: &[VersionedNote]) -> Result<BTreeMap<NoteId, Row>, CoreError> {
    let mut seen = BTreeSet::new();
    let mut rows = BTreeMap::new();
    for item in committed {
        if !seen.insert(item.note.id) {
            return Err(unavailable());
        }
        if let Some(row) = Row::from_note(item)? {
            rows.insert(row.id, row);
        }
    }
    Ok(rows)
}

fn keys(rows: &BTreeMap<NoteId, Row>) -> BTreeMap<NoteId, (FolderId, Revision)> {
    rows.iter()
        .map(|(&id, row)| (id, (row.folder, row.version.revision())))
        .collect()
}

fn digest(keys: &BTreeMap<NoteId, (FolderId, Revision)>) -> Revision {
    let mut bytes = b"rs-notes:index:v1\0".to_vec();
    for (id, (folder, revision)) in keys {
        bytes.extend_from_slice(id.as_bytes());
        bytes.extend_from_slice(folder.as_bytes());
        bytes.extend_from_slice(revision.as_bytes());
    }
    Revision::of_bytes(&bytes)
}

fn write_meta(
    transaction: &Transaction<'_>,
    binding: IndexBinding,
    digest: Revision,
) -> Result<(), CoreError> {
    transaction
        .execute("DELETE FROM index_meta", [])
        .map_err(sql_error)?;
    transaction
        .execute(
            "INSERT INTO index_meta VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                SCHEMA_VERSION,
                NORMALIZATION,
                binding.library.to_string(),
                binding.root_fingerprint.as_bytes().as_slice(),
                digest.as_bytes().as_slice(),
            ],
        )
        .map_err(sql_error)?;
    Ok(())
}

fn persist(
    cache: Option<&dyn IndexCachePort>,
    binding: IndexBinding,
    connection: &mut Connection,
) -> Result<(), CoreError> {
    if let Some(cache) = cache {
        let data = connection.serialize(MAIN_DB).map_err(sql_error)?;
        if data.len() > MAX_CACHE_IMAGE_BYTES {
            return Err(unavailable());
        }
        cache
            .publish(binding.library, &data)
            .map_err(|_| unavailable())?;
    }
    Ok(())
}

/// Restore only a matching, structurally checked image. Current committed
/// snapshots supply all versions; persisted values cannot mint write tokens.
fn restore(
    image: Vec<u8>,
    binding: IndexBinding,
    rows: &BTreeMap<NoteId, Row>,
) -> Result<Connection, CoreError> {
    if image.len() > MAX_CACHE_IMAGE_BYTES || !image.starts_with(b"SQLite format 3\0") {
        return Err(unavailable());
    }
    let len = image.len();
    let mut db = Connection::open_in_memory().map_err(sql_error)?;
    db.deserialize_read_exact(MAIN_DB, Cursor::new(image), len, false)
        .map_err(sql_error)?;
    db.execute_batch("PRAGMA temp_store = MEMORY; PRAGMA trusted_schema = OFF;")
        .map_err(sql_error)?;
    let check: String = db
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(sql_error)?;
    if check != "ok" {
        return Err(unavailable());
    }
    let meta_count: i64 = db
        .query_row("SELECT COUNT(*) FROM index_meta", [], |row| row.get(0))
        .map_err(sql_error)?;
    let valid: bool = db
        .query_row(
            "SELECT schema_version = ?1 AND normalization = ?2 AND library_id = ?3
                AND root_fingerprint = ?4 AND catalog_digest = ?5 FROM index_meta",
            params![
                SCHEMA_VERSION,
                NORMALIZATION,
                binding.library.to_string(),
                binding.root_fingerprint.as_bytes().as_slice(),
                digest(&keys(rows)).as_bytes().as_slice(),
            ],
            |row| row.get(0),
        )
        .map_err(sql_error)?;
    if meta_count != 1 || !valid {
        return Err(unavailable());
    }
    let count: i64 = db
        .query_row("SELECT COUNT(*) FROM note_index", [], |row| row.get(0))
        .map_err(sql_error)?;
    let fts_count: i64 = db
        .query_row("SELECT COUNT(*) FROM note_fts", [], |row| row.get(0))
        .map_err(sql_error)?;
    if usize::try_from(count).ok() != Some(rows.len()) || count != fts_count {
        return Err(unavailable());
    }
    {
        let mut check = db
            .prepare(
                "SELECT n.folder_id, n.revision, n.title, n.preview, n.plain_body,
                    f.title, f.body
             FROM note_index n JOIN note_fts f ON n.rowid = f.rowid
             WHERE n.note_id = ?1",
            )
            .map_err(sql_error)?;
        for expected in rows.values() {
            let observed = check
                .query_row([expected.id.to_string()], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Vec<u8>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                    ))
                })
                .map_err(sql_error)?;
            if observed.0 != expected.folder.to_string()
                || observed.1.as_slice() != expected.version.revision().as_bytes()
                || observed.2 != expected.title
                || observed.3 != expected.preview
                || observed.4 != expected.plain
                || observed.5 != normalize(expected.title.as_deref().unwrap_or_default())
                || observed.6 != normalize(&expected.plain)
            {
                return Err(unavailable());
            }
        }
    }
    db.execute(
        "INSERT INTO note_fts(note_fts) VALUES ('integrity-check')",
        [],
    )
    .map_err(sql_error)?;
    Ok(db)
}

struct Indexed {
    connection: Connection,
    binding: IndexBinding,
    generation: CatalogGeneration,
    rows: BTreeMap<NoteId, Row>,
}

#[derive(Default)]
pub(crate) struct FtsIndex {
    index: Option<Indexed>,
    cache: Option<Box<dyn IndexCachePort>>,
}

impl FtsIndex {
    pub(crate) fn with_cache(cache: Box<dyn IndexCachePort>) -> Self {
        Self {
            index: None,
            cache: Some(cache),
        }
    }

    fn rebuild_rows(
        &mut self,
        binding: IndexBinding,
        generation: CatalogGeneration,
        rows: BTreeMap<NoteId, Row>,
    ) -> Result<(), CoreError> {
        let mut connection = Connection::open_in_memory().map_err(sql_error)?;
        connection.execute_batch(SCHEMA).map_err(sql_error)?;
        let transaction = connection.transaction().map_err(sql_error)?;
        for row in rows.values() {
            row.insert(&transaction)?;
        }
        write_meta(&transaction, binding, digest(&keys(&rows)))?;
        transaction.commit().map_err(sql_error)?;
        persist(self.cache.as_deref(), binding, &mut connection)?;
        self.index = Some(Indexed {
            connection,
            binding,
            generation,
            rows,
        });
        Ok(())
    }
}

impl SearchIndexPort for FtsIndex {
    fn activate(
        &mut self,
        binding: IndexBinding,
        generation: CatalogGeneration,
        committed: &[VersionedNote],
    ) -> Result<(), CoreError> {
        // A new library may reuse a generation value; never retain an old
        // library's hits if cache activation for the new one fails.
        self.index = None;
        let rows = collect_rows(committed)?;
        if let Some(cache) = self.cache.as_deref()
            && let Some(image) = cache.load(binding.library).map_err(|_| unavailable())?
            && let Ok(connection) = restore(image, binding, &rows)
        {
            self.index = Some(Indexed {
                connection,
                binding,
                generation,
                rows,
            });
            return Ok(());
        }
        self.rebuild_rows(binding, generation, rows)
    }

    fn rebuild(
        &mut self,
        binding: IndexBinding,
        snapshot_generation: CatalogGeneration,
        current_generation: CatalogGeneration,
        committed: &[VersionedNote],
    ) -> Result<(), CoreError> {
        if snapshot_generation != current_generation {
            return Err(unavailable());
        }
        self.rebuild_rows(binding, snapshot_generation, collect_rows(committed)?)
    }

    fn apply(
        &mut self,
        previous: CatalogGeneration,
        committed_generation: CatalogGeneration,
        changes: &[IndexChange<'_>],
    ) -> Result<(), CoreError> {
        let index = self.index.as_mut().ok_or_else(unavailable)?;
        if index.generation != previous || committed_generation <= previous {
            return Err(unavailable());
        }
        let mut staged = BTreeMap::new();
        for change in changes {
            let (id, row) = match change {
                IndexChange::Upsert(note) => (note.note.id, Row::from_note(note)?),
                IndexChange::Remove(id) => (*id, None),
            };
            if staged.insert(id, row).is_some() {
                return Err(unavailable());
            }
        }
        let mut projected = keys(&index.rows);
        for (id, row) in &staged {
            if let Some(row) = row {
                projected.insert(*id, (row.folder, row.version.revision()));
            } else {
                projected.remove(id);
            }
        }
        let transaction = index.connection.transaction().map_err(sql_error)?;
        for (id, row) in &staged {
            remove(&transaction, *id)?;
            if let Some(row) = row {
                row.insert(&transaction)?;
            }
        }
        write_meta(&transaction, index.binding, digest(&projected))?;
        transaction.commit().map_err(sql_error)?;
        for (id, row) in staged {
            if let Some(row) = row {
                index.rows.insert(id, row);
            } else {
                index.rows.remove(&id);
            }
        }
        if let Err(error) = persist(self.cache.as_deref(), index.binding, &mut index.connection) {
            self.index = None;
            return Err(error);
        }
        index.generation = committed_generation;
        Ok(())
    }

    fn status(&self, current: CatalogGeneration) -> IndexStatus {
        match &self.index {
            Some(index) if index.generation == current => IndexStatus::Ready,
            Some(_) => IndexStatus::Stale,
            None => IndexStatus::Unavailable,
        }
    }

    fn query(
        &self,
        current: CatalogGeneration,
        query: &SearchQuery,
    ) -> Result<SearchResults, CoreError> {
        let index = self.index.as_ref().ok_or_else(unavailable)?;
        if index.generation != current {
            return Err(unavailable());
        }
        let mut results = SearchResults {
            generation: query.generation,
            catalog_generation: current,
            index_status: IndexStatus::Ready,
            hits: Vec::new(),
            issues: index
                .rows
                .values()
                .filter(|row| {
                    row.summary_unavailable
                        && !matches!(query.scope, ListScope::Folder(id) if id != row.folder)
                })
                .map(|row| LibraryIssue {
                    code: ErrorCode::UnsupportedEdit,
                    context: crate::api::ErrorContext {
                        affected: vec![AffectedIdentity::Note(row.id)],
                        ..Default::default()
                    },
                })
                .collect(),
        };
        let Some(expression) = compile_match(&query.text)? else {
            return Ok(results);
        };
        let title_expression = format!("title : ({expression})");
        let folder = match query.scope {
            ListScope::AllActive => None,
            ListScope::Folder(id) => Some(id.to_string()),
        };
        let mut statement = index
            .connection
            .prepare(
                "SELECT n.note_id, bm25(note_fts),
                        n.rowid IN (SELECT rowid FROM note_fts WHERE note_fts MATCH ?2)
                 FROM note_fts JOIN note_index n ON n.rowid = note_fts.rowid
                 WHERE note_fts MATCH ?1 AND (?3 IS NULL OR n.folder_id = ?3)",
            )
            .map_err(sql_error)?;
        let found = statement
            .query_map(params![expression, title_expression, folder], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, f64>(1)?,
                    row.get::<_, bool>(2)?,
                ))
            })
            .map_err(sql_error)?;
        let mut ranked = Vec::new();
        for record in found {
            let (id, score, title_match) = record.map_err(sql_error)?;
            let id: NoteId = id.parse().map_err(|_| unavailable())?;
            let row = index.rows.get(&id).ok_or_else(unavailable)?;
            if !score.is_finite() {
                return Err(unavailable());
            }
            ranked.push((title_match, score, row));
        }
        ranked.sort_by(|(title_a, score_a, a), (title_b, score_b, b)| {
            title_b
                .cmp(title_a)
                .then_with(|| score_a.total_cmp(score_b))
                .then_with(|| b.updated.cmp(&a.updated))
                .then_with(|| a.id.cmp(&b.id))
        });
        for (rank, (_, _, row)) in ranked.into_iter().enumerate() {
            results.hits.push(SearchHit {
                note_id: row.id,
                title: row.title.clone(),
                snippet: row.plain.graphemes(true).take(240).collect(),
                highlight_ranges: Vec::new(),
                version: row.version.clone(),
                rank: u64::try_from(rank).map_err(|_| unavailable())?,
            });
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{NoteSnapshot, OperationId, QueryGeneration, Revision};

    fn binding() -> IndexBinding {
        IndexBinding {
            library: "00000000-0000-4000-8000-000000000010".parse().unwrap(),
            root_fingerprint: Revision::of_bytes(b"fixture-root-a"),
        }
    }

    fn folder() -> FolderId {
        "00000000-0000-4000-8000-000000000001".parse().unwrap()
    }

    fn note(id: u8, location: NoteLocation, body: &str) -> VersionedNote {
        let id: NoteId = format!("00000000-0000-4000-8000-{id:012x}")
            .parse()
            .unwrap();
        let revision = Revision::of_bytes(body.as_bytes());
        let timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
        VersionedNote {
            note: NoteSnapshot {
                id,
                folder_id: location.folder_id(),
                created_at: timestamp,
                updated_at: timestamp,
                pinned: false,
                tags: Vec::new(),
                body: body.to_owned(),
                revision,
                location,
            },
            version: NoteVersion::from_verified_parts(revision, location, [id.as_bytes()[15]; 32]),
        }
    }

    fn query(text: &str) -> SearchQuery {
        SearchQuery {
            text: text.to_owned(),
            scope: ListScope::Folder(folder()),
            generation: QueryGeneration::new(4),
        }
    }

    #[test]
    fn actual_fts_prefix_phrase_title_rank_and_no_trash() {
        let g = CatalogGeneration::new(1);
        let active = NoteLocation::Active(folder());
        let notes = [
            note(1, active, "# Other\n\nĐiện thoại"),
            note(2, active, "# Điện thoại"),
            note(3, NoteLocation::Trash, "# Điện thoại"),
            note(4, active, "# Điện thoại mới"),
            note(5, active, "[label](https://example.org/dien)"),
        ];
        let mut index = FtsIndex::default();
        index.rebuild(binding(), g, g, &notes).unwrap();
        let hits = index.query(g, &query("dien tho")).unwrap().hits;
        assert_eq!(hits.len(), 3);
        assert_eq!(hits.last().unwrap().note_id, notes[0].note.id);
        assert_eq!(
            index.query(g, &query("\"dien tho\"")).unwrap().hits.len(),
            0
        );
        assert_eq!(
            index.query(g, &query("\"dien thoai\"")).unwrap().hits.len(),
            3
        );
        assert!(
            index
                .query(g, &query("title:foo OR NEAR(*)"))
                .unwrap()
                .hits
                .is_empty()
        );
    }

    #[test]
    fn transaction_update_remove_and_generation_checks() {
        let first = CatalogGeneration::new(1);
        let next = CatalogGeneration::new(2);
        let active = NoteLocation::Active(folder());
        let old = note(1, active, "old");
        let new = note(1, active, "new");
        let other = note(2, active, "old");
        let mut index = FtsIndex::default();
        assert_eq!(index.status(first), IndexStatus::Unavailable);
        index
            .rebuild(binding(), first, first, &[old, other.clone()])
            .unwrap();
        assert!(index.rebuild(binding(), first, next, &[]).is_err());
        assert_eq!(index.status(next), IndexStatus::Stale);
        assert!(index.query(next, &query("old")).is_err());
        index
            .apply(
                first,
                next,
                &[
                    IndexChange::Upsert(&new),
                    IndexChange::Remove(other.note.id),
                ],
            )
            .unwrap();
        assert_eq!(index.status(next), IndexStatus::Ready);
        assert!(index.query(next, &query("old")).unwrap().hits.is_empty());
        let hits = index.query(next, &query("new")).unwrap().hits;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].version, new.version);
    }

    #[test]
    fn source_only_rows_report_scoped_issues_and_recover_after_edit() {
        let first = CatalogGeneration::new(1);
        let next = CatalogGeneration::new(2);
        let active = NoteLocation::Active(folder());
        let other_folder = "00000000-0000-4000-8000-000000000002".parse().unwrap();
        let deep = format!("{}notindexed", "> ".repeat(130));
        let notes = [
            note(1, active, "# Findable"),
            note(2, NoteLocation::Active(other_folder), &deep),
        ];
        let mut index = FtsIndex::default();
        index.activate(binding(), first, &notes).unwrap();
        let scoped = index.query(first, &query("findable")).unwrap();
        assert_eq!(scoped.hits.len(), 1);
        assert!(scoped.issues.is_empty());
        let all = SearchQuery {
            scope: ListScope::AllActive,
            ..query("findable")
        };
        let results = index.query(first, &all).unwrap();
        assert_eq!(results.hits.len(), 1);
        assert_eq!(results.issues.len(), 1);
        assert_eq!(results.issues[0].code, ErrorCode::UnsupportedEdit);
        assert_eq!(
            results.issues[0].context.affected,
            vec![AffectedIdentity::Note(notes[1].note.id)]
        );
        let hidden = SearchQuery {
            text: "notindexed".into(),
            ..all.clone()
        };
        assert!(index.query(first, &hidden).unwrap().hits.is_empty());
        let updated = note(2, NoteLocation::Active(other_folder), "# Findable again");
        index
            .apply(first, next, &[IndexChange::Upsert(&updated)])
            .unwrap();
        let results = index.query(next, &all).unwrap();
        assert!(results.issues.is_empty());
        assert_eq!(results.hits.len(), 2);
        // Invalid input is still an index failure, never a skipped note.
        let invalid = note(3, active, "invalid\0body");
        assert!(index.activate(binding(), next, &[invalid]).is_err());
    }

    #[test]
    fn persisted_image_reopens_and_corruption_deletion_or_copy_rebuilds() {
        use crate::storage::{index_cache::FsIndexCache, paths::Dir};
        use std::{env, fs, os::unix::fs::PermissionsExt, path::PathBuf};

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let parent = env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from);
        let fixture =
            Fixture(parent.join(format!("rs-notes-fts-{}", OperationId::generate().unwrap())));
        fs::create_dir(&fixture.0).unwrap();
        fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o700)).unwrap();
        let cache_path = fixture.0.join("cache");
        fs::create_dir(&cache_path).unwrap();
        fs::set_permissions(&cache_path, fs::Permissions::from_mode(0o700)).unwrap();
        let source = fixture.0.join("authoritative.md");
        fs::write(&source, "# Điện thoại").unwrap();
        let notes = [note(1, NoteLocation::Active(folder()), "# Điện thoại")];
        let g = CatalogGeneration::new(1);
        let mut index = FtsIndex::with_cache(Box::new(
            FsIndexCache::new(Dir::open_root(&cache_path).unwrap(), &cache_path).unwrap(),
        ));
        let b = binding();
        index.activate(b, g, &notes).unwrap();
        let path = cache_path.join(b.library.to_string()).join("index.sqlite3");
        let valid = fs::read(&path).unwrap();
        assert!(valid.starts_with(b"SQLite format 3\0"));
        let restored = restore(valid.clone(), b, &collect_rows(&notes).unwrap()).unwrap();
        drop(restored);
        index.activate(b, g, &notes).unwrap();
        assert_eq!(index.query(g, &query("dien")).unwrap().hits.len(), 1);
        fs::write(&path, b"corrupt").unwrap();
        index.activate(b, g, &notes).unwrap();
        assert_eq!(index.query(g, &query("dien")).unwrap().hits.len(), 1);
        fs::remove_file(&path).unwrap();
        index.activate(b, g, &notes).unwrap();
        let copied = IndexBinding {
            root_fingerprint: Revision::of_bytes(b"fixture-root-b"),
            ..b
        };
        assert!(
            restore(
                fs::read(&path).unwrap(),
                copied,
                &collect_rows(&notes).unwrap()
            )
            .is_err()
        );
        index.activate(copied, g, &notes).unwrap();
        assert!(
            restore(
                fs::read(&path).unwrap(),
                copied,
                &collect_rows(&notes).unwrap()
            )
            .is_ok()
        );
        assert_eq!(fs::read(&source).unwrap(), "# Điện thoại".as_bytes());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
