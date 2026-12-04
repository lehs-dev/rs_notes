# Core Foundation implementation plan — Revision 2

Human Orchestrator approved PRV-001–011 and CORE-000 closure on 2026-12-05. Planner-owned planning document; not a contract amendment or authorization to implement. Planning PR merge and explicit assignment required before CORE-001 Ready.

## 1. Approved baselines

- [PR #1](https://github.com/lehs-dev/rs_notes/pull/1): `ff73cd9d24722dc1ca3034030ee6c62cb4f9edd4`.
- [PR #2](https://github.com/lehs-dev/rs_notes/pull/2): `54d8bd06ea707fe581812da42f132c675a58c225` (verified merged main before planning branch).
- [Technical baseline](TECHNICAL_BASELINE.md), TD-001–012; [clarifications](CONTRACT_CLARIFICATIONS.md), CF-001–007 and 51 supplemental criteria; 12 ADRs, 43 FR, 14 NFR unchanged.
- [AGENTS](../AGENTS.md), [CONTRIBUTING](../CONTRIBUTING.md), [handover](HANDOVER.md), normative specifications and [testing](TESTING.md) remain authoritative.

## 2. Scope and authority

Session 03 executes Core Tasks sequentially, separate scoped PRs targeting main; Session 04 independently reviews; Human approves assignment and merge; Session 02 verifies integration and updates ledger. Local/Codex evidence required for native/FS/SDK gates where session environment lacks them. No unapproved contract changes or premature v0.3 features. Actual foundational engines, safety-critical v0.2 backend and minimal integration are in Core; complete sidebar/list/toolbar/preferences, adaptive UX, localization and packaging polish remain later workers. No new architecture.

## 3. CORE-000 closure

G0 passed at documentation/decision scope only: approved records merged, Arch reference and host report recorded, all required IDs verified, exact merge SHA above. Status Verified (documentation only). No code, build, runtime test, benchmark or PoC exists at this baseline. No implementation acceptance implied.

## 4. Task list and DAG

| Task | Title | Direct dependencies | Gate | Status |
|---|---|---|---|---|
| CORE-000 | Technical Baseline Resolution | PR #1 | G0 | Verified (documentation only) |
| CORE-001 | Workspace, Toolchain & CI | CORE-000 | G1 | Blocked (planning merge / assignment) |
| CORE-002 | Domain, Errors & Public API | CORE-001 | G2 | Blocked (dependencies) |
| CORE-003 | Storage Primitives & Safety PoC | CORE-002 | G3A | Blocked (dependencies) |
| CORE-004 | Library Format, Catalog & Recovery Journal | CORE-003 | G3B | Blocked (dependencies) |
| CORE-005 | Markdown Parsing & Derived Text | CORE-002 | G4A | Blocked (dependencies) |
| CORE-006 | Search Engine & Rebuildable Index | CORE-004, CORE-005 | G4B | Blocked (dependencies) |
| CORE-007 | Library & Note Lifecycle Services | CORE-004, CORE-005, CORE-006 | G4C | Blocked (dependencies) |
| CORE-008 | Destructive Operations & Recovery Services | CORE-007 | G4D | Blocked (dependencies) |
| CORE-009 | Core Runtime & Command Protocol | CORE-008 | G5A | Blocked (dependencies) |
| CORE-010 | Pure Editor Engine | CORE-005 | G5B/E1 | Blocked (dependencies) |
| CORE-011 | GTK Application, Bridge & Autosave Coordinator | CORE-009, CORE-010 | G6A | Blocked (dependencies) |
| CORE-012 | Native GtkTextView Editor PoC | CORE-011 | G6B/E2 | Blocked (dependencies) |
| CORE-013 | Flatpak & Directory Access PoC | CORE-011 | G6C | Blocked (dependencies) |
| CORE-014 | Integrated Core Foundation Verification | CORE-012, CORE-013 | G7 | Blocked (dependencies) |

Edges point from prerequisite to consumer; all transitive dependencies must be satisfied.

```mermaid
flowchart TD
    T0["CORE-000: Technical Baseline Resolution"]
    T1["CORE-001: Workspace, Toolchain & CI"]
    T2["CORE-002: Domain, Errors & Public API"]
    T3["CORE-003: Storage Primitives & Safety PoC"]
    T4["CORE-004: Library Format, Catalog & Recovery Journal"]
    T5["CORE-005: Markdown Parsing & Derived Text"]
    T6["CORE-006: Search Engine & Rebuildable Index"]
    T7["CORE-007: Library & Note Lifecycle Services"]
    T8["CORE-008: Destructive Operations & Recovery Services"]
    T9["CORE-009: Core Runtime & Command Protocol"]
    T10["CORE-010: Pure Editor Engine"]
    T11["CORE-011: GTK Application, Bridge & Autosave Coordinator"]
    T12["CORE-012: Native GtkTextView Editor PoC"]
    T13["CORE-013: Flatpak & Directory Access PoC"]
    T14["CORE-014: Integrated Core Foundation Verification"]
    T0 --> T1
    T1 --> T2
    T2 --> T3
    T3 --> T4
    T2 --> T5
    T4 --> T6
    T5 --> T6
    T4 --> T7
    T5 --> T7
    T6 --> T7
    T7 --> T8
    T8 --> T9
    T5 --> T10
    T9 --> T11
    T10 --> T11
    T11 --> T12
    T11 --> T13
    T12 --> T14
    T13 --> T14
    T14 --> P["Human approval / Phase 05"]
```

## 5. Sequential order

Wave A: 000 → 001 → 002. Wave B: 005 → 010 → 003 → 004. Wave C: 006 → 007 → 008. Wave D: 009 → 011. Wave E: 012 → 013. Wave F: 014. Topologically valid; early E1 reduces parser risk but cannot prove E2. Independent DAG branches are not permission to parallelize. Gate failure blocks descendants; Planner/Human must approve any switch to unrelated work. Each assignment uses exact verified current approved base after prerequisite merges.

## 6. Task scopes, acceptance and ownership

Existing FR/NFR and acceptance scenarios remain binding; exact path allowlist and acceptance/test commands finalized per Task Package. All implementation criteria Not run.

### CORE-000 — Technical Baseline Resolution

Dependencies: PR #1. Gate: G0. Branch: `docs/core-000-contract-clarifications`.

**Scope:** TD-001–012, CF-001–007 approval and documentation readback; PR #2 merged; no implementation claim.

**Acceptance/evidence:** TD and CF records complete, 51 AC-CF distinct, 43 FR/14 NFR/12 ADR preserved; approved PR #2 merged and read back. G0 documentation only.

**Ownership:** Historical PR #2 documentation; Architect/Human, Planner closure.

### CORE-001 — Workspace, Toolchain & CI

Dependencies: CORE-000. Gate: G1. Branch: `core/core-001-workspace-bootstrap`.

**Scope:** Two buildable crates; pinned Rust 1.100.1, edition 2024, resolver 3, Cargo.lock, minimal native bootstrap, CI and development docs. Verify actual MSRV/SDK and dependency graph.

**Acceptance/evidence:** Locked headless core and workspace builds/tests/lint; exact dependencies/features/license/advisory evidence; candidate MSRV 1.92.0 checked or approved disposition; actual GNOME SDK 50 compiler/floor build; CI and reviewer/enforcement disposition. See §11.

**Ownership:** Workspace/crate manifests, Cargo.lock, rust-toolchain.toml, .gitignore, minimal entrypoints and bootstrap tests, CI, DEVELOPMENT.md and README status.

### CORE-002 — Domain, Errors & Public API

Dependencies: CORE-001. Gate: G2. Branch: `core/core-002-domain-api`.

**Scope:** Full stable MVP command/reply/DTO/error/event/scope types; distinct IDs including RecoveryId, opaque versions/tokens, SHA-256 revision, counters, shared clock/ID seams, validation, provisional editor signatures. RecoveryKey/Version/Summary/Draft, ExportDestination/Token/Policy/DraftSource, RuntimeState, ShuttingDown, GetCapabilities and CapabilityUnavailable/NoChange.

**Acceptance/evidence:** Owned Send + 'static DTOs compile headless; command/reply/scope fixtures, checked counters, NFC/casefold names, opaque token safety, typed errors. No fake handlers, no v0.3 placeholders.

**Ownership:** core/src/domain/, api/, error.rs, lib.rs and shared clock/ID seams; contract tests.

### CORE-003 — Storage Primitives & Safety PoC

Dependencies: CORE-002. Gate: G3A. Branch: `core/core-003-storage-primitives`.

**Scope:** XDG and path containment, stable locks, directory-relative/no-follow access, target/parent identity, same-directory staging, atomic no-replace/replace, file/directory and new ancestor sync, fault injection.

**Acceptance/evidence:** Actual ext4/process lock tests; reject symlink/special file/traversal/cross-device/collision; pre-publication old bytes retained, post-publication uncertainty explicit; private modes. Ordinary rename is not external CAS.

**Ownership:** core/src/storage/ primitives; owned tests/fixtures.

### CORE-004 — Library Format, Catalog & Recovery Journal

Dependencies: CORE-003. Gate: G3B. Branch: `core/core-004-storage-journal`.

**Scope:** Library/folder manifests, safe YAML/TOML codecs, scanner/catalog, journal/recoverable init, StoragePort; recovery TOML v1 store, origin, application lock and export protected-root inspection primitives.

**Acceptance/evidence:** LF/CRLF/BOM, unknown metadata and schema refusal, duplicate IDs, unknown files untouched, journal crash at each step with identity-based recovery and ambiguity blocked. Exact recovery body/digest, copied origin distinction, recovery lock before library lock, atomic snapshot and private permissions; malformed records preserved.

**Ownership:** core/src/storage/ codecs/catalog/journal/recovery; ports/storage.rs; tests.

### CORE-005 — Markdown Parsing & Derived Text

Dependencies: CORE-002. Gate: G4A. Branch: `core/core-005-markdown`.

**Scope:** Shared Markdown parser/configuration, source ranges/protected regions, title/preview/visible text and E1 fixtures. Record version/options.

**Acceptance/evidence:** No-edit bytes unchanged; first meaningful line title, preview 240 graphemes, HTML inert, link label not destination, Unicode/deep resource limits; reliable mapping or blocker. Not full E1.

**Ownership:** core/src/markdown/ and owned fixtures.

### CORE-006 — Search Engine & Rebuildable Index

Dependencies: CORE-004, CORE-005. Gate: G4B. Branch: `core/core-006-search-index`.

**Scope:** SearchIndexPort, literal search, FTS5, normalized query/ranking, derived index/rebuild from committed snapshots using shared Markdown.

**Acceptance/evidence:** Delete/corrupt index and rebuild without changing authoritative bytes; no trash; safe FTS compiler, Vietnamese normalization including đ, deterministic ranking, stale generation not published; unavailable distinct from zero hits.

**Ownership:** core/src/search/, ports/search.rs; tests.

### CORE-007 — Library & Note Lifecycle Services

Dependencies: CORE-004, CORE-005, CORE-006. Gate: G4C. Branch: `core/core-007-lifecycle-services`.

**Scope:** Open/create/switch library/settings, create/read/save/list/move/pin notes, non-destructive folder lifecycle, normal Markdown import/export backend, shared export validation/publication and durable-save recovery seam; consume private ports.

**Acceptance/evidence:** Stable ID, read errors not empty, revision/location recheck incl ancestor move, no-op unchanged, move/pin preserve body/time, protected folder, failed switch retains library, index warning separate. Fake-port tests; import fresh IDs/partial results, export no overwrite/protected roots/changed target/fault outcomes.

**Ownership:** core/src/services/ library/note/folder/settings/import/export; tests.

### CORE-008 — Destructive Operations & Recovery Services

Dependencies: CORE-007. Gate: G4D. Branch: `core/core-008-trash-recovery`.

**Scope:** Trash/restore/purge/retention/destructive plans, mandatory recovery stream lifecycle/version/watermark/cleanup, live and recovery draft export through shared path.

**Acceptance/evidence:** 30 elapsed days and conservative clock anomalies, no unknown deletion/overwrite, stale plans rejected, partial reports, restore identity/fallback. Same-stream cleanup only, other/newer streams retained, stale discard rejected, late snapshot watermark, no auto-age expiry, cleanup warning not note-save failure; process-kill/restart, recovery export without fabricated NoteVersion; no automatic note overwrite.

**Ownership:** core/src/services/ trash/recovery/draft export; exact durable-save seam assigned from 007; tests.

### CORE-009 — Core Runtime & Command Protocol

Dependencies: CORE-008. Gate: G5A. Branch: `core/core-009-runtime`.

**Scope:** Composition root, serialized worker, bounded queue, scope/epoch/request IDs, read cancellation/events, App export/recovery dispatch, destination token lifecycle, real capabilities and shutdown admission barrier.

**Acceptance/evidence:** QueueFull and stale scope no effects; terminal completion while live, read cancellation not mutation; 5-minute monotonic one-use export token bound to path/parent/identity/revision, invalidation; typed unavailable NoChange, real handlers only. Reserved shutdown slot at capacity; atomic barrier across producers, admission-order drain, both locks released before Stopped, Failed/unknown explicit; deterministic race/failure tests.

**Ownership:** core/src/runtime/, scoped module exports and tests.

### CORE-010 — Pure Editor Engine

Dependencies: CORE-005. Gate: G5B/E1. Branch: `core/core-010-editor-engine`.

**Scope:** Pure EditorSession, minimal source patches, logical formatting/undo/redo, protected ranges, selection/generation, Rich/Source, clipboard payload and find. E1 conditional freeze only.

**Acceptance/evidence:** Exact bytes, supported semantic edits, protected bytes or reject retaining input, stale projection rejection, logical undo/checklist, no dirty mode switch, safe fallback; no GTK/I/O. E1 failure blocks dependents; no final freeze.

**Ownership:** core/src/editor/, explicitly scoped markdown seam; pure fixtures.

### CORE-011 — GTK Application, Bridge & Autosave Coordinator

Dependencies: CORE-009, CORE-010. Gate: G6A. Branch: `core/core-011-gtk-bridge`.

**Scope:** Native application/minimal shell, bridge/state/controller, localization infrastructure, save/recovery coordinators, capability checks and minimal Recovery Center.

**Acceptance/evidence:** No GTK objects across worker, no blocking GTK I/O/join, stale reply filtering, one in-flight save, ~500 ms autosave; recovery ~250 ms debounce/~2 s scheduling max (not durability deadline), committed input only, separate status. Startup summaries and exact-version recover/copy/export/discard incl unavailable library; preserve original streams, no automatic overwrite; failures keep RAM, dead worker copy only; explicit flush/IME and responsive two-phase shutdown.

**Ownership:** gtk/src/main.rs, application.rs, window.rs, bridge/, state/, controllers/, views/recovery/ (proposed), i18n.rs, resources/, po/, tests.

### CORE-012 — Native GtkTextView Editor PoC

Dependencies: CORE-011. Gate: G6B/E2. Branch: `core/core-012-native-editor-poc`.

**Scope:** Actual native GtkTextView adapter PoC on GNOME/Wayland, E1 regressions, integrated E2 and final freeze after approved/merged amendments if needed.

**Acceptance/evidence:** E1 fixtures retained; actual Vietnamese IME, UTF-8/GTK char/grapheme/anchor mapping, clipboard GNOME interoperability, logical history/checklist/selection, safe Rich/Source, autosave/recovery, accessibility and long-note responsiveness; final freeze only after E1/E2 and approved merged amendments. No silent engine/scope change.

**Ownership:** gtk/src/editor/; explicitly assigned shared window/controller integration; native tests.

### CORE-013 — Flatpak & Directory Access PoC

Dependencies: CORE-011. Gate: G6C. Branch: `core/core-013-flatpak-poc`.

**Scope:** Flatpak manifest/metadata, chooser and persistent portal access PoC, actual SDK/runtime and granted-path storage safety.

**Acceptance/evidence:** Actual Flatpak build/install/run/restart/revocation, identity consistency, XDG/default and granted path; alias/protected-root export safety, lock/no-replace/rename/file-dir sync/journal/trash/restore; denial preserves library/draft. No broad host/home/network grant; portal not assumed ext4.

**Ownership:** data/, packaging/flatpak/, gtk/src/integration/, scoped actions and packaging CI; tests.

### CORE-014 — Integrated Core Foundation Verification

Dependencies: CORE-012, CORE-013. Gate: G7. Branch: `test/core-014-foundation-verification`.

**Scope:** Single integrated SHA, cross-module lifecycle, prior gates, 51 AC-CF evidence reconciliation, capability inventory, preliminary performance, ownership and readiness report.

**Acceptance/evidence:** Integrated build/test/lint/CI, actual storage/recovery/runtime/GTK/native/portal evidence, E1/E2 freeze, minimal lifecycle and Recovery Center, all AC-CF statuses and release-only disposition, applicable benchmark results and known limitations. No safety/contract blocker; Human approves Foundation SHA. No blanket fixes or full MVP claim.

**Ownership:** Assigned integration tests/fixtures and evidence docs; report implementation defects for separate fix scope.

## 7. Shared-file ownership and boundaries

Core paths above mean crates/notes-core/src; GTK paths mean crates/notes-gtk/src. Session 03 is shared-file coordinator during sequential Phase 04, with explicit per-task authorization only. CORE-001 owns manifests/lock/toolchain/CI and minimal entrypoints; CORE-002 owns substantive core exports/domain/API/error/shared clock and ID seams; CORE-011 owns GTK main/application. CORE-004 creates private ports/mod.rs when needed, CORE-006 has explicit scope to register search port. CORE-004 owns ports/storage.rs, CORE-006 ports/search.rs; both depend only on shared types, not concrete services/runtime; services consume ports, runtime composes concrete infrastructure. No public re-export, duplicate abstractions or Markdown derivation, storage→search/runtime edge, or search authoritative access. CORE-008 may edit only assigned durable-save seam from 007; common export path and primitives reused. CORE-009 owns token lifecycle and recovery lock acquire/release; GTK no filesystem fallback writer. Provisional editor contracts until E2; material amendments reviewed and merged. Shared window/controller integration points for 012/013 require explicit assignment. Fixtures have module owners; shared fixtures explicitly assigned. CORE-014 reports defects rather than refactoring outside scope. Future sidebar/list/preferences/widgets owners assigned after actual source review. Planner owns plan/ledger.

## 8. CF-to-task traceability

Task numbers below mean CORE-xxx.

| CF | Types | Implementation | Final/integrated evidence |
|---|---|---|---|
| CF-001 | 002 | 003,004,007,008,009,011 | 013,014 |
| CF-002 | 002 | 004,007,008,009 | 011,014 |
| CF-003 | 002 | 009,011 | 014 |
| CF-004 | 002 | 003,004,007,008,009,011 | 012,013,014 |
| CF-005 | 002 | 007,008,009,011 | 014 and release |
| CF-006 | 002 | 004,005,006,007,009 | 014 |
| CF-007 | 002 | 005,010,011,012 | 012,014 |

Export: GTK chooser/explicit consent → runtime scope/token → shared note/draft services → protected-root inspection → atomic primitives. Dead worker retains/copies RAM draft only until core safely restored. Recovery: store mechanism 004, lifecycle 008, save seam 007, runtime 009, scheduling and minimal Recovery Center 011. Compare generations only within stream. Snapshot coverage is not note-save success; no guarantee for RAM-only changes.

## 9. Full 51 AC-CF mapping

Primary evidence owner plus support; all rows Not run. CORE-014 reconciles all evidence, not necessarily reruns each individual test. AC-CF001-05 requires actual portal evidence; AC-CF004-08 requires actual IME; AC-CF005-06 final pass only at applicable release; AC-CF007-07/08 governance enforced at E1/E2, not postponed until 014.

| Acceptance ID | Approved scenario | Primary | Support / later verification | Status |
|---|---|---|---|---|
| AC-CF001-01 | App-scoped inspection works without active library. | CORE-009 | CORE-002, CORE-007 | Not run |
| AC-CF001-02 | NoReplace never overwrites target that appears after inspection. | CORE-003 | CORE-004, CORE-007 | Not run |
| AC-CF001-03 | Expired, reused or wrong-destination token rejected. | CORE-009 | CORE-002, CORE-007 | Not run |
| AC-CF001-04 | Changed target identity/revision before execution detected; residual external race documented. | CORE-007 | CORE-003, CORE-004, CORE-009 | Not run |
| AC-CF001-05 | Protected library/private data not overwritten through tested aliases; uncertain portal mapping rejected. | CORE-007 | CORE-004, CORE-013 | Not run |
| AC-CF001-06 | Worker failure never invokes GTK filesystem writer; retain/copy draft. | CORE-011 | CORE-009 | Not run |
| AC-CF001-07 | Pre-publication failure preserves old file/draft; post-publication uncertain outcome explicit. | CORE-007 | CORE-003, CORE-004, CORE-008 | Not run |
| AC-CF002-01 | Two sessions of same note retain independent streams. | CORE-004 | CORE-008 | Not run |
| AC-CF002-02 | Higher generation from session B cannot delete session A snapshot. | CORE-008 | CORE-007 | Not run |
| AC-CF002-03 | Snapshot newer than durable generation retained. | CORE-008 | CORE-004, CORE-007 | Not run |
| AC-CF002-04 | Wrong/stale key, origin, version or generation discard rejected. | CORE-008 | CORE-004, CORE-009 | Not run |
| AC-CF002-05 | Late snapshot cannot recreate resolved stream. | CORE-008 | CORE-009 | Not run |
| AC-CF002-06 | Cleanup failure does not falsify note save durability. | CORE-008 | CORE-007, CORE-009 | Not run |
| AC-CF002-07 | Copied library with same LibraryId does not automatically claim original recovery. | CORE-004 | CORE-008 | Not run |
| AC-CF003-01 | Shutdown accepted at full ordinary queue. | CORE-009 | CORE-002 | Not run |
| AC-CF003-02 | Concurrent submit/shutdown cannot strand accepted request beyond barrier. | CORE-009 | CORE-002 | Not run |
| AC-CF003-03 | Accepted mutations processed in admission order. | CORE-009 | CORE-007, CORE-008 | Not run |
| AC-CF003-04 | Post-barrier normal requests rejected without effects. | CORE-009 | CORE-002 | Not run |
| AC-CF003-05 | Stopped completion only after resource/lock release. | CORE-009 | CORE-003, CORE-004 | Not run |
| AC-CF003-06 | Failure never reported as graceful shutdown; unknown outcomes reconciled. | CORE-009 | CORE-004, CORE-008, CORE-011 | Not run |
| AC-CF003-07 | GTK stays responsive during drain; no blocking main-thread join. | CORE-011 | CORE-009, CORE-012 | Not run |
| AC-CF004-01 | Exact UTF-8 body round-trip including CRLF. | CORE-004 | CORE-008 | Not run |
| AC-CF004-02 | Restart after durable snapshot restores persisted generation for explicit user recovery. | CORE-008 | CORE-004, CORE-009, CORE-011 | Not run |
| AC-CF004-03 | Fault/crash stages leave prior durable or newly published complete snapshot on supported FS; uncertain publication not called durable. | CORE-004 | CORE-003, CORE-008 | Not run |
| AC-CF004-04 | Recovery never automatically overwrites authoritative note. | CORE-011 | CORE-008 | Not run |
| AC-CF004-05 | Snapshot failure visible, latest RAM draft retained; note save independently possible. | CORE-011 | CORE-008, CORE-009 | Not run |
| AC-CF004-06 | Valid snapshot readable and exportable without active library when store and validated external destination are available; stale recovery version rejected, no fabricated runtime NoteVersion. | CORE-008 | CORE-007, CORE-009, CORE-011 | Not run |
| AC-CF004-07 | No auto-age deletion of unresolved recovery. | CORE-008 | CORE-004, CORE-009 | Not run |
| AC-CF004-08 | Continuous edits schedule recovery without indefinite debounce; no IME preedit. | CORE-011 | CORE-012 | Not run |
| AC-CF004-09 | Private mode, stable lock and origin validation verified. | CORE-004 | CORE-003, CORE-009, CORE-013 | Not run |
| AC-CF005-01 | MVP public types compile without GTK. | CORE-002 | CORE-001 | Not run |
| AC-CF005-02 | Unimplemented handler returns typed unavailable. | CORE-009 | CORE-002 | Not run |
| AC-CF005-03 | Unavailable has no mutation/panic/fake success. | CORE-009 | CORE-007, CORE-008 | Not run |
| AC-CF005-04 | UI hides/disables unimplemented capability; independent access checks. | CORE-011 | CORE-009 | Not run |
| AC-CF005-05 | Capability only enabled for real implementation; Verified requires evidence. | CORE-009 | CORE-011, CORE-014 | Not run |
| AC-CF005-06 | No required milestone command unavailable at release. | CORE-014 | Milestone workers/release (final pass only at release) | Not run |
| AC-CF006-01 | Core compile has no GTK dependency. | CORE-002 | CORE-001, CORE-014 | Not run |
| AC-CF006-02 | Storage does not depend on search/runtime. | CORE-004 | CORE-007 | Not run |
| AC-CF006-03 | Search cannot mutate authoritative library. | CORE-006 | CORE-004, CORE-007 | Not run |
| AC-CF006-04 | Services testable with minimal fake ports. | CORE-007 | CORE-004, CORE-006 | Not run |
| AC-CF006-05 | Runtime composes concrete infrastructure. | CORE-009 | CORE-004, CORE-006, CORE-007 | Not run |
| AC-CF006-06 | No duplicate storage/search abstractions or Markdown derivation. | CORE-007 | CORE-004, CORE-005, CORE-006, CORE-014 | Not run |
| AC-CF006-07 | Shared interfaces have single assigned owner. | CORE-002 | CORE-004, CORE-006, CORE-007, CORE-009; Planner | Not run |
| AC-CF007-01 | No-edit source byte identical. | CORE-010 | CORE-005, CORE-012 | Not run |
| AC-CF007-02 | Protected source preserved or unsafe edit rejected retaining input. | CORE-010 | CORE-005, CORE-012 | Not run |
| AC-CF007-03 | Required formatting matches logical semantics. | CORE-010 | CORE-012 | Not run |
| AC-CF007-04 | Real Vietnamese IME preedit/commit verified. | CORE-012 | CORE-011 | Not run |
| AC-CF007-05 | Logical undo/redo preserves Markdown and checklist. | CORE-010 | CORE-012 | Not run |
| AC-CF007-06 | Clipboard/anchor mapping evidence. | CORE-012 | CORE-010 | Not run |
| AC-CF007-07 | Failed E1/E2 blocks freeze and dependent tasks. | CORE-014 | CORE-010, CORE-012; Planner; enforce at E1/E2 | Not run |
| AC-CF007-08 | No engine change or MVP scope reduction without approval. | CORE-014 | CORE-005, CORE-010, CORE-012; Architect/Human; enforce at E1/E2 | Not run |

Primary counts: CORE-002: 3; CORE-003: 1; CORE-004: 6; CORE-006: 1; CORE-007: 5; CORE-008: 8; CORE-009: 12; CORE-010: 4; CORE-011: 6; CORE-012: 2; CORE-014: 3. Total 51 unique. Tasks without primary AC-CF retain their own acceptance/support obligations.

## 10. Verification gates and blockers

Only G0 passed (docs only); G1–G7 components Not run. All gates require actual evidence, independent review and applicable integrated checks. E1 yields conditional candidate; E2 actual native evidence and approved/merged amendments required before final freeze. Failed gate blocks dependent work; escalate violated invariant, fixture, evidence, alternatives and impact. No silent engine/scope changes.

| Blocker | Owner/gate | Consequence |
|---|---|---|
| BL-001 candidate MSRV 1.92.0 | 001/G1; every new dependency and 014 | Blocks affected task/G1 pending evidence or approved disposition; no unilateral change |
| BL-002 exact dependency versions/features/license/security | 001 and each task | Blocks affected dependency consumer |
| BL-003 GTK 4.22/libadwaita 1.9/GNOME SDK 50 and compiler | 001/G1, 013/G6C | Blocks floor compatibility or packaging gate; host build insufficient |
| BL-004 direct ext4 primitives | 003/G3A | Blocks storage-dependent tasks |
| BL-005 journal crash recovery | 004/G3B, 008/G4D | Blocks lifecycle/destructive tasks |
| BL-006 persistent recovery crash safety | 004/008/011, 012/014 | Blocks affected recovery/runtime/GTK and G7 |
| BL-007 Markdown source mapping/E1 | 005/G4A, 010/G5B | Blocks affected Markdown consumers and editor integration/freeze |
| BL-008 native E2 | 012/G6B | Blocks final freeze, G7, editor-dependent workers |
| BL-009 persistent portal/alias/lock/sync/rename/journal | 013/G6C | Blocks G6C/G7 |
| BL-010 CI enforcement/eligible reviewer identity | 001/G1, Human | Blocks governance gate until verified or approved feasible disposition |
| BL-011 performance | 006/011/012/014 and release | Measure implemented scope, triage unmet targets; mandatory safety/responsiveness |
| BL-012 planning merge/assignment | Planner/Human | Blocks formal CORE-001 Ready |

Host report: Arch Linux x86_64 GNOME 51.2/Wayland, GTK 4.24.2/libadwaita 1.10.0, ext4, Rust 1.100.1; Flatpak/builder absent in supplied report. See TECHNICAL_BASELINE. Do not downgrade or modify host without permission. SDK compatibility needs actual compiler and build, not host inference. CI PR evidence before merge; push-to-main run only after merge. Same GitHub login is not distinct approving reviewer; independent evidence mandatory and Human approves feasible enforcement policy. No settings change by developer. Performance: TESTING §5 actual reference machine, synthetic deterministic fixtures, recorded load/thermal/cache conditions; startup/switch/autosave/search/RSS and recovery scheduling only for implemented scope; final milestone targets at release.

## 11. Proposed CORE-001 package

Session 03, main target, branch core/core-001-workspace-bootstrap, G1. CORE-000 prerequisite met. Exact execution base to be provided by Planner after planning PR merge; no implementation authorization here. Read AGENTS, INDEX, HANDOVER, TASKS, CORE_PLAN, TECHNICAL_BASELINE, CONTRACT_CLARIFICATIONS, ARCHITECTURE, API_CONTRACT, CODING_STANDARD, TESTING, SECURITY, REQUIREMENTS, ADRs, CONTRIBUTING, LICENSE, PR template and all required governance docs. Verify clean worktree, exact base and dependencies before work.

Permitted paths proposed:

```text
Cargo.toml
Cargo.lock
rust-toolchain.toml
.gitignore
crates/notes-core/Cargo.toml
crates/notes-core/src/lib.rs
crates/notes-core/tests/bootstrap.rs
crates/notes-gtk/Cargo.toml
crates/notes-gtk/src/main.rs
crates/notes-gtk/tests/bootstrap.rs
.github/workflows/ci.yml
docs/DEVELOPMENT.md
README.md
```

Two crates; executable rs-notes; app ID io.github.lehs_dev.rs_notes; edition 2024, resolver 3, toolchain 1.100.1, candidate MSRV 1.92.0, GTK 4.22/libadwaita 1.9/GNOME SDK 50, GPL-3.0-or-later. Minimal real entrypoints/tests only, no substantive API or later dependencies. Review exact graph, features/license/security. CI PR and main push: format, Clippy, headless core, workspace build/test, applicable boundary and dependency audit. Read-only permissions, reviewed pinned actions, no secrets or pull_request_target untrusted execution; record reproducible environment, exact jobs/required checks and reviewer constraints. Actual SDK compiler/floor build required (request additional scope if needed; final manifest in 013). No source beyond bootstrap, storage/editor/runtime/advanced placeholders, contract/ADR/ledger/settings changes, no self-merge. English development guide, README status only; no host downgrade/partial upgrade.

| ID | Bootstrap acceptance |
|---|---|
| AC-CORE001-01 | Exactly two crates compile. |
| AC-CORE001-02 | Headless core build/test, no GTK/GIO/GLib. |
| AC-CORE001-03 | Edition/resolver/toolchain pin/lockfile correct. |
| AC-CORE001-04 | Locked development toolchain build/test. |
| AC-CORE001-05 | Candidate MSRV verified or explicit approved disposition. |
| AC-CORE001-06 | GTK/libadwaita feature floor and actual SDK compiler/build evidence. |
| AC-CORE001-07 | Minimal GTK bootstrap and approved binary/app identity. |
| AC-CORE001-08 | Applicable fmt/lint/test pass. |
| AC-CORE001-09 | Real CI checks and main push config; post-merge evidence at G1. |
| AC-CORE001-10 | Dependency features/version/license/advisory review. |
| AC-CORE001-11 | Accurate English development documentation. |
| AC-CORE001-12 | Required job names and approved reviewer/enforcement disposition. |
| AC-CORE001-13 | Scope/contracts respected, no fake success/placeholders. |
| AC-CORE001-14 | PR evidence, limitations, risks and handoff. |

Supporting AC-CF005-01, AC-CF006-01/07; full contract tests later. Relevant ADR-001/009/010/012, TD-001–005/009/012, NFR-006/011/012/014.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p notes-core --locked
cargo test --workspace --locked
cargo build --workspace --locked
cargo +1.100.1 check --workspace --locked
cargo +1.92.0 check --workspace --locked
cargo +1.92.0 test -p notes-core --locked
cargo metadata --locked --format-version 1
cargo tree -e features
cargo tree -p notes-core --locked
rustc --version
cargo --version
pkg-config --modversion gtk4
pkg-config --modversion libadwaita-1
pkg-config --modversion glib-2.0
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion gtk4
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion libadwaita-1
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion glib-2.0
```

Also actual SDK compiler/locked build and reviewed dependency audit commands. Report exact command, environment, SHA, Pass/Fail/Skipped/Not run, logs, blocker and impact; escalate missing tools/SDK, candidate MSRV, stale base, permission/security/scope issues. Deliver real workspace, tests, CI, docs, dependency review and PR template evidence. Proposed PR title: build(core-001): bootstrap Rust workspace, toolchain and CI. Reviewer verifies exact head; Human merges; Planner verifies actual merged SHA and G1 before CORE-002 Ready.

## 12. Integration and Foundation definition of done

Approved task package/exact base → scoped PR → actual tests → independent review tied to head → Human merge → integrated tests and ledger update. New head requires renewed review as applicable. No direct main edits, automatic merge or safety-check bypass. Record head and merge separately. G7 requires merged/verified prerequisites, compiled API, storage/journal/lock/recovery/runtime, minimal GTK lifecycle/Recovery Center, E1/E2 final freeze, real IME/accessibility, actual portal access and safety, CI/build/test/lint, applicable preliminary benchmarks and known limitations, complete capability inventory and 51 AC-CF evidence disposition, no unresolved safety/contract blockers. Human approves exact Foundation SHA before Phase 05. Phase 05 inspects actual code and derives parallel ownership; release requires full applicable FR/NFR and no required unavailable command.

## 13. Change history

Revision 1: initial 15-task proposal. Revision 2 approved PRV-001–011: preserve IDs/DAG/order; CF-001–007 mapping, normal import/export backend 007, mandatory store 004 and lifecycle 008, minimal Recovery Center 011, E1 010/E2 012, gate/ownership revision. No normative amendments.
