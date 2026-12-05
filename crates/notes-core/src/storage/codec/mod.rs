// SPDX-License-Identifier: GPL-3.0-or-later
//! Bounded codecs for authoritative metadata. Never mutate source on read.
//! Parsing errors carry no content or parser diagnostic text.

pub(crate) mod manifests;
pub(crate) mod note;
pub(crate) mod record;
mod yaml;

use super::failure;
use crate::error::{CoreError, ErrorCode};

const MAX_METADATA_BYTES: usize = 1024 * 1024;

pub(crate) fn invalid() -> CoreError {
    failure(ErrorCode::CorruptMetadata)
}

fn schema(value: Option<i64>) -> Result<(), CoreError> {
    match value {
        Some(1) => Ok(()),
        Some(_) => Err(failure(ErrorCode::UnsupportedSchema)),
        None => Err(invalid()),
    }
}

fn utf8(bytes: &[u8]) -> Result<&str, CoreError> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    if text.contains('\0') {
        return Err(invalid());
    }
    Ok(text)
}

#[cfg(test)]
mod tests;
