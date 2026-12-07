// SPDX-License-Identifier: GPL-3.0-or-later
//! GTK object replacement characters are view-only. Logical offsets
//! exclude anchors, and a native deletion spanning an anchor is refused.

use super::{PaintMap, byte_char, decorations, visible};
use gtk::prelude::*;
use notes_core::{
    api::ProjectionGeneration,
    editor::{DocumentNode, EditorSnapshot, NodeId, NodeKind},
};

#[derive(Clone, Copy)]
struct Task {
    id: NodeId,
    checked: bool,
    position: i32,
}

fn tasks(snapshot: &EditorSnapshot) -> Vec<Task> {
    let Some(projection) = &snapshot.projection else {
        return Vec::new();
    };
    let map = PaintMap::new(snapshot);
    fn visit(nodes: &[DocumentNode], map: &PaintMap, tasks: &mut Vec<Task>) {
        for node in nodes {
            if let NodeKind::ListItem {
                task: Some(checked),
            } = node.kind
                && let Some(position) = map
                    .visible_spans(node.source)
                    .next()
                    .and_then(|span| map.char_at(span.start))
            {
                tasks.push(Task {
                    id: node.id,
                    checked,
                    position,
                });
            }
            visit(&node.children, map, tasks);
        }
    }
    let mut tasks = Vec::new();
    visit(&projection.blocks, &map, &mut tasks);
    tasks.sort_by_key(|task| task.position);
    // A task without a unique literal boundary cannot safely obtain a
    // native anchor. Leave its canonical bytes intact and use Source.
    let mut result = Vec::new();
    let mut start = 0;
    while start < tasks.len() {
        let end =
            start + tasks[start..].partition_point(|task| task.position == tasks[start].position);
        if end == start + 1 {
            result.push(tasks[start]);
        }
        start = end;
    }
    result
}

#[derive(Clone, Copy)]
pub(crate) struct TaskAction {
    pub(crate) projection: ProjectionGeneration,
    pub(crate) id: NodeId,
    pub(crate) offset: i32,
}

struct Entry {
    anchor: gtk::TextChildAnchor,
    button: gtk::CheckButton,
    id: NodeId,
}

#[derive(Default)]
pub(crate) struct Anchors {
    entries: Vec<Entry>,
    decorated_view: Option<gtk::glib::WeakRef<gtk::TextView>>,
}

fn logical_offset(positions: &[i32], native: i32) -> Option<i32> {
    if native < 0 {
        return None;
    }
    native.checked_sub(i32::try_from(positions.iter().filter(|&&p| p < native).count()).ok()?)
}

fn native_offset(positions: &[i32], logical: i32) -> Option<i32> {
    if logical < 0 {
        return None;
    }
    let mut actual = logical;
    for &position in positions {
        if position <= actual {
            actual = actual.checked_add(1)?;
        } else {
            break;
        }
    }
    Some(actual)
}

impl Anchors {
    pub(crate) fn missing_tasks(&self, snapshot: &EditorSnapshot) -> bool {
        fn count(nodes: &[DocumentNode]) -> usize {
            nodes
                .iter()
                .map(|node| {
                    usize::from(matches!(node.kind, NodeKind::ListItem { task: Some(_) }))
                        + count(&node.children)
                })
                .sum()
        }
        snapshot
            .projection
            .as_ref()
            .is_some_and(|projection| count(&projection.blocks) != self.entries.len())
    }

    #[cfg(test)]
    pub(super) fn activate_first_for_fixture(&self, buffer: &gtk::TextBuffer) {
        let entry = self
            .entries
            .iter()
            .min_by_key(|entry| buffer.iter_at_child_anchor(&entry.anchor).offset())
            .unwrap();
        entry.button.set_active(!entry.button.is_active());
    }

    fn positions(&self, buffer: &gtk::TextBuffer) -> Vec<i32> {
        let mut positions = self
            .entries
            .iter()
            .filter(|entry| !entry.anchor.is_deleted())
            .map(|entry| buffer.iter_at_child_anchor(&entry.anchor).offset())
            .collect::<Vec<_>>();
        positions.sort_unstable();
        positions
    }

    pub(crate) fn logical(&self, buffer: &gtk::TextBuffer, offset: i32) -> Option<i32> {
        logical_offset(&self.positions(buffer), offset)
    }

