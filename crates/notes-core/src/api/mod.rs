// SPDX-License-Identifier: GPL-3.0-or-later
//! Stable MVP DTOs, commands, replies and typed errors.
//! Declared shapes are not implemented handlers or advertised capabilities.

mod command;
mod dto;
pub(crate) mod editor_types;

pub use crate::domain::*;
pub use crate::error::*;
pub use command::*;
pub use dto::*;

#[cfg(test)]
mod contract_tests;
