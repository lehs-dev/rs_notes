# RS Notes

A planned native GNOME/Wayland personal note-taking application written in Rust, inspired by Apple Notes and built around user-owned Markdown documents.

**Status:** specification only; no implementation or runnable application yet.

- GTK4/libadwaita, plain gtk4-rs, native GtkTextView
- Rich Text and Markdown Source editing
- Local Markdown library with a rebuildable SQLite search index
- One library, nested folders, recoverable deletion (30 days)
- English and Vietnamese; Flatpak and Cargo distribution
- Selected license: GPL-3.0-or-later (full license file pending)

Start with [the specification index](docs/INDEX.md), [product specification](docs/PRODUCT_SPEC.md), [requirements](docs/REQUIREMENTS.md), [roadmap](docs/ROADMAP.md) and [accepted decisions](docs/adr/README.md).

The Human Orchestrator approves product scope, architecture, contracts and merges. Draft specifications are not authorization to implement. No code exists yet.
