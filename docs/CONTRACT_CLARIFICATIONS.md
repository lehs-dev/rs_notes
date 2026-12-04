# CORE-000 — Approved contract clarifications

Human Orchestrator approved CF-001–007 and authorized a documentation-only PR on 2026-12-05. This traceability register records approved decisions; normative details are in the amended specifications. Merge authorization is separate. No change to ADR-001–012, no new FR/NFR IDs, no application implementation. Existing specification base is `ff73cd9d24722dc1ca3034030ee6c62cb4f9edd4`. All acceptance rows below are requirements, **Not run**. Only Core Task IDs supplied by Planner/Human are mapped; remaining task names descriptive until Planner assigns actual IDs. The 15-task DAG/Task Packages are not present in the source baseline. Planner owns TASKS.md and final mapping.

## CF-001 — Export destination inspection and scope

- Classification: Inconsistency / scope ambiguity.
- Approved resolution: Core-only export, App scope inspection/draft, Library scope authoritative export; 5-minute monotonic one-use bound token; reject unsafe/uncertain protected paths; no GTK fallback writer.
- Contract files/sections: API_CONTRACT §§1–3,6,10; STORAGE_SPEC §§1,3,4,6; SECURITY §2; UX_SPEC §§6,9; TESTING §4.
- Traceability: FR-002,003,027,042; NFR-009,011–014.
- Affected tasks: CORE-002,004,007,009; export/bridge tasks.
- Gate: Contract compile, temporary filesystem tests, alias/symlink and overwrite fault injection, actual portal validation.

| ID | Acceptance scenario (not run) |
|---|---|
| AC-CF001-01 | App-scoped inspection works without active library. |
| AC-CF001-02 | NoReplace never overwrites target that appears after inspection. |
| AC-CF001-03 | Expired, reused or wrong-destination token rejected. |
| AC-CF001-04 | Changed target identity/revision before execution detected; residual external race documented. |
| AC-CF001-05 | Protected library/private data not overwritten through tested aliases; uncertain portal mapping rejected. |
| AC-CF001-06 | Worker failure never invokes GTK filesystem writer; retain/copy draft. |
| AC-CF001-07 | Pre-publication failure preserves old file/draft; post-publication uncertain outcome explicit. |

## CF-002 — Recovery identity and generation safety

- Classification: Inconsistency / critical data integrity.
- Approved resolution: Separate RecoveryId and persistent origin; session-bound streams, version-checked App list/read/discard, durable same-stream cleanup only, late snapshot watermark.
- Contract files/sections: DATA_MODEL §§1–2,6–7; STORAGE_SPEC §6; API_CONTRACT §§1,3–6; TESTING §4.
- Traceability: FR-002,003,042; NFR-009,011–014.
- Affected tasks: CORE-002,004,007,009; recovery UI task.
- Gate: Deterministic multi-session, generation ordering, restart and cleanup fault tests.

| ID | Acceptance scenario (not run) |
|---|---|
| AC-CF002-01 | Two sessions of same note retain independent streams. |
| AC-CF002-02 | Higher generation from session B cannot delete session A snapshot. |
| AC-CF002-03 | Snapshot newer than durable generation retained. |
| AC-CF002-04 | Wrong/stale key, origin, version or generation discard rejected. |
| AC-CF002-05 | Late snapshot cannot recreate resolved stream. |
| AC-CF002-06 | Cleanup failure does not falsify note save durability. |
| AC-CF002-07 | Copied library with same LibraryId does not automatically claim original recovery. |

## CF-003 — Runtime shutdown admission barrier

- Classification: Concurrency ambiguity / critical accepted-write integrity.
- Approved resolution: Two phases; reserved shutdown slot, atomic admission closure to all producers, ordered drain, explicit completion/failure and nonblocking GTK.
- Contract files/sections: API_CONTRACT §§2–3,5–6,10; ARCHITECTURE §§3,5; UX_SPEC §6; TESTING §4.
- Traceability: FR-002,003; NFR-009,011,014.
- Affected tasks: CORE-002,007,009; GTK bridge/controller.
- Gate: Deterministic barrier/queue saturation, concurrent producer and worker-failure injection, bridge lifecycle tests.

| ID | Acceptance scenario (not run) |
|---|---|
| AC-CF003-01 | Shutdown accepted at full ordinary queue. |
| AC-CF003-02 | Concurrent submit/shutdown cannot strand accepted request beyond barrier. |
| AC-CF003-03 | Accepted mutations processed in admission order. |
| AC-CF003-04 | Post-barrier normal requests rejected without effects. |
| AC-CF003-05 | Stopped completion only after resource/lock release. |
| AC-CF003-06 | Failure never reported as graceful shutdown; unknown outcomes reconciled. |
| AC-CF003-07 | GTK stays responsive during drain; no blocking main-thread join. |

## CF-004 — Persistent recovery lifecycle

- Classification: Approved TD-010 previously deferred / critical crash safety.
- Approved resolution: Mandatory foundation; one private TOML snapshot v1 per stream; application recovery lock; ~250 ms debounce/~2 s scheduling maximum, independent note save; no auto-expiry or overwrite.
- Contract files/sections: STORAGE_SPEC §§1,6,9; DATA_MODEL §§1–2; API_CONTRACT §§1,3–6; UX_SPEC §6; SECURITY §§2–4; TESTING; HANDOVER §3; ROADMAP.
- Traceability: FR-002,003,042; NFR-003,009,011–014.
- Affected tasks: CORE-002,004,007,009; recovery UI/controller.
- Gate: Byte fixtures, process-kill/restart, fault injection, lock/mode, scheduling and UI validation.

