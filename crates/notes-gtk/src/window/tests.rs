// SPDX-License-Identifier: GPL-3.0-or-later
//! Supplementary native GTK/Wayland integration, using synthetic data only.
//! This does not replace real Vietnamese IME, GNOME clipboard or Orca checks.

use super::*;
use std::{env, fs, io::Write, os::unix::fs::DirBuilderExt, thread};

const TIMEOUT: Duration = Duration::from_secs(20);

fn isolated_root() -> PathBuf {
    let root = PathBuf::from(
        env::var_os("RS_NOTES_NATIVE_TEST_ROOT")
            .expect("explicit RS_NOTES_NATIVE_TEST_ROOT is required; never use personal XDG data"),
    );
    assert!(root.is_absolute(), "fixture root must be absolute");
    let root = root
        .canonicalize()
        .expect("fixture root must already exist");
    assert!(root.parent().is_some(), "filesystem root is not a fixture");
    assert_eq!(
        fs::read(root.join(".rs-notes-native-fixture")).unwrap(),
        b"RS Notes disposable native smoke fixture\n",
        "fixture marker must match the dedicated native runner"
    );
    for (name, child) in [
        ("XDG_DATA_HOME", "data"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_STATE_HOME", "state"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_RUNTIME_DIR", "runtime"),
    ] {
        let expected = root.join(child);
        assert_eq!(
            env::var_os(name).map(PathBuf::from),
            Some(expected.clone()),
            "native test requires the exact private {name} fixture path"
        );
        if !expected.exists() {
            fs::DirBuilder::new().mode(0o700).create(&expected).unwrap();
        }
        assert!(
            fs::symlink_metadata(&expected)
                .unwrap()
                .file_type()
                .is_dir(),
            "fixture roots must be real directories"
        );
        assert_eq!(expected.canonicalize().unwrap(), expected);
    }
    for private in ["data/rs-notes", "config/rs-notes", "state/rs-notes"] {
        assert!(
            !root.join(private).exists(),
            "native smoke requires fresh app state, not existing notes or settings"
        );
    }
    assert_eq!(env::var("GDK_BACKEND").as_deref(), Ok("wayland"));
    assert!(
        env::var_os("WAYLAND_DISPLAY").is_some(),
        "this supplementary fixture requires an actual Wayland compositor"
    );
    root
}

