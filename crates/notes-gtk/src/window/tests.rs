// SPDX-License-Identifier: GPL-3.0-or-later
//! Supplementary native GTK/Wayland integration, using synthetic data only.
//! This does not replace real Vietnamese IME, GNOME clipboard or Orca checks.

use super::*;
use std::{env, fs, os::unix::fs::DirBuilderExt, thread};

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
}

fn matching_buttons(root: &gtk::Widget, text: &str, found: &mut Vec<gtk::Button>) {
    if let Some(button) = root.downcast_ref::<gtk::Button>()
        && button.label().as_deref() == Some(text)
    {
        found.push(button.clone());
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        matching_buttons(&widget, text, found);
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
    let replaced = original.replacen("Việt", "ngôn ngữ", 1);
    assert_body(&shell, &replaced);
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