    /// Convert a batch of logical boundaries using one anchor census.
    pub(crate) fn native_ranges(
        &self,
        buffer: &gtk::TextBuffer,
        ranges: &[(i32, i32)],
    ) -> Vec<Option<(i32, i32)>> {
        let positions = self.positions(buffer);
        ranges
            .iter()
            .map(|&(start, end)| {
                Some((
                    native_offset(&positions, start)?,
                    native_offset(&positions, end)?,
                ))
            })
            .collect()
    }

    pub(crate) fn deletion(
        &self,
        buffer: &gtk::TextBuffer,
        start: i32,
        end: i32,
    ) -> Option<(i32, i32)> {
        let positions = self.positions(buffer);
        if start > end || positions.iter().any(|&p| start <= p && p < end) {
            return None;
        }
        Some((
            logical_offset(&positions, start)?,
            logical_offset(&positions, end)?,
        ))
    }

    /// Called only under render guard. Remove object characters, never
    /// neighboring literal text. Preserve checkbox focus when possible.
    pub(crate) fn clear(&mut self, buffer: &gtk::TextBuffer) -> Option<NodeId> {
        if let Some(view) = self.decorated_view.take().and_then(|view| view.upgrade()) {
            decorations::clear(&view);
        }
        let focus = self
            .entries
            .iter()
            .find(|entry| entry.button.has_focus())
            .map(|entry| entry.id);
        for entry in self.entries.drain(..) {
            if !entry.anchor.is_deleted() {
                let mut start = buffer.iter_at_child_anchor(&entry.anchor);
                let mut end = start;
                if end.forward_char() || end.is_end() {
                    buffer.delete(&mut start, &mut end);
                }
            }
        }
        focus
    }

    pub(crate) fn install(
        &mut self,
        view: &gtk::TextView,
        snapshot: &EditorSnapshot,
        focus: Option<NodeId>,
        callback: impl Fn(TaskAction) + Clone + 'static,
    ) -> bool {
        let Some(projection) = &snapshot.projection else {
            decorations::clear(view);
            return true;
        };
        let buffer = view.buffer();
        for task in tasks(snapshot).into_iter().rev() {
            let mut iter = buffer.iter_at_offset(task.position);
            let anchor = buffer.create_child_anchor(&mut iter);
            let button = gtk::CheckButton::new();
            button.set_active(task.checked);
            button.set_tooltip_text(Some(&crate::i18n::tr("Toggle checklist item")));
            button.update_property(&[gtk::accessible::Property::Label(&crate::i18n::tr(
                "Toggle checklist item",
            ))]);
            let action = TaskAction {
                projection: projection.generation,
                id: task.id,
                offset: task.position,
            };
            let callback = callback.clone();
            button.connect_toggled(move |_| callback(action));
            view.add_child_at_anchor(&button, &anchor);
            self.entries.push(Entry {
                anchor,
                button,
                id: task.id,
            });
        }
        let positions = self.positions(&buffer);
        let markers = decorations::markers(snapshot)
            .into_iter()
            .filter_map(|mut marker| {
                marker.position = native_offset(&positions, marker.position)?;
                Some(marker)
            })
            .collect();
        decorations::install(view, markers);
        self.decorated_view = Some(view.downgrade());
        let text = visible(snapshot);
        let Some(anchor) = byte_char(text, snapshot.selection.anchor)
            .and_then(|offset| native_offset(&positions, offset))
        else {
            return false;
        };
        let Some(focus_offset) = byte_char(text, snapshot.selection.focus)
            .and_then(|offset| native_offset(&positions, offset))
        else {
            return false;
        };
        buffer.select_range(
            &buffer.iter_at_offset(focus_offset),
            &buffer.iter_at_offset(anchor),
        );
        if let Some(id) = focus
            && let Some(entry) = self.entries.iter().find(|entry| entry.id == id)
        {
            entry.button.grab_focus();
        }
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .as_str()
            == text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_offsets_exclude_child_anchors_including_adjacent_ones() {
        let positions = [0, 3, 4, 8];
        for offset in 0..8 {
            let native = native_offset(&positions, offset).unwrap();
            assert_eq!(logical_offset(&positions, native), Some(offset));
            assert!(!positions.contains(&native));
        }
        assert_eq!(logical_offset(&positions, 3), Some(2));
        assert_eq!(logical_offset(&positions, 5), Some(2));
        assert_eq!(logical_offset(&positions, -1), None);
    }
}
