# Public Rust API contract

CORE-000 | CF-001–007 approved by Human Orchestrator on 2026-12-05; amendment recorded for review/merge. See [clarifications](CONTRACT_CLARIFICATIONS.md) and [technical baseline](TECHNICAL_BASELINE.md). Implementation and verification remain pending.

S04 | v0.5.0 | Approved by Human Orchestrator 2026-12-05 (commit 9a968c8), subject to compiled contract and editor PoC gates.
This is an interface specification, not compiled Rust source. Code blocks are Rust-like signatures; referenced DTO field tables are normative within the approved baseline. S03 data/storage/editor and S02 UX take precedence over incidental implementation details. Change shared public API only through reviewed contract amendment; PoC-sensitive editor operations may require amendment before dependent tasks. No HTTP/REST API. Public surface re-exported by notes_core::api and notes_core::editor; infrastructure private.

## 1. Common value types and DTO rules
Distinct newtypes: LibraryId, NoteId, FolderId, AttachmentId, SectionId, SmartFolderId, OperationId, EditorSessionId, RecoveryId (UUID); Revision([u8;32]) exact bytes hash, opaque; LibraryEpoch(u64), RequestId(u64), CatalogGeneration(u64), DraftGeneration(u64), QueryGeneration(u64), ProjectionGeneration(u64). Counters monotonic in their scoped owner, checked overflow (never wrap silently). IDs/revisions Clone+Eq+Hash; ordering deterministic canonical UUID bytes; DTOs owned, Send + 'static across thread; no GTK objects, raw SQL, borrowed DB rows or unvalidated filesystem path to managed objects. Strings UTF-8; paths PathBuf for user-selected external path only. Timestamp UTC value type, serialized S03. Domain constructors validate. Unknown metadata remains private persistence state; public edits patch known fields not replace entire metadata. All public results typed; no panic for user/filesystem input.

| DTO | Required fields / semantics |
|---|---|
| LibraryInfo | id, default_folder_id, display_root: PathBuf, epoch, access: LibraryAccess, catalog_generation, index_status, issues: Vec<LibraryIssue> |
| LibraryAccess | Ready, ReadOnly, RecoveryRequired; no active library represented None |
| NoteSnapshot | id, folder_id: Option<FolderId> (None in trash), created_at, updated_at, pinned, tags: Vec<String>, body: String, revision, location: NoteLocation |
| NoteLocation | Active(FolderId), Trash; mutually exclusive; expected location includes catalog-resolved path checked internally |
| NoteVersion | revision, location; opaque path identity token included (path changes including ancestor move invalidate old token even if folder ID unchanged) |
| VersionedNote | note: NoteSnapshot, version: NoteVersion |
| NoteSummary | id, folder_id, title: Option<String>, preview, created_at, updated_at, pinned, tags, version |
| FolderInfo | id, parent_id: Option<FolderId>, name, direct_note_count, protected, version: FolderVersion (opaque manifest/path token) |
| TrashInfo | note_id, title, deleted_at, original_folder_id, expires_at, version; remaining days computed in UI from injected clock |
| CatalogSnapshot | generation, folders, active_total, trash_total, issues; direct counts only |
| NoteList | generation, rows: Vec<NoteSummary>; complete requested collection initially; no silent truncation |
| ListScope | AllActive, Folder(FolderId); trash separate |
| SortSpec | field: CreatedAt/UpdatedAt/Title, direction: Asc/Desc; pinned first; ID tie-break; grouping UI |
| SearchQuery | text, scope: ListScope, generation: QueryGeneration |
| SearchHit | note_id, title, snippet, highlight_ranges (UTF-8 byte offsets into snippet), version, rank (opaque/display order) |
| SearchResults | generation: QueryGeneration, catalog_generation, index_status, hits, issues |
| IndexStatus | Ready, Stale, Rebuilding { processed, total: Option<u64> }, Unavailable |
| AppSettings | active_library_path: Option<PathBuf>, theme: System/Light/Dark, locale: System/English/Vietnamese, editor_mode: Rich/Source, shell_search_enabled: bool (false default, v0.3) |
| SettingsPatch | optional fields theme/locale/editor_mode/shell_search_enabled; active path only via OpenLibrary |
| LibraryIssue | code, affected IDs if known, safe diagnostic; never raw body or secret |
| DraftSnapshot | library_id, note_id, session_id, expected: NoteVersion, generation, body, captured_at; live editor snapshot, not a persisted authorization |
| RecoveryKey | library_id, note_id, session_id, recovery_id: RecoveryId |
| RecoveryVersion | opaque version binding the exact persisted record, key, origin, generation and digest |
| RecoverySummary | key, version, generation, captured_at, origin status, base revision/location, safe issue (if any); no body |
| RecoveryDraft | summary, exact body, body_sha256; never auto-applied; no reusable runtime NoteVersion |
| ExportDestination | exists: bool, overwrite_token: Option<DestinationToken> |
| ExportPolicy | NoReplace, ConfirmedOverwrite(DestinationToken) |
| ExportDraftSource | Live(DraftSnapshot) or Recovery { key: RecoveryKey, expected: RecoveryVersion }; export body only, no note mutation |
| CapabilitySet | explicit implemented MVP command/feature groups; independent of current access/index/runtime state |
| RuntimeState | Running, Draining, Stopped, Failed |

