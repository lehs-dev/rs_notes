# Specification index

Status: S01–S05, 2026-12-05. Twelve ADRs accepted; S02 approved by Human Orchestrator on 2026-12-05 (commit 9ede84b); S03 approved on 2026-12-05 (commit d265a62); S04 approved on 2026-12-05 (commit 9a968c8); S05 and the full specification baseline approved by Human Orchestrator on 2026-12-05 (commit 9d2e2e3). PR #1 merged at ff73cd9d24722dc1ca3034030ee6c62cb4f9edd4. CORE-000 TD-001–012 and CF-001–007 approved on 2026-12-05; PR #2 merged at 54d8bd06ea707fe581812da42f132c675a58c225; Planner verified G0 (documentation only). Remaining compatibility/implementation gates are in HANDOVER. Repository documentation is in English; discussions may be in Vietnamese. The merged specification and amendment are the approved technical/contract baseline. Core Planning Revision 2 is Human-approved; its documentation PR must merge before formal assignment.

| Stage | Deliverables | Status |
|---|---|---|
| S01 | PRODUCT_SPEC, REQUIREMENTS, ROADMAP, ADRs | Approved baseline; ADRs accepted |
| S02 | UX_SPEC, ACCEPTANCE_CRITERIA | Approved (2026-12-05) |
| S03 | STORAGE_SPEC, DATA_MODEL, EDITOR_SPEC | Approved (2026-12-05); PoC gates remain |
| S04 | ARCHITECTURE, API_CONTRACT | Approved (2026-12-05); compile/PoC gates remain |
| S05 | AGENTS, CONTRIBUTING, CODING_STANDARD, TESTING, SECURITY, TASKS, HANDOVER, PR template, LICENSE | Approved and merged in PR #1 |
| CORE-000 | TECHNICAL_BASELINE, CONTRACT_CLARIFICATIONS and amended specs | Approved and merged in PR #2; G0 documentation verified; implementation not run |

Read [PRODUCT_SPEC](PRODUCT_SPEC.md), [REQUIREMENTS](REQUIREMENTS.md), [ROADMAP](ROADMAP.md), and [ADR index](adr/README.md). Read [UX_SPEC](UX_SPEC.md) and [ACCEPTANCE_CRITERIA](ACCEPTANCE_CRITERIA.md) for S02. Read [DATA_MODEL](DATA_MODEL.md), [STORAGE_SPEC](STORAGE_SPEC.md) and [EDITOR_SPEC](EDITOR_SPEC.md) for S03. Read [ARCHITECTURE](ARCHITECTURE.md) and [API_CONTRACT](API_CONTRACT.md) for S04. Read [AGENTS](../AGENTS.md), [CONTRIBUTING](../CONTRIBUTING.md), [CODING_STANDARD](CODING_STANDARD.md), [TESTING](TESTING.md), [SECURITY](SECURITY.md), [TASKS](TASKS.md), [HANDOVER](HANDOVER.md), [PR template](../.github/PULL_REQUEST_TEMPLATE.md) and [LICENSE](../LICENSE). Source and CI implementation remain pending; no empty source placeholders.

Read [TECHNICAL_BASELINE](TECHNICAL_BASELINE.md) and [CONTRACT_CLARIFICATIONS](CONTRACT_CLARIFICATIONS.md) before CORE-001/002; 51 acceptance scenarios supplement existing FR/NFR without renumbering. Read [CORE_PLAN](CORE_PLAN.md) for approved Revision 2, the 15-task DAG, ownership, AC-CF mapping and gates. TASKS.md remains Planner-owned.

## Governance
Repository-first, role/task/branch isolation, contract-first, independent execution, PR review, actual testing evidence, security, transparency and human authority apply. No direct main changes, force pushes, or merges without approval. Record conflicts and unresolved decisions; do not infer approval. The architect owns specification, the planner owns task decomposition, developers implement scoped tasks, the reviewer independently checks integration, Codex verifies locally, and the Human Orchestrator decides release. The planner starts only after the approved baseline is merged and dependencies are understood.
