// SPDX-License-Identifier: GPL-3.0-or-later
//! Provisional editor types. No editor implementation or final freeze claim.
use crate::domain::{DraftGeneration, ProjectionGeneration};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorMode {
    #[default]
    Rich,
    Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoordinateSpace {
    Source,
    Projected,
}

/// Half-open byte range. Validate against the correct UTF-8 snapshot before use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRange {
    pub start: usize,
    pub end: usize,
}

impl ByteRange {
    pub fn is_valid_for(self, text: &str) -> bool {
        self.start <= self.end
            && text.is_char_boundary(self.start)
            && text.is_char_boundary(self.end)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub focus: usize,
    pub coordinate_space: CoordinateSpace,
    pub projection_generation: Option<ProjectionGeneration>,
    pub draft_generation: DraftGeneration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Code,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockStyle {
    Paragraph,
    H1,
    H2,
    H3,
    Quote,
    OrderedList,
    UnorderedList,
    Checklist,
}

#[derive(Clone)]
pub enum EditOperation {
    ReplaceSource { range: ByteRange, text: String },
    InsertText { text: String },
    PasteMarkdown { text: String },
    DeleteSelection,
    SplitBlock,
    MergeBackward,
    SetInlineMark { mark: Mark, enabled: bool },
    SetBlockStyle { style: BlockStyle },
    ToggleTask { node_id: NodeId },
    Indent,
    Outdent,
    InsertRule,
    SetLink { label: String, target: String },
    RemoveLink,
}

#[derive(Clone)]
pub struct EditRequest {
    pub expected_generation: DraftGeneration,
    pub expected_projection: Option<ProjectionGeneration>,
    pub selection: Selection,
    pub operation: EditOperation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextMatch {
    pub range: ByteRange,
    pub coordinate_space: CoordinateSpace,
}

#[derive(Clone)]
pub struct ClipboardPayload {
    pub plain: String,
    pub markdown: Option<String>,
    pub sanitized_html: Option<String>,
}

#[derive(Clone)]
pub struct EditorError {
    pub code: crate::error::ErrorCode,
    pub safe_context: crate::error::ErrorContext,
    pub recovery_candidate: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorNotice {
    SourceOnly,
    UnsupportedContent,
}

#[derive(Clone)]
pub enum NodeKind {
    Paragraph,
    Heading(u8),
    List { ordered: bool, start: Option<u64> },
    ListItem { task: Option<bool> },
    Quote,
    Rule,
    CodeBlock,
    Text,
    Emphasis,
    Strong,
    Strike,
    Code,
    Link { target: String },
    Image { target: String },
    Break,
    Opaque,
}

#[derive(Clone)]
pub struct DocumentNode {
    pub id: NodeId,
    pub kind: NodeKind,
    pub source: ByteRange,
    pub children: Vec<DocumentNode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceRepresentation {
    Source(ByteRange),
    Generated,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceMapEntry {
    pub visible: ByteRange,
    pub representation: SourceRepresentation,
}

#[derive(Clone)]
pub struct DocumentProjection {
    pub generation: ProjectionGeneration,
    pub blocks: Vec<DocumentNode>,
    pub protected_ranges: Vec<ByteRange>,
    pub visible_text: String,
    pub mapping: Vec<SourceMapEntry>,
}

#[derive(Clone)]
pub struct EditorSnapshot {
    pub body: String,
    pub mode: EditorMode,
    pub generation: DraftGeneration,
    pub projection: Option<DocumentProjection>,
    pub selection: Selection,
    pub can_undo: bool,
    pub can_redo: bool,
    pub typing_marks: Vec<Mark>,
    pub source_only_reason: Option<EditorNotice>,
}

#[derive(Clone)]
pub struct EditReceipt {
    pub snapshot: EditorSnapshot,
    pub changed: bool,
    pub notice: Option<EditorNotice>,
}

#[derive(Clone)]
pub struct ModeReceipt {
    pub snapshot: EditorSnapshot,
    pub notice: Option<EditorNotice>,
}
