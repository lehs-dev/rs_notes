// SPDX-License-Identifier: GPL-3.0-or-later
//! Search-only normalization and bounded MATCH expression compilation.
//! Callers must bind the returned expression as a SQL parameter.

use crate::api::{CoreError, Effect, ErrorCode, RecoveryHint};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

const MAX_QUERY_BYTES: usize = 4096;
const MAX_TERMS: usize = 128;

pub(super) fn invalid_query() -> CoreError {
    CoreError {
        code: ErrorCode::InvalidSearchQuery,
        effect: Effect::NoChange,
        context: Default::default(),
        recovery: RecoveryHint::None,
    }
}

/// Display strings and authoritative Markdown never pass through this function.
pub(crate) fn normalize(text: &str) -> String {
    caseless::default_case_fold_str(text)
        .nfd()
        .filter(|ch| !is_combining_mark(*ch))
        .map(|ch| if ch == 'đ' { 'd' } else { ch })
        .collect()
}

pub(super) fn checked_text(text: &str) -> Result<String, CoreError> {
    if text.len() > MAX_QUERY_BYTES || text.contains('\0') {
        return Err(invalid_query());
    }
    Ok(normalize(text.trim()))
}

/// None means no searchable tokens; never submit an empty MATCH expression.
/// Only generated quoted terms, AND, and prefix operators enter the grammar.
/// Unclosed quotes are explicitly rejected rather than interpreted as syntax.
pub(crate) fn compile_match(text: &str) -> Result<Option<String>, CoreError> {
    let normalized = checked_text(text)?;
    let mut terms = Vec::new();
    for (index, segment) in normalized.split('"').enumerate() {
        let phrase = index % 2 == 1;
        let tokens = segment
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|token| !token.is_empty());
        if phrase {
            let words = tokens.collect::<Vec<_>>();
            if words.len() > MAX_TERMS {
                return Err(invalid_query());
            }
            if !words.is_empty() {
                terms.push(format!("\"{}\"", words.join(" ")));
            }
        } else {
            for token in tokens {
                terms.push(format!("\"{token}\"*"));
                if terms.len() > MAX_TERMS {
                    return Err(invalid_query());
                }
            }
        }
        if terms.len() > MAX_TERMS {
            return Err(invalid_query());
        }
    }
    if !normalized
        .bytes()
        .filter(|byte| *byte == b'"')
        .count()
        .is_multiple_of(2)
    {
        return Err(invalid_query());
    }
    Ok((!terms.is_empty()).then(|| terms.join(" AND ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vietnamese_and_casefold_are_search_only() {
        assert_eq!(
            normalize("Đặng ĐIỆN thoại Straße"),
            "dang dien thoai strasse"
        );
        assert_eq!(normalize("a\u{0301}"), "a");
    }

    #[test]
    fn phrases_and_prefix_terms_have_distinct_grammar() {
        assert_eq!(
            compile_match("điện \"ghi chú\" thoại").unwrap().as_deref(),
            Some("\"dien\"* AND \"ghi chu\" AND \"thoai\"*")
        );
    }

    #[test]
    fn user_operators_are_quoted_as_data() {
        assert_eq!(
            compile_match("title:foo OR NEAR(bar*) -baz")
                .unwrap()
                .as_deref(),
            Some("\"title\"* AND \"foo\"* AND \"or\"* AND \"near\"* AND \"bar\"* AND \"baz\"*")
        );
    }

    #[test]
    fn empty_punctuation_and_malformed_queries_are_distinct() {
        assert!(compile_match("  -- *** ").unwrap().is_none());
        assert!(compile_match("").unwrap().is_none());
        assert_eq!(
            compile_match("\"unfinished").unwrap_err().code,
            ErrorCode::InvalidSearchQuery
        );
        assert!(compile_match("x\0y").is_err());
        assert!(compile_match(&"a".repeat(MAX_QUERY_BYTES + 1)).is_err());
        assert!(compile_match(&"a ".repeat(MAX_TERMS + 1)).is_err());
    }
}
