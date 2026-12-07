// SPDX-License-Identifier: GPL-3.0-or-later
//! Native projection boundary. The displayed buffer is not the save source.

pub(crate) mod anchors;
pub(crate) mod decorations;
pub(crate) mod find;
pub(crate) mod intent;
pub(crate) mod links;
pub(crate) mod paste;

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
            tag.set_pixels_above_lines(4);
            tag.set_pixels_below_lines(10);
        }
        "rs-h2" => {
            tag.set_weight(700);
            tag.set_scale(1.35);
            tag.set_pixels_above_lines(16);
            tag.set_pixels_below_lines(8);
        }
        "rs-h3" => {
            tag.set_weight(700);
            tag.set_scale(1.15);
            tag.set_pixels_above_lines(12);
            tag.set_pixels_below_lines(6);
        }
        "rs-paragraph" => {
            tag.set_pixels_above_lines(2);
            tag.set_pixels_below_lines(10);
            tag.set_pixels_inside_wrap(2);
        }
        "rs-list-paragraph" => {
            tag.set_pixels_above_lines(0);
            tag.set_pixels_below_lines(4);
            tag.set_pixels_inside_wrap(2);
        }
        "rs-block-end" => tag.set_pixels_below_lines(12),
        _ if name.starts_with("rs-list-indent-") => {
            if let Some(margin) = name
                .rsplit('-')
                .next()
                .and_then(|value| value.parse::<i32>().ok())
            {
                tag.set_accumulative_margin(true);
                tag.set_left_margin(margin);
            }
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

struct PaintMap {
    // Source-sorted literal mappings; visible offsets use a single
    // Unicode scalar boundary table, not a full prefix scan per tag.
    spans: Vec<(ByteRange, ByteRange)>,
    boundaries: Vec<usize>,
}

impl PaintMap {
    fn new(snapshot: &EditorSnapshot) -> Self {
        let mut spans = snapshot
            .projection
            .iter()
            .flat_map(|projection| {
                projection
                    .mapping
                    .iter()
                    .filter_map(|entry| match entry.representation {
                        SourceRepresentation::Source(source) => Some((source, entry.visible)),
                        _ => None,
                    })
            })
            .collect::<Vec<_>>();
        spans.sort_by_key(|(source, _)| (source.start, source.end));
        Self {
            spans,
            boundaries: visible(snapshot)
                .char_indices()
                .map(|(offset, _)| offset)
                .chain(std::iter::once(visible(snapshot).len()))
                .collect(),
        }
    }

    fn char_at(&self, byte: usize) -> Option<i32> {
        i32::try_from(self.boundaries.binary_search(&byte).ok()?).ok()
    }

    fn visible_spans(&self, range: ByteRange) -> impl Iterator<Item = ByteRange> + '_ {
        let start = self
            .spans
            .partition_point(|(source, _)| source.start < range.start);
        self.spans[start..]
            .iter()
            .take_while(move |(source, _)| source.start < range.end)
            .filter_map(move |(source, visible)| (source.end <= range.end).then_some(*visible))
    }

    fn paint(&self, buffer: &gtk::TextBuffer, range: ByteRange, name: &str) {
        let tag = tag(buffer, name);
        for span in self.visible_spans(range) {
            if let (Some(start), Some(end)) = (self.char_at(span.start), self.char_at(span.end)) {
                buffer.apply_tag(
                    &tag,
                    &buffer.iter_at_offset(start),
                    &buffer.iter_at_offset(end),
                );
            }
        }
    }

    fn nodes(&self, buffer: &gtk::TextBuffer, entries: &[DocumentNode]) {
        self.nodes_at_depth(buffer, entries, 0);
    }

    fn nodes_at_depth(&self, buffer: &gtk::TextBuffer, entries: &[DocumentNode], depth: usize) {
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
                NodeKind::Paragraph if depth == 0 => Some("rs-paragraph"),
                NodeKind::Paragraph => Some("rs-list-paragraph"),
                NodeKind::Opaque => Some("rs-protected"),
                _ => None,
            };
            if let Some(name) = name {
                self.paint(buffer, node.source, name);
            }
            let nested_depth = if matches!(node.kind, NodeKind::List { .. }) {
                let next = depth + 1;
                self.paint(
                    buffer,
                    node.source,
                    &format!("rs-list-indent-{next}-{}", decorations::list_margin(node)),
                );
                next
            } else {
                depth
            };
            self.nodes_at_depth(buffer, &node.children, nested_depth);
            if depth == 0 && matches!(node.kind, NodeKind::List { .. }) {
                // A list is one block; leave breathing room after its last
                // item without adding blank characters to the projection.
                if let Some(span) = self.visible_spans(node.source).last()
                    && let Some(end) = self.char_at(span.end)
                {
                    let mut start = buffer.iter_at_offset(end);
                    if start.backward_char() {
                        start.set_line_offset(0);
                        buffer.apply_tag(
                            &tag(buffer, "rs-block-end"),
                            &start,
                            &buffer.iter_at_offset(end),
                        );
                    }
                }
            }
        }
    }
}