S03 path token clarification: NoteVersion is returned by core, not constructed by UI; it includes opaque relative-location token in addition to revision/location. Core revalidates actual disk path/bytes before mutation, not just catalog. Token invalidation on ancestor move prevents silent save into stale location. FolderVersion similarly compares current manifest and physical location, not a timestamp. A stable NoteId is not an optimistic concurrency token.

## 2. Runtime boundary and request protocol
Proposed single handle, no direct synchronous I/O from GTK.
```rust
pub fn start_core(config: CoreConfig) -> Result<CoreConnection, StartupError>;
pub struct CoreConnection {
    pub handle: CoreHandle,
    pub messages: CoreReceiver,
}
impl CoreHandle {
    pub fn try_submit(&self, request: Request) -> Result<(), SubmitError>;
    pub fn cancel_read(&self, id: RequestId) -> Result<(), SubmitError>;
}
impl CoreReceiver {
    // Worker/bridge only: never block GTK main thread.
    pub fn recv(&mut self) -> Result<CoreMessage, ReceiveError>;
    pub fn try_recv(&mut self) -> Result<Option<CoreMessage>, ReceiveError>;
}
pub struct Request {
    pub id: RequestId,
    pub scope: RequestScope,
    pub command: Command,
}
pub enum RequestScope { App, Library(LibraryEpoch) }
pub enum CoreMessage { Completed(Completion), Event(CoreEvent) }
pub struct Completion {
    pub id: RequestId,
    pub request_scope: RequestScope,
    pub outcome: Result<Reply, CoreError>,
}
```
CoreConfig: XDG-resolved defaults or injected test paths, queue capacity, clock/test seams private (no GTK), worker startup not library open. SubmitError: QueueFull, ShuttingDown, Closed, DuplicateRequestId, InvalidRequest; rejected request not accepted and has no side effect. Caller retains command data/dirty draft until accepted. ReceiveError: Closed/WorkerFailed; fatal failure explicit. App commands: GetSettings, PatchSettings, OpenLibrary, GetCapabilities, InspectExportDestination, ExportDraft, ListRecoveryDrafts, GetRecoveryDraft, DiscardRecoveryDraft, Shutdown. All others (including SaveRecoveryDraft and ExportMarkdown) require current LibraryEpoch. App scope is not permission to bypass filesystem or recovery validation. Invalid scope and stale epoch fail before mutation. Exactly one terminal completion per accepted request while worker/receiver alive; fatal process/worker failure may prevent delivery, outcome unknown; reconcile on reopen, not retry blindly. CancelRead best-effort only for reads, yields Canceled completion when safely canceled; cannot cancel mutations once accepted. Events are notifications, never substitutes for command completion; FIFO ordering per worker, event may precede completion, UI must not duplicate state application. Request IDs not reused within process. Core handle never exposes lock/connection. Shutdown completion after drain/release; worker lifecycle owned by connection/bridge, no GTK-thread blocking join.

