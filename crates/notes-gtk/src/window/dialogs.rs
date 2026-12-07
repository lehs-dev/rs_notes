// SPDX-License-Identifier: GPL-3.0-or-later
//! Modal choices capture the current library and stable IDs, never row indices.

use super::*;
use crate::state::collections::{folder_path, valid_parent};

impl Shell {
    fn folder_dialog(&mut self, rename: bool) {
        let Some(scope) = self.scope() else {
            return;
        };
        let existing = self.browser.selected_folder().cloned();
        if rename && existing.as_ref().is_none_or(|folder| folder.protected) {
            return;
        }
        let parent = if rename {
            None
        } else {
            existing.as_ref().map(|folder| folder.id)
        };
        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some(&tr("Folder name")));
        if rename && let Some(folder) = &existing {
            entry.set_text(&folder.name);
        }
        let dialog = adw::AlertDialog::builder()
            .heading(tr(if rename {
                "Rename folder"
            } else {
                "New folder"
            }))
            .body(tr(
                "Folder names must be unique within their parent folder.",
            ))
            .close_response("cancel")
            .default_response("save")
            .build();
        dialog.set_extra_child(Some(&entry));
        dialog.add_response("cancel", &tr("Cancel"));
        dialog.add_response("save", &tr(if rename { "Rename" } else { "Create" }));
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_response_enabled("save", !entry.text().trim().is_empty());
        let validation = dialog.clone();
        entry.connect_changed(move |entry| {
            validation.set_response_enabled("save", FolderName::new(&entry.text()).is_ok());
        });
        self.browser.dialog_pending = true;
        let weak = self.weak.clone();
        dialog.choose(
            Some(&self.window),
            None::<&gtk::gio::Cancellable>,
            move |response| {
                if let Some(shell) = weak.upgrade() {
                    let mut shell = shell.borrow_mut();
                    shell.browser.dialog_pending = false;
                    if response.as_str() != "save" {
                        return;
                    }
                    if shell.scope() != Some(scope) {
                        shell.tell(&tr("Library changed. Review the action again."));
                        return;
                    }
                    let name = entry.text().trim().to_owned();
                    if FolderName::new(&name).is_err() {
                        shell.tell(&tr("Choose a valid folder name without path separators."));
                        return;
                    }
                    let action = if rename {
                        let Some(folder) = existing else {
                            return;
                        };
                        FolderMutation::Rename {
                            id: folder.id,
                            expected: folder.version,
                            name,
                        }
                    } else {
                        FolderMutation::Create { parent, name }
                    };
                    shell.queue(Action::Folder(action));
                }
            },
        );
    }

    fn destination_dialog(&mut self, move_folder: bool) {
        let Some(scope) = self.scope() else {
            return;
        };
        let Some(catalog) = &self.browser.catalog else {
            return;
        };
        let moving_folder = if move_folder {
            let Some(folder) = self
                .browser
                .selected_folder()
                .filter(|folder| !folder.protected)
            else {
                return;
            };
            Some(folder.clone())
        } else {
            None
        };
        let note_id = self.draft.as_ref().map(Draft::note);
        if !move_folder && note_id.is_none() {
            return;
        }
        let current_folder = self
            .browser
            .note
            .as_ref()
            .and_then(|note| note.note.folder_id);
        let mut choices = catalog
            .folders
            .iter()
            .filter(|folder| {
                if let Some(moved) = &moving_folder {
                    valid_parent(&catalog.folders, moved.id, folder.id)
                        && moved.parent_id != Some(folder.id)
                } else {
                    Some(folder.id) != current_folder
                }
            })
            .map(|folder| (Some(folder.id), folder_path(&catalog.folders, folder.id)))
            .collect::<Vec<_>>();
        choices.sort_by_key(|choice| choice.1.to_lowercase());
        if moving_folder
            .as_ref()
            .is_some_and(|folder| folder.parent_id.is_some())
        {
            choices.insert(0, (None, tr("Top level").to_string()));
        }
        if choices.is_empty() {
            self.tell(&tr(
                "No other destination is available. Create another folder first.",
            ));
            return;
        }
        let names = choices
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>();
        let destinations = gtk::DropDown::from_strings(&names);
        destinations.set_enable_search(true);
        let dialog = adw::AlertDialog::builder()
            .heading(tr(if move_folder {
                "Move folder"
            } else {
                "Move note"
            }))
            .body(tr("Choose the destination folder."))
            .close_response("cancel")
            .default_response("move")
            .build();
        dialog.set_extra_child(Some(&destinations));
        dialog.add_response("cancel", &tr("Cancel"));
        dialog.add_response("move", &tr("Move"));
        dialog.set_response_appearance("move", adw::ResponseAppearance::Suggested);
        self.browser.dialog_pending = true;
        let weak = self.weak.clone();
        dialog.choose(
            Some(&self.window),
            None::<&gtk::gio::Cancellable>,
            move |response| {
                if let Some(shell) = weak.upgrade() {
                    let mut shell = shell.borrow_mut();
                    shell.browser.dialog_pending = false;
                    if response.as_str() != "move" {
                        return;
                    }
                    if shell.scope() != Some(scope) {
                        shell.tell(&tr("Library changed. Review the action again."));
                        return;
                    }
                    let Some((destination, _)) = choices.get(destinations.selected() as usize)
                    else {
                        return;
                    };
                    if let Some(folder) = moving_folder {
                        shell.queue(Action::Folder(FolderMutation::Move {
                            id: folder.id,
                            expected: folder.version,
                            parent: *destination,
                        }));
                    } else if let (Some(id), Some(destination)) = (note_id, destination) {
                        shell.queue(Action::MoveNote(id, *destination));
                    }
                }
            },
        );
    }

    fn import_dialog(&self) {
        let Some(scope) = self.scope() else {
            return;
        };
        let Some(folder) = self.new_note_folder() else {
            return;
        };
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(&tr("Markdown documents")));
        for pattern in ["*.md", "*.markdown", "*.MD"] {
            filter.add_pattern(pattern);
        }
        let filters = gtk::gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title(tr("Import Markdown"))
            .filters(&filters)
            .default_filter(&filter)
            .build();
        let weak = self.weak.clone();
        dialog.open_multiple(
            Some(&self.window),
            None::<&gtk::gio::Cancellable>,
            move |result| {
                let Some(shell) = weak.upgrade() else {
                    return;
                };
                let Ok(files) = result else {
                    return;
                };
                let mut shell = shell.borrow_mut();
                if shell.scope() != Some(scope) {
                    shell.tell(&tr("Library changed. Select the files again."));
                    return;
                }
                let mut paths = Vec::new();
                for index in 0..files.n_items() {
                    let path = files
                        .item(index)
                        .and_then(|file| file.downcast::<gtk::gio::File>().ok())
                        .and_then(|file| file.path());
                    let Some(path) = path else {
                        shell.tell(&tr("This location has no supported native path."));
                        return;
                    };
                    paths.push(path);
                }
                if !paths.is_empty() {
                    shell.queue(Action::Import(paths, folder));
                }
            },
        );
    }

    fn save_as_new(&mut self) {
        if self.preedit.get()
            || self.rejected_input.is_some()
            || self.render_pending
            || self.native_action != 0
            || self.paste_pending
            || self.link_pending
            || self.transition.is_some()
            || self.transition_id.is_some()
            || self.browser.dialog_pending
            || !self.writable()
        {
            return;
        }
        let Some(draft) = self.draft.as_ref().filter(|draft| !draft.has_flights()) else {
            return;
        };
        let body = draft.body();
        let Some(scope) = self.scope() else {
            return;
        };
        let Some(folder) = self
            .library
            .as_ref()
            .map(|library| library.default_folder_id)
        else {
            return;
        };
        // Explicit Save as New resolves a conflicted draft without writing its
        // stale base. The original draft stays in RAM until Create succeeds;
        // its historical recovery stream is never discarded by this action.
        self.transition_id = self.submit(
            scope,
            Command::CreateNote {
                folder,
                initial_body: body,
            },
            Pending::Create,
        );
    }

    fn show_preferences(&self) {
        let weak = self.weak.clone();
        crate::preferences::show(&self.window, &self.settings, move |patch| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow_mut().submit(
                    RequestScope::App,
                    Command::PatchSettings(patch),
                    Pending::Preferences,
                );
            }
        });
    }
}

