// SPDX-License-Identifier: GPL-3.0-or-later
//! Collection presentation and version-checked note actions. All I/O stays in core.

use super::*;
use crate::state::collections::{Collection, Collections, ViewTicket, folder_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Library,
    List,
    Editor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResponsiveSize {
    Compact,
    Medium,
    Wide,
}

pub(super) struct NoteRow {
    pub(super) id: NoteId,
    pub(super) title: Option<String>,
    preview: String,
    highlights: Vec<ByteRange>,
    stamp: Option<Timestamp>,
    expires: Option<Timestamp>,
    pinned: bool,
    folder: Option<FolderId>,
    pub(super) location: NoteLocationKind,
}

impl NoteRow {
    pub(super) fn use_created_date(&mut self, stamp: Timestamp) {
        self.stamp = Some(stamp);
    }
}

impl From<NoteSummary> for NoteRow {
    fn from(note: NoteSummary) -> Self {
        Self {
            id: note.id,
            title: note.title,
            preview: note.preview,
            highlights: Vec::new(),
            stamp: Some(note.updated_at),
            expires: None,
            pinned: note.pinned,
            folder: Some(note.folder_id),
            location: NoteLocationKind::Active,
        }
    }
}

impl From<SearchHit> for NoteRow {
    fn from(hit: SearchHit) -> Self {
        Self {
            id: hit.note_id,
            title: hit.title,
            preview: hit.snippet,
            highlights: hit.highlight_ranges,
            stamp: None,
            expires: None,
            pinned: false,
            folder: None,
            location: NoteLocationKind::Active,
        }
    }
}

impl From<TrashInfo> for NoteRow {
    fn from(note: TrashInfo) -> Self {
        Self {
            id: note.note_id,
            title: note.title,
            preview: String::new(),
            highlights: Vec::new(),
            stamp: Some(note.deleted_at),
            expires: Some(note.expires_at),
            pinned: false,
            folder: Some(note.original_folder_id),
            location: NoteLocationKind::Trash,
        }
    }
}

pub(super) enum FolderMutation {
    Create {
        parent: Option<FolderId>,
        name: String,
    },
    Rename {
        id: FolderId,
        expected: FolderVersion,
        name: String,
    },
    Move {
        id: FolderId,
        expected: FolderVersion,
        parent: Option<FolderId>,
    },
}

pub(super) enum PlanAction {
    Trash(NoteId),
    Folder(FolderId, FolderVersion),
    Purge(NoteId, NoteVersion),
    Empty,
}

pub(super) struct Browser {
    pub(super) state: Collections,
    pub(super) catalog: Option<CatalogSnapshot>,
    pub(super) catalog_pending: Option<RequestId>,
    pub(super) refresh_catalog: bool,
    pub(super) note: Option<VersionedNote>,
    pub(super) trash: Option<VersionedNote>,
    pub(super) dialog_pending: bool,
    sidebar_rows: Vec<Collection>,
    sidebar: gtk::Box,
    pub(super) split_view: adw::OverlaySplitView,
    pub(super) sidebar_list: gtk::ListBox,
    pub(super) list_page: gtk::Box,
    pub(super) list_header: gtk::Box,
    pub(super) editor_page: gtk::Box,
    pub(super) search: gtk::SearchEntry,
    pub(super) search_button: gtk::Button,
    pub(super) sort: gtk::MenuButton,
    pub(super) sort_choices: Vec<gtk::CheckButton>,
    title: gtk::Label,
    count: gtk::Label,
    pub(super) empty: gtk::Label,
    issue: gtk::Label,
    pub(super) back: gtk::Button,
    pub(super) sidebar_toggle: gtk::Button,
    pub(super) focus: gtk::Button,
    pub(super) new_folder: gtk::Button,
    pub(super) rename_folder: gtk::Button,
    pub(super) move_folder: gtk::Button,
    pub(super) delete_folder: gtk::Button,
    pub(super) pin: gtk::Button,
    pub(super) move_note: gtk::Button,
    pub(super) delete_note: gtk::Button,
    pub(super) restore: gtk::Button,
    pub(super) purge: gtk::Button,
    pub(super) empty_trash: gtk::Button,
    pub(super) import: gtk::Button,
    pub(super) save_copy: gtk::Button,
    pub(super) preferences: gtk::Button,
    pub(super) rebuild: gtk::Button,
    pub(super) copy_rejected: gtk::Button,
    pub(super) page: Page,
    focus_mode: bool,
    show_sidebar: bool,
    responsive_size: Rc<Cell<ResponsiveSize>>,
    layout: Option<(ResponsiveSize, Page, bool, bool)>,
}

fn icon_button(icon: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(&tr(label)));
    button.update_property(&[gtk::accessible::Property::Label(&tr(label))]);
    button
}

fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    if !class.is_empty() {
        label.add_css_class(class);
    }
    label
}

fn set_section_headers(list: &gtk::ListBox, headers: Vec<Option<gtk::Widget>>) {
    // GtkListBox owns header parenting and mapping only through its header
    // callback. Extra nonselectable rows would change the note/index mapping.
    list.set_header_func(move |row, _| {
        let header = usize::try_from(row.index())
            .ok()
            .and_then(|index| headers.get(index))
            .and_then(Option::as_ref);
        if row.header().as_ref() != header {
            row.set_header(header);
        }
    });
}

pub(super) fn install_breakpoints(shell: &Rc<RefCell<Shell>>) {
    let (window, responsive_size) = {
        let shell = shell.borrow();
        (shell.window.clone(), shell.browser.responsive_size.clone())
    };
    // Adw windows with breakpoints stop deriving their minimum size from the
    // current child layout. Declare the smallest supported compact window.
    window.set_size_request(420, 360);
    let medium = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        1099.0,
        adw::LengthUnit::Px,
    ));
    let compact = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        699.0,
        adw::LengthUnit::Px,
    ));
    let compact_match = compact.clone();
    let weak = Rc::downgrade(shell);
    window.connect_current_breakpoint_notify(move |window| {
        // Adw snapshots the previous layout before transitioning, then chooses
        // this breakpoint for the next child allocation. Use that choice,
        // never a tick reading the previous allocated width.
        let size = match window.current_breakpoint() {
            Some(current) if current == compact_match => ResponsiveSize::Compact,
            Some(_) => ResponsiveSize::Medium,
            None => ResponsiveSize::Wide,
        };
        // Retain the request even if an IME/native action or a current borrow
        // prevents applying it now. The normal tick retries apply_layout.
        responsive_size.set(size);
        if let Some(shell) = weak.upgrade()
            && let Ok(mut shell) = shell.try_borrow_mut()
        {
            shell.apply_layout();
        }
    });
    // Only the last matching breakpoint is active, so compact follows medium.
    window.add_breakpoint(medium);
    window.add_breakpoint(compact);
    shell.borrow_mut().apply_layout();
}

