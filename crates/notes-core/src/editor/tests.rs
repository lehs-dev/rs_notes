// SPDX-License-Identifier: GPL-3.0-or-later
//! E1 fixture development: actual source bytes and semantic projection are oracles.
use super::*;
use crate::api::ErrorCode;

#[track_caller]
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
fn rich_typing_accepts_ordinary_words_after_literal_markdown_delimiters() {
    for text in [
        "# Tiếng Việt 😀",
        "hello world",
        "**plain words**",
        "  leading",
        "space ",
        "\t tab",
    ] {
        let mut session = rich("");
        let mut typed = String::new();
        for ch in text.chars() {
            let snapshot = session.snapshot();
            let result = apply(
                &mut session,
                snapshot.selection.anchor,
                snapshot.selection.focus,
                EditOperation::InsertText {
                    text: ch.to_string(),
                },
            );
            let receipt = result.unwrap_or_else(|error| {
                panic!(
                    "typing {ch:?} after {typed:?} in {:?} failed: {:?}",
                    snapshot.body, error.code
                )
            });
            typed.push(ch);
            assert_eq!(receipt.snapshot.mode, EditorMode::Rich);
            assert_eq!(
                receipt
                    .snapshot
                    .projection
                    .unwrap()
                    .visible_text
                    .trim_end_matches('\n'),
                typed
            );
        }
    }
}

#[test]
fn rich_boundary_whitespace_preserves_marks_and_history() {
    for mark in [Mark::Bold, Mark::Italic, Mark::Strike, Mark::Code] {
        let mut session = rich("");
        ok(apply(
            &mut session,
            0,
            0,
            EditOperation::SetInlineMark {
                mark,
                enabled: true,
            },
        ));
        let mut typed = String::new();
        let mut bodies = Vec::new();
        for ch in "Tiếng Việt ".chars() {
            let snapshot = session.snapshot();
            bodies.push(snapshot.body);
            let receipt = ok(apply(
                &mut session,
                snapshot.selection.anchor,
                snapshot.selection.focus,
                EditOperation::InsertText {
                    text: ch.to_string(),
                },
            ));
            typed.push(ch);
            assert_eq!(
                receipt
                    .snapshot
                    .projection
                    .unwrap()
                    .visible_text
                    .trim_end_matches('\n'),
                typed
            );
            assert!(receipt.snapshot.typing_marks.contains(&mark));
        }
        let final_body = session.snapshot().body;
        for body in bodies.iter().rev() {
            assert_eq!(ok(session.undo()).snapshot.body, *body);
        }
        for _ in &bodies {
            ok(session.redo());
        }
        assert_eq!(session.snapshot().body, final_body);
        ok(session.set_mode(EditorMode::Source));
        assert_eq!(session.snapshot().body, final_body);
        ok(session.set_mode(EditorMode::Rich));
        assert_eq!(
            session.snapshot().projection.unwrap().visible_text,
            "Tiếng Việt \n"
        );
    }
}

#[test]
fn removing_marks_preserves_visible_boundary_whitespace() {
    for mark in [Mark::Bold, Mark::Italic, Mark::Strike, Mark::Code] {
        for text in ["Hello ", " Hello", " "] {
            let mut session = rich("");
            ok(apply(
                &mut session,
                0,
                0,
                EditOperation::SetInlineMark {
                    mark,
                    enabled: true,
                },
            ));
            ok(apply(
                &mut session,
                0,
                0,
                EditOperation::InsertText { text: text.into() },
            ));
            let marked = session.snapshot().body;
            let result = apply(
                &mut session,
                0,
                text.len(),
                EditOperation::SetInlineMark {
                    mark,
                    enabled: false,
                },
            );
            let receipt = result.unwrap_or_else(|error| {
                panic!("removing {mark:?} from {marked:?} failed: {:?}", error.code)
            });
            assert_eq!(
                receipt.snapshot.projection.unwrap().visible_text,
                format!("{text}\n")
            );
            let plain = receipt.snapshot.body;
            assert_eq!(ok(session.undo()).snapshot.body, marked);
            assert_eq!(ok(session.redo()).snapshot.body, plain);
        }
    }
}

