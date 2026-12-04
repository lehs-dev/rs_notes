// SPDX-License-Identifier: GPL-3.0-or-later
//! Checked conversion of Comrak's one-based byte columns to half-open UTF-8 spans.
use crate::domain::ByteRange;
use comrak::nodes::Sourcepos;
use std::ops::Range;

pub(super) struct LineIndex(Vec<Range<usize>>);

impl LineIndex {
    pub(super) fn new(source: &str) -> Self {
        let bytes = source.as_bytes();
        let mut lines = Vec::new();
        let mut start = 0;
        let mut index = 0;
        while index < bytes.len() {
            if matches!(bytes[index], b'\n' | b'\r') {
                lines.push(start..index);
                if bytes[index] == b'\r' && bytes.get(index + 1) == Some(&b'\n') {
                    index += 1;
                }
                start = index + 1;
            }
            index += 1;
        }
        lines.push(start..bytes.len());
        Self(lines)
    }

    // Comrak represents an inline break with an inclusive end column one
    // past the line's final content byte. Resolve that sentinel only for
    // recognized break nodes, checking the exact source spelling.
    pub(super) fn break_range(
        &self,
        source: &str,
        position: Sourcepos,
        hard: bool,
    ) -> Option<ByteRange> {
        if position.start.line != position.end.line {
            return None;
        }
        let index = position.start.line.checked_sub(1)?;
        let line = self.0.get(index)?;
        let next = self.0.get(index.checked_add(1)?)?;
        let start = line
            .start
            .checked_add(position.start.column.checked_sub(1)?)?;
        let marker = source.get(start..line.end)?;
        let newline = source.get(line.end..next.start)?;
        if !matches!(newline, "\n" | "\r\n" | "\r")
            || position.end.column
                != line
                    .end
                    .checked_sub(line.start)?
                    .checked_add(newline.len())?
        {
            return None;
        }
        let valid = if hard {
            marker == "\\" || (marker.len() >= 2 && marker.bytes().all(|b| b == b' '))
        } else {
            marker.is_empty() || marker == " "
        };
        let range = ByteRange {
            start,
            end: next.start,
        };
        (valid && range.is_valid_for(source)).then_some(range)
    }

    pub(super) fn range(&self, source: &str, position: Sourcepos) -> Option<ByteRange> {
        let first = self.0.get(position.start.line.checked_sub(1)?)?;
        let last = self.0.get(position.end.line.checked_sub(1)?)?;
        let start = first
            .start
            .checked_add(position.start.column.checked_sub(1)?)?;
        let end = last.start.checked_add(position.end.column)?;
        if start > first.end || end > last.end {
            return None;
        }
        let range = ByteRange { start, end };
        range.is_valid_for(source).then_some(range)
    }
}
