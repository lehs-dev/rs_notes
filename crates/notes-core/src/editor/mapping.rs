// SPDX-License-Identifier: GPL-3.0-or-later
use super::{ByteRange, DocumentNode, DocumentProjection, NodeKind, SourceRepresentation};
use crate::api::ErrorCode;

pub(super) fn ordered(anchor: usize, focus: usize) -> ByteRange {
    ByteRange {
        start: anchor.min(focus),
        end: anchor.max(focus),
    }
}

pub(super) fn intersects(a: ByteRange, b: ByteRange) -> bool {
    if a.start == a.end {
        b.start < a.start && a.start < b.end
    } else {
        a.start < b.end && b.start < a.end
    }
}

pub(super) fn nodes(blocks: &[DocumentNode]) -> impl Iterator<Item = &DocumentNode> {
    let mut pending: Vec<_> = blocks.iter().rev().collect();
    std::iter::from_fn(move || {
        let node = pending.pop()?;
        pending.extend(node.children.iter().rev());
        Some(node)
    })
}

fn raw_offset(visible: ByteRange, source: ByteRange, offset: usize) -> Option<usize> {
    if offset < visible.start || offset > visible.end {
        return None;
    }
    if offset == visible.start {
        return Some(source.start);
    }
    if offset == visible.end {
        return Some(source.end);
    }
    if visible.end - visible.start == source.end - source.start {
        return source.start.checked_add(offset - visible.start);
    }
    // Decoded escape spans are atomic; interior byte offsets are not guessed.
    None
}

/// A contiguous raw patch can cover literal spans only. Gaps, generated
/// separators and protected source are never silently deleted.
pub(super) fn to_source(
    body: &str,
    projection: &DocumentProjection,
    range: ByteRange,
) -> Result<ByteRange, ErrorCode> {
    if !range.is_valid_for(&projection.visible_text) {
        return Err(ErrorCode::InvalidSelection);
    }
    let mut result: Option<ByteRange> = None;
    if range.start == range.end {
        // A new line can start after source-only heading/list/quote markers.
        // Its preceding mapped paragraph separator ends before those markers,
        // while the following literal span starts at the actual text caret.
        // Prefer that exact right-hand boundary after a newline. Inline
        // boundaries retain their existing left affinity.
        let line_start = (range.start > 0
            && projection.visible_text.as_bytes()[range.start - 1] == b'\n')
            .then(|| {
                projection.mapping.iter().find(|entry| {
                    entry.visible.start == range.start
                        && entry.visible.start < entry.visible.end
                        && matches!(entry.representation, SourceRepresentation::Source(_))
                })
            })
            .flatten();
        for entry in line_start.into_iter().chain(projection.mapping.iter()) {
            if let SourceRepresentation::Source(raw) = entry.representation
                && let Some(offset) = raw_offset(entry.visible, raw, range.start)
            {
                result = Some(ByteRange {
                    start: offset,
                    end: offset,
                });
                break;
            }
        }
        if result.is_none() && range.start == projection.visible_text.len() {
            // Trailing generated line separator: place caret at the last
            // verified source node boundary, not within an opaque region.
            if let Some(last) = projection.blocks.last() {
                result = Some(ByteRange {
                    start: last.source.end,
                    end: last.source.end,
                });
            } else if body.trim().is_empty() {
                result = Some(ByteRange {
                    start: body.len(),
                    end: body.len(),
                });
            }
        }
    } else {
        let mut cursor = range.start;
        for entry in &projection.mapping {
            let start = entry.visible.start.max(range.start);
            let end = entry.visible.end.min(range.end);
            if start >= end {
                continue;
            }
            let SourceRepresentation::Source(raw) = entry.representation else {
                return Err(ErrorCode::ProtectedRange);
            };
            if start != cursor {
                return Err(ErrorCode::InvalidSelection);
            }
            let start_raw =
                raw_offset(entry.visible, raw, start).ok_or(ErrorCode::InvalidSelection)?;
            let end_raw = raw_offset(entry.visible, raw, end).ok_or(ErrorCode::InvalidSelection)?;
            match &mut result {
                Some(previous) if previous.end == start_raw => previous.end = end_raw,
                Some(_) => return Err(ErrorCode::UnsupportedEdit),
                None => {
                    result = Some(ByteRange {
                        start: start_raw,
                        end: end_raw,
                    })
                }
            }
            cursor = end;
        }
        if cursor != range.end {
            return Err(ErrorCode::InvalidSelection);
        }
    }
    let result = result.ok_or(ErrorCode::InvalidSelection)?;
    if !result.is_valid_for(body) {
        return Err(ErrorCode::InvalidSelection);
    }
    if projection
        .protected_ranges
        .iter()
        .any(|protected| intersects(result, *protected))
    {
        return Err(ErrorCode::ProtectedRange);
    }
    Ok(result)
}

