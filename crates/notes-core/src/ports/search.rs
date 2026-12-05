// SPDX-License-Identifier: GPL-3.0-or-later
//! Worker-only boundary for the derived search index.

use crate::api::{
    CatalogGeneration, CoreError, IndexStatus, LibraryId, NoteId, Revision, SearchQuery,
    SearchResults, VersionedNote,
};

/// Copied libraries sharing an ID must not reuse another root's index.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndexBinding {
    pub(crate) library: LibraryId,
    pub(crate) root_fingerprint: Revision,
}

pub(crate) const MAX_CACHE_IMAGE_BYTES: usize = 256 * 1024 * 1024;

/// Checked private cache paths are owned by the storage adapter. The
/// SQLite engine works on images, never native paths.
pub(crate) trait IndexCachePort {
    fn load(&self, library: LibraryId) -> Result<Option<Vec<u8>>, CoreError>;
    fn publish(&self, library: LibraryId, image: &[u8]) -> Result<(), CoreError>;
}

pub(crate) enum IndexChange<'a> {
    Upsert(&'a VersionedNote),
    Remove(NoteId),
}

pub(crate) trait SearchIndexPort {
    fn activate(
        &mut self,
        binding: IndexBinding,
        generation: CatalogGeneration,
        committed: &[VersionedNote],
    ) -> Result<(), CoreError>;

    /// Build privately and publish only if the coordinator's generation matches.
    fn rebuild(
        &mut self,
        binding: IndexBinding,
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