impl Browser {
    pub(super) fn new(list: &gtk::ListBox, editor_page: &gtk::Box) -> Self {
        let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        sidebar.add_css_class("sidebar");
        sidebar.add_css_class("rs-sidebar");
        let sidebar_header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        sidebar_header.add_css_class("rs-collection-header");
        sidebar_header.set_margin_top(12);
        sidebar_header.set_margin_bottom(12);
        sidebar_header.set_margin_start(16);
        sidebar_header.set_margin_end(12);
        let heading = label(&tr("Library"), "heading");
        heading.set_hexpand(true);
        sidebar_header.append(&heading);
        let new_folder = icon_button("folder-new-symbolic", "New folder…");
        new_folder.add_css_class("flat");
        let rename_folder = button("Rename folder…");
        let move_folder = button("Move folder…");
        let delete_folder = button("Delete folder…");
        let folders_menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(tr("Folder actions"))
            .build();
        folders_menu.add_css_class("flat");
        folders_menu.update_property(&[gtk::accessible::Property::Label(&tr("Folder actions"))]);
        let popover = gtk::Popover::new();
        let folder_actions = gtk::Box::new(gtk::Orientation::Vertical, 2);
        folder_actions.set_margin_top(4);
        folder_actions.set_margin_bottom(4);
        for action in [&rename_folder, &move_folder, &delete_folder] {
            action.add_css_class("flat");
            action.set_halign(gtk::Align::Fill);
            folder_actions.append(action);
            let popover = popover.downgrade();
            action.connect_clicked(move |_| {
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
            });
        }
        popover.set_child(Some(&folder_actions));
        folders_menu.set_popover(Some(&popover));
        sidebar_header.append(&new_folder);
        sidebar_header.append(&folders_menu);
        sidebar.append(&sidebar_header);
        let sidebar_list = gtk::ListBox::new();
        sidebar_list.set_activate_on_single_click(true);
        sidebar_list.add_css_class("navigation-sidebar");
        sidebar_list.set_margin_start(6);
        sidebar_list.set_margin_end(6);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&sidebar_list)
            .build();
        sidebar.append(&scroll);

