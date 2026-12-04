# Storage specification

CORE-000 | CF-001–007 approved by Human Orchestrator on 2026-12-05; amendment recorded for review/merge. See [clarifications](CONTRACT_CLARIFICATIONS.md) and [technical baseline](TECHNICAL_BASELINE.md). Implementation and verification remain pending.

S03 | v0.4.0 | Approved by Human Orchestrator 2026-12-05 (commit d265a62).
ADR-003/005/006/007/008 and approved S02 apply. [DATA_MODEL](DATA_MODEL.md) defines identity and fields; [EDITOR_SPEC](EDITOR_SPEC.md) defines body. No runtime implementation or verified filesystem guarantees yet. See approved [S04 API](API_CONTRACT.md) and [architecture](ARCHITECTURE.md) for orchestration.

## 1. Filesystem layout and XDG
Proposed concrete layout (UUID path components; user folder display names in manifests, not directory names). This intentionally refines S01's illustrative title-based filenames to eliminate rename collisions and unsafe names while preserving physical folder hierarchy.
```text
library/
  library.toml
  folders/
    <folder-id>/
      .folder.toml
      <note-id>.md
      <child-folder-id>/
        .folder.toml
        <note-id>.md
  trash/
    <note-id>/
      note.md
      entry.toml
  attachments/                # v0.3
    <note-id>/
      <attachment-id>/
        meta.toml
        data
  smart-folders/              # v0.3
    <smart-folder-id>.toml
  .rs-notes/
    lock
    journal/
      <operation-id>.toml
```
Default root: $XDG_DATA_HOME/rs-notes/library (fallback ~/.local/share/rs-notes/library). Config: $XDG_CONFIG_HOME/rs-notes/settings.toml. State: $XDG_STATE_HOME/rs-notes/ (UI and mandatory private recovery drafts (TD-010)). Index: $XDG_CACHE_HOME/rs-notes/<library-id>/index.sqlite3; verify bound canonical root too to avoid copied-library collision. Follow XDG fallbacks if unset/invalid, use actual sandbox-provided XDG directories in Flatpak. No hardcoded home/user, no broad filesystem permission. Root selection via user-mediated chooser; actual persistent portal directory access must be tested on supported runtime before promising custom libraries in Flatpak. If denied/unsupported, retain previous library and show actionable error. File paths stored as platform-native paths internally, relative validated components in manifests; do not accept arbitrary untrusted absolute paths.

New library requires empty writable directory, explicit creation, generate library/default folder IDs and manifests using recoverable initialization (incomplete init marker, resume or explicit cleanup; never treat existing unknown files as ours). Recognized existing library opens after validating schema and lock. Nonempty unknown directory rejected, import instead. Switch flushes draft, prepares target before changing active config; on failure retain current library. No automatic migration or deletion of former library. Copying a closed library for backup supported; snapshots during writes not guaranteed consistent; exclude derived cache, include trash, attachments and pending journal if present. No built-in sync guarantee.

## 2. Authoritative formats
TOML UTF-8 manifests:
```toml
# library.toml
schema_version = 1
id = "751b5471-13df-4c96-bd19-8b1287facdb5"
default_folder_id = "f693395a-fd2a-4a36-9a8d-fd8d39c33320"
```
```toml
# .folder.toml; parent determined by directory path
schema_version = 1
id = "f693395a-fd2a-4a36-9a8d-fd8d39c33320"
name = "Notes"
created_at = "2026-12-05T00:00:00.000Z"
```
```markdown
---
schema_version: 1
id: "3a0ac7e0-1a82-4ac0-926a-3f11e8203bbc"
created_at: "2026-12-05T00:00:00.000Z"
updated_at: "2026-12-05T00:00:00.000Z"
pinned: false
tags: []
---
# RS Notes

- [ ] Write specification
```
File begins with exact delimiter line '---', closing delimiter exact '---' on its own line; body starts immediately after closing delimiter newline. No automatic stripping of leading/trailing blank body lines. New files LF UTF-8 no BOM; read LF/CRLF and optional UTF-8 BOM without modifying untouched bytes. Frontmatter uses restricted YAML mapping, unique string keys, scalar/string/bool/int/null, bounded nested sequences/maps for unknown fields; reject duplicate keys, aliases/anchors, custom tags, merge keys, invalid UTF-8, unbounded expansion; parse without executing anything. Timestamps quoted strings; do not let implicit YAML conversion change types. Metadata/body independently preserved: body-only update may rewrite known metadata (updated_at), but preserve unknown fields and untouched body spans; metadata-only update preserves exact body bytes. Unknown metadata comments/formatting may normalize on metadata rewrite (documented), values must survive; if unable to preserve safely refuse write. Explicit future schema refusal (read-only recovery/export), no auto-downgrade. Plain external .md lacking managed frontmatter is an import candidate, not a silently adopted managed note. Filename UUID must match metadata UUID for managed files; v0.3 external filename mismatch surfaced and explicit repair, no silent overwrite. User note text remains readable by ordinary Markdown editors even with UUID filename.

