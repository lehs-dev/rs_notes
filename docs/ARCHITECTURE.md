# System architecture

CORE-000 | CF-001–007 approved by Human Orchestrator on 2026-12-05; amendment recorded for review/merge. See [clarifications](CONTRACT_CLARIFICATIONS.md) and [technical baseline](TECHNICAL_BASELINE.md). Implementation and verification remain pending.

S04 | v0.5.0 | Approved by Human Orchestrator 2026-12-05 (commit 9a968c8); compile/PoC gates remain.
S02 and S03 approved; ADR-001–012 accepted. [API contract](API_CONTRACT.md) defines boundaries; [data](DATA_MODEL.md), [storage](STORAGE_SPEC.md), [editor](EDITOR_SPEC.md), [UX](UX_SPEC.md) define behavior. No implementation or benchmark evidence yet.

## 1. Style and dependency rules
A modular monolith, two Cargo workspace members, one desktop application. No HTTP server, microservices, external service requirement, WebKit editor or Relm4. Plain gtk4-rs and libadwaita. Dependencies point from notes-gtk to notes-core, never reverse. Core is ordinary Rust without GTK, GIO, GLib, display or toolkit types. Domain and document modules do not depend on services or filesystem/SQLite. Services coordinate domain, storage and search behind one public facade. Concrete infrastructure private, explicit constructor injection only at testing seams; avoid generic repository traits for every entity. No direct GTK→SQLite, GTK→library file write, or cross-module private-state access. UI may handle user-mediated file chooser/clipboard and OS link launch, but core validates/imports/exports content. No parallel task may alter another module's public contract without approval.

## 2. Workspace layout and ownership boundaries
Paths are proposed module ownership units, not instructions to create empty files or actual task packages. Planner owns decomposition; core foundation must merge before dependent workers.

| Path under crates/notes-core/src | Responsibility / permitted dependencies |
|---|---|
| lib.rs, api/ | Public re-exports, DTOs, command/query/result/event shapes; API types depend on domain only |
| domain/ | IDs, revisions, validation, note/folder/trash models, clocks as value types; std + pure utility crates |
| markdown/ | Parsing, visible text, normalization inputs, source projection and safe serializer; domain |
| editor/ | Pure logical edit/undo engine, source patches, protected ranges; domain, markdown |
| ports/ (crate-private) | StoragePort (CORE-004), SearchIndexPort (CORE-006); shared domain/API/error types, no concrete infrastructure or runtime |
| services/ | Library lifecycle, mutation orchestration, note/folder/trash/import/export/settings services; domain, markdown, private ports |
| storage/ | XDG resolution, manifest codec, scan/catalog, lock, atomic IO, journal, recovery, draft snapshots; domain, private ports; no GTK/search |
| search/ | Derived index, FTS query compiler, ranking/rebuild, literal scan; domain, markdown, private ports; accepts committed snapshots, does not write library |
| runtime/ | CoreHandle, worker loop, queue, epoch, event emission, shutdown, composition; services/storage/search |
| error.rs | Typed error vocabulary, sanitized diagnostic context; domain only |

| Path under crates/notes-gtk/src | Responsibility |
|---|---|
| main.rs, application.rs | Process composition, GtkApplication, single-instance lifecycle |
| bridge/ | CoreHandle submit/receive, GTK main-context dispatch, stale response filtering |
| state/ | UI-only selection, mode, navigation, pending request tracking, save coordinator per editor session |
| controllers/ | Application actions, flush gate, routing, view-model updates and lifecycle |
| window.rs, views/sidebar/, views/note_list/, views/preferences/ | Widget layout and events; consume state/controllers, not filesystem |
| editor/ | Native TextView adapter, projection↔GTK map, IME, selection, clipboard, local EditorSession owner |
| widgets/ | Reusable native widgets, no persistence |
| integration/ | Portal/chooser, desktop actions, search provider (v0.3), safe external open |
| i18n.rs, resources/ | gettext, UI assets, localization |

Shared resources: data/ (desktop entry, AppStream, icon), po/ (translations), packaging/flatpak/ (manifest), .github/workflows/ (CI). Root Cargo.toml and Cargo.lock workspace-owned; any dependency additions require coordinated review. Contract files and lib.rs re-exports are shared surfaces; assign one owner when planning. No placeholder modules for advanced features until needed. CORE-002 owns shared domain/API/error and clock/ID seams, CORE-004 storage port + implementation, CORE-006 search port + implementation, CORE-007 services and CORE-009 runtime composition. Planner assigns shared declarations/manifest ownership; services consume private ports, storage/search implement them independently after actual dependencies merge. Storage never calls search; search never reads/mutates authoritative library directly. Common Markdown derivation is shared, not duplicated. CF-006 does not prescribe a full task DAG. Test files colocated by module or integration boundary; fixtures shared only via explicit fixture directory ownership.

