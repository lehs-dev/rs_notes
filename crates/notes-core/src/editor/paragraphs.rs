// SPDX-License-Identifier: GPL-3.0-or-later
//! Keep authoring positions for empty paragraphs that a Markdown AST omits.
//! Only proven line-ending gaps between root blocks are represented here.

use super::{ByteRange, DocumentProjection, NodeKind, SourceMapEntry, SourceRepresentation};
use crate::api::ProjectionGeneration;

struct Gap {
    visible: ByteRange,
    source_lines: Vec<ByteRange>,
}

fn paragraph_lines(
    body: &str,
    range: ByteRange,
    remaining: &mut usize,
) -> Result<Option<Vec<ByteRange>>, ()> {
    if range.start == range.end
        || !body[range.start..range.end]
            .bytes()
            .all(|byte| matches!(byte, b'\r' | b'\n'))
    {
        return Ok(None);
    }
    let mut lines = Vec::new();
    let mut start = range.start;
    let mut at = range.start;
    let mut count = 0;
    while at < range.end {
        at += match body.as_bytes()[at] {
            b'\n' => 1,
            b'\r' if at + 1 < range.end && body.as_bytes().get(at + 1) == Some(&b'\n') => 2,
            b'\r' => 1,
            _ => return Ok(None),
        };
        count += 1;
        if count == 2 || at == range.end {
            *remaining = remaining.checked_sub(1).ok_or(())?;
            lines.push(ByteRange { start, end: at });
            start = at;
            count = 0;
        }
    }
    Ok(Some(lines))
}

pub(super) fn parse(body: &str, generation: ProjectionGeneration) -> Option<DocumentProjection> {
    let mut projection = crate::markdown::parse(body, generation).ok()?.projection?;
    retain_empty_paragraphs(body, &mut projection).ok()?;
    Some(projection)
}

fn retain_empty_paragraphs(body: &str, projection: &mut DocumentProjection) -> Result<(), ()> {
    let mut gaps = Vec::new();
    let mut remaining = crate::markdown::MAX_NODES.saturating_sub(projection.mapping.len());
    let first = projection
        .blocks
        .first()
        .map_or(body.len(), |block| block.source.start);
    if let Some(source_lines) = paragraph_lines(
        body,
        ByteRange {
            start: 0,
            end: first,
        },
        &mut remaining,
    )? {
        gaps.push(Gap {
            visible: ByteRange { start: 0, end: 0 },
            source_lines,
        });
    }
    let literals = projection
        .mapping
        .iter()
        .filter_map(|entry| {
            if let SourceRepresentation::Source(source) = entry.representation {
                Some((source, entry.visible.end))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    for (index, block) in projection.blocks.iter().enumerate() {
        if !matches!(block.kind, NodeKind::Paragraph | NodeKind::Heading(_)) {
            continue;
        }
        let end = projection
            .blocks
            .get(index + 1)
            .map_or(body.len(), |next| next.source.start);
        let Some(source_lines) = paragraph_lines(
            body,
            ByteRange {
                start: block.source.end,
                end,
            },
            &mut remaining,
        )?
        else {
            continue;
        };
        let count = literals.partition_point(|(source, _)| source.end <= block.source.end);
        let Some((source, visible_end)) = count.checked_sub(1).map(|at| literals[at]) else {
            continue;
        };
        if source.start < block.source.start {
            continue;
        }
        let separator = projection
            .mapping
            .partition_point(|entry| entry.visible.start < visible_end);
        let Some(entry) = projection.mapping.get(separator) else {
            continue;
        };
        if matches!(entry.representation, SourceRepresentation::Generated)
            && entry.visible.start == visible_end
            && projection
                .visible_text
                .get(entry.visible.start..entry.visible.end)
                == Some("\n")
        {
            gaps.push(Gap {
                visible: entry.visible,
                source_lines,
            });
        }
    }
    if gaps.is_empty() {
        return Ok(());
    }
    // Gaps follow source/projection order. Rebuild once, without changing any
    // existing literal, protected span, AST node or authoritative source byte.
    let mut text = String::new();
    let mut mapping = Vec::new();
    let mut position = 0;
    let mut entries = projection.mapping.iter().peekable();
    for gap in gaps {
        let offset = text.len();
        text.push_str(&projection.visible_text[position..gap.visible.start]);
        while let Some(entry) = entries.peek()
            && entry.visible.end <= gap.visible.start
        {
            let entry = entries.next().expect("peeked mapping");
            mapping.push(SourceMapEntry {
                visible: ByteRange {
                    start: offset + entry.visible.start - position,
                    end: offset + entry.visible.end - position,
                },
                representation: entry.representation,
            });
        }
        while entries
            .peek()
            .is_some_and(|entry| entry.visible.start < gap.visible.end)
        {
            entries.next();
        }
        for source in gap.source_lines {
            let start = text.len();
            text.push('\n');
            mapping.push(SourceMapEntry {
                visible: ByteRange {
                    start,
                    end: text.len(),
                },
                representation: SourceRepresentation::Source(source),
            });
        }
        position = gap.visible.end;
    }
    let offset = text.len();
    text.push_str(&projection.visible_text[position..]);
    mapping.extend(entries.map(|entry| SourceMapEntry {
        visible: ByteRange {
            start: offset + entry.visible.start - position,
            end: offset + entry.visible.end - position,
        },
        representation: entry.representation,
    }));
    projection.visible_text = text;
    projection.mapping = mapping;
    Ok(())
}
