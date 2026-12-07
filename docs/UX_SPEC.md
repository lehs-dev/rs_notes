# Detailed Functional & UX Specification

Version 0.3.0 | S02 | 2026-12-05
Status: approved by Human Orchestrator on 2026-12-05 (reviewed commit 9ede84b); S03 data/storage/editor baseline approved on 2026-12-05 (commit d265a62); S04 architecture/API approved on 2026-12-05 (commit 9a968c8); compile/PoC gates remain. Accepted ADRs remain binding. This document describes user-observable behavior, not GTK widget APIs, on-disk schemas or developer task assignments. See [requirements](REQUIREMENTS.md), [acceptance criteria](ACCEPTANCE_CRITERIA.md), [roadmap](ROADMAP.md) and [ADRs](adr/README.md). S02 UX defaults are approved as a baseline; explicitly deferred technical details remain open. v0.1 is a foundation preview, v0.2 the usable MVP, v0.3 advanced features.

Presentation refinement authorized by the user on 2026-12-08: quieter default
list/editor layout, an optional library pane, search controls shown on request,
and grouped native action menus. This updates the presentation defaults in
sections 2–5 and 8 within the existing product and data contracts. Actual
screenshots and visual review are tracked for each candidate in
[PR #12](https://github.com/lehs-dev/rs_notes/pull/12); authorization to make
this refinement is separate from closure of native editor, accessibility,
portal or release gates.

## 1. User and primary flows
Single personal user, keyboard/mouse/touchpad, Linux GNOME/Wayland. No onboarding account, network requirement or collaboration. Core journey: launch → choose folder or All Notes → create/open note → type/format → autosave → search/move/pin → delete/restore. Secondary journeys: change editor mode, import/export, change library location, recover from failures. Preserve user data before navigation convenience.

## 2. Window and navigation (FR-005,009,010,025)
Follow GNOME HIG: native header bars, symbolic icons, standard window controls, system light/dark and accent, accessible action labels. Do not reproduce macOS chrome. Refined shell:

| Pane | Header | Body |
|---|---|---|
| Library, opened on request | Library title, new folder, folder action menu; window-level sidebar toggle | All Notes, indented folders with separate counts, Recently Deleted |
| Note list | Current collection/count, New Note, search icon, sort menu | Pinned group, date groups, selected row with title, preview and date |
| Editor | Compact action row: undo/redo, format menu, checklist, pin, Find, focus and note menu; Back when needed | Spacious editable document, unobtrusive save/recovery status, Find shown on request |

Wide and medium windows default to list + editor, with Library closed. The
sidebar button and F9 must remain discoverable. At >=1100 logical pixels,
opening Library shows all three panes; at 700–1099 it opens as a drawer above
the list/editor layout. Below 700, show the list or editor individually and
use Back for navigation; Library remains reachable through the same toggle.
The list should remain compact enough to give the document the strongest
visual emphasis. These breakpoints still require translated-content and
font-scaling validation.

Back first leaves active transient search/menu if appropriate. Focus mode displays editor only with a clearly discoverable exit; no data change. User can resize the window and toggle panes; never lose active selection, caret, scroll, undo history, active search or draft solely because layout changes. Keep navigation history scoped to current library. No mandatory drag operations; every drag action has keyboard/menu alternative.

On launch restore last valid collection, selection, window size and mode where possible; missing selection falls back to collection without creating a note. Empty library shows Create Note and Import (when available); empty folder shows Create Note; no selected note shows a neutral placeholder. Do not automatically create notes on launch. MVP uses one main window, one active library; no separate simultaneous editor windows required. App menu: Preferences, Keyboard Shortcuts, About, Quit; help where available. No fake controls for future features: hide unavailable actions, or disable contextually with an explanation.

## 3. Library sidebar and folders (FR-011,012,042)
Default collection All Notes includes all active notes recursively and excludes trash. Default Notes folder exists logically from v0.1; v0.2 introduces nested user folders. Recently Deleted is a separate collection. Optional tags/smart folders only v0.3. Sidebar counts: active note count directly in each folder (not descendants), All Notes total, trash recoverable count; refresh after successful mutations. Distinguish folders from virtual collections; virtual collections cannot be renamed/moved/deleted. Root Notes folder is proposed non-deletable; its display name is localizable.

Use an icon and indented leaf name for each folder, with its count aligned
separately. Keep the selected folder's ancestry visible and make its full path
available without forcing a long path into every row. Place less frequent
folder operations in an accessible action menu. Selection, counts and hierarchy
must remain legible with longer translated labels and scaled text.

Create folder under selected folder or root; inline/dialog name entry; trim surrounding whitespace, reject empty names, reserved/path separators, and same-parent collisions with user-visible error. Same name in different parents permitted. Folder rename/move preserves IDs and contents; disallow cycles and moves into own descendants. Move note via context menu/dialog (optional drag/drop), showing eligible destinations and excluding trash/smart collections. Move does not change Note ID, body, pin, or last content edit timestamp. Selecting a folder shows direct notes, not descendants; expanding folder shows children. Folder delete confirms affected note/subfolder counts, moves affected notes to trash (not permanent deletion); no partial silent result; empty folder deletion confirmation optional. Restoration of folder hierarchy is not promised in MVP: restore individual notes to existing original folder or Notes fallback with notice. S03 to define durable transaction/recovery behavior for recursive actions. Folder rename should not automatically rename notes' title or body.

## 4. Note list and selection (FR-001,005–007,013,014)
Rows show derived title, localized timestamp, and plain-text preview; truncate visually with ellipsis, not source changes. Derive title from first meaningful text line/block, stripping formatting syntax; no independent title field. Blank/markup-only body displays localized Untitled; preview from subsequent meaningful text (or blank). S03 defines deterministic extraction for unusual Markdown. Default sort last content edit descending with stable ID tie-break; options newest creation, title ascending/descending, last edit ascending/descending. Proposed date sections: Today, Yesterday, Previous 7 days (excluding today/yesterday), Previous 30 days (excluding earlier groups), Older, based on local calendar; only date-sorted lists group by date. Pinned notes grouped above unpinned, sorted within same rule; pin is per-note globally, not per folder. Pin/move do not change content edit time. Search uses its own ordering (section 8).

The collection header keeps its title and note count readable beside compact
new-note, search and sort actions. Use clear row padding and a stronger title,
a short quieter preview, and a separate date line. The sort menu exposes the
selected order without occupying a permanent full-width control row. Empty,
loading and error states should be clear without competing with the document.

Single click selects and opens; keyboard arrows navigate rows, Enter opens, contextual menu offers Pin/Unpin, Move, Export (if available), Delete. Selection survives list refresh/reorder by ID; when selected note leaves current collection choose no note or nearest surviving row consistently (proposal: next then previous, else empty). New Note chooses active writable folder; All Notes/search/trash/smart folder uses Notes default (trash create action may be disabled). Create one blank note and focus editor; subsequent typing determines title. Blank notes are persisted until explicitly deleted; no implicit data deletion on close. Multi-select/bulk operations are not required in MVP. UI handles loading, empty collection, permission/read failure, and damaged note separately; a failed read must not be treated as empty content.

## 5. Editor experience (FR-002,017–023,041)
Two modes on one body, Rich Text default, Markdown Source accessible via editor menu and shortcut. No exposed frontmatter editing by default; metadata manipulated via note actions. Rich Text is actual editing, not preview-only. Source mode shows Markdown body without syntax stripping. Preserve source bytes/semantics for untouched unsupported constructs per S03 contract. If a construct cannot safely be edited in Rich Text, display a read-only representation or refuse that mode for the note with an explanation and Source Mode option. Never silently strip content. No mode switch on failed conversion; preserve current draft. Undo/redo within a note covers text and supported format/block actions; a mode transition must not corrupt undo history; exact cross-mode history policy pending S03 (proposal: preserve logical history or announce a safe history boundary without loss of saved content). Per-note undo history in current session is a goal, not persistent history.

### Formatting and interaction

Keep one compact editor action row. Group inline and paragraph formatting in
a native popover and less frequent note actions in the note menu. Preserve
direct access to common actions and keyboard shortcuts, with accessible names
for icon controls. Find stays closed until requested. Ordinary saved status
is quiet; actionable errors and retained rejected input remain visible until
resolved. Menus and transient controls must fit compact windows without
horizontal clipping or hiding the writing caret.

Toolbar/menu: paragraph, H1–H3 (H4–H6 preserved in source/round-trip), bold, italic, strikethrough, inline code, blockquote, unordered/ordered lists, checklist, horizontal rule, link. Code blocks preserved, Rich Text editing of them pending S03 proof of concept. Format selection when present; otherwise toggle typing style at caret for inline marks. Block style applies to touched paragraphs; mixed selection displays mixed/neutral state. No arbitrary color/font required. Format shortcuts and menu are equivalent; no Markdown auto-conversion requirement beyond explicitly specified list behavior. Enter splits paragraph, in list creates next item; empty list item Enter exits list; checklist new item unchecked. Tab/Shift+Tab in list adjusts nesting when supported, otherwise normal focus behavior; never trap keyboard. Backspace across block boundaries should not drop text; precise editing semantics S03. Checkbox toggle edits source state, updates saved content and supports undo. Mouse and keyboard can toggle without unintended insertion. Horizontal rule insertion is a single block action, not a decorative UI-only element. Links: create/edit/remove, show destination, activate with explicit click modifier/menu to avoid opening while editing. Only safe supported schemes open via system handler; never auto-execute arbitrary URI or HTML. Plain-text source remains valid if advanced elements are unsupported.

Clipboard: standard Cut/Copy/Paste. Copy in Rich Text offers plain text plus Markdown and HTML if representable (proposed formats); explicit Copy as Markdown and Paste as Markdown avoid ambiguous clipboard negotiation; Paste as Plain Text strips formatting without discarding the text. Source Mode copies source verbatim. Do not import or execute scripts or automatically fetch remote content. If conversion is unsupported, offer plain/source fallback with explanation. Find in Note remains available in both modes.
Editor status: localized last content edit timestamp, unobtrusive saving/unsaved/error/conflict indicators. Toolbar buttons reflect selection/typing state and disable on read-only/trash state. Focus should return to caret after dialogs/format actions where appropriate. No arbitrary font or markup colors in MVP. IME preedit must not be serialized as committed text, interrupted by autosave, or mistaken for shortcuts; Vietnamese input, Unicode graphemes, emoji, selection and cursor navigation require local verification.

## 6. Save, error, and conflict behavior (FR-003,040; NFR-009,014)
Autosave debounce target 500 ms after committed edit; pending saves carry a revision/generation. User can Save Now (Ctrl+S). Latest committed edits may continue while I/O runs; completion of an older save must not mark newer edits clean. State machine: Clean → Dirty → Saving → Clean if latest revision succeeds; otherwise Dirty; failed writes → Save Error; revision mismatch → Conflict. Show clear non-modal status; error has Retry and Copy/Export Draft recovery action. No successful save label until durable library write succeeds. Index failure is separate warning and cannot undo a durable note save. Closing, switching note/library, moving/deleting dirty note must flush or explicitly resolve unsaved changes. On failure keep draft and remain on note unless user explicitly chooses a safe alternative (retry, export/copy draft, or explicitly discard with confirmation). Do not auto-discard unsaved text. Quit first resolves IME and flushes or explicitly resolves dirty drafts while core accepts needed requests, then submits reserved Shutdown; admission closes and accepted mutations drain, UI remains responsive and receives terminal completion. Worker failure retains RAM draft and offers copy; no file export outside core. See CF-003. Persistent recovery mandatory in Core Foundation (TD-010); never promise latest unsaved data beyond durable snapshot coverage.

MVP checks for unexpected file revisions before writing and offers safe recovery, not full filesystem synchronization. If file changed/deleted outside app, do not overwrite/recreate silently; Reload external copy only after warning, Save Draft as New Note/Export Draft, Cancel; no auto-merge. v0.3 monitors and reconciles external edits by ID; clean open note may reload with notice; dirty note raises conflict and retains both versions. Duplicate IDs or unreadable files must surface as errors, not overwrite; details in S03. Index rebuild status and errors are distinguishable from no results. Permission denied, disk full, unavailable library and malformed note each have meaningful guidance without exposing sensitive data.

### Recovery center (CF-002/004)
At startup list independent snapshot summaries and issues, including when library is unavailable; user selects exact version, then loads body. Show captured time and origin/base status. Matching note/base may open as unsaved draft only on explicit choice; changed/missing/trashed note or unknown origin never overwritten/recreated automatically. Offer save as new when possible, validated export/copy, explicit discard; preserve original recovered stream when opening in new session. Multiple streams remain separately selectable; malformed files retained/reported; no auto-expiry. Distinguish Saved (durable note), Unsaved—recovery available (covered generation), Unsaved—recovery pending/failed. Snapshot failure separate warning, keep RAM draft; safe note save may continue. Debounce ~250 ms/max scheduling interval ~2 s while typing (not durability deadline), committed input only. See STORAGE_SPEC §6.

## 7. Delete and restore (FR-004,015,016)
Delete active note means recoverable deletion; offer Undo toast (proposed 5 s) when possible, with durable restore action. v0.1 must provide at least a minimal trash list and restore flow so soft delete is usable; v0.2 adds complete trash UI. Recently Deleted shows title, deletion date, days remaining, Restore, Delete Permanently; editor read-only in trash. Do not include trash in All Notes or normal search, pin/move/format disabled. Retain for 30 elapsed days from deletion; proposed purge on startup and periodically while running, no background daemon. Show retention disclosure before/at deletion and in trash. Expired notes cannot be promised recoverable; purge failure is reported and retryable. Manual permanent delete/empty trash requires explicit confirmation showing affected count and irreversible consequence; never use default Enter for destructive confirmation. Restore original folder if it exists, else Notes with notice; preserve Note ID and content; attachment kept until final purge. Restore never overwrites a conflicting note. S03 determines clock handling, durable deletion and attachment transactions.

## 8. Search and Find in Note (FR-008,024,026)
Global search starts closed and is revealed by the list-header search icon or
Ctrl+K. A nonempty query must keep search visible; hiding the control must not
silently suspend an active query. Escape clears the query, closes the field
and returns to the prior collection while retaining the editor draft.

Default scope All Notes regardless of current folder; optional scope current folder (direct notes) with visible indicator. Trim query, empty query returns previous collection, not an artificial match-all result. v0.1 case-insensitive literal substring over derived title and visible plain body. v0.2 SQLite FTS5 index: proposed case-insensitive word/prefix query, quoted phrases, AND across unquoted terms; literal-safe input (no raw FTS operators/injection). Accent-insensitive Vietnamese search desired, exact normalization and ranking S03; no promise of stemming or fuzzy matching. Ranking title match then relevance then last edited then stable ID; display snippet and highlight safely. No default search through trash or attachment binary/OCR. Debounce query (proposed 200 ms), cancel/ignore outdated results, never steal focus as results update. Empty, loading, no results, index rebuilding, unavailable and error are distinct states. Search results open note by stable ID and can navigate back; no hidden folder change needed.

Find in Note starts closed and opens through its icon or Ctrl+F: local editor
text search, case-insensitive literal substring, next/previous with wrap
indicator, match count and highlighting without modifying the document.
Escape clears the transient query and highlights, closes the bar and returns
to the editor caret. Source mode searches source text; Rich Text searches
rendered text. Replace-all is outside MVP scope.

## 9. Preferences, import/export, localization (FR-010,027,042,043)
Preferences groups: Appearance (system default; proposed System/Light/Dark override), Editor (default mode; optional font size only if accessible), Library (current location, Select Existing/Create New, Open in File Manager if permitted, Rebuild Search Index), Language (system preference; proposed explicit English/Vietnamese selection may require restart). Use XDG defaults; one active library. Selecting directory is not silently migrating: show path and whether recognized library/empty directory, confirm switch, preserve old library; reject nonempty unrecognized directory unless explicit import flow; do not delete/overwrite existing data. Relocation/migration workflow beyond simple select/open is S03 decision. Flatpak use appropriate user-mediated access; permission failure gives actionable dialog and keeps current library. No broad home permission assumed.

Markdown import from file chooser: preview selected filenames/count, target folder, preserve body, validate metadata, generate fresh ID for unrelated imports (never overwrite duplicate ID), report per-file failures, keep source files untouched. For v0.2 import multiple .md files optional; single file required. Export selected note as Markdown, propose plain body by default plus optional metadata when contract allows; file chooser, App-scoped destination inspection, explicit collision confirmation with one-use destination token, fail-closed validation and atomic core export, report failure, preserve original. Draft export may run without active writable library if core validates destination; worker dead offers copy and safe core restart only. No GTK filesystem writer. See CF-001. No attachment export promise until v0.3. All UI strings, plurals, dates and keyboard shortcut labels localizable; English fallback for unsupported locale; user note text is never translated. Layout accommodates longer translations and font scaling.

## 10. Advanced features (v0.3 scope, proposals; FR-028–040)
- Heading folds: collapse section up to next heading of equal/higher level, never delete text; expand before hidden match navigation; folding view state not body modification. Nested fold semantics S03.
- Tables: insert/edit GFM rectangular table, row/column add/delete, keyboard traversal; preserve escaped pipe and unsupported structures; no merged cells. Native GtkTextView PoC required; if infeasible escalate ADR, no hidden WebKit fallback.
- Attachments: import local image/PDF/document into managed library, stable ID and link, inline image preview or file card, explicit open with system handler; no auto-download, unsafe paths or auto-execution. Remove attachment reference with undo; only purge unreferenced managed assets via explicit safe policy defined in S03. Gallery filters active attachments, opens owner note.
- Internal links: type >> or use insert menu to choose active note; link stable identity, display label independently; renamed/moved note still opens, deleted target gives clear unavailable/restore indication. Section link targets stable section identity if approved; do not guess broken links. S03/S04 define syntax and resolution.
- Tags: normalized display/name, add/remove, sidebar tag filter; smart folders saved filter combinations of tags and supported search predicates, no actual folder move or duplicate notes. Rename tag keeps associations; delete smart folder does not delete notes.
- Quick Note: supported command invocation opens new or designated draft (new note proposed) through running application; user-configured GNOME shortcut, no assumption of unrestricted global shortcut, always-on-top or positioning. Test target GNOME versions.
- GNOME Search Provider: opt-in or explicit setting before exposing local titles/snippets to Shell; exclude trash, obey privacy settings, open stable ID. No note content sent over network.
- Export PDF/HTML: local export rendered from supported syntax, no active script/remote fetching; preserve originals and report unsupported content.
- External monitoring: scan/watcher, reconcile changes by identity, update index, never overwrite dirty drafts or silently drop note; conflicts require explicit resolution. No built-in multi-device merge/sync promise.

## 11. Keyboard shortcuts (proposed)
Follow platform conventions and resolve conflicts before release. Ctrl denotes Control, not macOS Command.
| Action | Shortcut |
|---|---|
| New note | Ctrl+N |
| Save now | Ctrl+S |
| Global search | Ctrl+K |
| Find in note | Ctrl+F |
| Next/previous match | Ctrl+G / Ctrl+Shift+G |
| Undo/redo | Ctrl+Z / Ctrl+Shift+Z |
| Cut/copy/paste/select all | Ctrl+X/C/V/A |
| Bold/italic | Ctrl+B/I |
| Toggle source mode | Ctrl+Shift+M |
| Focus mode | Ctrl+Shift+F |
| Toggle sidebar | F9 |
| Preferences | Ctrl+, |
| Quit | Ctrl+Q |
| Close transient / back | Esc (context-sensitive; never discard draft) |
Delete key removes text when editing, not note. Note deletion from list context menu or explicit action; do not bind a global destructive shortcut by default. Standard text input shortcuts and IME take precedence in editable controls. Actions must be discoverable through menu/shortcut reference.

## 12. Accessibility, feedback and acceptance
Meaningful accessible names/roles/states for icon buttons, selected rows, checkboxes, editor modes, dialogs; visible focus, predictable Tab/Shift+Tab, keyboard alternatives to pointer gestures; do not use color alone for errors or pins; honor system scaling/contrast, reduced motion where available. Screen reader and keyboard checks start at v0.1; v1.0 deeper verification. Toasts are nonblocking, errors persist until resolved, modal dialogs reserved for destructive or blocking decisions. Loading indicators for long work, no blocking GTK main thread. Empty state has one relevant action. Search highlights and translations cannot alter note data. No fabricated saved/search states. See [acceptance matrix](ACCEPTANCE_CRITERIA.md) for requirement-specific checks; implementation and test execution are not part of S02.

## 13. Open design decisions and handoff
Human review completed on S02 defaults (breakpoints, title extraction, list grouping/sorting, blank note policy, folder delete/restore, shortcut mappings, search scope/ranking, language/theme choices, trash cleanup timing, import/export defaults). Approved S03 specifies Markdown dialect/round-trip, stable ID/metadata/path, revision and concurrent save, trash transactions, index normalization and recovery, document undo history, attachments/links encoding. Approved [S04](API_CONTRACT.md) specifies service APIs, error/event/concurrency model and GTK adapter boundary. TD-001–012 approved in TECHNICAL_BASELINE; exact dependencies, candidate MSRV, SDK/portal/storage/editor PoC gates remain unverified. No developer should infer a new architecture choice from this approved UX baseline or implement advanced features before approved contracts.

The 2026-12-08 user-directed refinement changes the pane defaults and control
presentation described above. Review its actual native captures and complete
the relevant manual GNOME checks separately from the historical S02 approval.
Current execution and acceptance status is tracked in
[IMPLEMENTATION_STATUS](IMPLEMENTATION_STATUS.md).