        let list_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list_page.set_width_request(300);
        list_page.add_css_class("rs-note-list");
        let list_header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        list_header.add_css_class("rs-collection-header");
        list_header.set_margin_top(14);
        list_header.set_margin_bottom(14);
        list_header.set_margin_start(18);
        list_header.set_margin_end(14);
        let heading = gtk::Box::new(gtk::Orientation::Vertical, 3);
        heading.set_hexpand(true);
        let title = label(&tr("All Notes"), "title-3");
        title.add_css_class("rs-collection-title");
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_max_width_chars(20);
        let count = label("", "dim-label");
        count.add_css_class("rs-collection-count");
        count.add_css_class("caption");
        heading.append(&title);
        heading.append(&count);
        list_header.append(&heading);
        let search_button =
            icon_button("system-search-symbolic", "Search all active notes (Ctrl+K)");
        search_button.add_css_class("flat");
        search_button.set_valign(gtk::Align::Center);
        list_header.append(&search_button);
        let sort = gtk::MenuButton::builder()
            .icon_name("view-sort-ascending-symbolic")
            .tooltip_text(tr("Sort notes"))
            .valign(gtk::Align::Center)
            .build();
        sort.add_css_class("flat");
        sort.update_property(&[gtk::accessible::Property::Label(&tr("Sort notes"))]);
        let sort_popover = gtk::Popover::new();
        let sort_content = gtk::Box::new(gtk::Orientation::Vertical, 4);
        sort_content.set_margin_top(8);
        sort_content.set_margin_bottom(8);
        sort_content.set_margin_start(8);
        sort_content.set_margin_end(8);
        let sort_heading = label(&tr("Sort notes"), "heading");
        sort_heading.set_margin_bottom(4);
        sort_content.append(&sort_heading);
        let mut sort_choices = Vec::<gtk::CheckButton>::new();
        for name in [
            "Last edited: newest",
            "Last edited: oldest",
            "Created: newest",
            "Title: A–Z",
            "Title: Z–A",
        ] {
            let choice = gtk::CheckButton::with_label(&tr(name));
            if let Some(first) = sort_choices.first() {
                choice.set_group(Some(first));
            } else {
                choice.set_active(true);
            }
            choice.set_margin_top(4);
            choice.set_margin_bottom(4);
            sort_content.append(&choice);
            sort_choices.push(choice);
        }
        sort_popover.set_child(Some(&sort_content));
        sort.set_popover(Some(&sort_popover));
        list_header.append(&sort);
        list_page.append(&list_header);
        let search = gtk::SearchEntry::new();
        search.set_search_delay(0);
        search.set_placeholder_text(Some(&tr("Search all notes")));
        search.set_tooltip_text(Some(&tr("Search all active notes (Ctrl+K)")));
        search.set_margin_start(12);
        search.set_margin_end(12);
        search.set_margin_bottom(12);
        search.set_visible(false);
        list_page.append(&search);
        let issue = label("", "warning");
        issue.add_css_class("caption");
        issue.set_wrap(true);
        issue.set_margin_start(16);
        issue.set_margin_end(16);
        issue.set_margin_bottom(12);
        issue.set_visible(false);
        list_page.append(&issue);
        let empty = label(&tr("Open or create a library to begin."), "dim-label");
        empty.set_wrap(true);
        empty.set_justify(gtk::Justification::Center);
        empty.set_xalign(0.5);
        empty.set_max_width_chars(24);
        let empty_state = gtk::Box::new(gtk::Orientation::Vertical, 14);
        empty_state.add_css_class("rs-empty-state");
        empty_state.set_margin_start(24);
        empty_state.set_margin_end(24);
        empty_state.set_valign(gtk::Align::Center);
        empty_state.set_vexpand(true);
        let empty_icon = gtk::Image::from_icon_name("text-x-generic-symbolic");
        empty_icon.set_pixel_size(40);
        empty_icon.add_css_class("dim-label");
        empty_state.append(&empty_icon);
        empty_state.append(&empty);
        empty
            .bind_property("visible", &empty_state, "visible")
            .sync_create()
            .build();
        list_page.append(&empty_state);
        list.set_activate_on_single_click(true);
        list.add_css_class("rs-notes");
        list.set_margin_start(8);
        list.set_margin_end(8);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(list)
            .build();
        empty
            .bind_property("visible", &scroll, "visible")
            .invert_boolean()
            .sync_create()
            .build();
        list_page.append(&scroll);
        let empty_trash = button("Empty Recently Deleted…");
        empty_trash.set_visible(false);
        empty_trash.add_css_class("destructive-action");
        empty_trash.set_margin_top(8);
        empty_trash.set_margin_bottom(12);
        empty_trash.set_margin_start(12);
        empty_trash.set_margin_end(12);
        list_page.append(&empty_trash);
        let split_view = adw::OverlaySplitView::new();
        split_view.set_min_sidebar_width(220.0);
        split_view.set_max_sidebar_width(260.0);
        split_view.set_sidebar_width_fraction(0.2);
        // Browser owns visibility in every layout. Collapsing/uncollapsing
        // must not automatically reopen the library between our updates.
        split_view.set_pin_sidebar(true);
        split_view.set_show_sidebar(false);
        sidebar.set_visible(false);
        split_view.set_sidebar(Some(&sidebar));
        Self {
            state: Collections::default(),
            catalog: None,
            catalog_pending: None,
            refresh_catalog: false,
            note: None,
            trash: None,
            dialog_pending: false,
            sidebar_rows: Vec::new(),
            sidebar,
            split_view,
            sidebar_list,
            list_page,
            list_header,
            editor_page: editor_page.clone(),
            search,
            search_button,
            sort,
            sort_choices,
            title,
            count,
            empty,
            issue,
            back: icon_button("go-previous-symbolic", "Back"),
            sidebar_toggle: icon_button("sidebar-show-symbolic", "Show library (F9)"),
            focus: icon_button("view-fullscreen-symbolic", "Focus mode (Ctrl+Shift+F)"),
            new_folder,
            rename_folder,
            move_folder,
            delete_folder,
            pin: icon_button("view-pin-symbolic", "Pin note"),
            move_note: icon_button("folder-move-symbolic", "Move note…"),
            delete_note: icon_button("user-trash-symbolic", "Move to Recently Deleted…"),
            restore: button("Restore"),
            purge: button("Delete permanently…"),
            empty_trash,
            import: button("Import Markdown…"),
            save_copy: button("Save draft as new note"),
            preferences: button("Preferences"),
            rebuild: button("Rebuild search index"),
            copy_rejected: button("Copy and clear rejected input"),
            page: Page::List,
            focus_mode: false,
            show_sidebar: false,
            responsive_size: Rc::new(Cell::new(ResponsiveSize::Wide)),
            layout: None,
        }
    }

    pub(super) fn append_to(&self, parent: &gtk::Box) {
        let panes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        panes.set_vexpand(true);
        panes.append(&self.list_page);
        self.editor_page.set_hexpand(true);
        self.editor_page.set_vexpand(true);
        panes.append(&self.editor_page);
        self.split_view.set_content(Some(&panes));
        self.split_view.set_vexpand(true);
        parent.append(&self.split_view);
    }

    pub(super) fn collection_at(&self, index: i32) -> Option<Collection> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.sidebar_rows.get(index))
            .copied()
    }

    pub(super) fn selected_folder(&self) -> Option<&FolderInfo> {
        let Collection::Folder(id) = self.state.collection else {
            return None;
        };
        self.catalog
            .as_ref()?
            .folders
            .iter()
            .find(|folder| folder.id == id)
    }
}

impl Shell {
    pub(super) fn selected_note_id(&self) -> Option<NoteId> {
        self.draft
            .as_ref()
            .map(Draft::note)
            .or_else(|| self.browser.trash.as_ref().map(|note| note.note.id))
    }

    pub(super) fn clear_note(&mut self) {
        self.draft = None;
        self.browser.note = None;
        self.browser.trash = None;
        self.render();
    }

    pub(super) fn query_changed(&mut self) {
        let value = self.browser.search.text();
        match self.browser.state.change_query(&value, Instant::now()) {
            Ok(true) => {
                self.refresh_list = true;
                self.show_rows(Vec::new());
                self.browser.empty.set_text(&tr("Searching…"));
                self.update_collection_title();
            }
            Ok(false) => {}
            Err(_) => self.tell(&tr("Search session exhausted. Restart the app safely.")),
        }
    }

    pub(super) fn open_global_search(&mut self) {
        if self.preedit.get() || self.native_action != 0 {
            self.tell(&tr("Finish or cancel IME composition before leaving."));
            return;
        }
        self.browser.page = Page::List;
        self.leave_focus();
        if self.browser.responsive_size.get() != ResponsiveSize::Wide {
            self.browser.show_sidebar = false;
        }
        self.browser.search.set_visible(true);
        self.apply_layout();
        self.browser.search.grab_focus();
    }

    pub(super) fn close_global_search(&mut self) {
        self.browser.search.set_text("");
        self.query_changed();
        self.browser.search.set_visible(false);
        self.list.grab_focus();
    }