fn spin(stage: &str, mut done: impl FnMut() -> bool) {
    let context = gtk::glib::MainContext::default();
    let deadline = Instant::now() + TIMEOUT;
    loop {
        // Never block in iteration(true): a stalled worker must fail with
        // a bounded diagnostic instead of leaving CI waiting forever.
        for _ in 0..64 {
            if !context.pending() {
                break;
            }
            context.iteration(false);
        }
        if done() {
            return;
        }
        assert!(Instant::now() < deadline, "native smoke timeout: {stage}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn ready_bridge() -> Bridge {
    let mut bridge = Bridge::start().unwrap();
    let mut ready = false;
    spin("start core bridge", || {
        for notice in bridge.poll() {
            match notice {
                Notice::Ready => ready = true,
                Notice::Failed(code) => panic!("synthetic bridge startup failed: {code:?}"),
                Notice::Closed => panic!("synthetic bridge closed during startup"),
                Notice::Message(_) => {}
            }
        }
        ready
    });
    bridge
}

fn request(bridge: &mut Bridge, scope: RequestScope, command: Command) -> Reply {
    let id = bridge.submit(scope, command).unwrap();
    let mut reply = None;
    spin("complete isolated core request", || {
        for notice in bridge.poll() {
            match notice {
                Notice::Message(message) => {
                    if let CoreMessage::Completed(completion) = *message
                        && completion.id == id
                    {
                        reply = Some(completion.outcome.expect("synthetic core request failed"));
                    }
                }
                Notice::Failed(code) => panic!("synthetic worker failed: {code:?}"),
                Notice::Closed if reply.is_none() => {
                    panic!("synthetic worker closed without terminal completion")
                }
                _ => {}
            }
        }
        reply.is_some()
    });
    reply.unwrap()
}

fn wait_shell(shell: &Rc<RefCell<Shell>>, stage: &str, done: impl Fn(&Shell) -> bool) {
    spin(stage, || {
        let shell = shell.borrow();
        assert!(!shell.failed, "native smoke worker failed during {stage}");
        assert!(
            shell.rejected_input.is_none(),
            "native input was refused during {stage}; canonical draft retained"
        );
        done(&shell)
    });
}

fn settled(shell: &Shell) -> bool {
    shell.transition.is_none()
        && shell.transition_id.is_none()
        && !shell.render_pending
        && shell.native_action == 0
        && shell.draft.as_ref().is_some_and(Draft::ready_to_leave)
}

fn assert_body(shell: &Rc<RefCell<Shell>>, expected: &str) {
    assert_eq!(shell.borrow().draft.as_ref().unwrap().body(), expected);
}

fn append_native(shell: &Rc<RefCell<Shell>>, text: &str) {
    let buffer = {
        let shell = shell.borrow();
        assert!(shell.text.is_editable());
        assert!(shell.can_edit());
        shell.text.buffer()
    };
    buffer.begin_user_action();
    let mut iter = buffer.end_iter();
    buffer.insert(&mut iter, text);
    buffer.end_user_action();
    wait_native_commit(shell);
}

fn wait_native_commit(shell: &Rc<RefCell<Shell>>) {
    // Reconciliation deliberately runs outside GTK's mutation signal stack.
    // Wait only for that event boundary, not for the autosave debounce: callers
    // still assert a dirty canonical draft before testing pin/save transitions.
    wait_shell(shell, "commit native buffer action", |shell| {
        !shell.render_pending && shell.native_action == 0
    });
}

fn matching_buttons(root: &gtk::Widget, text: &str, found: &mut Vec<gtk::Button>) {
    if let Some(button) = root.downcast_ref::<gtk::Button>()
        && (button.label().as_deref() == Some(text)
            || button.tooltip_text().as_deref() == Some(text))
    {
        found.push(button.clone());
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        matching_buttons(&widget, text, found);
    }
}

fn named_widget(widget: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if widget.widget_name() == name {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        child = next.next_sibling();
        if let Some(found) = named_widget(&next, name) {
            return Some(found);
        }
    }
    None
}

fn descendants<T: IsA<gtk::Widget> + gtk::glib::object::ObjectType>(
    widget: &gtk::Widget,
    found: &mut Vec<T>,
) {
    if let Ok(value) = widget.clone().downcast::<T>() {
        found.push(value);
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        child = next.next_sibling();
        descendants(&next, found);
    }
}

fn wait_for_paint(widget: &impl IsA<gtk::Widget>) {
    let frames = Rc::new(Cell::new(0));
    let observed = frames.clone();
    widget.add_tick_callback(move |_, _| {
        observed.set(observed.get() + 1);
        if observed.get() >= 2 {
            gtk::glib::ControlFlow::Break
        } else {
            gtk::glib::ControlFlow::Continue
        }
    });
    widget.queue_draw();
    spin("render actual GTK frames", || frames.get() >= 2);
}

fn screenshot(shell: &Rc<RefCell<Shell>>, name: &str) {
    let window = shell.borrow().window.clone();
    screenshot_widget(&window, name);
}

fn screenshot_widget(widget: &impl IsA<gtk::Widget>, name: &str) {
    let directory = PathBuf::from(
        env::var_os("RS_NOTES_SCREENSHOT_DIR")
            .expect("visual fixture requires an explicit screenshot directory"),
    );
    assert!(directory.is_absolute());
    assert!(fs::symlink_metadata(&directory).unwrap().is_dir());
    assert_eq!(directory.canonicalize().unwrap(), directory);
    wait_for_paint(widget);
    assert!(widget.is_mapped());
    let native = widget
        .native()
        .expect("mapped widget has its native surface");
    assert!(
        native.surface().is_some_and(|surface| surface.is_mapped()),
        "screenshots require a genuinely mapped native surface"
    );
    let (width, height) = (widget.width(), widget.height());
    assert!(width > 0 && height > 0);

    // Snapshot the actual mapped GTK widget tree and render its GSK node.
    // This is neither an illustration nor a recreated approximation of the UI.
    let paintable = gtk::WidgetPaintable::new(Some(widget));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
    let node = snapshot.to_node().expect("mapped widget has a render node");
    let renderer = native
        .renderer()
        .expect("mapped native widget has its actual renderer");
    let viewport = gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
    let texture = renderer.render_texture(&node, Some(&viewport));
    assert_eq!((texture.width(), texture.height()), (width, height));
    let path = directory.join(name);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .expect("screenshots never overwrite existing output")
        .write_all(texture.save_to_png_bytes().as_ref())
        .unwrap();
    eprintln!("Actual GTK screenshot: {name}, {width} × {height}");
}

fn assert_toolbar_fits(shell: &Rc<RefCell<Shell>>) {
    fn visit(widget: &gtk::Widget, window: &adw::ApplicationWindow) {
        if widget.is_mapped() && (widget.is::<gtk::Button>() || widget.is::<gtk::MenuButton>()) {
            let bounds = widget
                .compute_bounds(window)
                .expect("mapped toolbar action belongs to the window");
            assert!(
                bounds.x() >= -1.0
                    && bounds.y() >= -1.0
                    && bounds.x() + bounds.width() <= window.width() as f32 + 1.0
                    && bounds.y() + bounds.height() <= window.height() as f32 + 1.0,
                "toolbar action clipped outside the actual window: {:?}",
                widget.tooltip_text()
            );
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            visit(&next, window);
        }
    }
    let shell = shell.borrow();
    // The history group is only one part of the toolbar. Include formatting,
    // navigation and overflow controls in the clipping assertion as well.
    let toolbar = named_widget(shell.window.upcast_ref(), "editor-toolbar")
        .expect("the actual editor toolbar is identified for visual verification");
    assert!(toolbar.is_mapped());
    visit(&toolbar, &shell.window);
}

fn assert_list_header(list: &gtk::ListBox, text: &str) {
    let mut index = 0;
    while let Some(row) = list.row_at_index(index) {
        if let Some(header) = row.header()
            && let Ok(label) = header.downcast::<gtk::Label>()
            && label.text() == text
        {
            assert!(
                label.is_mapped(),
                "group header must actually be mapped: {text}"
            );
            assert!(label.width() > 0 && label.height() > 0);
            return;
        }
        index += 1;
    }
    panic!("native list is missing its visible group header: {text}");
}

fn verify_menu(shell: &Rc<RefCell<Shell>>, name: &str, image: &str) {
    let window = shell.borrow().window.clone();
    let menu = named_widget(window.upcast_ref(), name)
        .unwrap_or_else(|| panic!("missing actual menu: {name}"))
        .downcast::<gtk::MenuButton>()
        .expect("menu trigger must be a real GtkMenuButton");
    assert!(menu.is_mapped() && menu.is_sensitive());
    let popover = menu.popover().expect("native menu has its actual popover");
    let original_autohide = popover.is_autohide();
    let seatless = gtk::prelude::WidgetExt::display(&window)
        .default_seat()
        .is_none();
    if seatless {
        // GTK Wayland cannot map an autohide popup without an input seat.
        // Keep its real content, sizing and renderer, but make this fixture's
        // programmatically opened surface non-grabbing. Production is unchanged.
        popover.set_autohide(false);
        eprintln!(
            "Seatless {name} geometry fixture: temporarily disabled autohide; outside-click dismissal and input grabs are NOT exercised"
        );
    }
    menu.popup();
    spin("map the actual native popover", || {
        popover.is_mapped() && popover.surface().is_some_and(|surface| surface.is_mapped())
    });
    // GtkPopover is its own native surface. Snapshot that widget directly;
    // the parent window snapshot need not include a separate Wayland popup.
    screenshot_widget(&popover, image);
    assert!(
        popover.width() <= 360 && popover.height() <= 560,
        "{name} is too large for compact writing: {} × {}",
        popover.width(),
        popover.height()
    );
    let mut scrolls = Vec::<gtk::ScrolledWindow>::new();
    descendants(popover.upcast_ref(), &mut scrolls);
    assert_eq!(scrolls.len(), 1, "menu has one actual scroll viewport");
    let scroll = &scrolls[0];
    let child = scroll.child().expect("menu scroll has content");
    let content = child
        .downcast_ref::<gtk::Viewport>()
        .and_then(gtk::Viewport::child)
        .unwrap_or(child);
    let mut expanders = Vec::<gtk::Expander>::new();
    descendants(&content, &mut expanders);
    for expander in &expanders {
        expander.set_expanded(true);
    }
    wait_for_paint(&popover);
    let horizontal = scroll.hadjustment();
    assert!(horizontal.upper() <= horizontal.page_size() + 1.0);
    let vertical = scroll.vadjustment();
    assert!(vertical.page_size() > 0.0);
    let mut buttons = Vec::<gtk::Button>::new();
    descendants(&content, &mut buttons);
    let actions = buttons
        .into_iter()
        .filter(gtk::prelude::WidgetExt::is_mapped)
        .collect::<Vec<_>>();
    assert!(actions.len() >= 8, "menu must expose its actual actions");
    for action in &actions {
        let bounds = action
            .compute_bounds(&content)
            .expect("menu action belongs to its scroll content");
        let maximum = (vertical.upper() - vertical.page_size()).max(vertical.lower());
        let target =
            f64::from(bounds.y()) - (vertical.page_size() - f64::from(bounds.height())) / 2.0;
        vertical.set_value(target.clamp(vertical.lower(), maximum));
        wait_for_paint(&popover);
        let visible = action.compute_bounds(scroll).unwrap();
        assert!(
            visible.x() >= -1.0
                && visible.y() >= -1.0
                && visible.x() + visible.width() <= scroll.width() as f32 + 1.0
                && visible.y() + visible.height() <= scroll.height() as f32 + 1.0,
            "{name} action cannot be reached fully by scrolling: {:?} {:?}",
            action.label(),
            action.tooltip_text()
        );
    }
    eprintln!(
        "Actual compact {name}: {} × {}, all {} visible actions reachable by native scrolling",
        popover.width(),
        popover.height(),
        actions.len()
    );
    menu.popdown();
    spin("close actual native popover", || !popover.is_mapped());
    if seatless {
        popover.set_autohide(original_autohide);
        assert_eq!(popover.is_autohide(), original_autohide);
    }
}

fn click_label(root: &impl IsA<gtk::Widget>, text: &str) {
    let mut found = Vec::new();
    matching_buttons(root.as_ref(), text, &mut found);
    assert_eq!(found.len(), 1, "expected one native response/action button");
    assert!(found[0].is_sensitive(), "native action must be enabled");
    // Emit the widget's real action signal; do not call the application's
    // completion callback or inject a fake confirmation token.
    found[0].emit_clicked();
}

fn dialog(shell: &Rc<RefCell<Shell>>) -> adw::AlertDialog {
    wait_shell(shell, "show native confirmation dialog", |shell| {
        shell.browser.dialog_pending
            && shell
                .window
                .visible_dialog()
                .is_some_and(|dialog| dialog.is_mapped())
    });
    shell
        .borrow()
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .expect("expected the real application's alert dialog")
}

fn choose_response(dialog: &adw::AlertDialog, response: &str) {
    assert!(dialog.has_response(response));
    assert!(dialog.is_response_enabled(response));
    let label = dialog.response_label(response);
    click_label(dialog, &label);
}

fn activate_note(shell: &Rc<RefCell<Shell>>, id: NoteId) {
    let row = {
        let shell = shell.borrow();
        let index = shell.rows.iter().position(|row| row.id == id).unwrap();
        shell
            .list
            .row_at_index(i32::try_from(index).unwrap())
            .unwrap()
    };
    row.emit_activate();
}

fn activate_collection(shell: &Rc<RefCell<Shell>>, collection: Collection) {
    let row = {
        let shell = shell.borrow();
        let mut index = 0;
        loop {
            let row = shell
                .browser
                .sidebar_list
                .row_at_index(index)
                .expect("expected collection in the real sidebar");
            if shell.browser.collection_at(index) == Some(collection) {
                break row;
            }
            index += 1;
        }
    };
    row.emit_activate();
}

#[test]
#[ignore = "native Wayland display and isolated XDG roots required"]
fn native_shell_edit_search_move_trash_restore() {
    let root = isolated_root();
    adw::init().unwrap();
    let context = gtk::glib::MainContext::default();
    let _owner = context.acquire().unwrap();
    crate::i18n::set_locale(Locale::English);
    let app = adw::Application::builder()
        .application_id("io.github.lehs_dev.rs_notes.NativeTest")
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(None::<&gtk::gio::Cancellable>).unwrap();
    let mut bridge = ready_bridge();
    let settings = match request(
        &mut bridge,
        RequestScope::App,
        Command::PatchSettings(SettingsPatch {
            editor_mode: Some(EditorMode::Source),
            locale: Some(Locale::English),
            ..Default::default()
        }),
    ) {
        Reply::Settings(settings) => settings,
        _ => panic!("expected persisted test preferences"),
    };
    let shell = present_shell(&app, bridge, settings);
    wait_shell(&shell, "bootstrap empty default library", |shell| {
        shell.window.is_mapped()
            && shell
                .library
                .as_ref()
                .is_some_and(|library| library.access == LibraryAccess::Ready)
            && shell.browser.catalog.is_some()
            && shell.latest_list.is_none()
            && shell.transition_id.is_none()
    });
    let library_path = root.join("data/rs-notes/library");
    assert_eq!(
        shell.borrow().library.as_ref().unwrap().display_root,
        library_path
    );
    assert!(shell.borrow().draft.is_none());
    assert!(
        shell.borrow().rows.is_empty(),
        "launch must not manufacture a note"
    );
    let create = shell.borrow().new_note.clone();
    create.emit_clicked();
    wait_shell(&shell, "create blank note", |shell| {
        settled(shell) && shell.text.is_editable()
    });
    let (note_id, session_id) = {
        let shell = shell.borrow();
        let draft = shell.draft.as_ref().unwrap();
        assert_eq!(draft.body(), "");
        assert_eq!(draft.mode(), EditorMode::Source);
        (draft.note(), draft.session())
    };

    let original = "Tiếng Việt 😀\nalpha journal\n";
    append_native(&shell, original);
    assert_body(&shell, original);
    assert!(shell.borrow().draft.as_ref().unwrap().dirty());
    wait_shell(&shell, "autosave committed Unicode text", settled);

    // One actual GTK user action performs a selection replacement. Byte
    // offsets are converted to the native Unicode scalar coordinates.
    let buffer = shell.borrow().text.buffer();
    let byte = original.find("Việt").unwrap();
    let first = i32::try_from(original[..byte].chars().count()).unwrap();
    let last = first + i32::try_from("Việt".chars().count()).unwrap();
    buffer.select_range(&buffer.iter_at_offset(last), &buffer.iter_at_offset(first));
    buffer.begin_user_action();
    let mut from = buffer.iter_at_offset(first);
    let mut to = buffer.iter_at_offset(last);
    buffer.delete(&mut from, &mut to);
    buffer.insert(&mut buffer.iter_at_offset(first), "ngôn ngữ");
    buffer.end_user_action();
    wait_native_commit(&shell);
    let replaced = original.replacen("Việt", "ngôn ngữ", 1);
    assert_body(&shell, &replaced);
    assert!(shell.borrow().draft.as_ref().unwrap().dirty());
    wait_shell(&shell, "autosave grouped native replacement", settled);
    let actions = shell.borrow().editor_actions.clone();
    click_label(&actions, &tr("Undo"));
    assert_body(&shell, original);
    wait_shell(&shell, "save undo", settled);
    click_label(&actions, &tr("Redo"));
    assert_body(&shell, &replaced);
    wait_shell(&shell, "save redo", settled);

    let before = shell.borrow().draft.as_ref().unwrap().editor_snapshot();
    let mode = shell.borrow().mode_button.clone();
    mode.emit_clicked();
    wait_shell(&shell, "switch to Rich without changing source", |shell| {
        settled(shell) && shell.draft.as_ref().unwrap().mode() == EditorMode::Rich
    });
    assert_body(&shell, &replaced);
    mode.emit_clicked();
    wait_shell(&shell, "return to Source without changing bytes", |shell| {
        settled(shell) && shell.draft.as_ref().unwrap().mode() == EditorMode::Source
    });
    assert_body(&shell, &replaced);
    assert_eq!(
        shell
            .borrow()
            .draft
            .as_ref()
            .unwrap()
            .editor_snapshot()
            .generation,
        before.generation
    );

    let window = shell.borrow().window.clone();
    window.set_default_size(620, 720);
    wait_shell(&shell, "compact editor layout", |shell| {
        shell.window.width() > 0
            && shell.window.width() < 700
            && shell.browser.editor_page.is_visible()
            && !shell.browser.list_page.is_visible()
    });
    let back = shell.borrow().browser.back.clone();
    back.emit_clicked();
    wait_shell(&shell, "compact Back preserves editor", |shell| {
        shell.browser.list_page.is_visible() && !shell.browser.editor_page.is_visible()
    });
    assert_body(&shell, &replaced);
    wait_shell(&shell, "list contains the saved note", |shell| {
        shell.rows.iter().any(|row| row.id == note_id)
    });
    activate_note(&shell, note_id);
    wait_shell(&shell, "reveal same editor session", |shell| {
        shell.browser.editor_page.is_visible()
    });
    assert_eq!(shell.borrow().draft.as_ref().unwrap().session(), session_id);
    window.set_default_size(1180, 760);
    wait_shell(&shell, "restore wide layout", |shell| {
        shell.window.width() >= 1100 && shell.browser.list_page.is_visible()
    });
    let focus = shell.borrow().browser.focus.clone();
    focus.emit_clicked();
    wait_shell(&shell, "focus hides collections", |shell| {
        shell.browser.editor_page.is_visible() && !shell.browser.list_page.is_visible()
    });
    focus.emit_clicked();
    wait_shell(&shell, "leave focus mode", |shell| {
        shell.browser.list_page.is_visible()
    });
    assert_body(&shell, &replaced);
    assert_eq!(shell.borrow().draft.as_ref().unwrap().session(), session_id);

    // Pin immediately after a committed edit: the UI must flush and use
    // the acknowledged version, not the stale note-list token.
    append_native(&shell, "pin pending\n");
    let final_body = format!("{replaced}pin pending\n");
    assert!(shell.borrow().draft.as_ref().unwrap().dirty());
    let pin = shell.borrow().browser.pin.clone();
    pin.emit_clicked();
    wait_shell(&shell, "flush dirty note before pin", |shell| {
        settled(shell)
            && shell
                .browser
                .note
                .as_ref()
                .is_some_and(|note| note.note.pinned)
    });
    assert_body(&shell, &final_body);
    assert_eq!(shell.borrow().draft.as_ref().unwrap().session(), session_id);
    assert!(
        shell
            .borrow()
            .draft
            .as_ref()
            .unwrap()
            .editor_snapshot()
            .can_undo
    );

    let new_folder = shell.borrow().browser.new_folder.clone();
    new_folder.emit_clicked();
    let create_folder = dialog(&shell);
    let entry = create_folder
        .extra_child()
        .unwrap()
        .downcast::<gtk::Entry>()
        .unwrap();
    entry.set_text("Native destination");
    choose_response(&create_folder, "save");
    wait_shell(&shell, "create destination folder", |shell| {
        settled(shell)
            && shell.browser.catalog.as_ref().is_some_and(|catalog| {
                catalog
                    .folders
                    .iter()
                    .any(|folder| folder.name == "Native destination")
            })
    });
    let destination = shell
        .borrow()
        .browser
        .catalog
        .as_ref()
        .unwrap()
        .folders
        .iter()
        .find(|folder| folder.name == "Native destination")
        .unwrap()
        .id;
    let move_note = shell.borrow().browser.move_note.clone();
    move_note.emit_clicked();
    let move_dialog = dialog(&shell);
    let choices = move_dialog
        .extra_child()
        .unwrap()
        .downcast::<gtk::DropDown>()
        .unwrap();
    assert_eq!(choices.model().unwrap().n_items(), 1);
    choices.set_selected(0);
    choose_response(&move_dialog, "move");
    wait_shell(&shell, "move preserves draft session", |shell| {
        settled(shell)
            && shell
                .browser
                .note
                .as_ref()
                .is_some_and(|note| note.note.folder_id == Some(destination))
    });
    assert_body(&shell, &final_body);
    assert_eq!(shell.borrow().draft.as_ref().unwrap().session(), session_id);
    assert!(
        shell
            .borrow()
            .draft
            .as_ref()
            .unwrap()
            .editor_snapshot()
            .can_undo
    );
    assert_eq!(
        shell
            .borrow()
            .draft
            .as_ref()
            .unwrap()
            .live_snapshot()
            .expected
            .location(),
        NoteLocation::Active(destination)
    );

    create.emit_clicked();
    wait_shell(&shell, "create nonmatching control note", |shell| {
        settled(shell) && shell.draft.as_ref().unwrap().note() != note_id
    });
    append_native(&shell, "beta control\n");
    wait_shell(&shell, "autosave control note", settled);
    let search = shell.borrow().browser.search.clone();
    search.set_text("no_such_synthetic_result");
    wait_shell(&shell, "search no results", |shell| {
        shell.browser.state.query() == "no_such_synthetic_result"
            && shell.latest_list.is_none()
            && !shell.refresh_list
            && shell.rows.is_empty()
    });
    search.set_text("alpha");
    wait_shell(&shell, "search returns matching note only", |shell| {
        shell.browser.state.query() == "alpha"
            && shell.latest_list.is_none()
            && !shell.refresh_list
            && shell.rows.len() == 1
            && shell.rows[0].id == note_id
    });
    activate_note(&shell, note_id);
    wait_shell(&shell, "open search result by stable ID", |shell| {
        settled(shell) && shell.draft.as_ref().unwrap().note() == note_id
    });
    assert_body(&shell, &final_body);
    search.set_text("");
    wait_shell(
        &shell,
        "clear search restores original collection",
        |shell| {
            shell.browser.state.query().is_empty()
                && shell.latest_list.is_none()
                && !shell.refresh_list
                && shell.rows.len() == 2
        },
    );

    let delete = shell.borrow().browser.delete_note.clone();
    delete.emit_clicked();
    let confirmation = dialog(&shell);
    assert_eq!(confirmation.default_response().as_deref(), Some("cancel"));
    assert_eq!(
        confirmation.response_appearance("confirm"),
        adw::ResponseAppearance::Destructive
    );
    assert_body(&shell, &final_body);
    // Cancel once to prove planning and dismissing are not a mutation.
    choose_response(&confirmation, "cancel");
    wait_shell(&shell, "cancel deletion keeps draft", |shell| {
        !shell.browser.dialog_pending && settled(shell)
    });
    assert_body(&shell, &final_body);
    delete.emit_clicked();
    choose_response(&dialog(&shell), "confirm");
    wait_shell(&shell, "confirmed soft deletion completes", |shell| {
        shell.draft.is_none()
            && shell.transition_id.is_none()
            && shell
                .browser
                .catalog
                .as_ref()
                .is_some_and(|catalog| catalog.trash_total == 1)
    });
    activate_collection(&shell, Collection::Trash);
    wait_shell(&shell, "list Recently Deleted", |shell| {
        shell.browser.state.collection == Collection::Trash
            && shell.latest_list.is_none()
            && !shell.refresh_list
            && shell.rows.iter().any(|row| row.id == note_id)
    });
    activate_note(&shell, note_id);
    wait_shell(&shell, "open read-only trash preview", |shell| {
        shell
            .browser
            .trash
            .as_ref()
            .is_some_and(|note| note.note.id == note_id)
            && shell.transition_id.is_none()
            && !shell.text.is_editable()
    });
    assert!(shell.borrow().draft.is_none());
    let buffer = shell.borrow().text.buffer();
    assert_eq!(
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .as_str(),
        final_body
    );
    let restore = shell.borrow().browser.restore.clone();
    restore.emit_clicked();
    wait_shell(&shell, "restore keeps identity and content", |shell| {
        settled(shell)
            && shell.draft.as_ref().unwrap().note() == note_id
            && shell
                .browser
                .catalog
                .as_ref()
                .is_some_and(|catalog| catalog.trash_total == 0)
    });
    assert_body(&shell, &final_body);
    assert_eq!(
        shell.borrow().browser.note.as_ref().unwrap().note.folder_id,
        Some(destination)
    );

    window.close();
    wait_shell(
        &shell,
        "responsive shutdown drains accepted work",
        |shell| !shell.window.is_visible(),
    );
    assert!(shell.borrow().closing);
    assert!(shell.borrow().pending.is_empty());

    // A fresh worker must acquire the released locks and read exactly the
    // bytes/identity from disk, independently of the shell's RAM/index.
    let mut reopened = ready_bridge();
    let epoch = match request(
        &mut reopened,
        RequestScope::App,
        Command::OpenLibrary {
            path: library_path,
            mode: OpenMode::Existing,
        },
    ) {
        Reply::LibraryOpened(info, _) => info.epoch,
        _ => panic!("expected reopened synthetic library"),
    };
    let saved = match request(
        &mut reopened,
        RequestScope::Library(epoch),
        Command::GetNote {
            id: note_id,
            location: NoteLocationKind::Active,
        },
    ) {
        Reply::Note(note) => note,
        _ => panic!("expected durable synthetic note"),
    };
    assert_eq!(saved.note.id, note_id);
    assert_eq!(saved.note.body, final_body);
    assert_eq!(saved.note.folder_id, Some(destination));
    assert!(saved.note.pinned);
    assert!(matches!(
        request(&mut reopened, RequestScope::App, Command::Shutdown),
        Reply::Stopped
    ));
    eprintln!(
        "MVP-UI supplementary native Wayland edit/autosave/search/pin/move/trash/restore/shutdown smoke passed; real IME/GNOME/Orca gates remain separate"
    );
}

#[test]
#[ignore = "actual Wayland rendering, fresh XDG roots and screenshot output required"]
fn native_visual_layout_evidence() {
    let root = isolated_root();
    adw::init().unwrap();
    let context = gtk::glib::MainContext::default();
    let _owner = context.acquire().unwrap();
    gtk::Settings::default()
        .unwrap()
        .set_gtk_enable_animations(false);
    crate::i18n::set_locale(Locale::Vietnamese);
    let app = adw::Application::builder()
        .application_id("io.github.lehs_dev.rs_notes.VisualTest")
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(None::<&gtk::gio::Cancellable>).unwrap();

    // Seed only deterministic synthetic content through the real core API.
    // Startup then reads the same library on a fresh worker, as the app does.
    let mut seed = ready_bridge();
    let library = match request(
        &mut seed,
        RequestScope::App,
        Command::OpenLibrary {
            path: root.join("data/rs-notes/library"),
            mode: OpenMode::CreateEmpty,
        },
    ) {
        Reply::LibraryOpened(library, _) => library,
        _ => panic!("expected the synthetic visual library"),
    };
    let scope = RequestScope::Library(library.epoch);
    let mut folders = Vec::new();
    for name in ["Công việc", "Cá nhân", "Ý tưởng"] {
        let folder = match request(
            &mut seed,
            scope,
            Command::CreateFolder {
                parent: None,
                name: name.into(),
            },
        ) {
            Reply::FolderChanged(receipt) => receipt.value.id,
            _ => panic!("expected a synthetic folder"),
        };
        folders.push(folder);
    }
    assert!(matches!(
        request(
            &mut seed,
            scope,
            Command::CreateFolder {
                parent: Some(folders[0]),
                name: "Kế hoạch quý mới".into(),
            }
        ),
        Reply::FolderChanged(_)
    ));
    let main_body = "# Những ý tưởng cho tuần mới\n\nMột nơi yên tĩnh để ghi lại những điều quan trọng, sắp xếp suy nghĩ và bắt đầu viết.\n\n## Việc muốn hoàn thành\n\n- Dành một chút thời gian cho ý tưởng mới\n- Hoàn thiện bản phác thảo đầu tiên\n- Chia sẻ ghi chú với mọi người\n\n**Ghi nhớ:** không cần viết hoàn hảo ngay từ đầu. Cứ bắt đầu bằng một câu.\n";
    let notes = [
        (
            folders[1],
            "# Cuối tuần ở Đà Lạt\n\nTìm một quán cà phê yên tĩnh, đi bộ quanh hồ và mang theo một cuốn sách.\n",
        ),
        (
            folders[2],
            "# Những cuốn sách muốn đọc\n\nMột vài ý tưởng hay cho những buổi tối thư thả.\n",
        ),
        (
            folders[0],
            "# Ghi chú buổi họp\n\nThống nhất các việc ưu tiên và dành thêm thời gian cho trải nghiệm người dùng.\n",
        ),
        (folders[2], main_body),
    ];
    let mut main_note = None;
    for (folder, initial_body) in notes {
        match request(
            &mut seed,
            scope,
            Command::CreateNote {
                folder,
                initial_body: initial_body.into(),
            },
        ) {
            Reply::NoteChanged(receipt) => main_note = Some(receipt.value),
            _ => panic!("expected a synthetic note"),
        }
    }
    let main_note = main_note.unwrap();
    let note_id = main_note.note.id;
    assert!(matches!(
        request(
            &mut seed,
            scope,
            Command::SetPinned {
                id: note_id,
                expected: main_note.version,
                pinned: true,
            }
        ),
        Reply::NoteChanged(_)
    ));
    let settings = match request(
        &mut seed,
        RequestScope::App,
        Command::PatchSettings(SettingsPatch {
            editor_mode: Some(EditorMode::Rich),
            locale: Some(Locale::Vietnamese),
            theme: Some(Theme::Light),
            ..Default::default()
        }),
    ) {
        Reply::Settings(settings) => settings,
        _ => panic!("expected visual preferences"),
    };
    assert!(matches!(
        request(&mut seed, RequestScope::App, Command::Shutdown),
        Reply::Stopped
    ));
    drop(seed);

    let shell = present_shell(&app, ready_bridge(), settings);
    wait_shell(&shell, "load visual fixture notes", |shell| {
        shell.window.is_mapped()
            && shell.browser.catalog.is_some()
            && shell.latest_list.is_none()
            && shell.transition_id.is_none()
            && shell.rows.len() == 4
    });
    activate_note(&shell, note_id);
    wait_shell(&shell, "open populated Rich document", |shell| {
        settled(shell)
            && shell.text.is_editable()
            && shell.draft.as_ref().unwrap().mode() == EditorMode::Rich
    });
    assert_body(&shell, main_body);
    let window = shell.borrow().window.clone();
    window.set_default_size(1180, 760);
    wait_shell(&shell, "wide visual layout", |shell| {
        shell.window.width() >= 1100 && shell.browser.list_page.is_mapped()
    });
    screenshot(&shell, "01-wide-light.png");
    assert_toolbar_fits(&shell);
    assert_list_header(&shell.borrow().list, &tr("Pinned"));
    assert_list_header(&shell.borrow().list, &tr("Today"));
    assert!(
        !shell.borrow().find_entry.is_mapped(),
        "Find in note should be disclosed on request, not always consume writing space"
    );
    assert!(
        !shell.borrow().browser.sidebar_list.is_mapped(),
        "the default writing layout gives room to the list and document"
    );

    let sidebar = shell.borrow().browser.sidebar_toggle.clone();
    sidebar.emit_clicked();
    wait_shell(&shell, "show actual library pane", |shell| {
        shell.browser.sidebar_list.is_mapped()
            && shell.browser.split_view.sidebar().is_some_and(|sidebar| {
                shell
                    .browser
                    .list_page
                    .compute_bounds(&shell.window)
                    .is_some_and(|bounds| (bounds.x() - sidebar.width() as f32).abs() <= 1.0)
            })
    });
    screenshot(&shell, "02-library-light.png");
    assert_toolbar_fits(&shell);
    assert_list_header(&shell.borrow().browser.sidebar_list, &tr("Folders"));
    sidebar.emit_clicked();
    wait_shell(&shell, "return to two-pane writing", |shell| {
        !shell.browser.sidebar_list.is_mapped()
            && shell
                .browser
                .list_page
                .compute_bounds(&shell.window)
                .is_some_and(|bounds| bounds.x().abs() <= 1.0)
    });

    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    screenshot(&shell, "03-wide-dark.png");
    assert!(adw::StyleManager::default().is_dark());
    assert_body(&shell, main_body);
    window.set_default_size(620, 720);
    wait_shell(&shell, "compact visual editor", |shell| {
        shell.window.width() > 0
            && shell.window.width() < 700
            && shell.browser.editor_page.is_mapped()
            && !shell.browser.list_page.is_mapped()
    });
    screenshot(&shell, "04-compact-editor-dark.png");
    assert_eq!(
        window.width(),
        620,
        "compact layout must honor the requested width"
    );
    assert_eq!(window.height(), 720);
    assert_toolbar_fits(&shell);
    verify_menu(&shell, "format-menu", "08-format-menu-dark.png");
    verify_menu(&shell, "note-actions", "09-note-menu-dark.png");
    assert_body(&shell, main_body);
    let find = named_widget(window.upcast_ref(), "find-in-note")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    find.emit_clicked();
    wait_shell(&shell, "open Find only on request", |shell| {
        shell.find_bar.reveals_child() && shell.find_entry.is_mapped()
    });
    let find_entry = shell.borrow().find_entry.clone();
    find_entry.set_text("ý tưởng");
    wait_shell(&shell, "paint actual Find matches", |shell| {
        !shell.find_count.text().is_empty()
    });
    assert_body(&shell, main_body);
    find_entry.emit_by_name::<()>("stop-search", &[]);
    wait_shell(&shell, "SearchEntry stop-search closes Find", |shell| {
        !shell.find_bar.reveals_child()
            && !shell.find_entry.is_mapped()
            && shell.find_entry.text().is_empty()
            && shell.find_count.text().is_empty()
    });
    assert_body(&shell, main_body);
    assert!(!shell.borrow().draft.as_ref().unwrap().dirty());
    let back = shell.borrow().browser.back.clone();
    back.emit_clicked();
    wait_shell(&shell, "compact visual list", |shell| {
        shell.browser.list_page.is_mapped() && !shell.browser.editor_page.is_mapped()
    });
    screenshot(&shell, "05-compact-list-dark.png");
    assert_eq!(window.width(), 620);
    assert_list_header(&shell.borrow().list, &tr("Pinned"));
    assert_list_header(&shell.borrow().list, &tr("Today"));
    assert_body(&shell, main_body);

    activate_note(&shell, note_id);
    window.set_default_size(1180, 760);
    wait_shell(&shell, "restore visual editor", |shell| {
        settled(shell) && shell.window.width() >= 1100 && shell.text.is_mapped()
    });
    let mode = shell.borrow().mode_button.clone();
    mode.emit_clicked();
    wait_shell(&shell, "visual source mode preserves Markdown", |shell| {
        settled(shell) && shell.draft.as_ref().unwrap().mode() == EditorMode::Source
    });
    screenshot(&shell, "06-source-dark.png");
    assert_toolbar_fits(&shell);
    assert_body(&shell, main_body);
    window.close();
    wait_shell(&shell, "close visual fixture", |shell| {
        !shell.window.is_visible()
    });
    eprintln!(
        "Actual GTK visual evidence captured in Vietnamese, light/dark, wide/library/620px compact/Rich/Source views and native popovers; grouped headers, reachable menu actions and Find stop-search verified; real IME, Orca and portal acceptance remain separate"
    );
}

#[test]
#[ignore = "native Wayland display and fresh XDG roots required"]
fn native_rich_typing_keeps_committed_text() {
    let root = isolated_root();
    adw::init().unwrap();
    let context = gtk::glib::MainContext::default();
    let _owner = context.acquire().unwrap();
    crate::i18n::set_locale(Locale::English);
    let app = adw::Application::builder()
        .application_id("io.github.lehs_dev.rs_notes.RichInputTest")
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(None::<&gtk::gio::Cancellable>).unwrap();
    let mut bridge = ready_bridge();
    let settings = match request(&mut bridge, RequestScope::App, Command::GetSettings) {
        Reply::Settings(settings) => settings,
        _ => panic!("expected default preferences"),
    };
    assert_eq!(settings.editor_mode, EditorMode::Rich);
    let shell = present_shell(&app, bridge, settings);
    wait_shell(&shell, "bootstrap default Rich input fixture", |shell| {
        shell.window.is_mapped()
            && shell.browser.catalog.is_some()
            && shell.latest_list.is_none()
            && shell.transition_id.is_none()
    });
    let create = shell.borrow().new_note.clone();
    create.emit_clicked();
    wait_shell(&shell, "create a default Rich note", |shell| {
        settled(shell)
            && shell.text.is_editable()
            && shell.draft.as_ref().unwrap().mode() == EditorMode::Rich
    });
    let note_id = shell.borrow().draft.as_ref().unwrap().note();
    let text_view = shell.borrow().text.clone();
    let typed = "# Tiếng Việt 😀";
    let mut expected = String::new();
    for character in typed.chars() {
        // Use GtkTextView's actual action. GTK creates its insertion iterator
        // before begin-user-action on this path; a hand-built begin/insert/end
        // sequence would miss invalidation by a pending projection refresh.
        text_view.emit_insert_at_cursor(&character.to_string());
        expected.push(character);
        wait_shell(&shell, "render a committed Rich character", |shell| {
            !shell.render_pending && shell.native_action == 0
        });
        assert_rich_caret(&shell, &expected);
    }
    wait_shell(&shell, "autosave individual Rich keystrokes", settled);
    let before_history = shell.borrow().draft.as_ref().unwrap().body();
    let actions = shell.borrow().editor_actions.clone();
    click_label(&actions, &tr("Undo"));
    wait_shell(&shell, "undo committed Rich input", settled);
    assert_ne!(
        shell.borrow().draft.as_ref().unwrap().body(),
        before_history
    );
    click_label(&actions, &tr("Redo"));
    wait_shell(&shell, "redo committed Rich input", settled);
    assert_body(&shell, &before_history);
    assert_rich_caret(&shell, typed);

    // Native actions can arrive before an idle projection refresh. Do not
    // pre-check Shell::can_edit or create/repair GTK iterators in the fixture.
    // Exercise the same C action handler that owns insertion and user actions.
    for character in " abc".chars() {
        text_view.emit_insert_at_cursor(&character.to_string());
    }
    wait_shell(&shell, "autosave fast consecutive Rich actions", settled);
    let complete = format!("{typed} abc");
    assert_rich_caret(&shell, &complete);

    // GTK's deletion actions also obtain iterators before their buffer user
    // actions. Verify insertion followed immediately by both deletion paths.
    text_view.emit_insert_at_cursor("X");
    text_view.emit_backspace();
    text_view.emit_insert_at_cursor("YZ");
    text_view.emit_delete_from_cursor(gtk::DeleteType::Chars, -1);
    text_view.emit_backspace();
    wait_shell(
        &shell,
        "autosave consecutive insertion and deletion actions",
        settled,
    );
    assert_rich_caret(&shell, &complete);

    // Enter must leave the caret in the new paragraph, including when the next
    // committed text arrives before an idle render. Repeat Enter to retain an
    // intentionally empty paragraph rather than joining the previous text.
    text_view.emit_insert_at_cursor("\n");
    text_view.emit_insert_at_cursor("Dòng thứ hai");
    wait_shell(&shell, "autosave text after Enter", settled);
    let two_paragraphs = format!("{complete}\nDòng thứ hai");
    assert_rich_caret(&shell, &two_paragraphs);
    text_view.emit_insert_at_cursor("\n");
    text_view.emit_insert_at_cursor("\n");
    text_view.emit_insert_at_cursor("Dòng thứ tư");
    wait_shell(&shell, "autosave text after repeated Enter", settled);
    let paragraphs = format!("{two_paragraphs}\n\nDòng thứ tư");
    assert_rich_caret(&shell, &paragraphs);
    let canonical = shell.borrow().draft.as_ref().unwrap().body();
    click_label(&actions, &tr("Undo"));
    wait_shell(&shell, "undo text following repeated Enter", settled);
    assert_ne!(shell.borrow().draft.as_ref().unwrap().body(), canonical);
    click_label(&actions, &tr("Redo"));
    wait_shell(&shell, "redo text following repeated Enter", settled);
    assert_body(&shell, &canonical);
    assert_rich_caret(&shell, &paragraphs);

    // GTK's IM commit replaces selections longer than one character using
    // two outer user-action groups, with no idle between deletion and insert.
    // Observe the real IMContext through public controller APIs when the
    // compositor supplies the pointer timestamp that GTK's handler requires.
    let controllers = text_view.observe_controllers();
    let contexts = (0..controllers.n_items())
        .filter_map(|index| controllers.item(index))
        .filter_map(|controller| controller.downcast::<gtk::EventControllerKey>().ok())
        .filter_map(|controller| controller.im_context())
        .collect::<Vec<_>>();
    assert_eq!(
        contexts.len(),
        1,
        "editable TextView has its native IMContext"
    );
    let prefix = format!("{two_paragraphs}\n\n");
    let replacement = "Một đoạn mới 😀";
    let buffer = text_view.buffer();
    buffer.select_range(
        &buffer.iter_at_offset(i32::try_from(paragraphs.chars().count()).unwrap()),
        &buffer.iter_at_offset(i32::try_from(prefix.chars().count()).unwrap()),
    );
    assert!(buffer.has_selection());
    let groups = Rc::new(RefCell::new(Vec::new()));
    let observed = groups.clone();
    let begin = buffer.connect_begin_user_action(move |_| observed.borrow_mut().push("begin"));
    let observed = groups.clone();
    let end = buffer.connect_end_user_action(move |_| observed.borrow_mut().push("end"));
    let has_pointer = text_view
        .display()
        .default_seat()
        .and_then(|seat| seat.pointer())
        .is_some();
    if has_pointer {
        contexts[0].emit_by_name::<()>("commit", &[&replacement]);
        eprintln!(
            "Selection replacement exercised the actual GtkTextView IMContext commit handler"
        );
    } else {
        // A headless compositor may have no input seat. Mirror the documented
        // GTK commit grouping with genuine interactive buffer operations; do
        // not claim this fallback exercises an IMContext or composition engine.
        buffer.begin_user_action();
        assert!(buffer.delete_selection(true, true));
        buffer.end_user_action();
        buffer.begin_user_action();
        assert!(buffer.insert_interactive_at_cursor(replacement, true));
        buffer.end_user_action();
        eprintln!(
            "No compositor pointer: selection replacement exercised explicit native split user-action groups, not an IMContext"
        );
    }
    buffer.disconnect(begin);
    buffer.disconnect(end);
    assert_eq!(&*groups.borrow(), &["begin", "end", "begin", "end"]);
    wait_shell(
        &shell,
        "autosave split-group selection replacement",
        settled,
    );
    assert_rich_caret(&shell, &format!("{prefix}{replacement}"));
    let canonical = shell.borrow().draft.as_ref().unwrap().body();
    if env::var_os("RS_NOTES_SCREENSHOT_DIR").is_some() {
        screenshot(&shell, "07-rich-typing.png");
    }
    refused_checkbox_replacement_is_retained(&shell);
    assert_body(&shell, &canonical);
    assert_rich_caret(&shell, &format!("{prefix}{replacement}"));
    let window = shell.borrow().window.clone();
    window.close();
    wait_shell(&shell, "close the Rich input fixture", |shell| {
        !shell.window.is_visible()
    });
    let mut reopened = ready_bridge();
    let epoch = match request(
        &mut reopened,
        RequestScope::App,
        Command::OpenLibrary {
            path: root.join("data/rs-notes/library"),
            mode: OpenMode::Existing,
        },
    ) {
        Reply::LibraryOpened(library, _) => library.epoch,
        _ => panic!("expected reopened Rich input library"),
    };
    match request(
        &mut reopened,
        RequestScope::Library(epoch),
        Command::GetNote {
            id: note_id,
            location: NoteLocationKind::Active,
        },
    ) {
        Reply::Note(note) => assert_eq!(note.note.body, canonical),
        _ => panic!("expected durable Rich input note"),
    }
    assert!(matches!(
        request(&mut reopened, RequestScope::App, Command::Shutdown),
        Reply::Stopped
    ));
    eprintln!(
        "Default Rich actual TextView insertion/deletion actions, per-character/burst Unicode, Enter/repeated Enter, split-group selection replacement, caret placement, autosave, undo/redo and exact close/reopen bytes passed; this is committed input, not an IME preedit simulation"
    );
}

fn assert_rich_caret(shell: &Rc<RefCell<Shell>>, authored: &str) {
    let shell = shell.borrow();
    assert!(shell.rejected_input.is_none());
    assert!(shell.text.is_editable());
    let snapshot = shell.draft.as_ref().unwrap().editor_snapshot();
    assert_eq!(snapshot.mode, EditorMode::Rich);
    // The parser adds one generated terminal paragraph delimiter. It is part
    // of the projection, while the insertion caret stays before that delimiter.
    let projected = format!("{authored}\n");
    assert_eq!(crate::editor::visible(&snapshot), projected);
    assert_eq!(snapshot.selection.anchor, authored.len());
    assert_eq!(snapshot.selection.focus, authored.len());
    let buffer = shell.text.buffer();
    assert_eq!(
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
        projected
    );
    assert_eq!(
        buffer.cursor_position(),
        i32::try_from(authored.chars().count()).unwrap()
    );
}

fn refused_checkbox_replacement_is_retained(shell: &Rc<RefCell<Shell>>) {
    let original = shell.borrow().draft.as_ref().unwrap().body();
    let formatting = shell.borrow().format_actions.clone();
    click_label(&formatting, &tr("Checklist"));
    wait_shell(
        shell,
        "render a real checkbox before refusal coverage",
        settled,
    );
    let canonical = shell.borrow().draft.as_ref().unwrap().body();
    assert_ne!(canonical, original);
    let buffer = shell.borrow().text.buffer();
    assert!(
        (0..buffer.char_count())
            .any(|offset| buffer.iter_at_offset(offset).child_anchor().is_some()),
        "refusal must involve an actual native checkbox anchor"
    );
    let existing = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
    buffer.select_range(&buffer.end_iter(), &buffer.start_iter());
    let replacement = "Đoạn nhập chưa áp dụng 🧭";
    buffer.begin_user_action();
    buffer.delete_selection(true, true);
    buffer.end_user_action();
    // No idle/preflight between these groups: the rejected deletion must not
    // authorize the insertion half of the same native replacement.
    buffer.begin_user_action();
    buffer.insert_interactive_at_cursor(replacement, true);
    buffer.end_user_action();
    spin("retain refused checkbox selection replacement", || {
        let shell = shell.borrow();
        assert!(!shell.failed);
        assert_eq!(shell.draft.as_ref().unwrap().body(), canonical);
        !shell.render_pending
            && shell.native_action == 0
            && shell.rejected_input.is_some()
            && !shell.text.is_editable()
    });
    let retained = shell.borrow().rejected_input.clone().unwrap();
    assert!(retained.contains(existing.as_str()));
    assert!(retained.contains(replacement));

    // Only explicit native dialog responses may resolve retained input. Keep
    // must preserve it exactly; Copy and continue must supply exactly that text.
    let review = shell.borrow().browser.copy_rejected.clone();
    review.emit_clicked();
    let dialog = retained_input_dialog(shell);
    choose_response(&dialog, "keep");
    spin("keep retained text after closing its review", || {
        let shell = shell.borrow();
        !shell.browser.dialog_pending && shell.window.visible_dialog().is_none()
    });
    assert_eq!(
        shell.borrow().rejected_input.as_deref(),
        Some(retained.as_str())
    );
    assert_body(shell, &canonical);
    review.emit_clicked();
    let dialog = retained_input_dialog(shell);
    choose_response(&dialog, "copy");
    wait_shell(
        shell,
        "explicitly copy retained text and continue",
        |shell| {
            settled(shell)
                && shell.text.is_editable()
                && !shell.browser.dialog_pending
                && shell.window.visible_dialog().is_none()
        },
    );
    assert_body(shell, &canonical);
    let copied = Rc::new(RefCell::new(None));
    let observed = copied.clone();
    shell
        .borrow()
        .text
        .clipboard()
        .read_text_async(None::<&gtk::gio::Cancellable>, move |result| {
            *observed.borrow_mut() = Some(result)
        });
    spin("read explicitly copied retained text", || {
        copied.borrow().is_some()
    });
    assert_eq!(
        copied.borrow_mut().take().unwrap().unwrap().as_deref(),
        Some(retained.as_str())
    );

    // The refused replacement and its review must not create editor history.
    // Undo therefore removes only the deliberate checklist formatting above.
    let actions = shell.borrow().editor_actions.clone();
    click_label(&actions, &tr("Undo"));
    wait_shell(shell, "restore the note after refusal coverage", settled);
    assert_body(shell, &original);
    eprintln!(
        "Refused checkbox replacement retained all input across split groups; Keep preserved it and explicit Copy and continue supplied the exact text without changing canonical history"
    );
}

fn retained_input_dialog(shell: &Rc<RefCell<Shell>>) -> adw::AlertDialog {
    spin("show native retained-text review", || {
        let shell = shell.borrow();
        assert!(shell.rejected_input.is_some());
        shell.browser.dialog_pending
            && shell
                .window
                .visible_dialog()
                .is_some_and(|dialog| dialog.is_mapped())
    });
    shell
        .borrow()
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .expect("expected the real retained-text review dialog")
}
