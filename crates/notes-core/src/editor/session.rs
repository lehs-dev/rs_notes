// SPDX-License-Identifier: GPL-3.0-or-later
use super::mapping::{ordered, to_source, to_visible};
use super::patch::{Patch, verify};
use super::*;
use crate::api::{DraftGeneration, ErrorCode, ProjectionGeneration};
use crate::domain::validate_body;
use crate::markdown;
use std::collections::VecDeque;
use unicode_segmentation::UnicodeSegmentation;

const HISTORY_COUNT: usize = 100;
const HISTORY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
struct HistoryEntry {
    body: String,
    mode: EditorMode,
    source_anchor: usize,
    source_focus: usize,
    marks: Vec<Mark>,
    disabled_marks: Vec<Mark>,
}

/// Owns one canonical draft and bounded logical history. No storage or GTK.
pub struct EditorSession {
    body: String,
    mode: EditorMode,
    generation: DraftGeneration,
    projection_generation: ProjectionGeneration,
    projection: Option<DocumentProjection>,
    selection: Selection,
    marks: Vec<Mark>,
    disabled_marks: Vec<Mark>,
    reason: Option<EditorNotice>,
    undo: VecDeque<HistoryEntry>,
    redo: VecDeque<HistoryEntry>,
}

fn error(code: ErrorCode, candidate: Option<String>) -> EditorError {
    EditorError {
        code,
        safe_context: Box::default(),
        recovery_candidate: candidate,
    }
}

fn input_candidate(operation: &EditOperation) -> Option<String> {
    match operation {
        EditOperation::ReplaceSource { text, .. }
        | EditOperation::InsertText { text }
        | EditOperation::PasteMarkdown { text } => Some(text.clone()),
        EditOperation::SetLink { label, .. } => Some(label.clone()),
        _ => None,
    }
}

impl EditorSession {
    pub fn open(body: String, mode: EditorMode) -> Result<Self, EditorError> {
        validate_body(&body).map_err(|_| error(ErrorCode::InvalidInput, Some(body.clone())))?;
        let mut session = Self {
            body,
            mode: EditorMode::Source,
            generation: DraftGeneration::new(0),
            projection_generation: ProjectionGeneration::new(0),
            projection: None,
            selection: Selection {
                anchor: 0,
                focus: 0,
                coordinate_space: CoordinateSpace::Source,
                projection_generation: None,
                draft_generation: DraftGeneration::new(0),
            },
            marks: Vec::new(),
            disabled_marks: Vec::new(),
            reason: None,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
        };
        if mode == EditorMode::Rich {
            session.set_mode(mode)?;
        }
        Ok(session)
    }

    pub fn snapshot(&self) -> EditorSnapshot {
        EditorSnapshot {
            body: self.body.clone(),
            mode: self.mode,
            generation: self.generation,
            projection: self.projection.clone(),
            selection: self.selection,
            can_undo: !self.undo.is_empty(),
            can_redo: !self.redo.is_empty(),
            typing_marks: self.marks.clone(),
            source_only_reason: self.reason,
        }
    }

    fn receipt(&self, changed: bool, notice: Option<EditorNotice>) -> EditReceipt {
        EditReceipt {
            snapshot: self.snapshot(),
            changed,
            notice,
        }
    }

    fn text(&self) -> &str {
        self.projection
            .as_ref()
            .map_or(&self.body, |projection| &projection.visible_text)
    }

    fn validate_selection(&self, selection: Selection) -> Result<(), EditorError> {
        if selection.draft_generation != self.generation
            || selection.projection_generation != self.projection.as_ref().map(|p| p.generation)
        {
            return Err(error(ErrorCode::StaleProjection, None));
        }
        let space = if self.mode == EditorMode::Rich {
            CoordinateSpace::Projected
        } else {
            CoordinateSpace::Source
        };
        if selection.coordinate_space != space
            || !ordered(selection.anchor, selection.focus).is_valid_for(self.text())
        {
            return Err(error(ErrorCode::InvalidSelection, None));
        }
        Ok(())
    }

    pub fn set_selection(&mut self, selection: Selection) -> Result<(), EditorError> {
        self.validate_selection(selection)?;
        if self.selection != selection {
            self.marks.clear();
            self.disabled_marks.clear();
        }
        self.selection = selection;
        Ok(())
    }