#[test]
fn rich_enter_at_end_keeps_next_character_in_new_paragraph() {
    for original in ["hello", "hello\n", "hello\r\n", ""] {
        let mut session = rich(original);
        let at = original.trim_end_matches(['\r', '\n']).len();
        let receipt = ok(apply(&mut session, at, at, EditOperation::SplitBlock));
        assert_eq!(receipt.snapshot.selection.focus, at + 1);
        let caret = receipt.snapshot.selection.focus;
        let split_body = receipt.snapshot.body;
        let merged = ok(apply(
            &mut session,
            caret,
            caret,
            EditOperation::MergeBackward,
        ));
        assert_eq!(merged.snapshot.body, original);
        assert_eq!(ok(session.undo()).snapshot.body, split_body);
        let receipt = ok(apply(
            &mut session,
            caret,
            caret,
            EditOperation::InsertText {
                text: "world".into(),
            },
        ));
        assert_eq!(
            receipt.snapshot.body,
            format!("{}\n\nworld{}", &original[..at], &original[at..])
        );
        assert_eq!(
            ok(session.undo()).snapshot.body,
            format!("{}\n\n{}", &original[..at], &original[at..])
        );
        assert_eq!(ok(session.undo()).snapshot.body, original);
    }
}

#[test]
fn rich_repeated_enter_keeps_empty_paragraph_carets_and_source() {
    for original in ["hello", ""] {
        let mut session = rich(original);
        let mut caret = original.len();
        for count in 1..=3 {
            let receipt = ok(apply(&mut session, caret, caret, EditOperation::SplitBlock));
            caret = receipt.snapshot.selection.focus;
            assert_eq!(
                receipt.snapshot.body,
                format!("{original}{}", "\n\n".repeat(count))
            );
            assert_eq!(caret, original.len() + count);
        }
        let receipt = ok(apply(
            &mut session,
            caret,
            caret,
            EditOperation::InsertText {
                text: "next".into(),
            },
        ));
        assert_eq!(receipt.snapshot.body, format!("{original}\n\n\n\n\n\nnext"));
        assert_eq!(
            receipt.snapshot.projection.unwrap().visible_text,
            format!("{original}\n\n\nnext\n")
        );
    }
}

#[test]
fn rich_empty_paragraphs_keep_typing_mark_validation_consistent() {
    let original = "top\r\n\r\n\r\n\r\n**word**";
    let mut session = rich(original);
    let snapshot = session.snapshot();
    let at = snapshot
        .projection
        .unwrap()
        .visible_text
        .find("word")
        .unwrap()
        + 4;
    ok(apply(
        &mut session,
        at,
        at,
        EditOperation::SetInlineMark {
            mark: Mark::Bold,
            enabled: false,
        },
    ));
    let receipt = ok(apply(
        &mut session,
        at,
        at,
        EditOperation::InsertText {
            text: " plain ".into(),
        },
    ));
    assert_eq!(
        receipt.snapshot.projection.unwrap().visible_text,
        "top\n\nword plain \n"
    );
    assert!(
        receipt
            .snapshot
            .body
            .starts_with("top\r\n\r\n\r\n\r\n**word**")
    );
    assert!(!receipt.snapshot.typing_marks.contains(&Mark::Bold));
    assert_eq!(ok(session.undo()).snapshot.body, original);
}

#[test]
fn excessive_empty_paragraphs_fall_back_without_changing_source() {
    let original = "\n\n".repeat(crate::markdown::MAX_NODES + 1);
    let session = ok(EditorSession::open(original.clone(), EditorMode::Rich));
    assert_eq!(session.snapshot().mode, EditorMode::Source);
    assert_eq!(session.snapshot().body, original);
    assert_eq!(
        session.snapshot().source_only_reason,
        Some(EditorNotice::SourceOnly)
    );
}

