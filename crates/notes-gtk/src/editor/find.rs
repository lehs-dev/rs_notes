// SPDX-License-Identifier: GPL-3.0-or-later
//! Transient search navigation, independent of editor history.
use notes_core::editor::TextMatch;

pub(crate) fn choose(
    matches: &[TextMatch],
    anchor: usize,
    focus: usize,
    forward: bool,
) -> Option<TextMatch> {
    if forward {
        matches
            .iter()
            .find(|found| found.range.start >= anchor.max(focus))
            .or_else(|| matches.first())
            .copied()
    } else {
        matches
            .iter()
            .rev()
            .find(|found| found.range.end <= anchor.min(focus))
            .or_else(|| matches.last())
            .copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notes_core::{api::EditorMode, editor::EditorSession};

    #[test]
    fn rich_find_excludes_delimiters_wraps_and_never_dirties() {
        let editor = EditorSession::open("**Đầu** và đầu".into(), EditorMode::Rich)
            .ok()
            .unwrap();
        let before = editor.snapshot();
        let matches = editor.find("đầu").ok().unwrap();
        assert_eq!(matches.len(), 2);
        assert_eq!(choose(&matches, 0, 0, true), Some(matches[0]));
        assert_eq!(
            choose(&matches, matches[0].range.start, matches[0].range.end, true),
            Some(matches[1])
        );
        assert_eq!(
            choose(&matches, matches[1].range.start, matches[1].range.end, true),
            Some(matches[0])
        );
        assert_eq!(choose(&matches, 0, 0, false), Some(matches[1]));
        assert!(editor.find("**").ok().unwrap().is_empty());
        assert!(choose(&[], 0, 0, true).is_none());
        let after = editor.snapshot();
        assert_eq!(after.body, before.body);
        assert_eq!(after.generation, before.generation);
        assert_eq!(after.selection, before.selection);
        assert!(!after.can_undo);
    }
}
