// SPDX-License-Identifier: GPL-3.0-or-later
//! Run the actual bridge and core against a disposable XDG environment.
//! No GTK initialization or mutation of the parent process environment.

use crate::{
    bridge::{Bridge, Notice},
    state::draft::{Draft, RecoveryStatus, SaveStatus},
};
use notes_core::api::*;
use std::{
    collections::VecDeque,
    env, fs,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    process::Command as Process,
    thread,
    time::{Duration, Instant},
};

const MARKER: &[u8] = b"RS Notes CORE011 coordinator synthetic fixture\n";

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let base = env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from);
        let path = base.join(format!(
            "rs-notes-gtk-coordinator-{}",
            OperationId::generate().unwrap()
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        fs::write(path.join(".fixture"), MARKER).unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(path.join("library"))
            .unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn real_bridge_coordinator_protocol_in_isolated_process() {
    let fixture = Fixture::new();
    let status = Process::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "coordinator_tests::probe",
            "--ignored",
            "--nocapture",
        ])
        .env("RS_NOTES_GTK_COORDINATOR_ROOT", &fixture.0)
        .env("HOME", &fixture.0)
        .env("XDG_CONFIG_HOME", fixture.0.join("config"))
        .env("XDG_STATE_HOME", fixture.0.join("state"))
        .env("XDG_DATA_HOME", fixture.0.join("data"))
        .env("XDG_CACHE_HOME", fixture.0.join("cache"))
        .status()
        .unwrap();
    assert!(status.success());
}

struct Driver {
    bridge: Bridge,
    completions: VecDeque<Completion>,
}

impl Driver {
    fn start() -> Self {
        let mut bridge = Bridge::start().unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if bridge.poll().into_iter().any(|notice| match notice {
                Notice::Ready => true,
                Notice::Failed(code) => panic!("startup failed: {code:?}"),
                _ => false,
            }) {
                break;
            }
            assert!(Instant::now() < deadline, "bridge startup timeout");
            thread::sleep(Duration::from_millis(2));
        }
        Self {
            bridge,
            completions: VecDeque::new(),
        }
    }

    fn submit(&mut self, scope: RequestScope, command: Command) -> RequestId {
        self.bridge.submit(scope, command).unwrap()
    }

    fn take(&mut self, id: RequestId) -> Completion {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(index) = self
                .completions
                .iter()
                .position(|completion| completion.id == id)
            {
                return self.completions.remove(index).unwrap();
            }
            for notice in self.bridge.poll() {
                match notice {
                    Notice::Message(message) => {
                        if let CoreMessage::Completed(completion) = *message {
                            self.completions.push_back(completion);
                        }
                    }
                    Notice::Failed(code) => panic!("worker failed: {code:?}"),
                    _ => {}
                }
            }
            assert!(Instant::now() < deadline, "completion timeout");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn request(&mut self, scope: RequestScope, command: Command) -> Reply {
        let id = self.submit(scope, command);
        self.take(id).outcome.unwrap()
    }

    fn tick(&mut self, draft: &mut Draft, now: Instant, force: bool) -> Vec<(RequestId, Command)> {
        let mut admitted = Vec::new();
        draft.tick(now, force, |scope, command| {
            let id = self.bridge.submit(scope, command.clone())?;
            admitted.push((id, command));
            Ok(id)
        });
        admitted
    }

    fn apply(&mut self, draft: &mut Draft, commands: &[(RequestId, Command)]) {
        for (id, _) in commands {
            let completion = self.take(*id);
            assert!(completion.outcome.is_ok());
            assert!(draft.complete(&completion));
        }
    }
}

fn edit(draft: &mut Draft, replacement: &str, now: Instant) {
    let body = draft.body();
    draft
        .committed_replace(
            &body,
            0,
            i32::try_from(body.chars().count()).unwrap(),
            replacement,
            now,
        )
        .unwrap();
}

fn get_note(driver: &mut Driver, scope: RequestScope, id: NoteId) -> VersionedNote {
    match driver.request(
        scope,
        Command::GetNote {
            id,
            location: NoteLocationKind::Active,
        },
    ) {
        Reply::Note(note) => note,
        _ => panic!("expected note"),
    }
}