    pub(super) fn update_collection_title(&self) {
        let searching = !self.browser.state.query().is_empty();
        let title = if searching {
            tr("Search results").to_string()
        } else {
            match self.browser.state.collection {
                Collection::All => tr("All Notes").to_string(),
                Collection::Trash => tr("Recently Deleted").to_string(),
                Collection::Folder(_) => self
                    .browser
                    .selected_folder()
                    .map(|folder| {
                        if folder.protected {
                            tr("Notes").to_string()
                        } else {
                            folder.name.clone()
                        }
                    })
                    .unwrap_or_else(|| tr("Folder").to_string()),
            }
        };
        self.browser.title.set_text(&title);
        self.browser.title.set_tooltip_text(Some(&title));
        self.browser
            .list_header
            .update_property(&[gtk::accessible::Property::Label(&title)]);
        let count = if searching && (self.refresh_list || self.latest_list.is_some()) {
            None
        } else if searching {
            u64::try_from(self.rows.len()).ok()
        } else {
            self.browser
                .catalog
                .as_ref()
                .and_then(|catalog| match self.browser.state.collection {
                    Collection::All => Some(catalog.active_total),
                    Collection::Trash => Some(catalog.trash_total),
                    Collection::Folder(id) => catalog
                        .folders
                        .iter()
                        .find(|folder| folder.id == id)
                        .map(|folder| folder.direct_note_count),
                })
        };
        self.browser
            .count
            .set_text(&count.map(note_count).unwrap_or_default());
        self.browser.count.set_visible(count.is_some());
    }

    pub(super) fn select_collection(&mut self, collection: Collection) {
        if self.browser.state.select(collection).is_err() {
            self.tell(&tr("Navigation session exhausted. Restart the app safely."));
            return;
        }
        self.browser.search.set_text("");
        self.browser.search.set_visible(false);
        let retain = match collection {
            Collection::All => self.draft.is_some(),
            Collection::Folder(id) => self
                .browser
                .note
                .as_ref()
                .is_some_and(|note| note.note.folder_id == Some(id)),
            Collection::Trash => self.browser.trash.is_some(),
        };
        if !retain {
            self.clear_note();
        }
        self.browser.page = Page::List;
        self.show_rows(Vec::new());
        self.browser.empty.set_text(&tr("Loading notes…"));
        self.refresh_list = true;
        self.update_collection_title();
        self.show_sidebar();
    }

    pub(super) fn show_sidebar(&mut self) {
        self.browser.sidebar_list.unset_header_func();
        self.browser.sidebar_list.remove_all();
        self.browser.sidebar_rows.clear();
        let Some(catalog) = &self.browser.catalog else {
            return;
        };
        let all_notes = tr("All Notes").to_string();
        let mut rows = vec![(
            Collection::All,
            all_notes.clone(),
            all_notes,
            "view-list-symbolic",
            catalog.active_total,
            0,
        )];
        let mut folders = catalog.folders.iter().collect::<Vec<_>>();
        folders.sort_by_key(|folder| folder_path(&catalog.folders, folder.id).to_lowercase());
        for folder in folders {
            let path = folder_path(&catalog.folders, folder.id);
            // Catalog names exclude path separators. Keep deep hierarchies
            // legible without consuming the entire width with indentation.
            let depth = path.matches(" / ").count().min(4) as i32;
            let name = if folder.protected {
                tr("Notes").to_string()
            } else {
                folder.name.clone()
            };
            let icon = if folder.protected {
                "folder-documents-symbolic"
            } else {
                "folder-symbolic"
            };
            rows.push((
                Collection::Folder(folder.id),
                name,
                path,
                icon,
                folder.direct_note_count,
                depth,
            ));
        }
        let trash = tr("Recently Deleted").to_string();
        rows.push((
            Collection::Trash,
            trash.clone(),
            trash,
            "user-trash-symbolic",
            catalog.trash_total,
            0,
        ));
        let mut folder_heading = false;
        let mut headers = Vec::with_capacity(rows.len());
        for (index, (collection, name, path, icon, count, depth)) in rows.into_iter().enumerate() {
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            content.set_margin_top(9);
            content.set_margin_bottom(9);
            content.set_margin_start(10 + depth * 12);
            content.set_margin_end(10);
            content.append(&gtk::Image::from_icon_name(icon));
            let name_label = label(&name, "rs-folder-name");
            name_label.set_hexpand(true);
            name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            name_label.set_max_width_chars(20);
            content.append(&name_label);
            let count_label = label(&count.to_string(), "rs-folder-count");
            count_label.add_css_class("dim-label");
            count_label.add_css_class("caption");
            content.append(&count_label);
            let row = gtk::ListBoxRow::new();
            row.add_css_class("rs-folder-row");
            row.set_child(Some(&content));
            row.set_tooltip_text(Some(&path));
            row.update_property(&[gtk::accessible::Property::Label(&format!(
                "{name}, {}",
                note_count(count)
            ))]);
            self.browser.sidebar_list.append(&row);
            let header = if matches!(collection, Collection::Folder(_)) && !folder_heading {
                let header = label(&tr("Folders"), "rs-section-heading");
                header.add_css_class("caption");
                header.add_css_class("dim-label");
                header.set_margin_top(18);
                header.set_margin_bottom(6);
                header.set_margin_start(10);
                folder_heading = true;
                Some(header.upcast::<gtk::Widget>())
            } else if collection == Collection::Trash {
                let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
                separator.set_margin_top(12);
                separator.set_margin_bottom(12);
                separator.set_margin_start(10);
                separator.set_margin_end(10);
                Some(separator.upcast::<gtk::Widget>())
            } else {
                None
            };
            headers.push(header);
            self.browser.sidebar_rows.push(collection);
            if collection == self.browser.state.collection {
                self.browser.sidebar_list.select_row(
                    self.browser
                        .sidebar_list
                        .row_at_index(index as i32)
                        .as_ref(),
                );
            }
        }
        set_section_headers(&self.browser.sidebar_list, headers);
        self.update_collection_title();
    }

    pub(super) fn show_search_warning(&self) {
        self.browser.issue.set_visible(true);
        self.browser.issue.set_text(&tr("Some notes need attention. Their original files are preserved; search and previews may be incomplete."));
    }

