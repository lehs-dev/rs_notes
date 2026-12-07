// SPDX-License-Identifier: GPL-3.0-or-later
//! CORE-005 fixtures supporting E1, not the complete E1 editor gate.
use super::*;

fn parse_fixture(source: &str) -> ParsedMarkdown<'_> {
    parse(source, ProjectionGeneration::new(7)).expect("valid bounded fixture")
}

#[test]
fn derive_title_preview_without_destinations_or_markers() {
    let source = "# Tiếng **Việt**\n\n- [x] [label](https://example.test/hidden)\n- ![alt text](https://example.test/image)\n\n`code`\n\n---\n\n<script>secret html</script>\n";
    let parsed = parse_fixture(source);
    assert_eq!(parsed.source.as_bytes(), source.as_bytes());
    assert_eq!(parsed.derived.title.as_deref(), Some("Tiếng Việt"));
    assert_eq!(parsed.derived.preview, "label alt text code");
    assert!(!parsed.derived.visible_text.contains("example.test"));
    assert!(!parsed.derived.visible_text.contains("secret html"));
}

#[test]
fn blank_document_has_no_title_and_preview_is_grapheme_bounded() {
    let blank = parse_fixture(" \r\n\n---\n");
    assert!(blank.derived.title.is_none());
    assert!(blank.derived.preview.is_empty());
    let cluster = "e\u{301}";
    let source = format!("# Title\n\n{}", cluster.repeat(241));
    let parsed = parse_fixture(&source);
    assert_eq!(parsed.derived.preview, cluster.repeat(240));
    assert_eq!(parsed.derived.preview.graphemes(true).count(), 240);
}

#[test]
fn unicode_literal_mapping_has_exact_byte_ranges() {
    let source = "# Tiếng Việt\r\n\r\nHello **😀 world**.\r\n";
    let parsed = parse_fixture(source);
    let projection = parsed.projection.expect("simple supported mapping");
    assert_eq!(projection.generation, ProjectionGeneration::new(7));
    assert_eq!(parsed.source, source);
    let mut previous = 0;
    for entry in &projection.mapping {
        assert!(entry.visible.is_valid_for(&projection.visible_text));
        assert_eq!(entry.visible.start, previous);
        previous = entry.visible.end;
        if let SourceRepresentation::Source(range) = entry.representation {
            assert!(range.is_valid_for(source));
            assert_eq!(
                &source[range.start..range.end],
                &projection.visible_text[entry.visible.start..entry.visible.end]
            );
        }
    }
    assert_eq!(previous, projection.visible_text.len());
    assert!(projection.mapping.iter().any(|entry| matches!(entry.representation, SourceRepresentation::Source(r) if source[r.start..r.end].contains("😀"))));
}

#[test]
fn protected_blocks_keep_original_bytes_or_explicit_source_only() {
    let source =
        "# Title\r\n\r\n<table><tr><td>x</td></tr></table>\r\n\r\n```rust\r\nlet x = 1;\r\n```\r\n";
    let parsed = parse_fixture(source);
    assert_eq!(parsed.source.as_bytes(), source.as_bytes());
    assert!(parsed.derived.visible_text.contains("let x = 1;"));
    assert!(!parsed.derived.visible_text.contains("<table>"));
    if let Some(projection) = parsed.projection {
        assert!(
            projection
                .protected_ranges
                .iter()
                .any(|r| source[r.start..r.end].starts_with("<table>"))
        );
        assert!(
            projection
                .protected_ranges
                .iter()
                .any(|r| source[r.start..r.end].starts_with("```"))
        );
    } else {
        assert!(parsed.source_only_reason.is_some());
    }
}

#[test]
fn references_never_become_unverified_editable_ranges() {
    let source = "[label][shared]\n\n[shared]: https://example.test/private\n";
    let parsed = parse_fixture(source);
    assert_eq!(parsed.derived.title.as_deref(), Some("label"));
    assert!(parsed.projection.is_none());
    assert!(parsed.source_only_reason.is_some());
    assert_eq!(parsed.source, source);
}

