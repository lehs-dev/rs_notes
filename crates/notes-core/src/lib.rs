// SPDX-License-Identifier: GPL-3.0-or-later
//! Headless RS Notes domain and contract types.
//! Runtime, storage, services and editor execution are assigned to later tasks.

pub mod api;
mod domain;
mod error;

/// Pure source-preserving editor; final contract freeze requires E2.
pub mod editor;

// Internal shared parser; consumers arrive in CORE-010 and CORE-006/007.
mod markdown;

// CORE-003 primitives are private; catalog and journal consumers arrive in CORE-004.
#[allow(
    dead_code,
    reason = "CORE-003 owns the tested storage foundation; CORE-004 adds production consumers"
)]
mod storage;

// Private shared port boundary; runtime composition and services arrive later.
#[allow(dead_code, reason = "CORE-004 owns the storage port; consumers arrive in CORE-007/009")]
mod ports;
