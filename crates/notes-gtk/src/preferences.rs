// SPDX-License-Identifier: GPL-3.0-or-later
//! Preferences submit typed settings patches through the shell's worker.

use crate::i18n::tr;
use adw::prelude::*;
use notes_core::api::{AppSettings, EditorMode, Locale, SettingsPatch, Theme};

fn choices(title: &str, labels: &[&str], selected: u32) -> adw::ComboRow {
    let labels: Vec<_> = labels.iter().map(|label| tr(label)).collect();
    let strings: Vec<_> = labels.iter().map(|label| label.as_str()).collect();
    adw::ComboRow::builder()
        .title(tr(title))
        .model(&gtk::StringList::new(&strings))
        .selected(selected)
        .build()
}

pub(crate) fn show(
    parent: &adw::ApplicationWindow,
    current: &AppSettings,
    on_patch: impl Fn(SettingsPatch) + 'static,
) {
    let dialog = adw::PreferencesDialog::builder()
        .title(tr("Preferences"))
        .content_width(540)
        .build();
    let page = adw::PreferencesPage::new();
    let appearance = adw::PreferencesGroup::builder()
        .title(tr("Appearance"))
        .build();
    let theme = choices(
        "Color scheme",
        &["Follow system", "Light", "Dark"],
        match current.theme {
            Theme::System => 0,
            Theme::Light => 1,
            Theme::Dark => 2,
        },
    );
    appearance.add(&theme);
    page.add(&appearance);

    let editing = adw::PreferencesGroup::builder()
        .title(tr("Editing"))
        .description(tr("The default mode applies when opening a note. Unsupported Rich content stays in Source mode."))
        .build();
    let mode = choices(
        "Default editor mode",
        &["Rich text", "Markdown source"],
        u32::from(current.editor_mode == EditorMode::Source),
    );
    editing.add(&mode);
    page.add(&editing);

    let language = adw::PreferencesGroup::builder()
        .title(tr("Language"))
        .description(tr("Restart RS Notes after changing language to update every label. Your notes are unchanged."))
        .build();
    let locale = choices(
        "Interface language",
        &["Follow system", "English", "Tiếng Việt"],
        match current.locale {
            Locale::System => 0,
            Locale::English => 1,
            Locale::Vietnamese => 2,
        },
    );
    language.add(&locale);
    page.add(&language);

    let save_group = adw::PreferencesGroup::new();
    let save = gtk::Button::with_label(&tr("Save preferences"));
    save.add_css_class("suggested-action");
    save.set_halign(gtk::Align::End);
    save_group.add(&save);
    page.add(&save_group);
    dialog.add(&page);
    let weak = dialog.downgrade();
    save.connect_clicked(move |_| {
        on_patch(SettingsPatch {
            theme: Some(match theme.selected() {
                1 => Theme::Light,
                2 => Theme::Dark,
                _ => Theme::System,
            }),
            locale: Some(match locale.selected() {
                1 => Locale::English,
                2 => Locale::Vietnamese,
                _ => Locale::System,
            }),
            editor_mode: Some(if mode.selected() == 1 {
                EditorMode::Source
            } else {
                EditorMode::Rich
            }),
            ..SettingsPatch::default()
        });
        if let Some(dialog) = weak.upgrade() {
            dialog.close();
        }
    });
    dialog.present(Some(parent));
}
