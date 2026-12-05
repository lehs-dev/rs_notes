// SPDX-License-Identifier: GPL-3.0-or-later
//! Actual GTK edit coordinates. Never infer source mutation from a
//! longest-common-prefix/suffix diff of a repeated projected string.

use super::char_byte;
use notes_core::api::ByteRange;

#[derive(Default)]
pub(crate) struct NativeIntent {
    edit: Option<Edit>,
    invalid: bool,
}

struct Edit {
    start: i32,
    end: i32,
    inserted: String,
}

impl NativeIntent {
    pub(crate) fn reject(&mut self) {
        self.invalid = true;
    }

    pub(crate) fn insert(&mut self, at: i32, text: &str) {
        if self.invalid {
            return;
        }
        if let Some(edit) = &mut self.edit {
            let Some(relative) = at
                .checked_sub(edit.start)
                .and_then(|offset| char_byte(&edit.inserted, offset))
            else {
                self.invalid = true;
                return;
            };
            edit.inserted.insert_str(relative, text);
        } else {
            self.edit = Some(Edit {
                start: at,
                end: at,
                inserted: text.to_owned(),
            });
        }
    }

    pub(crate) fn delete(&mut self, start: i32, end: i32) {
        if self.invalid {
            return;
        }
        if start < 0 || end < start {
            self.invalid = true;
        } else if start == end {
            // GTK may emit an empty range; it is not an edit.
        } else if self.edit.is_none() {
            self.edit = Some(Edit {
                start,
                end,
                inserted: String::new(),
            });
        } else {
            // Discontiguous or complex replacement: preserve the candidate,
            // but do not silently turn it into one guessed source patch.
            self.invalid = true;
        }
    }

    pub(crate) fn verify(self, before: &str, candidate: &str) -> Option<(ByteRange, String)> {
        if self.invalid {
            return None;
        }
        let edit = self.edit?;
        let start = char_byte(before, edit.start)?;
        let end = char_byte(before, edit.end)?;
        if start > end {
            return None;
        }
        let suffix_start = start.checked_add(edit.inserted.len())?;
        if candidate.get(..start)? != &before[..start]
            || candidate.get(start..suffix_start)? != edit.inserted
            || candidate.get(suffix_start..)? != &before[end..]
        {
            return None;
        }
        Some((ByteRange { start, end }, edit.inserted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_visible_text_keeps_actual_signal_coordinates() {
        let mut intent = NativeIntent::default();
        intent.delete(0, 1);
        let (range, inserted) = intent.verify("aaa", "aa").unwrap();
        assert_eq!((range.start, range.end), (0, 1));
        assert!(inserted.is_empty());
        let mut intent = NativeIntent::default();
        intent.insert(1, "a");
        assert_eq!(intent.verify("aaa", "aaaa").unwrap().0.start, 1);
    }

    #[test]
    fn replacement_is_one_verified_unicode_patch() {
        let mut intent = NativeIntent::default();
        intent.delete(1, 3);
        intent.insert(1, "ệ");
        intent.insert(2, "😀");
        let (range, inserted) = intent.verify("ađ😀z", "aệ😀z").unwrap();
        assert_eq!(&"ađ😀z"[range.start..range.end], "đ😀");
        assert_eq!(inserted, "ệ😀");
    }

    #[test]
    fn unexpected_or_discontiguous_native_changes_are_not_authorized() {
        let mut intent = NativeIntent::default();
        intent.delete(0, 1);
        assert!(intent.verify("ab", "a").is_none());
        let mut intent = NativeIntent::default();
        intent.insert(0, "x");
        intent.insert(3, "y");
        assert!(intent.verify("ab", "xaby").is_none());
        assert!(NativeIntent::default().verify("ab", "changed").is_none());
    }
}
