# Development — CORE-001

Status: bootstrap candidate, not a release. The first draft requires a generated and committed Cargo.lock before locked verification. No build, test, SDK or dependency audit result is claimed until recorded against the exact commit.

## Platform and setup

The approved reference is Arch Linux Rolling x86_64, GNOME/Wayland, ext4, Rust 1.100.1, edition 2024, resolver 3, GTK 4.22 and libadwaita 1.9 minimum, GNOME Runtime/SDK 50. The reported reference host has GNOME 51.2, GTK 4.24.2, libadwaita 1.10.0, GLib 2.90.2, SQLite 3.54.1 and rustup 1.100.1. Flatpak/builder were not installed when reported. See [technical baseline](TECHNICAL_BASELINE.md) for full machine details. These are reported observations, not measured evidence in this session.

On an already updated Arch system, inspect packages first. With Human authorization for installation, use a full upgrade transaction if required (never partial upgrades):
```sh
sudo pacman -Syu --needed base-devel pkgconf gtk4 libadwaita
rustup toolchain install 1.100.1 --profile minimal --component rustfmt --component clippy --target x86_64-unknown-linux-gnu
rustup toolchain install 1.92.0 --profile minimal --target x86_64-unknown-linux-gnu
rustc --version
cargo --version
pkg-config --modversion gtk4 libadwaita-1 glib-2.0
```

Use the existing rustup installation; do not install competing system Rust or downgrade host packages. The pinned development toolchain is released (https://blog.rust-lang.org/2026/11/27/Rust-1.100.1/). The manifest rust-version is a candidate compatibility target, not a verified support promise. Workspace version 0.1.0 is development metadata, not a released product; publishing crates is disabled.

## Workspace and checks

Two members only: notes-core (headless library with no business API yet), notes-gtk (rs-notes executable and a minimal native window). GTK depends on core, never reverse. No storage, runtime, editor or product functionality. The binary can be launched for a smoke test once compiled; it does not access note files. The GTK unit test checks TD-001 identity against GApplication validation without a window. There is no fabricated core behavior or empty integration test file; the headless build and graph check provide real bootstrap evidence.

Generate the initial lockfile using Cargo only:
```sh
cargo +1.100.1 generate-lockfile
```
Review and commit Cargo.lock. Subsequent normal builds must not regenerate it.
```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build -p notes-core --locked
cargo test -p notes-core --locked
cargo test --workspace --locked
cargo build --workspace --locked
cargo +1.100.1 check --workspace --locked
cargo +1.92.0 check --workspace --locked
cargo +1.92.0 test -p notes-core --locked
cargo metadata --locked --format-version 1
cargo tree --workspace --locked -e features
cargo tree -p notes-core --locked
```

The headless test must also be run on a machine without GTK development packages and without DISPLAY or WAYLAND_DISPLAY. A host-native smoke test is `cargo run --bin rs-notes --locked` on GNOME/Wayland; observe a native empty window titled RS Notes, close it and record exit status. This is not product UI or IME/portal verification.

## Dependency review

Direct external candidates: gtk4 = 0.11.5 (MIT, v4_22), libadwaita = 0.9.2 (MIT binding/sys family, v1_9). The published libadwaita dependency range is gtk4 ^0.11 and glib/gio ^0.22. Both are maintained binding families with matching versions and floor features. See https://docs.rs/crate/gtk4/0.11.5 and https://docs.rs/crate/libadwaita/0.9.2/features. No features above the approved floor or unrelated crates are requested. No direct core dependency. Exact transitive versions, rust-version declarations, active features, licensing, yanked/maintenance/advisory state and actual system requirements remain subject to locked metadata and audit. Do not claim no vulnerabilities from direct metadata alone. System library licenses and distribution notices are separate packaging obligations.

Review lockfile diffs, registry provenance, features, MSRV, license expressions and RustSec advisories before accepting updates. No Git dependencies, arbitrary overrides, insecure downgrades or audit exemptions without review. CI installs cargo-deny 0.22.2 with its published lockfile; audit policy is inline in ci.yml and denies unknown sources/licenses and yanked/unmaintained dependencies as configured. New licenses/advisory dispositions require Human review. The advisory database is intentionally updated rather than frozen; record the audit date and actual results. No additional tracked audit configuration.

## GNOME SDK 50 verification

Host compatibility is not minimum SDK compatibility. GNOME 50 release notes identify GTK 4.22 and libadwaita 1.9 (https://release.gnome.org/50/developers/). Actual SDK installation and compiler are unverified. Do not install Flatpak or SDKs on the Human machine without permission. On a prepared, authorized machine:
```sh
flatpak info org.gnome.Sdk//50
flatpak info --show-metadata org.gnome.Sdk//50
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion gtk4
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion libadwaita-1
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion glib-2.0
flatpak run --command=sh org.gnome.Sdk//50 -c 'command -v rustc; rustc --version; cargo --version'
```
If the compiler is missing, inspect SDK metadata for the matching Freedesktop base branch and the available Rust SDK extension. Install/enable only with approval; record its exact ref, commit and compiler version. Do not assume the host Rust toolchain is visible inside the SDK. Using a clean disposable checkout and Cargo cache directory, stage the locked registry sources with `cargo +1.100.1 fetch --locked`, make only the checkout/cache accessible in the SDK (no broad home/host grant), and run `cargo build --workspace --locked --offline` inside the SDK with its verified compiler. Record SDK/extension refs and commits, exact command/environment, target, compiler/Cargo versions, package versions and exit code. If the SDK compiler differs from the pinned toolchain, record the exact difference and test; escalate incompatibility instead of silently changing the toolchain. A pkg-config check alone is not G1 evidence. No Flatpak application manifest or portal claim in CORE-001.

## CI and governance

Core CI runs on pull_request to main and push to main, contents read-only, no user secrets, checkout pinned to verified upstream v6.0.3 commit df4cb1c069e1874edd31b4311f1884172cec0e10 with credentials not persisted. Ubuntu 26.04 is a CI floor-family environment, not the approved reference OS. Ubuntu 24.04 is the disposable headless runner; the job checks actual absence of GTK/adwaita development modules. Runner image and system package versions may receive security updates; the runner logs identify the actual environment, Rust pin and Cargo.lock fix Rust resolution. Not a bit-for-bit system image guarantee.

Proposed required checks (no settings changes):
- Formatting
- Headless core
- Workspace build, lint and tests
- Candidate MSRV
- Dependency boundaries
- Dependency security and licenses

The temporary first-draft lockfile generation step fails closed when no lockfile exists; it must be removed after the genuine generated lockfile is committed. No locked job may pass without a lockfile. Independent Session 04 review at exact PR head and Human authorization are required. Connected login lehs-dev; main reported protected=false and no required check contexts, rulesets returned empty at base assessment. Distinct eligible GitHub reviewer identity is not established; separate AI sessions sharing a login are not separate GitHub approvers. Human must approve the feasible enforcement disposition; no repository settings changes or self-merge.

## Verification status and limitations

Assessment base 3581ef565d14af3ee40c87885ddc92f3866934d7 (PRs #1–3 merged). Session sandbox is Debian 13, with git/pkg-config but no rustup, rustc, Cargo, GTK/GLib/adwaita pkg-config modules, Flatpak or GitHub DNS connectivity. No local checkout/build/test was possible. CI is intended for automated checks; native host, GNOME SDK, and post-merge checks remain Not run. Record CI links and exact head SHA in PR, including failures, warnings, skips and blocked work. Do not mark G1 complete or unlock CORE-002 until independent review, approved dispositions and actual integrated verification.
