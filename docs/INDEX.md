# Specification index

Status: S01–S05, 2026-12-05. Twelve ADRs accepted; S02 approved by Human Orchestrator on 2026-12-05 (commit 9ede84b); S03 approved on 2026-12-05 (commit d265a62); S04 approved on 2026-12-05 (commit 9a968c8); S05 proposed for final review. Remaining unapproved details are proposals. Repository documents are in English provisionally; discussions may be in Vietnamese. This branch is not the approved main baseline until reviewed and merged.

| Stage | Deliverables | Status |
|---|---|---|
| S01 | PRODUCT_SPEC, REQUIREMENTS, ROADMAP, ADRs | Draft recorded; ADRs accepted |
| S02 | UX_SPEC, ACCEPTANCE_CRITERIA | Approved (2026-12-05) |
| S03 | STORAGE_SPEC, DATA_MODEL, EDITOR_SPEC | Approved (2026-12-05); PoC gates remain |
| S04 | ARCHITECTURE, API_CONTRACT | Approved (2026-12-05); compile/PoC gates remain |
| S05 | AGENTS, CONTRIBUTING, CODING_STANDARD, TESTING, SECURITY, TASKS, HANDOVER, PR template, LICENSE | Draft recorded; final review pending |

Read [PRODUCT_SPEC](PRODUCT_SPEC.md), [REQUIREMENTS](REQUIREMENTS.md), [ROADMAP](ROADMAP.md), and [ADR index](adr/README.md). Read [UX_SPEC](UX_SPEC.md) and [ACCEPTANCE_CRITERIA](ACCEPTANCE_CRITERIA.md) for S02. Read [DATA_MODEL](DATA_MODEL.md), [STORAGE_SPEC](STORAGE_SPEC.md) and [EDITOR_SPEC](EDITOR_SPEC.md) for S03. Read [ARCHITECTURE](ARCHITECTURE.md) and [API_CONTRACT](API_CONTRACT.md) for S04. Read [AGENTS](../AGENTS.md), [CONTRIBUTING](../CONTRIBUTING.md), [CODING_STANDARD](CODING_STANDARD.md), [TESTING](TESTING.md), [SECURITY](SECURITY.md), [TASKS](TASKS.md), [HANDOVER](HANDOVER.md), [PR template](../.github/PULL_REQUEST_TEMPLATE.md) and [LICENSE](../LICENSE). Source and CI implementation remain pending; no empty source placeholders.

## Governance
Repository-first, role/task/branch isolation, contract-first, independent execution, PR review, actual testing evidence, security, transparency and human authority apply. No direct main changes, force pushes, or merges without approval. Record conflicts and unresolved decisions; do not infer approval. The architect owns specification, the planner owns task decomposition, developers implement scoped tasks, the reviewer independently checks integration, Codex verifies locally, and the Human Orchestrator decides release. The planner starts only after the approved baseline is merged and dependencies are understood.
