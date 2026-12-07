# RS Notes

A native GNOME note-taking application for Linux, written in Rust with GTK4
and libadwaita. Your notes live in a local Markdown library; SQLite provides
a rebuildable search index.

**Status: development preview.** The core storage, worker runtime, draft
recovery, Rich/Source editor and Flatpak packaging are implemented on the
development branch. The native editor and sandbox verification gates remain
open. This is not a stable release. See the
[implementation and verification status](docs/IMPLEMENTATION_STATUS.md)
for the exact upstream baseline, available features and outstanding checks.

## What the application does

- Creates and edits UTF-8 Markdown notes with a native `GtkTextView`.
- Organizes notes in nested folders, pins and moves notes, and displays
  previews with date groups and selectable sorting.
- Searches active notes, imports Markdown files, and rebuilds the search index
  from the app menu. Partial results and read failures remain visible.
- Moves deleted notes to **Recently Deleted**, supports restore and read-only
  previews, and requires confirmation for permanent deletion.
- Provides Rich Text and Markdown Source views of the same document, logical
  undo/redo, formatting, checklists and Find in Note.
- Saves changes automatically through a dedicated core worker and keeps
  persistent recovery snapshots separate from saved notes.
- Opens recovery snapshots explicitly, copies or exports drafts, and retains
  unsaved text when an operation fails.
- Uses stable note identities, checked revisions, atomic file publication and
  journal recovery. The search index can be rebuilt from the Markdown library.
- Opens with a note list and spacious editor, with the folder library available
  through its sidebar toggle or F9. Compact navigation and focus mode preserve
  the open draft.
- Supports the default XDG library or a user-selected directory, appearance
  and editor-mode preferences, and English/Vietnamese UI. Flatpak uses the
  file chooser portal.

