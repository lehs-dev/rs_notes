// SPDX-License-Identifier: GPL-3.0-or-later
//! Private search implementation, consuming only committed snapshots.
//! Persistent FTS and port composition are subsequent CORE-006 changes.

pub(crate) mod literal;
pub(crate) mod query;
