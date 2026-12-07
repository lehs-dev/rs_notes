// SPDX-License-Identifier: GPL-3.0-or-later
//! Single pure Markdown parser and derived-text path (CORE-005).
//! Comrak 1.3.0, no default features; CommonMark plus GFM tables,
//! strikethrough, tasks and autolinks. No rendering, I/O or serialization.
//! A projection is only a candidate for E1: exact literal byte mappings
//! are validated, and unsupported/ambiguous syntax stays protected or Source-only.

use crate::domain::{ByteRange, ProjectionGeneration, validate_body};
use crate::editor::{
    DocumentNode, DocumentProjection, NodeId, NodeKind, SourceMapEntry, SourceRepresentation,
};
use comrak::{
    Arena, Node, Options,
    nodes::{ListType, NodeValue, Sourcepos},
    try_parse_document,
};
use std::cell::Cell;
use unicode_segmentation::UnicodeSegmentation;

mod spans;
use spans::LineIndex;

// Resource limits are parser limits, not storage/body size limits.
// A failure is explicit; the original source remains available.
const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_NODES: usize = 100_000;
const MAX_DEPTH: usize = 128;
const MAX_CANCEL_CHECKS: usize = 4096;
const PREVIEW_GRAPHEMES: usize = 240;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkdownError {
    InvalidBody,
    ResourceLimit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceOnlyReason {
    AmbiguousMapping,
    SharedReference,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DerivedText {
    pub title: Option<String>,
    pub preview: String,
    pub visible_text: String,
}

/// Source is borrowed unchanged; a projection never authorizes a write.
#[allow(
    dead_code,
    reason = "Shared parser result consumed by CORE-010/006/007; exercised by CORE-005 fixtures"
)]
pub(crate) struct ParsedMarkdown<'a> {
    pub source: &'a str,
    pub derived: DerivedText,
    pub projection: Option<DocumentProjection>,
    pub source_only_reason: Option<SourceOnlyReason>,
}

/// Only this module configures the dialect. Advanced extensions remain disabled.
fn options() -> Options<'static> {
    let mut options = Options::default();
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.tasklist = true;
    options.extension.autolink = true;
    options
}

/// Parse without changing input, deriving display text and a conservative
/// source projection in one traversal. Consumers must not substitute an
/// empty result on error or treat a missing projection as an editable one.
#[allow(
    dead_code,
    reason = "CORE-005 owns this entry point; runtime consumers arrive in CORE-010/006/007"
)]
pub(crate) fn parse(
    source: &str,
    generation: ProjectionGeneration,
) -> Result<ParsedMarkdown<'_>, MarkdownError> {
    parse_with_limits(
        source,
        generation,
        MAX_SOURCE_BYTES,
        MAX_NODES,
        MAX_DEPTH,
        MAX_CANCEL_CHECKS,
    )
}

/// Derive catalog/search text without making Rich projection limits a
/// storage or navigation limit. `None` explicitly means no safe summary
/// was available; callers must report the affected note and must not
/// substitute raw Markdown for rendered text (HTML and link destinations
/// would otherwise become searchable). Invalid source remains an error.
pub(crate) fn derive_text(source: &str) -> Result<Option<DerivedText>, MarkdownError> {
    match parse(source, ProjectionGeneration::default()) {
        Ok(parsed) => Ok(Some(parsed.derived)),
        Err(MarkdownError::ResourceLimit) => Ok(None),
        Err(error) => Err(error),
    }
}

