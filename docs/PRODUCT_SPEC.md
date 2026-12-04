# Product specification

Version 0.2.0 — S01 approved baseline, 2026-12-05. Accepted decisions are in [ADRs](adr/README.md); S02 UX/acceptance criteria and S03 data/storage/editor baseline approved on 2026-12-05; S04 architecture/API approved on 2026-12-05; S05 governance and final specification baseline approved on 2026-12-05 (commit 9d2e2e3). Original baseline merged in PR #1; CORE-000 TD-001–012 and CF-001–007 approved, amendment merged in PR #2 at 54d8bd06ea707fe581812da42f132c675a58c225; CORE-000 documentation closure verified, compatibility and PoC gates remain open.

## Vision
RS Notes is a native personal note-taking application for Linux GNOME/Wayland, inspired by Apple Notes without copying macOS chrome. Native-first, local-first, Markdown-first, simplicity, privacy, extensibility and data integrity are guiding principles. Personal single-user use is the initial target; offline operation and no account or service dependency are proposed baseline requirements.

## Experience
Three panes: library/folders with counts, note list with title/preview/date and pinned grouping, and editor. Adaptive three/two/one-pane navigation and focus mode preserve the active note and draft. Follow GNOME appearance, keyboard navigation and accessibility. First meaningful content line supplies the display title; precise UX rules are in approved [S02](UX_SPEC.md); approved technical baseline is in [S03](DATA_MODEL.md).
Rich Text and Markdown Source edit the same document, not separate copies. Native GtkTextView is mandatory. Do not silently discard unsupported Markdown. Formatting, lists, checklist, headings and clipboard are MVP goals; table and section folding are advanced goals. Editor proof of concept is required before freezing the editor contract.

## Data
Markdown library and filesystem metadata are authoritative; SQLite is a rebuildable index. One active library, nested folders, default XDG storage with user-selectable directory. Notes retain stable IDs through renames/moves. Deleted notes remain recoverable for 30 days. External file editing is officially supported from v0.3; earlier releases still protect against overwrites. No application-level encryption in MVP. Approved metadata is YAML frontmatter, library config TOML, UUID identity and UTC timestamps; detailed format and migration rules in [S03 storage](STORAGE_SPEC.md).
 
## Architecture direction (approved S04 baseline)
Two Cargo workspace crates: notes-core (domain, services, storage, Markdown, search, errors, no GTK) and notes-gtk (views, editor adapter, application state and GNOME integration). UI never writes library files or SQLite directly. Core API is Rust, not HTTP. Proposed technology: comrak, serde, rusqlite/FTS5, uuid, chrono, notify (v0.3), thiserror, tracing, gettext, tempfile. [S04 architecture](ARCHITECTURE.md) and [API contract](API_CONTRACT.md) define approved concurrency and public interfaces, subject to compile/PoC gates. [Technical baseline](TECHNICAL_BASELINE.md) records approved platform, runtime floor, toolchain and application ID; exact dependency versions, candidate MSRV and compatibility verification remain pending. Persistent draft recovery mandatory in Core Foundation (TD-010). No Relm4 or WebKit editor. Flatpak and Cargo builds, English/Vietnamese UI and GPL-3.0-or-later are accepted.

## Scope
v0.1 foundation; v0.2 usable MVP; v0.3 advanced notes; v1.0 stable release. See [requirements](REQUIREMENTS.md) and [roadmap](ROADMAP.md). Excluded initially: collaboration, web sharing, accounts/cloud backend, mobile, AI assistant. Later candidates: encryption/locked notes, drawing, recording/transcription, OCR. No promised built-in sync; user-controlled external tools may be considered only with safe reconciliation.

## Source and review
Based on the supplied Vietnamese idea document “Ứng dụng ghi chú GTK-rs cho GNOME/Wayland (kiểu Apple Notes)” (2026-12-05), the session's specification proposal, and explicit approval of ADR-001 through ADR-012. The original conversation is not a required dependency for later sessions. Proposed details must be approved in the PR or subsequent ADRs.
