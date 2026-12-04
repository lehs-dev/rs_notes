// SPDX-License-Identifier: GPL-3.0-or-later
//! AC-CF005-01 and AC-CF006-01: external consumer type-checks without GTK.
use notes_core::{api::*, editor::*};

fn assert_owned<T: Send + 'static>() {}

#[test]
fn stable_mvp_dtos_are_owned_and_send() {
    assert_owned::<Request>();
    assert_owned::<Command>();
    assert_owned::<Reply>();
    assert_owned::<Completion>();
    assert_owned::<CoreMessage>();
    assert_owned::<CoreEvent>();
    assert_owned::<EventKind>();
    assert_owned::<CoreError>();
    assert_owned::<CoreWarning>();
    assert_owned::<NoteSnapshot>();
    assert_owned::<VersionedNote>();
    assert_owned::<NoteSummary>();
    assert_owned::<FolderInfo>();
    assert_owned::<TrashInfo>();
    assert_owned::<CatalogSnapshot>();
    assert_owned::<LibraryInfo>();
    assert_owned::<NoteList>();
    assert_owned::<SearchQuery>();
    assert_owned::<SearchResults>();
    assert_owned::<AppSettings>();
    assert_owned::<SettingsPatch>();
    assert_owned::<DraftSnapshot>();
    assert_owned::<RecoveryKey>();
    assert_owned::<RecoveryVersion>();
    assert_owned::<RecoverySummary>();
    assert_owned::<RecoveryDraft>();
    assert_owned::<ExportDestination>();
    assert_owned::<ExportPolicy>();
    assert_owned::<ExportDraftSource>();
    assert_owned::<CapabilitySet>();
    assert_owned::<RuntimeState>();
    assert_owned::<MutationReceipt<VersionedNote>>();
    assert_owned::<OperationReport>();
    assert_owned::<ConfirmationPlan>();
    assert_owned::<SaveBodyRequest>();
    assert_owned::<SaveBodyReceipt>();
    assert_owned::<SubmitError>();
    assert_owned::<ReceiveError>();
    assert_owned::<StartupError>();
    assert_owned::<CoreConfig>();
    assert_owned::<EditorSnapshot>();
    assert_owned::<EditRequest>();
    assert_owned::<DocumentProjection>();
    assert_owned::<EditReceipt>();
    assert_owned::<EditorError>();
}

#[test]
fn app_scope_and_reply_pairing() {
    let cases = [
        (Command::GetSettings, ReplyKind::Settings),
        (Command::GetCapabilities, ReplyKind::Capabilities),
        (
            Command::InspectExportDestination {
                path: "/tmp/export.md".into(),
            },
            ReplyKind::ExportDestination,
        ),
        (
            Command::PatchSettings(SettingsPatch::default()),
            ReplyKind::Settings,
        ),
        (
            Command::OpenLibrary {
                path: "/tmp/library".into(),
                mode: OpenMode::Existing,
            },
            ReplyKind::LibraryOpened,
        ),
        (Command::ListRecoveryDrafts, ReplyKind::RecoverySummaries),
        (Command::Shutdown, ReplyKind::Stopped),
    ];
    for (command, reply) in cases {
        assert!(command.is_app_scoped());
        assert_eq!(command.expected_reply(), reply);
        let mut request = Request {
            id: RequestId::new(1),
            scope: RequestScope::App,
            command,
        };
        assert!(request.validate_scope().is_ok());
        request.scope = RequestScope::Library(LibraryEpoch::new(1));
        assert_eq!(request.validate_scope(), Err(SubmitError::InvalidRequest));
    }
    assert_eq!(Reply::Stopped.kind(), ReplyKind::Stopped);
    assert_eq!(
        Reply::Settings(AppSettings::default()).kind(),
        ReplyKind::Settings
    );
}

#[test]
fn library_scope_is_not_app_scope() {
    let cases = [
        (Command::GetCatalog, ReplyKind::Catalog),
        (
            Command::ListNotes {
                scope: ListScope::AllActive,
                sort: SortSpec {
                    field: SortField::Title,
                    direction: SortDirection::Asc,
                },
            },
            ReplyKind::Notes,
        ),
        (Command::ListTrash, ReplyKind::Trash),
        (Command::CleanupExpired, ReplyKind::Operation),
        (
            Command::Search(SearchQuery {
                text: "notes".into(),
                scope: ListScope::AllActive,
                generation: QueryGeneration::new(0),
            }),
            ReplyKind::SearchResults,
        ),
        (Command::RebuildIndex, ReplyKind::IndexRebuilt),
        (
            Command::PlanDestructive(DestructiveIntent::EmptyTrash),
            ReplyKind::DestructivePlan,
        ),
    ];
    for (command, reply) in cases {
        assert!(!command.is_app_scoped());
        assert_eq!(command.expected_reply(), reply);
        let mut request = Request {
            id: RequestId::new(1),
            scope: RequestScope::App,
            command,
        };
        assert_eq!(request.validate_scope(), Err(SubmitError::InvalidRequest));
        request.scope = RequestScope::Library(LibraryEpoch::new(1));
        assert!(request.validate_scope().is_ok());
    }
}
