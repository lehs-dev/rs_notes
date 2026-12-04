# Task registry

S05 approved on 2026-12-05 (commit 9d2e2e3); initial handover state. This is the shared planning ledger, NOT a Task Package list or authorization to implement. Task Planner (Session 02) owns actual task decomposition and updates after approved baseline merge.

## Specification status
| Stage | Status |
|---|---|
| S01 | 12 ADRs accepted; product/roadmap baseline approved |
| S02 | Approved, commit 9ede84b |
| S03 | Approved, commit d265a62; PoC gates remain |
| S04 | Approved, commit 9a968c8; signatures not compiled |
| S05 | Approved, commit 9d2e2e3 |
| Baseline merge | Pending explicit merge authorization; Human Orchestrator alone approves |
| Implementation | Not started; no task IDs assigned, no build/test |
See [index](INDEX.md) and PR #1 for current status. After merge, Planner records actual main SHA; never use unmerged PR head as the implementation base.

## Task status vocabulary
Proposed → Ready (approved scope, dependencies merged, base/owner set) → In Progress → PR Open → Review/Changes Requested → Approved (human/review evidence) → Merged (actual merge SHA) → Verified (integrated checks). Blocked with reason/owner may occur at any stage; Canceled with human decision. A PR or worker report alone is not merged/verified. Planner updates ledger on repo evidence; no fabricated status.

## Registry fields
Task ID, title, milestone, role/owner, dependency IDs and merge SHAs, base SHA, allowed paths, status, branch, PR URL, acceptance IDs, test evidence, blockers, review/merge SHA and integration verification. Empty registry intentionally: Session 02 generates real tasks after baseline approval. Keep historical IDs stable; don't silently reorder dependencies.

## Planning constraints
Bootstrap platform/application ID/toolchain/GTK/libadwaita/runtime and dependency compatibility; compile core domain/error/public API; prove storage/journal/lock/index/runtime and editor PoC; split parallel workers by ownership after dependencies merge. This is prerequisite guidance, not assigned tasks or a dependency graph. Core safety gates before dependent work; advanced v0.3 not MVP. Planner sets actual task graph and waves, verifies repo after each integration. See [HANDOVER](HANDOVER.md).