Trash entry.toml: schema_version, note_id, original_folder_id, original_relative_path (validated relative diagnostic), deleted_at UTC RFC3339; body and metadata retained unchanged in note.md. Attachments manifest v0.3: schema_version, id, owner_note_id, original_name, media_type, byte_size, sha256; binary stored as fixed 'data', original name never used as a path. Smart filter TOML schema v0.3 contains validated structured filters only (not SQL). No secret tokens in library metadata.

## 3. Access and consistency
Acquire exclusive advisory OS file lock on stable .rs-notes/lock before writable open, hold until close; never delete/recreate lock while held. All app writes serialized per library; background reads use consistent committed snapshots; lock contention yields actionable read-only/open failure, not force unlock. Lock is cooperative, not protection against other apps. Require supported local filesystem with same-filesystem atomic rename and file/directory sync semantics; detect/report unsupported operations or reduced durability, do not claim durable success if required sync fails. Remote/network/synced filesystems not guaranteed. Never follow symlinks in managed traversal or mutation; export also rejects protected roots and unverified aliases under CF-001; reject escaping root, nonregular files, unexpected path components; use directory-relative/no-follow operations where available to reduce TOCTOU. Unknown files left untouched; duplicate IDs block affected writes and are reported. Do not scan journal/temp files as notes. Read failure never becomes empty note. Preserve file permissions as appropriate; new private data files mode 0600 and dirs 0700 where supported; avoid logging body/path unnecessarily.

## 4. Single note write protocol (FR-003, NFR-009)
Core receives note ID, expected revision and expected current location, new body/metadata and draft generation. Validate identity/schema/path, acquire serialized mutation context. Read authoritative bytes and compute SHA-256; if mismatch/missing/moved unexpectedly, return conflict (never recreate missing note silently). Validate target; stage complete bytes in exclusive temporary regular file in same directory; write all, flush/sync file, then revalidate expected revision/location immediately before rename. For new file use atomic no-replace publication; for existing file atomic replacement; sync parent directory, then acknowledge durable result (new revision, generation). Index update happens after file commit; index error separate degraded warning. On pre-rename failure keep previous file, remove only own temp if safe; retain draft. On rename succeeded but directory sync failed, report outcome uncertain, re-read/reconcile before retry; do not blindly retry old revision or claim old file intact. After crash temp files never authoritative; recover only recognized own temps after verifying target/journal. Do not truncate in place.

Important limitation: POSIX ordinary rename is not compare-and-swap against uncooperative external writers. The second revision check narrows but cannot eliminate the race between check and rename; no guarantee of preventing every concurrent external edit. MVP documents unsupported concurrent external writes; v0.3 monitoring/conflict handling still best effort, explicit conflict copies/recovery, no automatic merge. PoC must examine whether stronger platform-specific safeguards are needed; do not claim transactional external sync. File fsync + directory fsync on supported local FS improve durability, not hardware-failure immunity.

