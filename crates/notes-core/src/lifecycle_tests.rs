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
        recovery_id: None,
        body: text.into(),
    }
}

fn summary_issue_for(issues: &[LibraryIssue], id: NoteId) -> bool {
    issues.iter().any(|issue| {
        issue.code == ErrorCode::UnsupportedEdit
            && issue.context.affected == vec![AffectedIdentity::Note(id)]
    })
}

fn all_notes(service: &mut Lifecycle) -> NoteList {
    service
        .list(
            ListScope::AllActive,
            SortSpec {
                field: SortField::UpdatedAt,
                direction: SortDirection::Desc,
            },
        )
        .unwrap()
}

#[test]
fn source_only_save_keeps_lists_search_and_exact_durable_body_available() {
    // FR-002/003/005/008, NFR-009/010: a projection limit is not a
    // storage limit and must not hide the rest of the user's library.
    let fixture = Fixture::new();
    let mut service = fixture.indexed_service();
    let library = fixture.0.join("library");
    let opened = service
        .open(&library, OpenMode::CreateEmpty, now())
        .unwrap();
    let folder = opened.value.default_folder_id;
    let normal = service
        .create_note(folder, "# Findable\n\nordinary body", now())
        .unwrap()
        .value;
    let original = service
        .create_note(folder, "old body", now())
        .unwrap()
        .value;
    let body = format!(
        "<script>hiddenneedle</script>\r\n{}",
        "x".repeat(4 * 1024 * 1024)
    );
    let saved = service.save_body(save(&original, &body), now()).unwrap();
    assert!(saved.value.changed);
    assert!(saved.value.summary.title.is_none());
    assert!(saved.value.summary.preview.is_empty());
    assert!(saved.warnings.iter().any(|warning| {
        warning.code == WarningCode::RecoverableIssue
            && warning.context.affected == vec![AffectedIdentity::Note(original.note.id)]
    }));
    assert!(
        !saved
            .warnings
            .iter()
            .any(|warning| warning.code == WarningCode::IndexDegraded)
    );
    assert_eq!(all_notes(&mut service).rows.len(), 2);
    let catalog = service.catalog().unwrap();
    assert_eq!(catalog.active_total, 2);
    assert!(summary_issue_for(&catalog.issues, original.note.id));
    let hits = service.search(&query("findable")).unwrap();
    assert_eq!(hits.hits.len(), 1);
    assert_eq!(hits.hits[0].note_id, normal.note.id);
    assert!(summary_issue_for(&hits.issues, original.note.id));
    let hidden = service.search(&query("hiddenneedle")).unwrap();
    assert!(hidden.hits.is_empty());
    assert!(summary_issue_for(&hidden.issues, original.note.id));
    let current = service
        .read_note(original.note.id, NoteLocationKind::Active)
        .unwrap();
    assert_eq!(current.note.body, body);
    assert_eq!(current.version, saved.value.version);
    let no_op = service.save_body(save(&current, &body), now()).unwrap();
    assert!(!no_op.value.changed);
    assert_eq!(no_op.value.version, current.version);
    assert_eq!(no_op.value.updated_at, current.note.updated_at);
    let invalid = service
        .save_body(save(&current, "bad\0body"), now())
        .err()
        .unwrap();
    assert_eq!(invalid.effect, Effect::NoChange);
    assert_eq!(
        service
            .read_note(original.note.id, NoteLocationKind::Active)
            .unwrap()
            .note
            .body,
        body
    );
    drop(service);

    let mut service = fixture.indexed_service();
    let reopened = service.open(&library, OpenMode::Existing, now()).unwrap();
    assert!(summary_issue_for(&reopened.value.issues, original.note.id));
    assert_eq!(all_notes(&mut service).rows.len(), 2);
    assert_eq!(service.search(&query("findable")).unwrap().hits.len(), 1);
    let current = service
        .read_note(original.note.id, NoteLocationKind::Active)
        .unwrap();
    assert_eq!(current.note.body, body);
    let fixed = service
        .save_body(save(&current, "# Searchable again"), now())
        .unwrap();
    assert!(fixed.warnings.is_empty());
    assert!(service.catalog().unwrap().issues.is_empty());
    let hits = service.search(&query("searchable")).unwrap();
    assert!(hits.issues.is_empty());
    assert_eq!(hits.hits.len(), 1);
    assert_eq!(hits.hits[0].note_id, original.note.id);
}