/// Pin and move change the optimistic token, not the editor transaction
/// history. Exercise the real worker receipts instead of forged versions.
fn metadata_changes_preserve_editor(driver: &mut Driver, info: &LibraryInfo) {
    let scope = RequestScope::Library(info.epoch);
    let original = "# Tiếng Việt\r\n\r\n😀 unchanged source\r\n";
    let note = match driver.request(
        scope,
        Command::CreateNote {
            folder: info.default_folder_id,
            initial_body: original.into(),
        },
    ) {
        Reply::NoteChanged(receipt) => receipt.value,
        _ => panic!("expected created note"),
    };
    let id = note.note.id;
    let revision = note.version.revision();
    let mut draft = Draft::open_with_mode(info.id, info.epoch, note, EditorMode::Rich).unwrap();
    assert_eq!(draft.mode(), EditorMode::Rich);
    draft.set_mode(EditorMode::Source, 0, 0).unwrap();
    draft.set_mode(EditorMode::Rich, 0, 0).unwrap();
    assert!(!draft.dirty());
    assert!(driver.tick(&mut draft, Instant::now(), true).is_empty());
    assert_eq!(draft.body(), original);
    assert_eq!(get_note(driver, scope, id).version.revision(), revision);

    draft.set_mode(EditorMode::Source, 0, 0).unwrap();
    let edited = "# Tiếng Việt\r\n\r\n😀 edited safely\r\n";
    edit(&mut draft, edited, Instant::now());
    let before_save = get_note(driver, scope, id);
    assert_eq!(
        draft.adopt_note_update(&before_save),
        Err(ErrorCode::RevisionConflict)
    );
    let commands = driver.tick(&mut draft, Instant::now(), true);
    driver.apply(&mut draft, &commands);
    assert!(draft.ready_to_leave());
    let session = draft.session();
    let generation = draft.editor_snapshot().generation;

    let pinned = match driver.request(
        scope,
        Command::SetPinned {
            id,
            expected: draft.live_snapshot().expected,
            pinned: true,
        },
    ) {
        Reply::NoteChanged(receipt) => receipt.value,
        _ => panic!("expected pinned note"),
    };
    draft.adopt_note_update(&pinned).unwrap();
    let destination = match driver.request(
        scope,
        Command::CreateFolder {
            parent: None,
            name: "Metadata history fixture".into(),
        },
    ) {
        Reply::FolderChanged(receipt) => receipt.value.id,
        _ => panic!("expected destination folder"),
    };
    let moved = match driver.request(
        scope,
        Command::MoveNote {
            id,
            expected: draft.live_snapshot().expected,
            destination,
        },
    ) {
        Reply::NoteChanged(receipt) => receipt.value,
        _ => panic!("expected moved note"),
    };
    draft.adopt_note_update(&moved).unwrap();
    assert_eq!(draft.session(), session);
    assert_eq!(draft.editor_snapshot().generation, generation);
    assert_eq!(draft.live_snapshot().expected, moved.version);
    assert_eq!(draft.body(), edited);
    assert!(draft.editor_snapshot().can_undo);
    let mut incorrect = moved.clone();
    incorrect.note.body.clear();
    assert_eq!(
        draft.adopt_note_update(&incorrect),
        Err(ErrorCode::RevisionConflict)
    );
    assert_eq!(draft.body(), edited);
    draft.history(false, Instant::now()).unwrap();
    assert_eq!(draft.body(), original);
    assert!(draft.dirty());
    draft.history(true, Instant::now()).unwrap();
    assert_eq!(draft.body(), edited);
    let commands = driver.tick(&mut draft, Instant::now(), true);
    driver.apply(&mut draft, &commands);
    assert!(draft.ready_to_leave());
    let persisted = get_note(driver, scope, id);
    assert_eq!(persisted.note.body, edited);
    assert!(persisted.note.pinned);
    assert_eq!(persisted.note.folder_id, Some(destination));

    let source_only = "[label][ref]\n\n[ref]: https://example.test\n";
    let note = match driver.request(
        scope,
        Command::CreateNote {
            folder: info.default_folder_id,
            initial_body: source_only.into(),
        },
    ) {
        Reply::NoteChanged(receipt) => receipt.value,
        _ => panic!("expected source note"),
    };
    let draft = Draft::open_with_mode(info.id, info.epoch, note, EditorMode::Rich).unwrap();
    assert_eq!(draft.mode(), EditorMode::Source);
    assert_eq!(draft.body(), source_only);
    assert!(!draft.dirty());
}

