# Implementation and verification status

This document records source-level capability and review status. It does not
change the approved product, API, storage or editor contracts, and does not
close the task gates in [TASKS](TASKS.md).

## Development baseline and authority

The December 8, 2026 implementation task explicitly requested coordinated
sub-agent work to finish the application within its existing specification.
Work starts from the existing Foundation candidate and uses separate branches;
the references below record intake state rather than the current branch tip.

| Reference | Verified upstream state at intake |
| --- | --- |
| Repository | [lehs-dev/rs_notes](https://github.com/lehs-dev/rs_notes) |
| `main` | `2e59989d23eed0aaf9ff91c41d6bb406e3d12ffe` |
| Foundation PR | [#11](https://github.com/lehs-dev/rs_notes/pull/11), open and draft |
| Implementation base | `7247263e26fc3f84d4778465121ed12c37fcee37` |
| Source branch | `core/core-008-009-recovery-runtime` |

PR #11's body and several bootstrap documents predate its latest source.
The current task ledger is historical planning evidence, not a complete
description of the executable. Read source and exact-commit check results
alongside the ledger. The user subsequently requested a quieter interface and
authorized merging the completed work after checks. That authorization does
not establish that checks passed, that the resulting design was accepted,
or that a stable release is ready.

## Foundation already present at the implementation base

The headless core implements domain and API types, Markdown derivation,
the pure editing engine, filesystem storage and recovery journals, search,
library/note/folder lifecycle operations, recovery drafts, guarded export,
and the serialized worker protocol. The runtime dispatches the declared
MVP commands; toolkit code does not write the library or SQLite directly.

The GTK candidate includes the worker bridge, an autosave/recovery coordinator,
an initial note list, the native Rich/Source adapter, formatting, checkboxes,
Find in Note, clipboard providers, recovery-center actions and draft export.
Flatpak manifests, metadata, a build script and a packaging workflow are present.
The initial shell did not yet expose all the already-implemented note-management
commands. Application completion work addresses that gap without replacing the
public API or persistence format.

Source references: [core runtime](../crates/notes-core/src/runtime/dispatch.rs),
[GTK shell](../crates/notes-gtk/src/window.rs),
[draft coordinator](../crates/notes-gtk/src/state/draft.rs),
[native editor](../crates/notes-gtk/src/editor/mod.rs),
[recovery center](../crates/notes-gtk/src/recovery_view.rs),
and [Flatpak package](../packaging/flatpak/README.md).

## Application completion in this candidate

The application shell now exposes the existing core commands through a
folder/sidebar browser, global search, pin/move actions, trash/restore/purge,
Markdown import, sort/date grouping and adaptive navigation. Destructive
actions request a versioned plan, show its counts and consequences, then
execute only the confirmed token. Note/library transitions use the draft
flush gate. Search results carry query/view identity so an older reply cannot
select a newer view. Affected notes remain visible in library listings;
catalog and search issues explicitly report incomplete previews and omitted
search results.

Appearance, initial editor mode and interface language are persisted through
core settings. The startup bridge loads settings before the main window's
translated widgets are constructed. The Vietnamese catalog is bundled for
Cargo builds and also compiled into the Flatpak package; unsupported labels
fall back to English.
Language changes require restart for static labels. Note metadata changes
adopt a checked version without reopening the editor, preserving its session,
body and undo history.

The core also separates Markdown projection limits from stored-note access:
large or deeply nested Source notes remain listable, exportable, trashable
and restorable, with explicit summary/search issues. Unsupported rendered
text is not replaced by raw HTML or link destinations in the index. The
missing default XDG library can be initialized through the guarded core path;
arbitrary missing chooser paths and occupied or aliased directories are not
silently adopted.

## Interface refinement and Rich input repairs

The user-authorized presentation refinement keeps the native GNOME shell and
existing data contracts. The default is a note list beside a spacious editor,
with the library hidden until its button or F9 is used. Wide windows can show
all three panes; narrower windows use a library drawer, and compact windows
switch between the list and editor with Back. Folder rows show indented names
and separate counts, while note rows separate title, preview and date.

Global search opens from the list header or Ctrl+K and remains visible while
a query is active. Find in Note opens with Ctrl+F. Escape closes the relevant
search and restores its navigation context without discarding the draft.
Formatting, note actions and sort choices use grouped native menus rather than
permanent rows of controls. The editor retains its safety and recovery actions
when a draft or rejected input needs attention.

Native breakpoints select the pane layout before allocation, and GTK header
callbacks display the pinned/date/folder groups. Rich headings and paragraphs
have distinct spacing. Bullet and ordered-list markers are drawn beside the
native text without adding buffer characters, clipboard text or source edits;
checkboxes retain their accessible names without an extra visible label.

Rich input repairs preserve typed boundary spaces/tabs through exact checked
Markdown references, retain edge whitespace when removing inline marks, and
keep an authoring caret after Enter and repeated Enter. Native input handling
also covers consecutive GTK insertion/deletion actions before an idle render.
The changes preserve canonical Markdown, undo/redo and Source-only fallback;
they do not relax protected-range or untouched-byte validation. These are
specific reproduced input defects, not proof that every historical empty-note
report had the same cause.

[`scripts/test-native.sh`](../scripts/test-native.sh) now runs four isolated
fixtures: native editor, Rich input actions, application lifecycle and visual
layout. It retains nine expected PNG views of actual GTK widgets and a
`commit.txt`; CI is configured to upload available images as
`rs-notes-ui-<head-sha>`. See the
[native guide](DEVELOPMENT.md#native-editor-verification) for exact test names,
capture paths and failure handling.

**Candidate evidence is recorded in [PR #12](https://github.com/lehs-dev/rs_notes/pull/12).**
Use its exact revision, observed core/workspace counts, all four native fixture
results, reviewed images and Flatpak result. Earlier baseline runs do not
establish results for a later UI or input revision. Screenshots and automated
GTK assertions do not close manual
Vietnamese IME, Orca, external clipboard or real Flatpak portal acceptance.
The application remains a development preview.

## Requirement mapping

“Implemented” here means a source path exists. It is not a claim that the
corresponding acceptance scenario has passed on the release environment.

| Requirements | Current source capability | Remaining verification or limitation |
| --- | --- | --- |
| FR-001–003: create, edit, autosave | Native note flow, one in-flight save, recovery scheduling and retained drafts | Verify complete GUI flow and native input timing; distinguish save durability from recovery coverage |
| FR-004,015,016: trash and restore | Soft delete, read-only trash preview, restore, permanent delete and empty-trash confirmation | Run GUI/disk/restart checks; 30-day expiry relies on the documented conservative clock policy |
| FR-005–007: list, title, preview | Title/preview/date rows, stable-ID selection, loading/empty/error and partial-summary notices | Verify display after reorder, failure and large/deep Source notes |
| FR-008,026: search | Search revealed through the list header/Ctrl+K, debounced query identity, explicit degraded/partial results and rebuild action | Verify GUI freshness and performance; notes lacking a safe rendered summary are reported as omitted from search |
| FR-009,025: layout and focus | Default list/editor layout, optional library sidebar/drawer, compact Back and focus controls, grouped native action menus | Review exact-candidate GTK captures and native results in PR #12; exercise dirty text, caret, selection, undo and scaled/translatable labels across layouts |
| FR-010: appearance | System/Light/Dark settings through core persistence | Verify actual theme changes and readable controls on GNOME |
| FR-011,012: folders and moves | Nested sidebar, create/rename/move/delete folder, note destination dialog and flush gates | Verify cycle/collision errors, partial folder deletion, moved-note history and fallback restore |
| FR-013,014: pin and sort | Pin/unpin, deterministic sort choices, pinned/date groups | Verify local calendar groups, stable-ID selection and unchanged content-edit timestamps |
| FR-017–022,041: Rich/Source and history | Native adapter, boundary-whitespace and Enter repairs, logical history, checked metadata-update adoption and safe Source fallback | Run new Rich input fixture and complete E2; unsupported/ambiguous constructs remain Source-only, including some checkbox anchor cases |
| FR-023: clipboard | Plain/Markdown providers and generation-bound paste | Repeat native ownership and external GNOME interoperability checks |
| FR-024: Find in Note | Search bar revealed by Ctrl+F, grapheme-mapped literal find, next/previous keyboard navigation and highlighting | Verify both modes, Escape focus return and body/history invariance |
| FR-027: import/export | Markdown file chooser, per-file import report and guarded body/draft export | Verify cancellation, partial import and export collision/refusal; optional metadata export remains core-only |
| FR-042: library selection | Default XDG bootstrap, chooser, guarded open/create and persisted location | Verify cancel, denied/revoked grant, restart and filesystem primitives in actual Flatpak |
| FR-043: English/Vietnamese | Vietnamese catalog, explicit locale preference and early locale initialization | Keep new-message coverage synchronized; verify actual localized UI, long labels, dates and restart behavior; translated-source coverage is not native UI acceptance |
| FR-028–040 | Advanced milestone contracts, not complete product features | Remain outside this MVP completion task |

## Verification still required

The [Foundation review](https://github.com/lehs-dev/rs_notes/pull/11#issuecomment-7438960722)
identified four remaining work areas. Later code changes must be evaluated
against the finding they address; they do not retroactively turn the whole
review into a pass.

| Finding | Baseline disposition | Evidence needed for closure |
| --- | --- | --- |
| IR-F01: uncertain export aliases | Commit `5044be0` adds fail-closed document-portal/FUSE validation and regression coverage | Current-candidate test results plus actual supported portal alias behavior; protected bytes remain unchanged |
| IR-F02: unexplained empty synthetic note | Original cause not established | Trace native edit intent, canonical generation, save/recovery receipts and disk bytes; separate intentional deletion, no-edit flows, rejected projection, selection replacement and IME |
| IR-F03: native clipboard and E2 | Commit `7247263` isolates local-provider MIME assertions from compositor ownership | Keep real clipboard assertions; repeat external GNOME roundtrip, real Vietnamese preedit/cancel/commit, anchor/selection and screen-reader checks |
| IR-F04: Flatpak G6C | SDK/package automation and prior headless installation evidence exist | Actual GUI chooser/create, persistent library after restart, cancellation versus revocation, retained drafts on denial, granted-path lock/no-replace/rename/file+directory sync/journal/trash/restore, locale UI |

Automated core, workspace and packaging checks must refer to the candidate
actually handed off. Earlier successful CI is useful inherited evidence for
unchanged code, not a new test execution. Reference-host results must record
the exact revision, environment, command or interaction, and observed outcome.
Headless CI cannot close GNOME/Wayland input, accessibility or portal gates.

E1 remains conditional until the approved integrated editor process completes.
G6A, G6B/E2 and G6C require the missing native evidence. G7/CORE-014 and final
Foundation approval remain dependent on those dispositions and the prescribed
integration review. No benchmark targets or release readiness are asserted.

## Reproducible checks

Use the commands in [DEVELOPMENT](DEVELOPMENT.md#workspace-checks), the native
fixture described there, and the actual sandbox matrix in the
[Flatpak guide](../packaging/flatpak/README.md#reference-gnomewayland-verification-g6c).
Record each as **Pass**, **Fail**, **Skipped** or **Not run**, with a reason for
missing execution. Keep synthetic fixtures and sanitized evidence separate
from personal note data.