### Admission and shutdown (CF-003)
Controller first stops new editing/actions, resolves IME safely and flushes or explicitly resolves dirty drafts while runtime still accepts necessary requests; continue receiving completions. Only then submit Shutdown. Shutdown has a reserved control slot outside the normal bounded queue (64 pending); accepting it and closing admission to ALL ordinary producers (including internal maintenance/watchers) is one linearized operation. Normal admission and enqueue must share the same ordering/barrier; a check-then-enqueue race is invalid. Try-submit never waits for queue capacity; a rejected request has no effects and caller retains data. Exactly one Shutdown is accepted; duplicate/later submissions rejected (DuplicateRequestId or ShuttingDown/Closed as applicable). Runtime transitions Running → Draining → Stopped, or Failed on abnormal termination; UI preparation is not runtime state. The control slot is not permission to jump accepted work.
Drain previously accepted mutations in admission order; complete accepted reads or deliver explicit Canceled only if safely canceled. Stop internal producers, finish/cancel safe background jobs, settle journal or expose recovery-required state, close index/storage, release library and application recovery locks, then deliver Shutdown completion Stopped and terminate. A failed operation remains an explicit failure, not a hidden success. Continue delivering exactly one terminal completion per accepted request while worker and receiver remain alive; completion delivery cannot deadlock against a full normal queue or GTK blocking join. Bridge joins outside GTK main thread. On worker failure report Failed/WorkerUnavailable; requests without proven terminal outcome are unknown unless demonstrably never started, retain drafts, reconcile disk/journal/recovery before retry. A killed process or disconnected receiver cannot be guaranteed completions; never fabricate Stopped. A failed flush before admission closure may be canceled by user; once accepted, Shutdown cannot be undone.

### Staged API (CF-005)
CORE-002 defines the full stable v0.1/v0.2 command/reply/DTO/error/event/scope surface, including recovery, export, shutdown and capabilities. No requirement to implement runtime, services or concrete editor methods in that task. Pure editor signatures remain provisional until CF-007 gates; v0.3 extension families remain documentation only. Unimplemented runtime handler returns CoreError { code: CapabilityUnavailable, effect: NoChange, context identifying capability, recovery: None }; no panic, fake success, empty-result disguise or silent no-op. GetCapabilities reflects real handlers (not merely declared types); UI hides/disables unavailable actions with appropriate feedback, and independently checks current access, permissions and index state. Declared → Compiled → Implemented → Verified → Released are distinct; tests/acceptance evidence required for Verified, no unavailable command required by a release milestone at release.

## 3. Application and library commands
Command variants below use named DTO parameters; matching Reply variant indicated. Each read observes a committed catalog snapshot; writes use mutation outcome section 5. No arbitrary direct user path to managed note.