#[test]
fn deep_source_note_remains_trashable_restorable_and_exportable() {
    // FR-004/015/016/027: summary failure cannot strand a durable note
    // outside normal recovery and export flows, or hide other trash rows.
    let fixture = Fixture::new();
    let mut service = fixture.indexed_service();
    let library = fixture.0.join("library");
    let folder = service
        .open(&library, OpenMode::CreateEmpty, now())
        .unwrap()
        .value
        .default_folder_id;
    let body = format!("{}giữ nguyên 😀\r\n", "> ".repeat(130));
    let deep = service.create_note(folder, &body, now()).unwrap().value;
    let normal = service
        .create_note(folder, "# Ordinary trash", now())
        .unwrap()
        .value;
    for note in [&deep, &normal] {
        let plan = service
            .plan_destructive(DestructiveIntent::TrashNote {
                id: note.note.id,
                expected: note.version.clone(),
            })
            .unwrap();
        assert_eq!(
            service
                .execute_destructive(&plan, now())
                .unwrap()
                .value
                .state,
            OperationState::Complete
        );
    }
    assert!(all_notes(&mut service).rows.is_empty());
    let trash = service.list_trash().unwrap().1;
    assert_eq!(trash.len(), 2);
    assert!(
        trash
            .iter()
            .any(|row| row.note_id == deep.note.id && row.title.is_none())
    );
    assert!(
        trash
            .iter()
            .any(|row| row.note_id == normal.note.id
                && row.title.as_deref() == Some("Ordinary trash"))
    );
    assert!(summary_issue_for(
        &service.catalog().unwrap().issues,
        deep.note.id
    ));
    let trashed = service
        .read_note(deep.note.id, NoteLocationKind::Trash)
        .unwrap();
    let destination = fixture.0.join("external/deep.md");
    service
        .export_note(
            deep.note.id,
            &trashed.version,
            &destination,
            false,
            &ExportAuthorization::NoReplace,
        )
        .unwrap();
    assert_eq!(fs::read(&destination).unwrap(), body.as_bytes());
    let restored = service
        .restore_note(deep.note.id, &trashed.version)
        .unwrap()
        .value;
    assert_eq!(restored.note.note.body, body);
    assert_eq!(restored.note.note.id, deep.note.id);
    assert_eq!(service.list_trash().unwrap().1.len(), 1);
    assert_eq!(all_notes(&mut service).rows.len(), 1);
    drop(service);
    let mut service = fixture.indexed_service();
    service.open(&library, OpenMode::Existing, now()).unwrap();
    assert_eq!(
        service
            .read_note(deep.note.id, NoteLocationKind::Active)
            .unwrap()
            .note
            .body,
        body
    );
    assert_eq!(service.list_trash().unwrap().1[0].note_id, normal.note.id);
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

#[test]
fn parser_limit_does_not_prevent_source_save_or_create() {
    let fixture = Fixture::new();
    let mut service = fixture.indexed_service();
    let opened = service
        .open(&fixture.0.join("library"), OpenMode::CreateEmpty, now())
        .unwrap();
    let folder = opened.value.default_folder_id;
    let original = service.create_note(folder, "old", now()).unwrap().value;
    let body = "x".repeat(4 * 1024 * 1024 + 1);
    let saved = service.save_body(save(&original, &body), now()).unwrap();
    assert!(saved.value.changed);
    assert!(
        saved
            .warnings
            .iter()
            .any(|warning| warning.code == WarningCode::RecoverableIssue)
    );
    assert!(
        !saved
            .warnings
            .iter()
            .any(|warning| warning.code == WarningCode::IndexDegraded)
    );
    let current = service
        .read_note(original.note.id, NoteLocationKind::Active)
        .unwrap();
    assert_eq!(current.note.body, body);
    assert_eq!(current.version, saved.value.version);
    let search = service.search(&query("x")).unwrap();
    assert!(search.hits.is_empty());
    assert!(summary_issue_for(&search.issues, original.note.id));
    let created = service.create_note(folder, &body, now()).unwrap();
    assert_eq!(created.value.note.body, body);
    assert_eq!(
        service
            .read_note(created.value.note.id, NoteLocationKind::Active)
            .unwrap()
            .note
            .body,
        body
    );
}

mod fake_storage {
    use super::*;
    use crate::ports::storage::{ExportObservation, LibraryScan, NoteHeader, StoragePort};
    use std::{cell::RefCell, path::Path, rc::Rc};

    struct State {
        note: VersionedNote,
        fail_read: bool,
        fail_write: Option<CoreError>,
        fail_scan: bool,
        writes: usize,
    }

    struct FakeStorage(Rc<RefCell<State>>);

    fn failure(code: ErrorCode, effect: Effect) -> CoreError {
        CoreError {
            code,
            effect,
            context: Default::default(),
            recovery: RecoveryHint::RetryAfterCheck,
        }
    }

    fn snapshot(body: &str) -> VersionedNote {
        let id: NoteId = "00000000-0000-4000-8000-000000000011".parse().unwrap();
        let folder = "00000000-0000-4000-8000-000000000012".parse().unwrap();
        let location = NoteLocation::Active(folder);
        let revision = Revision::of_bytes(body.as_bytes());
        VersionedNote {
            note: NoteSnapshot {
                id,
                folder_id: Some(folder),
                created_at: now(),
                updated_at: now(),
                pinned: false,
                tags: Vec::new(),
                body: body.to_owned(),
                revision,
                location,
            },
            version: NoteVersion::from_verified_parts(revision, location, [1; 32]),
        }
    }

    fn view(note: &VersionedNote) -> LibraryScan {
        let folder = note.note.folder_id.unwrap();
        LibraryScan {
            id: "00000000-0000-4000-8000-000000000013".parse().unwrap(),
            root_fingerprint: Revision::of_bytes(b"fake-root"),
            default_folder_id: folder,
            access: LibraryAccess::Ready,
            folders: vec![FolderInfo {
                id: folder,
                parent_id: None,
                name: "Notes".into(),
                direct_note_count: 1,
                protected: true,
                version: FolderVersion::from_verified_bytes([2; 32]),
            }],
            notes: vec![NoteHeader {
                id: note.note.id,
                location: note.note.location,
                version: note.version.clone(),
                created_at: note.note.created_at,
                updated_at: note.note.updated_at,
                pinned: note.note.pinned,
                tags: note.note.tags.clone(),
                trash: None,
            }],
            issues: Vec::new(),
        }
    }

    impl StoragePort for FakeStorage {
        fn open(&mut self, _: &Path, _: OpenMode, _: Timestamp) -> Result<LibraryScan, CoreError> {
            self.scan()
        }

        fn scan(&mut self) -> Result<LibraryScan, CoreError> {
            let state = self.0.borrow();
            if state.fail_scan {
                return Err(failure(ErrorCode::IoFailure, Effect::NoChange));
            }
            Ok(view(&state.note))
        }

        fn recover(&mut self) -> Result<LibraryScan, CoreError> {
            self.scan()
        }

        fn read_note(
            &mut self,
            id: NoteId,
            expected: Option<&NoteVersion>,
        ) -> Result<VersionedNote, CoreError> {
            let state = self.0.borrow();
            if state.fail_read {
                return Err(failure(ErrorCode::IoFailure, Effect::NoChange));
            }
            if id != state.note.note.id {
                return Err(failure(ErrorCode::NotFound, Effect::NoChange));
            }
            if expected.is_some_and(|version| version != &state.note.version) {
                return Err(failure(ErrorCode::RevisionConflict, Effect::NoChange));
            }
            Ok(state.note.clone())
        }

        fn committed_notes(&mut self) -> Result<Vec<VersionedNote>, CoreError> {
            Ok(vec![self.0.borrow().note.clone()])
        }

        fn create_note(
            &mut self,
            _: FolderId,
            _: NoteId,
            _: &str,
            _: Timestamp,
        ) -> Result<VersionedNote, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn create_folder(
            &mut self,
            _: Option<FolderId>,
            _: FolderId,
            _: FolderName,
            _: Timestamp,
        ) -> Result<FolderInfo, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn rename_folder(
            &mut self,
            _: FolderId,
            _: &FolderVersion,
            _: FolderName,
        ) -> Result<FolderInfo, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn move_folder(
            &mut self,
            _: FolderId,
            _: &FolderVersion,
            _: Option<FolderId>,
        ) -> Result<FolderInfo, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn write_body(
            &mut self,
            id: NoteId,
            expected: &NoteVersion,
            body: &str,
            _: Timestamp,
        ) -> Result<VersionedNote, CoreError> {
            let mut state = self.0.borrow_mut();
            state.writes += 1;
            if id != state.note.note.id || *expected != state.note.version {
                return Err(failure(ErrorCode::RevisionConflict, Effect::NoChange));
            }
            if let Some(error) = state.fail_write.clone() {
                return Err(error);
            }
            state.note = snapshot(body);
            Ok(state.note.clone())
        }

        fn set_pinned(
            &mut self,
            _: NoteId,
            _: &NoteVersion,
            _: bool,
        ) -> Result<VersionedNote, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn move_note(
            &mut self,
            _: NoteId,
            _: &NoteVersion,
            _: FolderId,
        ) -> Result<VersionedNote, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn trash_note(
            &mut self,
            _: NoteId,
            _: &NoteVersion,
            _: Timestamp,
        ) -> Result<VersionedNote, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn restore_note(
            &mut self,
            _: NoteId,
            _: &NoteVersion,
        ) -> Result<RestoreReceipt, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn purge_note(&mut self, _: NoteId, _: &NoteVersion) -> Result<(), CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn execute_batch(
            &mut self,
            _: crate::ports::storage::BatchAction,
            _: &[AffectedVersion],
            _: Timestamp,
        ) -> Result<OperationReport, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn read_settings(&self) -> Result<AppSettings, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn write_settings(&mut self, _: &AppSettings) -> Result<(), CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn save_recovery(
            &self,
            _: &DraftSnapshot,
            _: RecoveryId,
        ) -> Result<RecoverySummary, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn list_recovery(&self) -> Result<(Vec<RecoverySummary>, Vec<LibraryIssue>), CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn read_recovery(
            &self,
            _: RecoveryKey,
            _: &RecoveryVersion,
        ) -> Result<RecoveryDraft, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn discard_recovery(
            &self,
            _: RecoveryKey,
            _: &RecoveryVersion,
            _: DraftGeneration,
        ) -> Result<(), CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn cleanup_recovery(
            &self,
            _: RecoveryKey,
            _: &RecoveryVersion,
            _: DraftGeneration,
        ) -> Result<(), CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn import_note(
            &mut self,
            _: &Path,
            _: FolderId,
            _: NoteId,
            _: bool,
            _: Timestamp,
        ) -> Result<VersionedNote, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn inspect_export(&self, _: &Path) -> Result<ExportObservation, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn export_note(
            &mut self,
            _: NoteId,
            _: &NoteVersion,
            _: &Path,
            _: bool,
            _: &ExportAuthorization,
        ) -> Result<ExportReceipt, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }

        fn export_body(
            &self,
            _: &str,
            _: &Path,
            _: &ExportAuthorization,
        ) -> Result<ExportReceipt, CoreError> {
            Err(failure(ErrorCode::CapabilityUnavailable, Effect::NoChange))
        }
    }

    #[test]
    fn storage_read_and_write_failures_are_not_empty_or_successful() {
        let original = snapshot("old");
        let state = Rc::new(RefCell::new(State {
            note: original.clone(),
            fail_read: false,
            fail_write: None,
            fail_scan: false,
            writes: 0,
        }));
        let mut service = Lifecycle::new(
            Box::new(FakeStorage(state.clone())),
            Box::<FtsIndex>::default(),
        );
        service
            .open(Path::new("/synthetic"), OpenMode::Existing, now())
            .unwrap();
        let generation = service.generation();
        state.borrow_mut().fail_read = true;
        assert!(
            matches!(service.read_note(original.note.id, NoteLocationKind::Active), Err(error) if error.code == ErrorCode::IoFailure)
        );
        state.borrow_mut().fail_read = false;
        state.borrow_mut().fail_write = Some(failure(ErrorCode::DiskFull, Effect::NoChange));
        assert!(
            matches!(service.save_body(save(&original, "new"), now()), Err(error) if error.code == ErrorCode::DiskFull)
        );
        assert_eq!(service.generation(), generation);
        assert_eq!(state.borrow().note.note.body, "old");
        state.borrow_mut().fail_write = Some(failure(ErrorCode::OutcomeUncertain, Effect::Unknown));
        assert!(
            matches!(service.save_body(save(&original, "new"), now()), Err(error) if error.effect == Effect::Unknown)
        );
        assert_eq!(service.index_status(), IndexStatus::Unavailable);
        assert!(service.search(&query("old")).is_err());
        state.borrow_mut().fail_write = None;
        state.borrow_mut().fail_scan = true;
        let writes = state.borrow().writes;
        assert!(service.save_body(save(&original, "new"), now()).is_err());
        assert_eq!(state.borrow().writes, writes);
        state.borrow_mut().fail_scan = false;
        let receipt = service.save_body(save(&original, "new"), now()).unwrap();
        assert!(receipt.value.changed);
        assert_eq!(state.borrow().note.note.body, "new");
    }
}

