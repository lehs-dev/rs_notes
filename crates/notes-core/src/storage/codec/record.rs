// SPDX-License-Identifier: GPL-3.0-or-later
//! Shared checked v1 record scalar helpers; no authority inferred from a digest.
use super::invalid;
use crate::api::{CoreError, Revision};
use toml::{Table, Value};

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

pub(crate) fn unhex(text: &str) -> Result<Vec<u8>, CoreError> {
    if !text.len().is_multiple_of(2)
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Err(invalid());
    }
    text.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let digit = |value| {
                if value <= b'9' {
                    value - b'0'
                } else {
                    value - b'a' + 10
                }
            };
            Ok((digit(pair[0]) << 4) | digit(pair[1]))
        })
        .collect()
}

pub(crate) fn digest(value: &str) -> Result<Revision, CoreError> {
    if value.len() != 64 {
        return Err(invalid());
    }
    let bytes: [u8; 32] = unhex(value)?.try_into().map_err(|_| invalid())?;
    Ok(Revision::from_persisted_digest(bytes))
}

pub(crate) fn field<'a>(table: &'a Table, key: &str) -> Result<&'a str, CoreError> {
    table
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.contains('\0'))
        .ok_or_else(invalid)
}

pub(crate) fn object<'a>(table: &'a Table, key: &str) -> Result<&'a Table, CoreError> {
    table.get(key).and_then(Value::as_table).ok_or_else(invalid)
}

pub(crate) fn exact_keys(table: &Table, keys: &[&str]) -> Result<(), CoreError> {
    if table.len() != keys.len() || keys.iter().any(|key| !table.contains_key(*key)) {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn parse_id<T: std::str::FromStr + std::fmt::Display>(
    value: &str,
) -> Result<T, CoreError> {
    let id: T = value.parse().map_err(|_| invalid())?;
    if id.to_string() != value {
        return Err(invalid());
    }
    Ok(id)
}

pub(crate) fn parse_u64(text: &str) -> Result<u64, CoreError> {
    let value: u64 = text.parse().map_err(|_| invalid())?;
    if value.to_string() != text {
        return Err(invalid());
    }
    Ok(value)
}
