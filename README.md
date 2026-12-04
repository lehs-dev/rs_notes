# RS Notes

A planned native GNOME/Wayland personal note-taking application written in Rust, inspired by Apple Notes and built around user-owned Markdown documents.

**Status:** CORE-001 workspace bootstrap in review; no usable note-taking application yet.

- GTK4/libadwaita, plain gtk4-rs, native GtkTextView
- Rich Text and Markdown Source editing
- Local Markdown library with a rebuildable SQLite search index
- One library, nested folders, recoverable deletion (30 days)
- English and Vietnamese; Flatpak and Cargo distribution
- License: [GPL-3.0-or-later](LICENSE)

Start with [the specification index](docs/INDEX.md), [product specification](docs/PRODUCT_SPEC.md), [requirements](docs/REQUIREMENTS.md), [roadmap](docs/ROADMAP.md) and [accepted decisions](docs/adr/README.md).

The Human Orchestrator approves product scope, architecture, contracts and merges. S01–S05 specification baseline approved on 2026-12-05; PR #1 merged; CORE-000 approved [technical baseline](docs/TECHNICAL_BASELINE.md) and [contract clarifications](docs/CONTRACT_CLARIFICATIONS.md) merged in PR #2; CORE-000 documentation/decision closure verified. Human-approved [Core Foundation plan](docs/CORE_PLAN.md) and [task registry](docs/TASKS.md) define the next steps; implementation requires explicit assignment. Read [AGENTS.md](AGENTS.md), [CONTRIBUTING.md](CONTRIBUTING.md), and [handover](docs/HANDOVER.md). Draft specifications are not authorization to implement. See [development setup and verification status](docs/DEVELOPMENT.md) for the bootstrap; build and compatibility are not claimed until verified.
