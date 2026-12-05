# Task registry

Planner-owned ledger, not an assignment. Revision 2 (PRV-001–011) approved by Human on 2026-12-05. See [CORE_PLAN](CORE_PLAN.md) for scopes, DAG, 51 AC-CF mappings, gates and ownership.

## Baseline
- S01–S05 approved and [PR #1](https://github.com/lehs-dev/rs_notes/pull/1) merged at `ff73cd9d24722dc1ca3034030ee6c62cb4f9edd4`.
- TD-001–012 and CF-001–007 approved; [PR #2](https://github.com/lehs-dev/rs_notes/pull/2) merged at `54d8bd06ea707fe581812da42f132c675a58c225`, verified by Planner.
- CORE-000 Verified (documentation/decision only); G0 passed. All implementation gates and 51 AC-CF Not run.
- CORE-001 merged and integrated CI verified. Human Orchestrator confirmed G1 closure and authorized CORE-002–014 under PD-012–018 (Core Fast Track). Historical native/SDK evidence is inherited, not newly executed. The final IR-001 reviewer disposition was not present in retrieved GitHub comments at CORE-002 intake; Human closure is the authorization source.

## Task status vocabulary

Proposed → Ready (approved scope, dependencies merged, required gates satisfied, base/owner set) → In Progress → PR Open → Review/Changes Requested → Approved (human/review evidence) → Merged (actual merge SHA) → Verified (integrated checks). Blocked with reason/owner may occur at any stage; Canceled with human decision. A PR or worker report alone is not merged/verified. Planner updates ledger on repo evidence.

## Registry

Implementation owner proposed Session 03; milestone Core Foundation (v0.1 plus scoped safety-critical v0.2 backend and editor PoC), target main, independent Session 04 review. Planned branches do not imply creation.

| ID | Title | Owner | Direct deps | Gate | Status | Branch |
|---|---|---|---|---|---|---|
| CORE-000 | Technical Baseline Resolution | 01/Human; 02 closure | PR #1 | G0 | Verified (documentation only) | `docs/core-000-contract-clarifications` |
| CORE-001 | Workspace, Toolchain & CI | 03 | CORE-000 | G1 | Verified (Human G1 closure; see evidence) | `core/core-001-workspace-bootstrap` |
| CORE-002 | Domain, Errors & Public API | 03 | CORE-001 | G2 | Verified | `core/core-002-domain-api` |
| CORE-003 | Storage Primitives & Safety PoC | 03 | CORE-002 | G3A | Verified | `core/core-003-storage-primitives` |
| CORE-004 | Library Format, Catalog & Recovery Journal | 03 | CORE-003 | G3B | PR Open | `core/core-004-storage-journal` |
| CORE-005 | Markdown Parsing & Derived Text | 03 | CORE-002 | G4A | Verified | `core/core-005-markdown` |
| CORE-006 | Search Engine & Rebuildable Index | 03 (proposed) | CORE-004, CORE-005 | G4B | Blocked (dependencies) | `core/core-006-search-index` |
| CORE-007 | Library & Note Lifecycle Services | 03 (proposed) | CORE-004, CORE-005, CORE-006 | G4C | Blocked (dependencies) | `core/core-007-lifecycle-services` |
| CORE-008 | Destructive Operations & Recovery Services | 03 (proposed) | CORE-007 | G4D | Blocked (dependencies) | `core/core-008-trash-recovery` |
| CORE-009 | Core Runtime & Command Protocol | 03 (proposed) | CORE-008 | G5A | Blocked (dependencies) | `core/core-009-runtime` |
| CORE-010 | Pure Editor Engine | 03 | CORE-005 | G5B/E1 | Verified | `core/core-010-editor-engine` |
| CORE-011 | GTK Application, Bridge & Autosave Coordinator | 03 (proposed) | CORE-009, CORE-010 | G6A | Blocked (dependencies) | `core/core-011-gtk-bridge` |
| CORE-012 | Native GtkTextView Editor PoC | 03 (proposed) | CORE-011 | G6B/E2 | Blocked (dependencies) | `core/core-012-native-editor-poc` |
| CORE-013 | Flatpak & Directory Access PoC | 03 (proposed) | CORE-011 | G6C | Blocked (dependencies) | `core/core-013-flatpak-poc` |
| CORE-014 | Integrated Core Foundation Verification | 03 (proposed) | CORE-012, CORE-013 | G7 | Blocked (dependencies) | `test/core-014-foundation-verification` |

### CORE-000 historical evidence
Base `ff73cd9d24722dc1ca3034030ee6c62cb4f9edd4`; PR #2 head `a530857ab7b548e91e41447783a524d74808df8c`; merge `54d8bd06ea707fe581812da42f132c675a58c225`. Scope 18 Markdown files (2 new, 16 modified), no code. TD/CF/51 distinct AC-CF, 43 matching FR, 14 NFR and 12 ADR verified. Documentation closure passed; implementation Not run.

### Pending implementation records

| Task | Primary AC-CF IDs (support in plan) | Planned ownership | Base / PR / merge / evidence | Blocker |
|---|---|---|---|---|
| CORE-001 | Task-specific and supporting criteria | Workspace/crate manifests, Cargo.lock, rust-toolchain.toml, .gitignore, minimal entrypoints and bootstrap tests, CI, DEVELOPMENT.md and README status. | Base `3581ef565d14af3ee40c87885ddc92f3866934d7`; [PR #4](https://github.com/lehs-dev/rs_notes/pull/4), head `a263cc93aa8032bf3e48fceb54c06594c2a0de11`; merge `80e740fc712ae9d882e776f6dd183cb10ea58d26`; [integrated CI 6/6](https://github.com/lehs-dev/rs_notes/actions/runs/47438591113); historical local [evidence](https://github.com/lehs-dev/rs_notes/pull/4#issuecomment-7425086510), original head `ae0f96052101d6f228fa46518421429bc12f0f8b`; application input equivalence verified. | Human confirmed G1 closed; historical SDK command printed Cargo status but did not propagate outer shell status. |
| CORE-002 | AC-CF005-01, AC-CF006-01, AC-CF006-07 | core/src/domain/, api/, error.rs, lib.rs and shared clock/ID seams; contract tests. | Base `80e740fc712ae9d882e776f6dd183cb10ea58d26`; [PR #5](https://github.com/lehs-dev/rs_notes/pull/5) head `9b4fe96468aec6e0054c63c2c92dfb0e7379f2e4`; merge `1532cb31e41860f7967b7b384adbde85fca278f2`; [PR CI](https://github.com/lehs-dev/rs_notes/actions/runs/47442251315) and [integrated CI](https://github.com/lehs-dev/rs_notes/actions/runs/47443338643) 6/6; [G2 evidence](https://github.com/lehs-dev/rs_notes/pull/5#issuecomment-7426683098). | Human review disposition and delegated merge; no separate formal reviewer approval claimed. |
| CORE-003 | AC-CF001-02 | core/src/storage/ primitives; owned tests/fixtures. | Base `1e60b0b6400cb626981c287bd0826d62f06c0ce3`; [PR #8](https://github.com/lehs-dev/rs_notes/pull/8), head `5a0ae24096f11ba1536a185d10ce9ec2ff2cdbca`; merge `00e5aefb8f48c382dfbe9b8b8d4baee8abd9468d`; [native evidence](https://github.com/lehs-dev/rs_notes/pull/8#issuecomment-7428952885), [integrated CI](https://github.com/lehs-dev/rs_notes/actions/runs/47459247980) 6/6. | G3A closed; journal crash/restart separate |
| CORE-004 | AC-CF002-01, AC-CF002-07, AC-CF004-01, AC-CF004-03, AC-CF004-09, AC-CF006-02 | core/src/storage/ codecs/catalog/journal/recovery; ports/storage.rs; tests. | Base `00e5aefb8f48c382dfbe9b8b8d4baee8abd9468d`; [PR #9](https://github.com/lehs-dev/rs_notes/pull/9), evidence in PR discussion. | Journal/recovery crash evidence pending |
| CORE-005 | Task-specific and supporting criteria | core/src/markdown/ and owned fixtures. | Base `1532cb31e41860f7967b7b384adbde85fca278f2`; [PR #6](https://github.com/lehs-dev/rs_notes/pull/6) head `07bc8c4eaade31494531826e2e28cf46bebb34b9`; merge `17fbe52f25da2b1dbe1a20b2dc9cc99f93b48c76`; [PR CI](https://github.com/lehs-dev/rs_notes/actions/runs/47444598210) and [integrated CI](https://github.com/lehs-dev/rs_notes/actions/runs/47445691907) 6/6; [G4A evidence](https://github.com/lehs-dev/rs_notes/pull/6#issuecomment-7426990443). | E1 remains a separate gate |
| CORE-006 | AC-CF006-03 | core/src/search/, ports/search.rs; tests. | Unassigned / none / none / Not run | CORE-004, CORE-005 not verified |
| CORE-007 | AC-CF001-04, AC-CF001-05, AC-CF001-07, AC-CF006-04, AC-CF006-06 | core/src/services/ library/note/folder/settings/import/export; tests. | Unassigned / none / none / Not run | CORE-004, CORE-005, CORE-006 not verified |
| CORE-008 | AC-CF002-02, AC-CF002-03, AC-CF002-04, AC-CF002-05, AC-CF002-06, AC-CF004-02, AC-CF004-06, AC-CF004-07 | core/src/services/ trash/recovery/draft export; exact durable-save seam assigned from 007; tests. | Unassigned / none / none / Not run | CORE-007 not verified |
| CORE-009 | AC-CF001-01, AC-CF001-03, AC-CF003-01, AC-CF003-02, AC-CF003-03, AC-CF003-04, AC-CF003-05, AC-CF003-06, AC-CF005-02, AC-CF005-03, AC-CF005-05, AC-CF006-05 | core/src/runtime/, scoped module exports and tests. | Unassigned / none / none / Not run | CORE-008 not verified |
| CORE-010 | AC-CF007-01, AC-CF007-02, AC-CF007-03, AC-CF007-05 | core/src/editor/, explicitly scoped markdown seam; pure fixtures. | Base `17fbe52f25da2b1dbe1a20b2dc9cc99f93b48c76`; [PR #7](https://github.com/lehs-dev/rs_notes/pull/7) head `54a9b6749efc5ccffc1e349d4ec14d4c36c48452`; merge `1e60b0b6400cb626981c287bd0826d62f06c0ce3`; [PR CI](https://github.com/lehs-dev/rs_notes/actions/runs/47454824178) and [main CI](https://github.com/lehs-dev/rs_notes/actions/runs/47455237156) 6/6; [integrated E1 evidence](https://github.com/lehs-dev/rs_notes/pull/7#issuecomment-7428426474). | Conditional E1 only; E2/final freeze pending. |
| CORE-011 | AC-CF001-06, AC-CF003-07, AC-CF004-04, AC-CF004-05, AC-CF004-08, AC-CF005-04 | gtk/src/main.rs, application.rs, window.rs, bridge/, state/, controllers/, views/recovery/ (proposed), i18n.rs, resources/, po/, tests. | Unassigned / none / none / Not run | CORE-009, CORE-010 not verified |
| CORE-012 | AC-CF007-04, AC-CF007-06 | gtk/src/editor/; explicitly assigned shared window/controller integration; native tests. | Unassigned / none / none / Not run | CORE-011 not verified |
| CORE-013 | Task-specific and supporting criteria | data/, packaging/flatpak/, gtk/src/integration/, scoped actions and packaging CI; tests. | Unassigned / none / none / Not run | CORE-011 not verified |
| CORE-014 | AC-CF005-06, AC-CF007-07, AC-CF007-08 | Assigned integration tests/fixtures and evidence docs; report implementation defects for separate fix scope. | Unassigned / none / none / Not run | CORE-012, CORE-013 not verified |

Order: CORE-000 → CORE-001 → CORE-002 → CORE-005 → CORE-010 → CORE-003 → CORE-004 → CORE-006 → CORE-007 → CORE-008 → CORE-009 → CORE-011 → CORE-012 → CORE-013 → CORE-014. CORE-002 Ready only after CORE-001 merged and G1 verified. CORE-014 may be evidence-only without PR if no files change.

## Required fields on assignment and handoff
Task ID/title/milestone, owner, dependency IDs and actual merge SHAs, exact base, allowed paths, status, branch, PR URL/head, acceptance IDs, commands/environment/results, blockers and owners, independent review evidence, Human merge SHA and integrated verification. See [HANDOVER](HANDOVER.md) for Task Package template. Shared-file coordinator Session 03 within explicit scope; Planner controls ownership and status. No future SHA or PR invented.