| ID | Acceptance scenario (not run) |
|---|---|
| AC-CF004-01 | Exact UTF-8 body round-trip including CRLF. |
| AC-CF004-02 | Restart after durable snapshot restores persisted generation for explicit user recovery. |
| AC-CF004-03 | Fault/crash stages leave prior durable or newly published complete snapshot on supported FS; uncertain publication not called durable. |
| AC-CF004-04 | Recovery never automatically overwrites authoritative note. |
| AC-CF004-05 | Snapshot failure visible, latest RAM draft retained; note save independently possible. |
| AC-CF004-06 | Valid snapshot readable and exportable without active library when store and validated external destination are available; stale recovery version rejected, no fabricated runtime NoteVersion. |
| AC-CF004-07 | No auto-age deletion of unresolved recovery. |
| AC-CF004-08 | Continuous edits schedule recovery without indefinite debounce; no IME preedit. |
| AC-CF004-09 | Private mode, stable lock and origin validation verified. |

## CF-005 — Staged public API

- Classification: Planning concern / contract lifecycle.
- Approved resolution: Full stable MVP public types in CORE-002; editor provisional; typed CapabilityUnavailable/NoChange, GetCapabilities; no v0.3 placeholders.
- Contract files/sections: API_CONTRACT §§1–3,6–7,9–10; ARCHITECTURE §§2,8; TESTING §6; TASKS (Planner).
- Traceability: MVP FR by command; NFR-011,014.
- Affected tasks: CORE-002,007,009; command implementation tasks.
- Gate: Compile/Send boundary, command/reply and unavailable path tests, milestone coverage.

| ID | Acceptance scenario (not run) |
|---|---|
| AC-CF005-01 | MVP public types compile without GTK. |
| AC-CF005-02 | Unimplemented handler returns typed unavailable. |
| AC-CF005-03 | Unavailable has no mutation/panic/fake success. |
| AC-CF005-04 | UI hides/disables unimplemented capability; independent access checks. |
| AC-CF005-05 | Capability only enabled for real implementation; Verified requires evidence. |
| AC-CF005-06 | No required milestone command unavailable at release. |

## CF-006 — Private port ownership

- Classification: Ownership/dependency ambiguity.
- Approved resolution: Crate-private ports; CORE-004 storage, CORE-006 search, CORE-007 services, CORE-009 runtime root; CORE-002 shared types/seams; no generic framework.
- Contract files/sections: ARCHITECTURE §§1–2; API_CONTRACT §8; CODING_STANDARD; TESTING §§1,6.
- Traceability: FR-001–008,011–016,026–027,042; NFR-009–011,014.
- Affected tasks: CORE-002,004,006,007,009.
- Gate: Dependency review, compile, minimal fake ports, mutation/index ordering tests.

| ID | Acceptance scenario (not run) |
|---|---|
| AC-CF006-01 | Core compile has no GTK dependency. |
| AC-CF006-02 | Storage does not depend on search/runtime. |
| AC-CF006-03 | Search cannot mutate authoritative library. |
| AC-CF006-04 | Services testable with minimal fake ports. |
| AC-CF006-05 | Runtime composes concrete infrastructure. |
| AC-CF006-06 | No duplicate storage/search abstractions or Markdown derivation. |
| AC-CF006-07 | Shared interfaces have single assigned owner. |

## CF-007 — Editor PoC and contract freeze

- Classification: Deferred decision / validation gate.
- Approved resolution: E1 pure fixtures conditional candidate; E2 integrated real native PoC before final freeze; reject lossy edits; escalation/amendment; no engine substitution.
- Contract files/sections: EDITOR_SPEC §§1–6,8–9; API_CONTRACT §§7,10; ARCHITECTURE §8; TESTING §§4,6; HANDOVER.
- Traceability: FR-002–003,009,017–024,041; NFR-002–003,005,007–009,011,013–014.
- Affected tasks: CORE-002; Markdown, pure editor, native PoC, GTK integration tasks.
- Gate: E1 fixture/semantic/undo checks, E2 actual GNOME/Wayland IME/anchors/clipboard/history and approval/merge evidence.

| ID | Acceptance scenario (not run) |
|---|---|
| AC-CF007-01 | No-edit source byte identical. |
| AC-CF007-02 | Protected source preserved or unsafe edit rejected retaining input. |
| AC-CF007-03 | Required formatting matches logical semantics. |
| AC-CF007-04 | Real Vietnamese IME preedit/commit verified. |
| AC-CF007-05 | Logical undo/redo preserves Markdown and checklist. |
| AC-CF007-06 | Clipboard/anchor mapping evidence. |
| AC-CF007-07 | Failed E1/E2 blocks freeze and dependent tasks. |
| AC-CF007-08 | No engine change or MVP scope reduction without approval. |

## Handoff and limitations

CORE-000 records decisions, not implementation evidence. CORE-002 must use amended public types after authorized merge and prerequisites. CORE-001 must respect actual DAG and assignment. Review source-specific residual risks: ordinary rename is not external CAS, path/portal aliases may be unverifiable, process crash cannot guarantee latest RAM content or terminal completion, MSRV/SDK compatibility unverified, E1/E2 pending, GitHub formal reviewer identity not established. Task Planner maps all rows to tasks and actual verification gates, records merged SHA, and resolves blockers before assigning dependent work. See [technical baseline](TECHNICAL_BASELINE.md), [handover](HANDOVER.md), [API](API_CONTRACT.md), [storage](STORAGE_SPEC.md), [architecture](ARCHITECTURE.md), [editor](EDITOR_SPEC.md), [testing](TESTING.md).
