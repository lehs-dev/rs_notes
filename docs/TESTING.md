# Testing and verification

S05 approved on 2026-12-05 (commit 9d2e2e3). Quality gates apply to implemented scope; no source or tests exist at specification stage. [Requirements](REQUIREMENTS.md), [acceptance matrix](ACCEPTANCE_CRITERIA.md), [storage](STORAGE_SPEC.md), [editor](EDITOR_SPEC.md), [API](API_CONTRACT.md) are primary test oracles.

## 1. Layers and mandatory evidence
| Layer | Scope |
|---|---|
| Unit | domain IDs/names/invariants, timestamps/fake clock, Markdown visible text, normalization, source patches/undo, query compiler, error mapping |
| Core integration | temp library, metadata codec, atomic durability/fault injection, journal recovery, lock/duplicate IDs/path security, trash/restore/purge, SQLite rebuild and revision, runtime queue/epoch/event/shutdown, import/export |
| Contract | compile public DTOs Send + owned without GTK, command/reply mapping, no reverse dependencies, pure editor API, effect/warning semantics |
| GTK integration | controller/bridge with test seam, adaptive layout/selection, save generations, focus, shortcuts, dialogs, error recovery, clipboard |
| Local GNOME/Wayland E2E | native editor PoC, real Vietnamese IME, accessibility/screen reader, theme/scaling, portal directory access across restart, Flatpak sandbox, crash/restart, user workflows |
| Release | Codex whole workspace build/test/review, human hands-on verification, performance/security/license checks |

Map each test to FR/NFR or invariant; each assigned task must add/update relevant tests, including negative paths. Use tempdir and synthetic fixtures only, deterministic fake clocks/IDs, explicit seed for randomized/property tests, no live personal library, network or real credentials. Fault injection at write/sync/rename/journal steps; tests must not delete outside temp root. Real filesystem checks on supported local FS complement mocks, not replace them. Separate headless core tests from GTK display-dependent checks. Never run destructive fixtures on user data.