| Command (input) | Reply payload |
|---|---|
| GetSettings | Settings(AppSettings) |
| GetCapabilities | Capabilities(CapabilitySet) |
| InspectExportDestination { path: PathBuf } | ExportDestination(ExportDestination) |
| PatchSettings(SettingsPatch) | Settings(AppSettings), durable config write or error |
| OpenLibrary { path: PathBuf, mode: OpenMode } | LibraryOpened(LibraryInfo, CatalogSnapshot) |
| GetCatalog | Catalog(CatalogSnapshot) |
| ListNotes { scope: ListScope, sort: SortSpec } | Notes(NoteList) |
| GetNote { id: NoteId, location: NoteLocationKind } | Note(VersionedNote) |
| CreateNote { folder: FolderId, initial_body: String } | NoteChanged(MutationReceipt<VersionedNote>) |
| SaveBody(SaveBodyRequest) | BodySaved(MutationReceipt<SaveBodyReceipt>) |
| SetPinned { id, expected: NoteVersion, pinned: bool } | NoteChanged(MutationReceipt<VersionedNote>) |
| MoveNote { id, expected: NoteVersion, destination: FolderId } | NoteChanged(MutationReceipt<VersionedNote>) |
| CreateFolder { parent: Option<FolderId>, name: String } | FolderChanged(MutationReceipt<FolderInfo>) |
| RenameFolder { id: FolderId, expected: FolderVersion, name: String } | FolderChanged(MutationReceipt<FolderInfo>) |
| MoveFolder { id: FolderId, expected: FolderVersion, parent: Option<FolderId> } | FolderChanged(MutationReceipt<FolderInfo>) |
| PlanDestructive(DestructiveIntent) | DestructivePlan(ConfirmationPlan) |
| ExecuteDestructive { token: ConfirmationToken } | Operation(MutationReceipt<OperationReport>) |
| ListTrash | Trash { generation, entries: Vec<TrashInfo> } |
| RestoreNote { id, expected: NoteVersion } | Restored(MutationReceipt<RestoreReceipt>) |
| CleanupExpired | Operation(MutationReceipt<OperationReport>) |
| Search(SearchQuery) | SearchResults(SearchResults) |
| RebuildIndex | IndexRebuilt { generation: CatalogGeneration, status: IndexStatus, issues } |
| ImportMarkdown { sources: Vec<PathBuf>, folder: FolderId, preserve_tags: bool } | Imported(MutationReceipt<ImportReport>) |
| ExportMarkdown { id, expected: NoteVersion, destination: PathBuf, include_metadata: bool, overwrite: ExportPolicy } | Exported(ExportReceipt) |
| ExportDraft { source: ExportDraftSource, destination: PathBuf, overwrite: ExportPolicy } | Exported(ExportReceipt) |
| SaveRecoveryDraft { draft: DraftSnapshot, recovery_id: Option<RecoveryId> } | RecoverySaved { key: RecoveryKey, version: RecoveryVersion, generation: DraftGeneration } |
| ListRecoveryDrafts | RecoverySummaries { entries: Vec<RecoverySummary>, issues } |
| GetRecoveryDraft { key: RecoveryKey, expected: RecoveryVersion } | RecoveryDraft(RecoveryDraft) |
| DiscardRecoveryDraft { key: RecoveryKey, expected: RecoveryVersion, expected_generation: DraftGeneration } | RecoveryDiscarded |
| Shutdown | Stopped |

OpenMode: Existing, CreateEmpty; existing lock contention returns LibraryLocked (read-only open only if safely supported, never concurrent writable access). Library switch caller flushes all drafts and outstanding writes; runtime scopes, validates target before settings switch and releases old lock only after successful switch. NoteLocationKind Active/Trash, GetNote rejects mismatch. Trash note snapshot immutable through normal mutation. ExportDraft is App-scoped and accepts Live(DraftSnapshot) or Recovery { key, expected }. Live export validates the body without requiring the live NoteVersion to be current; Recovery export reads the exact version-checked snapshot under recovery-store access, without reconstructing a runtime NoteVersion. Neither source authorizes a note write or deletes recovery state; it needs no active writable library, but still uses the same core export path and protected-root validation. If worker fails, retain draft and offer copy; recover/restart core safely before any file export. No separate GTK writer. InspectExportDestination is App-scoped, checks path/parent/file identity, regular-file type and protected roots. For absent target return exists=false, no overwrite token; NoReplace uses atomic no-replace publication. For existing valid target return exists=true and opaque one-use DestinationToken bound to runtime, path, parent identity, target identity and observed revision, with 5-minute monotonic lifetime. Invalidate on library switch, shutdown/restart; consume at execution attempt, require re-inspection/reconfirmation on stale/mismatch/retry. Confirmation UI is explicit; token is not proof of consent. Revalidate all constraints immediately before atomic publication. Reject protected roots (active/default/known libraries, recognizable managed ancestors, config/cache/state/recovery/journal/private data), unsafe symlinks/special files/aliases and any destination whose safety cannot be established, including uncertain portal alias. Use directory-relative/no-follow checks; not simple path prefix or one-time canonicalize. Ordinary rename is not CAS against external writers; documented residual race remains. Export follows storage sync/no-replace/uncertain semantics. ExportReceipt includes destination, bytes_written, durability status; uncertain completion error if sync failure. ImportReport per source success(new ID) or error, no overwrite, partial report semantics section 5. Multi-file optional v0.2 UI; single file minimum. Recovery snapshots mandatory in Core Foundation (TD-010); see STORAGE_SPEC §6 and CF-002/004 below. App-scoped list/read/discard work independently of active library when store and permissions are available. Startup/periodic trash expiry (not recovery expiry) scheduled by runtime, never depends on UI ticking; cleanup clock policy in S03.

