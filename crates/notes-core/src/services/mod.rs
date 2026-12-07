// SPDX-License-Identifier: GPL-3.0-or-later
//! Worker-side services use private ports, never concrete storage or SQLite.
pub(crate) mod destructive;
pub(crate) mod lifecycle;
pub(crate) mod recovery;