#[test]
#[ignore = "child-only real core bridge fixture; parent provides private XDG roots"]
fn probe() {
    let root =
        PathBuf::from(env::var_os("RS_NOTES_GTK_COORDINATOR_ROOT").expect("synthetic fixture"));
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("rs-notes-gtk-coordinator-")
    );
    assert_eq!(fs::read(root.join(".fixture")).unwrap(), MARKER);
    assert_eq!(env::var_os("HOME").unwrap(), root.as_os_str());
    let mut driver = Driver::start();
    let info = match driver.request(
        RequestScope::App,
        Command::OpenLibrary {
            path: root.join("library"),
            mode: OpenMode::CreateEmpty,
        },
    ) {
        Reply::LibraryOpened(info, _) => info,
        _ => panic!("expected library"),
    };
    let scope = RequestScope::Library(info.epoch);
    let note = match driver.request(
        scope,
        Command::CreateNote {
            folder: info.default_folder_id,
            initial_body: "ađ😀\r\n".into(),
        },
    ) {
        Reply::NoteChanged(receipt) => receipt.value,
        _ => panic!("expected note"),
    };
    let id = note.note.id;
    let t = Instant::now();
    let mut draft = Draft::open(info.id, info.epoch, note).unwrap();
    draft
        .committed_replace("ađ😀\r\n", 5, 5, "first", t)
        .unwrap();
    assert_eq!(draft.body(), "ađ😀\r\nfirst");
    assert!(
        driver
            .tick(&mut draft, t + Duration::from_millis(100), false)
            .is_empty()
    );
    draft.tick(t + Duration::from_millis(250), false, |_, _| {
        Err(SubmitError::QueueFull)
    });
    assert_eq!(draft.recovery_status(), RecoveryStatus::Pending);
    let recovery = driver.tick(&mut draft, t + Duration::from_millis(250), false);
    assert!(matches!(
        recovery.as_slice(),
        [(_, Command::SaveRecoveryDraft { .. })]
    ));
    let save = driver.tick(&mut draft, t + Duration::from_millis(500), false);
    assert!(matches!(save.as_slice(), [(_, Command::SaveBody(_))]));
    edit(&mut draft, "newest\r\n😀", t + Duration::from_millis(501));
    assert!(
        driver
            .tick(&mut draft, t + Duration::from_secs(1), false)
            .is_empty()
    );
    let mut stale = driver.take(recovery[0].0);
    let actual = stale.clone();
    stale.request_scope = RequestScope::Library(info.epoch.checked_next().unwrap());
    assert!(!draft.complete(&stale));
    assert!(draft.complete(&actual));
    assert_eq!(draft.save_status(), SaveStatus::Saving);
    let receipt = driver.take(save[0].0);
    let version = match &receipt.outcome {
        Ok(Reply::BodySaved(value)) => value.value.version.clone(),
        _ => panic!("expected durable save"),
    };
    assert!(draft.complete(&receipt));
    assert_eq!(draft.save_status(), SaveStatus::Dirty);
    let next = driver.tick(&mut draft, t + Duration::from_secs(2), true);
    assert_eq!(next.len(), 2);
    assert!(next.iter().any(|(_, command)| matches!(command, Command::SaveBody(request) if request.expected == version && request.body == "newest\r\n😀")));
    driver.apply(&mut draft, &next);
    assert!(draft.ready_to_leave());
    assert_eq!(get_note(&mut driver, scope, id).note.body, "newest\r\n😀");

    // Explicit recovery failure is independent of a later durable save.
    edit(
        &mut draft,
        "save despite snapshot error",
        t + Duration::from_secs(3),
    );
    let fake_id = RequestId::new(10000);
    draft.tick(t + Duration::from_secs(4), true, |_, command| {
        if matches!(command, Command::SaveRecoveryDraft { .. }) {
            Ok(fake_id)
        } else {
            Err(SubmitError::QueueFull)
        }
    });
    assert!(draft.complete(&Completion {
        id: fake_id,
        request_scope: scope,
        outcome: Err(CoreError {
            code: ErrorCode::DiskFull,
            effect: Effect::NoChange,
            context: Default::default(),
            recovery: RecoveryHint::RetryAfterCheck,
        }),
    }));
    assert_eq!(
        draft.recovery_status(),
        RecoveryStatus::Failed(ErrorCode::DiskFull)
    );
    let next = driver.tick(&mut draft, t + Duration::from_secs(4), true);
    assert!(matches!(next.as_slice(), [(_, Command::SaveBody(_))]));
    driver.apply(&mut draft, &next);
    assert!(draft.ready_to_leave());
    assert_eq!(
        get_note(&mut driver, scope, id).note.body,
        "save despite snapshot error"
    );

    // Persist one historical stream but leave its authoritative note intact.
    let note = get_note(&mut driver, scope, id);
    let mut historical = Draft::open(info.id, info.epoch, note.clone()).unwrap();
    edit(
        &mut historical,
        "recover explicitly\r\n",
        t + Duration::from_secs(5),
    );
    let commands = driver.tick(&mut historical, t + Duration::from_millis(5250), false);
    assert!(matches!(
        commands.as_slice(),
        [(_, Command::SaveRecoveryDraft { .. })]
    ));
    driver.apply(&mut historical, &commands);
    let summary = match driver.request(RequestScope::App, Command::ListRecoveryDrafts) {
        Reply::RecoverySummaries { entries, .. } => entries
            .into_iter()
            .find(|entry| entry.key.session_id == historical.live_snapshot().session_id)
            .unwrap(),
        _ => panic!("expected summaries"),
    };
    let recovered = match driver.request(
        RequestScope::App,
        Command::GetRecoveryDraft {
            key: summary.key,
            expected: summary.version.clone(),
        },
    ) {
        Reply::RecoveryDraft(draft) => draft,
        _ => panic!("expected recovery"),
    };
    let mut resumed = Draft::open(info.id, info.epoch, note).unwrap();
    resumed
        .recover(&recovered, t + Duration::from_secs(6))
        .unwrap();
    assert_eq!(resumed.save_status(), SaveStatus::Recovered);
    resumed.tick(t + Duration::from_secs(8), true, |_, command| {
        assert!(matches!(command, Command::SaveRecoveryDraft { .. }));
        Err(SubmitError::QueueFull)
    });
    assert_eq!(
        get_note(&mut driver, scope, id).note.body,
        "save despite snapshot error"
    );
    resumed.retry();
    let commands = driver.tick(&mut resumed, t + Duration::from_secs(8), true);
    driver.apply(&mut resumed, &commands);
    assert!(resumed.ready_to_leave());
    assert_eq!(get_note(&mut driver, scope, id).note.body, recovered.body);
    assert!(
        matches!(driver.request(RequestScope::App, Command::ListRecoveryDrafts), Reply::RecoverySummaries { entries, .. } if entries.iter().any(|entry| entry.key == summary.key && entry.version == summary.version))
    );

    edit(
        &mut resumed,
        "retained after worker loss",
        t + Duration::from_secs(9),
    );
    resumed.worker_failed();
    assert_eq!(resumed.save_status(), SaveStatus::WorkerFailed);
    assert_eq!(resumed.body(), "retained after worker loss");
    resumed.tick(t + Duration::from_secs(10), true, |_, _| {
        panic!("dead worker must not submit")
    });
    metadata_changes_preserve_editor(&mut driver, &info);
    assert!(matches!(
        driver.request(RequestScope::App, Command::Shutdown),
        Reply::Stopped
    ));
    eprintln!(
        "CORE011 bridge/coordinator stale scope, queue retry, newer edit, recovery hold and worker-loss retention verified"
    );
}
