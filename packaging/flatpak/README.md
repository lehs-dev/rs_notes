# CORE-013 — local Flatpak proof of concept

This is a development package, not a Flathub submission or a release. Human
Orchestrator approved starting CORE-013 while G6A and G6B/E2 remain open.
That exception authorizes work, not a gate pass, contract change, or merge.

## Build from an exact candidate

Use a clean disposable checkout, an installed Flatpak/flatpak-builder, and
the repository's pinned host Rust toolchain. Install host `elfutils` (provides
`eu-strip` and `eu-elfcompress`) for flatpak-builder's debug symbol processing. Install GNOME Platform/SDK 50
and the matching Freedesktop Rust extension (25.08). If unavailable, report
the failure instead of changing the approved floor. Example with an already
configured trusted Flathub remote:

```sh
flatpak install --user flathub org.gnome.Platform//50 org.gnome.Sdk//50 org.freedesktop.Sdk.Extension.rust-stable//25.08
flatpak --version
flatpak-builder --version
flatpak info --user org.gnome.Sdk//50
flatpak info --user org.freedesktop.Sdk.Extension.rust-stable//25.08
git rev-parse HEAD
git status --short
# Supply a NEW path outside the checkout, with an existing parent.
bash packaging/flatpak/build.sh /var/tmp/rs-notes-core-013-build
```

The script archives only the committed tree, vendors the locked graph using
Cargo, and builds offline inside the SDK. It does not install the application,
grant host access, modify the checkout, or remove an existing output directory.
Record the SDK/compiler versions emitted by the build, the exit code, and
the candidate SHA. The SDK Rust extension compiler may differ from the host
pin; verify actual versions and compatibility, do not claim exact compiler
equivalence. Source preparation requires registry access or cached crates.
The manifest expects the staged source directory created by this script.
For this small PoC, `separate-locales: false` keeps the Vietnamese MO in the
main bundle; a separate Locale extension is not required for the app catalog.

## Automated packaging CI

The separate Flatpak verification workflow builds the actual approved SDK,
validates desktop/AppStream/gettext metadata, installs the generated bundle in
a disposable runner, checks the installed files inside the sandbox, and
checks exported static permissions. It does not change the six existing core
CI jobs or repository branch protection. Runner failures are reported as
failures, not bypassed by weakening sandbox settings. The PR workflow tests
the GitHub checkout SHA (normally the PR test merge commit); record that SHA
and the head/base SHAs. A headless sandbox file check does not launch GTK or
prove actual portal/IME/durability behavior; G6C still needs reference-host
evidence. No package publication is configured.

Optional host metadata checks (install validators via the host package manager
if missing; never treat a missing tool as a pass):

```sh
desktop-file-validate data/io.github.lehs_dev.rs_notes.desktop
appstreamcli validate --no-net data/io.github.lehs_dev.rs_notes.metainfo.xml
msgfmt --check -o /dev/null po/vi.po
```

## Reference GNOME/Wayland verification (G6C)

Use a dedicated disposable Linux test account with its own GNOME session and
no real notes. Install the bundle under that account only; do not replace an
existing application installation or reuse real application state. Use an
empty synthetic ext4 directory and a second unrelated synthetic directory.
Do not add filesystem/network overrides, force a native host chooser, reset
global portal permissions, or copy private paths or note contents to GitHub.

```sh
id=io.github.lehs_dev.rs_notes
flatpak install --user /var/tmp/rs-notes-core-013-build/$id.flatpak
flatpak info --user --show-permissions "$id"
flatpak override --user --show "$id"
flatpak run "$id"
```

Record raw sanitized evidence and PASS/FAIL/NOT RUN per row, on the exact
built candidate. The manifest grants Wayland and render devices only;
portal calls use the standard sandbox-mediated D-Bus access. The existing
GTK FileDialog and core OpenLibrary/settings implementation are reused.
A returned document-portal path is not proof of persistent grant or durable
filesystem semantics.

| Check | Expected evidence |
| --- | --- |
| SDK build / install / launch | Actual GNOME 50 SDK, rustc/cargo/GTK/adwaita versions, bundle installs and launches in actual Wayland session |
| Permission boundary | Effective permissions/overrides; no host/home/network blanket access; unrelated synthetic directory inaccessible from sandbox before selection |
| Chooser / create | User explicitly selects empty ext4 synthetic directory, app creates library via core, host observes expected manifests and Markdown |
| Restart | Quit normally and reopen app; persisted location resolves to same library; edit/save/reopen with exact bytes and stable note identity |
| Denial | Cancel another chooser, or revoke ONLY the synthetic document grant using document portal tooling; app must not overwrite or silently switch the existing library; report actionable failure, preserve draft/bytes |
| Atomic storage | On granted path verify real core lock contention, no-replace rename, file AND directory sync, trash/restore/journal and restart behavior; if portal filesystem rejects primitives, fail closed, report and stop |
| Alias safety | With synthetic managed/private roots and external destinations, prove protected-root export denial, uncertain portal aliases rejected; no direct GTK write |
| Locale | English fallback and Vietnamese translated labels in separate launches (configure the OS/runtime language if needed); compare actual UI, not just MO file existence |
| Desktop integration | Desktop entry, icon, AppStream metadata and application ID consistent; launch from GNOME app grid |
| Cleanup | Quit; uninstall only the test installation and revoke only synthetic document grant if necessary; retain synthetic evidence; no deletion of real state |

Use `flatpak documents` and `flatpak document-info` to inspect grants;
revocation commands vary with installed Flatpak version. Inspect `flatpak
document-unexport --help` and revoke only the identified synthetic grant
under the disposable account. Do not infer revocation from chooser cancel.
For locking/rename/sync/journal, execute suitable actual core fixtures inside
the SDK or an explicitly reviewed disposable PoC against the granted path;
host-only ext4 tests do not substitute. No broad permissions workaround.
Any unsupported operation or unsafe alias is a G6C blocker, not justification
to change storage contracts.

## Current status

Packaging implementation is a candidate. Native G6A/E2 failures and missing
evidence remain open. SDK build, actual installation, portal persistence,
revocation, storage/alias semantics and locale UI must be verified on the
reference host. No claim of G6C completion or readiness to merge.
