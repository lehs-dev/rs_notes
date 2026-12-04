// SPDX-License-Identifier: GPL-3.0-or-later
//! E1 fixture development: actual source bytes and semantic projection are oracles.
use super::*;
use crate::api::ErrorCode;

fn ok<T>(result: Result<T, EditorError>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("editor fixture failed: {:?}", error.code),
    }
}

fn select(session: &EditorSession, anchor: usize, focus: usize) -> Selection {
    Selection {
        anchor,
        focus,
        ..session.snapshot().selection
    }
}

fn apply(
    session: &mut EditorSession,
    anchor: usize,
    focus: usize,
    operation: EditOperation,
) -> Result<EditReceipt, EditorError> {
    let selection = select(session, anchor, focus);
    session.apply(EditRequest {
        expected_generation: selection.draft_generation,
        expected_projection: selection.projection_generation,
        selection,
        operation,
    })
}

fn rich(body: &str) -> EditorSession {
    let session = ok(EditorSession::open(body.into(), EditorMode::Rich));
    assert_eq!(session.snapshot().mode, EditorMode::Rich);
    session
}

#[test]
fn no_edit_open_switch_and_close_preserves_fixture_bytes() {
    for body in [
        "",
        "# Tiếng Việt\r\n\r\n**bold** and *italic*\r\n",
        "- [x] item\n  - nested\n",
        "[label][ref]\n\n[ref]: https://example.test\n",
        "raw <b>HTML</b>\n",
        "| a | b |\n| --- | --- |\n| x | y |\n",
        "```rust\ncode\n```\n",
        "line  \r\nnext\r\n",
        "e\u{301} 😀",
        "unsupported <script>bad</script>",
    ] {
        let mut session = ok(EditorSession::open(body.into(), EditorMode::Rich));
        assert_eq!(session.snapshot().body, body);
        let generation = session.snapshot().generation;
        ok(session.set_mode(EditorMode::Source));
        ok(session.set_mode(EditorMode::Rich));
        assert_eq!(session.snapshot().body.as_bytes(), body.as_bytes());
        assert_eq!(session.snapshot().generation, generation);
        assert!(!session.snapshot().can_undo);
    }
}

#[test]
fn source_edits_stale_generation_and_cross_mode_history() {
    let mut session = ok(EditorSession::open("Tiếng Việt".into(), EditorMode::Source));
    let old = session.snapshot().selection;
    let receipt = ok(apply(
        &mut session,
        0,
        0,
        EditOperation::InsertText { text: "# ".into() },
    ));
    assert!(receipt.changed);
    assert_eq!(receipt.snapshot.body, "# Tiếng Việt");
    let stale = session.apply(EditRequest {
        expected_generation: old.draft_generation,
        expected_projection: old.projection_generation,
        selection: old,
        operation: EditOperation::InsertText {
            text: "retained".into(),
        },
    });
    assert!(
        matches!(stale, Err(error) if error.code == ErrorCode::StaleProjection && error.recovery_candidate.as_deref() == Some("retained"))
    );
    ok(session.set_mode(EditorMode::Rich));
    assert_eq!(ok(session.undo()).snapshot.body, "Tiếng Việt");
    assert_eq!(ok(session.redo()).snapshot.body, "# Tiếng Việt");
    assert_eq!(session.snapshot().generation.get(), 3);
}

#[test]
fn rich_typing_patches_only_literal_span_and_preserves_crlf() {
    let mut session = rich("# Title\r\n\r\nHello **world**.\r\n");
    let snapshot = session.snapshot();
    let projection = snapshot.projection.unwrap();
    let start = projection.visible_text.find("world").unwrap();
    let receipt = ok(apply(
        &mut session,
        start,
        start + 5,
        EditOperation::InsertText {
            text: "Rust".into(),
        },
    ));
    assert_eq!(receipt.snapshot.body, "# Title\r\n\r\nHello **Rust**.\r\n");
    assert_eq!(ok(session.undo()).snapshot.body, snapshot.body);
    assert_eq!(
        ok(session.redo()).snapshot.body,
        "# Title\r\n\r\nHello **Rust**.\r\n"
    );
}