pub(super) fn to_visible(projection: &DocumentProjection, offset: usize) -> usize {
    // An empty trailing list item has no literal text. The trailing generated
    // separator is its distinct caret position rather than the previous item.
    if let Some(last_item) = nodes(&projection.blocks)
        .filter(|node| matches!(node.kind, NodeKind::ListItem { .. }))
        .last()
        && last_item.children.is_empty()
        && offset >= last_item.source.start
        && projection
            .blocks
            .last()
            .is_some_and(|block| block.source.end == last_item.source.end)
    {
        return projection.visible_text.len();
    }
    let mut nearest = (usize::MAX, 0);
    for entry in &projection.mapping {
        if let SourceRepresentation::Source(raw) = entry.representation {
            if raw.start <= offset
                && offset <= raw.end
                && raw.end - raw.start == entry.visible.end - entry.visible.start
            {
                let candidate = entry.visible.start + offset - raw.start;
                if projection.visible_text.is_char_boundary(candidate) {
                    return candidate;
                }
            }
            for (source, visible) in [
                (raw.start, entry.visible.start),
                (raw.end, entry.visible.end),
            ] {
                let distance = offset.abs_diff(source);
                if distance < nearest.0 {
                    nearest = (distance, visible);
                }
            }
        }
    }
    nearest.1
}

fn mapped_offset(raw: ByteRange, visible: ByteRange, offset: usize) -> Option<usize> {
    raw_offset(raw, visible, offset)
}

fn literal_mappings(projection: &DocumentProjection) -> Vec<(ByteRange, ByteRange)> {
    projection
        .mapping
        .iter()
        .filter_map(|entry| {
            if let SourceRepresentation::Source(raw) = entry.representation {
                Some((raw, entry.visible))
            } else {
                None
            }
        })
        .collect()
}

fn visible_for_raw(
    projection: &DocumentProjection,
    entries: &[(ByteRange, ByteRange)],
    raw: ByteRange,
) -> Option<String> {
    let mut result = String::new();
    let mut cursor = raw.start;
    let index = entries.partition_point(|(span, _)| span.end <= cursor);
    for &(span, visible) in &entries[index..] {
        if cursor == raw.end {
            break;
        }
        if span.start > cursor {
            return None;
        }
        let end = span.end.min(raw.end);
        let a = mapped_offset(span, visible, cursor)?;
        let b = mapped_offset(span, visible, end)?;
        result.push_str(projection.visible_text.get(a..b)?);
        cursor = end;
    }
    (cursor == raw.end).then_some(result)
}

pub(super) fn verify_untouched_text(
    old: &DocumentProjection,
    new: &DocumentProjection,
    affected: ByteRange,
    patch: ByteRange,
    replacement_len: usize,
) -> Result<(), ErrorCode> {
    let before = literal_mappings(old);
    let after = literal_mappings(new);
    let shift = |offset: usize| {
        offset
            .checked_sub(patch.end - patch.start)
            .and_then(|n| n.checked_add(replacement_len))
    };
    for &(raw, visible) in &before {
        for part in [
            ByteRange {
                start: raw.start,
                end: raw.end.min(affected.start),
            },
            ByteRange {
                start: raw.start.max(affected.end),
                end: raw.end,
            },
        ] {
            if part.start >= part.end {
                continue;
            }
            let a = mapped_offset(raw, visible, part.start).ok_or(ErrorCode::UnsupportedEdit)?;
            let b = mapped_offset(raw, visible, part.end).ok_or(ErrorCode::UnsupportedEdit)?;
            let mapped = if part.end <= patch.start {
                part
            } else if part.start >= patch.end {
                ByteRange {
                    start: shift(part.start).ok_or(ErrorCode::InternalInvariant)?,
                    end: shift(part.end).ok_or(ErrorCode::InternalInvariant)?,
                }
            } else {
                return Err(ErrorCode::InternalInvariant);
            };
            let expected = old
                .visible_text
                .get(a..b)
                .ok_or(ErrorCode::InvalidSelection)?;
            if visible_for_raw(new, &after, mapped).as_deref() != Some(expected) {
                return Err(ErrorCode::UnsupportedEdit);
            }
        }
    }
    Ok(())
}

