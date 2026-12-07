// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure collection/query identity. A completed read cannot choose the view.

use notes_core::api::*;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Collection {
    #[default]
    All,
    Folder(FolderId),
    Trash,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ViewTicket {
    generation: QueryGeneration,
    collection: Collection,
    query: String,
    sort: SortSpec,
}

pub(crate) struct Collections {
    pub(crate) collection: Collection,
    pub(crate) sort: SortSpec,
    query: String,
    generation: QueryGeneration,
    edited: Option<Instant>,
}

impl Default for Collections {
    fn default() -> Self {
        Self {
            collection: Collection::All,
            sort: SortSpec {
                field: SortField::UpdatedAt,
                direction: SortDirection::Desc,
            },
            query: String::new(),
            generation: QueryGeneration::default(),
            edited: None,
        }
    }
}

impl Collections {
    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(crate) fn change_query(&mut self, value: &str, now: Instant) -> Result<bool, ErrorCode> {
        let value = value.trim();
        if value == self.query {
            return Ok(false);
        }
        self.invalidate()?;
        self.query = value.to_owned();
        self.edited = (!value.is_empty()).then_some(now);
        Ok(true)
    }

    pub(crate) fn select(&mut self, collection: Collection) -> Result<(), ErrorCode> {
        self.invalidate()?;
        self.collection = collection;
        self.query.clear();
        self.edited = None;
        Ok(())
    }

    pub(crate) fn set_sort(&mut self, sort: SortSpec) -> Result<(), ErrorCode> {
        self.invalidate()?;
        self.sort = sort;
        Ok(())
    }

    pub(crate) fn invalidate(&mut self) -> Result<(), ErrorCode> {
        self.generation = self
            .generation
            .checked_next()
            .map_err(|_| ErrorCode::InternalInvariant)?;
        Ok(())
    }

    pub(crate) fn ticket(&self) -> ViewTicket {
        ViewTicket {
            generation: self.generation,
            collection: self.collection,
            query: self.query.clone(),
            sort: self.sort,
        }
    }

    pub(crate) fn accepts(&self, ticket: &ViewTicket) -> bool {
        *ticket == self.ticket()
    }

    pub(crate) fn due(&self, now: Instant) -> bool {
        self.edited
            .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_millis(200))
    }

    pub(crate) fn command(&self) -> Command {
        if !self.query.is_empty() {
            Command::Search(SearchQuery {
                text: self.query.clone(),
                scope: ListScope::AllActive,
                generation: self.generation,
            })
        } else if self.collection == Collection::Trash {
            Command::ListTrash
        } else {
            Command::ListNotes {
                scope: match self.collection {
                    Collection::Folder(id) => ListScope::Folder(id),
                    _ => ListScope::AllActive,
                },
                sort: self.sort,
            }
        }
    }

    pub(crate) fn accepts_search(&self, ticket: &ViewTicket, generation: QueryGeneration) -> bool {
        self.accepts(ticket) && generation == self.generation && !self.query.is_empty()
    }
}

/// Folder choices use IDs. A renamed folder is not a different destination.
pub(crate) fn folder_path(folders: &[FolderInfo], id: FolderId) -> String {
    let mut parts = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut next = Some(id);
    while let Some(id) = next {
        if !seen.insert(id) {
            break;
        }
        let Some(folder) = folders.iter().find(|folder| folder.id == id) else {
            break;
        };
        parts.push(folder.name.as_str());
        next = folder.parent_id;
    }
    parts.reverse();
    parts.join(" / ")
}

pub(crate) fn valid_parent(folders: &[FolderInfo], moved: FolderId, parent: FolderId) -> bool {
    let mut seen = std::collections::HashSet::new();
    let mut next = Some(parent);
    while let Some(id) = next {
        if id == moved || !seen.insert(id) {
            return false;
        }
        let Some(folder) = folders.iter().find(|folder| folder.id == id) else {
            return false;
        };
        next = folder.parent_id;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_clearing_and_repeating_query_never_revives_old_results() {
        let now = Instant::now();
        let mut view = Collections::default();
        view.change_query("  đầu  ", now).unwrap();
        let first = view.ticket();
        assert!(!view.due(now + Duration::from_millis(199)));
        assert!(view.due(now + Duration::from_millis(200)));
        view.change_query("cuối", now).unwrap();
        assert!(!view.accepts(&first));
        view.change_query("", now).unwrap();
        assert!(view.due(now));
        view.change_query("đầu", now).unwrap();
        assert!(!view.accepts(&first));
        assert!(!view.accepts_search(&view.ticket(), first.generation));
    }

    #[test]
    fn search_is_all_active_and_clear_restores_folder_or_trash() {
        let mut view = Collections::default();
        let folder = FolderId::generate().unwrap();
        view.select(Collection::Folder(folder)).unwrap();
        let before = view.ticket();
        view.change_query("query", Instant::now()).unwrap();
        assert!(matches!(
            view.command(),
            Command::Search(SearchQuery {
                scope: ListScope::AllActive,
                ..
            })
        ));
        view.change_query("", Instant::now()).unwrap();
        assert!(
            matches!(view.command(), Command::ListNotes { scope: ListScope::Folder(id), .. } if id == folder)
        );
        assert!(!view.accepts(&before));
        view.select(Collection::Trash).unwrap();
        assert!(matches!(view.command(), Command::ListTrash));
    }

    #[test]
    fn sorting_switching_library_and_collection_invalidate_in_flight_reads() {
        let mut view = Collections::default();
        let old = view.ticket();
        view.set_sort(SortSpec {
            field: SortField::Title,
            direction: SortDirection::Asc,
        })
        .unwrap();
        assert!(!view.accepts(&old));
        let old = view.ticket();
        view.invalidate().unwrap();
        assert!(!view.accepts(&old));
        let old = view.ticket();
        view.select(Collection::Trash).unwrap();
        assert!(!view.accepts(&old));
    }

    #[test]
    fn exhausted_query_identity_fails_without_reusing_previous_ticket() {
        let mut view = Collections {
            generation: QueryGeneration::new(u64::MAX),
            ..Default::default()
        };
        let before = view.ticket();
        assert_eq!(
            view.change_query("new", Instant::now()),
            Err(ErrorCode::InternalInvariant)
        );
        assert_eq!(view.ticket(), before);
        assert_eq!(view.query(), "");
    }
}