#[test]
fn selected_inline_format_and_removal_have_logical_history() {
    let mut session = rich("hello world");
    let receipt = ok(apply(
        &mut session,
        6,
        11,
        EditOperation::SetInlineMark {
            mark: Mark::Bold,
            enabled: true,
        },
    ));
    assert_eq!(receipt.snapshot.body, "hello **world**");
    assert_eq!(
        receipt.snapshot.projection.as_ref().unwrap().visible_text,
        "hello world\n"
    );
    let receipt = ok(apply(
        &mut session,
        6,
        11,
        EditOperation::SetInlineMark {
            mark: Mark::Bold,
            enabled: false,
        },
    ));
    assert_eq!(receipt.snapshot.body, "hello world");
    assert_eq!(ok(session.undo()).snapshot.body, "hello **world**");
    assert_eq!(ok(session.redo()).snapshot.body, "hello world");
}

#[test]
fn typing_marks_and_mode_switch_do_not_dirty_body() {
    let mut session = rich("hello");
    let before = session.snapshot().generation;
    let result = ok(apply(
        &mut session,
        5,
        5,
        EditOperation::SetInlineMark {
            mark: Mark::Italic,
            enabled: true,
        },
    ));
    assert!(!result.changed);
    assert_eq!(result.snapshot.generation, before);
    assert_eq!(result.snapshot.typing_marks, vec![Mark::Italic]);
    ok(session.set_mode(EditorMode::Source));
    assert_eq!(session.snapshot().generation, before);
    assert!(!session.snapshot().can_undo);
}

#[test]
fn checkbox_is_one_transaction_and_node_ids_are_projection_scoped() {
    let mut session = rich("- [ ] task\n");
    let snapshot = session.snapshot();
    let projection = snapshot.projection.unwrap();
    let id = mapping::nodes(&projection.blocks)
        .find(|node| matches!(node.kind, NodeKind::ListItem { task: Some(false) }))
        .unwrap()
        .id;
    let receipt = ok(apply(
        &mut session,
        0,
        0,
        EditOperation::ToggleTask { node_id: id },
    ));
    assert_eq!(receipt.snapshot.body, "- [x] task\n");
    assert_eq!(ok(session.undo()).snapshot.body, "- [ ] task\n");
    assert_eq!(ok(session.redo()).snapshot.body, "- [x] task\n");
}

#[test]
fn protected_edit_is_rejected_or_source_only_and_input_retained() {
    let body = "Title\n\n```\nsecret\n```\n";
    let mut session = ok(EditorSession::open(body.into(), EditorMode::Rich));
    if let Some(projection) = session.snapshot().projection {
        let start = projection.visible_text.find("secret").unwrap();
        let result = apply(
            &mut session,
            start,
            start + 6,
            EditOperation::InsertText {
                text: "candidate".into(),
            },
        );
        assert!(
            matches!(result, Err(error) if error.recovery_candidate.as_deref() == Some("candidate"))
        );
    } else {
        assert_eq!(session.snapshot().mode, EditorMode::Source);
    }
    assert_eq!(session.snapshot().body, body);
}

#[test]
fn source_only_reference_and_invalid_body_are_explicit() {
    let body = "[label][ref]\n\n[ref]: https://example.test\n";
    let mut session = ok(EditorSession::open(body.into(), EditorMode::Rich));
    assert_eq!(session.snapshot().mode, EditorMode::Source);
    assert_eq!(
        session.snapshot().source_only_reason,
        Some(EditorNotice::SourceOnly)
    );
    assert!(
        matches!(EditorSession::open("x\0".into(), EditorMode::Source), Err(error) if error.code == ErrorCode::InvalidInput)
    );
    let result = apply(
        &mut session,
        0,
        0,
        EditOperation::InsertText { text: "\0".into() },
    );
    assert!(
        matches!(result, Err(error) if error.code == ErrorCode::InvalidInput && error.recovery_candidate.as_deref() == Some("\0"))
    );
    assert_eq!(session.snapshot().body, body);
}

#[test]
fn find_is_casefolded_grapheme_safe_and_copy_is_nonmutating() {
    let mut session = rich("Straße Tiếng e\u{301} 😀");
    let original = session.snapshot();
    let found = ok(session.find("STRASSE"));
    assert_eq!(found.len(), 1);
    let copied = ok(session.copy(select(&session, found[0].range.start, found[0].range.end)));
    assert_eq!(copied.plain, "Straße");
    let found = ok(session.find("e"));
    let projection = session.snapshot().projection.unwrap();
    assert!(
        found
            .iter()
            .any(|m| &projection.visible_text[m.range.start..m.range.end] == "e\u{301}")
    );
    ok(session.set_selection(select(&session, 0, 0)));
    assert_eq!(session.snapshot().generation, original.generation);
    assert_eq!(session.snapshot().body, original.body);
    assert!(!session.snapshot().can_undo);
}