#[test]
fn typing_at_list_item_start_uses_its_literal_source_boundary() {
    let body =
        "# Title\n\nA paragraph.\n\n## List\n\n- Tiếng Việt\n- second\n\n7. numbered\n8. last\n";
    let mut session = rich(body);
    let snapshot = session.snapshot();
    let at = snapshot
        .projection
        .as_ref()
        .unwrap()
        .visible_text
        .find("Tiếng Việt")
        .unwrap();
    let result = apply(
        &mut session,
        at,
        at,
        EditOperation::InsertText {
            text: "Mới ".into(),
        },
    );
    let receipt = result.unwrap_or_else(|error| {
        panic!(
            "first list literal insertion rejected: {:?}; retained {:?}",
            error.code, error.recovery_candidate
        )
    });
    assert_eq!(
        receipt.snapshot.body,
        body.replace("Tiếng Việt", "Mới Tiếng Việt")
    );
    let receipt = ok(apply(
        &mut session,
        at,
        at + 1,
        EditOperation::DeleteSelection,
    ));
    assert_eq!(
        receipt.snapshot.body,
        body.replace("Tiếng Việt", "ới Tiếng Việt")
    );
    ok(session.undo());
    assert_eq!(ok(session.undo()).snapshot.body, body);

    for (body, target) in [
        ("paragraph\n\n## Title\n", "Title"),
        ("paragraph\r\n\r\n> quoted\r\n", "quoted"),
        ("paragraph\n\n3. numbered\n", "numbered"),
        ("paragraph\n\n**bold**\n", "bold"),
        ("- first\n- second\n", "second"),
        ("- first\n  - nested\n", "nested"),
        ("first  \n**second**", "second"),
    ] {
        let mut session = rich(body);
        let snapshot = session.snapshot();
        let projection = snapshot.projection.as_ref().unwrap();
        let at = projection.visible_text.find(target).unwrap();
        let raw =
            super::mapping::to_source(body, projection, ByteRange { start: at, end: at }).unwrap();
        assert_eq!(
            raw,
            ByteRange {
                start: body.find(target).unwrap(),
                end: body.find(target).unwrap()
            }
        );
        let result = apply(
            &mut session,
            at,
            at,
            EditOperation::InsertText {
                text: "Mới ".into(),
            },
        );
        let receipt = result.unwrap_or_else(|error| {
            panic!(
                "line-start insertion in {body:?} rejected: {:?}; retained {:?}",
                error.code, error.recovery_candidate
            )
        });
        assert_eq!(
            receipt.snapshot.body,
            body.replace(target, &format!("Mới {target}"))
        );
        assert_eq!(ok(session.undo()).snapshot.body, body);
    }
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
        "\r\n\r\nfirst\r\n\r\n\r\n\r\nlast\r\n\r\n",
        "\n\n\n\n",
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

#[test]
fn all_inline_mark_variants_apply_and_remove_without_source_loss() {
    for (mark, marked) in [
        (Mark::Bold, "**world**"),
        (Mark::Italic, "*world*"),
        (Mark::Strike, "~~world~~"),
        (Mark::Code, "`world`"),
    ] {
        let mut session = rich("hello world");
        let receipt = ok(apply(
            &mut session,
            6,
            11,
            EditOperation::SetInlineMark {
                mark,
                enabled: true,
            },
        ));
        assert_eq!(receipt.snapshot.body, format!("hello {marked}"));
        assert_eq!(
            receipt.snapshot.projection.as_ref().unwrap().visible_text,
            "hello world\n"
        );
        let receipt = ok(apply(
            &mut session,
            6,
            11,
            EditOperation::SetInlineMark {
                mark,
                enabled: false,
            },
        ));
        assert_eq!(receipt.snapshot.body, "hello world");
    }
}

#[test]
fn literal_markup_is_escaped_and_remains_editable() {
    let mut session = rich("hello world");
    let receipt = ok(apply(
        &mut session,
        6,
        11,
        EditOperation::InsertText {
            text: "*literal*".into(),
        },
    ));
    assert_eq!(receipt.snapshot.body, "hello \\*literal\\*");
    assert_eq!(
        receipt.snapshot.projection.as_ref().unwrap().visible_text,
        "hello *literal*\n"
    );
    let receipt = ok(apply(
        &mut session,
        7,
        14,
        EditOperation::InsertText {
            text: "text".into(),
        },
    ));
    assert_eq!(receipt.snapshot.body, "hello \\*text\\*");
    assert_eq!(
        receipt.snapshot.projection.as_ref().unwrap().visible_text,
        "hello *text*\n"
    );
}

#[test]
fn all_single_block_styles_have_expected_canonical_source() {
    for (style, expected) in [
        (BlockStyle::H1, "# hello"),
        (BlockStyle::H2, "## hello"),
        (BlockStyle::H3, "### hello"),
        (BlockStyle::Quote, "> hello"),
        (BlockStyle::OrderedList, "1. hello"),
        (BlockStyle::UnorderedList, "- hello"),
        (BlockStyle::Checklist, "- [ ] hello"),
    ] {
        let mut session = rich("hello");
        let receipt = ok(apply(
            &mut session,
            0,
            5,
            EditOperation::SetBlockStyle { style },
        ));
        assert_eq!(receipt.snapshot.body, expected);
        assert_eq!(
            receipt.snapshot.projection.as_ref().unwrap().visible_text,
            "hello\n"
        );
        assert_eq!(
            ok(apply(
                &mut session,
                0,
                5,
                EditOperation::SetBlockStyle {
                    style: BlockStyle::Paragraph
                }
            ))
            .snapshot
            .body,
            "hello"
        );
    }
}

#[test]
fn split_merge_and_list_continuation_are_source_patches() {
    let mut session = rich("helloworld");
    assert_eq!(
        ok(apply(&mut session, 5, 5, EditOperation::SplitBlock))
            .snapshot
            .body,
        "hello\n\nworld"
    );
    assert_eq!(
        ok(apply(&mut session, 6, 6, EditOperation::MergeBackward))
            .snapshot
            .body,
        "helloworld"
    );
    let mut session = rich("3. firstsecond");
    assert_eq!(
        ok(apply(&mut session, 5, 5, EditOperation::SplitBlock))
            .snapshot
            .body,
        "3. first\n4. second"
    );
    let mut session = rich("- [x] firstsecond");
    assert_eq!(
        ok(apply(&mut session, 5, 5, EditOperation::SplitBlock))
            .snapshot
            .body,
        "- [x] first\n- [ ] second"
    );
}

#[test]
fn list_indent_outdent_preserves_item_text_and_history() {
    let mut session = rich("- one\n- two");
    let receipt = ok(apply(&mut session, 4, 4, EditOperation::Indent));
    assert_eq!(receipt.snapshot.body, "- one\n  - two");
    let receipt = ok(apply(&mut session, 4, 4, EditOperation::Outdent));
    assert_eq!(receipt.snapshot.body, "- one\n- two");
    assert_eq!(ok(session.undo()).snapshot.body, "- one\n  - two");
}

#[test]
fn link_set_remove_and_rule_are_semantically_checked() {
    let mut session = rich("hello world");
    let receipt = ok(apply(
        &mut session,
        6,
        11,
        EditOperation::SetLink {
            label: "world".into(),
            target: "https://example.test".into(),
        },
    ));
    assert_eq!(
        receipt.snapshot.body,
        "hello [world](<https://example.test>)"
    );
    let receipt = ok(apply(&mut session, 6, 11, EditOperation::RemoveLink));
    assert_eq!(receipt.snapshot.body, "hello world");
    let result = apply(
        &mut session,
        6,
        11,
        EditOperation::SetLink {
            label: "world".into(),
            target: "javascript:alert(1)".into(),
        },
    );
    assert!(matches!(result, Err(error) if error.code == ErrorCode::UnsupportedEdit));
    assert_eq!(session.snapshot().body, "hello world");
    let mut session = rich("helloworld");
    let receipt = ok(apply(&mut session, 5, 5, EditOperation::InsertRule));
    assert_eq!(receipt.snapshot.body, "hello\n\n---\n\nworld");
    assert!(
        mapping::nodes(&receipt.snapshot.projection.unwrap().blocks)
            .any(|node| matches!(node.kind, NodeKind::Rule))
    );
}

#[test]
fn protected_neighbor_bytes_and_explicit_markdown_paste_are_preserved() {
    let mut session = rich("hello\r\n\r\n```\r\nprotected\r\n```\r\n");
    let receipt = ok(apply(
        &mut session,
        0,
        5,
        EditOperation::InsertText {
            text: "world".into(),
        },
    ));
    assert_eq!(
        receipt.snapshot.body,
        "world\r\n\r\n```\r\nprotected\r\n```\r\n"
    );
    let mut session = rich("hello");
    let paste = "[label][ref]\n\n[ref]: https://example.test\n";
    let receipt = ok(apply(
        &mut session,
        0,
        5,
        EditOperation::PasteMarkdown { text: paste.into() },
    ));
    assert_eq!(receipt.snapshot.body, paste);
    assert_eq!(receipt.snapshot.mode, EditorMode::Source);
    assert_eq!(receipt.notice, Some(EditorNotice::SourceOnly));
    assert_eq!(ok(session.undo()).snapshot.body, "hello");
}

#[test]
fn history_is_bounded_and_new_edit_clears_redo() {
    let mut session = ok(EditorSession::open(String::new(), EditorMode::Source));
    for i in 0..105 {
        ok(apply(
            &mut session,
            i,
            i,
            EditOperation::InsertText { text: "x".into() },
        ));
    }
    for _ in 0..100 {
        assert!(ok(session.undo()).changed);
    }
    assert!(!ok(session.undo()).changed);
    assert_eq!(session.snapshot().body, "xxxxx");
    assert!(session.snapshot().can_redo);
    ok(apply(
        &mut session,
        0,
        0,
        EditOperation::InsertText { text: "y".into() },
    ));
    assert!(!session.snapshot().can_redo);
}

#[test]
fn trailing_empty_list_item_can_exit_without_losing_previous_item() {
    let mut session = rich("- task");
    let receipt = ok(apply(&mut session, 4, 4, EditOperation::SplitBlock));
    assert_eq!(receipt.snapshot.body, "- task\n- ");
    let caret = receipt.snapshot.selection.focus;
    assert_eq!(
        caret,
        receipt
            .snapshot
            .projection
            .as_ref()
            .unwrap()
            .visible_text
            .len()
    );
    let receipt = ok(apply(&mut session, caret, caret, EditOperation::SplitBlock));
    assert_eq!(receipt.snapshot.body, "- task\n");
}

#[test]
fn caret_typing_marks_survive_consecutive_literal_inserts() {
    let mut session = rich("");
    ok(apply(
        &mut session,
        0,
        0,
        EditOperation::SetInlineMark {
            mark: Mark::Bold,
            enabled: true,
        },
    ));
    let receipt = ok(apply(
        &mut session,
        0,
        0,
        EditOperation::InsertText {
            text: "hello".into(),
        },
    ));
    assert_eq!(receipt.snapshot.body, "**hello**");
    let caret = receipt.snapshot.selection.focus;
    let receipt = ok(apply(
        &mut session,
        caret,
        caret,
        EditOperation::InsertText { text: "!".into() },
    ));
    assert_eq!(receipt.snapshot.body, "**hello\\!**");
    assert_eq!(
        receipt.snapshot.projection.as_ref().unwrap().visible_text,
        "hello!\n"
    );
}

#[test]
fn rich_copy_retains_selected_markup_without_html_execution() {
    let session = rich("left **bold** and *italic* right");
    let projection = session.snapshot().projection.unwrap();
    let start = projection.visible_text.find("bold").unwrap();
    let copied = ok(session.copy(select(&session, start, start + 4)));
    assert_eq!(copied.plain, "bold");
    assert_eq!(copied.markdown.as_deref(), Some("**bold**"));
    let end = projection.visible_text.find("italic").unwrap() + 6;
    let copied = ok(session.copy(select(&session, start, end)));
    assert_eq!(copied.plain, "bold and italic");
    assert_eq!(copied.markdown.as_deref(), Some("**bold** and *italic*"));
    assert!(copied.sanitized_html.is_none());
    assert!(!session.snapshot().can_undo);
}

#[test]
fn multiple_touched_paragraphs_format_in_one_transaction() {
    let mut session = rich("first\r\n\r\nsecond");
    let receipt = ok(apply(
        &mut session,
        1,
        9,
        EditOperation::SetBlockStyle {
            style: BlockStyle::H2,
        },
    ));
    assert_eq!(receipt.snapshot.body, "## first\r\n\r\n## second");
    assert_eq!(
        mapping::nodes(&receipt.snapshot.projection.unwrap().blocks)
            .filter(|node| matches!(node.kind, NodeKind::Heading(2)))
            .count(),
        2
    );
    assert_eq!(ok(session.undo()).snapshot.body, "first\r\n\r\nsecond");
}

#[test]
fn adjacent_delimiters_and_unicode_keep_unaffected_formatting() {
    let mut session = rich("**bold** *Tiếng* e\u{301}");
    let projection = session.snapshot().projection.unwrap();
    let start = projection.visible_text.find("Tiếng").unwrap();
    let receipt = ok(apply(
        &mut session,
        start,
        start + "Tiếng".len(),
        EditOperation::InsertText {
            text: "Việt".into(),
        },
    ));
    assert_eq!(receipt.snapshot.body, "**bold** *Việt* e\u{301}");
}

#[test]
fn source_fallback_cannot_bypass_protected_semantics() {
    let body = "hello\n\n```\nprotected\n```\n";
    let mut session = rich(body);
    let before = session.snapshot();
    let paste = "[label][ref]\n\n[ref]: https://example.test\n";
    let result = apply(
        &mut session,
        0,
        5,
        EditOperation::PasteMarkdown { text: paste.into() },
    );
    assert!(matches!(result, Err(error) if error.recovery_candidate.as_deref() == Some(paste)));
    assert_eq!(session.snapshot().body, body);
    assert_eq!(session.snapshot().generation, before.generation);
    assert!(!session.snapshot().can_undo);
}

#[test]
fn edit_existing_link_at_caret_replaces_whole_label_and_checks_target() {
    let mut session = rich("before [label](https://example.test) after");
    let receipt = ok(apply(
        &mut session,
        9,
        9,
        EditOperation::SetLink {
            label: "new".into(),
            target: "https://example.test/?a=1&amp;b=2".into(),
        },
    ));
    assert_eq!(
        receipt.snapshot.projection.as_ref().unwrap().visible_text,
        "before new after\n"
    );
    assert!(mapping::nodes(&receipt.snapshot.projection.unwrap().blocks).any(|node| {
        matches!(&node.kind, NodeKind::Link { target } if target == "https://example.test/?a=1&amp;b=2")
    }));
    assert_eq!(
        ok(session.undo()).snapshot.body,
        "before [label](https://example.test) after"
    );
}

#[test]
fn projection_generation_rejects_stale_selection_after_mode_roundtrip() {
    let mut session = rich("hello");
    let selection = session.snapshot().selection;
    ok(session.set_mode(EditorMode::Source));
    ok(session.set_mode(EditorMode::Rich));
    let result = session.apply(EditRequest {
        expected_generation: selection.draft_generation,
        expected_projection: selection.projection_generation,
        selection,
        operation: EditOperation::InsertText {
            text: "retained".into(),
        },
    });
    assert!(
        matches!(result, Err(error) if error.code == ErrorCode::StaleProjection && error.recovery_candidate.as_deref() == Some("retained"))
    );
    assert_eq!(session.snapshot().body, "hello");
    assert!(!session.snapshot().can_undo);
}

#[test]
fn soft_and_hard_breaks_are_editable_source_spans() {
    for body in ["first\nsecond", "first  \r\nsecond", "first\\\nsecond"] {
        let mut session = rich(body);
        let snapshot = session.snapshot();
        assert_eq!(
            snapshot.projection.as_ref().unwrap().visible_text,
            "first\nsecond\n"
        );
        let receipt = ok(apply(
            &mut session,
            5,
            6,
            EditOperation::InsertText { text: " ".into() },
        ));
        assert_eq!(receipt.snapshot.body, "first second");
        assert_eq!(ok(session.undo()).snapshot.body, body);
    }
}

#[test]
fn mixed_inline_selection_applies_and_removes_mark_atomically() {
    let mut session = rich("**bold** plain");
    let receipt = ok(apply(
        &mut session,
        0,
        10,
        EditOperation::SetInlineMark {
            mark: Mark::Bold,
            enabled: true,
        },
    ));
    assert_eq!(receipt.snapshot.body, "**bold** **plain**");
    assert_eq!(receipt.snapshot.generation.get(), 1);
    let receipt = ok(apply(
        &mut session,
        0,
        10,
        EditOperation::SetInlineMark {
            mark: Mark::Bold,
            enabled: false,
        },
    ));
    assert_eq!(receipt.snapshot.body, "bold plain");
    assert_eq!(receipt.snapshot.generation.get(), 2);
    assert_eq!(ok(session.undo()).snapshot.body, "**bold** **plain**");
    assert_eq!(ok(session.undo()).snapshot.body, "**bold** plain");
}

#[test]
fn mixed_format_cannot_change_protected_content() {
    let body = "plain ![alt](https://example.test/image) text";
    let mut session = rich(body);
    let end = session
        .snapshot()
        .projection
        .unwrap()
        .visible_text
        .trim_end_matches('\n')
        .len();
    let result = apply(
        &mut session,
        0,
        end,
        EditOperation::SetInlineMark {
            mark: Mark::Bold,
            enabled: true,
        },
    );
    assert!(matches!(result, Err(error) if error.code == ErrorCode::ProtectedRange));
    assert_eq!(session.snapshot().body, body);
    assert!(!session.snapshot().can_undo);
}

#[test]
fn disabling_caret_mark_changes_only_subsequent_input() {
    let mut session = rich("**hello**");
    let receipt = ok(apply(
        &mut session,
        5,
        5,
        EditOperation::SetInlineMark {
            mark: Mark::Bold,
            enabled: false,
        },
    ));
    assert!(!receipt.changed);
    assert_eq!(receipt.snapshot.body, "**hello**");
    let receipt = ok(apply(
        &mut session,
        5,
        5,
        EditOperation::InsertText {
            text: "world".into(),
        },
    ));
    assert_eq!(receipt.snapshot.body, "**hello**world");
    assert_eq!(receipt.snapshot.selection.focus, 10);
    assert_eq!(ok(session.undo()).snapshot.body, "**hello**");
    assert_eq!(ok(session.redo()).snapshot.body, "**hello**world");
}

#[test]
fn typing_marks_do_not_leak_to_a_new_request_selection() {
    let mut session = rich("hello world");
    ok(apply(
        &mut session,
        0,
        0,
        EditOperation::SetInlineMark {
            mark: Mark::Bold,
            enabled: true,
        },
    ));
    let receipt = ok(apply(
        &mut session,
        11,
        11,
        EditOperation::InsertText { text: "!".into() },
    ));
    assert_eq!(receipt.snapshot.body, "hello world\\!");
    assert!(receipt.snapshot.typing_marks.is_empty());
}
