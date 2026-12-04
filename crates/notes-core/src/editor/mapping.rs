// SPDX-License-Identifier: GPL-3.0-or-later
use super::{ByteRange, DocumentNode, DocumentProjection, SourceRepresentation};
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
        for entry in &projection.mapping {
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