## 2. Commands (after workspace exists)
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p notes-core --locked
cargo test --workspace --locked
cargo build --workspace --locked
```
Use selected toolchain and required system packages; initial lockfile generation in authorized bootstrap before --locked. Add release build and Flatpak builder/build install smoke test for packaging/release scope; exact commands and runtime pinned by platform decision. Dependency/license/advisory scan using approved tools and pinned versions (e.g. cargo-deny/cargo-audit candidates, not installed/selected yet); report exceptions with human approval. No tests or commands claimed run here. If environment lacks GTK/Wayland, mark specific tests Not run and record local verification gate; headless CI success cannot prove IME/portal/accessibility. Do not mark required missing gate as pass.

## 3. CI design (implementation later)
GitHub Actions on PR targeting approved integration/main and push to integrated main. Minimum jobs: format/lint, headless core tests, workspace build/test on Linux with declared GTK dependencies, contract/dependency/license checks, packaging when manifests exist (release gate). Use read-only permissions by default, pin actions to reviewed full commit SHAs, no secrets in untrusted PR runs, no pull_request_target execution of untrusted code. Cache keyed by OS/toolchain/lockfile, not library contents. Upload sanitized failure logs only. Document exact required job names in bootstrap PR, request human branch protection/required reviews; do not change repository settings without authority. TD-012: independent analysis review and Human approval mandatory, distinct eligible GitHub reviewer required for formal approving review; same login is not independent GitHub approval. Actual enforcement status must be verified; no settings change without separate approval. Do not create fake workflow before Cargo workspace; actual CI YAML is core/bootstrap task. CI failures block merge until resolved or explicit scoped human exception for non-safety checks; data-loss/security/contract regression cannot be waived by silently disabling tests.

## 4. Critical verification scenarios
- Atomic write old bytes remain on pre-rename failure; uncertain post-rename sync error explicitly reconciled; no truncate-in-place; cooperative lock and external race limitation verified/documented.
- Journal crash at each operation step, partial report, no-replace restore, unknown files untouched, fake clock 30-day boundary and clock anomaly skip. Check attachment retention when v0.3.
- Revision mismatch, stale epoch/session/generation, older completion cannot mark newer draft clean, queue full retains draft, worker disconnect and safe shutdown; durable save separate index warning. Destructive token stale rejected before side effects.
- Rebuild deleted/corrupt SQLite index from Markdown without changing bytes; query injection, quoted/prefix/ranking, Vietnamese accent/đ behavior, stale results ignored.
- Native editor fixture corpus per EDITOR_SPEC: exact no-edit bytes, protected unsupported source, supported semantic edits, logical undo, actual IME, cursor/anchors, clipboard, layout changes and error path. No WebKit fallback. Native table/folding separate advanced gate.
- Portal custom-directory access persistence and denial on actual Flatpak, symlink/path containment, unsafe URI/HTML no execution, no unexpected network, English/Vietnamese plural/date/long labels.
- Entire user flow create/edit/pin/move/search/delete/restore/quit/reopen/import/export; check data on disk and after restart, not only UI. Advanced FR-028–040 tested when implemented, not required for MVP.

### CORE-000 contract regression gates
All 51 AC-CF001–007 checks are listed in [CONTRACT_CLARIFICATIONS](CONTRACT_CLARIFICATIONS.md); no tests run yet. Verify export token/protected roots/no-replace/portal aliases, multi-session recovery generation and origin, snapshot crash/lock/permissions and scheduling, shutdown admission saturation/concurrent submit/worker failure, compiled vs implemented capability paths, private port boundaries, E1 pure and E2 real native integration. Deterministic synchronization barriers rather than sleep-only race tests. Kill/restart process and inject faults at each snapshot publication/cleanup stage; old/new complete record or explicit uncertainty, never automatic overwrite. Test candidate MSRV and actual GNOME 50 SDK; host build is insufficient. Report exact commands, environment and outcome; no claimed pass without evidence.

## 5. Performance protocol (proposed, not measurements)
NFR targets from requirements: cold start <2 s, typical note switch <100 ms, autosave debounce ~500 ms, 10,000-note search <300 ms, idle RSS <150 MB. TD-011 actual reference host is approved (see TECHNICAL_BASELINE); record CPU/RAM/SSD/FS, OS/kernel/GNOME/Wayland, GTK/libadwaita/Rust/runtime, release build flags, display scaling, index warm/cold, fixture seed and sizes. Use approved development machine; record actual conditions, storage, CPU power/thermal profile and background workload before accepting benchmark. Synthetic deterministic dataset: 10,000 active notes in 100 folders, median body ~2 KiB, mixed headings/lists/Vietnamese/English, long-note case ~100 KiB separately; include pinned/trash fixtures and repeatable queries. Report dataset generator and actual sizes. Proposed method:
| Metric | Measurement |
|---|---|
| Startup | process spawn to interactive window and first list on ready library, 10 cold process runs; distinguish cold OS cache vs warm, report median/p95 |
| Note switch | selection to rendered/focus-ready editor, 30 representative switches; p50/p95 |
| Autosave | last committed input to save dispatch and separately durable completion; 30 edits, don't conflate debounce with disk latency |
| Search | query submission to displayed results, 30 warm index queries; report p50/p95, separate debounce and rebuild |
| Memory | RSS of app process after 60 s idle with representative note, repeat 5; note shared libraries, report peak separately |
Use monotonic timing, record raw results and failures; proposed target comparison p95 for latency and median RSS, distinguish cold/rebuild cases. Measure UI main-thread responsiveness during long operations, not just average. No performance claim until measured; unmet targets triaged with Human Orchestrator, no invented benchmarks.

## 6. Review gates and Definition of Done
Task complete for review when assigned acceptance criteria implemented, relevant positive/negative tests actually run or explicitly blocked with evidence, diff within scope, no secrets, public contracts respected, PR template complete. Integration Reviewer independently checks diff/coverage and cross-PR dependencies, reruns available checks and verifies integrated state. Core gate before parallel dependent work: approved platform/bootstrap and compiled public API, storage/fault and runtime proof, native editor PoC for editor-dependent tasks, explicit unresolved blockers. Release gate: full applicable FR/NFR matrix, integrated CI, local Codex and human evaluation, security/license and packaging, migration/backup notes. Human alone approves merge/release.
Record commands, commit SHA, environment, exact outcome (Pass/Fail/Skipped/Not run), log or link, reason and remaining risks. Never equate planned checks or AI review with successful execution.