    pub(super) fn accept_catalog(&mut self, catalog: CatalogSnapshot) {
        if self
            .library
            .as_ref()
            .is_some_and(|library| catalog.generation < library.catalog_generation)
        {
            self.browser.refresh_catalog = true;
            return;
        }
        if let Some(library) = &mut self.library {
            library.catalog_generation = catalog.generation;
        }
        let missing = matches!(self.browser.state.collection, Collection::Folder(id) if !catalog.folders.iter().any(|folder| folder.id == id));
        self.browser.issue.set_visible(!catalog.issues.is_empty());
        self.browser.issue.set_text(&tr("Some notes need attention. Their original files are preserved; search and previews may be incomplete."));
        self.browser.catalog = Some(catalog);
        if missing {
            let _ = self.browser.state.select(Collection::All);
            self.refresh_list = true;
        }
        self.show_sidebar();
    }

    pub(super) fn new_note_folder(&self) -> Option<FolderId> {
        match self.browser.state.collection {
            Collection::Folder(id) if self.browser.state.query().is_empty() => Some(id),
            _ => self
                .library
                .as_ref()
                .map(|library| library.default_folder_id),
        }
    }

    pub(super) fn refresh_collections(&mut self) {
        if self.browser.refresh_catalog
            && self.browser.catalog_pending.is_none()
            && self.can(Capability::GetCatalog)
            && let Some(scope) = self.scope()
            && let Some(id) = self.submit(scope, Command::GetCatalog, Pending::Catalog)
        {
            self.browser.catalog_pending = Some(id);
            self.browser.refresh_catalog = false;
        }
        if !self.refresh_list
            || self.latest_list.is_some()
            || !self.browser.state.due(Instant::now())
        {
            return;
        }
        let Some(scope) = self.scope() else {
            return;
        };
        let command = self.browser.state.command();
        if !self.can(command.capability()) {
            self.browser
                .empty
                .set_text(&tr("This collection is unavailable."));
            return;
        }
        let ticket = self.browser.state.ticket();
        if let Some(id) = self.submit(scope, command, Pending::List(ticket)) {
            self.latest_list = Some(id);
            self.refresh_list = false;
        }
    }

    pub(super) fn listing_current(
        &mut self,
        ticket: &ViewTicket,
        generation: CatalogGeneration,
    ) -> bool {
        if !self.browser.state.accepts(ticket) {
            return false;
        }
        if self
            .library
            .as_ref()
            .is_some_and(|library| generation < library.catalog_generation)
        {
            self.refresh_list = true;
            return false;
        }
        true
    }

    pub(super) fn show_rows(&mut self, rows: Vec<NoteRow>) {
        let selected = self.selected_note_id();
        self.list.unset_header_func();
        self.list.remove_all();
        let mut group = String::new();
        let mut headers = Vec::with_capacity(rows.len());
        for (index, note) in rows.iter().enumerate() {
            let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
            content.set_halign(gtk::Align::Fill);
            content.set_margin_top(12);
            content.set_margin_bottom(12);
            content.set_margin_start(14);
            content.set_margin_end(14);
            let title_text = note
                .title
                .as_deref()
                .map(str::to_owned)
                .unwrap_or_else(|| tr("Untitled").to_string());
            let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let title = label(&title_text, "rs-note-title");
            title.add_css_class("heading");
            title.set_hexpand(true);
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            title.set_max_width_chars(30);
            title_row.append(&title);
            if note.pinned {
                let pin = gtk::Image::from_icon_name("view-pin-symbolic");
                pin.set_tooltip_text(Some(&tr("Pinned")));
                pin.update_property(&[gtk::accessible::Property::Label(&tr("Pinned"))]);
                title_row.append(&pin);
            }
            content.append(&title_row);
            if !note.preview.is_empty() {
                let preview = label(&note.preview, "rs-note-preview");
                preview.add_css_class("dim-label");
                preview.set_wrap(true);
                preview.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                preview.set_lines(2);
                preview.set_ellipsize(gtk::pango::EllipsizeMode::End);
                preview.set_max_width_chars(30);
                let attributes = gtk::pango::AttrList::new();
                for range in &note.highlights {
                    if range.start >= range.end
                        || note.preview.get(range.start..range.end).is_none()
                    {
                        continue;
                    }
                    if let (Ok(start), Ok(end)) =
                        (u32::try_from(range.start), u32::try_from(range.end))
                    {
                        let mut weight = gtk::pango::AttrInt::new_weight(gtk::pango::Weight::Bold);
                        weight.set_start_index(start);
                        weight.set_end_index(end);
                        attributes.insert(weight);
                    }
                }
                preview.set_attributes(Some(&attributes));
                content.append(&preview);
            }
            let metadata = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            metadata.add_css_class("dim-label");
            if let Some(stamp) = note.stamp {
                let text = if let Some(expires) = note.expires {
                    format!(
                        "{} {} · {} {}",
                        tr("Deleted"),
                        local_date(stamp),
                        tr("Expires"),
                        local_date(expires)
                    )
                } else {
                    compact_date(stamp)
                };
                let date = label(&text, "rs-note-date");
                date.add_css_class("caption");
                date.set_ellipsize(gtk::pango::EllipsizeMode::End);
                date.set_tooltip_text(Some(&local_date(stamp)));
                metadata.append(&date);
            }
            if self.browser.state.collection == Collection::All
                && let Some(folder_id) = note.folder
                && let Some(folder) = self.browser.catalog.as_ref().and_then(|catalog| {
                    catalog.folders.iter().find(|folder| folder.id == folder_id)
                })
            {
                let folder_name = if folder.protected {
                    tr("Notes").to_string()
                } else {
                    folder.name.clone()
                };
                let folder = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                folder.set_hexpand(true);
                folder.set_halign(gtk::Align::End);
                let icon = gtk::Image::from_icon_name("folder-symbolic");
                icon.set_pixel_size(12);
                folder.append(&icon);
                let name = label(&folder_name, "caption");
                name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                name.set_max_width_chars(16);
                folder.append(&name);
                folder.set_tooltip_text(Some(&folder_name));
                metadata.append(&folder);
            }
            if metadata.first_child().is_some() {
                content.append(&metadata);
            }
            let row = gtk::ListBoxRow::new();
            row.add_css_class("rs-note-row");
            row.set_child(Some(&content));
            let next_group = if note.pinned {
                tr("Pinned").to_string()
            } else if self.browser.state.query().is_empty()
                && self.browser.state.sort.field != SortField::Title
            {
                note.stamp.map(date_group).unwrap_or_default()
            } else {
                String::new()
            };
            self.list.append(&row);
            let header = if next_group != group && !next_group.is_empty() {
                let header = label(&next_group, "rs-section-heading");
                header.add_css_class("heading");
                header.set_margin_top(18);
                header.set_margin_bottom(8);
                header.set_margin_start(14);
                Some(header.upcast::<gtk::Widget>())
            } else {
                None
            };
            headers.push(header);
            group = next_group;
            if selected == Some(note.id) {
                self.list
                    .select_row(self.list.row_at_index(index as i32).as_ref());
            }
        }
        set_section_headers(&self.list, headers);
        self.browser.empty.set_visible(rows.is_empty());
        let text = if self.library.is_none() {
            "Open or create a library to begin."
        } else if !self.browser.state.query().is_empty() {
            "No notes match your search."
        } else if self.browser.state.collection == Collection::Trash {
            "Recently Deleted is empty. Deleted notes remain here for 30 days."
        } else {
            "No notes yet. Create a note or import a Markdown file."
        };
        self.browser.empty.set_text(&tr(text));
        self.rows = rows;
        self.update_collection_title();
    }

