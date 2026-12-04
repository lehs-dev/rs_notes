// SPDX-License-Identifier: GPL-3.0-or-later
//! Exhaustive command/scope/reply-kind fixtures for the stable MVP API.
use super::*;

#[test]
fn all_mvp_commands_have_the_declared_scope_and_reply() {
    let uuid = "12345678-1234-4234-8234-123456789abc";
    let library_id: LibraryId = uuid.parse().unwrap();
    let id: NoteId = uuid.parse().unwrap();
    let folder: FolderId = uuid.parse().unwrap();
    let session_id: EditorSessionId = uuid.parse().unwrap();
    let recovery_id: RecoveryId = uuid.parse().unwrap();
    let location = NoteLocation::Active(folder);
    let revision = Revision::of_bytes(b"fixture");
    let version = NoteVersion::from_verified_parts(revision, location, [1; 32]);
    let folder_version = FolderVersion::from_verified_bytes([2; 32]);
    let recovery_version = RecoveryVersion::from_verified_bytes([3; 32]);
    let token = ConfirmationToken::from_verified_bytes([4; 32]);
    let destination_token = DestinationToken::from_verified_bytes([5; 32]);
    let generation = DraftGeneration::new(4);
    let key = RecoveryKey {
        library_id,
        note_id: id,
        session_id,
        recovery_id,
    };
    let draft = DraftSnapshot {
        library_id,
        note_id: id,
        session_id,
        expected: version.clone(),
        generation,
        body: "fixture".into(),
        captured_at: "2026-12-05T00:00:00Z".parse().unwrap(),
    };
    let path = std::path::PathBuf::from("/tmp/fixture.md");
    let app = RequestScope::App;
    let scoped = RequestScope::Library(LibraryEpoch::new(2));
    let cases = vec![
        (Command::GetSettings, ReplyKind::Settings, app),
        (Command::GetCapabilities, ReplyKind::Capabilities, app),
        (
            Command::InspectExportDestination { path: path.clone() },
            ReplyKind::ExportDestination,
            app,
        ),
        (
            Command::PatchSettings(SettingsPatch::default()),
            ReplyKind::Settings,
            app,
        ),
        (
            Command::OpenLibrary {
                path: path.clone(),
                mode: OpenMode::Existing,
            },
            ReplyKind::LibraryOpened,
            app,
        ),
        (Command::GetCatalog, ReplyKind::Catalog, scoped),
        (
            Command::ListNotes {
                scope: ListScope::AllActive,
                sort: SortSpec {
                    field: SortField::UpdatedAt,
                    direction: SortDirection::Desc,
                },
            },
            ReplyKind::Notes,
            scoped,
        ),
        (
            Command::GetNote {
                id,
                location: NoteLocationKind::Active,
            },
            ReplyKind::Note,
            scoped,
        ),
        (
            Command::CreateNote {
                folder,
                initial_body: String::new(),
            },
            ReplyKind::NoteChanged,
            scoped,
        ),
        (
            Command::SaveBody(SaveBodyRequest {
                id,
                expected: version.clone(),
                session_id,
                generation,
                recovery_id: Some(recovery_id),
                body: "fixture".into(),
            }),
            ReplyKind::BodySaved,
            scoped,
        ),
        (
            Command::SetPinned {
                id,
                expected: version.clone(),
                pinned: true,
            },
            ReplyKind::NoteChanged,
            scoped,
        ),
        (
            Command::MoveNote {
                id,
                expected: version.clone(),
                destination: folder,
            },
            ReplyKind::NoteChanged,
            scoped,
        ),
        (
            Command::CreateFolder {
                parent: None,
                name: "Fixture".into(),
            },
            ReplyKind::FolderChanged,
            scoped,
        ),
        (
            Command::RenameFolder {
                id: folder,
                expected: folder_version.clone(),
                name: "Fixture".into(),
            },
            ReplyKind::FolderChanged,
            scoped,
        ),
        (
            Command::MoveFolder {
                id: folder,
                expected: folder_version,
                parent: None,
            },
            ReplyKind::FolderChanged,
            scoped,
        ),
        (
            Command::PlanDestructive(DestructiveIntent::EmptyTrash),
            ReplyKind::DestructivePlan,
            scoped,
        ),
        (
            Command::ExecuteDestructive { token },
            ReplyKind::Operation,
            scoped,
        ),
        (Command::ListTrash, ReplyKind::Trash, scoped),
        (
            Command::RestoreNote {
                id,
                expected: version.clone(),
            },
            ReplyKind::Restored,
            scoped,
        ),
        (Command::CleanupExpired, ReplyKind::Operation, scoped),
        (
            Command::Search(SearchQuery {
                text: "fixture".into(),
                scope: ListScope::AllActive,
                generation: QueryGeneration::new(5),
            }),
            ReplyKind::SearchResults,
            scoped,
        ),
        (Command::RebuildIndex, ReplyKind::IndexRebuilt, scoped),
        (
            Command::ImportMarkdown {
                sources: vec![path.clone()],
                folder,
                preserve_tags: false,
            },
            ReplyKind::Imported,
            scoped,
        ),
        (
            Command::ExportMarkdown {
                id,
                expected: version,
                destination: path.clone(),
                include_metadata: false,
                overwrite: ExportPolicy::NoReplace,
            },
            ReplyKind::Exported,
            scoped,
        ),
        (
            Command::ExportDraft {
                source: ExportDraftSource::Live(draft.clone()),
                destination: path,
                overwrite: ExportPolicy::ConfirmedOverwrite(destination_token),
            },
            ReplyKind::Exported,
            app,
        ),
        (
            Command::SaveRecoveryDraft {
                draft,
                recovery_id: Some(recovery_id),
            },
            ReplyKind::RecoverySaved,
            scoped,
        ),
        (
            Command::ListRecoveryDrafts,
            ReplyKind::RecoverySummaries,
            app,
        ),
        (
            Command::GetRecoveryDraft {
                key,
                expected: recovery_version.clone(),
            },
            ReplyKind::RecoveryDraft,
            app,
        ),
        (
            Command::DiscardRecoveryDraft {
                key,
                expected: recovery_version,
                expected_generation: generation,
            },
            ReplyKind::RecoveryDiscarded,
            app,
        ),
        (Command::Shutdown, ReplyKind::Stopped, app),
    ];
    assert_eq!(cases.len(), 30);
    let mut seen = std::collections::BTreeSet::new();
    for (command, reply, scope) in cases {
        assert!(seen.insert(command.capability()));
        assert_eq!(command.expected_reply(), reply);
        let mut request = Request {
            id: RequestId::new(1),
            scope,
            command,
        };
        assert_eq!(request.validate_scope(), Ok(()));
        request.scope = if scope == app { scoped } else { app };
        assert_eq!(request.validate_scope(), Err(SubmitError::InvalidRequest));
    }
    assert_eq!(seen.len(), 30);
}