fn parse_with_limits(
    source: &str,
    generation: ProjectionGeneration,
    max_bytes: usize,
    max_nodes: usize,
    max_depth: usize,
    max_checks: usize,
) -> Result<ParsedMarkdown<'_>, MarkdownError> {
    validate_body(source).map_err(|_| MarkdownError::InvalidBody)?;
    if source.len() > max_bytes {
        return Err(MarkdownError::ResourceLimit);
    }
    let arena = Arena::new();
    let checks = Cell::new(0_usize);
    let root = try_parse_document(&arena, source, &options(), &|| {
        let count = checks.get().saturating_add(1);
        checks.set(count);
        count > max_checks
    })
    .map_err(|_| MarkdownError::ResourceLimit)?;
    let mut walk = Walk {
        source,
        lines: LineIndex::new(source),
        text: String::new(),
        mapping: Vec::new(),
        protected: Vec::new(),
        reason: None,
        nodes: 0,
        max_nodes,
        max_depth,
        last_source_end: 0,
    };
    let mut blocks = Vec::new();
    let mut previous = 0;
    for child in root.children() {
        let span = walk.span(child.data().sourcepos);
        if let Some(range) = span {
            if range.start < previous {
                walk.fail_mapping(SourceOnlyReason::AmbiguousMapping);
            } else if !source[previous..range.start].trim().is_empty() {
                // Definitions are absent from the AST; do not infer that hidden
                // non-whitespace source can be safely removed or edited.
                walk.fail_mapping(SourceOnlyReason::SharedReference);
            }
            previous = previous.max(range.end);
        }
        if let Some(block) = walk.visit(child, 1, None, false)? {
            blocks.push(block);
        }
    }
    if !source[previous..].trim().is_empty() {
        walk.fail_mapping(SourceOnlyReason::SharedReference);
    }
    let derived = derive(&walk.text);
    let reason = walk.reason;
    let projection = if reason.is_none() {
        Some(DocumentProjection {
            generation,
            blocks,
            protected_ranges: walk.protected,
            visible_text: walk.text,
            mapping: walk.mapping,
        })
    } else {
        None
    };
    Ok(ParsedMarkdown {
        source,
        derived,
        projection,
        source_only_reason: reason,
    })
}

fn derive(text: &str) -> DerivedText {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let title = lines.next().map(str::to_owned);
    let remainder = lines.collect::<Vec<_>>().join(" ");
    let preview = remainder.graphemes(true).take(PREVIEW_GRAPHEMES).collect();
    DerivedText {
        title,
        preview,
        visible_text: text.to_owned(),
    }
}

// Comrak may decode ASCII punctuation escapes and the editor's exact
// whitespace references. Validate every transformation rather than guessing
// an offset or accepting arbitrary HTML/entity interpretation.
fn escaped_segments(raw: &str, visible: &str) -> Option<Vec<(ByteRange, ByteRange)>> {
    let mut decoded = String::with_capacity(raw.len());
    let mut chars = raw.char_indices().peekable();
    let mut segments: Vec<(ByteRange, ByteRange)> = Vec::new();
    let mut escaped = false;
    while let Some((start, ch)) = chars.next() {
        let visible_start = decoded.len();
        let value = if ch == '&' && raw[start..].starts_with("&#32;") {
            for _ in 0..4 {
                chars.next()?;
            }
            escaped = true;
            ' '
        } else if ch == '&' && raw[start..].starts_with("&#9;") {
            for _ in 0..3 {
                chars.next()?;
            }
            escaped = true;
            '\t'
        } else if ch == '\\'
            && chars
                .peek()
                .is_some_and(|(_, ch)| ch.is_ascii_punctuation())
        {
            escaped = true;
            chars.next()?.1
        } else {
            ch
        };
        decoded.push(value);
        let end = chars.peek().map_or(raw.len(), |(offset, _)| *offset);
        let source = ByteRange { start, end };
        let text = ByteRange {
            start: visible_start,
            end: decoded.len(),
        };
        if let Some((previous_raw, previous_text)) = segments.last_mut()
            && previous_raw.end == source.start
            && previous_text.end == text.start
            && previous_raw.end - previous_raw.start == previous_text.end - previous_text.start
            && source.end - source.start == text.end - text.start
        {
            previous_raw.end = source.end;
            previous_text.end = text.end;
        } else {
            segments.push((source, text));
            if segments.len() > MAX_NODES {
                return None;
            }
        }
    }
    (escaped && decoded == visible).then_some(segments)
}

struct Walk<'a> {
    source: &'a str,
    lines: LineIndex,
    text: String,
    mapping: Vec<SourceMapEntry>,
    protected: Vec<ByteRange>,
    reason: Option<SourceOnlyReason>,
    nodes: usize,
    max_nodes: usize,
    max_depth: usize,
    last_source_end: usize,
}

