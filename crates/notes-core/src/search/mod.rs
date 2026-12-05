// SPDX-License-Identifier: GPL-3.0-or-later
//! Private search implementation, consuming only committed snapshots.
//! Persistent cache images use a checked private port; runtime composition follows.

pub(crate) mod fts;
pub(crate) mod literal;
pub(crate) mod query;
