# Functional acceptance criteria

S02 approved by Human Orchestrator on 2026-12-05 (reviewed commit 9ede84b). This matrix expands all 43 FR IDs without renumbering them. Each row is a minimum observable check, not evidence that testing occurred. Milestones are in [REQUIREMENTS](REQUIREMENTS.md); scenarios and UX defaults in [UX_SPEC](UX_SPEC.md). S03/S04 contracts approved; compile/PoC gates remain; advanced rows are not MVP gates.

| ID | Minimum acceptance scenario |
|---|---|
| FR-001 | Create from Notes or folder: exactly one new stable-ID blank note appears in target and opens focused; create failure leaves list unchanged. |
| FR-002 | Edit UTF-8 note, switch away and reopen after save: body and identity preserved; read failure never displayed as editable empty note. |
| FR-003 | After edit, debounce then save; reopen preserves latest body. Simulate older completion, disk full and revision mismatch: dirty text retained, accurate status and retry/recovery offered. |
| FR-004 | Delete active note: no active/search result, recoverable copy remains, no permanent removal before expiry. |
| FR-005 | List reflects selected collection; correct empty/loading/error states and selection remains by ID on reorder. |
| FR-006 | First meaningful formatted line becomes display title; blank note shows localized Untitled; no independent title diverges. |
| FR-007 | Preview excludes title/markup where supported, safely truncates Unicode, and updates after edit without modifying body. |
| FR-008 | Literal query matches title/body case-insensitively, empty clears, trash excluded and errors distinct from no results. |
| FR-009 | Resize wide/medium/compact and back with unsaved edit: same note, text, selection/caret and valid navigation remain. |
| FR-010 | Change system appearance while open: native appearance updates; document unchanged and controls readable. |
| FR-011 | Create nested folder, rename, reject collision/invalid name/cycle; folder deletion confirms affected notes and soft-deletes them. |
| FR-012 | Move note to another valid folder: same ID/body/pin, updated list/count, no content edit timestamp change; failure retains source. |
| FR-013 | Pin/unpin: note appears/disappears in pinned group across collections and survives restart. |
| FR-014 | Each sort order deterministic on ties; date groups correct in local calendar; pinned group remains first. |
| FR-015 | Trash shows deletion/remaining time and excludes active search; with fake clock no purge before 30 days; expired cleanup retryable; manual purge confirms. |
| FR-016 | Restore within retention to original or Notes fallback; same ID/body; destination collision not overwritten; v0.1 minimal restore works. |
| FR-017 | Format selection or typing style, remove/toggle it; save/reopen equivalent supported formatting; unsupported syntax not lost. |
| FR-018 | Apply H1–H3 to touched paragraphs; save/reopen heading semantics; H4–H6 source content preserved. |
| FR-019 | Create ordered/unordered list, Enter creates item, Enter on empty exits; reload preserves structure. |
| FR-020 | Toggle checklist by mouse/keyboard, save/reopen state, undo/redo; new item unchecked. |
| FR-021 | Insert horizontal rule, reload semantic rule, undo removes only inserted block. |
| FR-022 | Undo/redo text/format/checklist actions restores expected content and caret without affecting other note; mode boundary behavior explicit. |
| FR-023 | Copy as Markdown then paste in another note preserves supported semantics; plain paste preserves text; source copy verbatim, unsafe HTML never executed. |
| FR-024 | Find text in each mode, show count/highlight, next/previous/wrap, Escape returns focus; body unchanged. |
| FR-025 | Enter/exit focus mode restores prior layout without losing note, caret or unsaved content. |
| FR-026 | Search indexed title/body, deterministic scope/ranking, quoted/prefix cases per final contract; delete index and rebuild from library; stale results ignored. |
| FR-027 | Import .md into chosen folder without overwriting input/duplicate ID; export readable Markdown; cancellation/failure leaves originals unchanged. |
| FR-028 | Fold/unfold nested section, all text remains in source and hidden match can be revealed. |
| FR-029 | Create rectangular table, edit cell, add/remove row/column, navigate keyboard; round-trip escapes and unsupported content safely. |
| FR-030 | Import image, display preview, reopen after move/rename note; missing image reports error without discarding link. |
| FR-031 | Import local PDF/document, open explicitly via safe handler, retain on trash/restore; unsafe path rejected. |
| FR-032 | Insert note link and navigate; target rename/move works; missing/trashed target visible and no guessed substitution. |
| FR-033 | Insert section link and navigate stable target; missing target clearly signaled. |
| FR-034 | Add/remove normalized tag, filter and rename preserving associations across restart. |
| FR-035 | Save filter as smart folder; matching set updates, deleting virtual folder never deletes notes. |
| FR-036 | Gallery shows active attachments and navigates to owner; excludes deleted owners by default. |
| FR-037 | Invoke supported Quick Note command on target GNOME; existing app handles request without unsafe shortcut assumptions. |
| FR-038 | When enabled, Shell search opens stable-ID note; when disabled exposes no results; trash excluded. |
| FR-039 | Export PDF/HTML locally, verify readable supported content and no remote fetch/script execution; originals unchanged. |
| FR-040 | Externally edit/move/delete file: reconcile clean note/list/index; dirty note conflict retains both versions; duplicate ID surfaced. |
| FR-041 | Edit Rich Text → Source → Rich Text and save/reopen: same logical content; unsupported construct remains intact or switch safely refused. |
| FR-042 | Open default XDG library, select valid existing/empty library, cancel or deny access: current data unchanged; no silent migration or overwrite. |
| FR-043 | Switch English/Vietnamese, check actions/dialogs/plurals/dates/long labels; source content unchanged; unsupported locale fallback. |

## Cross-cutting scenarios
- Offline launch/create/edit/search/export: no account/network dependency (NFR-006,012).
- Vietnamese IME preedit, combining characters, emoji, pasted Unicode, keyboard-only flow and screen reader labels: no corrupted text, trapped focus or missing action (NFR-007,008).
- Fault injection: denied permissions, malformed metadata, interrupted write, disk full, stale revision, index failure and dirty quit; previous durable data intact; draft retained in process until explicit resolution (NFR-009,010).
- Large-library and long-note scenarios: loading and error feedback, responsive main thread, no stale result overwrites. Benchmark NFR-001–005 only on approved reference setup; targets not measured yet.
- Source files remain readable outside app; index deletion does not delete unique data (NFR-010,013). Module boundary and I/O review in S04/S05 (NFR-011,014).
- Verify both Cargo and Flatpak paths and supported GNOME/Wayland versions when fixed; test sandbox chooser/permissions. Verify actual build and tests only after implementation.
- All manual and automated results must distinguish passed, failed, skipped and not run; reviewer verifies independent evidence.

## CORE-000 supplemental scenarios
The 51 AC-CF001–007 cases in [CONTRACT_CLARIFICATIONS](CONTRACT_CLARIFICATIONS.md) add regression/verification criteria to the existing 43 FR and 14 NFR without renumbering. TD-010 persistent recovery is mandatory in Core Foundation (FR-002/003; NFR-009); restart recovery requires explicit user choice, no authoritative overwrite. Export CF-001, shutdown CF-003, staged API CF-005, ports CF-006, editor E1/E2 CF-007 gates apply according to task scope. No test execution asserted.

## S02 review gate
All requirements map to an observable behavior; no new accepted ADR; scope clearly separates v0.1, v0.2 and v0.3. S02 defaults approved; S03/S04 approved; PR #1 merged; approved CORE-000 amendment and remaining platform/PoC gates must be resolved before relevant dependent implementation. S03/S04 must specify data and interface contracts before planner schedules dependent work. No test result is asserted by this document.
