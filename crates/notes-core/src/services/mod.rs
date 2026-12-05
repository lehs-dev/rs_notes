// SPDX-License-Identifier: GPL-3.0-or-later
//! Worker-side services use private ports, never concrete storage or SQLite.
pub(crate) mod lifecycle;
pub(crate) mod recovery;
pub(crate) mod destructive;
