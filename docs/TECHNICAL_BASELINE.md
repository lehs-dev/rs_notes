# Technical baseline — CORE-000

Status: TD-001–012 approved by Human Orchestrator on 2026-12-05, with TD-002 explicitly changed from Ubuntu to Arch Linux. CF-001–007 approved in the same review. This amendment is documentation only; it becomes the shared implementation baseline after authorized merge. Original specification baseline: [PR #1](https://github.com/lehs-dev/rs_notes/pull/1), commit `ff73cd9d24722dc1ca3034030ee6c62cb4f9edd4`. No new or superseded ADR; preserve ADR-001–012. Candidate dependencies and compatibility targets are not verified implementations.

## 1. Approved decisions and evidence gates

| ID | Approved decision | Pending verification |
|---|---|---|
| TD-001 | Application ID io.github.lehs_dev.rs_notes; display RS Notes; executable rs-notes. | Consistent GApplication, desktop file, AppStream, icon, Flatpak manifest/metadata; namespace/validation. No Flathub publication claim. |
| TD-002 | Arch Linux Rolling, x86_64, GNOME/Wayland reference host (not Ubuntu). | Record actual environment for each test. |
| TD-003 | Rust edition 2024, development toolchain 1.100.1, resolver 3, x86_64-unknown-linux-gnu; candidate MSRV 1.92.0. | Pin toolchain and lockfile, check actual dependency graph and builds on both toolchains; candidate MSRV is NOT a supported-version claim until verified. |
| TD-004 | Compatibility floor GTK 4.22, libadwaita 1.9, GNOME Flatpak Runtime/SDK 50. Do not use newer APIs without approval. | Binding features, transitive GLib/system dependencies, actual SDK compiler/Rust extension and floor build. Host build alone insufficient. |
| TD-005 | Select dependencies per task; compatibility, license, security, features and Cargo.lock review. | Exact versions and transitive graph, advisory/license checks; no mandatory crate just because listed as candidate. |
| TD-006 | ext4 reference filesystem; atomic storage primitives; rustix candidate. | Actual lock/no-replace/replace, file+directory sync, no-follow/path containment, recovery and cross-device behavior. Portal path may not share direct ext4 semantics. |
| TD-007 | CommonMark/GFM source preservation; comrak candidate. | Reliable UTF-8 source mapping, semantic patch/opaque preservation, bounds and E1 tests. |
| TD-008 | Native GtkTextView PoC mandatory. | E1 conditional pure contract candidate, E2 integrated native gate before final freeze and editor-dependent workers (CF-007). |
| TD-009 | Persistent Flatpak directory access and least privilege mandatory. | Install Flatpak/builder/SDK; actual restart, revocation, alias safety, file/dir sync, locks, rename, trash/restore and journal. No blanket host/home permissions. |
| TD-010 | Persistent draft recovery in Core Foundation. | CF-002/004 private schema, identity, atomic persistence, scheduling, UI and process-crash verification; no automatic note overwrite. |
| TD-011 | Actual Human Orchestrator development machine; deterministic synthetic benchmark dataset. | Record exact environment, seed, storage, power/thermal profile, scaling, workload, build and cache condition; run TESTING §5 protocol. |
| TD-012 | Required CI checks and independent review policy, consistent with actual GitHub identity and permissions. | Implement real workflow; verify checks and reviewer identity/enforcement; settings changes require separate authorization. |

## 2. Host report vs compatibility floor

The Human Orchestrator supplied the following host observations. They are not independently measured by Session 01, not a support matrix and not build/test evidence.

| Component | Reported host |
|---|---|
| OS/kernel | Arch Linux Rolling; Linux 7.3.6-zen1-2-zen |
| Architecture/CPU/RAM | x86_64; Intel Core i5-13420H; nominal 16 GB |
| Desktop/display | GNOME 51.2 / Wayland |
| GTK/libadwaita | 4.24.2 / 1.10.0 |
| GLib/SQLite | 2.90.2 / 3.54.1 |
| Rust/Cargo | 1.100.1 / 1.100.1; rustup; x86_64-unknown-linux-gnu |
| Filesystem | ext4 root and home |
| Portals | XDG Desktop Portal 1.22.1; GNOME Portal 51.0 |
| Flatpak / builder | Not installed |

No host downgrade required. Compatibility floor is a separate build/API gate. Use the approved toolchain pin and resolver; verify candidate MSRV with the locked actual dependency graph, do not force insecure downgrades to meet an unverified target. Confirm actual GNOME 50 SDK package versions and compiler; never assume the host Rust compiler is available inside the SDK.

Metadata: io.github.lehs_dev.rs_notes.desktop, io.github.lehs_dev.rs_notes.metainfo.xml, icon io.github.lehs_dev.rs_notes, executable rs-notes. Candidate packages and flags are reviewed per task, not installed by this amendment.

Example planned checks (not executed):
```sh
rustc --version
cargo --version
pkg-config --modversion gtk4
pkg-config --modversion libadwaita-1
pkg-config --modversion glib-2.0
cargo +1.100.1 check --workspace --locked
cargo +1.92.0 check --workspace --locked
cargo +1.92.0 test -p notes-core --locked
cargo tree -e features
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion gtk4
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion libadwaita-1
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion glib-2.0
```
Also verify real Flatpak build/install and persistent chooser grant, directory traversal and durable storage operations on that granted path. If access/atomicity cannot be proven, fail closed and escalate; no silent broader permission workaround. See [storage](STORAGE_SPEC.md), [editor](EDITOR_SPEC.md), [testing](TESTING.md).

## 3. CI and reviewer identity

Observed at CORE-000 review: connected login and PR #1 author both lehs-dev; main branch protected flag false; no workflow in specification baseline. Detailed branch-protection read returned 403 and branch rules endpoint was unavailable through connector; no conclusion about all enforcement settings. Separate AI roles sharing the same login do not constitute distinct GitHub approving identities. Independent analysis/review evidence and explicit Human merge authorization are required regardless. Do not configure a required approving review that deadlocks a single-account workflow; confirm eligible distinct reviewer and actual policy before enabling enforcement. Set required status checks only after real jobs exist; no settings changes in CORE-000. See [testing](TESTING.md) and [contributing](../CONTRIBUTING.md).

## 4. Readiness

CORE-001 may be prepared technically, but must satisfy actual Planner dependency graph, approved task package and merged CORE-000 gate if required; no bypass authorization. CORE-002 blocked until amended contracts merged, CORE-001/dependencies ready and exact new base assigned. Flatpak absent blocks SDK/portal verification, not all host bootstrap. Candidate MSRV, exact dependency versions, storage/IME/editor/portal PoC, CI enforcement and benchmark remain unverified. No code, build, tests, PoC, benchmark or CI run performed by this documentation task.

References for future implementers: [Rust release history](https://releases.rs/), [Cargo resolver](https://doc.rust-lang.org/cargo/reference/resolver.html), [Flatpak documentation](https://docs.flatpak.org/), [GTK API](https://docs.gtk.org/gtk4/), [libadwaita API](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/), [CommonMark](https://spec.commonmark.org/), [GFM](https://github.github.com/gfm/). These references do not constitute compatibility evidence.
