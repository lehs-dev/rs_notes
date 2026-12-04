# Architect → Task Planner handover

S05 and final specification baseline approved by Human Orchestrator on 2026-12-05 (commit 9d2e2e3). Session 01 delivers specification only through PR #1. Explicit merge authorization and verified merged main SHA are required before Session 02 begins implementation planning. No source code, compiled API, PoC, CI run, build or runtime test exists at this stage.

## 1. Read and verify
Use repository lehs-dev/rs_notes, approved merged main commit (verify actual SHA at handoff). Read [AGENTS](../AGENTS.md), [index](INDEX.md), product, requirements (43 FR, 14 NFR), UX/acceptance (43 matching FR IDs), 12 ADRs, data/storage/editor, architecture/API, coding/testing/security, roadmap, tasks and contributing. Inspect actual files/branch/PR/status; don't assume planned directories exist. User approval records: ADR-001–012 accepted; S02 9ede84b; S03 d265a62; S04 9a968c8; S05/final overall approval 9d2e2e3. No hidden conversation prerequisite.

## 2. Planner responsibilities (not task assignments)
Analyze current state; resolve approved platform/bootstrap decisions with human; derive dependency DAG, core tasks sequentially where required, identify independent work, explicit module/file ownership, shared-file coordinator, integration waves and acceptance mapping. Every task must have a merged base/dependencies or explicit approved integration base; mark blocked if missing. Core prerequisites include workspace/toolchain and public contract compilation, storage integrity and runtime protocol, native editor PoC before editor-dependent parallel work. Do not treat advanced editor table/folding or external watcher as MVP. Keep actual task IDs and status in TASKS, update after each integration. Reviewers independently verify, human merges, Codex local whole-system verification.

## 3. Open decisions and validation gates
| Item | Required disposition before dependent work |
|---|---|
| Application ID | Candidate io.github.lehs_dev.RSNotes is not approved final; verify namespace and Flatpak/GApplication/Desktop/AppStream consistency, human chooses |
| Platform baseline | Human supplies/approves reference distro, GNOME/Wayland, supported GTK/libadwaita, Rust edition/MSRV/toolchain, Flatpak runtime/SDK and minimum versions; verify compatible dependencies and actual build, record decision/ADR |
| Exact dependency versions | Review maintained parser/YAML/FTS5/Unicode/OS lock bindings, license/security, choose compatible versions and lockfile; no assumption bundled feature names |
| Editor PoC | Native GtkTextView source-preserving mapping, IME, anchors, history/clipboard, unsupported syntax; compile API and amend reviewed contract if needed before dependent parallel work |
| Storage PoC | Atomic sync semantics/no-replace, journal crash recovery, cooperative lock, external writer race limitation, path containment; document supported FS |
| Flatpak | Prove persistent user-mediated custom-directory access and denial/restart; no broad permission workaround without approval |
| Draft recovery | Snapshot implementation and crash limits validate; S03 process-lifetime retention minimum, MVP recovery proposal |
| Benchmarks | Reference machine and actual dataset/method approved; NFR targets not measured |
| CI/branch protection | Actual workflow after workspace exists, required job names/review rules with human approval; no settings changed by architect |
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
Architect's approved specification deliverables present; verify links, ADR statuses, FR coverage, license, governance, deferred gates and review checklist. Human authorized merge still required; planner records merged baseline SHA and begins core planning only then. Do not mark product implemented or tested. Release remains human decision after all engineering gates.
