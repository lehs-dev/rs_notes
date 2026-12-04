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
