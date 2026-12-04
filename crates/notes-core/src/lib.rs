// SPDX-License-Identifier: GPL-3.0-or-later
//! Headless RS Notes domain and contract types.
//! Runtime, storage, services and editor execution are assigned to later tasks.

pub mod api;
mod domain;
mod error;

/// Provisional editor data contract; execution belongs to CORE-010 and E1/E2.
pub mod editor {
    pub use crate::api::editor_types::*;
    pub use crate::domain::{ByteRange, EditorMode};
}

// Internal shared parser; consumers arrive in CORE-010 and CORE-006/007.
mod markdown;