#[test]
fn recovery_stream_cleanup_watermark_discard_and_restart_export() {
    let fixture = Fixture::new();
    let mut service = fixture.indexed_service();
    let library = fixture.0.join("library");
    let opened = service
        .open(&library, OpenMode::CreateEmpty, now())
        .unwrap();
    let note = service
        .create_note(opened.value.default_folder_id, "base", now())
        .unwrap()
        .value;
    let mut a = DraftSnapshot {
        library_id: opened.value.id,
        note_id: note.note.id,
        session_id: EditorSessionId::generate().unwrap(),
        expected: note.version.clone(),
        generation: DraftGeneration::new(3),
        body: "newer\r\n".into(),
        captured_at: now(),
    };
    let mut b = a.clone();
    b.session_id = EditorSessionId::generate().unwrap();
    b.generation = DraftGeneration::new(10);
    b.body = "other session".into();
    let sa = service.save_recovery(&a, None).unwrap();
    let sb = service.save_recovery(&b, None).unwrap();
    assert_ne!(sa.key, sb.key);
    let mut request = save(&note, "older");
    request.session_id = a.session_id;
    request.generation = DraftGeneration::new(2);
    request.recovery_id = Some(sa.key.recovery_id);
    let saved = service.save_body(request, now()).unwrap();
    assert_eq!(service.list_recovery().unwrap().0.len(), 2);
    let mut request = save(&note, &a.body);
    request.session_id = a.session_id;
    request.generation = a.generation;
    request.expected = saved.value.version;
    request.recovery_id = Some(sa.key.recovery_id);
    service.save_body(request, now()).unwrap();
    let remaining = service.list_recovery().unwrap().0;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].key, sb.key);
    assert!(service.save_recovery(&a, Some(sa.key.recovery_id)).is_err());
    a.generation = DraftGeneration::new(4);
    a.body = "later".into();
    let later = service.save_recovery(&a, Some(sa.key.recovery_id)).unwrap();
    assert!(
        service
            .discard_recovery(later.key, &sa.version, later.generation)
            .is_err()
    );
    assert!(
        service
            .discard_recovery(later.key, &later.version, sa.generation)
            .is_err()
    );
    service
        .discard_recovery(later.key, &later.version, later.generation)
        .unwrap();
    a.generation = DraftGeneration::new(5);
    assert!(service.save_recovery(&a, Some(sa.key.recovery_id)).is_err());
    let current = service
        .read_note(note.note.id, NoteLocationKind::Active)
        .unwrap();
    let mut no_snapshot = save(&current, &current.note.body);
    no_snapshot.generation = DraftGeneration::new(7);
    service.save_body(no_snapshot.clone(), now()).unwrap();
    let late = DraftSnapshot {
        session_id: no_snapshot.session_id,
        expected: current.version.clone(),
        generation: no_snapshot.generation,
        body: current.note.body.clone(),
        ..b.clone()
    };
    assert!(service.save_recovery(&late, None).is_err());
    drop(service);
    let mut service = fixture.indexed_service();
    let entries = service.list_recovery().unwrap().0;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].key, sb.key);
    assert_eq!(entries[0].generation, b.generation);
    assert_eq!(entries[0].origin_status, RecoveryOriginStatus::Unavailable);
    let target = fixture.0.join("external/recovered.md");
    service
        .export_draft(
            &ExportDraftSource::Recovery {
                key: sb.key,
                expected: sb.version.clone(),
            },
            &target,
            &ExportAuthorization::NoReplace,
        )
        .unwrap();
    assert_eq!(fs::read(&target).unwrap(), b.body.as_bytes());
    assert!(service.read_recovery(sb.key, &sa.version).is_err());
    service
        .discard_recovery(sb.key, &sb.version, b.generation)
        .unwrap();
    assert!(service.list_recovery().unwrap().0.is_empty());
}

