# Data model specification

CORE-000 | CF-001–007 approved by Human Orchestrator on 2026-12-05; amendment recorded for review/merge. See [clarifications](CONTRACT_CLARIFICATIONS.md) and [technical baseline](TECHNICAL_BASELINE.md). Implementation and verification remain pending.

S03 | v0.4.0 | Approved by Human Orchestrator 2026-12-05 (commit d265a62).
Normative within this approved baseline: MUST/SHOULD/MAY. Accepted ADRs and approved S02 behavior constrain it; Approved [S04](API_CONTRACT.md) specifies Rust signatures and ownership, subject to validation. No implementation exists. See [storage](STORAGE_SPEC.md), [editor](EDITOR_SPEC.md), [UX](UX_SPEC.md), [requirements](REQUIREMENTS.md).

## 1. Identity and types
IDs are distinct domain types (LibraryId, NoteId, FolderId, AttachmentId, SectionId, SmartFolderId, EditorSessionId, RecoveryId) with canonical lowercase hyphenated UUID string representation. Proposed UUID v4 generation using OS randomness; imported valid UUIDs may be recognized only in explicit library recovery/open, not normal import. Never reuse IDs intentionally. Identity does not depend on file path, title, folder, timestamp or index row. UUID collisions detected and refused, never overwritten. Library ID scopes references, cache and recovery; no automatic cross-library link resolution. UTF-8 strings; no NUL in user names/body or metadata; timestamps UTC RFC3339 with millisecond precision, offsets accepted on read then normalized only when metadata written. Use wall-clock timestamps for display, not concurrency. Revision is SHA-256 of exact persisted note bytes, opaque to UI; not timestamp. A session generation is monotonically increasing per open draft, never persisted as authoritative revision; private recovery records persist generation within their stream only. File path changes may conflict even with unchanged bytes.

| Entity | Fields (logical, not Rust signatures) | Authority |
|---|---|---|
| Library | schema_version, id, default_folder_id | library.toml |
| Folder | id, name, parent_id (optional at root), created_at | .folder.toml + physical parent |
| Note | id, folder_id, created_at, updated_at, pinned, tags, body, revision | frontmatter/body; parent derived from path; revision derived |
| NoteSummary | id, folder_id, title, preview, created_at, updated_at, pinned, tags, revision | derived; cache/index only |
| TrashEntry | note_id, original_folder_id, deleted_at, original_relative_path | trash entry manifest |
| Attachment (v0.3) | id, owner_note_id, original_name, media_type (untrusted hint), byte_size, digest | managed file + manifest |
| Document | source body, parsed block/inline projection, source ranges | editor state; Markdown authoritative |
| SearchQuery | text, scope (all or folder), request generation | transient |
| SearchResult | note_id, title, snippet, match ranges, rank, revision | derived from active notes |
| SmartFolder (v0.3) | id, name, query/filter, optional folder scope | library smart-folders metadata |
| AppSettings | library location, theme, locale, default editor mode | XDG config (not content) |
| EditorSession | library/note identity, base revision, draft body, generation, save status, selection, undo history | in memory; mandatory private recovery persistence for dirty drafts in Core Foundation (TD-010) |
| RecoveryStream | library origin, library_id, note_id, editor_session_id, recovery_id, generation, base_revision/location, captured_at, exact body and digest | private XDG state; not authoritative note |
| UiState | selected collection/note, window size, mode, fold/scroll | XDG state, disposable |

Relationships: one active library; folders form rooted forest under virtual root, one protected default Notes folder at root; each active note in exactly one real folder; each trash note in exactly one trash entry; attachment belongs to one note and cannot be shared by implicit ownership. Virtual All Notes, trash, smart folders and tags are views, never physical folders. No authoritative title/preview or duplicate folder_id in note metadata. No owner account/user table.