/// Envelope for explicit structural operations and copy only, never plain
/// text deletion. Generated separators are allowed; opaque text is not.
pub(super) fn copy_envelope(
    body: &str,
    projection: &DocumentProjection,
    selected: ByteRange,
) -> Result<ByteRange, ErrorCode> {
    if selected.start == selected.end {
        return to_source(body, projection, selected);
    }
    if !selected.is_valid_for(&projection.visible_text) {
        return Err(ErrorCode::InvalidSelection);
    }
    let mut result: Option<ByteRange> = None;
    for entry in &projection.mapping {
        let start = entry.visible.start.max(selected.start);
        let end = entry.visible.end.min(selected.end);
        if start >= end {
            continue;
        }
        if let SourceRepresentation::Source(raw) = entry.representation {
            let start = raw_offset(entry.visible, raw, start).ok_or(ErrorCode::InvalidSelection)?;
            let end = raw_offset(entry.visible, raw, end).ok_or(ErrorCode::InvalidSelection)?;
            match &mut result {
                Some(range) if range.end <= start => range.end = end,
                Some(_) => return Err(ErrorCode::InvalidSelection),
                None => result = Some(ByteRange { start, end }),
            }
        } else if !projection.visible_text[start..end]
            .chars()
            .all(char::is_whitespace)
        {
            return Err(ErrorCode::ProtectedRange);
        }
    }
    let range = result.ok_or(ErrorCode::InvalidSelection)?;
    if !range.is_valid_for(body) {
        return Err(ErrorCode::InvalidSelection);
    }
    if projection
        .protected_ranges
        .iter()
        .any(|protected| intersects(range, *protected))
    {
        return Err(ErrorCode::ProtectedRange);
    }
    Ok(range)
}

/// Build an explicit Markdown clipboard representation for supported ranges.
/// Edge wrappers are taken from their original verified inline node bounds.
/// The caller reparses the result and checks the visible text.
pub(super) fn markdown_copy(
    body: &str,
    projection: &DocumentProjection,
    selected: ByteRange,
) -> Option<String> {
    if selected.start == selected.end {
        return Some(String::new());
    }
    let raw = copy_envelope(body, projection, selected).ok()?;
    let mut prefix = String::new();
    let mut suffixes = Vec::new();
    for node in nodes(&projection.blocks) {
        if !matches!(
            node.kind,
            NodeKind::Emphasis
                | NodeKind::Strong
                | NodeKind::Strike
                | NodeKind::Code
                | NodeKind::Link { .. }
        ) {
            continue;
        }
        let left_inside = node.source.start < raw.start && raw.start < node.source.end;
        let right_inside = node.source.start < raw.end && raw.end < node.source.end;
        if !left_inside && !right_inside {
            continue;
        }
        let contents = if let Some((first, last)) = node.children.first().zip(node.children.last())
        {
            ByteRange {
                start: first.source.start,
                end: last.source.end,
            }
        } else {
            let mut ranges = projection.mapping.iter().filter_map(|entry| {
                if let SourceRepresentation::Source(span) = entry.representation
                    && node.source.start <= span.start
                    && span.end <= node.source.end
                {
                    Some(span)
                } else {
                    None
                }
            });
            let first = ranges.next()?;
            let last = ranges.next_back().unwrap_or(first);
            ByteRange {
                start: first.start,
                end: last.end,
            }
        };
        if left_inside {
            prefix.push_str(body.get(node.source.start..contents.start)?);
        }
        if right_inside {
            suffixes.push(body.get(contents.end..node.source.end)?);
        }
    }
    prefix.push_str(body.get(raw.start..raw.end)?);
    for suffix in suffixes.into_iter().rev() {
        prefix.push_str(suffix);
    }
    Some(prefix)
}