#[test]
fn trash_restore_preserves_note_and_updates_index_without_overwrite() {
    let fixture = Fixture::new();
    let mut service = fixture.indexed_service();
    let opened = service
        .open(&fixture.0.join("library"), OpenMode::CreateEmpty, now())
        .unwrap();
    let folder = opened.value.default_folder_id;
    let note = service
        .create_note(folder, "# Điện thoại\r\n", now())
        .unwrap()
        .value;
    assert_eq!(service.search(&query("dien")).unwrap().hits.len(), 1);
    let trashed = service
        .trash_note(note.note.id, &note.version, now())
        .unwrap()
        .value;
    assert_eq!(trashed.note.location, NoteLocation::Trash);
    assert_eq!(trashed.note.id, note.note.id);
    assert_eq!(trashed.note.revision, note.note.revision);
    assert_eq!(trashed.note.updated_at, note.note.updated_at);
    assert_eq!(trashed.note.body, note.note.body);
    assert!(service.search(&query("dien")).unwrap().hits.is_empty());
    assert!(
        service
            .read_note(note.note.id, NoteLocationKind::Active)
            .is_err()
    );
    assert!(service.restore_note(note.note.id, &note.version).is_err());
    let restored = service
        .restore_note(note.note.id, &trashed.version)
        .unwrap()
        .value;
    assert_eq!(restored.actual_folder, folder);
    assert!(!restored.used_fallback);
    assert_eq!(restored.note.note.revision, note.note.revision);
    assert_eq!(restored.note.note.body, note.note.body);
    assert_eq!(service.search(&query("dien")).unwrap().hits.len(), 1);
    let trashed = service
        .trash_note(note.note.id, &restored.note.version, now())
        .unwrap()
        .value;
    let path = fixture
        .0
        .join("library/trash")
        .join(note.note.id.to_string())
        .join("entry.toml");
    let manifest = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{manifest}\n# external modification\n")).unwrap();
    assert!(
        matches!(service.restore_note(note.note.id, &trashed.version), Err(error) if error.code == ErrorCode::RevisionConflict)
    );
    let current = service
        .read_note(note.note.id, NoteLocationKind::Trash)
        .unwrap();
    assert_ne!(current.version, trashed.version);
    assert_eq!(current.note.revision, note.note.revision);
}