## 4. SaveBody and revision semantics
```rust
pub struct SaveBodyRequest {
    pub id: NoteId,
    pub expected: NoteVersion,
    pub session_id: EditorSessionId,
    pub generation: DraftGeneration,
    pub recovery_id: Option<RecoveryId>,
    pub body: String,
}
pub struct SaveBodyReceipt {
    pub id: NoteId,
    pub session_id: EditorSessionId,
    pub generation: DraftGeneration,
    pub recovery_id: Option<RecoveryId>,
    pub version: NoteVersion,
    pub updated_at: Timestamp,
    pub summary: NoteSummary,
    pub changed: bool,
}
```
Validate even no-op against expected disk revision/path. Only body patch; never overwrite unknown metadata. No-op returns current version and changed=false without timestamp or catalog change. One in-flight save per editor session/note; controller captures immutable body and generation, does not send later draft with old version until first result resolved. Apply receipt only if epoch, note ID and session ID match. Set base version to acknowledged version even if current draft generation newer; mark clean only if generation and body match durable snapshot; otherwise dirty and schedule latest. Other note mutations require flush gate and expected version; controller updates base version from receipt if same session. Folder move invalidates descendant path tokens; reload clean note or conflict/rebase only after verifying exact body and identity, never silently reset dirty editor. Conflict and outcome uncertain retain local draft; reconcile authoritative snapshot, reload with explicit consent, export or create new note; never automatic retry against new revision without user resolution. Revision is content hash not logical edit number; generation is not stored in authoritative note metadata, but is persisted in private recovery snapshots scoped to a recovery stream. UI handles library/note switches using epoch/session ID and request ID, not arrival order alone.

### Recovery identity and lifecycle (CF-002/004)
Core creates a distinct RecoveryId for a live stream (library origin, LibraryId, NoteId, EditorSessionId); at most one active stream per session/note, independent historical streams remain. SaveRecoveryDraft with no recovery_id resolves/creates that stream only; a supplied ID must match its binding. Validate current library epoch/origin, live session and canonical body; snapshot may preserve an old base revision in conflict, never authorizes a note write. Within stream accept strictly newer generation, idempotent equal generation only when body matches; reject smaller or equal-but-different body. List summaries and explicit version-checked GetRecoveryDraft preserve orphan/unavailable/conflicting drafts, report malformed records without deleting. Discard requires explicit user action and matching key/origin/version/generation; never compare generations across sessions. A new editor session from recovered content retains original stream until explicit discard. No automatic application to authoritative note.
After durable note save, cleanup only the proven same origin/note/session/recovery stream with persisted generation <= acknowledged generation from that same canonical history; verify record version before unlink and sync directory. No-op save only qualifies if durability is established. Failure to cleanup leaves note saved, warning RecoverySnapshotFailed/RecoverableIssue as appropriate; never delete newer or other-session drafts. Track runtime durable-generation watermark (including before first snapshot ID exists) and closed/discarded stream state to reject late snapshots; a subsequent editing session uses a fresh ID. Do not auto-clean leftovers after restart based only on generation or matching bytes. A recovered draft must use fresh authoritative NoteVersion for any explicit save. See STORAGE_SPEC §6 for on-disk format, scheduling, lock and limits.