    pub(super) fn current_version(&self, id: NoteId) -> Option<NoteVersion> {
        self.draft
            .as_ref()
            .filter(|draft| draft.note() == id && draft.ready_to_leave())
            .map(|draft| draft.live_snapshot().expected)
    }

    pub(super) fn management_action(&mut self, action: &Action) -> Option<RequestId> {
        let Some(scope) = self.scope() else {
            self.tell(&tr("Open a library first."));
            return None;
        };
        if !self.writable() {
            self.tell(&tr("This library is read-only or needs recovery."));
            return None;
        }
        let (command, pending) = match action {
            Action::Pin(id, pinned) => (
                Command::SetPinned {
                    id: *id,
                    expected: self.current_version(*id)?,
                    pinned: *pinned,
                },
                Pending::NoteMutation(*id),
            ),
            Action::MoveNote(id, folder) => (
                Command::MoveNote {
                    id: *id,
                    expected: self.current_version(*id)?,
                    destination: *folder,
                },
                Pending::NoteMutation(*id),
            ),
            Action::Folder(operation) => {
                let command = match operation {
                    FolderMutation::Create { parent, name } => Command::CreateFolder {
                        parent: *parent,
                        name: name.clone(),
                    },
                    FolderMutation::Rename { id, expected, name } => Command::RenameFolder {
                        id: *id,
                        expected: expected.clone(),
                        name: name.clone(),
                    },
                    FolderMutation::Move {
                        id,
                        expected,
                        parent,
                    } => Command::MoveFolder {
                        id: *id,
                        expected: expected.clone(),
                        parent: *parent,
                    },
                };
                (command, Pending::Folder)
            }
            Action::Plan(plan) => {
                let intent = match plan {
                    PlanAction::Trash(id) => DestructiveIntent::TrashNote {
                        id: *id,
                        expected: self.current_version(*id)?,
                    },
                    PlanAction::Folder(id, expected) => DestructiveIntent::DeleteFolder {
                        id: *id,
                        expected: expected.clone(),
                    },
                    PlanAction::Purge(id, expected) => DestructiveIntent::PurgeNote {
                        id: *id,
                        expected: expected.clone(),
                    },
                    PlanAction::Empty => DestructiveIntent::EmptyTrash,
                };
                (Command::PlanDestructive(intent), Pending::Plan)
            }
            Action::Execute(token) => (
                Command::ExecuteDestructive {
                    token: token.clone(),
                },
                Pending::Operation,
            ),
            Action::Restore(id, expected) => (
                Command::RestoreNote {
                    id: *id,
                    expected: expected.clone(),
                },
                Pending::Restore,
            ),
            Action::Import(paths, folder) => (
                Command::ImportMarkdown {
                    sources: paths.clone(),
                    folder: *folder,
                    preserve_tags: true,
                },
                Pending::Import,
            ),
            Action::Rebuild => (Command::RebuildIndex, Pending::Index),
            _ => {
                self.tell(&tr("Action unavailable."));
                return None;
            }
        };
        if !self.can(command.capability()) {
            self.tell(&tr("Action unavailable."));
            return None;
        }
        self.submit(scope, command, pending)
    }

    pub(super) fn confirm_plan(&mut self, plan: ConfirmationPlan) {
        let Some(scope) = self.scope() else {
            return;
        };
        let (heading, accept) = match &plan.action {
            DestructiveIntent::TrashNote { .. } => {
                ("Move note to Recently Deleted?", "Delete note")
            }
            DestructiveIntent::DeleteFolder { .. } => {
                ("Delete folder and its contents?", "Delete folder")
            }
            DestructiveIntent::PurgeNote { .. } => {
                ("Permanently delete this note?", "Delete permanently")
            }
            DestructiveIntent::EmptyTrash => ("Empty Recently Deleted?", "Delete permanently"),
        };
        let consequence = if plan.irreversible {
            tr("This permanently deletes the listed notes and cannot be undone.")
        } else {
            tr(
                "Notes can be restored from Recently Deleted for 30 days. Deleted folder hierarchy is not restored.",
            )
        };
        let body = format!(
            "{} {} · {} {}\n\n{}",
            plan.affected_note_count,
            tr(if plan.affected_note_count == 1 {
                "note"
            } else {
                "notes"
            }),
            plan.affected_folder_count,
            tr(if plan.affected_folder_count == 1 {
                "folder"
            } else {
                "folders"
            }),
            consequence
        );
        let dialog = adw::AlertDialog::builder()
            .heading(tr(heading))
            .body(body)
            .close_response("cancel")
            .default_response("cancel")
            .build();
        dialog.add_response("cancel", &tr("Cancel"));
        dialog.add_response("confirm", &tr(accept));
        dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
        self.browser.dialog_pending = true;
        self.update_controls();
        let weak = self.weak.clone();
        dialog.choose(
            Some(&self.window),
            None::<&gtk::gio::Cancellable>,
            move |response| {
                if let Some(shell) = weak.upgrade() {
                    let mut shell = shell.borrow_mut();
                    shell.browser.dialog_pending = false;
                    if response.as_str() == "confirm" {
                        if shell.scope() == Some(scope) {
                            shell.queue(Action::Execute(plan.token));
                        } else {
                            shell.tell(&tr("Library changed. Review the action again."));
                        }
                    }
                }
            },
        );
    }

