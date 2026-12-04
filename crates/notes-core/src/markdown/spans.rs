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