## 5. Mutation outcomes, destructive confirmation and events
```rust
pub struct MutationReceipt<T> {
    pub value: T,
    pub catalog_generation: CatalogGeneration,
    pub warnings: Vec<CoreWarning>,
}
pub enum OperationState { Complete, Partial, RecoveryRequired }
pub struct OperationReport {
    pub operation_id: OperationId,
    pub state: OperationState,
    pub completed: Vec<AffectedItem>,
    pub pending: Vec<AffectedItem>,
    pub failures: Vec<ItemFailure>,
}
```
AffectedItem typed Note/Folder/Attachment ID, ItemFailure item + CoreError. Successful single-note receipt means authoritative write durable, index warning may be present; not all warnings are failure. Multi-step operation returning OperationReport Partial/RecoveryRequired is NOT full success; controller must show details and refresh committed state, block affected writes as required. If no durable change, ordinary Err with effect=NoChange; if cannot determine effect use CoreError OutcomeUncertain/RecoveryRequired with operation ID and effect=Unknown/Partial. Never hide a partially committed operation behind generic failure or retry all items. CoreWarning codes IndexDegraded, RestoreFallback, RecoverableIssue, RecoverySnapshotFailed, ExternalChangeLimitation; no raw note body. Catalog generation increments for visible durable mutations or reconciliation, not no-op/view state/index-only rebuild.

DestructiveIntent: TrashNote {id, expected}, DeleteFolder {id, expected}, PurgeNote {id, expected}, EmptyTrash. Plan returns token (opaque runtime-scoped, one-use), affected note/folder counts, IDs and versions, catalog generation, action, irreversible bool, expiry info. Execute checks same epoch, exact affected set/versions/paths and token not used; stale → ConfirmationStale, require new plan/confirmation. Confirmation token proves validated plan, not human consent; UI enforces explicit irreversible/folder confirmation, direct soft-delete may execute immediately with Undo toast as S02. Plan may expire after proposed 5 min, invalidated on close/switch. Expiry cleanup separate policy path; no manual bypass. RestoreReceipt includes note, actual folder, used_fallback. No implicit restore overwrites. Folder delete partial report keeps unknown files intact.

CoreEvent envelope { epoch: Option<LibraryEpoch>, sequence: u64, kind: EventKind }. EventKind: LibraryChanged(LibraryInfo), CatalogChanged { generation, affected: Vec<AffectedItem> }, IndexChanged(IndexStatus), OperationProgress { operation_id, completed, total }, RecoveryRequired { operation_id, affected }, ExternalChanged { id, old: Option<NoteVersion>, new: Option<NoteVersion> } v0.3, WorkerFailed(safe code). CatalogChanged is invalidation not authoritative delta; controller re-queries, dedupes by generation; progress may coalesce, terminal outcome never inferred. Events contain no note body. Events stale epoch ignored; LibraryChanged handled only consistent with successful OpenLibrary completion. Progress not durable acknowledgement.

## 6. Error contract
CoreError { code: ErrorCode, effect: Effect, context: ErrorContext, recovery: RecoveryHint }. Effect = NoChange / Partial / Unknown; committed success via receipt, never Err for index-only failure. ErrorContext includes affected IDs, operation ID, expected/observed version when available, sanitized OS error kind/diagnostic ID, no raw note text/token/SQL; optional user-facing local path only when necessary and not logged. RecoveryHint = RetryAfterCheck / ReloadOrExportDraft / ReopenLibrary / RebuildIndex / ChooseAnotherLocation / Reconfirm / ReadOnlyExport / ReportIssue / None. UI localizes stable code, not string-match error text.
| ErrorCode | Meaning/action |
|---|---|
| InvalidInput, InvalidName, InvalidPath, UnsupportedScheme | validation; correct input; no side effect |
| NotFound, WrongLocation, DuplicateId, NameCollision, ProtectedFolder, FolderCycle | identity/domain invariant; refresh or choose valid target |
| RevisionConflict, StaleEpoch, ConfirmationStale | expected state mismatch; retain draft/reconfirm; no automatic overwrite |
| LibraryLocked, PermissionDenied, DiskFull, IoFailure, UnsupportedFilesystem | access/write failure; distinguish precommit from uncertainty |
| InvalidFormat, UnsupportedSchema, CorruptMetadata | preserve file, read-only/export or explicit repair |
| OutcomeUncertain, RecoveryRequired, PartialOperation | check authoritative state/journal; no blind retry |
| IndexUnavailable, InvalidSearchQuery | query/index only; not successful zero hits |
| UnsupportedEdit, ProtectedRange, StaleProjection, InvalidSelection | editor failure, retain draft |
| CapabilityUnavailable | declared but not implemented; NoChange, identify capability |
| Busy, Canceled, WorkerUnavailable, InternalInvariant | backpressure/cancel read/fatal failure; no panic or fabricated result |
Unknown OS errors map IoFailure, include source for internal diagnostic only. ErrorCode can evolve only through contract review; exhaustive matching within app or explicit safe fallback. Logs sanitized, no content by default.

