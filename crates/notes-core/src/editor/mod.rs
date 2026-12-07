// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure editor session. The Markdown body is the only authoritative draft.
//! All Rich edits are candidate source patches, never serialization of the projection.

pub use crate::api::editor_types::*;
pub use crate::domain::{ByteRange, EditorMode};

mod mapping;
mod paragraphs;
mod patch;
mod session;

pub use session::EditorSession;

#[cfg(test)]
mod tests;
