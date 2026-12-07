// SPDX-License-Identifier: GPL-3.0-or-later
use super::mapping::{copy_envelope, intersects, nodes, to_source};
use super::{
    BlockStyle, ByteRange, DocumentNode, DocumentProjection, EditOperation, Mark, NodeKind,
};
use crate::api::ErrorCode;
use std::collections::BTreeSet;
use unicode_segmentation::UnicodeSegmentation;

pub(super) struct Patch {
    pub range: ByteRange,
    pub affected: ByteRange,
    pub replacement: String,
    pub expected_visible: Option<String>,
    pub required_kind: Option<(u8, u64)>,
    pub required_link_target: Option<String>,
    pub preserve_ancestors: bool,
    pub permit_new_protection: bool,
    pub projected_caret: Option<usize>,
}

impl Patch {
    pub fn new(range: ByteRange, replacement: String) -> Self {
        Self {
            range,
            affected: range,
            replacement,
            expected_visible: None,
            required_kind: None,
            required_link_target: None,
            preserve_ancestors: false,
            permit_new_protection: false,
            projected_caret: None,
        }
    }

    pub fn candidate(&self, source: &str) -> Result<String, ErrorCode> {
        if !self.range.is_valid_for(source) {
            return Err(ErrorCode::InvalidSelection);
        }
        let mut candidate = source.to_owned();
        candidate.replace_range(self.range.start..self.range.end, &self.replacement);
        Ok(candidate)
    }

    pub fn caret(&self) -> usize {
        self.range.start.saturating_add(self.replacement.len())
    }
}

pub(super) fn literal(text: &str) -> String {
    literal_edges(text, false, false)
}