## 5. Multi-step operations and recovery
Within library use same-filesystem no-replace rename for note moves (byte-identical; sync both parents), folder subtree moves (stable ID), and folder rename (manifest atomic rewrite). No cross-device automatic fallback. Before any multi-path operation (trash/restore, recursive folder deletion, purge with attachments, v0.3 bulk tag rename), write durable versioned intent journal with op UUID, type, validated source/destination IDs/paths, expected revisions, planned steps, progress. Stage manifests first, sync, publish intent before first mutation. After each idempotent step sync affected dirs/files, persist progress atomically. On startup acquire lock, recover unfinished intents before serving writable library/index. Determine step by actual identity/digest at source/destination, not progress marker alone. Roll forward only if preconditions match, never overwrite ambiguous destination; if both/neither or changed bytes, stop operation and mark recovery required; preserve surviving data, surface affected IDs, offer export/support. Don't blindly replay destructive actions. Complete journal only after durable final state; index reconcile after. Journal is not a database transaction: interrupted multi-note operations can be partially applied, explicitly reported/recovered, not falsely presented as atomic. No concurrent read of intermediate state by UI; if recovery blocked affected collection read-only with clear status. Approved [S04 API](API_CONTRACT.md) defines operation result/report model.

Trash: flush dirty note; confirm active identity; create staged trash entry with deletion time, journal, move note into entry note.md, sync; publish complete entry and remove active view; retain attachments. Restore: choose original folder by ID else default with notice, validate no duplicate/overwrite, journal move bytes back to UUID file, sync, remove only own empty trash manifest/dir. Recursive folder deletion: enumerate known subtree and counts, journal deterministic note list with revisions; soft-delete each, then remove empty known folders bottom-up (never delete unknown files; if present, stop/report and keep folder); no automatic recreation of deleted hierarchy on note restore. Default folder protected. If any step fails, report partial progress and pending recovery, not success. Manual purge only after explicit confirmation; expiry purge only when eligible; journal intent lists exact note/owned assets; validate identity/path, never recursively delete arbitrary directory; delete known files, sync, remove manifest/dir; unknown files block purge and surface. Permanent delete is irreversible, journal cannot recover already deleted bytes. Purge never starts before 30*24h since deleted_at UTC (manual explicit purge exception); if clock earlier than deletion, invalid timestamp or detected discontinuity, skip auto purge and warn. Startup + periodic cleanup (proposed hourly while running); no daemon, no claim exact cleanup moment. Large forward clock jump while app closed cannot always be detected; document reliance on correct system clock, prefer conservative skip when uncertain. Trash restore/purge operations exclude same note concurrently.

## 6. Drafts and autosave (CF-002/004; TD-010)
One in-flight note save per note; serialized mutation lane. 500 ms debounce after committed input; use immutable generation/session snapshot, update base version only on successful durable receipt, keep newer draft Dirty. Flush or explicitly resolve on switch/quit/move/delete; never lose input on errors. Persistent draft recovery is mandatory in Core Foundation, including crash verification, not optional or deferred to v1.0. It does not replace authoritative save.

### Private storage and identity
```text
$XDG_STATE_HOME/rs-notes/
  recovery.lock
  recovery/<library-id>/<note-id>/<recovery-id>.toml
```
Use stable application-level advisory recovery lock (not deleted/recreated while held); acquire before recovery-store access and before library lock for consistent lock order, release after library resources on shutdown. Contention/permission failure explicit, no second writer. Only one writable recovery store per application state root; no direct GTK I/O. Private dirs 0700/files 0600 where supported, no symlinks/nonregular entries, no body logs or telemetry. Recovery stream core-generated RecoveryId distinct from OperationId, bound to library origin + LibraryId + NoteId + EditorSessionId. At most one live stream per session/note, independent historical streams retained. Persistent origin includes validated root identity, not merely LibraryId; canonical root and available filesystem identity evidence must distinguish copies, and moved/unverifiable roots require explicit resolution. Never reuse persisted runtime epoch/path capability. Unknown metadata/schema or malformed snapshot surfaced and preserved, not silently rewritten or deleted.