#[test]
fn failed_recovery_cleanup_warns_but_does_not_undo_durable_save() {
    let fixture = Fixture::new();
    let mut service = fixture.indexed_service();
    let opened = service
        .open(&fixture.0.join("library"), OpenMode::CreateEmpty, now())
        .unwrap();
    let note = service
        .create_note(opened.value.default_folder_id, "base", now())
        .unwrap()
        .value;
    let draft = DraftSnapshot {
        library_id: opened.value.id,
        note_id: note.note.id,
        session_id: EditorSessionId::generate().unwrap(),
        expected: note.version.clone(),
        generation: DraftGeneration::new(3),
        body: "durable".into(),
        captured_at: now(),
    };
    let snapshot = service.save_recovery(&draft, None).unwrap();
    let record = fixture
        .0
        .join("state/recovery")
        .join(draft.library_id.to_string())
        .join(draft.note_id.to_string())
        .join(format!("{}.toml", snapshot.key.recovery_id));
    let changed = format!(
        "{}\n# synthetic external change\n",
        fs::read_to_string(&record).unwrap()
    );
    fs::write(&record, &changed).unwrap();
    let mut request = save(&note, &draft.body);
    request.session_id = draft.session_id;
    request.generation = draft.generation;
    request.recovery_id = Some(snapshot.key.recovery_id);
    let receipt = service.save_body(request, now()).unwrap();
    assert!(receipt.value.changed);
    assert!(
        receipt
            .warnings
            .iter()
            .any(|warning| warning.code == WarningCode::RecoverySnapshotFailed)
    );
    assert_eq!(
        service
            .read_note(note.note.id, NoteLocationKind::Active)
            .unwrap()
            .note
            .body,
        draft.body
    );
    assert_eq!(fs::read_to_string(&record).unwrap(), changed);
}

