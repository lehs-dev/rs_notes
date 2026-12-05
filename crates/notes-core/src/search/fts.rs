// SPDX-License-Identifier: GPL-3.0-or-later
//! SQLite FTS5 engine over committed snapshots. All SQL is fixed except
//! bound data. No library paths or filesystem handles enter this module.
//! The persistent private cache adapter is a separate CORE-006 increment.

use super::query::{compile_match, normalize};
use crate::{
    api::{
        CatalogGeneration, CoreError, Effect, ErrorCode, FolderId, IndexStatus, ListScope, NoteId,
        NoteLocation, NoteVersion, ProjectionGeneration, RecoveryHint, SearchHit, SearchQuery,
        SearchResults, Timestamp, VersionedNote,
    },
    markdown,
    ports::search::{IndexChange, SearchIndexPort},
};
use rusqlite::{Connection, Transaction, params};
use std::collections::{BTreeMap, BTreeSet};
use unicode_segmentation::UnicodeSegmentation;

const SCHEMA: &str = "
    PRAGMA temp_store = MEMORY;
    PRAGMA trusted_schema = OFF;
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
        let derived = markdown::parse(&note.body, ProjectionGeneration::default())
            .map_err(|_| unavailable())?
            .derived;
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

struct Indexed {
    connection: Connection,
    generation: CatalogGeneration,
    rows: BTreeMap<NoteId, Row>,
}

#[derive(Default)]
pub(crate) struct FtsIndex {
    index: Option<Indexed>,
}

impl SearchIndexPort for FtsIndex {
    fn rebuild(
        &mut self,
        snapshot_generation: CatalogGeneration,
        current_generation: CatalogGeneration,
        committed: &[VersionedNote],
    ) -> Result<(), CoreError> {
        if snapshot_generation != current_generation {
            return Err(unavailable());
        }
        let mut connection = Connection::open_in_memory().map_err(sql_error)?;
        connection.execute_batch(SCHEMA).map_err(sql_error)?;
        let mut seen = BTreeSet::new();
        let mut rows = BTreeMap::new();
        let transaction = connection.transaction().map_err(sql_error)?;
        for item in committed {
            if !seen.insert(item.note.id) {
                return Err(unavailable());
            }
            if let Some(row) = Row::from_note(item)? {
                row.insert(&transaction)?;
                rows.insert(row.id, row);
            }
        }
        transaction.commit().map_err(sql_error)?;
        self.index = Some(Indexed {
            connection,
            generation: snapshot_generation,
            rows,
        });
        Ok(())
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
        let transaction = index.connection.transaction().map_err(sql_error)?;
        for (id, row) in &staged {
            remove(&transaction, *id)?;
            if let Some(row) = row {
                row.insert(&transaction)?;
            }
        }
        transaction.commit().map_err(sql_error)?;
        for (id, row) in staged {
            if let Some(row) = row {
                index.rows.insert(id, row);
            } else {
                index.rows.remove(&id);
            }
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
            issues: Vec::new(),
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
    use crate::api::{NoteSnapshot, QueryGeneration, Revision};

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
        index.rebuild(g, g, &notes).unwrap();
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
        index.rebuild(first, first, &[old, other.clone()]).unwrap();
        assert!(index.rebuild(first, next, &[]).is_err());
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
}