## 7. Pure editor API (PoC-sensitive)
```rust
pub struct EditorSession { /* private canonical body, history, selection */ }
impl EditorSession {
    pub fn open(body: String, mode: EditorMode) -> Result<Self, EditorError>;
    pub fn snapshot(&self) -> EditorSnapshot;
    pub fn apply(&mut self, request: EditRequest) -> Result<EditReceipt, EditorError>;
    pub fn undo(&mut self) -> Result<EditReceipt, EditorError>;
    pub fn redo(&mut self) -> Result<EditReceipt, EditorError>;
    pub fn set_mode(&mut self, mode: EditorMode) -> Result<ModeReceipt, EditorError>;
    pub fn set_selection(&mut self, selection: Selection) -> Result<(), EditorError>;
    pub fn find(&self, query: &str) -> Result<Vec<TextMatch>, EditorError>;
    pub fn copy(&self, selection: Selection) -> Result<ClipboardPayload, EditorError>;
}
```
EditorMode Rich/Source. EditorSnapshot { body: String, mode, generation: DraftGeneration, projection: Option<DocumentProjection>, selection, can_undo, can_redo, typing_marks, source_only_reason }. Open falls back to Source with notice if safe Rich projection impossible; invalid body error retains caller-owned original. DocumentProjection { generation: ProjectionGeneration, blocks, protected_ranges, visible_text, mapping: Vec<SourceMapEntry> }; nodes per EDITOR_SPEC (ephemeral node IDs, kind, children, source span); SourceMapEntry maps visible logical ranges to source byte ranges or generated/hidden representation, not GTK offsets. ByteRange { start,end } half-open UTF-8 boundaries; logical projected offsets measured in UTF-8 bytes of visible text with explicit anchor representation, not GTK char index. Selection { anchor, focus: usize, coordinate_space: Source/Projected, projection_generation: Option<ProjectionGeneration>, draft_generation }; stale or invalid range rejected; UI adapter maps GTK chars/graphemes. TextMatch range same coordinate space; generated object markers not interpreted as source. All edits tagged expected draft and projection generation; if stale reject before mutation. EditRequest { expected_generation, expected_projection, selection, operation }; operations ReplaceSource{range,text}, InsertText{text}, PasteMarkdown{text}, DeleteSelection, SplitBlock, MergeBackward, SetInlineMark{mark,enabled}, SetBlockStyle{style}, ToggleTask{node_id}, Indent/Outdent, InsertRule, SetLink{label,target}, RemoveLink. Mark = Bold/Italic/Strike/Code; block styles Paragraph/H1–H3/Quote/OrderedList/UnorderedList/Checklist. Mode-specific operations reject invalid context; advanced table/fold/link/asset operations added under reviewed v0.3 amendment. Fold state belongs UI, not edit history. ClipboardPayload { plain, markdown: Option<String>, sanitized_html: Option<String> }; no network/file fetch.