#[test]
fn destructive_plans_reject_changed_generation_and_trash_manifest() {
    let fixture = Fixture::new();
    let mut service = fixture.indexed_service();
    let opened = service
        .open(&fixture.0.join("library"), OpenMode::CreateEmpty, now())
        .unwrap();
    let folder = opened.value.default_folder_id;
    let note = service.create_note(folder, "body", now()).unwrap().value;
    let plan = service
        .plan_destructive(DestructiveIntent::TrashNote {
            id: note.note.id,
            expected: note.version.clone(),
        })
        .unwrap();
    assert_eq!(plan.note_count, 1);
    assert_eq!(plan.folder_count, 0);
    assert!(!plan.irreversible);
    service.revalidate_destructive(&plan).unwrap();
    let pinned = service
        .pin(note.note.id, &note.version, true)
        .unwrap()
        .value;
    assert!(
        matches!(service.revalidate_destructive(&plan), Err(error) if error.code == ErrorCode::ConfirmationStale)
    );
    let trash = service
        .trash_note(note.note.id, &pinned.version, now())
        .unwrap()
        .value;
    let (_, entries) = service.list_trash().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].version, trash.version);
    assert_eq!(
        entries[0].expires_at,
        "2027-01-04T00:00:00Z".parse().unwrap()
    );
    let purge = service
        .plan_destructive(DestructiveIntent::PurgeNote {
            id: note.note.id,
            expected: trash.version.clone(),
        })
        .unwrap();
    assert!(purge.irreversible);
    service.revalidate_destructive(&purge).unwrap();
    let path = fixture
        .0
        .join("library/trash")
        .join(note.note.id.to_string())
        .join("entry.toml");
    let old = fs::read_to_string(&path).unwrap();
    fs::write(path, format!("{old}\n# changed\n")).unwrap();
    assert!(
        matches!(service.revalidate_destructive(&purge), Err(error) if error.code == ErrorCode::ConfirmationStale)
    );
    let catalog = service.catalog().unwrap();
    let default = catalog
        .folders
        .iter()
        .find(|item| item.id == folder)
        .unwrap();
    assert!(
        matches!(service.plan_destructive(DestructiveIntent::DeleteFolder { id: folder, expected: default.version.clone() }), Err(error) if error.code == ErrorCode::ProtectedFolder)
    );
}