    fn source_offset(&self, offset: usize) -> usize {
        self.projection.as_ref().map_or(offset, |projection| {
            to_source(
                &self.body,
                projection,
                ByteRange {
                    start: offset,
                    end: offset,
                },
            )
            .map_or_else(
                |_| {
                    // Only a mode/history caret conversion; never used to authorize a patch.
                    projection
                        .mapping
                        .iter()
                        .filter_map(|entry| {
                            if let SourceRepresentation::Source(raw) = entry.representation {
                                Some((entry.visible.start.abs_diff(offset), raw.start))
                            } else {
                                None
                            }
                        })
                        .min()
                        .map_or(0, |(_, raw)| raw)
                },
                |range| range.start,
            )
        })
    }

    fn select_source_offsets(&mut self, anchor: usize, focus: usize) {
        let clamp = |offset: usize| {
            let mut value = offset.min(self.body.len());
            while !self.body.is_char_boundary(value) {
                value -= 1;
            }
            value
        };
        let anchor = clamp(anchor);
        let focus = clamp(focus);
        self.selection = match &self.projection {
            Some(projection) => Selection {
                anchor: to_visible(projection, anchor),
                focus: to_visible(projection, focus),
                coordinate_space: CoordinateSpace::Projected,
                projection_generation: Some(projection.generation),
                draft_generation: self.generation,
            },
            None => Selection {
                anchor,
                focus,
                coordinate_space: CoordinateSpace::Source,
                projection_generation: None,
                draft_generation: self.generation,
            },
        };
    }

    fn history_entry_for(&self, selection: Selection) -> HistoryEntry {
        HistoryEntry {
            body: self.body.clone(),
            mode: self.mode,
            source_anchor: self.source_offset(selection.anchor),
            source_focus: self.source_offset(selection.focus),
            marks: self.marks.clone(),
            disabled_marks: self.disabled_marks.clone(),
        }
    }

    fn next_projection(&self) -> Result<ProjectionGeneration, EditorError> {
        self.projection_generation
            .checked_next()
            .map_err(|_| error(ErrorCode::InternalInvariant, None))
    }

    fn parse(body: &str, generation: ProjectionGeneration) -> Option<DocumentProjection> {
        markdown::parse(body, generation)
            .ok()
            .and_then(|parsed| parsed.projection)
    }

    pub fn set_mode(&mut self, mode: EditorMode) -> Result<ModeReceipt, EditorError> {
        if mode == self.mode {
            return Ok(ModeReceipt {
                snapshot: self.snapshot(),
                notice: self.reason,
            });
        }
        let anchor = self.source_offset(self.selection.anchor);
        let focus = self.source_offset(self.selection.focus);
        let next = self.next_projection()?;
        if mode == EditorMode::Rich {
            let Some(projection) = Self::parse(&self.body, next) else {
                self.reason = Some(EditorNotice::SourceOnly);
                return Ok(ModeReceipt {
                    snapshot: self.snapshot(),
                    notice: self.reason,
                });
            };
            self.projection = Some(projection);
        } else {
            self.projection = None;
        }
        self.projection_generation = next;
        self.mode = mode;
        self.reason = None;
        self.marks.clear();
        self.disabled_marks.clear();
        self.select_source_offsets(anchor, focus);
        Ok(ModeReceipt {
            snapshot: self.snapshot(),
            notice: None,
        })
    }

    fn source_patch(
        &self,
        selection: ByteRange,
        operation: &EditOperation,
    ) -> Result<Patch, ErrorCode> {
        let patch = match operation {
            EditOperation::ReplaceSource { range, text } => Patch::new(*range, text.clone()),
            EditOperation::InsertText { text } | EditOperation::PasteMarkdown { text } => {
                Patch::new(selection, text.clone())
            }
            EditOperation::DeleteSelection => Patch::new(selection, String::new()),
            EditOperation::SplitBlock => Patch::new(selection, "\n".into()),
            EditOperation::MergeBackward if selection.start == selection.end => {
                let start = self.body[..selection.start]
                    .grapheme_indices(true)
                    .next_back()
                    .map_or(selection.start, |(start, _)| start);
                Patch::new(
                    ByteRange {
                        start,
                        end: selection.end,
                    },
                    String::new(),
                )
            }
            EditOperation::MergeBackward => Patch::new(selection, String::new()),
            _ => return Err(ErrorCode::UnsupportedEdit),
        };
        Ok(patch)
    }