Native clipboard, Vietnamese input-method composition, accessibility and
Flatpak directory access still require the reference-host checks listed in
the [status document](docs/IMPLEMENTATION_STATUS.md#verification-still-required).
Source mode preserves Markdown constructs that Rich mode cannot safely edit.

## Build and run

The checked-in toolchain is Rust **1.100.1**. A native build requires
**GTK 4.22+**, **libadwaita 1.9+**, a C compiler and `pkg-config`. The approved
reference platform is Arch Linux x86_64 with GNOME/Wayland. Exact dependencies
are pinned in `Cargo.lock`; see [development setup](docs/DEVELOPMENT.md).

The current integrated preview is [PR #12](https://github.com/lehs-dev/rs_notes/pull/12)
on `fix/mvp-completion`. Build that branch to test the application described here:

```sh
git clone --branch fix/mvp-completion https://github.com/lehs-dev/rs_notes.git
cd rs_notes
cargo build --workspace --locked
cargo run -p notes-gtk --bin rs-notes --locked
```

On first launch, the application opens or creates its private default XDG
library. Use **New note** to start writing. To choose another location, use
**Create library** with an empty directory or **Open library** with an existing
RS Notes library. An ordinary directory of unrelated `.md` files is not a
managed library; use **Import Markdown…** for those files.

Check the save status before closing. An error or conflict keeps the draft
available for copying, export or **Save draft as new note**. **Recently Deleted**
retains notes for 30 days unless you explicitly delete them permanently.
Restore preserves the note's identity; if its original folder is gone, the
note returns to **Notes**. Folder hierarchy itself is not restored.

Change theme, default editor mode and interface language in **Preferences**.
Restart the application after changing language so every label is updated.
Your note content is not translated.

### Writing layout

The default layout shows the note list beside the document. Open **Library**
with the sidebar button or **F9** when choosing a folder; on a wide window it
sits beside the list, and at smaller widths it opens as a drawer. Below the
compact breakpoint, **Back** moves between the list and editor.

The list header groups the collection title, count, new-note, search and sort
actions. **Ctrl+K** reveals global search; an active query stays visible and
**Escape** clears it and returns to the collection. **Ctrl+F** reveals Find in
Note, and **Escape** closes it and returns to the editor. Both search controls
stay out of the writing area until requested. Formatting and less frequent
note actions are grouped in native menus, with a compact editor toolbar and
accessible labels. **Ctrl+Shift+F** enters or leaves focus mode.

This refinement follows the requested quieter interface. Candidate-specific
native screenshots, visual review and build results are recorded in
[the integration PR](https://github.com/lehs-dev/rs_notes/pull/12). The layout
remains part of the development preview; reference-host acceptance is separate.

To test without touching existing notes or settings, launch a separate process
with disposable XDG directories as shown in the
[development guide](docs/DEVELOPMENT.md#isolated-manual-run). The application
uses one main window; a second launch may activate the existing process.

## Keyboard shortcuts

| Action | Shortcut |
| --- | --- |
| New note / save now | Ctrl+N / Ctrl+S |
| Search all notes / find in the open note | Ctrl+K / Ctrl+F |
| Next / previous match | Ctrl+G / Ctrl+Shift+G |
| Undo / redo | Ctrl+Z / Ctrl+Shift+Z |
| Bold / italic | Ctrl+B / Ctrl+I |
| Switch Rich/Source mode | Ctrl+Shift+M |
| Toggle library sidebar | F9 |
| Enter / leave focus mode | Ctrl+Shift+F |
| Preferences / quit | Ctrl+, / Ctrl+Q |

Finish or cancel input-method composition before navigation. Keyboard actions
must preserve transient IME input; that behavior still needs native validation.

## Verification

The headless core does not require GTK development packages or a display:

```sh
cargo test -p notes-core --locked
```

On a machine with the native development packages:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
```

Display-dependent tests are explicitly separate. Passing headless tests does
not establish IME, screen-reader, portal or complete user-flow correctness.
The [testing specification](docs/TESTING.md) defines those checks.

With Weston and `dbus-run-session` also installed, run the supplementary
native editor and app smoke fixtures from the repository root:

```sh
bash scripts/test-native.sh
```

This runs four isolated native fixtures with disposable synthetic data:
editor buffers and clipboard, real Rich input actions, application lifecycle,
and visual layout. The script retains PNG captures of actual GTK widgets and
the checkout commit. CI is configured to upload them as
`rs-notes-ui-<head-sha>`; artifacts can also be retained after a failing fixture,
so check the run result as well as the images for the exact revision. See the
[native verification guide](docs/DEVELOPMENT.md#native-editor-verification)
for capture filenames, execution details and remaining GNOME acceptance checks.

## Flatpak

The development manifest targets **GNOME Platform/SDK 50** and the
**Freedesktop Rust extension 25.08**. Build preparation vendors the locked
Cargo dependencies; compilation inside the SDK is offline. Follow the
[Flatpak build and verification guide](packaging/flatpak/README.md).

A successful **Flatpak verification** workflow uploads an installable
development bundle and `commit.txt` as an artifact named
`rs-notes-flatpak-<head-sha>`, retained for 14 days. Check the run's result and
the recorded build commit before installing a candidate. An artifact is
available only after the workflow's build and sandbox checks succeed.

The package grants Wayland and render-device access. Export rejects
unverified document-portal/FUSE aliases; do not add broad filesystem or
network permissions to bypass a refusal. A buildable package is not proof
that every portal filesystem operation is supported.

## Project documentation

- [Current implementation and remaining work](docs/IMPLEMENTATION_STATUS.md)
- [Development setup and historical evidence](docs/DEVELOPMENT.md)
- [Specification index](docs/INDEX.md), [product scope](docs/PRODUCT_SPEC.md)
  and [requirements](docs/REQUIREMENTS.md)
- [Architecture](docs/ARCHITECTURE.md), [storage](docs/STORAGE_SPEC.md)
  and [editor contract](docs/EDITOR_SPEC.md)
- [Contributor rules](CONTRIBUTING.md) and [agent instructions](AGENTS.md)

The roadmap distinguishes the foundation preview, usable MVP and later
features. Attachments, tables, tags, external-file monitoring and GNOME search
provider integration are later work. Implementation, passing automated
checks, native verification, merge approval and release are separate states.

Licensed under [GPL-3.0-or-later](LICENSE).