## 3. Runtime and concurrency
GTK main thread owns widgets, UI state and active editor sessions. Core runtime uses one dedicated Rust worker thread owning the writable library lock, catalog, filesystem mutation lane and SQLite connection. Use synchronous private services on worker, asynchronous message boundary to GTK (std channels or equivalent; no Tokio requirement). Bounded request queue (proposed 64 pending) with nonblocking submit and explicit QueueFull; UI retains latest dirty draft, retries/backpressure; never discard a submitted write. Responses and critical state changes reliably delivered; receiver disconnect does not roll back started durable mutation. Progress may be coalesced; no unbounded per-keystroke events. GTK dispatch via GLib main context using a compatible channel/async receiver; no GTK object crosses threads. Avoid main-thread blocking receive, join, filesystem/SQLite IO and long parsing. Small pure editor edits may run synchronously if measured responsive; long parse/projection/rebuild may use a bounded background worker (initially one) with immutable snapshots, generation/epoch tags, cooperative cancellation; no second mutable library/index writer. Rebuild publishes only if snapshot catalog generation matches, otherwise restart/replay under coordinator. Baseline serialized queries give committed view and avoid reads of journal intermediate state; long scans/rebuild should yield or stage work, responsiveness verified. Don't introduce a general async runtime without evidence.

Single active library identified by runtime LibraryEpoch (monotonic within process, distinct from persistent LibraryId); every scoped request carries expected epoch. Open/switch increments epoch only on successful target preparation and settings persistence; flush gate in controller, runtime rejects stale scope. No pending old write after switch: FIFO mutation order + controller freezes old submissions, waits all outstanding completions and confirms clean/explicit recovery; runtime validates epoch at execution. A failed switch keeps original library and epoch. Request IDs unique within handle, session generations unique per note editor session; session ID avoids reopened note generation collision. Cancel queued reads or discard stale results; started mutations cannot be canceled or reported canceled after side effects; cancellation never means rollback. Shutdown is two-phase: controller resolves dirty drafts/IME while core accepts required requests; accepted Shutdown atomically closes admission to all normal producers using reserved control slot even at queue capacity. Drain accepted mutations in admission order, complete/cancel reads explicitly, settle journal, release library and recovery locks, acknowledge Stopped then terminate; join outside GTK hot path. Fatal disconnect yields Failed, unresolved request effects unknown unless proven otherwise, retain drafts/copy; file export only via safely recovered core. See API_CONTRACT §2 (CF-003).

## 4. Ownership and state transitions
Core owns durable revisions, authoritative catalog, journal and derived index. GTK controller owns current collection, selection, search query and pending command IDs; editor owns canonical draft, generation and logical history via pure core EditorSession API. Only accepted edit increments generation; mode/layout changes do not. Persisted note snapshot never replaces a newer dirty draft. UI can show draft title/preview optimistically marked unsaved, durable catalog changes only after command completion. Index failure is warning on durable mutation, not failure of note save. Separate library status (Ready/ReadOnly/RecoveryRequired/Closed), index status (Ready/Stale/Rebuilding/Unavailable), editor save status (Clean/Dirty/Saving/SaveError/Conflict/OutcomeUncertain); one cannot mask another. No optimistic destructive list change until authoritative commit/partial report. Persistent recovery is mandatory in Core Foundation; track recovery coverage/status separately from note save status. Runtime publishes implemented capabilities only, UI also checks dynamic access. API declarations alone are not implementation or verification (CF-005). Domain validation centralized; UI may prevalidate for usability, cannot bypass core checks.