### Snapshot format v1
Single atomic TOML UTF-8 file with fields: schema_version=1, recovery_id, library_id, library_origin (structured validated root identity), note_id, editor_session_id, generation, base_revision (SHA-256), base_location (logical validated location, not opaque runtime path token), captured_at (UTC RFC3339), body (exact UTF-8 Markdown, escaped TOML string preserving CRLF/whitespace/control escapes), body_sha256 (digest of exact body bytes). Validate path IDs against contents, digest, origin and supported schema; no interpretation of metadata as authorization. No change to authoritative note/library schema. Exact encoding for root identity must preserve platform path semantics; if evidence is insufficient mark origin unresolved rather than infer equivalence.

### Persistence, ordering, scheduling
Validate identity and current epoch; allow conflicted old base revision for recovery only. Serialize one complete record to exclusive same-directory temp; sync file; atomic no-replace create or replace exact stream; sync parent and newly created ancestor directory entries; only then report RecoverySaved. Before publication failure preserves prior durable file; after rename but before directory sync outcome may be uncertain (old or new intact after restart on supported FS), never promise prior version survives every crash. Do not auto-promote temp files. Retain previous durable snapshot on pre-publication failure, keep latest draft in RAM, report degraded/uncertain recovery; independent safe note save may still succeed. Compare generations only within matching stream: newer replaces, equal identical body idempotent, lower or equal-different rejected. Runtime watermark prevents late recreation of saved/discarded records, including saves before first snapshot ID allocation. Explicit discard closes stream; a subsequent editor session has fresh ID.
Recovery debounce ~250 ms, schedule at most ~2 s apart during continuous committed edits; timing is scheduling target, not durability deadline. Coalesce superseded unaccepted snapshots, preserve latest dirty body, do not drop accepted requests; bounded queue backpressure handled off GTK I/O. Do not snapshot IME preedit. Authoritative autosave debounce remains ~500 ms. On flush gate wait for durable save or explicit safe resolution, recovery coverage must not be mistaken for saved note.

### Recovery and cleanup
At startup list summaries and issues even with unavailable library when recovery store available; load selected snapshot only with exact key/version. Existing matching base may reopen as unsaved draft after user choice; changed/missing/trashed note or ambiguous origin never overwritten/recreated automatically. Offer copy/export via core, save as new when possible, or explicit discard; original recovered stream retained even after opening in new session until explicit discard. No auto-merge or automatic expiry, including 30-day trash policy. Discard requires exact key, origin, version and generation, explicit consent; unlink + sync, uncertainty reported. Cleanup after durable note save only if same origin/note/session/RecoveryId and stored generation <= acknowledged generation from that canonical history; verify record before unlink. No-op save only qualifies if durability established. Failed cleanup warns without undoing durable note save; stale/other-session snapshots untouched. On restart do not auto-delete merely because bytes/generation match current note. A crash after note save before cleanup may leave redundant snapshot; show it for resolution.
No guarantee for RAM-only or not-yet-durable changes, failed disk writes, sudden storage/hardware failure; snapshots plaintext, not backups or encryption. Verify actual crash/fault cases before claiming recovery capability.

### Export safety (CF-001)
Core-only shared validation/publication path for note/draft export; App-scoped inspection/draft export can run without active library if protected roots can be established. Reject destinations inside active/default/known or recognizable managed libraries, private application roots (config/cache/state/recovery/journal), symlinks, special files, unsafe aliases and ambiguous portal mappings. Validate path components and directory/file identity, no-follow relative traversal where supported; fail closed if unsure. Inspect returns one-use runtime token for existing regular file, bound to path/parent/identity/revision, expires after 5 monotonic minutes and invalidates on library switch/shutdown. Explicit overwrite confirmation; revalidate immediately before publication; NoReplace atomic for absent target, never overwrite a newly appeared file. Stage/sync/rename/sync dir per §4; post-publication sync failure OutcomeUncertain. Ordinary rename is not CAS against uncooperative external writers; document residual race. Worker dead: copy draft, safely recover core before file export, no separate GTK writer. Portal alias and filesystem primitives require actual PoC.

