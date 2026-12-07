// SPDX-License-Identifier: GPL-3.0-or-later
//! In-process recovery stream admission. Persisted records are never
//! adopted into a new live session automatically. Runtime supplies a
//! validated current library binding after scope/epoch admission.

use crate::{
    api::{
        CoreError, DraftGeneration, DraftSnapshot, EditorSessionId, Effect, ErrorCode,
        ExportDraftSource, ExportReceipt, LibraryId, NoteId, RecoveryHint, RecoveryId, RecoveryKey,
        RecoveryOriginStatus, RecoverySummary, RecoveryVersion, Revision, SaveBodyRequest,
        validate_body,
    },
    ports::{
        search::IndexBinding,
        storage::{ExportAuthorization, StoragePort},
    },
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StreamKey {
    library: LibraryId,
    origin: Revision,
    note: NoteId,
    session: EditorSessionId,
}

impl StreamKey {
    fn new(binding: IndexBinding, note: NoteId, session: EditorSessionId) -> Self {
        Self {
            library: binding.library,
            origin: binding.root_fingerprint,
            note,
            session,
        }
    }
}

#[derive(Default)]
struct Stream {
    id: Option<RecoveryId>,
    durable: Option<(DraftGeneration, Revision)>,
    snapshot: Option<RecoverySummary>,
    snapshot_body: Option<Revision>,
    closed: bool,
}

#[derive(Default)]
pub(crate) struct RecoveryStreams {
    streams: HashMap<StreamKey, Stream>,
    discarded: HashSet<(LibraryId, NoteId, EditorSessionId)>,
}

fn conflict() -> CoreError {
    CoreError {
        code: ErrorCode::RevisionConflict,
        effect: Effect::NoChange,
        context: Default::default(),
        recovery: RecoveryHint::ReloadOrExportDraft,
    }
}

impl RecoveryStreams {
    pub(crate) fn save(
        &mut self,
        storage: &dyn StoragePort,
        binding: IndexBinding,
        draft: &DraftSnapshot,
        requested: Option<RecoveryId>,
    ) -> Result<RecoverySummary, CoreError> {
        if binding.library != draft.library_id
            || draft.expected.location().folder_id().is_none()
            || self
                .discarded
                .contains(&(draft.library_id, draft.note_id, draft.session_id))
        {
            return Err(conflict());
        }
        validate_body(&draft.body)?;
        let key = StreamKey::new(binding, draft.note_id, draft.session_id);
        let stream = self.streams.entry(key).or_default();
        if stream.closed
            || stream
                .durable
                .is_some_and(|(generation, _)| draft.generation <= generation)
        {
            return Err(conflict());
        }
        if requested.is_some_and(|id| Some(id) != stream.id) {
            return Err(conflict());
        }
        let body = Revision::of_bytes(draft.body.as_bytes());
        if let Some(prior) = &stream.snapshot
            && (draft.generation < prior.generation
                || (draft.generation == prior.generation && stream.snapshot_body != Some(body)))
        {
            return Err(conflict());
        }
        // Retain an assigned ID even if publication is uncertain: retries
        // must reconcile that exact stream, never allocate another record.
        let id = match stream.id {
            Some(id) => id,
            None => {
                let id = RecoveryId::generate()?;
                stream.id = Some(id);
                id
            }
        };
        let stored = storage.save_recovery(draft, id)?;
        if stored.key
            != (RecoveryKey {
                library_id: binding.library,
                note_id: draft.note_id,
                session_id: draft.session_id,
                recovery_id: id,
            })
            || stored.generation != draft.generation
            || stored.origin_status != RecoveryOriginStatus::Matching
        {
            return Err(conflict());
        }
        stream.snapshot = Some(stored.clone());
        stream.snapshot_body = Some(body);
        Ok(stored)
    }

    /// Admission before an authoritative body write. No state or record is
    /// removed on failure. Older in-flight note saves may coexist with a
    /// newer recovery snapshot but cannot erase it.
    pub(crate) fn validate_save(
        &self,
        binding: IndexBinding,
        request: &SaveBodyRequest,
    ) -> Result<(), CoreError> {
        if self
            .discarded
            .contains(&(binding.library, request.id, request.session_id))
        {
            return Err(conflict());
        }
        let key = StreamKey::new(binding, request.id, request.session_id);
        let body = Revision::of_bytes(request.body.as_bytes());
        let Some(stream) = self.streams.get(&key) else {
            return if request.recovery_id.is_none() {
                Ok(())
            } else {
                Err(conflict())
            };
        };
        if stream.closed
            || request.recovery_id.is_some_and(|id| Some(id) != stream.id)
            || stream.durable.is_some_and(|(generation, prior)| {
                request.generation < generation
                    || (request.generation == generation && prior != body)
            })
            || stream.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.generation == request.generation && stream.snapshot_body != Some(body)
            })
        {
            return Err(conflict());
        }
        Ok(())
    }

    /// Invoke only after a real durable SaveBodyReceipt (including no-op).
    /// A cleanup failure is returned separately for a warning, not as a
    /// failed authoritative save. No persisted record is inferred by age.
    pub(crate) fn acknowledge(
        &mut self,
        storage: &dyn StoragePort,
        binding: IndexBinding,
        request: &SaveBodyRequest,
    ) -> Result<(), CoreError> {
        let key = StreamKey::new(binding, request.id, request.session_id);
        let stream = self.streams.entry(key).or_default();
        let body = Revision::of_bytes(request.body.as_bytes());
        stream.durable = Some((request.generation, body));
        let Some(snapshot) = &stream.snapshot else {
            return Ok(());
        };
        if snapshot.generation > request.generation {
            return Ok(());
        }
        // A snapshot from an uncertain publication may not be the version
        // last observed; the storage boundary refuses stale cleanup.
        storage.cleanup_recovery(snapshot.key, &snapshot.version, snapshot.generation)?;
        stream.snapshot = None;
        stream.snapshot_body = None;
        Ok(())
    }

    pub(crate) fn discard(
        &mut self,
        storage: &dyn StoragePort,
        key: RecoveryKey,
        expected: &RecoveryVersion,
        generation: DraftGeneration,
    ) -> Result<(), CoreError> {
        // The version commits the stored origin, even with no active library.
        let result = storage.discard_recovery(key, expected, generation);
        if result
            .as_ref()
            .is_err_and(|error| error.effect == Effect::NoChange)
        {
            return result;
        }
        // Also fence uncertain deletion: never recreate a possibly removed
        // stream. A fresh editing session must have a fresh session ID.
        self.discarded
            .insert((key.library_id, key.note_id, key.session_id));
        for (binding, stream) in &mut self.streams {
            if binding.library == key.library_id
                && binding.note == key.note_id
                && binding.session == key.session_id
                && stream.id == Some(key.recovery_id)
            {
                stream.closed = true;
                stream.snapshot = None;
                stream.snapshot_body = None;
            }
        }
        result
    }
}

pub(crate) fn export_draft(
    storage: &dyn StoragePort,
    source: &ExportDraftSource,
    destination: &Path,
    authorization: &ExportAuthorization,
) -> Result<ExportReceipt, CoreError> {
    match source {
        ExportDraftSource::Live(draft) => {
            validate_body(&draft.body)?;
            storage.export_body(&draft.body, destination, authorization)
        }
        ExportDraftSource::Recovery { key, expected } => {
            let draft = storage.read_recovery(*key, expected)?;
            storage.export_body(&draft.body, destination, authorization)
        }
    }
}