#[test]
fn exact_whitespace_references_have_atomic_checked_source_ranges() {
    let source = "\\#&#32;Tiếng&#9;Việt&#32;";
    let parsed = parse_fixture(source);
    assert_eq!(parsed.source, source);
    let projection = parsed
        .projection
        .expect("checked whitespace reference mapping");
    assert_eq!(projection.visible_text, "# Tiếng\tViệt \n");
    let mut whitespace = Vec::new();
    for entry in &projection.mapping {
        if let SourceRepresentation::Source(range) = entry.representation {
            let raw = &source[range.start..range.end];
            if raw == "&#32;" || raw == "&#9;" {
                whitespace.push((
                    &projection.visible_text[entry.visible.start..entry.visible.end],
                    raw,
                ));
            }
        }
    }
    assert_eq!(
        whitespace,
        vec![(" ", "&#32;"), ("\t", "&#9;"), (" ", "&#32;")]
    );
    // This is not a permissive general entity decoder or HTML fallback.
    for source in ["x&#10;y", "x&amp;y", "x&#x20;y"] {
        assert!(parse_fixture(source).projection.is_none());
    }
}

#[test]
fn gfm_and_inert_html_are_handled_by_shared_parser() {
    let source =
        "# Title\n\n~~strike~~ and https://example.test\n\n| A | B |\n| --- | --- |\n| x | y |\n";
    let parsed = parse_fixture(source);
    assert!(
        parsed
            .derived
            .visible_text
            .contains("strike and https://example.test")
    );
    assert!(!parsed.derived.visible_text.contains("~~"));
    assert!(parsed.derived.visible_text.contains("A B"));
    assert!(parsed.derived.visible_text.contains("x y"));
    assert_eq!(parsed.source, source);
}

#[test]
fn resource_limits_and_invalid_body_are_explicit() {
    let generation = ProjectionGeneration::new(0);
    assert!(matches!(
        parse("x\0y", generation),
        Err(MarkdownError::InvalidBody)
    ));
    assert!(matches!(
        parse_with_limits("12345", generation, 4, 100, 100, 100),
        Err(MarkdownError::ResourceLimit)
    ));
    assert!(matches!(
        parse_with_limits("**nested**", generation, 100, 100, 1, 100),
        Err(MarkdownError::ResourceLimit)
    ));
    assert!(matches!(
        parse_with_limits("one\n\ntwo", generation, 100, 1, 100, 100),
        Err(MarkdownError::ResourceLimit)
    ));
    assert!(matches!(
        parse_with_limits("text", generation, 100, 100, 100, 0),
        Err(MarkdownError::ResourceLimit)
    ));
}

#[test]
fn catalog_derivation_distinguishes_resource_limits_from_invalid_source() {
    let source =
        "# Tiếng Việt\n\n[Label](https://example.test/private)\n\n<script>hidden</script>\n";
    let text = derive_text(source).unwrap().unwrap();
    assert_eq!(text.title.as_deref(), Some("Tiếng Việt"));
    assert!(text.visible_text.contains("Label"));
    assert!(!text.visible_text.contains("private"));
    assert!(!text.visible_text.contains("hidden"));

    let large = "x".repeat(MAX_SOURCE_BYTES + 1);
    assert!(matches!(
        parse(&large, ProjectionGeneration::default()),
        Err(MarkdownError::ResourceLimit)
    ));
    assert_eq!(derive_text(&large).unwrap(), None);
    let deep = format!("{}kept exactly\r\n", "> ".repeat(MAX_DEPTH + 1));
    assert_eq!(derive_text(&deep).unwrap(), None);
    assert_eq!(
        derive_text("invalid\0source"),
        Err(MarkdownError::InvalidBody)
    );
}

#[test]
fn sourcepos_conversion_checks_crlf_cr_unicode_and_invalid_positions() {
    let source = "é\r\n😀\rz\n";
    let index = LineIndex::new(source);
    assert_eq!(
        index.range(source, (1, 1, 1, 2).into()),
        Some(ByteRange { start: 0, end: 2 })
    );
    assert_eq!(
        index.range(source, (2, 1, 2, 4).into()),
        Some(ByteRange { start: 4, end: 8 })
    );
    assert_eq!(
        index.range(source, (3, 1, 3, 1).into()),
        Some(ByteRange { start: 9, end: 10 })
    );
    assert!(index.range(source, (1, 2, 1, 2).into()).is_none());
    assert!(index.range(source, (2, 1, 2, 8).into()).is_none());
}
