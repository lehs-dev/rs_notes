// SPDX-License-Identifier: GPL-3.0-or-later
//! Private Linux storage primitives and authoritative format codecs.
//! No service or portal authorization. All managed operations use
//! verified directory handles, not constructed absolute mutation paths.
//! Ordinary rename is not external CAS; same-user hostile races and
//! hardware failure are not prevented by these cooperative primitives.

pub(crate) mod atomic;
pub(crate) mod catalog;
pub(crate) mod codec;
pub(crate) mod export_guard;
pub(crate) mod filesystem;
pub(crate) mod index_cache;
pub(crate) mod journal;
pub(crate) mod lock;
pub(crate) mod paths;
pub(crate) mod recovery;
mod settings;

use crate::error::{CoreError, Effect, ErrorCode, RecoveryHint};
use rustix::io::Errno;
use std::io;

pub(super) fn failure(code: ErrorCode) -> CoreError {
    CoreError {
        code,
        effect: Effect::NoChange,
        context: Default::default(),
        recovery: RecoveryHint::RetryAfterCheck,
    }
}

pub(super) fn os_error(error: Errno) -> CoreError {
    let mut result = CoreError::from_io(
        &io::Error::from_raw_os_error(error.raw_os_error()),
        Effect::NoChange,
    );
    result.code = match error {
        Errno::LOOP | Errno::NOTDIR | Errno::NAMETOOLONG => ErrorCode::InvalidPath,
        Errno::XDEV | Errno::NOSYS | Errno::NOTSUP | Errno::INVAL => {
            ErrorCode::UnsupportedFilesystem
        }
        Errno::EXIST => ErrorCode::NameCollision,
        Errno::AGAIN | Errno::BUSY => ErrorCode::Busy,
        _ => result.code,
    };
    result
}

pub(super) fn io_error(error: io::Error) -> CoreError {
    CoreError::from_io(&error, Effect::NoChange)
}

pub(super) fn uncertain(mut error: CoreError) -> CoreError {
    error.effect = Effect::Unknown;
    error.code = ErrorCode::OutcomeUncertain;
    error.recovery = RecoveryHint::ReopenLibrary;
    error
}

// These deterministic syscall errors establish rejection, not publication.
// For any other rename error, retain evidence and require reconciliation.
pub(super) fn rename_error(error: Errno) -> CoreError {
    let result = os_error(error);
    if matches!(
        error,
        Errno::EXIST
            | Errno::XDEV
            | Errno::NOENT
            | Errno::NOTDIR
            | Errno::LOOP
            | Errno::INVAL
            | Errno::NOSYS
            | Errno::NOTSUP
            | Errno::ACCESS
            | Errno::PERM
            | Errno::BUSY
    ) {
        result
    } else {
        uncertain(result)
    }
}

#[cfg(test)]
mod tests;