#[test]
fn token_comparison_is_exact_and_debug_is_redacted() {
    let a = RecoveryVersion::from_verified_bytes([42; 32]);
    let b = RecoveryVersion::from_verified_bytes([43; 32]);
    assert_ne!(a, b);
    assert_eq!(format!("{a:?}"), "RecoveryVersion(..)");
    assert_eq!(CapabilitySet::default().iter().count(), 0);
}

#[test]
fn snapshot_rejects_inconsistent_location_and_invalid_body() {
    let id: NoteId = "12345678-1234-4234-8234-123456789abc".parse().unwrap();
    let folder: FolderId = "12345678-1234-4234-8234-123456789abc".parse().unwrap();
    let time: Timestamp = "2026-12-05T00:00:00Z".parse().unwrap();
    let mut note = NoteSnapshot {
        id,
        folder_id: Some(folder),
        created_at: time,
        updated_at: time,
        pinned: false,
        tags: vec![],
        body: String::new(),
        revision: Revision::of_bytes(b""),
        location: NoteLocation::Active(folder),
    };
    assert!(note.validate().is_ok());
    note.location = NoteLocation::Trash;
    assert_eq!(note.validate().unwrap_err().code, ErrorCode::WrongLocation);
    note.folder_id = None;
    assert!(note.validate().is_ok());
    note.body = "x\0".into();
    assert_eq!(note.validate().unwrap_err().code, ErrorCode::InvalidInput);
}