EditReceipt { snapshot, changed: bool, notice: Option<EditorNotice> }; changed only when body changes, typing marks/selection mode state not dirty, draft generation increments on content edit/undo/redo, projection generation changes on projection rebuild even without content edit. ModeReceipt { snapshot, notice }; no mode switch on failed conversion. EditorError { code, safe_context, recovery_candidate: Option<String> }; candidate text retained for explicit Source recovery, never logged. History bounded per S03, save not history reset. GTK owns session ID, base NoteVersion and save status; pure session does not perform storage/IO. Snapshot cloning acceptable baseline only if measured; optimization via shared immutable data allowed without semantics changes. CF-007: E1 pure editor fixtures yield a conditional freeze candidate only; E2 native GtkTextView adapter PoC on GNOME/Wayland must pass before integrated contract freeze. See EDITOR_SPEC §8. Any material amendment requires Architect review and Human approval/merge before dependent work; never substitute lossy workaround.

## 8. Internal seams (not GTK public API)
Minimal testable ports with synchronous methods on core worker, concrete types private. Crate-private ports/storage.rs owned by CORE-004, ports/search.rs by CORE-006; CORE-002 owns shared domain/DTO/error/version/generation and clock/ID seams, CORE-007 services, CORE-009 composition root. Ports depend on shared types only, not concrete storage/search/services/runtime. No public re-export, no generic repository framework:
- StoragePort: open/scan/recover, read versioned note, write body/metadata with expected version, move, journal mutation, read/write settings/recovery; returns durable receipts/partial errors as above. Does not update SQLite.
- SearchIndexPort: apply committed changes or rebuild from immutable catalog+derived text, query structured SearchQuery, status; never modifies authoritative library; transactions internally.
- Clock/ID source injected for deterministic retention and collision tests; real implementations OS randomness and UTC clock.
Services coordinate ports, validate domain invariants and update catalog, then index. No generic CRUD escape hatch accepting arbitrary paths, metadata overwrite or raw SQL. No duplicate API for every view; use facade commands. Port signatures private and may evolve without public contract change if behavior preserved; shared seams assigned single owner.

## 9. v0.3 API extension boundaries
Not required in MVP compilation; reserve semantic operations, final signatures require milestone contract review.
| Capability | Required command/query family |
|---|---|
| Attachments/gallery | ImportAttachment(owner,expected,external_path), ListAttachments(scope), ResolveAttachment(owner,id), RemoveReference via editor; safe owned export/open capability, no raw path traversal |
| Note/section links | ResolveInternalLink(library epoch,target ID,section ID); return Active/Trashed/Missing/Invalid, no OS dispatch |
| Tags/smart folders | SetTags(note,expected,tags), PlanRenameTag/Execute, Save/List/DeleteSmartFolder; structured filters only |
| Quick Note | application action dispatches existing CreateNote + focus, no second writer |
| GNOME search provider | opt-in scoped Search/GetNote summaries with privacy gate, no trash |
| PDF/HTML | ExportNote(format,destination,expected,policy), no active content/remote fetch |
| External reconciliation | Reconcile(hints) internal worker command; events and version checks as above |
S03 URI encoding and marker rules apply; advanced editor APIs require separate PoC.

## 10. Contract verification / handoff
Required compile-time integration fixtures after implementation: public types accessible without GTK, owned Send DTOs, no prohibited dependency edges, request/reply pairing for all commands, typed error mapping, stale epoch/session/generation, queue full/no side effects, canceled read and shutdown drain, durable save vs index warning, partial journal reports, stale destructive confirmation, source mapping/undo/protected data. Cross-check all FR-001–043 and NFR-001–014 against architecture/UX/acceptance matrix. No Rust snippet compiled or test executed in S04; contracts are reviewable specification only. Planner assigns foundational API ownership and PoC before parallel workers. [S05 handoff](HANDOVER.md) records remaining compatibility/PoC gates; [technical baseline](TECHNICAL_BASELINE.md) records approved TD-001–012. CI implementation pending. [Clarifications](CONTRACT_CLARIFICATIONS.md) records AC-CF001–007 traceability; these are required tests, not executed evidence.
