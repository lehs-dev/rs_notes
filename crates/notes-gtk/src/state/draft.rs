// SPDX-License-Identifier: GPL-3.0-or-later
//! Main-thread autosave/recovery coordination. The pure EditorSession is
//! the canonical body; UI text is never an authoritative save source.

use notes_core::{
    api::*,
    editor::{
        ClipboardPayload, CoordinateSpace, EditOperation, EditRequest, EditorSession,
        EditorSnapshot, Selection, TextMatch,
    },
};
use std::time::{Duration, Instant};

const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);
const RECOVERY_DEBOUNCE: Duration = Duration::from_millis(250);
const RECOVERY_MAX: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SaveStatus {
    Clean,
    Dirty,
    Recovered,
    Saving,
    Error(ErrorCode),
    Conflict,
    Uncertain,
    WorkerFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecoveryStatus {
    NotNeeded,
    Pending,
    Saving,
    Available,
    Failed(ErrorCode),
}

#[derive(Default)]
struct Schedule {
    edited: Option<Instant>,
    uncovered: Option<Instant>,
}

impl Schedule {
    fn edit(&mut self, now: Instant) {
        self.edited = Some(now);
        self.uncovered.get_or_insert(now);
    }

    fn save_due(&self, now: Instant, force: bool) -> bool {
        force
            || self
                .edited
                .is_some_and(|at| now.saturating_duration_since(at) >= SAVE_DEBOUNCE)
    }

    fn recovery_due(&self, now: Instant, force: bool) -> bool {
        force
            || self
                .edited
                .is_some_and(|at| now.saturating_duration_since(at) >= RECOVERY_DEBOUNCE)
            || self
                .uncovered
                .is_some_and(|at| now.saturating_duration_since(at) >= RECOVERY_MAX)
    }
}

struct SaveFlight {
    id: RequestId,
    request: SaveBodyRequest,
}

struct RecoveryFlight {
    id: RequestId,
    draft: DraftSnapshot,
    requested: Option<RecoveryId>,
}

pub(crate) struct Draft {
    library: LibraryId,
    epoch: LibraryEpoch,
    note: NoteId,
    session: EditorSessionId,
    base: NoteVersion,
    editor: EditorSession,
    // Cached immutable receipt metadata; the editor remains canonical.
    current_generation: DraftGeneration,
    current_mode: EditorMode,
    durable: DraftGeneration,
    schedule: Schedule,
    save: Option<SaveFlight>,
    recovery: Option<RecoveryFlight>,
    recovery_id: Option<RecoveryId>,
    coverage: Option<DraftGeneration>,
    save_error: Option<CoreError>,
    recovery_error: Option<ErrorCode>,
    worker_failed: bool,
    recovery_hold: bool,
    index_warning: bool,
}

fn error(code: ErrorCode, effect: Effect) -> CoreError {
    CoreError {
        code,
        effect,
        context: Default::default(),
        recovery: RecoveryHint::RetryAfterCheck,
    }
}

fn char_byte(text: &str, offset: i32) -> Option<usize> {
    let offset = usize::try_from(offset).ok()?;
    text.char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .nth(offset)
}

impl Draft {
    pub(crate) fn open(
        library: LibraryId,
        epoch: LibraryEpoch,
        note: VersionedNote,
    ) -> Result<Self, ErrorCode> {
        if !matches!(note.note.location, NoteLocation::Active(_)) {
            return Err(ErrorCode::WrongLocation);
        }
        let editor =
            EditorSession::open(note.note.body, EditorMode::Source).map_err(|error| error.code)?;
        Ok(Self {
            library,
            epoch,
            note: note.note.id,
            session: EditorSessionId::generate().map_err(|_| ErrorCode::InternalInvariant)?,
            base: note.version,
            editor,
            current_generation: DraftGeneration::default(),
            current_mode: EditorMode::Source,
            durable: DraftGeneration::default(),
            schedule: Schedule::default(),
            save: None,
            recovery: None,
            recovery_id: None,
            coverage: None,
            save_error: None,
            recovery_error: None,
            worker_failed: false,
            recovery_hold: false,
            index_warning: false,
        })
    }

    pub(crate) fn scope(&self) -> RequestScope {
        RequestScope::Library(self.epoch)
    }

    /// The preferred mode never prevents a valid Source document opening.
    /// The pure editor reports unsupported Rich projections in its snapshot.
    pub(crate) fn open_with_mode(
        library: LibraryId,
        epoch: LibraryEpoch,
        note: VersionedNote,
        mode: EditorMode,
    ) -> Result<Self, ErrorCode> {
        let mut draft = Self::open(library, epoch, note)?;
        if mode == EditorMode::Rich {
            draft.set_mode(mode, 0, 0)?;
        }
        Ok(draft)
    }

    /// Adopt a successful metadata/location mutation without reopening the
    /// editor. This preserves its caret, mode, undo history and session ID.
    /// A newer dirty body or an unrelated receipt must never be overwritten.
    pub(crate) fn adopt_note_update(&mut self, note: &VersionedNote) -> Result<(), ErrorCode> {
        if self.worker_failed {
            return Err(ErrorCode::WorkerUnavailable);
        }
        if !self.ready_to_leave() || self.save_error.is_some() {
            return Err(ErrorCode::RevisionConflict);
        }
        if note.note.id != self.note
            || note.note.body != self.body()
            || note.note.revision != note.version.revision()
        {
            return Err(ErrorCode::RevisionConflict);
        }
        if !matches!(note.note.location, NoteLocation::Active(_))
            || note.note.location != note.version.location()
            || note.note.folder_id != note.note.location.folder_id()
        {
            return Err(ErrorCode::WrongLocation);
        }
        self.base = note.version.clone();
        Ok(())
    }

    pub(crate) fn body(&self) -> String {
        self.editor.snapshot().body
    }

    pub(crate) fn session(&self) -> EditorSessionId {
        self.session
    }

    pub(crate) fn note(&self) -> NoteId {
        self.note
    }

    pub(crate) fn dirty(&self) -> bool {
        self.current_generation != self.durable
    }

    pub(crate) fn ready_to_leave(&self) -> bool {
        !self.dirty() && self.save.is_none() && self.recovery.is_none()
    }

    pub(crate) fn has_flights(&self) -> bool {
        self.save.is_some() || self.recovery.is_some()
    }

    /// Explicit recovery loads a fresh session against the current
    /// authoritative base. Opening a historical snapshot is NOT consent
    /// to overwrite the note; Save / retry is required to lift this hold.
    pub(crate) fn recover(
        &mut self,
        recovered: &RecoveryDraft,
        now: Instant,
    ) -> Result<(), ErrorCode> {
        let summary = &recovered.summary;
        if summary.origin_status != RecoveryOriginStatus::Matching
            || summary.key.library_id != self.library
            || summary.key.note_id != self.note
            || summary.base_revision != self.base.revision()
            || summary.base_location != self.base.location()
            || Revision::of_bytes(recovered.body.as_bytes()) != recovered.body_sha256
        {
            return Err(ErrorCode::RevisionConflict);
        }
        let prior = self.body();
        let end = i32::try_from(prior.chars().count()).map_err(|_| ErrorCode::InvalidInput)?;
        self.committed_replace(&prior, 0, end, &recovered.body, now)?;
        self.recovery_hold = self.dirty();
        Ok(())
    }

    pub(crate) fn save_status(&self) -> SaveStatus {
        if self.worker_failed {
            return SaveStatus::WorkerFailed;
        }
        if let Some(error) = &self.save_error {
            return if error.effect != Effect::NoChange || error.code == ErrorCode::OutcomeUncertain
            {
                SaveStatus::Uncertain
            } else if matches!(
                error.code,
                ErrorCode::RevisionConflict | ErrorCode::WrongLocation | ErrorCode::StaleEpoch
            ) {
                SaveStatus::Conflict
            } else {
                SaveStatus::Error(error.code)
            };
        }
        if self.save.is_some() {
            SaveStatus::Saving
        } else if self.recovery_hold {
            SaveStatus::Recovered
        } else if self.dirty() {
            SaveStatus::Dirty
        } else {
            SaveStatus::Clean
        }
    }

    pub(crate) fn recovery_status(&self) -> RecoveryStatus {
        if let Some(error) = self.recovery_error {
            return RecoveryStatus::Failed(error);
        }
        if !self.dirty() {
            return RecoveryStatus::NotNeeded;
        }
        if self.coverage == Some(self.current_generation) {
            return RecoveryStatus::Available;
        }
        if self.recovery.is_some() {
            RecoveryStatus::Saving
        } else {
            RecoveryStatus::Pending
        }
    }

    pub(crate) fn index_warning(&self) -> bool {
        self.index_warning
    }

    /// Provisional Source-only harness for CORE-011. Validate the exact
    /// prior projection, translate GTK character offsets, then apply a
    /// source patch. Never save a body reconstructed from get_text().
    pub(crate) fn committed_replace(
        &mut self,
        displayed: &str,
        start: i32,
        end: i32,
        text: &str,
        now: Instant,
    ) -> Result<(), ErrorCode> {
        let snapshot = self.editor.snapshot();
        if snapshot.body != displayed || self.worker_failed {
            return Err(ErrorCode::StaleProjection);
        }
        let range = ByteRange {
            start: char_byte(&snapshot.body, start).ok_or(ErrorCode::InvalidSelection)?,
            end: char_byte(&snapshot.body, end).ok_or(ErrorCode::InvalidSelection)?,
        };
        if !range.is_valid_for(&snapshot.body) {
            return Err(ErrorCode::InvalidSelection);
        }
        let receipt = self
            .editor
            .apply(EditRequest {
                expected_generation: snapshot.generation,
                expected_projection: None,
                selection: Selection {
                    anchor: range.start,
                    focus: range.end,
                    coordinate_space: CoordinateSpace::Source,
                    projection_generation: None,
                    draft_generation: snapshot.generation,
                },
                operation: EditOperation::ReplaceSource {
                    range,
                    text: text.to_owned(),
                },
            })
            .map_err(|error| error.code)?;
        self.current_generation = receipt.snapshot.generation;
        self.current_mode = receipt.snapshot.mode;
        if receipt.changed {
            self.schedule.edit(now);
            // A fresh edit may schedule recovery again; never automatically
            // retry an uncertain/conflicting authoritative save.
            self.recovery_error = None;
        }
        Ok(())
    }

    pub(crate) fn editor_snapshot(&self) -> EditorSnapshot {
        let snapshot = self.editor.snapshot();
        debug_assert_eq!(self.current_generation, snapshot.generation);
        debug_assert_eq!(self.current_mode, snapshot.mode);
        snapshot
    }

    pub(crate) fn mode(&self) -> EditorMode {
        self.current_mode
    }

    pub(crate) fn find(&self, query: &str) -> Result<Vec<TextMatch>, ErrorCode> {
        self.editor.find(query).map_err(|error| error.code)
    }

    pub(crate) fn edit_operation(
        &mut self,
        displayed: &str,
        anchor: i32,
        focus: i32,
        operation: EditOperation,
        now: Instant,
    ) -> Result<(), ErrorCode> {
        let snapshot = self.editor.snapshot();
        if self.worker_failed || crate::editor::visible(&snapshot) != displayed {
            return Err(ErrorCode::StaleProjection);
        }
        let selection = crate::editor::selection(&snapshot, anchor, focus)
            .ok_or(ErrorCode::InvalidSelection)?;
        let receipt = self
            .editor
            .apply(EditRequest {
                expected_generation: snapshot.generation,
                expected_projection: snapshot.projection.as_ref().map(|p| p.generation),
                selection,
                operation,
            })
            .map_err(|error| error.code)?;
        self.current_generation = receipt.snapshot.generation;
        self.current_mode = receipt.snapshot.mode;
        if receipt.changed {
            self.schedule.edit(now);
            self.recovery_error = None;
        }
        Ok(())
    }

    pub(crate) fn set_mode(
        &mut self,
        mode: EditorMode,
        anchor: i32,
        focus: i32,
    ) -> Result<(), ErrorCode> {
        let snapshot = self.editor.snapshot();
        let selection = crate::editor::selection(&snapshot, anchor, focus)
            .ok_or(ErrorCode::InvalidSelection)?;
        self.editor
            .set_selection(selection)
            .map_err(|error| error.code)?;
        let receipt = self.editor.set_mode(mode).map_err(|error| error.code)?;
        self.current_generation = receipt.snapshot.generation;
        self.current_mode = receipt.snapshot.mode;
        Ok(())
    }

    pub(crate) fn history(&mut self, redo: bool, now: Instant) -> Result<(), ErrorCode> {
        let receipt = if redo {
            self.editor.redo()
        } else {
            self.editor.undo()
        }
        .map_err(|error| error.code)?;
        self.current_generation = receipt.snapshot.generation;
        self.current_mode = receipt.snapshot.mode;
        if receipt.changed {
            self.schedule.edit(now);
            self.recovery_error = None;
        }
        Ok(())
    }

    pub(crate) fn copy_selection(
        &self,
        anchor: i32,
        focus: i32,
    ) -> Result<ClipboardPayload, ErrorCode> {
        let snapshot = self.editor.snapshot();
        let selection = crate::editor::selection(&snapshot, anchor, focus)
            .ok_or(ErrorCode::InvalidSelection)?;
        self.editor.copy(selection).map_err(|error| error.code)
    }

    pub(crate) fn retry(&mut self) {
        self.recovery_hold = false;
        if matches!(self.save_status(), SaveStatus::Error(_)) {
            self.save_error = None;
        }
        self.recovery_error = None;
    }

    pub(crate) fn live_snapshot(&self) -> DraftSnapshot {
        let snapshot = self.editor.snapshot();
        DraftSnapshot {
            library_id: self.library,
            note_id: self.note,
            session_id: self.session,
            expected: self.base.clone(),
            generation: snapshot.generation,
            body: snapshot.body,
            captured_at: Timestamp::now(),
        }
    }

    /// QueueFull is backpressure, not a lost edit or failed disk write.
    /// No in-flight state is installed until admission actually succeeds.
    pub(crate) fn tick(
        &mut self,
        now: Instant,
        force: bool,
        mut submit: impl FnMut(RequestScope, Command) -> Result<RequestId, SubmitError>,
    ) {
        if self.worker_failed || !self.dirty() {
            return;
        }
        let scope = self.scope();
        if self.recovery.is_none()
            && self.recovery_error.is_none()
            && self.coverage != Some(self.current_generation)
            && self.schedule.recovery_due(now, force)
        {
            let draft = self.live_snapshot();
            let requested = self.recovery_id;
            match submit(
                scope,
                Command::SaveRecoveryDraft {
                    draft: draft.clone(),
                    recovery_id: requested,
                },
            ) {
                Ok(id) => {
                    self.recovery = Some(RecoveryFlight {
                        id,
                        draft,
                        requested,
                    })
                }
                Err(SubmitError::QueueFull) => {}
                Err(_) => self.recovery_error = Some(ErrorCode::WorkerUnavailable),
            }
        }
        if !self.recovery_hold
            && self.save.is_none()
            && self.save_error.is_none()
            && self.schedule.save_due(now, force)
        {
            let snapshot = self.editor_snapshot();
            let request = SaveBodyRequest {
                id: self.note,
                expected: self.base.clone(),
                session_id: self.session,
                generation: snapshot.generation,
                recovery_id: self.recovery_id,
                body: snapshot.body,
            };
            match submit(scope, Command::SaveBody(request.clone())) {
                Ok(id) => self.save = Some(SaveFlight { id, request }),
                Err(SubmitError::QueueFull) => {}
                Err(_) => {
                    self.save_error = Some(error(ErrorCode::WorkerUnavailable, Effect::NoChange))
                }
            }
        }
    }

    /// Returns true only when this completion belongs to one of our
    /// admitted flights. Mismatched payloads are uncertainty, not success.
    pub(crate) fn complete(&mut self, completion: &Completion) -> bool {
        if completion.request_scope != self.scope() {
            return false;
        }
        if self
            .save
            .as_ref()
            .is_some_and(|flight| flight.id == completion.id)
        {
            let Some(flight) = self.save.take() else {
                return false;
            };
            match &completion.outcome {
                Ok(Reply::BodySaved(receipt))
                    if receipt.value.id == self.note
                        && receipt.value.session_id == self.session
                        && receipt.value.generation == flight.request.generation
                        && receipt.value.recovery_id == flight.request.recovery_id =>
                {
                    self.base = receipt.value.version.clone();
                    self.durable = flight.request.generation;
                    self.index_warning = receipt
                        .warnings
                        .iter()
                        .any(|warning| warning.code == WarningCode::IndexDegraded);
                    if receipt
                        .warnings
                        .iter()
                        .any(|warning| warning.code == WarningCode::RecoverySnapshotFailed)
                    {
                        self.recovery_error = Some(ErrorCode::IoFailure);
                    }
                    if self
                        .coverage
                        .is_some_and(|generation| generation <= self.durable)
                    {
                        self.coverage = None;
                    }
                    let current = self.editor.snapshot();
                    if current.generation == self.durable && current.body == flight.request.body {
                        self.schedule = Schedule::default();
                    } else if current.generation <= self.durable {
                        self.save_error =
                            Some(error(ErrorCode::InternalInvariant, Effect::Unknown));
                    }
                }
                Err(failure) => self.save_error = Some(failure.clone()),
                _ => self.save_error = Some(error(ErrorCode::InternalInvariant, Effect::Unknown)),
            }
            return true;
        }
        if self
            .recovery
            .as_ref()
            .is_some_and(|flight| flight.id == completion.id)
        {
            let Some(flight) = self.recovery.take() else {
                return false;
            };
            match &completion.outcome {
                Ok(Reply::RecoverySaved {
                    key, generation, ..
                }) if key.library_id == self.library
                    && key.note_id == self.note
                    && key.session_id == self.session
                    && *generation == flight.draft.generation
                    && flight.requested.is_none_or(|id| id == key.recovery_id) =>
                {
                    self.recovery_id = Some(key.recovery_id);
                    if *generation > self.durable {
                        self.coverage = Some(*generation);
                    }
                    self.recovery_error = None;
                    if self.current_generation == *generation {
                        self.schedule.uncovered = None;
                    }
                }
                Err(failure) => self.recovery_error = Some(failure.code),
                _ => self.recovery_error = Some(ErrorCode::InternalInvariant),
            }
            return true;
        }
        false
    }

    pub(crate) fn worker_failed(&mut self) {
        self.worker_failed = true;
        if self.save.take().is_some() {
            self.save_error = Some(error(ErrorCode::WorkerUnavailable, Effect::Unknown));
        }
        if self.recovery.take().is_some() {
            self.recovery_error = Some(ErrorCode::WorkerUnavailable);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_edits_cannot_defer_recovery_forever() {
        let start = Instant::now();
        let mut schedule = Schedule::default();
        for step in 0..10 {
            let now = start + Duration::from_millis(step * 200);
            schedule.edit(now);
            assert!(!schedule.recovery_due(now, false));
            assert!(!schedule.save_due(now, false));
        }
        let now = start + Duration::from_secs(2);
        schedule.edit(now);
        assert!(schedule.recovery_due(now, false));
        assert!(!schedule.save_due(now, false));
        assert!(schedule.save_due(now + SAVE_DEBOUNCE, false));
        assert!(schedule.save_due(now, true));
    }

    #[test]
    fn char_offsets_do_not_split_utf8() {
        let body = "ađ😀\r\n";
        assert_eq!(char_byte(body, 0), Some(0));
        assert_eq!(char_byte(body, 1), Some(1));
        assert_eq!(char_byte(body, 2), Some(3));
        assert_eq!(char_byte(body, 3), Some(7));
        assert_eq!(char_byte(body, 5), Some(body.len()));
        assert_eq!(char_byte(body, 6), None);
        assert_eq!(char_byte(body, -1), None);
    }
}
