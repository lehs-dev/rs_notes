# Contributing to RS Notes

S05 draft. Read [AGENTS.md](AGENTS.md) before changes; [architecture](docs/ARCHITECTURE.md), [API](docs/API_CONTRACT.md), [coding](docs/CODING_STANDARD.md), [testing](docs/TESTING.md), [security](docs/SECURITY.md) are the proposed engineering baseline. Human Orchestrator approves all merges.

## Git workflow
1. Obtain task package; inspect base and dependency merges, target and allowed paths. Fetch current refs and check clean working tree; don't discard existing user edits. If base differs from task, notify planner before changing scope.
2. Create branch from exact assigned SHA, named `core/<task-id>-<slug>`, `feat/<task-id>-<slug>`, `fix/<task-id>-<slug>`, `docs/<task-id>-<slug>` or `test/<task-id>-<slug>` (lowercase slug; existing architect branch exception). One task/related approved group per branch. No direct main commit or force push. No branch deletion or update of another session's branch without permission.
3. Implement only assigned files, keep commits focused and descriptive (Conventional Commits style: feat/fix/docs/test/refactor/build/ci/chore, optional scope). Include Task ID in PR and preferably commit body. No secrets/generated target/temporary libraries; commit Cargo.lock for app workspace when authorized. Avoid unrelated formatting.
4. Run relevant checks, inspect diff and status. Open PR against assigned target (main unless integration branch expressly assigned); fill template, use draft if incomplete, link task/issue and dependencies. Never report unrun tests as passed.
5. Integration Reviewer independently checks actual diff, tests, architecture, requirement coverage, security, shared files, integration order and semantic conflicts. Worker resolves findings on own branch; new commits may invalidate prior review. Human approves and merges only verified head; reviewer recommendation is not merge authority.
6. After authorized merge, Planner updates task status with merge SHA and reevaluates dependency graph; reviewer checks integrated build/tests, not just individual PR. If conflict, coordinate ownership and rebase/merge strategy; no history rewrite or force push without human approval.

## Review and contract changes
Major behavior, architecture, public API, storage/schema, dependency platform, security or release change: document rationale, affected requirements/consumers, migration/compatibility/test plan, alternatives and risks; obtain architect and human approval before implementation. ADR supersedes only after approval; preserve old record. Small implementation choices within task allowed, document consequential ones. No task expands scope by editing docs to justify code. If docs conflict, file issue or report, don't silently reconcile. No bypass branch rules/CI.

## Local verification
Once Cargo workspace exists, run commands from [TESTING](docs/TESTING.md). Check target platform versions and dependencies documented by bootstrap task; do not assume a particular installed GTK/Flatpak runtime. Use isolated temporary test libraries, never user's real library. No build/test claim for docs-only PR. CI configuration is implementation work once build targets exist; don't add workflow that pretends nonexistent crate passes. License: GPL-3.0-or-later; see [LICENSE](LICENSE). Contributions should be compatible with project license; no copied code/assets without permission and license review.
