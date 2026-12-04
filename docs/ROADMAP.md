# Product roadmap

Draft milestones, not implementation tasks or delivery dates. See [requirements](REQUIREMENTS.md).

- **v0.1 Foundation:** workspace, Markdown storage/identity, create/read/edit/list/autosave, atomic write/revision protection, soft-delete/retention and minimal trash restore, mandatory persistent draft recovery with crash-safety verification (TD-010, CF-002/004), adaptive shell, basic search, system theme and localization infrastructure.
- **v0.2 Essential Notes (MVP):** Rich Text and Markdown Source, native formatting, undo/redo, clipboard, find in note, nested folders, pin/sort/group, trash UI, FTS5, import/export Markdown, focus mode, English/Vietnamese, Flatpak and Cargo builds.
- **v0.3 Advanced Notes:** tables, folding, attachments and gallery, internal/section links, tags/smart folders, Quick Note, GNOME search provider, supported external edits/reconciliation, PDF/HTML export.
- **v1.0 Stable Release:** benchmark, security, accessibility, recovery validation, usability, packaging and whole-system verification. Safety and accessibility basics apply from first implementation, not only v1.0.
- **Later:** encryption, drawing, recording/transcription, OCR. No collaboration/cloud service commitment.

## Gates
S01–S05 merged in PR #1; CORE-000 approved technical/contract amendment must merge before dependent work (see [handover](HANDOVER.md)); editor proof of concept and storage contract validated before dependent parallel work; core tasks in dependency order; independent scoped PRs, reviewer and CI checks; final local GNOME/Wayland verification by Codex and human approval. The planner owns actual task graph. No implementation is authorized by this roadmap alone.
