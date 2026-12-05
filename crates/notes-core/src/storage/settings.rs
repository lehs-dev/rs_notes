// SPDX-License-Identifier: GPL-3.0-or-later
//! Private settings codec. No persisted path authorizes I/O; library
//! opening validates the path independently. Refuse unknown versions/keys.

use super::{
    codec::{
        invalid,
        record::{exact_keys, field, hex, unhex},
    },
    failure,
    paths::normalized_absolute,
};
use crate::api::{AppSettings, CoreError, EditorMode, ErrorCode, Locale, Theme};
use std::{
    ffi::OsString,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
};
use toml::{Table, Value};

pub(super) fn parse(bytes: &[u8]) -> Result<AppSettings, CoreError> {
    if bytes.len() > 1024 * 1024 {
        return Err(invalid());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    if text.contains('\0') {
        return Err(invalid());
    }
    let table = text.parse::<Table>().map_err(|_| invalid())?;
    match table.get("schema_version").and_then(Value::as_integer) {
        Some(1) => {}
        Some(_) => return Err(failure(ErrorCode::UnsupportedSchema)),
        None => return Err(invalid()),
    }
    let mut keys = vec![
        "schema_version",
        "theme",
        "locale",
        "editor_mode",
        "shell_search_enabled",
    ];
    let active_library_path = if table.contains_key("active_library_path_hex") {
        keys.push("active_library_path_hex");
        let path = PathBuf::from(OsString::from_vec(unhex(field(
            &table,
            "active_library_path_hex",
        )?)?));
        Some(normalized_absolute(&path)?)
    } else {
        None
    };
    exact_keys(&table, &keys)?;
    let theme = match field(&table, "theme")? {
        "system" => Theme::System,
        "light" => Theme::Light,
        "dark" => Theme::Dark,
        _ => return Err(invalid()),
    };
    let locale = match field(&table, "locale")? {
        "system" => Locale::System,
        "en" => Locale::English,
        "vi" => Locale::Vietnamese,
        _ => return Err(invalid()),
    };
    let editor_mode = match field(&table, "editor_mode")? {
        "rich" => EditorMode::Rich,
        "source" => EditorMode::Source,
        _ => return Err(invalid()),
    };
    let shell_search_enabled = table
        .get("shell_search_enabled")
        .and_then(Value::as_bool)
        .ok_or_else(invalid)?;
    Ok(AppSettings {
        active_library_path,
        theme,
        locale,
        editor_mode,
        shell_search_enabled,
    })
}

pub(super) fn encode(settings: &AppSettings) -> Result<Vec<u8>, CoreError> {
    let mut table = Table::from_iter([
        ("schema_version".into(), Value::Integer(1)),
        (
            "theme".into(),
            Value::String(
                match settings.theme {
                    Theme::System => "system",
                    Theme::Light => "light",
                    Theme::Dark => "dark",
                }
                .into(),
            ),
        ),
        (
            "locale".into(),
            Value::String(
                match settings.locale {
                    Locale::System => "system",
                    Locale::English => "en",
                    Locale::Vietnamese => "vi",
                }
                .into(),
            ),
        ),
        (
            "editor_mode".into(),
            Value::String(
                match settings.editor_mode {
                    EditorMode::Rich => "rich",
                    EditorMode::Source => "source",
                }
                .into(),
            ),
        ),
        (
            "shell_search_enabled".into(),
            Value::Boolean(settings.shell_search_enabled),
        ),
    ]);
    let normalized = settings
        .active_library_path
        .as_ref()
        .map(|path| normalized_absolute(path))
        .transpose()?;
    if let Some(path) = &normalized {
        table.insert(
            "active_library_path_hex".into(),
            Value::String(hex(path.as_os_str().as_bytes())),
        );
    }
    let bytes = toml::to_string(&table).map_err(|_| invalid())?.into_bytes();
    let parsed = parse(&bytes)?;
    if parsed.active_library_path != normalized
        || parsed.theme != settings.theme
        || parsed.locale != settings.locale
        || parsed.editor_mode != settings.editor_mode
        || parsed.shell_search_enabled != settings.shell_search_enabled
    {
        return Err(invalid());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_preserves_native_path_and_preferences() {
        let settings = AppSettings {
            active_library_path: Some(PathBuf::from(OsString::from_vec(
                b"/tmp/non-utf8-\xff".to_vec(),
            ))),
            theme: Theme::Dark,
            locale: Locale::Vietnamese,
            editor_mode: EditorMode::Source,
            shell_search_enabled: true,
        };
        let parsed = parse(&encode(&settings).unwrap()).unwrap();
        assert_eq!(parsed.active_library_path, settings.active_library_path);
        assert_eq!(parsed.theme, settings.theme);
        assert_eq!(parsed.locale, settings.locale);
        assert_eq!(parsed.editor_mode, settings.editor_mode);
        assert!(parsed.shell_search_enabled);
        assert!(parse(b"schema_version=2").is_err());
    }
}