#[test]
fn folder_batch_trashes_known_notes_then_restores_to_default_and_expiry_is_exact() {
    let fixture = Fixture::new();
    let mut service = fixture.indexed_service();
    let opened = service
        .open(&fixture.0.join("library"), OpenMode::CreateEmpty, now())
        .unwrap();
    let default = opened.value.default_folder_id;
    let parent = service.create_folder(None, "Parent", now()).unwrap().value;
    let child = service
        .create_folder(Some(parent.id), "Child", now())
        .unwrap()
        .value;
    let a = service
        .create_note(parent.id, "parent body", now())
        .unwrap()
        .value;
    let b = service
        .create_note(child.id, "child body", now())
        .unwrap()
        .value;
    let plan = service
        .plan_destructive(DestructiveIntent::DeleteFolder {
            id: parent.id,
            expected: parent.version.clone(),
        })
        .unwrap();
    assert_eq!((plan.note_count, plan.folder_count), (2, 2));
    let result = service.execute_destructive(&plan, now()).unwrap();
    assert_eq!(result.value.state, OperationState::Complete);
    assert_eq!(result.value.completed.len(), 4);
    assert!(result.value.pending.is_empty());
    let catalog = service.catalog().unwrap();
    assert_eq!(catalog.folders.len(), 1);
    assert_eq!(catalog.trash_total, 2);
    let current = service
        .read_note(a.note.id, NoteLocationKind::Trash)
        .unwrap();
    let restored = service.restore_note(a.note.id, &current.version).unwrap();
    assert_eq!(restored.value.actual_folder, default);
    assert!(restored.value.used_fallback);
    assert_eq!(restored.value.note.note.body, a.note.body);
    let early = "2027-01-03T23:59:59.999Z".parse().unwrap();
    let exact = "2027-01-04T00:00:00Z".parse().unwrap();
    assert!(
        service
            .cleanup_expired(early, true)
            .unwrap()
            .value
            .completed
            .is_empty()
    );
    assert!(
        service
            .cleanup_expired(exact, false)
            .unwrap()
            .value
            .completed
            .is_empty()
    );
    let receipt = service.cleanup_expired(exact, true).unwrap();
    assert_eq!(receipt.value.completed, vec![AffectedItem::Note(b.note.id)]);
    assert!(
        service
            .read_note(b.note.id, NoteLocationKind::Trash)
            .is_err()
    );
    assert_eq!(
        service
            .read_note(a.note.id, NoteLocationKind::Active)
            .unwrap()
            .note
            .body,
        a.note.body
    );
}