pub(super) fn wire_management(shell: &Rc<RefCell<Shell>>) {
    let weak = Rc::downgrade(shell);
    shell
        .borrow()
        .browser
        .search
        .connect_search_changed(move |entry| {
            if !entry.text().is_empty() {
                entry.set_visible(true);
            }
            if let Some(shell) = weak.upgrade()
                && let Ok(mut shell) = shell.try_borrow_mut()
            {
                shell.query_changed();
            }
        });
    let weak = Rc::downgrade(shell);
    shell.borrow().browser.search.connect_stop_search(move |_| {
        if let Some(shell) = weak.upgrade()
            && let Ok(mut shell) = shell.try_borrow_mut()
        {
            shell.close_global_search();
        }
    });
    let weak = Rc::downgrade(shell);
    shell
        .borrow()
        .browser
        .search_button
        .connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow_mut().open_global_search();
            }
        });
    let choices = shell.borrow().browser.sort_choices.clone();
    for (index, choice) in choices.into_iter().enumerate() {
        let weak = Rc::downgrade(shell);
        let popover = shell
            .borrow()
            .browser
            .sort
            .popover()
            .map(|popover| popover.downgrade());
        choice.connect_toggled(move |choice| {
            if !choice.is_active() {
                return;
            }
            let Some(shell) = weak.upgrade() else {
                return;
            };
            let mut shell = shell.borrow_mut();
            let (field, direction) = match index {
                1 => (SortField::UpdatedAt, SortDirection::Asc),
                2 => (SortField::CreatedAt, SortDirection::Desc),
                3 => (SortField::Title, SortDirection::Asc),
                4 => (SortField::Title, SortDirection::Desc),
                _ => (SortField::UpdatedAt, SortDirection::Desc),
            };
            if shell
                .browser
                .state
                .set_sort(SortSpec { field, direction })
                .is_ok()
            {
                shell.refresh_list = true;
            }
            drop(shell);
            if let Some(popover) = popover.as_ref().and_then(gtk::glib::WeakRef::upgrade) {
                popover.popdown();
            }
        });
    }
    let weak = Rc::downgrade(shell);
    shell
        .borrow()
        .browser
        .split_view
        .connect_show_sidebar_notify(move |view| {
            if let Some(shell) = weak.upgrade()
                && let Ok(mut shell) = shell.try_borrow_mut()
            {
                shell.sidebar_visibility_changed(view.shows_sidebar());
            }
        });
    let weak = Rc::downgrade(shell);
    shell
        .borrow()
        .browser
        .sidebar_list
        .connect_row_activated(move |_, row| {
            let Some(shell) = weak.upgrade() else {
                return;
            };
            let mut shell = shell.borrow_mut();
            if let Some(collection) = shell.browser.collection_at(row.index()) {
                shell.queue(Action::Collection(collection));
            }
        });
    let weak = Rc::downgrade(shell);
    shell.borrow().browser.back.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow_mut().back();
        }
    });
    let weak = Rc::downgrade(shell);
    shell
        .borrow()
        .browser
        .sidebar_toggle
        .connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow_mut().toggle_sidebar();
            }
        });
    let weak = Rc::downgrade(shell);
    shell.borrow().browser.focus.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow_mut().toggle_focus();
        }
    });
    for (button, rename) in [
        (shell.borrow().browser.new_folder.clone(), false),
        (shell.borrow().browser.rename_folder.clone(), true),
    ] {
        let weak = Rc::downgrade(shell);
        button.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow_mut().folder_dialog(rename);
            }
        });
    }
    for (button, folder) in [
        (shell.borrow().browser.move_note.clone(), false),
        (shell.borrow().browser.move_folder.clone(), true),
    ] {
        let weak = Rc::downgrade(shell);
        button.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow_mut().destination_dialog(folder);
            }
        });
    }
    let weak = Rc::downgrade(shell);
    shell
        .borrow()
        .browser
        .delete_folder
        .connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                let mut shell = shell.borrow_mut();
                if let Some(folder) = shell
                    .browser
                    .selected_folder()
                    .filter(|folder| !folder.protected)
                    .cloned()
                {
                    shell.queue(Action::Plan(PlanAction::Folder(folder.id, folder.version)));
                }
            }
        });
    let weak = Rc::downgrade(shell);
    shell.borrow().browser.pin.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            let mut shell = shell.borrow_mut();
            if let Some(note) = shell
                .browser
                .note
                .as_ref()
                .map(|note| (note.note.id, !note.note.pinned))
            {
                shell.queue(Action::Pin(note.0, note.1));
            }
        }
    });
    let weak = Rc::downgrade(shell);
    shell
        .borrow()
        .browser
        .delete_note
        .connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                let mut shell = shell.borrow_mut();
                if let Some(id) = shell.draft.as_ref().map(Draft::note) {
                    shell.queue(Action::Plan(PlanAction::Trash(id)));
                }
            }
        });
    let weak = Rc::downgrade(shell);
    shell.borrow().browser.restore.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            let mut shell = shell.borrow_mut();
            if let Some(note) = shell.browser.trash.clone() {
                shell.queue(Action::Restore(note.note.id, note.version));
            }
        }
    });
    let weak = Rc::downgrade(shell);
    shell.borrow().browser.purge.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            let mut shell = shell.borrow_mut();
            if let Some(note) = shell.browser.trash.clone() {
                shell.queue(Action::Plan(PlanAction::Purge(note.note.id, note.version)));
            }
        }
    });
    let weak = Rc::downgrade(shell);
    shell
        .borrow()
        .browser
        .empty_trash
        .connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow_mut().queue(Action::Plan(PlanAction::Empty));
            }
        });
    let weak = Rc::downgrade(shell);
    shell.borrow().browser.import.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow().import_dialog();
        }
    });
    let weak = Rc::downgrade(shell);
    shell.borrow().browser.save_copy.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow_mut().save_as_new();
        }
    });
    let weak = Rc::downgrade(shell);
    shell
        .borrow()
        .browser
        .preferences
        .connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow().show_preferences();
            }
        });
    let weak = Rc::downgrade(shell);
    shell.borrow().browser.rebuild.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow_mut().queue(Action::Rebuild);
        }
    });
    let keys = gtk::EventControllerKey::new();
    let weak = Rc::downgrade(shell);
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        use gtk::gdk::{Key, ModifierType};
        let Some(shell) = weak.upgrade() else {
            return gtk::glib::Propagation::Proceed;
        };
        let Ok(mut shell) = shell.try_borrow_mut() else {
            return gtk::glib::Propagation::Proceed;
        };
        if shell.preedit.get() || shell.native_action != 0 || shell.browser.dialog_pending {
            return gtk::glib::Propagation::Proceed;
        }
        let ctrl = modifiers.contains(ModifierType::CONTROL_MASK);
        let shift = modifiers.contains(ModifierType::SHIFT_MASK);
        if ctrl && !modifiers.intersects(ModifierType::ALT_MASK | ModifierType::SUPER_MASK) {
            match key {
                Key::n | Key::N => shell.queue(Action::Create(String::new())),
                Key::s | Key::S => {
                    if let Some(draft) = &mut shell.draft {
                        draft.retry();
                    }
                    shell.force_save = true;
                }
                Key::k | Key::K => {
                    shell.open_global_search();
                }
                Key::q | Key::Q => shell.request_quit(),
                Key::m | Key::M if shift => shell.mode(),
                Key::f | Key::F if shift => shell.toggle_focus(),
                Key::comma => shell.show_preferences(),
                _ => return gtk::glib::Propagation::Proceed,
            }
            return gtk::glib::Propagation::Stop;
        }
        if key == Key::F9 && !ctrl {
            shell.toggle_sidebar();
            return gtk::glib::Propagation::Stop;
        }
        if key == Key::Escape {
            if shell.find_bar.reveals_child() {
                shell.close_find();
            } else if shell.browser.search.is_visible() {
                shell.close_global_search();
            } else {
                shell.back();
            }
            return gtk::glib::Propagation::Stop;
        }
        gtk::glib::Propagation::Proceed
    });
    shell.borrow().window.add_controller(keys);
}
