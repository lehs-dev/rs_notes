// SPDX-License-Identifier: GPL-3.0-or-later
//! Native note workspace. GTK owns presentation; all library operations
//! are submitted to the worker and use version-checked core commands.

mod dialogs;
mod management;

#[cfg(test)]
mod tests;

use crate::state::collections::{Collection, ViewTicket};
use management::{Browser, FolderMutation, NoteRow, Page, PlanAction};

use crate::{
    bridge::{Bridge, Notice},
    i18n::tr,
    recovery_view::RecoveryView,
    state::draft::{Draft, RecoveryStatus, SaveStatus},
};
use adw::prelude::*;
use notes_core::{
    api::*,
    editor::{BlockStyle, EditOperation, Mark},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

enum Action {
    Open(PathBuf, OpenMode),
    DefaultLibrary(OpenMode),
    Note(NoteId, NoteLocationKind),
    Collection(Collection),
    Pin(NoteId, bool),
    MoveNote(NoteId, FolderId),
    Folder(FolderMutation),
    Plan(PlanAction),
    Execute(ConfirmationToken),
    Restore(NoteId, NoteVersion),
    Import(Vec<PathBuf>, FolderId),
    Rebuild,
    Create(String),
    Recover(Box<RecoveryDraft>),
    Quit,
}

enum Pending {
    Capabilities,
    Settings,
    Open,
    OpenDefault(OpenMode),
    Note(NoteId, NoteLocationKind),
    Create,
    List(ViewTicket),
    Catalog,
    NoteMutation(NoteId),
    RefreshCurrent(NoteId),
    Folder,
    Plan,
    Operation,
    Restore,
    Import,
    Index,
    Preferences,
    RecoveryList(bool),
    RecoveryRead(Box<RecoverySummary>),
    RecoverNote(Box<RecoveryDraft>),
    RecoveryDiscard,
    InspectExport {
        source: Box<ExportDraftSource>,
        path: PathBuf,
    },
    Export,
    Shutdown,
}

struct Shell {
    weak: Weak<RefCell<Shell>>,
    window: adw::ApplicationWindow,
    list: gtk::ListBox,
    text: gtk::TextView,
    status: gtk::Label,
    recovery_status: gtk::Label,
    message: gtk::Label,
    new_note: gtk::Button,
    save_now: gtk::Button,
    open: gtk::Button,
    create_library: gtk::Button,
    recover: gtk::Button,
    copy: gtk::Button,
    export: gtk::Button,
    discard_ram: gtk::Button,
    recovery_view: RecoveryView,
    recovery_entries: Vec<RecoverySummary>,
    selected_recovery: Option<RecoveryDraft>,
    latest_recovery_read: Option<RequestId>,
    bridge: Bridge,
    capabilities: CapabilitySet,
    library: Option<LibraryInfo>,
    rows: Vec<NoteRow>,
    browser: Browser,
    settings: AppSettings,
    backpressure: bool,
    draft: Option<Draft>,
    pending: HashMap<RequestId, (RequestScope, Pending)>,
    transition: Option<Action>,
    transition_id: Option<RequestId>,
    latest_list: Option<RequestId>,
    refresh_list: bool,
    force_save: bool,
    failed: bool,
    closing: bool,
    exit_without_core: bool,
    input_blocked: bool,
    native_action: usize,
    native_refused: bool,
    paste_pending: bool,
    link_pending: bool,
    native_intent: crate::editor::intent::NativeIntent,
    anchors: crate::editor::anchors::Anchors,
    render_pending: bool,
    rejected_input: Option<String>,
    mode_button: gtk::Button,
    editor_actions: gtk::Box,
    format_actions: gtk::Box,
    find_entry: gtk::SearchEntry,
    find_count: gtk::Label,
    rendering: Rc<Cell<bool>>,
    preedit: Rc<Cell<bool>>,
}

fn button(label: &str) -> gtk::Button {
    gtk::Button::with_label(&tr(label))
}

impl Shell {
    fn scope(&self) -> Option<RequestScope> {
        self.library
            .as_ref()
            .map(|library| RequestScope::Library(library.epoch))
    }

    fn can(&self, capability: Capability) -> bool {
        !self.failed && !self.closing && self.capabilities.contains(capability)
    }

    fn writable(&self) -> bool {
        self.library
            .as_ref()
            .is_some_and(|library| library.access == LibraryAccess::Ready)
    }

    fn tell(&self, text: &str) {
        self.message.set_text(text);
    }

    fn submit(
        &mut self,
        scope: RequestScope,
        command: Command,
        pending: Pending,
    ) -> Option<RequestId> {
        match self.bridge.submit(scope, command) {
            Ok(id) => {
                self.pending.insert(id, (scope, pending));
                Some(id)
            }
            Err(SubmitError::QueueFull) => {
                self.backpressure = true;
                self.tell(&tr("Core busy; retry the action."));
                None
            }
            Err(_) => {
                self.tell(&tr("Core unavailable; your draft is retained."));
                None
            }
        }
    }

    fn request_quit(&mut self) {
        if self.browser.dialog_pending {
            return;
        }
        if self.rejected_input.is_some()
            || self.render_pending
            || self.native_action != 0
            || self.paste_pending
            || self.link_pending
        {
            self.tell(&tr("Resolve pending editor input before leaving."));
            return;
        }
        if self.preedit.get() {
            self.tell(&tr("Finish or cancel IME composition before leaving."));
            return;
        }
        let dirty = self.draft.as_ref().is_some_and(Draft::dirty);
        if self.failed && !dirty {
            self.exit_without_core = true;
        } else if self.failed
            || self.draft.as_ref().is_some_and(|draft| {
                matches!(
                    draft.save_status(),
                    SaveStatus::Conflict
                        | SaveStatus::Uncertain
                        | SaveStatus::Error(_)
                        | SaveStatus::Recovered
                )
            })
        {
            self.confirm_discard_ram(true);
        } else {
            self.queue(Action::Quit);
        }
    }

    fn confirm_discard_ram(&self, quit: bool) {
        let Some(draft) = &self.draft else {
            return;
        };
        if draft.has_flights()
            || self.rejected_input.is_some()
            || self.render_pending
            || self.native_action != 0
            || self.paste_pending
            || self.link_pending
            || self.preedit.get()
            || self.transition.is_some()
            || self.transition_id.is_some()
        {
            self.tell(&tr(
                "Wait for outstanding writes or IME composition before discarding.",
            ));
            return;
        }
        let selected = draft.live_snapshot();
        let weak = self.weak.clone();
        confirm(
            &self.window,
            "Discard in-memory draft?",
            "Unsaved text may be lost. Existing recovery snapshots are kept. Copy or export first if needed.",
            "Discard",
            move || {
                if let Some(shell) = weak.upgrade() {
                    let mut shell = shell.borrow_mut();
                    let still_selected = shell.draft.as_ref().is_some_and(|draft| {
                        let current = draft.live_snapshot();
                        !draft.has_flights()
                            && current.session_id == selected.session_id
                            && current.generation == selected.generation
                            && current.body == selected.body
                    });
                    if !still_selected {
                        shell.tell(&tr("Draft changed; confirm again."));
                        return;
                    }
                    shell.clear_note();
                    if quit {
                        if shell.failed {
                            shell.exit_without_core = true;
                        } else {
                            shell.queue(Action::Quit);
                        }
                    }
                }
            },
        );
    }

    fn queue(&mut self, action: Action) {
        if self.rejected_input.is_some()
            || self.render_pending
            || self.native_action != 0
            || self.paste_pending
            || self.link_pending
        {
            self.tell(&tr("Resolve pending editor input before leaving."));
            return;
        }
        if self.transition.is_some()
            || self.transition_id.is_some()
            || self.closing
            || self.browser.dialog_pending
        {
            return;
        }
        if self.preedit.get() {
            self.tell(&tr("Finish or cancel IME composition before leaving."));
            return;
        }
        if self.failed {
            self.tell(&tr("Core unavailable. Copy your draft before closing."));
            return;
        }
        self.transition = Some(action);
        self.force_save = true;
        self.update_controls();
    }

    fn advance(&mut self) {
        if self.transition.is_none() || self.preedit.get() {
            return;
        }
        if let Some(draft) = &self.draft {
            if matches!(
                draft.save_status(),
                SaveStatus::Conflict
                    | SaveStatus::Uncertain
                    | SaveStatus::Error(_)
                    | SaveStatus::WorkerFailed
                    | SaveStatus::Recovered
            ) {
                self.transition = None;
                self.force_save = false;
                self.tell(&tr(
                    "Could not flush the draft. Stay on this note and resolve the error.",
                ));
                return;
            }
            if !draft.ready_to_leave() {
                return;
            }
        }
        let Some(action) = self.transition.take() else {
            return;
        };
        self.force_save = false;
        if let Action::Collection(collection) = action {
            self.select_collection(collection);
            return;
        }
        self.backpressure = false;
        let id = match &action {
            Action::DefaultLibrary(mode) if self.can(Capability::OpenLibrary) => self.submit(
                RequestScope::App,
                Command::OpenLibrary {
                    path: gtk::glib::user_data_dir().join("rs-notes").join("library"),
                    mode: *mode,
                },
                Pending::OpenDefault(*mode),
            ),
            Action::Open(path, mode) if self.can(Capability::OpenLibrary) => self.submit(
                RequestScope::App,
                Command::OpenLibrary {
                    path: path.clone(),
                    mode: *mode,
                },
                Pending::Open,
            ),
            Action::Note(id, location) if self.can(Capability::GetNote) => {
                if self.selected_note_id() == Some(*id) {
                    self.browser.page = Page::Editor;
                    self.apply_layout();
                    self.text.grab_focus();
                    return;
                }
                self.scope().and_then(|scope| {
                    self.submit(
                        scope,
                        Command::GetNote {
                            id: *id,
                            location: *location,
                        },
                        Pending::Note(*id, *location),
                    )
                })
            }
            Action::Create(body) if self.can(Capability::CreateNote) && self.writable() => {
                let folder = self.new_note_folder();
                self.scope().zip(folder).and_then(|(scope, folder)| {
                    self.submit(
                        scope,
                        Command::CreateNote {
                            folder,
                            initial_body: body.clone(),
                        },
                        Pending::Create,
                    )
                })
            }
            Action::Recover(draft) if self.can(Capability::GetNote) && self.writable() => {
                self.scope().and_then(|scope| {
                    self.submit(
                        scope,
                        Command::GetNote {
                            id: draft.summary.key.note_id,
                            location: NoteLocationKind::Active,
                        },
                        Pending::RecoverNote(draft.clone()),
                    )
                })
            }
            Action::Quit if self.can(Capability::Shutdown) => {
                self.submit(RequestScope::App, Command::Shutdown, Pending::Shutdown)
            }
            _ => self.management_action(&action),
        };
        if let Some(id) = id {
            self.transition_id = Some(id);
            if matches!(action, Action::Quit) {
                self.closing = true;
            }
        } else if self.backpressure {
            // Only retry a command that was never admitted.
            self.transition = Some(action);
        }
    }

    fn install(&mut self, note: VersionedNote) {
        let Some(library) = &self.library else {
            return;
        };
        let observed = note.clone();
        match Draft::open_with_mode(library.id, library.epoch, note, self.settings.editor_mode) {
            Ok(draft) => {
                self.browser.note = Some(observed);
                self.browser.trash = None;
                self.draft = Some(draft);
                self.browser.page = Page::Editor;
                self.render();
                self.apply_layout();
                self.text.grab_focus();
            }
            Err(_) => self.tell(&tr("Cannot open this note safely.")),
        }
    }

    fn render(&mut self) {
        self.render_pending = false;
        self.native_intent = Default::default();
        self.native_refused = false;
        self.rendering.set(true);
        self.text.set_monospace(
            self.draft
                .as_ref()
                .is_none_or(|draft| draft.mode() == EditorMode::Source),
        );
        let buffer = self.text.buffer();
        let focus = self.anchors.clear(&buffer);
        self.input_blocked = if let Some(draft) = &self.draft {
            let snapshot = draft.editor_snapshot();
            let session = draft.session();
            let weak = self.weak.clone();
            let rendered = crate::editor::render(&buffer, &snapshot);
            !rendered
                || !self
                    .anchors
                    .install(&self.text, &snapshot, focus, move |action| {
                        if let Some(shell) = weak.upgrade()
                            && let Ok(mut shell) = shell.try_borrow_mut()
                        {
                            shell.toggle_anchor(session, action);
                        }
                    })
        } else {
            buffer.set_text(
                self.browser
                    .trash
                    .as_ref()
                    .map_or("", |note| note.note.body.as_str()),
            );
            false
        };
        self.rendering.set(false);
        self.paint_find(None);
        if self.input_blocked {
            self.tell(&tr("Source projection mismatch; canonical draft retained."));
        } else if self
            .draft
            .as_ref()
            .is_some_and(|draft| draft.editor_snapshot().source_only_reason.is_some())
        {
            self.tell(&tr(
                "This note is available in Source mode to preserve its Markdown.",
            ));
        } else if self.draft.as_ref().is_some_and(|draft| {
            draft.mode() == EditorMode::Rich && self.anchors.missing_tasks(&draft.editor_snapshot())
        }) {
            self.tell(&tr(
                "Some checklist items cannot be mapped safely; use Source mode for those items.",
            ));
        }
    }

    fn offsets(&self) -> (i32, i32) {
        let buffer = self.text.buffer();
        (
            self.anchors
                .logical(
                    &buffer,
                    buffer.iter_at_mark(&buffer.selection_bound()).offset(),
                )
                .unwrap_or(-1),
            self.anchors
                .logical(&buffer, buffer.cursor_position())
                .unwrap_or(-1),
        )
    }

    fn toggle_anchor(
        &mut self,
        session: EditorSessionId,
        action: crate::editor::anchors::TaskAction,
    ) {
        let valid = !self.preedit.get()
            && self.can_edit()
            && self.draft.as_ref().is_some_and(|draft| {
                draft.session() == session
                    && draft
                        .editor_snapshot()
                        .projection
                        .is_some_and(|p| p.generation == action.projection)
            });
        if valid {
            let buffer = self.text.buffer();
            let displayed = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
            if let Some(draft) = &mut self.draft
                && draft
                    .edit_operation(
                        &displayed,
                        action.offset,
                        action.offset,
                        EditOperation::ToggleTask { node_id: action.id },
                        Instant::now(),
                    )
                    .is_err()
            {
                self.tell(&tr("Edit rejected; original draft retained."));
            }
        }
        // Reconcile native checkbox state even on a stale/rejected event.
        // Never destroy a checkbox during its own toggled signal.
        self.render_pending = true;
        self.schedule_render();
    }

    fn schedule_render(&self) {
        let weak = self.weak.clone();
        gtk::glib::idle_add_local_once(move || {
            if let Some(shell) = weak.upgrade()
                && let Ok(mut shell) = shell.try_borrow_mut()
                && shell.render_pending
                && !shell.preedit.get()
                && shell.native_action == 0
            {
                shell.render();
            }
        });
    }

    fn mode(&mut self) {
        if self.preedit.get() || !self.can_edit() {
            return;
        }
        let (anchor, focus) = self.offsets();
        if let Some(draft) = &mut self.draft {
            let mode = if draft.mode() == EditorMode::Source {
                EditorMode::Rich
            } else {
                EditorMode::Source
            };
            if draft.set_mode(mode, anchor, focus).is_err() {
                self.tell(&tr("Mode change rejected; original draft retained."));
            } else {
                self.render();
            }
        }
    }

    fn try_edit_command(&mut self, operation: EditOperation) -> bool {
        if self.preedit.get() || self.native_action != 0 || !self.can_edit() {
            return false;
        }
        let (anchor, focus) = self.offsets();
        let buffer = self.text.buffer();
        let displayed = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        if self.draft.as_mut().is_some_and(|draft| {
            draft
                .edit_operation(&displayed, anchor, focus, operation, Instant::now())
                .is_ok()
        }) {
            self.render();
            true
        } else {
            false
        }
    }

    fn edit_command(&mut self, operation: EditOperation) {
        if !self.try_edit_command(operation) {
            self.tell(&tr("Edit rejected; original draft retained."));
        }
    }

    fn mark(&mut self, mark: Mark) {
        let enabled = self
            .draft
            .as_ref()
            .is_none_or(|draft| !draft.editor_snapshot().typing_marks.contains(&mark));
        self.edit_command(EditOperation::SetInlineMark { mark, enabled });
    }

    fn link_dialog(&mut self) {
        if self.link_pending || self.preedit.get() || self.native_action != 0 || !self.can_edit() {
            return;
        }
        let Some(draft) = &self.draft else {
            return;
        };
        if draft.mode() != EditorMode::Rich {
            self.tell(&tr("Use Rich mode to edit links."));
            return;
        }
        let (anchor, focus) = self.offsets();
        let snapshot = draft.editor_snapshot();
        let Some(ticket) =
            crate::editor::paste::Ticket::new(draft.session(), &snapshot, anchor, focus)
        else {
            return;
        };
        let selected = draft
            .copy_selection(anchor, focus)
            .ok()
            .map_or_else(String::new, |payload| payload.plain);
        let (selected, target) = crate::editor::links::link_at(&snapshot, anchor, focus)
            .unwrap_or_else(|| (selected, String::new()));
        let fields = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let label = gtk::Entry::new();
        label.set_placeholder_text(Some(&tr("Link label")));
        label.set_text(&selected);
        let address = gtk::Entry::new();
        address.set_placeholder_text(Some("https://"));
        address.set_text(&target);
        fields.append(&gtk::Label::new(Some(&tr("Link label"))));
        fields.append(&label);
        fields.append(&gtk::Label::new(Some(&tr("Destination"))));
        fields.append(&address);
        let dialog = adw::AlertDialog::builder()
            .heading(tr("Edit link"))
            .body(tr(
                "Only supported HTTP, HTTPS and mailto destinations are accepted.",
            ))
            .close_response("cancel")
            .default_response("cancel")
            .build();
        dialog.set_extra_child(Some(&fields));
        dialog.add_response("cancel", &tr("Cancel"));
        dialog.add_response("apply", &tr("Apply"));
        self.link_pending = true;
        let weak = self.weak.clone();
        dialog.choose(
            Some(&self.window),
            None::<&gtk::gio::Cancellable>,
            move |response| {
                if let Some(shell) = weak.upgrade() {
                    let mut shell = shell.borrow_mut();
                    shell.link_pending = false;
                    if response.as_str() != "apply" {
                        return;
                    }
                    let (anchor, focus) = shell.offsets();
                    let valid = shell.draft.as_ref().is_some_and(|draft| {
                        ticket.matches(draft.session(), &draft.editor_snapshot(), anchor, focus)
                    });
                    let label = label.text().to_string();
                    let target = address.text().to_string();
                    if valid
                        && shell.try_edit_command(EditOperation::SetLink {
                            label: label.clone(),
                            target: target.clone(),
                        })
                    {
                        return;
                    }
                    // Preserve user-entered fields for explicit copy if the
                    // target changed or the core rejected this semantic edit.
                    shell.rejected_input = Some(format!("{label}\n{target}"));
                    shell.tell(&tr(
                        "Link edit rejected; copy held input before continuing.",
                    ));
                }
            },
        );
    }

    fn open_link(&self) {
        if self.render_pending || self.preedit.get() || self.native_action != 0 {
            return;
        }
        let Some(draft) = &self.draft else {
            return;
        };
        let (anchor, focus) = self.offsets();
        let Some(target) = crate::editor::links::target_at(&draft.editor_snapshot(), anchor, focus)
        else {
            self.tell(&tr("Place the caret inside a link."));
            return;
        };
        if !crate::editor::links::external_allowed(&target) {
            self.tell(&tr("Unsupported link destination; nothing was opened."));
            return;
        }
        // Explicit toolbar activation only, no preview or network access.
        let weak = self.weak.clone();
        gtk::gio::AppInfo::launch_default_for_uri_async(
            &target,
            None::<&gtk::gio::AppLaunchContext>,
            None::<&gtk::gio::Cancellable>,
            move |result| {
                if result.is_err()
                    && let Some(shell) = weak.upgrade()
                {
                    shell.borrow().tell(&tr("Could not open external link."));
                }
            },
        );
    }

    fn history(&mut self, redo: bool) {
        if self.preedit.get() || !self.can_edit() {
            return;
        }
        if let Some(draft) = &mut self.draft {
            if draft.history(redo, Instant::now()).is_ok() {
                self.render();
            } else {
                self.tell(&tr("Edit rejected; original draft retained."));
            }
        }
    }

    fn paint_find(&self, forward: Option<bool>) {
        if self.preedit.get()
            || self.render_pending
            || self.native_action != 0
            || self.input_blocked
        {
            return;
        }
        let buffer = self.text.buffer();
        let table = buffer.tag_table();
        let tag = table.lookup("rs-find").unwrap_or_else(|| {
            let tag = gtk::TextTag::new(Some("rs-find"));
            tag.set_underline(gtk::pango::Underline::Double);
            table.add(&tag);
            tag
        });
        buffer.remove_tag(&tag, &buffer.start_iter(), &buffer.end_iter());
        self.find_count.set_text("");
        let Some(draft) = &self.draft else {
            return;
        };
        let query = self.find_entry.text();
        if query.is_empty() {
            return;
        }
        let Ok(matches) = draft.find(&query) else {
            return;
        };
        let snapshot = draft.editor_snapshot();
        let text = crate::editor::visible(&snapshot);
        let boundaries = text
            .char_indices()
            .map(|(byte, _)| byte)
            .chain(std::iter::once(text.len()))
            .collect::<Vec<_>>();
        let at = |byte| i32::try_from(boundaries.binary_search(&byte).ok()?).ok();
        let ranges = matches
            .iter()
            .filter_map(|found| Some((at(found.range.start)?, at(found.range.end)?)))
            .collect::<Vec<_>>();
        for (start, end) in self
            .anchors
            .native_ranges(&buffer, &ranges)
            .into_iter()
            .flatten()
        {
            buffer.apply_tag(
                &tag,
                &buffer.iter_at_offset(start),
                &buffer.iter_at_offset(end),
            );
        }
        self.find_count
            .set_text(&format!("{}: {}", tr("Matches"), matches.len()));
        if let Some(forward) = forward {
            let (anchor, focus) = self.offsets();
            let Some(selection) = crate::editor::selection(&snapshot, anchor, focus) else {
                return;
            };
            if let Some(found) =
                crate::editor::find::choose(&matches, selection.anchor, selection.focus, forward)
                && let (Some(start), Some(end)) = (at(found.range.start), at(found.range.end))
                && let Some((start, end)) = self.anchors.native_ranges(&buffer, &[(start, end)])[0]
            {
                buffer.select_range(&buffer.iter_at_offset(end), &buffer.iter_at_offset(start));
                self.text
                    .scroll_to_iter(&mut buffer.iter_at_offset(start), 0.1, false, 0.0, 0.0);
            }
        }
    }

    fn toggle_task(&mut self) {
        if self.preedit.get() || !self.can_edit() {
            return;
        }
        let (_, focus) = self.offsets();
        let node = self
            .draft
            .as_ref()
            .and_then(|draft| crate::editor::task_at(&draft.editor_snapshot(), focus));
        if let Some(node_id) = node {
            self.edit_command(EditOperation::ToggleTask { node_id });
        } else {
            self.tell(&tr("Place the caret inside a checklist item."));
        }
    }

    fn copy_selection(&self, markdown: bool) {
        if self.render_pending || self.native_action != 0 || self.preedit.get() {
            return;
        }
        let (anchor, focus) = self.offsets();
        if let Some(draft) = &self.draft
            && let Ok(payload) = draft.copy_selection(anchor, focus)
            && crate::editor::copy_payload(&self.text.clipboard(), payload, markdown).is_err()
        {
            self.tell(&tr("Clipboard unavailable; draft retained."));
        }
    }

    fn paste(&mut self, mode: crate::editor::paste::PasteMode) {
        if self.paste_pending || self.preedit.get() || self.native_action != 0 || !self.can_edit() {
            return;
        }
        let Some(draft) = &self.draft else {
            return;
        };
        let (anchor, focus) = self.offsets();
        let Some(ticket) = crate::editor::paste::Ticket::new(
            draft.session(),
            &draft.editor_snapshot(),
            anchor,
            focus,
        ) else {
            return;
        };
        let clipboard = self.text.clipboard();
        let weak = self.weak.clone();
        self.paste_pending = true;
        gtk::glib::MainContext::default().spawn_local(async move {
            let result = crate::editor::paste::read(clipboard, mode).await;
            if let Some(shell) = weak.upgrade() {
                let mut shell = shell.borrow_mut();
                shell.paste_pending = false;
                let (anchor, focus) = shell.offsets();
                let valid = !shell.preedit.get()
                    && shell.native_action == 0
                    && shell.can_edit()
                    && shell.draft.as_ref().is_some_and(|draft| {
                        ticket.matches(draft.session(), &draft.editor_snapshot(), anchor, focus)
                    });
                match result {
                    Ok((text, markdown)) if valid => {
                        let buffer = shell.text.buffer();
                        let displayed = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
                        let operation = if markdown {
                            EditOperation::PasteMarkdown { text: text.clone() }
                        } else {
                            EditOperation::InsertText { text: text.clone() }
                        };
                        if shell.draft.as_mut().is_some_and(|draft| {
                            draft
                                .edit_operation(
                                    &displayed,
                                    anchor,
                                    focus,
                                    operation,
                                    Instant::now(),
                                )
                                .is_ok()
                        }) {
                            shell.render();
                        } else {
                            shell.rejected_input = Some(text);
                            shell.tell(&tr("Paste rejected; copy held input or use Source mode."));
                        }
                    }
                    Ok((text, _)) => {
                        shell.rejected_input = Some(text);
                        shell.tell(&tr(
                            "Paste target changed; input retained for explicit copy.",
                        ));
                    }
                    Err(_) => shell.tell(&tr(
                        "Clipboard read failed or exceeded 8 MiB. Nothing was pasted.",
                    )),
                }
            }
        });
    }

    /// GTK user actions are grouped into one candidate edit (including
    /// selection replacement). Only the pure editor can commit it.
    fn reconcile_native(&mut self) {
        if self.rendering.get() || self.native_action != 0 {
            return;
        }
        let intent = std::mem::take(&mut self.native_intent);
        self.native_refused = false;
        let buffer = self.text.buffer();
        let candidate = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        let Some(draft) = &mut self.draft else {
            return;
        };
        let snapshot = draft.editor_snapshot();
        let visible = crate::editor::visible(&snapshot);
        if candidate.as_str() == visible {
            return;
        }
        let accepted = intent
            .verify(visible, &candidate)
            .is_some_and(|(range, inserted)| {
                let operation = if snapshot.mode == EditorMode::Source {
                    EditOperation::ReplaceSource {
                        range,
                        text: inserted,
                    }
                } else if inserted.is_empty() {
                    EditOperation::DeleteSelection
                } else if inserted == "\n" && range.start == range.end {
                    EditOperation::SplitBlock
                } else {
                    EditOperation::InsertText { text: inserted }
                };
                crate::editor::byte_char(visible, range.start)
                    .zip(crate::editor::byte_char(visible, range.end))
                    .is_some_and(|(start, end)| {
                        draft
                            .edit_operation(visible, start, end, operation, Instant::now())
                            .is_ok()
                    })
            });
        if !accepted {
            self.rejected_input = Some(candidate.to_string());
            self.tell(&tr(
                "Edit rejected; canonical draft retained. Copy rejected input before continuing.",
            ));
        } else if snapshot.mode == EditorMode::Source && draft.body() == candidate.as_str() {
            // The native Source buffer already reflects the accepted exact
            // edit. No reset or caret repositioning.
            if !self.find_entry.text().is_empty() {
                self.paint_find(None);
            }
            return;
        }
        self.render_pending = true;
        // Schedule outside the GTK signal stack; do not wait for the
        // bridge's 25 ms polling interval after each accepted commit.
        self.schedule_render();
    }

    fn request_recovery_list(&mut self, present: bool) {
        if self.can(Capability::ListRecoveryDrafts) {
            self.submit(
                RequestScope::App,
                Command::ListRecoveryDrafts,
                Pending::RecoveryList(present),
            );
        }
    }

    fn read_recovery(&mut self, index: usize) {
        let Some(summary) = self.recovery_entries.get(index).cloned() else {
            return;
        };
        if !self.can(Capability::GetRecoveryDraft) {
            return;
        }
        self.selected_recovery = None;
        self.recovery_view.display(None);
        self.latest_recovery_read = self.submit(
            RequestScope::App,
            Command::GetRecoveryDraft {
                key: summary.key,
                expected: summary.version.clone(),
            },
            Pending::RecoveryRead(Box::new(summary)),
        );
    }

    fn can_discard_snapshot(&self, summary: &RecoverySummary) -> bool {
        self.can(Capability::DiscardRecoveryDraft)
            && self
                .draft
                .as_ref()
                .is_none_or(|draft| draft.session() != summary.key.session_id)
    }

    fn confirm_discard_snapshot(&self) {
        let Some(draft) = &self.selected_recovery else {
            return;
        };
        if !self.can_discard_snapshot(&draft.summary) {
            self.recovery_view.tell(&tr(
                "Close the active editing session before discarding its recovery stream.",
            ));
            return;
        }
        let summary = draft.summary.clone();
        let weak = self.weak.clone();
        confirm(
            &self.recovery_view.window,
            "Discard recovery snapshot?",
            "Only this exact recovery stream and generation will be removed. This cannot be undone.",
            "Discard",
            move || {
                if let Some(shell) = weak.upgrade() {
                    let mut shell = shell.borrow_mut();
                    if shell.can_discard_snapshot(&summary) {
                        shell.submit(
                            RequestScope::App,
                            Command::DiscardRecoveryDraft {
                                key: summary.key,
                                expected: summary.version,
                                expected_generation: summary.generation,
                            },
                            Pending::RecoveryDiscard,
                        );
                    }
                }
            },
        );
    }

    fn choose_export(&self, source: ExportDraftSource, recovery: bool) {
        if !self.can(Capability::InspectExportDestination) || !self.can(Capability::ExportDraft) {
            return;
        }
        let weak = self.weak.clone();
        let parent: gtk::Window = if recovery {
            self.recovery_view.window.clone()
        } else {
            self.window.clone().upcast()
        };
        gtk::FileDialog::builder()
            .title(tr("Export Markdown draft"))
            .initial_name("draft.md")
            .build()
            .save(
                Some(&parent),
                None::<&gtk::gio::Cancellable>,
                move |result| {
                    if let (Some(shell), Ok(file)) = (weak.upgrade(), result) {
                        let mut shell = shell.borrow_mut();
                        if !shell.can(Capability::ExportDraft) {
                            return;
                        }
                        if let Some(path) = file.path() {
                            shell.submit(
                                RequestScope::App,
                                Command::InspectExportDestination { path: path.clone() },
                                Pending::InspectExport {
                                    source: Box::new(source),
                                    path,
                                },
                            );
                        } else {
                            shell.tell(&tr("This location has no supported native path."));
                        }
                    }
                },
            );
    }

    fn export_checked(
        &mut self,
        source: ExportDraftSource,
        path: PathBuf,
        observed: ExportDestination,
    ) {
        if !self.can(Capability::ExportDraft) {
            return;
        }
        if !observed.exists {
            self.submit(
                RequestScope::App,
                Command::ExportDraft {
                    source,
                    destination: path,
                    overwrite: ExportPolicy::NoReplace,
                },
                Pending::Export,
            );
        } else if let Some(token) = observed.overwrite_token {
            let weak = self.weak.clone();
            let parent: gtk::Window = if self.recovery_view.window.is_visible() {
                self.recovery_view.window.clone()
            } else {
                self.window.clone().upcast()
            };
            confirm(
                &parent,
                "Replace existing file?",
                "Core will recheck the exact destination before replacing it. A changed destination requires a new confirmation.",
                "Replace",
                move || {
                    if let Some(shell) = weak.upgrade() {
                        let mut shell = shell.borrow_mut();
                        if shell.can(Capability::ExportDraft) {
                            shell.submit(
                                RequestScope::App,
                                Command::ExportDraft {
                                    source,
                                    destination: path,
                                    overwrite: ExportPolicy::ConfirmedOverwrite(token),
                                },
                                Pending::Export,
                            );
                        }
                    }
                },
            );
        } else {
            self.tell(&tr("Destination could not be safely confirmed."));
        }
    }

    fn update_recovery_controls(&self) {
        let selected = self.selected_recovery.as_ref();
        self.recovery_view.copy.set_sensitive(selected.is_some());
        self.recovery_view.export.set_sensitive(
            selected.is_some()
                && self.can(Capability::ExportDraft)
                && self.can(Capability::InspectExportDestination),
        );
        self.recovery_view
            .discard
            .set_sensitive(selected.is_some_and(|draft| self.can_discard_snapshot(&draft.summary)));
        self.recovery_view.save_new.set_sensitive(
            selected.is_some() && self.writable() && self.can(Capability::CreateNote),
        );
        self.recovery_view.open_draft.set_sensitive(
            self.writable()
                && self.can(Capability::GetNote)
                && selected.is_some_and(|draft| {
                    draft.summary.origin_status == RecoveryOriginStatus::Matching
                        && self
                            .library
                            .as_ref()
                            .is_some_and(|library| library.id == draft.summary.key.library_id)
                }),
        );
    }

    fn complete(&mut self, completion: Completion) {
        if self
            .draft
            .as_mut()
            .is_some_and(|draft| draft.complete(&completion))
        {
            if matches!(completion.outcome, Ok(Reply::BodySaved(_))) {
                self.refresh_list = true;
            }
            return;
        }
        let Some((scope, kind)) = self.pending.remove(&completion.id) else {
            return;
        };
        if self.latest_list == Some(completion.id) {
            self.latest_list = None;
        }
        if self.browser.catalog_pending == Some(completion.id) {
            self.browser.catalog_pending = None;
        }
        if self.transition_id == Some(completion.id) {
            self.transition_id = None;
        }
        if scope != completion.request_scope
            || matches!(scope, RequestScope::Library(_)) && Some(scope) != self.scope()
        {
            return;
        }
        if matches!(&kind, Pending::RecoveryRead(_))
            && self.latest_recovery_read != Some(completion.id)
        {
            return;
        }
        if let Pending::List(ticket) = &kind
            && !self.browser.state.accepts(ticket)
        {
            return;
        }
        let reply = match completion.outcome {
            Ok(reply) => reply,
            Err(error) => {
                if matches!(kind, Pending::OpenDefault(OpenMode::Existing))
                    && error.code == ErrorCode::NotFound
                    && error.effect == Effect::NoChange
                {
                    self.queue(Action::DefaultLibrary(OpenMode::CreateEmpty));
                    return;
                }
                if matches!(kind, Pending::Shutdown) {
                    self.closing = false;
                    self.failed = true;
                }
                let message = format!("{}: {:?}", tr("Core operation failed"), error.code);
                self.tell(&message);
                if matches!(kind, Pending::List(_)) {
                    self.browser.empty.set_visible(true);
                    self.browser
                        .empty
                        .set_text(&if error.code == ErrorCode::IndexUnavailable {
                            tr("Search is unavailable. Rebuild the search index from the app menu.")
                                .to_string()
                        } else {
                            message.clone()
                        });
                }
                if matches!(scope, RequestScope::Library(_))
                    && (error.effect != Effect::NoChange
                        || error.code == ErrorCode::RecoveryRequired)
                {
                    if let Some(library) = &mut self.library {
                        library.access = LibraryAccess::RecoveryRequired;
                    }
                    self.browser.refresh_catalog = true;
                    self.refresh_list = true;
                }
                if self.recovery_view.window.is_visible() {
                    self.recovery_view.tell(&message);
                }
                if matches!(kind, Pending::RefreshCurrent(_)) {
                    self.fail();
                    self.tell(&tr("The folder changed. Your draft is retained; reopen the library before editing."));
                }
                return;
            }
        };
        match (kind, reply) {
            (Pending::Capabilities, Reply::Capabilities(capabilities)) => {
                self.capabilities = capabilities;
                if self.can(Capability::GetSettings) {
                    self.submit(RequestScope::App, Command::GetSettings, Pending::Settings);
                }
                if self.can(Capability::ListRecoveryDrafts) {
                    self.request_recovery_list(true);
                }
            }
            (Pending::Settings, Reply::Settings(settings)) => {
                crate::i18n::set_locale(settings.locale);
                self.settings = settings.clone();
                adw::StyleManager::default().set_color_scheme(match settings.theme {
                    Theme::System => adw::ColorScheme::Default,
                    Theme::Light => adw::ColorScheme::ForceLight,
                    Theme::Dark => adw::ColorScheme::ForceDark,
                });
                if let Some(path) = settings.active_library_path {
                    self.queue(Action::Open(path, OpenMode::Existing));
                } else {
                    self.queue(Action::DefaultLibrary(OpenMode::Existing));
                }
            }
            (Pending::Open | Pending::OpenDefault(_), Reply::LibraryOpened(info, catalog)) => {
                self.library = Some(info);
                self.draft = None;
                self.browser.note = None;
                self.browser.trash = None;
                self.browser.catalog_pending = None;
                let _ = self.browser.state.select(Collection::All);
                self.browser.search.set_text("");
                self.accept_catalog(catalog);
                self.latest_list = None;
                self.show_rows(Vec::new());
                self.render();
                self.refresh_list = true;
                self.tell(&tr("Library opened."));
                self.request_recovery_list(false);
            }
            (Pending::Note(id, location), Reply::Note(note)) if note.note.id == id => {
                if location == NoteLocationKind::Trash && note.note.location == NoteLocation::Trash
                {
                    self.draft = None;
                    self.browser.note = None;
                    self.browser.trash = Some(note);
                    self.browser.page = Page::Editor;
                    self.render();
                    self.tell(&tr(
                        "Recently Deleted is read-only. Restore the note to edit it.",
                    ));
                } else if location == NoteLocationKind::Active {
                    self.install(note);
                }
            }
            (Pending::Create, Reply::NoteChanged(receipt)) => {
                if let Some(folder) = receipt.value.note.folder_id
                    && (self.browser.state.collection == Collection::Trash
                        || matches!(self.browser.state.collection, Collection::Folder(current) if current != folder))
                {
                    self.select_collection(Collection::Folder(folder));
                }
                self.install(receipt.value);
                self.refresh_list = true;
            }
            (Pending::List(ticket), Reply::Notes(notes)) => {
                if self.listing_current(&ticket, notes.generation) {
                    let created_sort = self.browser.state.sort.field == SortField::CreatedAt;
                    let rows = notes
                        .rows
                        .into_iter()
                        .map(|note| {
                            let created_at = note.created_at;
                            let mut row = NoteRow::from(note);
                            if created_sort {
                                row.use_created_date(created_at);
                            }
                            row
                        })
                        .collect();
                    self.show_rows(rows);
                }
            }
            (
                Pending::List(ticket),
                Reply::Trash {
                    generation,
                    entries,
                },
            ) => {
                if self.listing_current(&ticket, generation) {
                    self.show_rows(entries.into_iter().map(NoteRow::from).collect());
                    // Trash summary issues are discovered during this read.
                    self.browser.refresh_catalog = true;
                }
            }
            (Pending::List(ticket), Reply::SearchResults(results)) => {
                if self
                    .browser
                    .state
                    .accepts_search(&ticket, results.generation)
                    && self.listing_current(&ticket, results.catalog_generation)
                {
                    self.show_rows(results.hits.into_iter().map(NoteRow::from).collect());
                    if !results.issues.is_empty() {
                        self.show_search_warning();
                    }
                }
            }
            (Pending::Catalog, Reply::Catalog(catalog)) => self.accept_catalog(catalog),
            (Pending::NoteMutation(id), Reply::NoteChanged(receipt))
                if receipt.value.note.id == id =>
            {
                let warned = !receipt.warnings.is_empty();
                self.apply_note_mutation(receipt.value);
                if warned {
                    self.tell(&tr("Note saved. Some derived data needs attention."));
                }
            }
            (Pending::RefreshCurrent(id), Reply::Note(note)) if note.note.id == id => {
                self.apply_note_mutation(note)
            }
            (Pending::Folder, Reply::FolderChanged(receipt)) => {
                self.browser.refresh_catalog = true;
                self.refresh_list = true;
                self.tell(&tr("Folder updated."));
                if !receipt.warnings.is_empty() {
                    self.tell(&tr("Folder saved. Some derived data needs attention."));
                }
                if let Some(id) = self.draft.as_ref().map(Draft::note)
                    && let Some(scope) = self.scope()
                {
                    self.transition_id = self.submit(
                        scope,
                        Command::GetNote {
                            id,
                            location: NoteLocationKind::Active,
                        },
                        Pending::RefreshCurrent(id),
                    );
                    if self.transition_id.is_none() {
                        self.fail();
                        self.tell(&tr("The folder changed. Your draft is retained; reopen the library before editing."));
                    }
                }
            }
            (Pending::Plan, Reply::DestructivePlan(plan)) => self.confirm_plan(plan),
            (Pending::Operation, Reply::Operation(receipt)) => self.operation_completed(receipt),
            (Pending::Restore, Reply::Restored(receipt)) => {
                let fallback = receipt.value.used_fallback;
                self.select_collection(Collection::Folder(receipt.value.actual_folder));
                self.install(receipt.value.note);
                self.browser.refresh_catalog = true;
                self.refresh_list = true;
                self.tell(&tr(if fallback {
                    "Note restored to Notes because the original folder is unavailable."
                } else {
                    "Note restored."
                }));
            }
            (Pending::Import, Reply::Imported(receipt)) => {
                let imported = receipt
                    .value
                    .items
                    .iter()
                    .filter(|item| item.outcome.is_ok())
                    .count();
                let failed = receipt.value.items.len() - imported;
                self.browser.refresh_catalog = true;
                self.refresh_list = true;
                if receipt.value.state == OperationState::RecoveryRequired
                    && let Some(library) = &mut self.library
                {
                    library.access = LibraryAccess::RecoveryRequired;
                }
                self.tell(&format!(
                    "{}: {imported}. {}: {failed}.",
                    tr("Imported notes"),
                    tr("Files requiring attention")
                ));
                if !receipt.warnings.is_empty() {
                    self.show_search_warning();
                }
            }
            (Pending::Index, Reply::IndexRebuilt { status, issues, .. }) => {
                if let Some(library) = &mut self.library {
                    library.index_status = status;
                }
                self.refresh_list = true;
                self.browser.refresh_catalog = true;
                self.tell(&tr(if issues.is_empty() {
                    "Search index rebuilt."
                } else {
                    "Search index rebuilt with warnings. Some notes need attention."
                }));
            }
            (Pending::Preferences, Reply::Settings(settings)) => {
                self.settings = settings;
                adw::StyleManager::default().set_color_scheme(match self.settings.theme {
                    Theme::System => adw::ColorScheme::Default,
                    Theme::Light => adw::ColorScheme::ForceLight,
                    Theme::Dark => adw::ColorScheme::ForceDark,
                });
                self.tell(&tr(
                    "Preferences saved. Language changes take effect after restarting the app.",
                ));
            }
            (Pending::RecoveryList(present), Reply::RecoverySummaries { entries, issues }) => {
                self.latest_recovery_read = None;
                self.selected_recovery = None;
                self.recovery_view.show_entries(&entries, issues.len());
                self.recovery_entries = entries;
                if present && (!self.recovery_entries.is_empty() || !issues.is_empty()) {
                    self.recovery_view.window.present();
                }
            }
            (Pending::RecoveryRead(expected), Reply::RecoveryDraft(draft))
                if draft.summary.key == expected.key
                    && draft.summary.version == expected.version
                    && draft.summary.generation == expected.generation
                    && Revision::of_bytes(draft.body.as_bytes()) == draft.body_sha256 =>
            {
                self.recovery_view.display(Some(&draft));
                self.selected_recovery = Some(draft);
            }
            (Pending::RecoverNote(recovered), Reply::Note(note)) => {
                let Some(library) = &self.library else {
                    return;
                };
                let observed = note.clone();
                let result = Draft::open(library.id, library.epoch, note).and_then(|mut draft| {
                    draft.recover(&recovered, Instant::now())?;
                    Ok(draft)
                });
                match result {
                    Ok(draft) => { self.browser.note = Some(observed); self.browser.trash = None; self.browser.page = Page::Editor; self.draft = Some(draft); self.render(); self.tell(&tr("Recovered draft opened. Save explicitly to update the note; original snapshot retained.")); }
                    Err(_) => self.tell(&tr("Authoritative note changed or origin is unresolved. Copy, export or save as new instead.")),
                }
            }
            (Pending::RecoveryDiscard, Reply::RecoveryDiscarded) => {
                self.selected_recovery = None;
                self.recovery_view.display(None);
                self.request_recovery_list(false);
            }
            (Pending::InspectExport { source, path }, Reply::ExportDestination(observed)) => {
                self.export_checked(*source, path, observed)
            }
            (Pending::Export, Reply::Exported(_)) => {
                self.tell(&tr("Draft exported."));
                self.recovery_view.tell(&tr("Draft exported."));
            }
            (Pending::Shutdown, Reply::Stopped) => self.closing = true,
            _ => self.tell(&tr("Unexpected core reply; retained local state.")),
        }
    }

    fn on_notice(&mut self, notice: Notice) -> bool {
        match notice {
            Notice::Ready => {
                self.submit(
                    RequestScope::App,
                    Command::GetCapabilities,
                    Pending::Capabilities,
                );
            }
            Notice::Message(message) => match *message {
                CoreMessage::Completed(completion) => {
                    let stopped = matches!(&completion.outcome, Ok(Reply::Stopped))
                        && self
                            .pending
                            .get(&completion.id)
                            .is_some_and(|(_, kind)| matches!(kind, Pending::Shutdown));
                    self.complete(completion);
                    if stopped {
                        return false;
                    }
                }
                CoreMessage::Event(event) => {
                    if matches!(event.kind, notes_core::api::EventKind::WorkerFailed(_)) {
                        self.fail();
                    } else if event.epoch.is_some()
                        && event.epoch == self.library.as_ref().map(|library| library.epoch)
                    {
                        match event.kind {
                            notes_core::api::EventKind::CatalogChanged { generation, .. } => {
                                if let Some(library) = &mut self.library {
                                    library.catalog_generation = generation;
                                }
                                self.refresh_list = true;
                                self.browser.refresh_catalog = true;
                            }
                            notes_core::api::EventKind::IndexChanged(status) => {
                                if let Some(library) = &mut self.library {
                                    library.index_status = status;
                                }
                            }
                            notes_core::api::EventKind::RecoveryRequired { .. } => {
                                if let Some(library) = &mut self.library {
                                    library.access = LibraryAccess::RecoveryRequired;
                                }
                                self.tell(&tr("Storage recovery required; do not retry blindly."));
                            }
                            _ => {}
                        }
                    }
                }
            },
            Notice::Failed(code) => {
                self.fail();
                self.tell(&format!(
                    "{}: {code:?}",
                    tr("Core unavailable; your draft is retained.")
                ));
            }
            Notice::Closed => {
                if !self.closing {
                    self.fail();
                }
            }
        }
        true
    }

    fn fail(&mut self) {
        self.failed = true;
        self.closing = false;
        self.transition = None;
        self.transition_id = None;
        self.pending.clear();
        if let Some(draft) = &mut self.draft {
            draft.worker_failed();
        }
    }

    fn can_edit(&self) -> bool {
        !self.input_blocked
            && !self.render_pending
            && self.rejected_input.is_none()
            && self.transition.is_none()
            && self.transition_id.is_none()
            && !self.browser.dialog_pending
            && self.writable()
            && self.can(Capability::SaveBody)
            && self.draft.is_some()
    }

    fn update_controls(&self) {
        let idle = self.transition.is_none()
            && self.transition_id.is_none()
            && !self.browser.dialog_pending
            && !self.paste_pending
            && !self.link_pending;
        let editable = self.can_edit();
        // Do not change editability during active IME preedit.
        if !self.preedit.get() && self.text.is_editable() != editable {
            self.text.set_editable(editable);
        }
        self.open
            .set_sensitive(idle && self.can(Capability::OpenLibrary));
        self.create_library
            .set_sensitive(idle && self.can(Capability::OpenLibrary));
        self.new_note
            .set_sensitive(idle && self.writable() && self.can(Capability::CreateNote));
        self.save_now
            .set_sensitive(self.draft.is_some() && self.can(Capability::SaveBody));
        self.recover.set_sensitive(
            self.can(Capability::ListRecoveryDrafts) || self.selected_recovery.is_some(),
        );
        self.copy.set_sensitive(self.draft.is_some());
        self.discard_ram.set_sensitive(
            idle && !self.preedit.get()
                && self
                    .draft
                    .as_ref()
                    .is_some_and(|draft| !draft.has_flights()),
        );
        self.export.set_sensitive(
            self.draft.is_some()
                && self.can(Capability::ExportDraft)
                && self.can(Capability::InspectExportDestination),
        );
        self.update_recovery_controls();
        self.update_management_controls();
        let rich = self
            .draft
            .as_ref()
            .is_some_and(|draft| draft.mode() == EditorMode::Rich);
        self.mode_button
            .set_label(&tr(if rich { "Source mode" } else { "Rich mode" }));
        self.mode_button
            .set_sensitive(editable && !self.preedit.get());
        self.editor_actions
            .set_sensitive(editable && !self.preedit.get());
        self.format_actions
            .set_sensitive(editable && rich && !self.preedit.get());
        let save = match self.draft.as_ref().map(Draft::save_status) {
            None if self.browser.trash.is_some() => tr("Recently Deleted — read-only"),
            None => tr("No note selected"),
            Some(SaveStatus::Clean) => tr("Saved"),
            Some(SaveStatus::Dirty) => tr("Unsaved"),
            Some(SaveStatus::Recovered) => tr("Recovered draft — explicit Save required"),
            Some(SaveStatus::Saving) => tr("Saving…"),
            Some(SaveStatus::Error(_)) => tr("Save error — retry or copy draft"),
            Some(SaveStatus::Conflict) => tr("Conflict — draft retained"),
            Some(SaveStatus::Uncertain) => tr("Outcome uncertain — reconcile before retry"),
            Some(SaveStatus::WorkerFailed) => tr("Worker failed — copy draft"),
        };
        self.status.set_text(&save);
        let recovery = match self.draft.as_ref().map(Draft::recovery_status) {
            None | Some(RecoveryStatus::NotNeeded) => tr(""),
            Some(RecoveryStatus::Pending) => tr("Recovery pending"),
            Some(RecoveryStatus::Saving) => tr("Saving recovery snapshot…"),
            Some(RecoveryStatus::Available) => tr("Recovery available for latest committed draft"),
            Some(RecoveryStatus::Failed(_)) => tr("Recovery failed — draft retained in memory"),
        };
        let degraded = self.draft.as_ref().is_some_and(Draft::index_warning)
            || self
                .library
                .as_ref()
                .is_some_and(|library| library.index_status != IndexStatus::Ready);
        self.recovery_status.set_text(&if degraded {
            format!("{}  {}", recovery, tr("Search index degraded"))
        } else {
            recovery.to_string()
        });
    }

    fn tick(&mut self) -> bool {
        if self.exit_without_core {
            return false;
        }
        if self.render_pending && !self.preedit.get() && self.native_action == 0 {
            self.render();
        }
        for notice in self.bridge.poll() {
            if !self.on_notice(notice) {
                return false;
            }
        }
        let force = self.force_save || self.transition.is_some();
        if !self.failed && !self.closing {
            if let Some(draft) = &mut self.draft {
                let bridge = &mut self.bridge;
                draft.tick(Instant::now(), force, |scope, command| {
                    bridge.submit(scope, command)
                });
            }
            self.advance();
            if self.transition.is_none()
                && self.draft.as_ref().is_none_or(|draft| {
                    draft.ready_to_leave()
                        || matches!(
                            draft.save_status(),
                            SaveStatus::Error(_)
                                | SaveStatus::Conflict
                                | SaveStatus::Uncertain
                                | SaveStatus::Recovered
                        )
                })
            {
                self.force_save = false;
            }
            self.refresh_collections();
        }
        self.update_controls();
        self.apply_layout();
        true
    }
}

fn confirm(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    accept: &str,
    callback: impl FnOnce() + 'static,
) {
    let dialog = adw::AlertDialog::builder()
        .heading(tr(heading))
        .body(tr(body))
        .close_response("cancel")
        .default_response("cancel")
        .build();
    dialog.add_response("cancel", &tr("Cancel"));
    dialog.add_response("confirm", &tr(accept));
    dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
    dialog.choose(
        Some(parent),
        None::<&gtk::gio::Cancellable>,
        move |response| {
            if response.as_str() == "confirm" {
                callback();
            }
        },
    );
}

fn choose(shell: &Rc<RefCell<Shell>>, mode: OpenMode) {
    let window = shell.borrow().window.clone();
    let weak = Rc::downgrade(shell);
    gtk::FileDialog::builder()
        .title(tr("Choose a library directory"))
        .build()
        .select_folder(
            Some(&window),
            None::<&gtk::gio::Cancellable>,
            move |result| {
                if let (Some(shell), Ok(file)) = (weak.upgrade(), result) {
                    let mut shell = shell.borrow_mut();
                    if let Some(path) = file.path() {
                        shell.queue(Action::Open(path, mode));
                    } else {
                        shell.tell(&tr("This location has no supported native path."));
                    }
                }
            },
        );
}

fn wire_input(shell: &Rc<RefCell<Shell>>) {
    let buffer = shell.borrow().text.buffer();
    let weak = Rc::downgrade(shell);
    let rendering = shell.borrow().rendering.clone();
    buffer.connect_begin_user_action(move |_| {
        if !rendering.get()
            && let Some(shell) = weak.upgrade()
            && let Ok(mut shell) = shell.try_borrow_mut()
        {
            if shell.native_action == 0 {
                shell.native_refused = false;
                shell.native_intent = Default::default();
            }
            shell.native_action = shell.native_action.saturating_add(1);
        }
    });
    let weak = Rc::downgrade(shell);
    let rendering = shell.borrow().rendering.clone();
    buffer.connect_end_user_action(move |_| {
        if !rendering.get()
            && let Some(shell) = weak.upgrade()
            && let Ok(mut shell) = shell.try_borrow_mut()
        {
            shell.native_action = shell.native_action.saturating_sub(1);
            shell.reconcile_native();
        }
    });
    let weak = Rc::downgrade(shell);
    let rendering = shell.borrow().rendering.clone();
    buffer.connect_changed(move |_| {
        if !rendering.get()
            && let Some(shell) = weak.upgrade()
            && let Ok(mut shell) = shell.try_borrow_mut()
        {
            shell.reconcile_native();
        }
    });
    let weak = Rc::downgrade(shell);
    let rendering = shell.borrow().rendering.clone();
    buffer.connect_insert_text(move |buffer, iter, text| {
        if rendering.get() {
            return;
        }
        let accepted = weak.upgrade().is_some_and(|shell| {
            let Ok(mut shell) = shell.try_borrow_mut() else {
                return false;
            };
            if shell.can_edit() && !shell.native_refused {
                if let Some(offset) = shell.anchors.logical(buffer, iter.offset()) {
                    shell.native_intent.insert(offset, text);
                    true
                } else {
                    false
                }
            } else {
                if shell.render_pending || shell.rejected_input.is_some() || shell.native_refused {
                    shell
                        .rejected_input
                        .get_or_insert_with(String::new)
                        .push_str(text);
                    shell.tell(&tr("Input held; copy rejected input before continuing."));
                }
                false
            }
        });
        if !accepted {
            buffer.stop_signal_emission_by_name("insert-text");
        }
    });
    let weak = Rc::downgrade(shell);
    let rendering = shell.borrow().rendering.clone();
    buffer.connect_delete_range(move |buffer, start, end| {
        if rendering.get() {
            return;
        }
        let accepted = weak.upgrade().is_some_and(|shell| {
            let Ok(mut shell) = shell.try_borrow_mut() else {
                return false;
            };
            if !shell.can_edit() || shell.native_refused {
                return false;
            }
            if let Some((start, end)) = shell.anchors.deletion(buffer, start.offset(), end.offset())
            {
                shell.native_intent.delete(start, end);
                true
            } else {
                shell.native_refused = true;
                shell.native_intent.reject();
                shell.tell(&tr(
                    "Select task text without its checkbox, or edit in Source mode.",
                ));
                false
            }
        });
        if !accepted {
            buffer.stop_signal_emission_by_name("delete-range");
        }
    });
    let preedit = shell.borrow().preedit.clone();
    shell
        .borrow()
        .text
        .connect_preedit_changed(move |_, value| preedit.set(!value.is_empty()));
}

pub(crate) fn present(app: &adw::Application, bridge: Bridge, settings: AppSettings) {
    present_shell(app, bridge, settings);
}

fn present_shell(
    app: &adw::Application,
    bridge: Bridge,
    settings: AppSettings,
) -> Rc<RefCell<Shell>> {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("RS Notes")
        .default_width(1180)
        .default_height(660)
        .build();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
    root.set_margin_top(8);
    root.set_margin_bottom(8);
    root.set_margin_start(8);
    root.set_margin_end(8);
    let open = button("Open library");
    let create_library = button("Create library");
    let new_note = button("New note");
    new_note.add_css_class("suggested-action");
    let save_now = button("Save / retry");
    let recover = button("Recovery");
    let copy = button("Copy draft");
    let export = button("Export draft…");
    let discard_ram = button("Discard unsaved changes…");
    let quit = button("Quit");
    let editor_page = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Single);
    let browser = Browser::new(&list, &editor_page);
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&gtk::Label::new(Some("RS Notes"))));
    header.pack_start(&browser.back);
    header.pack_start(&browser.sidebar_toggle);
    header.pack_start(&new_note);
    let menu = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text(tr("Main menu"))
        .build();
    let popover = gtk::Popover::new();
    let menu_content = gtk::Box::new(gtk::Orientation::Vertical, 4);
    for item in [
        &open,
        &create_library,
        &browser.import,
        &save_now,
        &recover,
        &copy,
        &export,
        &browser.save_copy,
        &discard_ram,
        &browser.rebuild,
        &browser.preferences,
        &quit,
    ] {
        menu_content.append(item);
        let popover = popover.clone();
        item.connect_clicked(move |_| popover.popdown());
    }
    popover.set_child(Some(&menu_content));
    menu.set_popover(Some(&popover));
    header.pack_end(&menu);
    root.append(&header);
    let note_actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    for item in [
        &browser.pin,
        &browser.move_note,
        &browser.delete_note,
        &browser.restore,
        &browser.purge,
        &browser.focus,
    ] {
        note_actions.append(item);
    }
    let note_actions_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&note_actions)
        .build();
    editor_page.append(&note_actions_scroll);
    let editor_actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let mode_button = button("Rich mode");
    editor_actions.append(&mode_button);
    let undo = button("Undo");
    let redo = button("Redo");
    let bold = button("Bold");
    let strike = button("Strike");
    let code = button("Code");
    let clear_bold = button("Remove bold");
    let clear_italic = button("Remove italic");
    let clear_strike = button("Remove strike");
    let clear_code = button("Remove code");
    let italic = button("Italic");
    let heading = button("Heading");
    let checklist = button("Checklist");
    let paragraph = button("Paragraph");
    let h2 = button("H2");
    let h3 = button("H3");
    let quote = button("Quote");
    let ordered = button("Numbered list");
    let unordered = button("Bullet list");
    let indent = button("Indent");
    let outdent = button("Outdent");
    let rule = button("Rule");
    let link = button("Edit link");
    let unlink = button("Remove link");
    let open_link = button("Open link");
    let copy_markdown = button("Copy Markdown");
    let toggle_task = button("Toggle task");
    let paste_md = button("Paste Markdown");
    let paste_plain = button("Paste plain text");
    for action in [
        &undo,
        &redo,
        &bold,
        &italic,
        &heading,
        &checklist,
        &toggle_task,
        &copy_markdown,
        &paste_md,
        &paste_plain,
    ] {
        editor_actions.append(action);
    }
    let format_actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    for action in [
        &strike,
        &code,
        &clear_bold,
        &clear_italic,
        &clear_strike,
        &clear_code,
        &paragraph,
        &h2,
        &h3,
        &quote,
        &ordered,
        &unordered,
        &indent,
        &outdent,
        &rule,
        &link,
        &unlink,
        &open_link,
    ] {
        format_actions.append(action);
    }
    // Avoid forcing a huge minimum window width as the PoC grows.
    let editor_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&editor_actions)
        .build();
    let format_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&format_actions)
        .build();
    editor_page.append(&editor_scroll);
    editor_page.append(&format_scroll);
    let find_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let find_entry = gtk::SearchEntry::new();
    find_entry.set_placeholder_text(Some(&tr("Find in note")));
    find_entry.set_hexpand(true);
    let find_count = gtk::Label::new(None);
    let find_next = gtk::Button::from_icon_name("go-down-symbolic");
    find_next.set_tooltip_text(Some(&tr("Next match")));
    let find_prev = gtk::Button::from_icon_name("go-up-symbolic");
    find_prev.set_tooltip_text(Some(&tr("Previous match")));
    find_row.append(&find_entry);
    find_row.append(&find_count);
    find_row.append(&find_prev);
    find_row.append(&find_next);
    editor_page.append(&find_row);
    let copy_rejected = browser.copy_rejected.clone();
    editor_page.append(&copy_rejected);
    let message = gtk::Label::new(Some(&tr("Starting core…")));
    message.set_xalign(0.0);
    message.set_wrap(true);
    root.append(&message);
    let text = gtk::TextView::new();
    text.set_monospace(true);
    text.set_left_margin(22);
    text.set_right_margin(22);
    text.set_top_margin(18);
    text.set_bottom_margin(24);
    text.set_wrap_mode(gtk::WrapMode::WordChar);
    text.set_editable(false);
    text.buffer().set_enable_undo(false);
    let editor_scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .child(&text)
        .build();
    editor_page.append(&editor_scroll);
    browser.append_to(&root);
    let status = gtk::Label::new(Some(&tr("No note selected")));
    status.set_xalign(0.0);
    let recovery_status = gtk::Label::new(None);
    recovery_status.set_xalign(0.0);
    editor_page.append(&status);
    editor_page.append(&recovery_status);
    window.set_content(Some(&root));
    let recovery_view = RecoveryView::new(&window);
    let shell = Rc::new_cyclic(|weak| {
        RefCell::new(Shell {
            weak: weak.clone(),
            window: window.clone(),
            list: list.clone(),
            text: text.clone(),
            status,
            recovery_status,
            message,
            new_note: new_note.clone(),
            save_now: save_now.clone(),
            open: open.clone(),
            create_library: create_library.clone(),
            recover: recover.clone(),
            copy: copy.clone(),
            export: export.clone(),
            discard_ram: discard_ram.clone(),
            recovery_view,
            recovery_entries: Vec::new(),
            selected_recovery: None,
            latest_recovery_read: None,
            bridge,
            capabilities: CapabilitySet::default(),
            library: None,
            rows: Vec::new(),
            browser,
            settings,
            backpressure: false,
            draft: None,
            pending: HashMap::new(),
            transition: None,
            transition_id: None,
            latest_list: None,
            refresh_list: false,
            force_save: false,
            failed: false,
            closing: false,
            exit_without_core: false,
            input_blocked: false,
            native_action: 0,
            native_refused: false,
            paste_pending: false,
            link_pending: false,
            native_intent: Default::default(),
            anchors: Default::default(),
            render_pending: false,
            rejected_input: None,
            mode_button: mode_button.clone(),
            editor_actions: editor_actions.clone(),
            format_actions: format_actions.clone(),
            find_entry: find_entry.clone(),
            find_count: find_count.clone(),
            rendering: Rc::new(Cell::new(false)),
            preedit: Rc::new(Cell::new(false)),
        })
    });
    let weak = Rc::downgrade(&shell);
    open.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            choose(&shell, OpenMode::Existing);
        }
    });
    let weak = Rc::downgrade(&shell);
    create_library.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            choose(&shell, OpenMode::CreateEmpty);
        }
    });
    let weak = Rc::downgrade(&shell);
    new_note.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow_mut().queue(Action::Create(String::new()));
        }
    });
    let weak = Rc::downgrade(&shell);
    save_now.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            let mut shell = shell.borrow_mut();
            if shell.preedit.get() {
                shell.tell(&tr("Finish or cancel IME composition before leaving."));
                return;
            }
            if let Some(draft) = &mut shell.draft {
                draft.retry();
            }
            shell.force_save = true;
        }
    });
    let weak = Rc::downgrade(&shell);
    recover.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            let mut shell = shell.borrow_mut();
            shell.recovery_view.window.present();
            shell.request_recovery_list(false);
        }
    });
    let weak = Rc::downgrade(&shell);
    copy.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            let shell = shell.borrow();
            if let Some(draft) = &shell.draft {
                shell.text.clipboard().set_text(&draft.body());
            }
        }
    });
    let weak = Rc::downgrade(&shell);
    export.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            let shell = shell.borrow();
            if let Some(draft) = &shell.draft {
                shell.choose_export(ExportDraftSource::Live(draft.live_snapshot()), false);
            }
        }
    });
    let weak = Rc::downgrade(&shell);
    discard_ram.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow().confirm_discard_ram(false);
        }
    });
    let weak = Rc::downgrade(&shell);
    shell
        .borrow()
        .recovery_view
        .list
        .connect_row_activated(move |_, row| {
            if let Some(shell) = weak.upgrade()
                && let Ok(index) = usize::try_from(row.index())
            {
                shell.borrow_mut().read_recovery(index);
            }
        });
    let weak = Rc::downgrade(&shell);
    shell.borrow().recovery_view.copy.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            let shell = shell.borrow();
            if let Some(draft) = &shell.selected_recovery {
                shell.recovery_view.window.clipboard().set_text(&draft.body);
            }
        }
    });
    let weak = Rc::downgrade(&shell);
    shell
        .borrow()
        .recovery_view
        .export
        .connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                let shell = shell.borrow();
                if let Some(draft) = &shell.selected_recovery {
                    shell.choose_export(
                        ExportDraftSource::Recovery {
                            key: draft.summary.key,
                            expected: draft.summary.version.clone(),
                        },
                        true,
                    );
                }
            }
        });
    let weak = Rc::downgrade(&shell);
    shell
        .borrow()
        .recovery_view
        .discard
        .connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow().confirm_discard_snapshot();
            }
        });
    let weak = Rc::downgrade(&shell);
    shell
        .borrow()
        .recovery_view
        .save_new
        .connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                let mut shell = shell.borrow_mut();
                if let Some(body) = shell
                    .selected_recovery
                    .as_ref()
                    .map(|draft| draft.body.clone())
                {
                    shell.recovery_view.window.set_visible(false);
                    shell.queue(Action::Create(body));
                }
            }
        });
    let weak = Rc::downgrade(&shell);
    shell
        .borrow()
        .recovery_view
        .open_draft
        .connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                let mut shell = shell.borrow_mut();
                if let Some(draft) = shell.selected_recovery.clone() {
                    shell.recovery_view.window.set_visible(false);
                    shell.queue(Action::Recover(Box::new(draft)));
                }
            }
        });
    let weak = Rc::downgrade(&shell);
    list.connect_row_activated(move |_, row| {
        if let Some(shell) = weak.upgrade() {
            let mut shell = shell.borrow_mut();
            let id = usize::try_from(row.index())
                .ok()
                .and_then(|index| shell.rows.get(index))
                .map(|row| (row.id, row.location));
            if let Some((id, location)) = id {
                shell.queue(Action::Note(id, location));
            }
        }
    });
    let weak = Rc::downgrade(&shell);
    quit.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow_mut().request_quit();
        }
    });
    let allow_close = Rc::new(Cell::new(false));
    let close_flag = allow_close.clone();
    let weak = Rc::downgrade(&shell);
    window.connect_close_request(move |_| {
        if close_flag.get() {
            return gtk::glib::Propagation::Proceed;
        }
        if let Some(shell) = weak.upgrade() {
            shell.borrow_mut().request_quit();
        }
        gtk::glib::Propagation::Stop
    });
    let weak = Rc::downgrade(&shell);
    mode_button.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow_mut().mode();
        }
    });
    for (button, redo) in [(undo, false), (redo, true)] {
        let weak = Rc::downgrade(&shell);
        button.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow_mut().history(redo);
            }
        });
    }
    for (button, mark) in [
        (bold, Mark::Bold),
        (italic, Mark::Italic),
        (strike, Mark::Strike),
        (code, Mark::Code),
    ] {
        let weak = Rc::downgrade(&shell);
        button.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow_mut().mark(mark);
            }
        });
    }
    for (button, mark) in [
        (clear_bold, Mark::Bold),
        (clear_italic, Mark::Italic),
        (clear_strike, Mark::Strike),
        (clear_code, Mark::Code),
    ] {
        let weak = Rc::downgrade(&shell);
        button.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell
                    .borrow_mut()
                    .edit_command(EditOperation::SetInlineMark {
                        mark,
                        enabled: false,
                    });
            }
        });
    }
    for (button, operation) in [
        (
            heading,
            EditOperation::SetBlockStyle {
                style: BlockStyle::H1,
            },
        ),
        (
            h2,
            EditOperation::SetBlockStyle {
                style: BlockStyle::H2,
            },
        ),
        (
            h3,
            EditOperation::SetBlockStyle {
                style: BlockStyle::H3,
            },
        ),
        (
            paragraph,
            EditOperation::SetBlockStyle {
                style: BlockStyle::Paragraph,
            },
        ),
        (
            quote,
            EditOperation::SetBlockStyle {
                style: BlockStyle::Quote,
            },
        ),
        (
            ordered,
            EditOperation::SetBlockStyle {
                style: BlockStyle::OrderedList,
            },
        ),
        (
            unordered,
            EditOperation::SetBlockStyle {
                style: BlockStyle::UnorderedList,
            },
        ),
        (
            checklist,
            EditOperation::SetBlockStyle {
                style: BlockStyle::Checklist,
            },
        ),
        (indent, EditOperation::Indent),
        (outdent, EditOperation::Outdent),
        (rule, EditOperation::InsertRule),
        (unlink, EditOperation::RemoveLink),
    ] {
        let weak = Rc::downgrade(&shell);
        button.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow_mut().edit_command(operation.clone());
            }
        });
    }
    let weak = Rc::downgrade(&shell);
    link.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow_mut().link_dialog();
        }
    });
    let weak = Rc::downgrade(&shell);
    open_link.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow().open_link();
        }
    });
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(&shell);
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        use gtk::gdk::{Key, ModifierType};
        let Some(shell) = weak.upgrade() else {
            return gtk::glib::Propagation::Proceed;
        };
        let mut shell = shell.borrow_mut();
        if shell.preedit.get() || shell.native_action != 0 || !shell.can_edit() {
            return gtk::glib::Propagation::Proceed;
        }
        let ctrl = modifiers.contains(ModifierType::CONTROL_MASK);
        let shift = modifiers.contains(ModifierType::SHIFT_MASK);
        if ctrl && !modifiers.intersects(ModifierType::ALT_MASK | ModifierType::SUPER_MASK) {
            match key {
                Key::z | Key::Z => shell.history(shift),
                Key::y | Key::Y => shell.history(true),
                Key::b | Key::B => shell.mark(Mark::Bold),
                Key::i | Key::I => shell.mark(Mark::Italic),
                Key::f | Key::F if !shift => {
                    shell.find_entry.grab_focus();
                }
                Key::g | Key::G => shell.paint_find(Some(!shift)),
                _ => return gtk::glib::Propagation::Proceed,
            }
            return gtk::glib::Propagation::Stop;
        }
        if !ctrl
            && !modifiers.intersects(ModifierType::ALT_MASK | ModifierType::SUPER_MASK)
            && shell
                .draft
                .as_ref()
                .is_some_and(|draft| draft.mode() == EditorMode::Rich)
            && matches!(key, Key::Tab | Key::ISO_Left_Tab)
            && shell.try_edit_command(if shift || key == Key::ISO_Left_Tab {
                EditOperation::Outdent
            } else {
                EditOperation::Indent
            })
        {
            return gtk::glib::Propagation::Stop;
        }
        gtk::glib::Propagation::Proceed
    });
    text.add_controller(keys);
    let weak = Rc::downgrade(&shell);
    toggle_task.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow_mut().toggle_task();
        }
    });
    let weak = Rc::downgrade(&shell);
    text.connect_copy_clipboard(move |view| {
        if let Some(shell) = weak.upgrade()
            && let Ok(shell) = shell.try_borrow()
            && shell.draft.is_some()
        {
            shell.copy_selection(false);
            view.stop_signal_emission_by_name("copy-clipboard");
        }
    });
    let weak = Rc::downgrade(&shell);
    text.connect_paste_clipboard(move |view| {
        if let Some(shell) = weak.upgrade()
            && let Ok(mut shell) = shell.try_borrow_mut()
        {
            shell.paste(crate::editor::paste::PasteMode::Standard);
        }
        view.stop_signal_emission_by_name("paste-clipboard");
    });
    for (button, mode) in [
        (paste_md, crate::editor::paste::PasteMode::Markdown),
        (paste_plain, crate::editor::paste::PasteMode::Plain),
    ] {
        let weak = Rc::downgrade(&shell);
        button.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow_mut().paste(mode);
            }
        });
    }
    let weak = Rc::downgrade(&shell);
    copy_markdown.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow().copy_selection(true);
        }
    });
    let weak = Rc::downgrade(&shell);
    copy_rejected.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            let mut shell = shell.borrow_mut();
            if let Some(text) = shell.rejected_input.take() {
                shell.text.clipboard().set_text(&text);
            }
        }
    });
    let weak = Rc::downgrade(&shell);
    find_entry.connect_search_changed(move |_| {
        if let Some(shell) = weak.upgrade()
            && let Ok(shell) = shell.try_borrow()
        {
            shell.paint_find(None);
        }
    });
    for (button, forward) in [(find_next, true), (find_prev, false)] {
        let weak = Rc::downgrade(&shell);
        button.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.borrow().paint_find(Some(forward));
            }
        });
    }
    wire_input(&shell);
    dialogs::wire_management(&shell);
    shell.borrow_mut().submit(
        RequestScope::App,
        Command::GetCapabilities,
        Pending::Capabilities,
    );
    shell.borrow().update_controls();
    let handle = Rc::clone(&shell);
    gtk::glib::timeout_add_local(Duration::from_millis(25), move || {
        let running = shell.borrow_mut().tick();
        if running {
            gtk::glib::ControlFlow::Continue
        } else {
            allow_close.set(true);
            let shell = shell.borrow();
            shell.recovery_view.window.set_visible(false);
            let window = shell.window.clone();
            drop(shell);
            window.close();
            gtk::glib::ControlFlow::Break
        }
    });
    window.present();
    handle
}
