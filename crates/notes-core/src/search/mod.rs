// SPDX-License-Identifier: GPL-3.0-or-later
//! Private search implementation, consuming only committed snapshots.
//! Persistent cache publication and runtime composition are later increments.

pub(crate) mod fts;
pub(crate) mod literal;
pub(crate) mod query;
