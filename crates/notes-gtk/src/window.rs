// SPDX-License-Identifier: GPL-3.0-or-later
//! Minimal Foundation shell. GTK owns presentation; all file operations
//! are submitted to the worker. Rich editor and native E2 belong to CORE-012.

use crate::{
    bridge::{Bridge, Notice},
    i18n::tr,
    state::draft::{Draft, RecoveryStatus, SaveStatus},
};
use adw::prelude::*;
use notes_core::api::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

enum Action {
    Open(PathBuf, OpenMode),
    Note(NoteId),
    Create(String),
    Quit,
}

enum Pending {
    Capabilities,
    Settings,
    Open,
    Note(NoteId),
    Create,
    List,
    RecoveryList,
    Shutdown,
}

struct Shell {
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
    bridge: Bridge,
    capabilities: CapabilitySet,
    library: Option<LibraryInfo>,
    rows: Vec<NoteSummary>,
    draft: Option<Draft>,
    pending: HashMap<RequestId, (RequestScope, Pending)>,
    transition: Option<Action>,
    transition_id: Option<RequestId>,
    latest_list: Option<RequestId>,
    refresh_list: bool,
    force_save: bool,
    failed: bool,
    closing: bool,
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
                self.tell(&tr("Core busy; retry the action."));
                None
            }
            Err(_) => {
                self.tell(&tr("Core unavailable; your draft is retained."));
                None
            }
        }
    }

    fn queue(&mut self, action: Action) {
        if self.transition.is_some() || self.transition_id.is_some() || self.closing {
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
        let id = match &action {
            Action::Open(path, mode) if self.can(Capability::OpenLibrary) => self.submit(
                RequestScope::App,
                Command::OpenLibrary {
                    path: path.clone(),
                    mode: *mode,
                },
                Pending::Open,
            ),
            Action::Note(id) if self.can(Capability::GetNote) => {
                if self.draft.as_ref().is_some_and(|draft| draft.note() == *id) {
                    return;
                }
                self.scope().and_then(|scope| {
                    self.submit(
                        scope,
                        Command::GetNote {
                            id: *id,
                            location: NoteLocationKind::Active,
                        },
                        Pending::Note(*id),
                    )
                })
            }
            Action::Create(body) if self.can(Capability::CreateNote) && self.writable() => {
                let folder = self
                    .library
                    .as_ref()
                    .map(|library| library.default_folder_id);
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
            Action::Quit if self.can(Capability::Shutdown) => {
                self.submit(RequestScope::App, Command::Shutdown, Pending::Shutdown)
            }
            _ => {
                self.tell(&tr("Action unavailable."));
                return;
            }
        };
        if let Some(id) = id {
            self.transition_id = Some(id);
            if matches!(action, Action::Quit) {
                self.closing = true;
            }
        } else {
            // Retain the transition on backpressure; no dirty input lost.
            self.transition = Some(action);
        }
    }

    fn install(&mut self, note: VersionedNote) {
        let Some(library) = &self.library else {
            return;
        };
        match Draft::open(library.id, library.epoch, note) {
            Ok(draft) => {
                self.draft = Some(draft);
                self.render();
            }
            Err(_) => self.tell(&tr("Cannot open this note safely.")),
        }
    }

    fn render(&self) {
        self.rendering.set(true);
        let body = self.draft.as_ref().map(Draft::body).unwrap_or_default();
        self.text.buffer().set_text(&body);
        self.rendering.set(false);
    }

    fn refresh(&mut self) {
        if !self.refresh_list || self.latest_list.is_some() || !self.can(Capability::ListNotes) {
            return;
        }
        let Some(scope) = self.scope() else {
            return;
        };
        let id = self.submit(
            scope,
            Command::ListNotes {
                scope: ListScope::AllActive,
                sort: SortSpec {
                    field: SortField::UpdatedAt,
                    direction: SortDirection::Desc,
                },
            },
            Pending::List,
        );
        if id.is_some() {
            self.latest_list = id;
            self.refresh_list = false;
        }
    }

    fn show_rows(&mut self, rows: Vec<NoteSummary>) {
        self.list.remove_all();
        for row in &rows {
            let label = gtk::Label::new(Some(row.title.as_deref().unwrap_or(&tr("Untitled"))));
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_margin_top(8);
            label.set_margin_bottom(8);
            label.set_margin_start(8);
            label.set_margin_end(8);
            self.list.append(&label);
        }
        self.rows = rows;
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
        if self.transition_id == Some(completion.id) {
            self.transition_id = None;
        }
        if scope != completion.request_scope
            || matches!(scope, RequestScope::Library(_)) && Some(scope) != self.scope()
        {
            return;
        }
        let reply = match completion.outcome {
            Ok(reply) => reply,
            Err(error) => {
                if matches!(kind, Pending::Shutdown) {
                    self.closing = false;
                    self.failed = true;
                }
                self.tell(&format!(
                    "{}: {:?}",
                    tr("Core operation failed"),
                    error.code
                ));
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
                    self.submit(
                        RequestScope::App,
                        Command::ListRecoveryDrafts,
                        Pending::RecoveryList,
                    );
                }
            }
            (Pending::Settings, Reply::Settings(settings)) => {
                if let Some(path) = settings.active_library_path {
                    self.queue(Action::Open(path, OpenMode::Existing));
                }
            }
            (Pending::Open, Reply::LibraryOpened(info, _)) => {
                self.library = Some(info);
                self.draft = None;
                self.latest_list = None;
                self.show_rows(Vec::new());
                self.render();
                self.refresh_list = true;
                self.tell(&tr("Library opened."));
            }
            (Pending::Note(id), Reply::Note(note)) if note.note.id == id => self.install(note),
            (Pending::Create, Reply::NoteChanged(receipt)) => {
                self.install(receipt.value);
                self.refresh_list = true;
            }
            (Pending::List, Reply::Notes(notes)) => self.show_rows(notes.rows),
            (Pending::RecoveryList, Reply::RecoverySummaries { entries, issues }) => {
                // A full recovery selection/export dialog is added in the
                // next increment; startup summaries are already app-scoped.
                self.tell(&format!(
                    "{}: {}; {}: {}",
                    tr("Recovery snapshots"),
                    entries.len(),
                    tr("Issues"),
                    issues.len()
                ));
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
                            notes_core::api::EventKind::CatalogChanged { .. } => self.refresh_list = true,
                            notes_core::api::EventKind::IndexChanged(status) => {
                                if let Some(library) = &mut self.library {
                                    library.index_status = status;
                                }
                            }
                            notes_core::api::EventKind::RecoveryRequired { .. } => {
                                self.tell(&tr("Storage recovery required; do not retry blindly."))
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

    fn update_controls(&self) {
        let idle = self.transition.is_none() && self.transition_id.is_none();
        let editable =
            idle && self.writable() && self.can(Capability::SaveBody) && self.draft.is_some();
        // Do not change editability during active IME preedit.
        if !self.preedit.get() {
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
        self.recover
            .set_sensitive(self.can(Capability::ListRecoveryDrafts));
        self.copy.set_sensitive(self.draft.is_some());
        let save = match self.draft.as_ref().map(Draft::save_status) {
            None => tr("No note selected"),
            Some(SaveStatus::Clean) => tr("Saved"),
            Some(SaveStatus::Dirty) => tr("Unsaved"),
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
            self.refresh();
        }
        self.update_controls();
        true
    }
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
    let rendering = shell.borrow().rendering.clone();
    let buffer = shell.borrow().text.buffer();
    let weak = Rc::downgrade(shell);
    buffer.connect_insert_text(move |buffer, iter, text| {
        if rendering.get() {
            return;
        }
        let accepted = weak.upgrade().is_some_and(|shell| {
            let Ok(mut shell) = shell.try_borrow_mut() else {
                return false;
            };
            let displayed = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
            let offset = iter.offset();
            let result = shell.draft.as_mut().is_some_and(|draft| {
                draft
                    .committed_replace(&displayed, offset, offset, text, Instant::now())
                    .is_ok()
            });
            if !result {
                shell.tell(&tr("Edit rejected; original draft retained."));
            }
            result
        });
        if !accepted {
            buffer.stop_signal_emission_by_name("insert-text");
        }
    });
    let rendering = shell.borrow().rendering.clone();
    let weak = Rc::downgrade(shell);
    buffer.connect_delete_range(move |buffer, start, end| {
        if rendering.get() {
            return;
        }
        let accepted = weak.upgrade().is_some_and(|shell| {
            let Ok(mut shell) = shell.try_borrow_mut() else {
                return false;
            };
            let displayed = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
            let result = shell.draft.as_mut().is_some_and(|draft| {
                draft
                    .committed_replace(&displayed, start.offset(), end.offset(), "", Instant::now())
                    .is_ok()
            });
            if !result {
                shell.tell(&tr("Edit rejected; original draft retained."));
            }
            result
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

pub(crate) fn present(app: &adw::Application) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("RS Notes")
        .default_width(980)
        .default_height(660)
        .build();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
    root.set_margin_top(8);
    root.set_margin_bottom(8);
    root.set_margin_start(8);
    root.set_margin_end(8);
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let open = button("Open library");
    let create_library = button("Create library");
    let new_note = button("New note");
    let save_now = button("Save / retry");
    let recover = button("Recovery");
    let copy = button("Copy draft");
    let quit = button("Quit");
    for item in [
        &open,
        &create_library,
        &new_note,
        &save_now,
        &recover,
        &copy,
        &quit,
    ] {
        toolbar.append(item);
    }
    root.append(&toolbar);
    let message = gtk::Label::new(Some(&tr("Starting core…")));
    message.set_xalign(0.0);
    message.set_wrap(true);
    root.append(&message);
    let pane = gtk::Paned::new(gtk::Orientation::Horizontal);
    pane.set_wide_handle(true);
    pane.set_vexpand(true);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Single);
    let list_scroll = gtk::ScrolledWindow::builder()
        .min_content_width(230)
        .child(&list)
        .build();
    pane.set_start_child(Some(&list_scroll));
    let text = gtk::TextView::new();
    text.set_monospace(true);
    text.set_wrap_mode(gtk::WrapMode::WordChar);
    text.set_editable(false);
    text.buffer().set_enable_undo(false);
    let editor_scroll = gtk::ScrolledWindow::builder().child(&text).build();
    pane.set_end_child(Some(&editor_scroll));
    root.append(&pane);
    let status = gtk::Label::new(Some(&tr("No note selected")));
    status.set_xalign(0.0);
    let recovery_status = gtk::Label::new(None);
    recovery_status.set_xalign(0.0);
    root.append(&status);
    root.append(&recovery_status);
    window.set_content(Some(&root));
    let bridge = match Bridge::start() {
        Ok(bridge) => bridge,
        Err(_) => {
            message.set_text(&tr("Could not start the core bridge."));
            window.present();
            return;
        }
    };
    let shell = Rc::new(RefCell::new(Shell {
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
        bridge,
        capabilities: CapabilitySet::default(),
        library: None,
        rows: Vec::new(),
        draft: None,
        pending: HashMap::new(),
        transition: None,
        transition_id: None,
        latest_list: None,
        refresh_list: false,
        force_save: false,
        failed: false,
        closing: false,
        rendering: Rc::new(Cell::new(false)),
        preedit: Rc::new(Cell::new(false)),
    }));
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
            if shell.can(Capability::ListRecoveryDrafts) {
                shell.submit(
                    RequestScope::App,
                    Command::ListRecoveryDrafts,
                    Pending::RecoveryList,
                );
            }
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
    list.connect_row_activated(move |_, row| {
        if let Some(shell) = weak.upgrade() {
            let mut shell = shell.borrow_mut();
            let id = usize::try_from(row.index())
                .ok()
                .and_then(|index| shell.rows.get(index))
                .map(|row| row.id);
            if let Some(id) = id {
                shell.queue(Action::Note(id));
            }
        }
    });
    let weak = Rc::downgrade(&shell);
    quit.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.borrow_mut().queue(Action::Quit);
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
            shell.borrow_mut().queue(Action::Quit);
        }
        gtk::glib::Propagation::Stop
    });
    wire_input(&shell);
    shell.borrow().update_controls();
    gtk::glib::timeout_add_local(Duration::from_millis(25), move || {
        let running = shell.borrow_mut().tick();
        if running {
            gtk::glib::ControlFlow::Continue
        } else {
            allow_close.set(true);
            let window = shell.borrow().window.clone();
            window.close();
            gtk::glib::ControlFlow::Break
        }
    });
    window.present();
}
