// SPDX-License-Identifier: GPL-3.0-or-later
//! Native projection boundary. The displayed buffer is not the save source.

pub(crate) mod intent;

use gtk::prelude::*;
use notes_core::{
    api::ByteRange,
    editor::{DocumentNode, EditorSnapshot, NodeKind, Selection, SourceRepresentation},
};

pub(crate) fn visible(snapshot: &EditorSnapshot) -> &str {
    snapshot
        .projection
        .as_ref()
        .map_or(&snapshot.body, |p| &p.visible_text)
}

pub(crate) fn byte_char(text: &str, offset: usize) -> Option<i32> {
    i32::try_from(text.get(..offset)?.chars().count()).ok()
}

pub(super) fn char_byte(text: &str, offset: i32) -> Option<usize> {
    text.char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .nth(usize::try_from(offset).ok()?)
}

pub(crate) fn selection(snapshot: &EditorSnapshot, anchor: i32, focus: i32) -> Option<Selection> {
    Some(Selection {
        anchor: char_byte(visible(snapshot), anchor)?,
        focus: char_byte(visible(snapshot), focus)?,
        ..snapshot.selection
    })
}

/// A checked contiguous edit of the projection, not a Markdown serializer.
pub(crate) fn difference<'a>(before: &str, after: &'a str) -> (ByteRange, &'a str) {
    let start = before
        .chars()
        .zip(after.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let suffix = before[start..]
        .chars()
        .rev()
        .zip(after[start..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    (
        ByteRange {
            start,
            end: before.len() - suffix,
        },
        &after[start..after.len() - suffix],
    )
}

fn tag(buffer: &gtk::TextBuffer, name: &str) -> gtk::TextTag {
    let table = buffer.tag_table();
    if let Some(tag) = table.lookup(name) {
        return tag;
    }
    let tag = gtk::TextTag::new(Some(name));
    match name {
        "rs-bold" => tag.set_weight(700),
        "rs-italic" => tag.set_style(gtk::pango::Style::Italic),
        "rs-strike" => tag.set_strikethrough(true),
        "rs-code" => tag.set_family(Some("monospace")),
        "rs-link" => tag.set_underline(gtk::pango::Underline::Single),
        "rs-h1" => {
            tag.set_weight(700);
            tag.set_scale(1.6);
        }
        "rs-h2" => {
            tag.set_weight(700);
            tag.set_scale(1.35);
        }
        "rs-h3" => {
            tag.set_weight(700);
            tag.set_scale(1.15);
        }
        "rs-protected" => {
            tag.set_editable(false);
            tag.set_style(gtk::pango::Style::Italic);
        }
        _ => {}
    }
    table.add(&tag);
    tag
}

fn spans(snapshot: &EditorSnapshot, range: ByteRange) -> impl Iterator<Item = ByteRange> + '_ {
    snapshot.projection.iter().flat_map(move |projection| {
        projection
            .mapping
            .iter()
            .filter_map(move |entry| match entry.representation {
                SourceRepresentation::Source(source)
                    if source.start >= range.start && source.end <= range.end =>
                {
                    Some(entry.visible)
                }
                _ => None,
            })
    })
}

fn paint(buffer: &gtk::TextBuffer, snapshot: &EditorSnapshot, range: ByteRange, name: &str) {
    for span in spans(snapshot, range) {
        if let (Some(start), Some(end)) = (
            byte_char(visible(snapshot), span.start),
            byte_char(visible(snapshot), span.end),
        ) {
            buffer.apply_tag(
                &tag(buffer, name),
                &buffer.iter_at_offset(start),
                &buffer.iter_at_offset(end),
            );
        }
    }
}

fn nodes(buffer: &gtk::TextBuffer, snapshot: &EditorSnapshot, entries: &[DocumentNode]) {
    for node in entries {
        let name = match node.kind {
            NodeKind::Strong => Some("rs-bold"),
            NodeKind::Emphasis => Some("rs-italic"),
            NodeKind::Strike => Some("rs-strike"),
            NodeKind::Code | NodeKind::CodeBlock => Some("rs-code"),
            NodeKind::Link { .. } => Some("rs-link"),
            NodeKind::Heading(1) => Some("rs-h1"),
            NodeKind::Heading(2) => Some("rs-h2"),
            NodeKind::Heading(_) => Some("rs-h3"),
            NodeKind::Opaque => Some("rs-protected"),
            _ => None,
        };
        if let Some(name) = name {
            paint(buffer, snapshot, node.source, name);
        }
        nodes(buffer, snapshot, &node.children);
    }
}

/// Keep the common prefix and suffix; only replace the changed middle.
/// Must run outside insert/delete signal emission and under render guard.
pub(crate) fn render(buffer: &gtk::TextBuffer, snapshot: &EditorSnapshot) -> bool {
    let text = visible(snapshot);
    let previous = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
    if previous.as_str() != text {
        let (range, replacement) = difference(&previous, text);
        let Some(start) = byte_char(&previous, range.start) else {
            return false;
        };
        let Some(end) = byte_char(&previous, range.end) else {
            return false;
        };
        let mut from = buffer.iter_at_offset(start);
        let mut to = buffer.iter_at_offset(end);
        buffer.delete(&mut from, &mut to);
        let mut at = buffer.iter_at_offset(start);
        buffer.insert(&mut at, replacement);
    }
    buffer.remove_all_tags(&buffer.start_iter(), &buffer.end_iter());
    if let Some(projection) = &snapshot.projection {
        nodes(buffer, snapshot, &projection.blocks);
        for range in &projection.protected_ranges {
            paint(buffer, snapshot, *range, "rs-protected");
        }
    }
    let (Some(anchor), Some(focus)) = (
        byte_char(text, snapshot.selection.anchor),
        byte_char(text, snapshot.selection.focus),
    ) else {
        return false;
    };
    buffer.select_range(
        &buffer.iter_at_offset(focus),
        &buffer.iter_at_offset(anchor),
    );
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), true)
        .as_str()
        == text
}

#[cfg(test)]
mod tests {
    use super::*;
    use notes_core::{api::EditorMode, editor::EditorSession};

    #[test]
    fn unicode_selection_and_difference_are_byte_safe() {
        let text = "ađ😀e\u{301}\r\n";
        for (index, (byte, _)) in text.char_indices().enumerate() {
            assert_eq!(char_byte(text, index as i32), Some(byte));
            assert_eq!(byte_char(text, byte), Some(index as i32));
        }
        assert_eq!(byte_char(text, 2), None);
        assert_eq!(char_byte(text, -1), None);
        let (range, inserted) = difference("ađ😀z", "aệ😀z");
        assert_eq!(&"ađ😀z"[range.start..range.end], "đ");
        assert_eq!(inserted, "ệ");
    }

    #[test]
    fn selection_is_bound_to_projection_not_markdown_delimiters() {
        let session = EditorSession::open("**đ😀**".into(), EditorMode::Rich)
            .ok()
            .unwrap();
        let snapshot = session.snapshot();
        let selected = selection(&snapshot, 0, 2).unwrap();
        assert_eq!(selected.focus, "đ😀".len());
        assert_eq!(
            selected.projection_generation,
            snapshot.projection.as_ref().map(|p| p.generation)
        );
    }
}
