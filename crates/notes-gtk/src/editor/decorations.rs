// SPDX-License-Identifier: GPL-3.0-or-later
//! List markers are painted beside text, never inserted into its buffer.
//! Native selection, clipboard and edit coordinates therefore stay unchanged.

use super::PaintMap;
use gtk::{glib, prelude::*, subclass::prelude::*};
use notes_core::editor::{DocumentNode, EditorSnapshot, NodeKind};
use std::cell::RefCell;

pub(super) struct Marker {
    pub(super) position: i32,
    pub(super) text: String,
}

struct PaintedMarker {
    mark: gtk::TextMark,
    text: String,
}

pub(super) fn markers(snapshot: &EditorSnapshot) -> Vec<Marker> {
    fn visit(nodes: &[DocumentNode], map: &PaintMap, markers: &mut Vec<Marker>) {
        for node in nodes {
            if let NodeKind::List { ordered, start } = node.kind {
                for (index, item) in node.children.iter().enumerate() {
                    if matches!(item.kind, NodeKind::ListItem { task: None })
                        && let Some(position) = map
                            .visible_spans(item.source)
                            .next()
                            .and_then(|span| map.char_at(span.start))
                    {
                        let text = if ordered {
                            format!("{}.", start.unwrap_or(1).saturating_add(index as u64))
                        } else {
                            "•".into()
                        };
                        markers.push(Marker { position, text });
                    }
                }
            }
            visit(&node.children, map, markers);
        }
    }
    let mut result = Vec::new();
    if let Some(projection) = &snapshot.projection {
        visit(&projection.blocks, &PaintMap::new(snapshot), &mut result);
    }
    result.sort_by_key(|marker| marker.position);
    // Empty/ambiguous parent items can share a child's literal boundary.
    // Draw no overlapping decoration when the projection cannot distinguish it.
    let mut unique = Vec::new();
    let mut entries = result.into_iter().peekable();
    while let Some(marker) = entries.next() {
        let mut repeated = false;
        while entries
            .peek()
            .is_some_and(|next| next.position == marker.position)
        {
            entries.next();
            repeated = true;
        }
        if !repeated {
            unique.push(marker);
        }
    }
    unique
}

pub(super) fn list_margin(node: &DocumentNode) -> i32 {
    let NodeKind::List {
        ordered: true,
        start,
    } = node.kind
    else {
        return 32;
    };
    let last = start
        .unwrap_or(1)
        .saturating_add(node.children.len().saturating_sub(1) as u64);
    // Keep a readable marker column even for an imported list starting at 100.
    (last.to_string().len() as i32 * 10 + 16).max(32)
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct RichTextView {
        pub(super) markers: RefCell<Vec<PaintedMarker>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RichTextView {
        const NAME: &'static str = "RsNotesRichTextView";
        type Type = super::RichTextView;
        type ParentType = gtk::TextView;
    }

    impl ObjectImpl for RichTextView {
        fn dispose(&self) {
            for marker in self.markers.borrow_mut().drain(..) {
                if let Some(buffer) = marker.mark.buffer() {
                    buffer.delete_mark(&marker.mark);
                }
            }
        }
    }

    impl WidgetImpl for RichTextView {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.parent_snapshot(snapshot);
            let object = self.obj();
            let view = object.upcast_ref::<gtk::TextView>();
            let buffer = view.buffer();
            let visible = view.visible_rect();
            let first = view
                .iter_at_location(visible.x(), visible.y())
                .map_or(0, |iter| iter.offset());
            let markers = self.markers.borrow();
            let begin = markers.partition_point(|marker| {
                !marker.mark.is_deleted() && buffer.iter_at_mark(&marker.mark).offset() < first
            });
            snapshot.push_clip(&gtk::graphene::Rect::new(
                0.0,
                0.0,
                view.width() as f32,
                view.height() as f32,
            ));
            for marker in &markers[begin..] {
                if marker.mark.is_deleted() {
                    continue;
                }
                let location = view.iter_location(&buffer.iter_at_mark(&marker.mark));
                if location.y() > visible.y() + visible.height() {
                    break;
                }
                if location.y() + location.height() < visible.y() {
                    continue;
                }
                let layout = view.create_pango_layout(Some(&marker.text));
                let (width, height) = layout.pixel_size();
                let (x, y) = view.buffer_to_window_coords(
                    gtk::TextWindowType::Widget,
                    location.x(),
                    location.y(),
                );
                snapshot.save();
                snapshot.translate(&gtk::graphene::Point::new(
                    (x - width - 10) as f32,
                    (y + (location.height() - height) / 2) as f32,
                ));
                snapshot.append_layout(&layout, &view.color());
                snapshot.restore();
            }
            snapshot.pop();
        }
    }

    impl TextViewImpl for RichTextView {}
}

glib::wrapper! {
    pub struct RichTextView(ObjectSubclass<imp::RichTextView>)
        @extends gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

pub(crate) fn text_view() -> gtk::TextView {
    glib::Object::new::<RichTextView>().upcast()
}

pub(super) fn clear(view: &gtk::TextView) {
    if let Some(view) = view.downcast_ref::<RichTextView>() {
        for marker in view.imp().markers.borrow_mut().drain(..) {
            if let Some(buffer) = marker.mark.buffer() {
                buffer.delete_mark(&marker.mark);
            }
        }
        view.queue_draw();
    }
}

pub(super) fn install(view: &gtk::TextView, markers: Vec<Marker>) {
    clear(view);
    let Some(view) = view.downcast_ref::<RichTextView>() else {
        return;
    };
    let buffer = view.buffer();
    let mut installed = view.imp().markers.borrow_mut();
    for marker in markers {
        if marker.position < 0 || marker.position > buffer.char_count() {
            continue;
        }
        installed.push(PaintedMarker {
            mark: buffer.create_mark(None, &buffer.iter_at_offset(marker.position), true),
            text: marker.text,
        });
    }
    view.queue_draw();
}

#[cfg(test)]
pub(super) fn positions_for_fixture(view: &gtk::TextView) -> Vec<(i32, String)> {
    let view = view.downcast_ref::<RichTextView>().unwrap();
    let buffer = view.buffer();
    view.imp()
        .markers
        .borrow()
        .iter()
        .map(|marker| {
            (
                buffer.iter_at_mark(&marker.mark).offset(),
                marker.text.clone(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::visible;
    use super::*;
    use notes_core::{api::EditorMode, editor::EditorSession};

    #[test]
    fn list_decorations_follow_ast_order_without_entering_projection() {
        let body = "- Tiếng Việt\n  - nested\n- [ ] task\n\n7. first\n8. second\n";
        let session = EditorSession::open(body.into(), EditorMode::Rich)
            .ok()
            .unwrap();
        let snapshot = session.snapshot();
        let markers = markers(&snapshot);
        assert_eq!(
            markers.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["•", "•", "7.", "8."]
        );
        for (marker, expected) in markers
            .iter()
            .zip(["Tiếng Việt", "nested", "first", "second"])
        {
            assert_eq!(
                super::super::char_byte(visible(&snapshot), marker.position),
                visible(&snapshot).find(expected)
            );
        }
        assert_eq!(snapshot.body, body);
        assert!(!visible(&snapshot).contains('•'));
    }
}