## 5. Main flows
### Open / create / switch
Controller → chooser → flush old editor → OpenLibrary command with explicit mode → worker validates manifest, acquires lock, resolves journal, scans catalog, opens/rebuilds index → commits settings pointer → returns session snapshot/epoch → controller changes view. If target is same canonical root, no second lock; return current session or explicit no-op. Unknown nonempty folder rejected; failed target init may leave recoverable intent only. No automatic migration.
### Edit / autosave
GTK adapter → logical edit → pure validation/patch → canonical draft + history → controller debounce 500 ms → SaveBody(expected revision+folder, generation, session) → worker checks bytes/identity, atomic write + sync → update catalog and index → response durable receipt + optional warning → controller applies revision only to matching session/epoch; newer generation stays Dirty and schedules latest. No-op body save unchanged revision/timestamp. Error or uncertainty preserves draft; read authoritative snapshot and reconcile before retry. Index degraded does not change durability.
### Move / delete / restore
Controller flushes selected dirty note or resolves; asks core for plan when operation is destructive (counts/affected versions) → explicit user confirmation → submit plan/token with expected state → worker revalidates then journal/atomic mutation → committed or partial/recovery report → refresh scoped list and counts; no automatic retry of destructive command with stale confirmation. Restore fallback to default folder explicit in receipt. Auto expiry uses own policy, not UI confirmation token.
### Search
Controller debounce ~200 ms, submit query tagged generation and epoch; worker uses committed active catalog/index; filter/return snapshot revision + index state; UI rejects stale query or epoch, refresh if catalog changes. Opening hit revalidates note identity/revision; if stale result, refresh or load current with notice. No raw FTS input. Find in Note is local pure editor projection query.
### External changes (v0.3)
Watcher emits hints, runtime queues reconcile, scans validated IDs/revisions under lock, emits committed change/invalidation; UI clean session may reload, dirty session retains draft and conflict. No watcher callback directly mutates note/UI. External uncooperative writer race remains documented S03 limitation.

## 6. Platform, build and dependencies
Proposed dependency families: gtk4/libadwaita (UI), comrak (parser; mapping PoC), serde + maintained safe YAML/TOML implementation (format), uuid, sha2, chrono or time (one chosen), unicode-normalization + case-fold/segmentation support, rusqlite with FTS5 capability verified, OS lock/no-replace/fsync primitives through audited Rust bindings, thiserror, tracing, gettext, tempfile tests, notify v0.3. Pin compatible versions in workspace and lockfile; no invented exact version or guaranteed FTS feature. Prefer Rust stable and explicit MSRV after target platform verification. Approved TD-001–012 are in [TECHNICAL_BASELINE](TECHNICAL_BASELINE.md): io.github.lehs_dev.rs_notes, Arch Linux Rolling x86_64 GNOME/Wayland, edition 2024/toolchain 1.100.1, GTK 4.22/libadwaita 1.9/GNOME Runtime/SDK 50, ext4 reference. MSRV 1.92.0 and candidate crates remain unverified; host versions are not compatibility proof. Verify exact dependencies, SDK compiler, system API floor and persistent portal semantics before claiming compatibility. Avoid adding dependency without licensing and purpose review. Core tests runnable headless independent of GTK; workspace build requires GTK system deps. Cargo and Flatpak build paths mandatory; actual persistent portal access and supported local FS durability must be proven before release.

## 7. Requirement-to-owner map
| Scope | Primary module boundary |
|---|---|
| FR-001–004,006–007,012–016 | services + domain/storage; list/editor UI consumers |
| FR-005,009–010,025,043 | GTK state/controllers/views/i18n |
| FR-008,026 | search + bridge/list |
| FR-011 | folder service/storage + sidebar |
| FR-017–023,024,041 | markdown/editor core + GTK editor adapter |
| FR-027 | import/export services + chooser |
| FR-028–033 | editor/markdown, attachment/link service/storage + GTK adapter (v0.3) |
| FR-034–036 | domain/services/search + sidebar/gallery (v0.3) |
| FR-037–038 | GTK integration + scoped core read APIs (v0.3) |
| FR-039 | export service + chooser (v0.3) |
| FR-040 | runtime/storage/search reconciliation + editor conflict UI (v0.3) |
| FR-042 | library/settings service + preferences/portal |
Each cross-boundary item requires coordinated contracts; this is traceability, not task IDs or assignment. NFR-001–005 performance protocol in [TESTING](TESTING.md); measurements after implementation; NFR-006/012/013 offline/privacy/portability, NFR-007/008 text and accessibility, NFR-009/010 storage integrity/index, NFR-011/014 module/concurrency checks cross-cut all owners.

## 8. Integration and gates
Before dependent parallel development: core domain/error/API skeleton and storage protocol proven; contract compile tests, fault injection and fixtures; native editor E1/E2 verification and approved integrated contract freeze per EDITOR_SPEC; GTK bridge/queue lifecycle tested; Flatpak directory access and actual supported FS verified. Planner decides dependency graph and waves; do not start unmerged dependencies or duplicate shared files. Proposed integration checkpoints: headless core tests, workspace fmt/clippy/build/test, local GTK/Wayland IME and accessibility, final Codex verification. [S05 testing](TESTING.md) and [governance](../AGENTS.md) define proposed CI, release and review procedures. Contract approval does not mean PoC passed or source implemented. If PoC fails, escalate; no silent ADR change.
