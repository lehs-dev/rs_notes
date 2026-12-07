// SPDX-License-Identifier: GPL-3.0-or-later
//! gettext-compatible English/Vietnamese messages without changing the
//! process environment after the core worker has started.

use notes_core::api::Locale;
use std::{cell::Cell, collections::HashMap, sync::OnceLock};

thread_local! {
    static LANGUAGE: Cell<Locale> = const { Cell::new(Locale::System) };
}

static VIETNAMESE: OnceLock<HashMap<String, String>> = OnceLock::new();

pub(crate) fn set_locale(locale: Locale) {
    LANGUAGE.set(locale);
}

fn system_locale(languages: impl IntoIterator<Item = impl AsRef<str>>) -> Locale {
    for language in languages {
        let family = language
            .as_ref()
            .split(['_', '-', '.', '@'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match family.as_str() {
            "vi" => return Locale::Vietnamese,
            "en" | "c" | "posix" => return Locale::English,
            _ => {}
        }
    }
    Locale::English
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn bindtextdomain(
        domain: *const std::ffi::c_char,
        directory: *const std::ffi::c_char,
    ) -> *mut std::ffi::c_char;
}

/// Flatpak installs the catalog under /app, not the libc default /usr/share.
/// Host Cargo builds retain the system gettext lookup.
pub(crate) fn init() {
    #[cfg(target_os = "linux")]
    if option_env!("RS_NOTES_FLATPAK").is_some() {
        // SAFETY: both C strings are static, NUL-terminated and valid for
        // the entire process; the returned pointer is never dereferenced.
        // Called once at startup, before GTK creates any application UI.
        let result = unsafe { bindtextdomain(c"rs-notes".as_ptr(), c"/app/share/locale".as_ptr()) };
        if result.is_null() {
            eprintln!("RS Notes: translation catalog binding failed");
        }
    }
}

pub(crate) fn tr(message: &str) -> gtk::glib::GString {
    let locale = match LANGUAGE.get() {
        Locale::System => system_locale(gtk::glib::language_names()),
        locale => locale,
    };
    if locale == Locale::Vietnamese {
        let messages = VIETNAMESE.get_or_init(|| parse_catalog(include_str!("../../../po/vi.po")));
        if let Some(translated) = messages.get(message) {
            return translated.as_str().into();
        }
    }
    message.into()
}

/// Read the singular msgid/msgstr subset used by our checked-in catalog.
/// Unsupported, fuzzy or malformed entries fall back to the English msgid;
/// they can never become partial or incorrect translations. The same PO is
/// still compiled by msgfmt for the installed Flatpak gettext catalog.
fn parse_catalog(source: &str) -> HashMap<String, String> {
    #[derive(Default)]
    struct Entry {
        id: String,
        value: String,
        part: u8,
        skip: bool,
    }
    impl Entry {
        fn finish(&mut self, messages: &mut HashMap<String, String>) {
            if !self.skip && !self.id.is_empty() && !self.value.is_empty() {
                messages.insert(
                    std::mem::take(&mut self.id),
                    std::mem::take(&mut self.value),
                );
            }
            *self = Self::default();
        }
    }
    let mut messages = HashMap::new();
    let mut entry = Entry::default();
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() {
            entry.finish(&mut messages);
            continue;
        }
        if entry.part == 2 && (line.starts_with('#') || line.starts_with("msgctxt ")) {
            entry.finish(&mut messages);
        }
        if let Some(flags) = line.strip_prefix("#,") {
            entry.skip |= flags.split(',').any(|flag| flag.trim() == "fuzzy");
        } else if line.starts_with('#') {
            continue;
        } else {
            let quoted = if let Some(id) = line.strip_prefix("msgid ") {
                if entry.part == 2 {
                    entry.finish(&mut messages);
                }
                entry.part = 1;
                id
            } else if let Some(value) = line.strip_prefix("msgstr ") {
                entry.part = 2;
                value
            } else if line.starts_with('"') {
                line
            } else {
                entry.skip = true;
                continue;
            };
            let Some(value) = unquote(quoted) else {
                entry.skip = true;
                continue;
            };
            match entry.part {
                1 => entry.id.push_str(&value),
                2 => entry.value.push_str(&value),
                _ => entry.skip = true,
            }
        }
    }
    entry.finish(&mut messages);
    messages
}

fn unquote(value: &str) -> Option<String> {
    let value = value.strip_prefix('"')?.strip_suffix('"')?;
    let mut result = String::new();
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character == '\\' {
            result.push(match characters.next()? {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '"' => '"',
                '\\' => '\\',
                _ => return None,
            });
        } else if character == '"' {
            return None;
        } else {
            result.push(character);
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_system_languages_choose_supported_family() {
        assert_eq!(system_locale(["vi_VN.UTF-8", "en"]), Locale::Vietnamese);
        assert_eq!(system_locale(["en_US", "vi"]), Locale::English);
        assert_eq!(system_locale(["fr", "vi-VN"]), Locale::Vietnamese);
        assert_eq!(system_locale(["vietnam", "C"]), Locale::English);
        assert_eq!(system_locale(["C.UTF-8", "vi"]), Locale::English);
    }

    #[test]
    fn catalog_handles_continuations_escapes_and_rejects_uncertain_entries() {
        let messages = parse_catalog(
            "msgid \"\"\nmsgstr \"header\"\n\n\
             msgid \"Open \\\"note\\\"\"\nmsgstr \"Mở \"\n\"\\\"ghi chú\\\"\\n\"\n\n\
             #, fuzzy\nmsgid \"Fuzzy\"\nmsgstr \"Wrong\"\n\n\
             msgctxt \"menu\"\nmsgid \"Context\"\nmsgstr \"Wrong\"\n\n\
             msgid \"Empty\"\nmsgstr \"\"\n\n\
             msgid \"End\"\nmsgstr \"Cuối\"\n\
             #, fuzzy\nmsgid \"Adjacent fuzzy\"\nmsgstr \"Wrong\"\n\
             msgctxt \"menu\"\nmsgid \"Adjacent context\"\nmsgstr \"Wrong\"",
        );
        assert_eq!(messages.len(), 2);
        assert_eq!(messages["Open \"note\""], "Mở \"ghi chú\"\n");
        assert_eq!(messages["End"], "Cuối");
        assert_eq!(unquote("\"bad\\q\""), None);
    }

    #[test]
    fn explicit_language_works_without_an_installed_system_catalog() {
        let previous = LANGUAGE.get();
        set_locale(Locale::Vietnamese);
        assert_eq!(tr("New note").as_str(), "Ghi chú mới");
        assert_eq!(tr("Unknown message").as_str(), "Unknown message");
        set_locale(Locale::English);
        assert_eq!(tr("New note").as_str(), "New note");
        set_locale(previous);
    }
}
