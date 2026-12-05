// SPDX-License-Identifier: GPL-3.0-or-later
//! Worker-side composition fixtures, including an injected search failure.
//! Concrete infrastructure is imported only here, not by services.

use crate::{
    api::*,
    ports::{
        search::{IndexBinding, IndexChange, SearchIndexPort},
        storage::ExportAuthorization,
    },
    search::fts::FtsIndex,
    services::lifecycle::Lifecycle,
    storage::{
        filesystem::FilesystemStorage,
        index_cache::FsIndexCache,
        paths::{Dir, XdgPaths},
    },
};
use std::{env, fs, os::unix::fs::DirBuilderExt, path::PathBuf};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let base = env::var_os("RS_NOTES_FS_TEST_ROOT").map_or_else(env::temp_dir, PathBuf::from);
        let path = base.join(format!(
            "rs-notes-lifecycle-{}",
            OperationId::generate().unwrap()
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        for name in [
            "config", "state", "data", "cache", "library", "other", "external",
        ] {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(path.join(name))
                .unwrap();
        }
        Self(path)
    }

    fn service(&self, index: Box<dyn SearchIndexPort>) -> Lifecycle {
        let paths = XdgPaths {
            data: self.0.join("data"),
            config: self.0.join("config"),
            state: self.0.join("state"),
            cache: self.0.join("cache"),
        };
        let storage = FilesystemStorage::new(
            Dir::open_root(&paths.config).unwrap(),
            &Dir::open_root(&paths.state).unwrap(),
            paths,
            [],
        )
        .unwrap();
        Lifecycle::new(Box::new(storage), index)
    }

    fn indexed_service(&self) -> Lifecycle {
        let cache_path = self.0.join("cache");
        let cache = FsIndexCache::new(Dir::open_root(&cache_path).unwrap(), &cache_path).unwrap();
        self.service(Box::new(FtsIndex::with_cache(Box::new(cache))))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn now() -> Timestamp {
    "2026-12-05T00:00:00Z".parse().unwrap()
}

fn query(text: &str) -> SearchQuery {
    SearchQuery {
        text: text.into(),
        scope: ListScope::AllActive,
        generation: QueryGeneration::new(1),
    }
}

fn save(note: &VersionedNote, text: &str) -> SaveBodyRequest {
    SaveBodyRequest {
        id: note.note.id,
        expected: note.version.clone(),
        session_id: EditorSessionId::generate().unwrap(),
        generation: DraftGeneration::new(2),
        recovery_id: Some(RecoveryId::generate().unwrap()),
        body: text.into(),
    }
}

#[derive(Default)]
struct FailingIndex {
    active: bool,
    activated: bool,
}

fn index_failure() -> CoreError {
    CoreError {
        code: ErrorCode::IndexUnavailable,
        effect: Effect::NoChange,
        context: Default::default(),
        recovery: RecoveryHint::RebuildIndex,
    }
}

impl SearchIndexPort for FailingIndex {
    fn activate(
        &mut self,
        _: IndexBinding,
        _: CatalogGeneration,
        _: &[VersionedNote],
    ) -> Result<(), CoreError> {
        if self.activated {
            return Err(index_failure());
        }
        self.activated = true;
        self.active = true;
        Ok(())
    }

    fn rebuild(
        &mut self,
        _: IndexBinding,
        _: CatalogGeneration,
        _: CatalogGeneration,
        _: &[VersionedNote],
    ) -> Result<(), CoreError> {
        Err(index_failure())
    }

    fn apply(
        &mut self,
        _: CatalogGeneration,
        _: CatalogGeneration,
        _: &[IndexChange<'_>],
    ) -> Result<(), CoreError> {
        self.active = false;
        Err(index_failure())
    }

    fn status(&self, _: CatalogGeneration) -> IndexStatus {
        if self.active {
            IndexStatus::Ready
        } else {
            IndexStatus::Unavailable
        }
    }

    fn query(&self, _: CatalogGeneration, _: &SearchQuery) -> Result<SearchResults, CoreError> {
        Err(index_failure())
    }
}

#[test]
fn durable_save_receipt_survives_index_failure_and_noop_retains_revision() {
    let fixture = Fixture::new();
    let mut service = fixture.service(Box::<FailingIndex>::default());
    let opened = service
        .open(&fixture.0.join("library"), OpenMode::CreateEmpty, now())
        .unwrap();
    let folder = opened.value.default_folder_id;
    let created = service.create_note(folder, "old", now()).unwrap();
    assert!(
        created
            .warnings
            .iter()
            .any(|warning| warning.code == WarningCode::IndexDegraded)
    );
    let request = save(&created.value, "new\r\n");
    let saved = service.save_body(request.clone(), now()).unwrap();
    assert!(saved.value.changed);
    assert!(
        saved
            .warnings
            .iter()
            .any(|warning| warning.code == WarningCode::IndexDegraded)
    );
    assert_eq!(service.index_status(), IndexStatus::Unavailable);
    assert_eq!(saved.value.recovery_id, request.recovery_id);
    assert_eq!(saved.value.session_id, request.session_id);
    assert_eq!(saved.value.generation, request.generation);
    let current = service
        .read_note(created.value.note.id, NoteLocationKind::Active)
        .unwrap();
    assert_eq!(current.note.body, "new\r\n");
    assert_eq!(current.version, saved.value.version);
    let generation = service.generation();
    let noop = service
        .save_body(save(&current, &current.note.body), now())
        .unwrap();
    assert!(!noop.value.changed);
    assert_eq!(noop.value.version, current.version);
    assert_eq!(noop.catalog_generation, generation);
    assert!(
        matches!(service.search(&query("new")), Err(error) if error.code == ErrorCode::IndexUnavailable)
    );
    assert!(service.save_body(request, now()).is_err());
    assert_eq!(
        service
            .read_note(current.note.id, NoteLocationKind::Active)
            .unwrap()
            .note
            .body,
        "new\r\n"
    );
}

#[test]
fn committed_index_scope_sort_and_switch_are_consistent() {
    let fixture = Fixture::new();
    let mut service = fixture.indexed_service();
    let library = fixture.0.join("library");
    let opened = service
        .open(&library, OpenMode::CreateEmpty, now())
        .unwrap();
    assert_eq!(service.index_status(), IndexStatus::Ready);
    let folder = opened.value.default_folder_id;
    let a = service
        .create_note(folder, "# Điện thoại", now())
        .unwrap()
        .value;
    let b = service.create_note(folder, "# Other", now()).unwrap().value;
    service.pin(b.note.id, &b.version, true).unwrap();
    let list = service
        .list(
            ListScope::Folder(folder),
            SortSpec {
                field: SortField::Title,
                direction: SortDirection::Asc,
            },
        )
        .unwrap();
    assert_eq!(list.rows[0].id, b.note.id);
    assert_eq!(
        service.search(&query("dien")).unwrap().hits[0].note_id,
        a.note.id
    );
    fs::write(fixture.0.join("other/unknown"), b"keep").unwrap();
    assert!(
        service
            .open(&fixture.0.join("other"), OpenMode::Existing, now())
            .is_err()
    );
    assert_eq!(
        service.settings().unwrap().active_library_path,
        Some(library)
    );
    assert_eq!(service.search(&query("dien")).unwrap().hits.len(), 1);
    assert_eq!(service.catalog().unwrap().active_total, 2);
    fs::remove_file(fixture.0.join("other/unknown")).unwrap();
    let other = fixture.0.join("other");
    service.open(&other, OpenMode::CreateEmpty, now()).unwrap();
    assert_eq!(service.settings().unwrap().active_library_path, Some(other));
    assert!(service.search(&query("dien")).unwrap().hits.is_empty());
    assert!(
        service
            .read_note(a.note.id, NoteLocationKind::Active)
            .is_err()
    );
}

#[test]
fn import_fresh_ids_and_export_checks_never_modify_sources_or_overwrite_races() {
    let fixture = Fixture::new();
    let mut service = fixture.indexed_service();
    let library = fixture.0.join("library");
    let opened = service
        .open(&library, OpenMode::CreateEmpty, now())
        .unwrap();
    let folder = opened.value.default_folder_id;
    let original = service
        .create_note(folder, "# Nội dung\r\n", now())
        .unwrap()
        .value;
    let source = fixture.0.join("external/source.md");
    service
        .export_note(
            original.note.id,
            &original.version,
            &source,
            true,
            &ExportAuthorization::NoReplace,
        )
        .unwrap();
    let bytes = fs::read(&source).unwrap();
    let missing = fixture.0.join("external/missing.md");
    let imported = service
        .import(
            vec![source.clone(), missing, source.clone()],
            folder,
            true,
            now(),
        )
        .unwrap();
    assert_eq!(imported.value.state, OperationState::Partial);
    let first = *imported.value.items[0].outcome.as_ref().unwrap();
    let second = *imported.value.items[2].outcome.as_ref().unwrap();
    assert_ne!(first, original.note.id);
    assert_ne!(second, first);
    assert!(imported.value.items[1].outcome.is_err());
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(
        service
            .read_note(first, NoteLocationKind::Active)
            .unwrap()
            .note
            .body,
        original.note.body
    );
    let dest = fixture.0.join("external/result.md");
    assert!(service.inspect_export(&dest).unwrap().existing.is_none());
    fs::write(&dest, b"external").unwrap();
    assert!(
        service
            .export_note(
                original.note.id,
                &original.version,
                &dest,
                false,
                &ExportAuthorization::NoReplace
            )
            .is_err()
    );
    let observed = service.inspect_export(&dest).unwrap();
    fs::write(&dest, b"changed").unwrap();
    assert!(matches!(
        service.export_note(original.note.id, &original.version, &dest, false, &ExportAuthorization::Confirmed(observed)),
        Err(error) if error.code == ErrorCode::ConfirmationStale
    ));
    assert_eq!(fs::read(&dest).unwrap(), b"changed");
    let observed = service.inspect_export(&dest).unwrap();
    service
        .export_note(
            original.note.id,
            &original.version,
            &dest,
            false,
            &ExportAuthorization::Confirmed(observed),
        )
        .unwrap();
    assert_eq!(fs::read(&dest).unwrap(), original.note.body.as_bytes());
    assert!(
        service
            .export_note(
                original.note.id,
                &original.version,
                &library.join("protected.md"),
                false,
                &ExportAuthorization::NoReplace
            )
            .is_err()
    );
}