#[test]
fn blocked_folder_batch_preserves_unknown_content_and_recovers_on_reopen() {
    let fixture = Fixture::new();
    let mut service = fixture.indexed_service();
    let library = fixture.0.join("library");
    service
        .open(&library, OpenMode::CreateEmpty, now())
        .unwrap();
    let parent = service.create_folder(None, "Folder", now()).unwrap().value;
    let note = service.create_note(parent.id, "body", now()).unwrap().value;
    let unknown = library
        .join("folders")
        .join(parent.id.to_string())
        .join("unknown.txt");
    fs::write(&unknown, b"external bytes").unwrap();
    let plan = service
        .plan_destructive(DestructiveIntent::DeleteFolder {
            id: parent.id,
            expected: parent.version.clone(),
        })
        .unwrap();
    let result = service.execute_destructive(&plan, now()).unwrap();
    assert_eq!(result.value.state, OperationState::RecoveryRequired);
    assert_eq!(
        result.value.completed,
        vec![AffectedItem::Note(note.note.id)]
    );
    assert_eq!(result.value.pending, vec![AffectedItem::Folder(parent.id)]);
    assert_eq!(fs::read(&unknown).unwrap(), b"external bytes");
    assert_eq!(service.index_status(), IndexStatus::Unavailable);
    assert!(service.catalog().is_err());
    drop(service);
    let mut service = fixture.indexed_service();
    assert!(service.open(&library, OpenMode::Existing, now()).is_err());
    assert_eq!(fs::read(&unknown).unwrap(), b"external bytes");
    fs::rename(&unknown, fixture.0.join("external/unknown.txt")).unwrap();
    service.open(&library, OpenMode::Existing, now()).unwrap();
    assert_eq!(service.catalog().unwrap().folders.len(), 1);
    let trashed = service
        .read_note(note.note.id, NoteLocationKind::Trash)
        .unwrap();
    assert_eq!(trashed.note.body, note.note.body);
    assert_eq!(
        fs::read(fixture.0.join("external/unknown.txt")).unwrap(),
        b"external bytes"
    );
    let plan = service
        .plan_destructive(DestructiveIntent::EmptyTrash)
        .unwrap();
    let result = service.execute_destructive(&plan, now()).unwrap();
    assert_eq!(result.value.state, OperationState::Complete);
    assert_eq!(
        result.value.completed,
        vec![AffectedItem::Note(note.note.id)]
    );
    assert!(service.list_trash().unwrap().1.is_empty());
}
