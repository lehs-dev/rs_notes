// SPDX-License-Identifier: GPL-3.0-or-later
//! Literal search over immutable committed snapshots, never filesystem paths.

use super::query::{checked_text, normalize};
use crate::{
    api::{
        AffectedIdentity, CatalogGeneration, CoreError, Effect, ErrorCode, IndexStatus,
        LibraryIssue, ListScope, NoteLocation, RecoveryHint, SearchHit, SearchQuery, SearchResults,
        VersionedNote,
    },
    markdown,
};
use std::collections::BTreeSet;
use unicode_segmentation::UnicodeSegmentation;

fn unavailable() -> CoreError {
    CoreError {
        code: ErrorCode::IndexUnavailable,
        effect: Effect::NoChange,
        context: Default::default(),
        recovery: RecoveryHint::RebuildIndex,
    }
}

/// A scan has no persistent cache. Source-only parser limitations are
/// reported as affected-note issues alongside usable matches; invalid
/// source/identity still fails explicitly. The coordinator owns freshness.
pub(crate) fn literal_search(
    notes: &[VersionedNote],
    generation: CatalogGeneration,
    query: &SearchQuery,
) -> Result<SearchResults, CoreError> {
    let needle = checked_text(&query.text)?;
    let mut results = SearchResults {
        generation: query.generation,
        catalog_generation: generation,
        index_status: IndexStatus::Ready,
        hits: Vec::new(),
        issues: Vec::new(),
    };
    if needle.is_empty() {
        return Ok(results);
    }

    let mut seen = BTreeSet::new();
    let mut matches = Vec::new();
    for item in notes {
        let note = &item.note;
        if !seen.insert(note.id) {
            return Err(unavailable());
        }
        let NoteLocation::Active(folder) = note.location else {
            continue;
        };
        if matches!(query.scope, ListScope::Folder(id) if id != folder) {
            continue;
        }
        let Some(derived) = markdown::derive_text(&note.body).map_err(|_| unavailable())? else {
            results.issues.push(LibraryIssue {
                code: ErrorCode::UnsupportedEdit,
                context: crate::api::ErrorContext {
                    affected: vec![AffectedIdentity::Note(note.id)],
                    ..Default::default()
                },
            });
            continue;
        };
        let title_match = derived
            .title
            .as_ref()
            .is_some_and(|title| normalize(title).contains(&needle));
        if title_match || normalize(&derived.visible_text).contains(&needle) {
            // Safe plain display snippet; no guessed normalized byte offsets.
            let snippet = derived.visible_text.graphemes(true).take(240).collect();
            matches.push((
                !title_match,
                std::cmp::Reverse(note.updated_at),
                note.id,
                SearchHit {
                    note_id: note.id,
                    title: derived.title,
                    snippet,
                    highlight_ranges: Vec::new(),
                    version: item.version.clone(),
                    rank: 0,
                },
            ));
        }
    }
    matches.sort_by_key(|(title, updated, id, _)| (*title, *updated, *id));
    for (index, (_, _, _, mut hit)) in matches.into_iter().enumerate() {
        hit.rank = u64::try_from(index).map_err(|_| unavailable())?;
        results.hits.push(hit);
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{FolderId, NoteId, NoteSnapshot, NoteVersion, QueryGeneration, Revision};

    fn note(id: u8, location: NoteLocation, body: &str) -> VersionedNote {
        let id: NoteId = format!("00000000-0000-4000-8000-{id:012x}")
            .parse()
            .unwrap();
        let revision = Revision::of_bytes(body.as_bytes());
        let time = "2026-01-01T00:00:00Z".parse().unwrap();
        VersionedNote {
            note: NoteSnapshot {
                id,
                folder_id: location.folder_id(),
                created_at: time,
                updated_at: time,
                pinned: false,
                tags: Vec::new(),
                body: body.to_owned(),
                revision,
                location,
            },
            version: NoteVersion::from_verified_parts(revision, location, [id.as_bytes()[15]; 32]),
        }
    }

    fn folder() -> FolderId {
        "00000000-0000-4000-8000-000000000001".parse().unwrap()
    }

    #[test]
    fn title_first_trash_excluded_and_link_destination_not_searchable() {
        let active = NoteLocation::Active(folder());
        let notes = [
            note(1, active, "# Other\n\nĐiện thoại"),
            note(2, active, "# Điện thoại"),
            note(3, NoteLocation::Trash, "# Điện thoại"),
            note(4, active, "[label](https://example.org/dien)"),
        ];
        let query = SearchQuery {
            text: "dien".to_owned(),
            scope: ListScope::AllActive,
            generation: QueryGeneration::new(7),
        };
        let result = literal_search(&notes, CatalogGeneration::new(9), &query).unwrap();
        assert_eq!(result.hits.len(), 2);
        assert_eq!(result.hits[0].note_id, notes[1].note.id);
        assert_eq!(result.hits[1].note_id, notes[0].note.id);
        assert_eq!(result.catalog_generation.get(), 9);
        assert_eq!(result.generation.get(), 7);
        assert!(
            result
                .hits
                .iter()
                .all(|hit| hit.highlight_ranges.is_empty())
        );
    }

    #[test]
    fn scope_and_duplicate_identity_are_checked() {
        let active = NoteLocation::Active(folder());
        let notes = [note(1, active, "hello"), note(1, active, "hello")];
        let query = SearchQuery {
            text: "hello".to_owned(),
            scope: ListScope::Folder(folder()),
            generation: QueryGeneration::default(),
        };
        assert!(literal_search(&notes, CatalogGeneration::default(), &query).is_err());
        let other = "00000000-0000-4000-8000-000000000002".parse().unwrap();
        let query = SearchQuery {
            scope: ListScope::Folder(other),
            ..query
        };
        assert!(
            literal_search(&notes[..1], CatalogGeneration::default(), &query)
                .unwrap()
                .hits
                .is_empty()
        );
    }

    #[test]
    fn source_only_document_reports_issue_without_hiding_valid_matches() {
        let active = NoteLocation::Active(folder());
        let deep = format!("{}hiddenneedle", "> ".repeat(130));
        let notes = [note(1, active, "# Findable"), note(2, active, &deep)];
        let query = SearchQuery {
            text: "findable".into(),
            scope: ListScope::AllActive,
            generation: QueryGeneration::default(),
        };
        let result = literal_search(&notes, CatalogGeneration::default(), &query).unwrap();
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].note_id, notes[0].note.id);
        assert_eq!(result.issues.len(), 1);
        assert_eq!(result.issues[0].code, ErrorCode::UnsupportedEdit);
        assert_eq!(
            result.issues[0].context.affected,
            vec![AffectedIdentity::Note(notes[1].note.id)]
        );
        let invalid = [note(3, active, "invalid\0body")];
        assert!(literal_search(&invalid, CatalogGeneration::default(), &query).is_err());
    }
}