impl Walk<'_> {
    fn fail_mapping(&mut self, reason: SourceOnlyReason) {
        self.reason.get_or_insert(reason);
    }

    fn span(&self, position: Sourcepos) -> Option<ByteRange> {
        self.lines.range(self.source, position)
    }

    fn append(&mut self, text: &str, source: Option<ByteRange>) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        let representation = match source {
            Some(range)
                if self.source.get(range.start..range.end) == Some(text)
                    && range.start >= self.last_source_end =>
            {
                self.last_source_end = range.end;
                SourceRepresentation::Source(range)
            }
            Some(range) if range.start >= self.last_source_end => {
                if let Some(segments) = escaped_segments(&self.source[range.start..range.end], text)
                {
                    // Every decoded escape maps to its full raw token; ordinary
                    // neighboring UTF-8 bytes remain independently editable.
                    for (raw, visible) in segments {
                        self.mapping.push(SourceMapEntry {
                            visible: ByteRange {
                                start: start + visible.start,
                                end: start + visible.end,
                            },
                            representation: SourceRepresentation::Source(ByteRange {
                                start: range.start + raw.start,
                                end: range.start + raw.end,
                            }),
                        });
                    }
                    self.last_source_end = range.end;
                    return;
                }
                self.fail_mapping(SourceOnlyReason::AmbiguousMapping);
                SourceRepresentation::Generated
            }
            Some(_) => {
                self.fail_mapping(SourceOnlyReason::AmbiguousMapping);
                SourceRepresentation::Generated
            }
            None => SourceRepresentation::Generated,
        };
        self.mapping.push(SourceMapEntry {
            visible: ByteRange {
                start,
                end: self.text.len(),
            },
            representation,
        });
    }

    fn line_break(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.append("\n", None);
        }
    }

    fn visit(
        &mut self,
        node: Node<'_>,
        depth: usize,
        parent: Option<ByteRange>,
        inherited_protection: bool,
    ) -> Result<Option<DocumentNode>, MarkdownError> {
        self.nodes = self
            .nodes
            .checked_add(1)
            .ok_or(MarkdownError::ResourceLimit)?;
        if self.nodes > self.max_nodes || depth > self.max_depth {
            return Err(MarkdownError::ResourceLimit);
        }
        let id = NodeId(self.nodes as u64);
        let data = node.data();
        let span = match &data.value {
            NodeValue::SoftBreak => self.lines.break_range(self.source, data.sourcepos, false),
            NodeValue::LineBreak => self.lines.break_range(self.source, data.sourcepos, true),
            _ => self.span(data.sourcepos),
        };
        if !inherited_protection {
            match span {
                Some(range)
                    if parent.is_none_or(|p| p.start <= range.start && range.end <= p.end) => {}
                _ => self.fail_mapping(SourceOnlyReason::AmbiguousMapping),
            }
        }
        let value = &data.value;
        let kind = match value {
            NodeValue::Paragraph => NodeKind::Paragraph,
            NodeValue::Heading(h) => NodeKind::Heading(h.level),
            NodeValue::List(list) => NodeKind::List {
                ordered: list.list_type == ListType::Ordered,
                start: (list.list_type == ListType::Ordered).then_some(list.start as u64),
            },
            NodeValue::Item(_) => NodeKind::ListItem { task: None },
            NodeValue::TaskItem(task) => NodeKind::ListItem {
                task: Some(task.symbol.is_some()),
            },
            NodeValue::BlockQuote => NodeKind::Quote,
            NodeValue::ThematicBreak(_) => NodeKind::Rule,
            NodeValue::CodeBlock(_) => NodeKind::CodeBlock,
            NodeValue::Text(_) => NodeKind::Text,
            NodeValue::Emph(_) => NodeKind::Emphasis,
            NodeValue::Strong(_) => NodeKind::Strong,
            NodeValue::Strikethrough(_) => NodeKind::Strike,
            NodeValue::Code(_) => NodeKind::Code,
            NodeValue::Link(link) => NodeKind::Link {
                target: link.url.clone(),
            },
            NodeValue::Image(link) => NodeKind::Image {
                target: link.url.clone(),
            },
            NodeValue::SoftBreak | NodeValue::LineBreak => NodeKind::Break,
            _ => NodeKind::Opaque,
        };
        let protected = matches!(value, NodeValue::Heading(h) if h.level > 3)
            || matches!(
                value,
                NodeValue::CodeBlock(_)
                    | NodeValue::HtmlBlock(_)
                    | NodeValue::HtmlInline(_)
                    | NodeValue::Image(_)
                    | NodeValue::Table(_)
            )
            || matches!(kind, NodeKind::Opaque);
        if matches!(value, NodeValue::Link(_)) && !inherited_protection {
            let inline = span
                .and_then(|r| self.source.get(r.start..r.end))
                .is_some_and(|s| s.starts_with('[') && s.contains("](") && s.ends_with(')'));
            if !inline {
                // Includes reference definitions and generated autolinks.
                // Derivation still uses the true parser label, never destination.
                self.fail_mapping(SourceOnlyReason::SharedReference);
            }
        }
        if protected
            && !inherited_protection
            && let Some(range) = span
        {
            self.protected.push(range);
        }
        let opaque = inherited_protection || protected;
        let mut children = Vec::new();
        let mut last_child_end = span.map_or(0, |r| r.start);
        match value {
            NodeValue::Text(text) => self.append(text, if opaque { None } else { span }),
            NodeValue::Code(code) => {
                let content = span.and_then(|range| {
                    let start = range.start.checked_add(code.num_backticks)?;
                    let end = range.end.checked_sub(code.num_backticks)?;
                    let result = ByteRange { start, end };
                    result.is_valid_for(self.source).then_some(result)
                });
                if !opaque && content.is_none() {
                    self.fail_mapping(SourceOnlyReason::AmbiguousMapping);
                }
                self.append(&code.literal, if opaque { None } else { content });
            }
            NodeValue::CodeBlock(code) => self.append(&code.literal, None),
            NodeValue::SoftBreak | NodeValue::LineBreak => {
                if let Some(range) =
                    span.filter(|range| !opaque && range.start >= self.last_source_end)
                {
                    let start = self.text.len();
                    self.text.push('\n');
                    self.mapping.push(SourceMapEntry {
                        visible: ByteRange {
                            start,
                            end: self.text.len(),
                        },
                        representation: SourceRepresentation::Source(range),
                    });
                    self.last_source_end = range.end;
                } else {
                    if !opaque {
                        self.fail_mapping(SourceOnlyReason::AmbiguousMapping);
                    }
                    self.append("\n", None);
                }
            }
            NodeValue::HtmlBlock(_)
            | NodeValue::HtmlInline(_)
            | NodeValue::ThematicBreak(_)
            | NodeValue::FrontMatter(_) => {}
            _ => {
                for child in node.children() {
                    if !opaque && let Some(range) = self.span(child.data().sourcepos) {
                        if range.start < last_child_end {
                            self.fail_mapping(SourceOnlyReason::AmbiguousMapping);
                        }
                        last_child_end = last_child_end.max(range.end);
                    }
                    if let Some(projected) = self.visit(child, depth + 1, span, opaque)? {
                        children.push(projected);
                    }
                }
            }
        }
        if matches!(
            value,
            NodeValue::Paragraph
                | NodeValue::Heading(_)
                | NodeValue::Item(_)
                | NodeValue::TaskItem(_)
                | NodeValue::BlockQuote
                | NodeValue::CodeBlock(_)
                | NodeValue::ThematicBreak(_)
                | NodeValue::HtmlBlock(_)
                | NodeValue::TableRow(_)
                | NodeValue::Table(_)
        ) {
            self.line_break();
        }
        if matches!(value, NodeValue::TableCell) && !self.text.ends_with([' ', '\n']) {
            self.append(" ", None);
        }
        // Opaque descendants contribute derived text only. Their entire
        // enclosing source range is preserved, not reconstructed.
        if inherited_protection {
            return Ok(None);
        }
        Ok(span.map(|source| DocumentNode {
            id,
            kind,
            source,
            children,
        }))
    }
}

#[cfg(test)]
mod tests;
