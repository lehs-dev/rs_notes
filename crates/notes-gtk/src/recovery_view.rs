// SPDX-License-Identifier: GPL-3.0-or-later
//! Read-only presentation of independently versioned recovery snapshots.

use crate::i18n::tr;
use adw::prelude::*;
use notes_core::api::{RecoveryDraft, RecoveryOriginStatus, RecoverySummary};

pub(crate) struct RecoveryView {
    pub(crate) window: gtk::Window,
    pub(crate) list: gtk::ListBox,
    pub(crate) copy: gtk::Button,
    pub(crate) export: gtk::Button,
    pub(crate) discard: gtk::Button,
    pub(crate) save_new: gtk::Button,
    pub(crate) open_draft: gtk::Button,
    preview: gtk::TextView,
    status: gtk::Label,
}

impl RecoveryView {
    pub(crate) fn new(parent: &adw::ApplicationWindow) -> Self {
        let window = gtk::Window::builder()
            .transient_for(parent)
            .modal(true)
            .hide_on_close(true)
            .title(tr("Recovery Center"))
            .default_width(820)
            .default_height(480)
            .build();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.set_margin_top(12);
        root.set_margin_bottom(12);
        root.set_margin_start(12);
        root.set_margin_end(12);
        let status = gtk::Label::new(Some(&tr("Select a snapshot to read its exact version.")));
        status.set_wrap(true);
        status.set_xalign(0.0);
        root.append(&status);
        let pane = gtk::Paned::new(gtk::Orientation::Horizontal);
        pane.set_vexpand(true);
        let list = gtk::ListBox::new();
        pane.set_start_child(Some(
            &gtk::ScrolledWindow::builder()
                .min_content_width(260)
                .child(&list)
                .build(),
        ));
        let preview = gtk::TextView::new();
        preview.set_editable(false);
        preview.set_monospace(true);
        preview.set_wrap_mode(gtk::WrapMode::WordChar);
        pane.set_end_child(Some(
            &gtk::ScrolledWindow::builder().child(&preview).build(),
        ));
        root.append(&pane);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let copy = gtk::Button::with_label(&tr("Copy"));
        let export = gtk::Button::with_label(&tr("Export…"));
        let discard = gtk::Button::with_label(&tr("Discard snapshot…"));
        let save_new = gtk::Button::with_label(&tr("Save as new note"));
        let open_draft = gtk::Button::with_label(&tr("Open as unsaved draft"));
        for button in [&copy, &export, &save_new, &open_draft, &discard] {
            button.set_sensitive(false);
            buttons.append(button);
        }
        root.append(&buttons);
        window.set_child(Some(&root));
        Self {
            window,
            list,
            copy,
            export,
            discard,
            save_new,
            open_draft,
            preview,
            status,
        }
    }

    pub(crate) fn show_entries(&self, entries: &[RecoverySummary], issues: usize) {
        self.list.remove_all();
        self.preview.buffer().set_text("");
        for entry in entries {
            let origin = match entry.origin_status {
                RecoveryOriginStatus::Matching => tr("Matching library"),
                RecoveryOriginStatus::Unavailable => tr("Library unavailable"),
                RecoveryOriginStatus::Unresolved => tr("Origin unresolved"),
            };
            let row = gtk::Label::new(Some(&format!(
                "{}\n{}: {}\n{}",
                entry.captured_at.to_rfc3339(),
                tr("Generation"),
                entry.generation.get(),
                origin
            )));
            row.set_xalign(0.0);
            row.set_margin_top(8);
            row.set_margin_bottom(8);
            row.set_margin_start(8);
            row.set_margin_end(8);
            self.list.append(&row);
        }
        self.status.set_text(&format!(
            "{}: {}; {}: {}",
            tr("Recovery snapshots"),
            entries.len(),
            tr("Issues"),
            issues
        ));
    }

    pub(crate) fn display(&self, draft: Option<&RecoveryDraft>) {
        self.preview
            .buffer()
            .set_text(draft.map_or("", |draft| draft.body.as_str()));
        if let Some(draft) = draft {
            self.status.set_text(&format!(
                "{}: {} · {}: {}. {}",
                tr("Captured"),
                draft.summary.captured_at.to_rfc3339(),
                tr("Generation"),
                draft.summary.generation.get(),
                tr("Original recovery stream is retained until explicit discard.")
            ));
        }
    }

    pub(crate) fn tell(&self, message: &str) {
        self.status.set_text(message);
    }
}