    pub(super) fn apply_note_mutation(&mut self, note: VersionedNote) {
        if self
            .draft
            .as_mut()
            .is_some_and(|draft| draft.adopt_note_update(&note).is_ok())
        {
            if self.browser.state.query().is_empty()
                && self
                    .browser
                    .note
                    .as_ref()
                    .is_some_and(|prior| prior.note.folder_id != note.note.folder_id)
                && let Collection::Folder(current) = self.browser.state.collection
                && let Some(destination) = note.note.folder_id
                && destination != current
            {
                let _ = self.browser.state.select(Collection::Folder(destination));
                self.show_sidebar();
            }
            self.browser.note = Some(note);
            self.refresh_list = true;
            self.browser.refresh_catalog = true;
            self.tell(&tr("Note updated."));
        } else {
            self.fail();
            self.tell(&tr("Could not reconcile the note update. Your draft is retained; copy it before restarting."));
        }
    }

    pub(super) fn operation_completed(&mut self, receipt: MutationReceipt<OperationReport>) {
        let report = receipt.value;
        if self
            .selected_note_id()
            .is_some_and(|id| report.completed.contains(&AffectedItem::Note(id)))
        {
            self.clear_note();
            self.browser.page = Page::List;
        }
        self.refresh_list = true;
        self.browser.refresh_catalog = true;
        if report.state == OperationState::Complete && receipt.warnings.is_empty() {
            self.tell(&tr("Operation completed."));
        } else {
            if report.state == OperationState::RecoveryRequired
                && let Some(library) = &mut self.library
            {
                library.access = LibraryAccess::RecoveryRequired;
            }
            self.tell(&tr("The operation needs attention. Completed changes are shown; remaining data is preserved. Reopen the library before retrying."));
        }
    }

    pub(super) fn update_management_controls(&self) {
        let idle = self.transition.is_none()
            && self.transition_id.is_none()
            && !self.browser.dialog_pending;
        let ready = idle
            && self.writable()
            && !self.preedit.get()
            && !self.paste_pending
            && !self.link_pending;
        let active = self.draft.is_some() && self.browser.trash.is_none();
        let trash = self.browser.trash.is_some();
        let folder = self.browser.selected_folder();
        let custom_folder = folder.is_some_and(|folder| !folder.protected);
        self.browser
            .new_folder
            .set_sensitive(ready && self.can(Capability::CreateFolder));
        self.browser
            .rename_folder
            .set_sensitive(ready && custom_folder && self.can(Capability::RenameFolder));
        self.browser
            .move_folder
            .set_sensitive(ready && custom_folder && self.can(Capability::MoveFolder));
        self.browser.delete_folder.set_sensitive(
            ready
                && custom_folder
                && self.can(Capability::PlanDestructive)
                && self.can(Capability::ExecuteDestructive),
        );
        self.browser.pin.set_visible(active);
        self.browser.move_note.set_visible(active);
        self.browser.delete_note.set_visible(active);
        let pinned = self
            .browser
            .note
            .as_ref()
            .is_some_and(|note| note.note.pinned);
        let pin_label = tr(if pinned { "Unpin note" } else { "Pin note" });
        self.browser.pin.set_tooltip_text(Some(&pin_label));
        self.browser
            .pin
            .update_property(&[gtk::accessible::Property::Label(&pin_label)]);
        if pinned {
            self.browser.pin.add_css_class("suggested-action");
        } else {
            self.browser.pin.remove_css_class("suggested-action");
        }
        self.browser
            .pin
            .set_sensitive(ready && active && self.can(Capability::SetPinned));
        self.browser
            .move_note
            .set_sensitive(ready && active && self.can(Capability::MoveNote));
        self.browser.delete_note.set_sensitive(
            ready
                && active
                && self.can(Capability::PlanDestructive)
                && self.can(Capability::ExecuteDestructive),
        );
        self.browser.restore.set_visible(trash);
        self.browser.purge.set_visible(trash);
        self.browser
            .restore
            .set_sensitive(ready && trash && self.can(Capability::RestoreNote));
        self.browser.purge.set_sensitive(
            ready
                && trash
                && self.can(Capability::PlanDestructive)
                && self.can(Capability::ExecuteDestructive),
        );
        self.browser.empty_trash.set_visible(
            self.browser.state.collection == Collection::Trash
                && self.browser.state.query().is_empty(),
        );
        self.browser.empty_trash.set_sensitive(
            ready
                && self
                    .browser
                    .catalog
                    .as_ref()
                    .is_some_and(|catalog| catalog.trash_total > 0)
                && self.can(Capability::PlanDestructive)
                && self.can(Capability::ExecuteDestructive),
        );
        self.browser
            .import
            .set_sensitive(ready && self.can(Capability::ImportMarkdown));
        self.browser
            .rebuild
            .set_sensitive(ready && self.can(Capability::RebuildIndex));
        self.browser
            .preferences
            .set_sensitive(idle && self.can(Capability::PatchSettings));
        self.browser.save_copy.set_sensitive(
            ready
                && self
                    .draft
                    .as_ref()
                    .is_some_and(|draft| !draft.has_flights())
                && self.can(Capability::CreateNote),
        );
        self.browser
            .copy_rejected
            .set_visible(self.rejected_input.is_some());
        self.browser.sort.set_sensitive(
            self.browser.state.query().is_empty()
                && self.browser.state.collection != Collection::Trash,
        );
        self.browser
            .search
            .set_sensitive(self.library.is_some() && self.can(Capability::Search));
        self.browser
            .search_button
            .set_sensitive(self.library.is_some() && self.can(Capability::Search));
        self.browser
            .sidebar_list
            .set_sensitive(idle && !self.preedit.get());
    }