    pub fn apply(&mut self, request: EditRequest) -> Result<EditReceipt, EditorError> {
        let input = input_candidate(&request.operation);
        if request.expected_generation != self.generation
            || request.expected_projection != self.projection.as_ref().map(|p| p.generation)
        {
            return Err(error(ErrorCode::StaleProjection, input));
        }
        self.validate_selection(request.selection)
            .map_err(|mut err| {
                err.recovery_candidate = input.clone();
                err
            })?;
        let selection = ordered(request.selection.anchor, request.selection.focus);
        if self.mode == EditorMode::Rich
            && selection.start == selection.end
            && let EditOperation::SetInlineMark { mark, enabled } = request.operation
        {
            if self.selection != request.selection {
                self.marks.clear();
                self.disabled_marks.clear();
            }
            if enabled {
                self.disabled_marks.retain(|value| *value != mark);
                if !self.marks.contains(&mark) {
                    self.marks.push(mark);
                }
            } else {
                self.marks.retain(|value| *value != mark);
                if !self.disabled_marks.contains(&mark) {
                    self.disabled_marks.push(mark);
                }
            }
            self.selection = request.selection;
            return Ok(self.receipt(false, None));
        }
        let same_selection = request.selection == self.selection;
        let marks = if same_selection {
            self.marks.as_slice()
        } else {
            &[]
        };
        let disabled = if same_selection {
            self.disabled_marks.as_slice()
        } else {
            &[]
        };
        let patch = match &self.projection {
            Some(projection) => super::patch::patch_with_typing_marks(
                &self.body,
                projection,
                selection,
                &request.operation,
                marks,
                disabled,
            ),
            None => self.source_patch(selection, &request.operation),
        }
        .map_err(|code| error(code, input.clone()))?;
        let candidate = patch
            .candidate(&self.body)
            .map_err(|code| error(code, input.clone()))?;
        validate_body(&candidate).map_err(|_| error(ErrorCode::InvalidInput, input.clone()))?;
        if candidate == self.body {
            if !same_selection {
                self.marks.clear();
                self.disabled_marks.clear();
            }
            self.selection = request.selection;
            return Ok(self.receipt(false, None));
        }
        let next_generation = self
            .generation
            .checked_next()
            .map_err(|_| error(ErrorCode::InternalInvariant, input.clone()))?;
        let next_projection = self.next_projection()?;
        let mut next_mode = self.mode;
        let mut notice = None;
        let new_projection = if let Some(old) = &self.projection {
            match Self::parse(&candidate, next_projection) {
                Some(new) => {
                    verify(&self.body, old, &candidate, &new, &patch).map_err(|code| {
                        error(code, input.clone().or_else(|| Some(candidate.clone())))
                    })?;
                    Some(new)
                }
                None if matches!(request.operation, EditOperation::PasteMarkdown { .. })
                    && old.protected_ranges.is_empty() =>
                {
                    // Explicit Markdown paste may retain unsupported input in Source.
                    // With old protected nodes, a failed parse cannot establish
                    // that their interpretation survived; refuse and retain input.
                    next_mode = EditorMode::Source;
                    notice = Some(EditorNotice::SourceOnly);
                    None
                }
                None => return Err(error(ErrorCode::UnsupportedEdit, input.or(Some(candidate)))),
            }
        } else {
            None
        };
        let history = self.history_entry_for(request.selection);
        self.undo.push_back(history);
        self.redo.clear();
        trim_history(&mut self.undo, &mut self.redo);
        let keep_projected_selection = patch
            .expected_visible
            .as_ref()
            .is_some_and(|text| text == self.text());
        self.body = candidate;
        self.generation = next_generation;
        self.projection_generation = next_projection;
        self.projection = new_projection;
        self.mode = next_mode;
        self.reason = notice;
        if keep_projected_selection && self.mode == EditorMode::Rich {
            self.selection = Selection {
                draft_generation: next_generation,
                projection_generation: Some(next_projection),
                ..request.selection
            };
        } else if let Some(caret) = patch.projected_caret
            && self.mode == EditorMode::Rich
        {
            self.selection = Selection {
                anchor: caret,
                focus: caret,
                coordinate_space: CoordinateSpace::Projected,
                projection_generation: Some(next_projection),
                draft_generation: next_generation,
            };
        } else {
            self.select_source_offsets(patch.caret(), patch.caret());
        }
        if !same_selection || !matches!(request.operation, EditOperation::InsertText { .. }) {
            self.marks.clear();
            self.disabled_marks.clear();
        }
        Ok(self.receipt(true, notice))
    }