fn literal_edges(text: &str, leading: bool, trailing: bool) -> String {
    let mut escaped = String::new();
    // CommonMark strips whitespace at paragraph boundaries and disallows it
    // next to emphasis delimiters. A typed space is still committed input:
    // preserve fragment-edge whitespace using exact numeric references.
    // Interior spaces keep their readable Markdown spelling.
    let leading_end = text.len() - text.trim_start_matches([' ', '\t']).len();
    let trailing_start = text.trim_end_matches([' ', '\t']).len();
    for (at, ch) in text.char_indices() {
        if (leading && at < leading_end) || (trailing && at >= trailing_start) {
            match ch {
                ' ' => {
                    escaped.push_str("&#32;");
                    continue;
                }
                '\t' => {
                    escaped.push_str("&#9;");
                    continue;
                }
                _ => {}
            }
        }
        if matches!(
            ch,
            '\\' | '`'
                | '*'
                | '_'
                | '['
                | ']'
                | '<'
                | '>'
                | '#'
                | '+'
                | '-'
                | '.'
                | '!'
                | '|'
                | '~'
                | '&'
        ) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

fn wrap(text: &str, mark: Mark) -> String {
    let delimiter = match mark {
        Mark::Bold => "**",
        Mark::Italic => "*",
        Mark::Strike => "~~",
        Mark::Code => {
            let mut max = 0;
            let mut run = 0;
            for ch in text.chars() {
                if ch == '`' {
                    run += 1;
                    max = max.max(run);
                } else {
                    run = 0;
                }
            }
            let fence = "`".repeat(max + 1);
            if text.starts_with('`')
                || text.ends_with('`')
                || (text.starts_with(' ')
                    && text.ends_with(' ')
                    && !text.chars().all(|ch| ch == ' '))
            {
                return format!("{fence} {text} {fence}");
            }
            return format!("{fence}{text}{fence}");
        }
    };
    format!("{delimiter}{text}{delimiter}")
}

fn mark_kind(mark: Mark) -> u8 {
    match mark {
        Mark::Bold => 10,
        Mark::Italic => 9,
        Mark::Strike => 11,
        Mark::Code => 12,
    }
}

fn kind_key(kind: &NodeKind) -> (u8, u64, Option<&str>) {
    match kind {
        NodeKind::Paragraph => (1, 0, None),
        NodeKind::Heading(level) => (2, u64::from(*level), None),
        NodeKind::List { ordered, start } => {
            (3, if *ordered { start.unwrap_or(1) } else { 0 }, None)
        }
        NodeKind::ListItem { task } => (
            4,
            match task {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            },
            None,
        ),
        NodeKind::Quote => (5, 0, None),
        NodeKind::Rule => (6, 0, None),
        NodeKind::CodeBlock => (7, 0, None),
        NodeKind::Text => (8, 0, None),
        NodeKind::Emphasis => (9, 0, None),
        NodeKind::Strong => (10, 0, None),
        NodeKind::Strike => (11, 0, None),
        NodeKind::Code => (12, 0, None),
        NodeKind::Link { target } => (13, 0, Some(target)),
        NodeKind::Image { target } => (14, 0, Some(target)),
        NodeKind::Break => (15, 0, None),
        NodeKind::Opaque => (16, 0, None),
    }
}

fn visible_replacement(text: &str, range: ByteRange, replacement: &str) -> String {
    let mut result = text.to_owned();
    result.replace_range(range.start..range.end, replacement);
    result
}

fn contains(outer: ByteRange, inner: ByteRange) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

fn line_range(body: &str, range: ByteRange) -> Result<ByteRange, ErrorCode> {
    let start = body[..range.start].rfind(['\n', '\r']).map_or(0, |i| i + 1);
    let end = body[range.end..]
        .find(['\n', '\r'])
        .map_or(body.len(), |i| range.end + i);
    if body[start..end].contains(['\n', '\r']) {
        return Err(ErrorCode::UnsupportedEdit);
    }
    Ok(ByteRange { start, end })
}

/// Return indentation, marker end, and task marker byte (if any).
/// Used only after validating a parser node of the corresponding kind.
fn prefix(line: &str) -> (usize, usize, Option<usize>) {
    let indent = line.bytes().take_while(|b| *b == b' ').count();
    let rest = &line[indent..];
    let bytes = rest.as_bytes();
    let marker = if rest.starts_with("- ")
        || rest.starts_with("+ ")
        || rest.starts_with("* ")
        || rest.starts_with("> ")
    {
        2
    } else {
        let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        let hashes = bytes.iter().take_while(|b| **b == b'#').count();
        if digits > 0
            && bytes.get(digits).is_some_and(|b| matches!(b, b'.' | b')'))
            && bytes.get(digits + 1) == Some(&b' ')
        {
            digits + 2
        } else if (1..=6).contains(&hashes) && bytes.get(hashes) == Some(&b' ') {
            hashes + 1
        } else {
            0
        }
    };
    let task = if marker != 0
        && rest
            .get(marker..marker + 4)
            .is_some_and(|s| matches!(s, "[ ] " | "[x] " | "[X] "))
    {
        Some(indent + marker + 1)
    } else {
        None
    };
    (
        indent,
        indent + marker + if task.is_some() { 4 } else { 0 },
        task,
    )
}

fn enclosing(projection: &DocumentProjection, raw: ByteRange, kind: u8) -> Option<&DocumentNode> {
    nodes(&projection.blocks)
        .filter(|node| kind_key(&node.kind).0 == kind && contains(node.source, raw))
        .min_by_key(|node| node.source.end - node.source.start)
}

// A structural operation may split or join the enclosing top-level
// containers. Include precisely those touching the patch; the source patch
// itself remains minimal and protected spans remain individually checked.
fn structural_scope(projection: &DocumentProjection, patch: ByteRange) -> ByteRange {
    let mut affected = patch;
    for node in &projection.blocks {
        if node.source.start <= patch.end && patch.start <= node.source.end {
            affected.start = affected.start.min(node.source.start);
            affected.end = affected.end.max(node.source.end);
        }
    }
    affected
}

fn style_prefix(style: BlockStyle) -> &'static str {
    match style {
        BlockStyle::Paragraph => "",
        BlockStyle::H1 => "# ",
        BlockStyle::H2 => "## ",
        BlockStyle::H3 => "### ",
        BlockStyle::Quote => "> ",
        BlockStyle::OrderedList => "1. ",
        BlockStyle::UnorderedList => "- ",
        BlockStyle::Checklist => "- [ ] ",
    }
}

fn style_kind(style: BlockStyle) -> (u8, u64) {
    match style {
        BlockStyle::Paragraph => (1, 0),
        BlockStyle::H1 => (2, 1),
        BlockStyle::H2 => (2, 2),
        BlockStyle::H3 => (2, 3),
        BlockStyle::Quote => (5, 0),
        BlockStyle::OrderedList => (3, 1),
        BlockStyle::UnorderedList => (3, 0),
        BlockStyle::Checklist => (4, 1),
    }
}

// A selection can cover several simple top-level blocks. Apply one logical
// transaction while retaining their intervening whitespace and line endings.
fn format_multiple_blocks(
    body: &str,
    projection: &DocumentProjection,
    raw: ByteRange,
    style: BlockStyle,
) -> Result<Patch, ErrorCode> {
    let mut edits = Vec::new();
    for node in &projection.blocks {
        if !intersects(raw, node.source) {
            continue;
        }
        if !matches!(
            node.kind,
            NodeKind::Paragraph | NodeKind::Heading(1..=3) | NodeKind::Quote
        ) {
            return Err(ErrorCode::UnsupportedEdit);
        }
        let line = line_range(body, node.source)?;
        let text = &body[line.start..line.end];
        let (indent, marker, _) = prefix(text);
        let content = if matches!(node.kind, NodeKind::Paragraph) {
            indent
        } else {
            marker
        };
        edits.push((
            line,
            format!(
                "{}{}{}",
                &text[..indent],
                style_prefix(style),
                &text[content..]
            ),
        ));
    }
    let (first, _) = edits.first().ok_or(ErrorCode::InvalidSelection)?;
    let (last, _) = edits.last().ok_or(ErrorCode::InvalidSelection)?;
    let range = ByteRange {
        start: first.start,
        end: last.end,
    };
    if projection
        .protected_ranges
        .iter()
        .any(|protected| intersects(range, *protected))
    {
        return Err(ErrorCode::ProtectedRange);
    }
    let mut replacement = body[range.start..range.end].to_owned();
    for (line, text) in edits.iter().rev() {
        replacement.replace_range(line.start - range.start..line.end - range.start, text);
    }
    let mut patch = Patch::new(range, replacement);
    patch.expected_visible = Some(projection.visible_text.clone());
    patch.required_kind = Some(style_kind(style));
    Ok(patch)
}

fn safe_target(target: &str) -> bool {
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| target.starts_with(scheme) && target.len() > scheme.len())
        && !target
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '<' | '>' | '\\'))
}

