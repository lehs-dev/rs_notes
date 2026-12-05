// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let base = std::env::var_os("RS_NOTES_FS_TEST_ROOT")
            .map_or_else(std::env::temp_dir, PathBuf::from);
        let root = base.join(format!(
            "rs-notes-runtime-{}",
            OperationId::generate().unwrap()
        ));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        for name in ["data", "config", "state", "cache", "library", "other"] {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(root.join(name))
                .unwrap();
        }
        Self(root)
    }
    fn paths(&self) -> XdgPaths {
        XdgPaths {
            data: self.0.join("data"),
            config: self.0.join("config"),
            state: self.0.join("state"),
            cache: self.0.join("cache"),
        }
    }
    fn start(&self) -> CoreConnection {
        start_with_paths(CoreConfig::default(), self.paths()).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn submit(connection: &CoreConnection, id: u64, scope: RequestScope, command: Command) {
    connection
        .handle
        .try_submit(Request {
            id: RequestId::new(id),
            scope,
            command,
        })
        .unwrap();
}

fn result(connection: &mut CoreConnection, id: u64) -> Result<Reply, CoreError> {
    loop {
        if let CoreMessage::Completed(completion) = connection.messages.recv().unwrap() {
            assert_eq!(completion.id, RequestId::new(id));
            return completion.outcome;
        }
    }
}

fn open(connection: &mut CoreConnection, id: u64, path: &Path, mode: OpenMode) -> LibraryInfo {
    submit(
        connection,
        id,
        RequestScope::App,
        Command::OpenLibrary {
            path: path.to_owned(),
            mode,
        },
    );
    match result(connection, id).unwrap() {
        Reply::LibraryOpened(info, _) => info,
        _ => panic!("expected opened library"),
    }
}

#[test]
fn actual_worker_dispatch_epoch_tokens_shutdown_and_lock_release() {
    let fixture = Fixture::new();
    let mut connection = fixture.start();
    let duplicate = start_with_paths(CoreConfig::default(), fixture.paths());
    assert!(matches!(duplicate, Err(error) if error.error.code == ErrorCode::LibraryLocked));
    let library = fixture.0.join("library");
    let info = open(&mut connection, 1, &library, OpenMode::CreateEmpty);
    let scope = RequestScope::Library(info.epoch);
    submit(
        &connection,
        2,
        scope,
        Command::CreateNote {
            folder: info.default_folder_id,
            initial_body: "hello".into(),
        },
    );
    let note = match result(&mut connection, 2).unwrap() {
        Reply::NoteChanged(receipt) => receipt.value,
        _ => panic!("expected note"),
    };
    let path = fixture.0.join("export.md");
    fs::write(&path, b"original").unwrap();
    submit(
        &connection,
        3,
        RequestScope::App,
        Command::InspectExportDestination { path: path.clone() },
    );
    let token = match result(&mut connection, 3).unwrap() {
        Reply::ExportDestination(value) => value.overwrite_token.unwrap(),
        _ => panic!("expected destination"),
    };
    fs::write(&path, b"changed").unwrap();
    for id in [4, 5] {
        submit(
            &connection,
            id,
            scope,
            Command::ExportMarkdown {
                id: note.note.id,
                expected: note.version.clone(),
                destination: path.clone(),
                include_metadata: false,
                overwrite: ExportPolicy::ConfirmedOverwrite(token.clone()),
            },
        );
        assert!(
            matches!(result(&mut connection, id), Err(error) if error.code == ErrorCode::ConfirmationStale)
        );
    }
    assert_eq!(fs::read(&path).unwrap(), b"changed");
    let new = open(
        &mut connection,
        6,
        &fixture.0.join("other"),
        OpenMode::CreateEmpty,
    );
    assert_ne!(new.epoch, info.epoch);
    submit(
        &connection,
        7,
        scope,
        Command::CreateNote {
            folder: info.default_folder_id,
            initial_body: "must not write".into(),
        },
    );
    assert!(
        matches!(result(&mut connection, 7), Err(error) if error.code == ErrorCode::StaleEpoch && error.effect == Effect::NoChange)
    );
    submit(&connection, 8, RequestScope::App, Command::Shutdown);
    assert!(matches!(result(&mut connection, 8), Ok(Reply::Stopped)));
    assert_eq!(
        connection.handle.try_submit(Request {
            id: RequestId::new(9),
            scope: RequestScope::App,
            command: Command::GetSettings
        }),
        Err(SubmitError::Closed)
    );
    let mut reopened = fixture.start();
    let reopened_info = open(&mut reopened, 1, &library, OpenMode::Existing);
    submit(
        &reopened,
        2,
        RequestScope::Library(reopened_info.epoch),
        Command::GetCatalog,
    );
    assert!(
        matches!(result(&mut reopened, 2), Ok(Reply::Catalog(catalog)) if catalog.active_total == 1)
    );
    submit(&reopened, 3, RequestScope::App, Command::Shutdown);
    assert!(matches!(result(&mut reopened, 3), Ok(Reply::Stopped)));
}