pub(crate) fn task_at(
    snapshot: &EditorSnapshot,
    offset: i32,
) -> Option<notes_core::editor::NodeId> {
    let position = char_byte(visible(snapshot), offset)?;
    let projection = snapshot.projection.as_ref()?;
    let map = PaintMap::new(snapshot);
    fn walk(
        nodes: &[DocumentNode],
        map: &PaintMap,
        position: usize,
    ) -> Option<notes_core::editor::NodeId> {
        for node in nodes {
            if let Some(id) = walk(&node.children, map, position) {
                return Some(id);
            }
            if matches!(node.kind, NodeKind::ListItem { task: Some(_) })
                && map
                    .visible_spans(node.source)
                    .any(|span| span.start <= position && position < span.end)
            {
                return Some(node.id);
            }
        }
        None
    }
    walk(&projection.blocks, &map, position)
}

pub(crate) fn copy_payload(
    clipboard: &gtk::gdk::Clipboard,
    payload: notes_core::editor::ClipboardPayload,
    markdown_only: bool,
) -> Result<(), gtk::glib::BoolError> {
    if markdown_only {
        clipboard.set_text(&payload.markdown.unwrap_or(payload.plain));
        return Ok(());
    }
    let plain = gtk::gdk::ContentProvider::for_value(&payload.plain.to_value());
    if let Some(markdown) = payload.markdown {
        let md = gtk::gdk::ContentProvider::for_bytes(
            "text/markdown",
            &gtk::glib::Bytes::from_owned(markdown.into_bytes()),
        );
        clipboard.set_content(Some(&gtk::gdk::ContentProvider::new_union(&[plain, md])))
    } else {
        clipboard.set_content(Some(&plain))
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
        let map = PaintMap::new(snapshot);
        map.nodes(buffer, &projection.blocks);
        for range in &projection.protected_ranges {
            map.paint(buffer, *range, "rs-protected");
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
    #[test]
    fn task_lookup_uses_current_projected_node_identity() {
        let session = EditorSession::open("- [ ] đầu\n- [x] cuối\n".into(), EditorMode::Rich)
            .ok()
            .unwrap();
        let snapshot = session.snapshot();
        let first = byte_char(visible(&snapshot), visible(&snapshot).find("đầu").unwrap()).unwrap();
        let second =
            byte_char(visible(&snapshot), visible(&snapshot).find("cuối").unwrap()).unwrap();
        assert_ne!(
            task_at(&snapshot, first).unwrap(),
            task_at(&snapshot, second).unwrap()
        );
        assert!(task_at(&snapshot, -1).is_none());
    }

    /// Requires real GTK initialization. Run explicitly on reference GNOME
    /// host; ordinary headless CI does not claim this native evidence.
    #[test]
    #[ignore = "native GTK display required; explicit E2 fixture"]
    fn native_buffer_projection_tags_selection_history_and_clipboard() {
        use notes_core::editor::{EditOperation, EditRequest};
        gtk::init().unwrap();
        let view = decorations::text_view();
        let buffer = view.buffer();
        buffer.set_enable_undo(false);
        let original = "# Tiếng Việt\r\n\r\n**đ😀** and *italic*\r\n";
        let mut session = EditorSession::open(original.into(), EditorMode::Rich)
            .ok()
            .unwrap();
        let initial = session.snapshot();
        assert!(render(&buffer, &initial));
        let text = visible(&initial);
        let start = text.find("đ😀").unwrap();
        let from = byte_char(text, start).unwrap();
        let to = byte_char(text, start + "đ😀".len()).unwrap();
        let bold = buffer.tag_table().lookup("rs-bold").unwrap();
        assert!(buffer.iter_at_offset(from).has_tag(&bold));
        let selected = selection(&initial, from, to).unwrap();
        let copied = session.copy(selected).ok().unwrap();
        assert_eq!(copied.plain, "đ😀");
        assert_eq!(copied.markdown.as_deref(), Some("**đ😀**"));
        // The unpresented fixture has no Wayland input serial. Keep the
        // actual GDK MIME round trip local so a compositor can neither
        // cancel its selection source nor replace it with desktop content.
        let clipboard = gtk::glib::Object::builder::<gtk::gdk::Clipboard>()
            .property("display", view.display())
            .build();
        copy_payload(&clipboard, copied, false).unwrap();
        assert!(clipboard.formats().contain_mime_type("text/markdown"));
        let receipt = session
            .apply(EditRequest {
                expected_generation: initial.generation,
                expected_projection: initial.projection.as_ref().map(|p| p.generation),
                selection: selected,
                operation: EditOperation::InsertText {
                    text: "ệ😀".into()
                },
            })
            .ok()
            .unwrap();
        assert!(receipt.changed && render(&buffer, &receipt.snapshot));
        assert!(render(&buffer, &session.undo().ok().unwrap().snapshot));
        assert_eq!(session.snapshot().body, original);
        let source = session.set_mode(EditorMode::Source).ok().unwrap().snapshot;
        assert!(render(&buffer, &source));
        assert_eq!(
            buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .as_str(),
            original
        );
        assert!(render(
            &buffer,
            &session.set_mode(EditorMode::Rich).ok().unwrap().snapshot
        ));
        assert_eq!(session.snapshot().body, original);
        let mut task_session =
            EditorSession::open("- [ ] first\n- [x] second\n".into(), EditorMode::Rich)
                .ok()
                .unwrap();
        let snapshot = task_session.snapshot();
        assert!(render(&buffer, &snapshot));
        let mut anchors = anchors::Anchors::default();
        let received = std::rc::Rc::new(std::cell::Cell::new(None));
        let action = received.clone();
        assert!(anchors.install(&view, &snapshot, None, move |value| action.set(Some(value))));
        assert_eq!(
            buffer.char_count(),
            visible(&snapshot).chars().count() as i32 + 2
        );
        assert_eq!(
            anchors.logical(&buffer, buffer.char_count()),
            Some(visible(&snapshot).chars().count() as i32)
        );
        assert!(anchors.deletion(&buffer, 0, buffer.char_count()).is_none());
        assert!(received.get().is_none());
        anchors.activate_first_for_fixture(&buffer);
        let action = received
            .get()
            .expect("native checkbox emits one task action");
        assert_eq!(
            Some(action.projection),
            snapshot.projection.as_ref().map(|p| p.generation)
        );
        let receipt = task_session
            .apply(EditRequest {
                expected_generation: snapshot.generation,
                expected_projection: Some(action.projection),
                selection: selection(&snapshot, action.offset, action.offset).unwrap(),
                operation: EditOperation::ToggleTask { node_id: action.id },
            })
            .ok()
            .unwrap();
        assert_eq!(receipt.snapshot.body, "- [x] first\n- [x] second\n");
        anchors.clear(&buffer);
        assert_eq!(
            buffer.char_count(),
            visible(&snapshot).chars().count() as i32
        );
        assert!(render(&buffer, &receipt.snapshot));
        assert_eq!(
            task_session.undo().ok().unwrap().snapshot.body,
            snapshot.body
        );

        // List markers are drawn outside the text buffer. Typing/deleting
        // next to a marker uses the same native coordinates and exact source
        // patch as an undecorated TextView, and copy contains only real text.
        let list_source = "# Title\n\nA paragraph.\n\n## List\n\n- Tiếng Việt\n- second\n\n7. numbered\n8. last\n";
        let mut lists = EditorSession::open(list_source.into(), EditorMode::Rich)
            .ok()
            .unwrap();
        let initial = lists.snapshot();
        assert!(render(&buffer, &initial));
        assert!(anchors.install(&view, &initial, None, |_| {}));
        assert_eq!(
            buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .as_str(),
            visible(&initial)
        );
        assert_eq!(
            buffer.char_count(),
            visible(&initial).chars().count() as i32
        );
        assert_eq!(
            decorations::positions_for_fixture(&view)
                .iter()
                .map(|(_, label)| label.as_str())
                .collect::<Vec<_>>(),
            ["•", "•", "7.", "8."]
        );
        assert_eq!(lists.snapshot().body, list_source);
        let first = byte_char(
            visible(&initial),
            visible(&initial).find("Tiếng Việt").unwrap(),
        )
        .unwrap();
        assert_eq!(anchors.logical(&buffer, first), Some(first));
        let copied = lists
            .copy(selection(&initial, first, first + "Tiếng Việt".chars().count() as i32).unwrap())
            .ok()
            .unwrap();
        assert_eq!(copied.plain, "Tiếng Việt");
        assert!(!copied.markdown.unwrap().contains('•'));
        let mut native = intent::NativeIntent::default();
        native.insert(first, "Mới ");
        buffer.insert(&mut buffer.iter_at_offset(first), "Mới ");
        let candidate = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        let (range, inserted) = native.verify(visible(&initial), &candidate).unwrap();
        let receipt = lists
            .apply(EditRequest {
                expected_generation: initial.generation,
                expected_projection: initial.projection.as_ref().map(|p| p.generation),
                selection: selection(
                    &initial,
                    byte_char(visible(&initial), range.start).unwrap(),
                    byte_char(visible(&initial), range.end).unwrap(),
                )
                .unwrap(),
                operation: EditOperation::InsertText { text: inserted },
            })
            .unwrap_or_else(|error| {
                panic!(
                    "native list insertion rejected: {:?}; retained {:?}",
                    error.code, error.recovery_candidate
                )
            });
        assert_eq!(
            receipt.snapshot.body,
            list_source.replace("Tiếng Việt", "Mới Tiếng Việt")
        );
        anchors.clear(&buffer);
        assert!(render(&buffer, &receipt.snapshot));
        assert!(anchors.install(&view, &receipt.snapshot, None, |_| {}));
        assert_eq!(
            buffer.cursor_position(),
            first + "Mới ".chars().count() as i32
        );
        let (start, end) = anchors.deletion(&buffer, first, first + 1).unwrap();
        assert_eq!((start, end), (first, first + 1));
        let receipt = lists
            .apply(EditRequest {
                expected_generation: receipt.snapshot.generation,
                expected_projection: receipt.snapshot.projection.as_ref().map(|p| p.generation),
                selection: selection(&receipt.snapshot, start, end).unwrap(),
                operation: EditOperation::DeleteSelection,
            })
            .unwrap_or_else(|error| {
                panic!(
                    "native list deletion rejected: {:?}; retained {:?}",
                    error.code, error.recovery_candidate
                )
            });
        assert_eq!(
            receipt.snapshot.body,
            list_source.replace("Tiếng Việt", "ới Tiếng Việt")
        );
        lists.undo().ok().unwrap();
        assert_eq!(lists.undo().ok().unwrap().snapshot.body, list_source);
        anchors.clear(&buffer);
        let source = lists.set_mode(EditorMode::Source).ok().unwrap().snapshot;
        assert!(render(&buffer, &source));
        assert!(anchors.install(&view, &source, None, |_| {}));
        assert_eq!(
            buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .as_str(),
            list_source
        );
        assert!(decorations::positions_for_fixture(&view).is_empty());
        assert_eq!(
            lists.set_mode(EditorMode::Rich).ok().unwrap().snapshot.body,
            list_source
        );

        let context = gtk::glib::MainContext::default();
        assert_eq!(
            context
                .block_on(paste::read(clipboard.clone(), paste::PasteMode::Standard))
                .unwrap(),
            ("**đ😀**".into(), true)
        );
        assert!(clipboard.is_local());
        assert_eq!(
            context
                .block_on(paste::read(clipboard, paste::PasteMode::Plain))
                .unwrap(),
            ("đ😀".into(), false)
        );

        // Rich typing at a paragraph boundary must keep spaces and Unicode
        // in both the canonical editor and the actual GTK caret projection.
        let mut typing = EditorSession::open(String::new(), EditorMode::Rich)
            .ok()
            .unwrap();
        let mut typed = String::new();
        for ch in "# Tiếng Việt 😀 ".chars() {
            let snapshot = typing.snapshot();
            let receipt = typing
                .apply(EditRequest {
                    expected_generation: snapshot.generation,
                    expected_projection: snapshot.projection.as_ref().map(|p| p.generation),
                    selection: snapshot.selection,
                    operation: EditOperation::InsertText {
                        text: ch.to_string(),
                    },
                })
                .ok()
                .unwrap();
            typed.push(ch);
            assert!(render(&buffer, &receipt.snapshot));
            assert_eq!(
                buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .as_str(),
                format!("{typed}\n")
            );
            assert_eq!(buffer.cursor_position(), typed.chars().count() as i32);
        }
        let typed_body = typing.snapshot().body;
        assert!(render(&buffer, &typing.undo().ok().unwrap().snapshot));
        assert!(render(&buffer, &typing.redo().ok().unwrap().snapshot));
        assert_eq!(typing.snapshot().body, typed_body);

        // Enter must leave a real authoring caret in each new paragraph,
        // including consecutive blank paragraphs omitted from Markdown ASTs.
        for count in 1..=2 {
            let snapshot = typing.snapshot();
            let receipt = typing
                .apply(EditRequest {
                    expected_generation: snapshot.generation,
                    expected_projection: snapshot.projection.as_ref().map(|p| p.generation),
                    selection: snapshot.selection,
                    operation: EditOperation::SplitBlock,
                })
                .ok()
                .unwrap();
            assert!(render(&buffer, &receipt.snapshot));
            assert_eq!(
                buffer.cursor_position(),
                typed.chars().count() as i32 + count
            );
        }
        let snapshot = typing.snapshot();
        let receipt = typing
            .apply(EditRequest {
                expected_generation: snapshot.generation,
                expected_projection: snapshot.projection.as_ref().map(|p| p.generation),
                selection: snapshot.selection,
                operation: EditOperation::InsertText {
                    text: "dòng mới".into(),
                },
            })
            .ok()
            .unwrap();
        assert!(render(&buffer, &receipt.snapshot));
        assert_eq!(
            buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .as_str(),
            format!("{typed}\n\ndòng mới\n")
        );
        assert_eq!(
            buffer.cursor_position(),
            (typed.chars().count() + "\n\ndòng mới".chars().count()) as i32
        );

        // Preliminary native timings only: report, do not assert a release
        // performance threshold from a synthetic unpresented TextView.
        let long_body = "alpha beta Tiếng Việt 😀 gamma delta. ".repeat(2500);
        let start = std::time::Instant::now();
        let mut long = EditorSession::open(long_body.clone(), EditorMode::Rich)
            .ok()
            .unwrap();
        let snapshot = long.snapshot();
        assert_eq!(snapshot.mode, EditorMode::Rich);
        assert!(render(&buffer, &snapshot));
        let open_ms = start.elapsed().as_secs_f64() * 1000.0;
        let mut samples = Vec::new();
        for _ in 0..8 {
            let start = std::time::Instant::now();
            let snapshot = long.snapshot();
            let receipt = long
                .apply(EditRequest {
                    expected_generation: snapshot.generation,
                    expected_projection: snapshot.projection.as_ref().map(|p| p.generation),
                    selection: selection(&snapshot, 1, 1).unwrap(),
                    operation: EditOperation::InsertText { text: "x".into() },
                })
                .ok()
                .unwrap();
            assert!(receipt.changed);
            assert!(render(&buffer, &receipt.snapshot));
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        eprintln!(
            "CORE012 native synthetic long note bytes={} open_render_ms={open_ms:.3} edit_render_ms={samples:?}",
            long_body.len()
        );
        eprintln!(
            "CORE012 native buffer tags, Unicode selection, history, clipboard MIME and no-edit source roundtrip verified"
        );
    }
}
