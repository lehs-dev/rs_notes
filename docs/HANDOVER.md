# Architect → Task Planner handover

S05 and final specification baseline approved by Human Orchestrator on 2026-12-05 (commit 9d2e2e3). Original specification PR #1 merged at ff73cd9d24722dc1ca3034030ee6c62cb4f9edd4. CORE-000 TD-001–012 and CF-001–007 approved; see [technical baseline](TECHNICAL_BASELINE.md) and [clarifications](CONTRACT_CLARIFICATIONS.md). Amendment PR #2 merged at 54d8bd06ea707fe581812da42f132c675a58c225; Planner verified actual main and closed CORE-000 at documentation/decision scope (G0). No source code, compiled API, PoC, CI run, build or runtime test exists at this stage.

## 1. Read and verify
Use repository lehs-dev/rs_notes, approved merged main commit (verify actual SHA at handoff). Read [AGENTS](../AGENTS.md), [index](INDEX.md), product, requirements (43 FR, 14 NFR), UX/acceptance (43 matching FR IDs), 12 ADRs, data/storage/editor, architecture/API, coding/testing/security, roadmap, tasks and contributing. Inspect actual files/branch/PR/status; don't assume planned directories exist. User approval records: ADR-001–012 accepted; S02 9ede84b; S03 d265a62; S04 9a968c8; S05/final overall approval 9d2e2e3. No hidden conversation prerequisite.

## 2. Planner responsibilities (not task assignments)
Analyze current state; resolve approved platform/bootstrap decisions with human; derive dependency DAG, core tasks sequentially where required, identify independent work, explicit module/file ownership, shared-file coordinator, integration waves and acceptance mapping. Every task must have a merged base/dependencies or explicit approved integration base; mark blocked if missing. Core prerequisites include workspace/toolchain and public contract compilation, storage integrity and runtime protocol, native editor PoC before editor-dependent parallel work. Do not treat advanced editor table/folding or external watcher as MVP. Keep actual task IDs and status in TASKS, update after each integration. Reviewers independently verify, human merges, Codex local whole-system verification.

## 3. Approved technical baseline and remaining validation gates
| Item | Required disposition before dependent work |
|---|---|
| Application ID | TD-001 approved io.github.lehs_dev.rs_notes; verify namespace and Flatpak/GApplication/Desktop/AppStream consistency |
| Platform baseline | TD-002–004 approved Arch Linux x86_64 GNOME/Wayland, Rust 2024/1.100.1, GTK 4.22/libadwaita 1.9/GNOME 50; candidate MSRV 1.92.0, SDK/compiler compatibility pending. Host report not proof. |
| Exact dependency versions | Review maintained parser/YAML/FTS5/Unicode/OS lock bindings, license/security, choose compatible versions and lockfile; no assumption bundled feature names |
| Editor PoC | E1 pure conditional candidate and E2 native integrated PoC per CF-007; compile and approve amendments before final freeze/dependent workers |
| Storage PoC | Atomic sync semantics/no-replace, journal crash recovery, cooperative lock, external writer race limitation, path containment; document supported FS |
| Flatpak | Prove persistent user-mediated custom-directory access and denial/restart; no broad permission workaround without approval |
| Draft recovery | TD-010 mandatory in Core Foundation; CF-002/004 recovery identity, schema, scheduling and crash/cleanup verification |
| Benchmarks | TD-011 actual development machine approved, synthetic deterministic dataset; NFR targets not measured |
| CI/branch protection | TD-012 independent process review + real CI checks; distinct eligible GitHub reviewer identity/enforcement unverified; settings only with separate approval |
| Advanced v0.3 | Table/fold/section markers, URI/export, watcher reconciliation and search-provider privacy validated at milestone; don't implement prematurely |
No PoC failure authorizes silent WebKit/Relm4 replacement, storage schema or public contract changes. Escalate material choices to Architect/Human. English documentation approved with the S05 baseline.

## 4. Task Package template (self-contained prompt)
```text
Role: [Session 03 Core Developer / Worker Session]
Task ID: [unique stable ID]
Title:
Objective:
Context and relevant FR/NFR/ADR:
Repository URL: https://github.com/lehs-dev/rs_notes.git
Base branch and exact commit SHA:
Required reading: AGENTS.md + named docs/sections/source/tests
Dependencies: IDs, merged commit evidence, start conditions
Scope and permitted modules/files (including tests/docs):
Shared-file ownership / coordination:
Required interface and contract (version/section):
Prohibited changes / out-of-scope:
Functional requirements:
Nonfunctional/security/data-safety requirements:
Acceptance criteria with observable checks:
Test commands, fixtures, target environment and required evidence:
Deliverables:
Branch name:
PR target:
Completion criteria and stop/escalation conditions:
Reporting: changed files, decisions/dependencies, actual tests/results,
not-run reasons, risks, commit SHA, PR URL.
Do not self-merge, change architecture/contracts or work outside scope.
```
Planner fills every relevant field; if independent execution impossible, split into waves or explicitly block. No task relies on previous private chat. Preserve role and human authority.

## 5. Handover readiness
Architect's approved specification deliverables present; verify links, ADR statuses, FR coverage, license, governance, deferred gates and review checklist. Original baseline and CORE-000 amendment merged. Human approved Planning Revision 2 (PRV-001–011); see [CORE_PLAN](CORE_PLAN.md) and [TASKS](TASKS.md) for DAG, all 51 AC-CF mappings and ledger. CORE-001 technically preparable but formal Ready requires planning PR merge, exact verified base and explicit assignment; CORE-002 requires merged/verified CORE-001 and G1. No application task is authorized by this planning document. Do not mark product implemented or tested. Release remains human decision after all engineering gates.