## 2. Invariants
- INV-01 identity immutable across content edits, move, pin, delete/restore; active and trash cannot contain same ID simultaneously in stable state.
- INV-02 physical folder parent defines hierarchy. Cycles, symlinks, duplicate IDs and same-parent normalized names are invalid. Default folder cannot move/delete; localized label is UI-only.
- INV-03 created_at immutable after creation; updated_at changes only on committed body edit (including checklist), never on move/pin/tag/index rebuild. Clock regressions must not affect revision checks. For local updates use max(previous timestamp, now); ties resolved by ID. External body edits v0.3 use external valid metadata or local observation according to reconciliation; do not silently rewrite files.
- INV-04 empty body valid; display title fallback localized at UI; stored title absent. Trash retention measured by deletion timestamp, not note update.
- INV-05 persisted unknown metadata preserved semantically or note marked read-only if preservation cannot be guaranteed; unsupported future schema never rewritten by older app.
- INV-06 no SQLite-only user data. All summaries, search results and attachment gallery rebuildable from library.
- INV-07 selection, cursor, undo, fold state and search are not content modifications. Never update revision for view-only operations.
- INV-08 no path or URI from note content grants filesystem/network access.
- INV-09 recovery identity is distinct from operation ID and runtime epoch. A persistent origin binding distinguishes copied libraries sharing LibraryId; unknown/moved roots require explicit resolution. Generation comparison only within the same stream; newer sessions never implicitly delete older streams. Recovery cannot authorize overwrite of a note; get a fresh NoteVersion after explicit resolution.

## 3. Names and normalization
Folder names are trimmed, NFC normalized, case-folded for collision comparison within parent (not display); reject empty, '.'/'..', slash, backslash, NUL/control, names exceeding 255 UTF-8 bytes; physical directories use IDs, not display names. Root default label localized without changing stored name. Tags v0.3: trimmed NFC display, Unicode default case-fold key (accent-sensitive identity, not search), no empty/control, duplicates merged by key per note; same key across notes defines tag group. Rename tag uses recoverable multi-note update; report partial/error, never silently lose associations. Smart folders store explicit filter values not raw SQL or executable code; deletion removes filter only.

## 4. Derived text
Parse Markdown using [editor dialect](EDITOR_SPEC.md). Walk blocks in document order and inline visible text; ignore raw HTML, formatting markers, horizontal rules and link destinations; link label and image alt text count; code text visible. Breaks create line boundaries; skip whitespace-only lines. First nonempty trimmed line = title, remaining nonempty lines joined by single spaces = preview; retain full title in derived data, preview cap 240 grapheme clusters (UI may ellipsize further); title search uses full derived text. Unsupported blocks use inert visible plain projection when safe, otherwise omitted from derived display, never from source. Untitled fallback not written/indexed; blank title represented absent. Search body includes visible title and remaining text; do not include YAML metadata or remote content. Use Unicode grapheme boundaries for user-visible truncation; no body normalization for display/search.

## 5. Note metadata v1
Required: schema_version integer 1, id, created_at, updated_at, pinned boolean, tags sequence (empty allowed); v0.1/0.2 preserve tags without requiring editing UI. Do not store folder_id or title as independent metadata. YAML safe subset and parsing are defined in storage. All domain mutators validate before writing. Unknown fields cannot be discarded to simplify serialization. Missing required fields in managed files are errors, not automatically repaired. Markdown import creates new identity and timestamps, default pin false, preserves recognized tags if explicitly requested; no overwrite. Body is UTF-8 text; exact source byte retention on untouched body; new edits use LF in edited regions. No arbitrary content-size rejection without explicit error; size/performance limits to be benchmarked after implementation using [S05 testing protocol](TESTING.md).

## 6. Lifecycle and ownership
Active → Trashed → Active or Purged; purged terminal, never restore by creating same ID. Trash metadata is separate to keep note bytes unchanged during delete/restore. Original path is diagnostic, original folder ID is restore authority; fallback to default Notes if missing. Attachments stay owned by note while trashed; no silent garbage collection of active unreferenced assets. Normal import/export do not implicitly change source note; export plain body default, optional metadata export. External moves recognized by ID only after validated scan (v0.3); ambiguous identities are quarantined logically, not moved/deleted automatically.

## 7. Validation fixtures
Test UUID parsing/collisions, empty title, first line heading/list/link/code/HTML, emoji/combining characters, folder name normalization/case collisions, nested parent move/cycle, duplicate note IDs, timestamps/ties, pin/move preserving body and updated_at, trash/restore identity, unknown metadata and schema refusal, index loss. See approved [S04 API](API_CONTRACT.md) for typed results and services. These are required test cases, not executed tests.
