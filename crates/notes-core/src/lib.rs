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

// Storage implementation remains private; command services/runtime are downstream.
#[allow(
    dead_code,
    reason = "Private storage foundation; production services and runtime composition arrive in CORE-007/009"
)]
mod storage;

// Private shared port boundary; runtime composition and services arrive later.
#[allow(
    dead_code,
    reason = "CORE-004 owns the storage port; consumers arrive in CORE-007/009"
)]
mod ports;

// Private search engine; runtime composition follows CORE-009.
#[allow(
    dead_code,
    reason = "CORE-006 search foundation; consumers arrive in CORE-007/009"
)]
mod search;

// Worker-side coordination; runtime owns composition and admission.
#[allow(
    dead_code,
    reason = "CORE-007 services are composed by the CORE-009 runtime"
)]
mod services;

#[cfg(test)]
mod lifecycle_tests;

#[allow(dead_code, reason = "CORE-009 runtime is being connected to worker admission and dispatch")]
mod runtime;