// A mixed selection is formatted as a single logical transaction, using
// individually verified raw runs. Existing wrappers and whitespace at their
// boundaries are retained. Reject ambiguous nesting rather than flatten it.
fn mixed_mark_patch(
    body: &str,
    projection: &DocumentProjection,
    selected: ByteRange,
    mark: Mark,
    enabled: bool,
) -> Result<Patch, ErrorCode> {
    let envelope = copy_envelope(body, projection, selected)?;
    let kind = mark_kind(mark);
    let mut runs: Vec<(ByteRange, ByteRange, Option<super::NodeId>)> = Vec::new();
    for entry in &projection.mapping {
        let range = ByteRange {
            start: entry.visible.start.max(selected.start),
            end: entry.visible.end.min(selected.end),
        };
        if range.start >= range.end {
            continue;
        }
        let visible = &projection.visible_text[range.start..range.end];
        if !matches!(entry.representation, super::SourceRepresentation::Source(_)) {
            if visible.chars().all(char::is_whitespace) {
                continue;
            }
            return Err(ErrorCode::ProtectedRange);
        }
        let raw = to_source(body, projection, range)?;
        let owner = enclosing(projection, raw, kind).map(|node| node.id);
        if owner.is_some() == enabled {
            continue;
        }
        if let Some((prior, prior_raw, prior_owner)) = runs.last_mut()
            && prior.end == range.start
            && prior_raw.end == raw.start
            && *prior_owner == owner
        {
            prior.end = range.end;
            prior_raw.end = raw.end;
        } else {
            runs.push((range, raw, owner));
            if runs.len() > 128 {
                return Err(ErrorCode::UnsupportedEdit);
            }
        }
    }
    let mut candidate = body.to_owned();
    let mut parsed = projection.clone();
    let operation = EditOperation::SetInlineMark { mark, enabled };
    for (mut range, _, _) in runs.into_iter().rev() {
        if enabled {
            let text = &parsed.visible_text[range.start..range.end];
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            range.start += text.len() - text.trim_start().len();
            range.end = range.start + trimmed.len();
        }
        // Guard the non-recursive path and validate each candidate before
        // applying the next one. Formatting must not change visible offsets.
        to_source(&candidate, &parsed, range)?;
        let patch = rich_patch(&candidate, &parsed, range, &operation, &[])?;
        let updated = patch.candidate(&candidate)?;
        if updated == candidate {
            return Err(ErrorCode::UnsupportedEdit);
        }
        let next = super::paragraphs::parse(&updated, projection.generation)
            .ok_or(ErrorCode::UnsupportedEdit)?;
        verify(&candidate, &parsed, &updated, &next, &patch)?;
        if next.visible_text != projection.visible_text {
            return Err(ErrorCode::UnsupportedEdit);
        }
        candidate = updated;
        parsed = next;
    }
    // Confirm the requested mark state across every selected non-space span.
    for entry in &parsed.mapping {
        let range = ByteRange {
            start: selected.start.max(entry.visible.start),
            end: selected.end.min(entry.visible.end),
        };
        if range.start >= range.end
            || parsed.visible_text[range.start..range.end]
                .trim()
                .is_empty()
        {
            continue;
        }
        let raw = to_source(&candidate, &parsed, range)?;
        if enclosing(&parsed, raw, kind).is_some() != enabled {
            return Err(ErrorCode::UnsupportedEdit);
        }
    }
    if candidate == body {
        return Ok(Patch::new(
            envelope,
            body[envelope.start..envelope.end].to_owned(),
        ));
    }
    // The sub-patches were each checked. Reduce the resulting diff to its
    // common UTF-8 prefix/suffix, keeping all bytes outside it identical.
    let mut start = body
        .bytes()
        .zip(candidate.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !body.is_char_boundary(start) || !candidate.is_char_boundary(start) {
        start -= 1;
    }
    let mut suffix = body[start..]
        .bytes()
        .rev()
        .zip(candidate[start..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !body.is_char_boundary(body.len() - suffix)
        || !candidate.is_char_boundary(candidate.len() - suffix)
    {
        suffix -= 1;
    }
    let range = ByteRange {
        start,
        end: body.len() - suffix,
    };
    let mut patch = Patch::new(range, candidate[start..candidate.len() - suffix].to_owned());
    patch.expected_visible = Some(projection.visible_text.clone());
    Ok(patch)
}

pub(super) fn rich_patch(
    body: &str,
    projection: &DocumentProjection,
    selected: ByteRange,
    operation: &EditOperation,
    marks: &[Mark],
) -> Result<Patch, ErrorCode> {
    let visible = &projection.visible_text;
    if !selected.is_valid_for(visible) {
        return Err(ErrorCode::InvalidSelection);
    }
    if let EditOperation::ToggleTask { node_id } = operation {
        let node = nodes(&projection.blocks)
            .find(|node| node.id == *node_id)
            .ok_or(ErrorCode::StaleProjection)?;
        let NodeKind::ListItem {
            task: Some(checked),
        } = node.kind
        else {
            return Err(ErrorCode::UnsupportedEdit);
        };
        let raw_line = line_range(
            body,
            ByteRange {
                start: node.source.start,
                end: node.source.start,
            },
        )?;
        let (_, _, marker) = prefix(&body[raw_line.start..raw_line.end]);
        let index = raw_line.start + marker.ok_or(ErrorCode::UnsupportedEdit)?;
        let mut patch = Patch::new(
            ByteRange {
                start: index,
                end: index + 1,
            },
            if checked { " ".into() } else { "x".into() },
        );
        if projection
            .protected_ranges
            .iter()
            .any(|range| intersects(patch.range, *range))
        {
            return Err(ErrorCode::ProtectedRange);
        }
        patch.affected = node.source;
        patch.expected_visible = Some(visible.clone());
        patch.required_kind = Some((4, if checked { 1 } else { 2 }));
        return Ok(patch);
    }
    let raw = if matches!(operation, EditOperation::SetBlockStyle { .. }) {
        copy_envelope(body, projection, selected)?
    } else {
        match to_source(body, projection, selected) {
            Ok(raw) => raw,
            Err(code @ (ErrorCode::UnsupportedEdit | ErrorCode::ProtectedRange)) => {
                if let EditOperation::SetInlineMark { mark, enabled } = operation {
                    return mixed_mark_patch(body, projection, selected, *mark, *enabled);
                }
                return Err(code);
            }
            Err(code) => return Err(code),
        }
    };
    let selection = &visible[selected.start..selected.end];
    let mut patch = match operation {
        EditOperation::InsertText { text } => {
            let code = enclosing(projection, raw, 12);
            let mut replacement = if code.is_some() {
                text.clone()
            } else {
                let mut leading = visible[..selected.start]
                    .rsplit('\n')
                    .next()
                    .is_none_or(|line| line.trim_matches([' ', '\t']).is_empty());
                let mut trailing = visible[selected.end..]
                    .split('\n')
                    .next()
                    .is_none_or(|line| line.trim_matches([' ', '\t']).is_empty());
                // Whitespace inside a line is ordinary literal Markdown.
                // Only an actual paragraph/inline boundary needs protection.
                for kind in [9, 10, 11, 13] {
                    if let Some(node) = enclosing(projection, raw, kind) {
                        let mut spans = projection.mapping.iter().filter_map(|entry| {
                            if let super::SourceRepresentation::Source(span) = entry.representation
                                && contains(node.source, span)
                            {
                                Some(span)
                            } else {
                                None
                            }
                        });
                        if let Some(first) = spans.next() {
                            let last = spans.next_back().unwrap_or(first);
                            leading |= raw.start == first.start;
                            trailing |= raw.end == last.end;
                        }
                    }
                }
                if marks.iter().any(|mark| {
                    *mark != Mark::Code && enclosing(projection, raw, mark_kind(*mark)).is_none()
                }) {
                    leading = true;
                    trailing = true;
                }
                literal_edges(text, leading, trailing)
            };
            if code.is_none() && marks.contains(&Mark::Code) {
                replacement = wrap(text, Mark::Code);
            }
            for &mark in marks.iter().filter(|mark| **mark != Mark::Code) {
                if enclosing(projection, raw, mark_kind(mark)).is_none() {
                    replacement = wrap(&replacement, mark);
                }
            }
            let mut patch = Patch::new(raw, replacement);
            patch.preserve_ancestors = !text.contains(['\r', '\n']);
            patch.expected_visible = Some(visible_replacement(visible, selected, text));
            patch
        }
        EditOperation::PasteMarkdown { text } => {
            let mut patch = Patch::new(raw, text.clone());
            patch.permit_new_protection = true;
            patch
        }
        EditOperation::DeleteSelection => {
            let mut patch = Patch::new(raw, String::new());
            patch.preserve_ancestors = true;
            patch.expected_visible = Some(visible_replacement(visible, selected, ""));
            patch
        }
        EditOperation::SetInlineMark { mark, enabled } => {
            let kind = mark_kind(*mark);
            if let Some(node) = enclosing(projection, raw, kind) {
                if *enabled {
                    return Ok(Patch::new(raw, body[raw.start..raw.end].to_owned()));
                }
                if node
                    .children
                    .iter()
                    .any(|child| !matches!(child.kind, NodeKind::Text))
                {
                    return Err(ErrorCode::UnsupportedEdit);
                }
                // Split a simple marked span around the selected literal range.
                // Refuse nested/ambiguous delimiters instead of flattening them.
                let whole = &body[node.source.start..node.source.end];
                let delimiter = match mark {
                    Mark::Bold | Mark::Strike => 2,
                    Mark::Italic => 1,
                    Mark::Code => whole.bytes().take_while(|b| *b == b'`').count(),
                };
                let start = node.source.start + delimiter;
                let end = node
                    .source
                    .end
                    .checked_sub(delimiter)
                    .ok_or(ErrorCode::UnsupportedEdit)?;
                if start > raw.start
                    || raw.end > end
                    || !body.is_char_boundary(start)
                    || !body.is_char_boundary(end)
                {
                    return Err(ErrorCode::UnsupportedEdit);
                }
                let before = &body[start..raw.start];
                let after = &body[raw.end..end];
                let mut replacement = String::new();
                if !before.is_empty() {
                    replacement.push_str(&wrap(before, *mark));
                }
                // The unmarked run may become a paragraph boundary or sit
                // beside another delimiter. Keep its visible edge whitespace
                // just as an ordinary Rich insertion does.
                replacement.push_str(&literal_edges(selection, true, true));
                if !after.is_empty() {
                    replacement.push_str(&wrap(after, *mark));
                }
                let mut patch = Patch::new(node.source, replacement);
                patch.expected_visible = Some(visible.clone());
                patch
            } else if *enabled {
                let content = if *mark == Mark::Code {
                    selection
                } else {
                    &body[raw.start..raw.end]
                };
                let mut patch = Patch::new(raw, wrap(content, *mark));
                patch.expected_visible = Some(visible.clone());
                patch.required_kind = Some((kind, 0));
                patch
            } else {
                Patch::new(raw, body[raw.start..raw.end].to_owned())
            }
        }
        EditOperation::SetBlockStyle { style } => {
            if line_range(body, raw).is_err() {
                return format_multiple_blocks(body, projection, raw, *style);
            }
            let line = line_range(body, raw)?;
            let old = &body[line.start..line.end];
            let (indent, end, _) = prefix(old);
            let structural = enclosing(projection, raw, 2).is_some()
                || enclosing(projection, raw, 4).is_some()
                || enclosing(projection, raw, 5).is_some();
            let end = if structural { end } else { indent };
            let content = &old[end..];
            let marker = style_prefix(*style);
            let mut patch = Patch::new(line, format!("{}{marker}{content}", &old[..indent]));
            patch.expected_visible = Some(visible.clone());
            patch.required_kind = Some(style_kind(*style));
            patch
        }
        EditOperation::SplitBlock => {
            let line = line_range(body, raw)?;
            let old = &body[line.start..line.end];
            let (indent, marker_end, task) = prefix(old);
            let item = enclosing(projection, raw, 4);
            if item.is_some() && old[marker_end..].trim().is_empty() {
                let mut patch = Patch::new(line, String::new());
                patch.affected = structural_scope(projection, line);
                patch.expected_visible = Some(visible.clone());
                patch
            } else {
                let replacement = if item.is_some() {
                    if task.is_some() {
                        format!("\n{}- [ ] ", &old[..indent])
                    } else if old[indent..marker_end]
                        .bytes()
                        .next()
                        .is_some_and(|b| b.is_ascii_digit())
                    {
                        let marker = &old[indent..marker_end];
                        let digits = marker.bytes().take_while(|b| b.is_ascii_digit()).count();
                        let number = marker[..digits]
                            .parse::<u64>()
                            .ok()
                            .and_then(|value| value.checked_add(1))
                            .filter(|value| *value <= 999_999_999)
                            .ok_or(ErrorCode::UnsupportedEdit)?;
                        format!("\n{}{number}. ", &old[..indent])
                    } else {
                        format!("\n{}", &old[..marker_end])
                    }
                } else if enclosing(projection, raw, 5).is_some() {
                    format!("\n{}> ", &old[..indent])
                } else {
                    "\n\n".into()
                };
                let mut patch = Patch::new(raw, replacement);
                patch.affected = line;
                patch.expected_visible = Some(visible_replacement(visible, selected, "\n"));
                patch
            }
        }
        EditOperation::MergeBackward => {
            if selected.start != selected.end {
                let mut patch = Patch::new(raw, String::new());
                patch.expected_visible = Some(visible_replacement(visible, selected, ""));
                patch
            } else if selected.start == 0 {
                Patch::new(raw, String::new())
            } else {
                let previous = visible[..selected.start]
                    .grapheme_indices(true)
                    .next_back()
                    .map(|(start, _)| start)
                    .ok_or(ErrorCode::InvalidSelection)?;
                let removed = ByteRange {
                    start: previous,
                    end: selected.start,
                };
                let raw_removed = if let Ok(range) = to_source(body, projection, removed) {
                    range
                } else if &visible[previous..selected.start] == "\n" {
                    let left = to_source(
                        body,
                        projection,
                        ByteRange {
                            start: previous,
                            end: previous,
                        },
                    )?;
                    let right = to_source(
                        body,
                        projection,
                        ByteRange {
                            start: selected.start,
                            end: selected.start,
                        },
                    )?;
                    ByteRange {
                        start: left.end,
                        end: right.start,
                    }
                } else {
                    return Err(ErrorCode::UnsupportedEdit);
                };
                let mut patch = Patch::new(raw_removed, String::new());
                if &visible[previous..selected.start] == "\n" {
                    patch.affected = structural_scope(projection, raw_removed);
                }
                patch.expected_visible = Some(visible_replacement(visible, removed, ""));
                patch
            }
        }
        EditOperation::Indent | EditOperation::Outdent => {
            let item = enclosing(projection, raw, 4).ok_or(ErrorCode::UnsupportedEdit)?;
            let line = line_range(body, raw)?;
            if item.source.start < line.start || item.source.end > line.end {
                return Err(ErrorCode::UnsupportedEdit);
            }
            let old = &body[line.start..line.end];
            let (indent, _, _) = prefix(old);
            let previous = body[..line.start]
                .trim_end_matches(['\r', '\n'])
                .rsplit(['\r', '\n'])
                .next()
                .unwrap_or("");
            let (previous_indent, previous_marker, previous_task) = prefix(previous);
            let previous_marker = previous_marker - if previous_task.is_some() { 4 } else { 0 };
            let replacement = if matches!(operation, EditOperation::Indent) {
                if previous_marker <= previous_indent || previous_indent > indent {
                    return Err(ErrorCode::UnsupportedEdit);
                }
                format!("{}{}", " ".repeat(previous_marker - previous_indent), old)
            } else {
                if indent == 0 {
                    return Err(ErrorCode::UnsupportedEdit);
                }
                old[indent.min(2)..].to_owned()
            };
            let mut patch = Patch::new(line, replacement);
            // Include the outer list, not only an inner item/list.
            patch.affected = structural_scope(projection, line);
            patch.expected_visible = Some(visible.clone());
            patch.required_kind = Some((
                4,
                match item.kind {
                    NodeKind::ListItem { task: Some(false) } => 1,
                    NodeKind::ListItem { task: Some(true) } => 2,
                    _ => 0,
                },
            ));
            patch
        }
        EditOperation::InsertRule => {
            if selected.start != selected.end {
                return Err(ErrorCode::UnsupportedEdit);
            }
            let mut patch = Patch::new(raw, "\n\n---\n\n".into());
            patch.affected = structural_scope(projection, raw);
            patch.required_kind = Some((6, 0));
            let separator =
                if selected.start == 0 || selected.start >= visible.trim_end_matches('\n').len() {
                    ""
                } else {
                    "\n"
                };
            patch.expected_visible = Some(visible_replacement(visible, selected, separator));
            patch
        }
        EditOperation::SetLink { label, target } => {
            if label.is_empty() || !safe_target(target) || label.contains(['\r', '\n']) {
                return Err(ErrorCode::UnsupportedEdit);
            }
            let existing = enclosing(projection, raw, 13);
            let range = existing.map_or(raw, |node| node.source);
            let replace_visible = if let Some(node) = existing {
                let mut bounds = projection.mapping.iter().filter_map(|entry| {
                    if let super::SourceRepresentation::Source(span) = entry.representation
                        && contains(node.source, span)
                    {
                        Some(entry.visible)
                    } else {
                        None
                    }
                });
                let first = bounds.next().ok_or(ErrorCode::UnsupportedEdit)?;
                let last = bounds.next_back().unwrap_or(first);
                ByteRange {
                    start: first.start,
                    end: last.end,
                }
            } else {
                selected
            };
            // Entity-looking characters in a destination must remain literal.
            let encoded_target = target.replace('&', "&amp;");
            let mut patch =
                Patch::new(range, format!("[{}](<{}>)", literal(label), encoded_target));
            patch.required_kind = Some((13, 0));
            patch.required_link_target = Some(target.clone());
            patch.expected_visible = Some(visible_replacement(visible, replace_visible, label));
            patch
        }
        EditOperation::RemoveLink => {
            let node = enclosing(projection, raw, 13).ok_or(ErrorCode::UnsupportedEdit)?;
            let label = node
                .children
                .first()
                .zip(node.children.last())
                .map(|(first, last)| ByteRange {
                    start: first.source.start,
                    end: last.source.end,
                })
                .ok_or(ErrorCode::UnsupportedEdit)?;
            if !label.is_valid_for(body) || !contains(node.source, label) {
                return Err(ErrorCode::UnsupportedEdit);
            }
            let mut patch = Patch::new(node.source, body[label.start..label.end].to_owned());
            patch.expected_visible = Some(visible.clone());
            patch
        }
        EditOperation::ReplaceSource { .. } | EditOperation::ToggleTask { .. } => {
            return Err(ErrorCode::UnsupportedEdit);
        }
    };
    if projection
        .protected_ranges
        .iter()
        .any(|range| intersects(patch.range, *range))
    {
        return Err(ErrorCode::ProtectedRange);
    }
    if patch.range.start == patch.range.end && patch.replacement.is_empty() {
        patch.expected_visible = Some(visible.clone());
    }
    Ok(patch)
}

fn shifted(offset: usize, patch: &Patch) -> Option<usize> {
    offset
        .checked_sub(patch.range.end - patch.range.start)?
        .checked_add(patch.replacement.len())
}

fn outside(range: ByteRange, affected: ByteRange) -> bool {
    if affected.start == affected.end {
        range.end < affected.start || range.start > affected.end
    } else {
        range.end <= affected.start || range.start >= affected.end
    }
}

fn transformed(range: ByteRange, patch: &Patch) -> Option<ByteRange> {
    if range.end <= patch.range.start {
        Some(range)
    } else if range.start >= patch.range.end {
        Some(ByteRange {
            start: shifted(range.start, patch)?,
            end: shifted(range.end, patch)?,
        })
    } else {
        None
    }
}

/// Check the expected text and structural nodes outside the deliberately
/// affected region, and require every existing protected span to survive.
pub(super) fn verify(
    old_body: &str,
    old: &DocumentProjection,
    candidate: &str,
    new: &DocumentProjection,
    patch: &Patch,
) -> Result<(), ErrorCode> {
    if let Some(expected) = &patch.expected_visible
        && expected.trim_end_matches('\n') != new.visible_text.trim_end_matches('\n')
    {
        return Err(ErrorCode::UnsupportedEdit);
    }
    for protected in &old.protected_ranges {
        let mapped = transformed(*protected, patch).ok_or(ErrorCode::ProtectedRange)?;
        if !new.protected_ranges.contains(&mapped)
            || old_body.get(protected.start..protected.end)
                != candidate.get(mapped.start..mapped.end)
        {
            return Err(ErrorCode::ProtectedRange);
        }
    }
    if !patch.permit_new_protection && old.protected_ranges.len() != new.protected_ranges.len() {
        return Err(ErrorCode::ProtectedRange);
    }
    let new_end = shifted(patch.affected.end, patch).ok_or(ErrorCode::InternalInvariant)?;
    let affected_new = ByteRange {
        start: patch.affected.start,
        end: new_end,
    };
    let expected: BTreeSet<_> = nodes(&old.blocks)
        .filter(|node| {
            outside(node.source, patch.affected)
                && !matches!(node.kind, NodeKind::Text | NodeKind::Break)
        })
        .filter_map(|node| {
            transformed(node.source, patch).map(|span| (span.start, span.end, kind_key(&node.kind)))
        })
        .collect();
    let actual: BTreeSet<_> = nodes(&new.blocks)
        .filter(|node| {
            outside(node.source, affected_new)
                && !matches!(node.kind, NodeKind::Text | NodeKind::Break)
        })
        .map(|node| (node.source.start, node.source.end, kind_key(&node.kind)))
        .collect();
    if expected != actual {
        return Err(ErrorCode::UnsupportedEdit);
    }
    if patch.preserve_ancestors {
        let all_new: BTreeSet<_> = nodes(&new.blocks)
            .map(|node| (node.source.start, node.source.end, kind_key(&node.kind)))
            .collect();
        for node in nodes(&old.blocks).filter(|node| {
            contains(node.source, patch.range)
                && (node.source.start < patch.range.start || patch.range.end < node.source.end)
                && !matches!(node.kind, NodeKind::Text | NodeKind::Break)
        }) {
            let end = shifted(node.source.end, patch).ok_or(ErrorCode::InternalInvariant)?;
            if !all_new.contains(&(node.source.start, end, kind_key(&node.kind))) {
                return Err(ErrorCode::UnsupportedEdit);
            }
        }
    }
    // Compare literal source mappings outside the authorized semantic scope,
    // including portions of a Text node that were split/merged by the parser.
    // This catches adjacent entity/delimiter changes even when node kinds agree.
    super::mapping::verify_untouched_text(
        old,
        new,
        patch.affected,
        patch.range,
        patch.replacement.len(),
    )?;
    if let Some(kind) = patch.required_kind
        && !nodes(&new.blocks).any(|node| {
            let key = kind_key(&node.kind);
            (key.0, key.1) == kind
                && (intersects(node.source, affected_new) || contains(node.source, affected_new))
        })
    {
        return Err(ErrorCode::UnsupportedEdit);
    }
    if let Some(target) = &patch.required_link_target
        && !nodes(&new.blocks).any(|node| {
            matches!(&node.kind, NodeKind::Link { target: actual } if actual == target)
                && contains(node.source, affected_new)
        })
    {
        return Err(ErrorCode::UnsupportedEdit);
    }
    Ok(())
}

/// Honor explicit typing-mark overrides without changing the old draft.
/// First verify the normal insertion, then strip only requested marks from
/// its new visible range. Each intermediate operation is checked. The final
/// patch is validated again by the session before publication.
pub(super) fn patch_with_typing_marks(
    body: &str,
    projection: &DocumentProjection,
    selection: ByteRange,
    operation: &EditOperation,
    marks: &[Mark],
    disabled: &[Mark],
) -> Result<Patch, ErrorCode> {
    let initial = rich_patch(body, projection, selection, operation, marks)?;
    let EditOperation::InsertText { text } = operation else {
        return Ok(initial);
    };
    if disabled.is_empty() || text.is_empty() {
        return Ok(initial);
    }
    let mut candidate = initial.candidate(body)?;
    let mut parsed = super::paragraphs::parse(&candidate, projection.generation)
        .ok_or(ErrorCode::UnsupportedEdit)?;
    verify(body, projection, &candidate, &parsed, &initial)?;
    let inserted = ByteRange {
        start: selection.start,
        end: selection
            .start
            .checked_add(text.len())
            .ok_or(ErrorCode::InvalidSelection)?,
    };
    if !inserted.is_valid_for(&parsed.visible_text) {
        return Err(ErrorCode::UnsupportedEdit);
    }
    for &mark in disabled {
        let edit = EditOperation::SetInlineMark {
            mark,
            enabled: false,
        };
        let step = rich_patch(&candidate, &parsed, inserted, &edit, &[])?;
        let updated = step.candidate(&candidate)?;
        if updated == candidate {
            continue;
        }
        let next = super::paragraphs::parse(&updated, projection.generation)
            .ok_or(ErrorCode::UnsupportedEdit)?;
        verify(&candidate, &parsed, &updated, &next, &step)?;
        candidate = updated;
        parsed = next;
    }
    // Refuse success if any requested disabled mark still owns new text.
    for entry in &parsed.mapping {
        let part = ByteRange {
            start: inserted.start.max(entry.visible.start),
            end: inserted.end.min(entry.visible.end),
        };
        if part.start >= part.end || parsed.visible_text[part.start..part.end].trim().is_empty() {
            continue;
        }
        let raw = to_source(&candidate, &parsed, part)?;
        if disabled
            .iter()
            .any(|mark| enclosing(&parsed, raw, mark_kind(*mark)).is_some())
        {
            return Err(ErrorCode::UnsupportedEdit);
        }
    }
    if candidate == initial.candidate(body)? {
        return Ok(initial);
    }
    let mut start = body
        .bytes()
        .zip(candidate.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !body.is_char_boundary(start) || !candidate.is_char_boundary(start) {
        start -= 1;
    }
    let mut suffix = body[start..]
        .bytes()
        .rev()
        .zip(candidate[start..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !body.is_char_boundary(body.len() - suffix)
        || !candidate.is_char_boundary(candidate.len() - suffix)
    {
        suffix -= 1;
    }
    let range = ByteRange {
        start,
        end: body.len() - suffix,
    };
    let mut result = Patch::new(range, candidate[start..candidate.len() - suffix].to_owned());
    result.affected = structural_scope(projection, range);
    result.expected_visible = initial.expected_visible;
    result.projected_caret = Some(inserted.end);
    Ok(result)
}