## 7. Search index
SQLite cache only, schema and parser-normalization version in meta with library ID/root fingerprint. Proposed logical tables: note_index(rowid, note_id unique, folder_id, revision, title, preview, plain_body, created_at, updated_at, pinned); FTS5 virtual table with rowid mapping, normalized title/body; v0.3 derived tag/attachment/link tables. Use one SQLite transaction for metadata and FTS replacement/removal, never commit index before library mutation. Rebuild by validated scan into fresh DB, publish only complete index under serialized coordinator; replay newer committed changes or restart if generation changed. Old index may serve clearly marked stale results; verify returned note ID/revision before opening. If cache absent/corrupt/schema changed, rebuild; no loss of content. Startup scan reconciles missing/new/changed revisions, duplicate IDs and malformed files produce warnings; don't erase authoritative data. Index failure returns degraded state; basic scan fallback if feasible (otherwise explicit search unavailable). No WAL/caches required in backup. Index contains plaintext derived note content, private permissions; no telemetry. Rebuild never deletes or alters library.

v0.1 literal case-insensitive substring over derived text; v0.2 query grammar: trim, quoted phrases (unclosed quote treated literal or explicit syntax error; proposed error), unquoted terms ANDed and prefix-matched (no implicit wildcard in quoted phrase); tokenize safely, quote each generated FTS expression, bind MATCH argument, no raw operators. Empty/no searchable tokens returns no results for nonempty input; empty original query exits search. Normalize search copies only: Unicode casefold, NFD, strip combining marks, map Vietnamese đ/Đ to d; retain original text for display; tokenizer unicode61 with remove_diacritics 2 as defense, explicit normalization needed for đ. Ranking title match first, FTS5 bm25 ascending, updated_at descending, note ID ascending; scope direct folder or all active. Highlight original grapheme ranges via normalization mapping or safe plain snippet without incorrect ranges; never interpret HTML. Find-in-note separate literal casefold search, no accent-fold promise, matches visible/source text per mode. FTS5 reference: https://www.sqlite.org/fts5.html . Validate quoted syntax, punctuation, Vietnamese accents and ranking on selected library version; no promise of fuzzy/linguistic stemming.

## 8. External changes, attachments and migrations
MVP scan on open and check revision before mutation; watcher official v0.3. Watcher events hints, debounce/re-scan relevant subtree, verify identity and revision, avoid self-event loops by revision, do not trust event order. Clean open note reload with notice, dirty note conflict retains external and draft; user explicitly reloads or saves draft as new/export. External delete/move detected, no silent recreation. Duplicate/malformed IDs quarantine logically/read-only, no automated destructive repair. Unknown schema cannot write; migration requires explicit versioned plan, backup, durable intent, validation, no downgrade, human-approved contract before implementation.
v0.3 attachments: import local regular file via chooser, copy into staging, digest, atomic publish with owner manifest; do not auto-fetch network. Link syntax proposed in EDITOR_SPEC, stable IDs preserve moves. Removed reference does not immediately delete bytes; explicit safe purge policy, no background active-asset GC until approved. Trash retains assets; note purge removes only validated owned assets. Export with attachments may rewrite links in exported copy only; never change library body. No cross-library links resolved by guess.

## 9. Verification matrix (not run)
Round-trip exact untouched bytes (LF/CRLF/BOM), unknown metadata, malformed/duplicate keys, future schema, duplicate ID/path mismatch; atomic write fault injection at each stage, disk full, permission denied, rename/sync uncertain outcome; simultaneous cooperative instances, external race documented; journal crash at each step, partial folder deletion, unknown files, no-replace restore, expiry boundaries/fake clock; index delete/corrupt/rebuild, stale generation, FTS injection/Vietnamese ranking; symlink/path traversal, unsupported FS, Flatpak chooser persistence, library switch dirty/denied, private draft recovery (including multi-session identity, stale discard/late snapshot, crash/restart, continuous edit scheduling and unavailable library), export destination token/alias/no-replace/fault paths. Verify on supported local FS and GNOME/Wayland, not just mocks. No tests have been executed.