    fn restore_history(&mut self, redo: bool) -> Result<EditReceipt, EditorError> {
        let entry = if redo {
            self.redo.back()
        } else {
            self.undo.back()
        };
        let Some(entry) = entry.cloned() else {
            return Ok(self.receipt(false, None));
        };
        let generation = self
            .generation
            .checked_next()
            .map_err(|_| error(ErrorCode::InternalInvariant, None))?;
        let projection_generation = self.next_projection()?;
        let projection = if entry.mode == EditorMode::Rich {
            Self::parse(&entry.body, projection_generation)
        } else {
            None
        };
        let fallback = entry.mode == EditorMode::Rich && projection.is_none();
        let current = self.history_entry_for(self.selection);
        if redo {
            self.redo.pop_back();
            self.undo.push_back(current);
        } else {
            self.undo.pop_back();
            self.redo.push_back(current);
        }
        trim_history(&mut self.undo, &mut self.redo);
        self.body = entry.body;
        self.generation = generation;
        self.projection_generation = projection_generation;
        self.projection = projection;
        self.mode = if fallback {
            EditorMode::Source
        } else {
            entry.mode
        };
        self.reason = fallback.then_some(EditorNotice::SourceOnly);
        self.marks = if fallback { Vec::new() } else { entry.marks };
        self.disabled_marks = if fallback {
            Vec::new()
        } else {
            entry.disabled_marks
        };
        self.select_source_offsets(entry.source_anchor, entry.source_focus);
        Ok(self.receipt(true, self.reason))
    }

    pub fn undo(&mut self) -> Result<EditReceipt, EditorError> {
        self.restore_history(false)
    }
    pub fn redo(&mut self) -> Result<EditReceipt, EditorError> {
        self.restore_history(true)
    }

    pub fn find(&self, query: &str) -> Result<Vec<TextMatch>, EditorError> {
        let query = caseless::default_case_fold_str(query);
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let text = self.text();
        let mut folded = String::new();
        let mut ranges = Vec::new();
        for (start, grapheme) in text.grapheme_indices(true) {
            let folded_start = folded.len();
            folded.push_str(&caseless::default_case_fold_str(grapheme));
            ranges.push((folded_start, folded.len(), start, start + grapheme.len()));
        }
        let mut result = Vec::new();
        for (start, _) in folded.match_indices(&query) {
            let end = start + query.len();
            let first = ranges.partition_point(|(_, folded_end, _, _)| *folded_end <= start);
            let last = ranges.partition_point(|(folded_start, _, _, _)| *folded_start < end);
            if let Some((_, _, raw_start, _)) = ranges.get(first)
                && let Some((_, _, _, raw_end)) = last.checked_sub(1).and_then(|i| ranges.get(i))
            {
                let found = TextMatch {
                    range: ByteRange {
                        start: *raw_start,
                        end: *raw_end,
                    },
                    coordinate_space: self.selection.coordinate_space,
                };
                if result.last() != Some(&found) {
                    result.push(found);
                }
            }
        }
        Ok(result)
    }

    pub fn copy(&self, selection: Selection) -> Result<ClipboardPayload, EditorError> {
        self.validate_selection(selection)?;
        let range = ordered(selection.anchor, selection.focus);
        let plain = self.text()[range.start..range.end].to_owned();
        let markdown = if let Some(projection) = &self.projection {
            if range.start == 0 && range.end == projection.visible_text.len() {
                Some(self.body.clone())
            } else {
                super::mapping::markdown_copy(&self.body, projection, range).filter(|candidate| {
                    markdown::parse(candidate, ProjectionGeneration::new(0)).is_ok_and(|parsed| {
                        parsed.derived.visible_text.trim_end_matches('\n')
                            == plain.trim_end_matches('\n')
                    })
                })
            }
        } else {
            Some(plain.clone())
        };
        Ok(ClipboardPayload {
            plain,
            markdown,
            sanitized_html: None,
        })
    }
}

fn trim_history(undo: &mut VecDeque<HistoryEntry>, redo: &mut VecDeque<HistoryEntry>) {
    let mut total = undo
        .iter()
        .chain(redo.iter())
        .fold(0_usize, |total, entry| {
            total.saturating_add(entry.body.len())
        });
    while undo.len().saturating_add(redo.len()) > HISTORY_COUNT || total > HISTORY_BYTES {
        let removed = undo.pop_front().or_else(|| redo.pop_front());
        let Some(removed) = removed else {
            break;
        };
        total = total.saturating_sub(removed.body.len());
    }
}
