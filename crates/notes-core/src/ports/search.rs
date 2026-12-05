// SPDX-License-Identifier: GPL-3.0-or-later
//! Worker-only boundary for the derived search index.

use crate::api::{
    CatalogGeneration, CoreError, IndexStatus, NoteId, SearchQuery, SearchResults, VersionedNote,
};

pub(crate) enum IndexChange<'a> {
    Upsert(&'a VersionedNote),
    Remove(NoteId),
}

pub(crate) trait SearchIndexPort {
    /// Build privately and publish only if the coordinator's generation matches.
    fn rebuild(
        &mut self,
        snapshot_generation: CatalogGeneration,
        current_generation: CatalogGeneration,
        committed: &[VersionedNote],
    ) -> Result<(), CoreError>;

    /// The source mutation is already durable; index failure is not a rollback.
    fn apply(
        &mut self,
        previous: CatalogGeneration,
        committed_generation: CatalogGeneration,
        changes: &[IndexChange<'_>],
    ) -> Result<(), CoreError>;

    fn status(&self, current: CatalogGeneration) -> IndexStatus;

    fn query(
        &self,
        current: CatalogGeneration,
        query: &SearchQuery,
    ) -> Result<SearchResults, CoreError>;
}