    pub(super) fn apply_layout(&mut self) {
        // Keep the composing TextView realized and focused; the next tick
        // applies a resize after the IME commits or cancels its preedit.
        if self.preedit.get() || self.native_action != 0 {
            return;
        }
        let size = self.browser.responsive_size.get();
        let current = (
            size,
            self.browser.page,
            self.browser.focus_mode,
            self.browser.show_sidebar,
        );
        if self.browser.layout == Some(current) {
            return;
        }
        self.browser.layout = Some(current);
        let focus = self.browser.focus_mode;
        let compact = size == ResponsiveSize::Compact;
        let sidebar_shown = !focus
            && if compact {
                self.browser.page == Page::Library
            } else {
                self.browser.show_sidebar
            };
        // Adw 1.9 snapshots the old layout before breakpoint setters/signals.
        // Its uncollapsed allocator still gives the closed sidebar bin the
        // remaining width, which can be zero at the content minimum. Keep the
        // closed child out of layout so its margins cannot receive negatives.
        self.browser.sidebar.set_visible(sidebar_shown);
        // A drawer below the wide breakpoint prevents the library's minimum
        // width from squeezing the document or blocking compact navigation.
        self.browser
            .split_view
            .set_collapsed(size != ResponsiveSize::Wide);
        self.browser.split_view.set_show_sidebar(sidebar_shown);
        self.browser
            .list_page
            .set_visible(!focus && (!compact || self.browser.page != Page::Editor));
        self.browser
            .editor_page
            .set_visible(focus || !compact || self.browser.page == Page::Editor);
        self.browser.list_page.set_hexpand(compact);
        self.browser.sidebar.set_hexpand(compact);
        self.browser.back.set_visible(compact || focus);
        let sidebar_label = tr(if sidebar_shown {
            "Hide library (F9)"
        } else {
            "Show library (F9)"
        });
        self.browser
            .sidebar_toggle
            .set_tooltip_text(Some(&sidebar_label));
        self.browser
            .sidebar_toggle
            .update_property(&[gtk::accessible::Property::Label(&sidebar_label)]);
        let focus_label = tr(if focus {
            "Leave focus mode (Ctrl+Shift+F)"
        } else {
            "Focus mode (Ctrl+Shift+F)"
        });
        self.browser.focus.set_tooltip_text(Some(&focus_label));
        self.browser
            .focus
            .update_property(&[gtk::accessible::Property::Label(&focus_label)]);
    }

    pub(super) fn sidebar_visibility_changed(&mut self, visible: bool) {
        if self.browser.responsive_size.get() == ResponsiveSize::Compact {
            if visible {
                self.browser.page = Page::Library;
            } else if self.browser.page == Page::Library {
                self.browser.page = Page::List;
            }
        } else {
            self.browser.show_sidebar = visible;
        }
        self.browser.layout = None;
        self.apply_layout();
    }

    pub(super) fn toggle_sidebar(&mut self) {
        if self.preedit.get() || self.native_action != 0 {
            self.tell(&tr("Finish or cancel IME composition before leaving."));
            return;
        }
        self.browser.focus_mode = false;
        if self.browser.responsive_size.get() == ResponsiveSize::Compact {
            self.browser.page = if self.browser.page == Page::Library {
                Page::List
            } else {
                Page::Library
            };
        } else {
            self.browser.show_sidebar = !self.browser.show_sidebar;
        }
        self.apply_layout();
    }

    pub(super) fn leave_focus(&mut self) {
        self.browser.focus_mode = false;
    }

    pub(super) fn back(&mut self) {
        if self.preedit.get() || self.native_action != 0 {
            self.tell(&tr("Finish or cancel IME composition before leaving."));
            return;
        }
        if self.browser.focus_mode {
            self.browser.focus_mode = false;
        } else {
            self.browser.page = match self.browser.page {
                Page::Editor => Page::List,
                _ => Page::Library,
            };
        }
        self.apply_layout();
    }

    pub(super) fn toggle_focus(&mut self) {
        if self.preedit.get() || self.native_action != 0 {
            self.tell(&tr("Finish or cancel IME composition before leaving."));
            return;
        }
        self.browser.focus_mode = !self.browser.focus_mode;
        if self.browser.focus_mode {
            self.browser.page = Page::Editor;
        }
        self.apply_layout();
    }
}

fn note_count(count: u64) -> String {
    tr(if count == 1 {
        "{count} note"
    } else {
        "{count} notes"
    })
    .replace("{count}", &count.to_string())
}

fn local_datetime(stamp: Timestamp) -> Option<gtk::glib::DateTime> {
    gtk::glib::DateTime::from_iso8601(&stamp.to_rfc3339(), None)
        .ok()?
        .to_local()
        .ok()
}

fn local_date(stamp: Timestamp) -> String {
    local_datetime(stamp)
        .and_then(|date| date.format("%x %H:%M").ok())
        .map(|text| text.to_string())
        .unwrap_or_else(|| stamp.to_rfc3339())
}

fn compact_date(stamp: Timestamp) -> String {
    let Some(date) = local_datetime(stamp) else {
        return local_date(stamp);
    };
    let today = gtk::glib::DateTime::now_local()
        .is_ok_and(|now| date.year() == now.year() && date.day_of_year() == now.day_of_year());
    date.format(if today { "%H:%M" } else { "%x" })
        .map(|text| text.to_string())
        .unwrap_or_else(|_| local_date(stamp))
}

fn date_group(stamp: Timestamp) -> String {
    let Some(date) = local_datetime(stamp).and_then(|date| date.format("%F").ok()) else {
        return String::new();
    };
    let Ok(now) = gtk::glib::DateTime::now_local() else {
        return String::new();
    };
    for (days, name) in [
        (0, "Today"),
        (1, "Yesterday"),
        (7, "Previous 7 days"),
        (30, "Previous 30 days"),
    ] {
        if let Ok(boundary) = now.add_days(-days)
            && let Ok(boundary) = boundary.format("%F")
            && date.as_str() >= boundary.as_str()
        {
            return tr(name).to_string();
        }
    }
    tr("Older").to_string()
}
