// SPDX-License-Identifier: GPL-3.0-or-later
//! Read-only link lookup in the current projection. Only an explicit
//! user action can dispatch an approved external URI.

use super::{PaintMap, char_byte, visible};
use notes_core::editor::{DocumentNode, EditorSnapshot, NodeKind};

pub(crate) fn link_at(
    snapshot: &EditorSnapshot,
    anchor: i32,
    focus: i32,
) -> Option<(String, String)> {
    let text = visible(snapshot);
    let start = char_byte(text, anchor.min(focus))?;
    let end = char_byte(text, anchor.max(focus))?;
    let map = PaintMap::new(snapshot);
    fn walk(
        nodes: &[DocumentNode],
        map: &PaintMap,
        start: usize,
        end: usize,
    ) -> Option<(String, usize, usize)> {
        for node in nodes {
            if let NodeKind::Link { target } = &node.kind {
                let spans = map.visible_spans(node.source).collect::<Vec<_>>();
                if let (Some(first), Some(last)) = (spans.first(), spans.last())
                    && start >= first.start
                    && end <= last.end
                    && start < last.end
                {
                    return Some((target.clone(), first.start, last.end));
                }
            }
            if let Some(target) = walk(&node.children, map, start, end) {
                return Some(target);
            }
        }
        None
    }
    let (target, start, end) = walk(&snapshot.projection.as_ref()?.blocks, &map, start, end)?;
    Some((text.get(start..end)?.to_owned(), target))
}

pub(crate) fn target_at(snapshot: &EditorSnapshot, anchor: i32, focus: i32) -> Option<String> {
    link_at(snapshot, anchor, focus).map(|(_, target)| target)
}

pub(crate) fn external_allowed(target: &str) -> bool {
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| target.starts_with(scheme) && target.len() > scheme.len())
        && !target
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '<' | '>' | '\\'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use notes_core::{api::EditorMode, editor::EditorSession};

    #[test]
    fn only_current_link_and_allowed_external_schemes() {
        let editor = EditorSession::open("[đ😀](https://example.org) end".into(), EditorMode::Rich)
            .ok()
            .unwrap();
        let snapshot = editor.snapshot();
        assert_eq!(
            target_at(&snapshot, 0, 2).as_deref(),
            Some("https://example.org")
        );
        assert_eq!(link_at(&snapshot, 1, 1).unwrap().0, "đ😀");
        assert!(target_at(&snapshot, 0, 5).is_none());
        for target in [
            "file:///tmp/a",
            "javascript:alert(1)",
            "data:text/html,a",
            "rsnotes://note/id",
            "https://",
            "https://a\nb",
        ] {
            assert!(!external_allowed(target));
        }
        assert!(external_allowed("https://example.org"));
        assert!(external_allowed("mailto:a@example.org"));
    }
}
