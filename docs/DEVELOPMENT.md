# Development

The workspace contains a working Foundation candidate and ongoing application
completion work, not only the original bootstrap window. Read
[IMPLEMENTATION_STATUS](IMPLEMENTATION_STATUS.md) for the exact upstream
baseline, source capabilities and native verification still outstanding.
Commands below are reproducible instructions, not claims that they have run
on your machine. Historical bootstrap evidence is preserved at the end.

## Platform and setup

The repository pins Rust **1.100.1**, edition **2024** and resolver **3**.
Its native library floor is **GTK 4.22** and **libadwaita 1.9**. The approved
reference platform is Arch Linux x86_64 with GNOME/Wayland and an ext4 library.
The Flatpak target is GNOME Platform/SDK **50**. The workspace declares
Rust **1.92.0** as the candidate MSRV; verify that compiler against the current
locked graph before making a support claim.

On a prepared Arch development machine, install the native build prerequisites
through your normal package-management process:

```sh
sudo pacman -Syu --needed base-devel pkgconf gtk4 libadwaita
rustup toolchain install 1.100.1 --profile minimal --component rustfmt --component clippy --target x86_64-unknown-linux-gnu
rustc --version
cargo --version
pkg-config --modversion gtk4 libadwaita-1
```

Use the existing Rust installation and the checked-in `Cargo.lock`. Normal
builds use `--locked`; do not regenerate the lockfile to get past a dependency
or toolchain failure. Do not lower GTK feature requirements to fit an older
system. The [technical baseline](TECHNICAL_BASELINE.md) records the agreed
platform and the [Flatpak guide](../packaging/flatpak/README.md) documents the
SDK build alternative.

## Workspace checks

Two members are present:

| Crate | Responsibilities |
| --- | --- |
| `notes-core` | Domain/API, Markdown and pure editor, guarded storage/recovery, derived search, lifecycle services and worker runtime; no GTK dependency |
| `notes-gtk` | `rs-notes` executable, native editor and presentation, nonblocking bridge, draft coordination and application actions |

Headless work does not require GTK development libraries or a display:

```sh
cargo build -p notes-core --locked
cargo test -p notes-core --locked
```

With the native development libraries installed:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
cargo build -p notes-gtk --bin rs-notes --release --locked
```

For an MSRV or dependency-boundary change, also verify the applicable current
CI gates rather than inferring compatibility from the host compiler:

```sh
cargo +1.92.0 check --workspace --locked
cargo +1.92.0 test -p notes-core --locked
cargo tree -p notes-core --locked
cargo metadata --locked --format-version 1
```

The workflow definitions are the executable check configuration. Do not
weaken an audit, remove a failed assertion or classify an ignored native test
as a pass. A child-process probe may be directly ignored yet executed by its
parent test; report that distinction. Inspect test and build outcomes for the
exact candidate, including warnings and skipped jobs.

## Isolated manual run

Quit any existing RS Notes instance first. GApplication uses a single
application identity, so another launch in the same desktop session may
activate the running process instead of using the supplied environment.
For a preview, use synthetic notes and isolated XDG directories:

```sh
RS_NOTES_TEST_ROOT="$(mktemp -d /var/tmp/rs-notes-preview.XXXXXX)"
mkdir -p "$RS_NOTES_TEST_ROOT/config" "$RS_NOTES_TEST_ROOT/data" "$RS_NOTES_TEST_ROOT/state" "$RS_NOTES_TEST_ROOT/cache"
XDG_CONFIG_HOME="$RS_NOTES_TEST_ROOT/config" \
XDG_DATA_HOME="$RS_NOTES_TEST_ROOT/data" \
XDG_STATE_HOME="$RS_NOTES_TEST_ROOT/state" \
XDG_CACHE_HOME="$RS_NOTES_TEST_ROOT/cache" \
cargo run -p notes-gtk --bin rs-notes --locked
```

Retain that synthetic directory for restart checks. Use the same environment
on each subsequent launch; choosing a fresh XDG root tests a new application
state. For reference-host storage evidence, verify the actual filesystem and
use the approved ext4 fixture location. An ordinary temporary-directory run
does not prove filesystem durability or portal semantics.

The first launch opens or initializes only the exact private XDG default
library; it does not adopt arbitrary Markdown directories. Use **Create
library** for another existing empty directory and **Open library** for a
recognized RS Notes library. Type only synthetic data. Check the saved note
and recovery status independently, quit normally, relaunch, and compare the
persisted body and identity. Cancelled or denied selection must retain the
current library and draft. A failed read must never become an editable empty
note. The default library location is described in
[STORAGE_SPEC](STORAGE_SPEC.md#1-filesystem-layout-and-xdg).

## Native editor verification

For supplementary automated coverage, install Weston with its headless
backend and Pixman renderer, and a D-Bus session launcher (`dbus-run-session`),
in addition to the native development dependencies. Run from the repository
root:

```sh
bash scripts/test-native.sh
```

The script runs four explicitly ignored fixtures. Each gets its own process,
private temporary XDG and filesystem-test directories, D-Bus session and
headless Weston compositor. GTK must initialize on one thread in each process,
so combining the fixtures in one test-harness invocation is not equivalent.

| Case | Test | Coverage |
| --- | --- | --- |
| `editor` | `editor::tests::native_buffer_projection_tags_selection_history_and_clipboard` | Native buffer projection, tags, Unicode selection/caret, history, anchors and clipboard providers |
| `rich-input` | `window::tests::native_rich_typing_keeps_committed_text` | Actual `GtkTextView` insertion and deletion actions, ordinary spaces after Markdown punctuation, Vietnamese text and emoji, rapid consecutive actions, Enter/repeated Enter, undo/redo, autosave and reopened canonical note bytes |
| `lifecycle` | `window::tests::native_shell_edit_search_move_trash_restore` | Application shell and real core worker: first launch, editing/autosave, history, Rich/Source switching, adaptive navigation, pin/move, search, trash and restore |
| `visual` | `window::tests::native_visual_layout_evidence` | Populated light/dark layouts, optional library sidebar, compact editor/list and Source mode; real GTK render captures and toolbar-fit assertions |

The Rich input fixture sends GTK action signals directly, including consecutive
actions before an idle projection refresh. This exercises the native iterator
and user-action path that a hand-built buffer edit can miss. It does not
simulate an input method's preedit or prove Vietnamese IME acceptance. Core
regressions separately check literal boundary whitespace, removing inline
marks, exact undo/redo bytes, empty-paragraph caret positions and conservative
Source fallback.

The script cleans each synthetic data fixture and prints its compositor log
on failure. It still attempts later cases after a failure and propagates the
failure status. The screenshot output is retained separately.

### Actual GTK screenshots

Without `RS_NOTES_SCREENSHOT_DIR`, the script creates an output directory and
prints its absolute path. To choose a location, supply an empty absolute
directory; the script rejects a nonempty output directory:

```sh
export RS_NOTES_SCREENSHOT_DIR="$(mktemp -d /var/tmp/rs-notes-ui.XXXXXX)"
bash scripts/test-native.sh
```

The captures use the application's actual GTK render tree and synthetic notes.
Expected files after all capture paths complete are:

| File | View |
| --- | --- |
| `01-wide-light.png` | Default list/editor layout in light appearance |
| `02-library-light.png` | Library sidebar opened beside the list and editor |
| `03-wide-dark.png` | Default list/editor layout in dark appearance |
| `04-compact-editor-dark.png` | Compact editor with its navigation controls |
| `05-compact-list-dark.png` | Compact note list after Back |
| `06-source-dark.png` | Markdown Source mode in the wide layout |
| `07-rich-typing.png` | Committed Rich input after rapid typing and repeated Enter |
| `08-format-menu-dark.png` | Actual native formatting popover at compact width |
| `09-note-menu-dark.png` | Actual native note-actions popover at compact width |
| `commit.txt` | Checkout revision recorded by the script |

The visual fixture also checks visible group headers, an actual 620px compact
window, menu scrolling and action reachability, and Find dismissal without
changing Markdown. Popover images snapshot their own native surfaces.

When headless Weston supplies no input seat, the fixture temporarily disables
popover autohide to map the actual menu surface, then restores it after closing.
The log identifies this setup: geometry and scrolling are exercised, while
outside-click dismissal and input grabbing require the reference host. The
Rich selection-replacement fixture likewise logs whether it used the real
IMContext commit path or explicit native split user-action groups.

The **Workspace build, lint and tests** CI job invokes the script and retains
available captures as `rs-notes-ui-<head-sha>` for 14 days, including after a
failure. Check all four fixture outcomes and the expected images; a partial
artifact is not a passing run. For pull-request runs, compare `commit.txt` with
the tested temporary merge commit as well as the PR head in the artifact name.
For local dirty worktrees, record the diff separately because `commit.txt`
identifies HEAD, not uncommitted changes.

Record fresh CI execution, PNG generation and visual-review results in the
candidate PR, with exact revision and artifact links. Inspect actual images
for typography, spacing, clipping, focus visibility and translated labels
before accepting the presentation. The fixture's layout assertions alone do
not establish that the design is good.

### Reference-host acceptance

Report observed results for the exact candidate; adding a fixture or leaving
it ignored in an ordinary test run does not establish a pass. Headless Weston
provides supplementary native-widget coverage. The approved GNOME/Wayland
session, reference ext4 durability and actual portal behavior require their
own evidence.

Run the explicit display fixture in a real GNOME/Wayland session, against the
same candidate as the built application:

```sh
cargo test -p notes-gtk --release --locked --bin rs-notes editor::tests::native_buffer_projection_tags_selection_history_and_clipboard -- --exact --ignored --nocapture --test-threads=1
```

The fixture exercises native buffers, tags, selection, history, anchors and
clipboard providers. It does not substitute for actual Vietnamese input-method
preedit/cancel/commit, clipboard exchange with another GNOME application,
keyboard/screen-reader access or full GUI workflows. Keep those separate
rows in the evidence report. See [EDITOR_SPEC](EDITOR_SPEC.md#8-native-editor-proof-of-concept-gate),
[TESTING](TESTING.md) and the
[outstanding findings](IMPLEMENTATION_STATUS.md#verification-still-required).

## Translations and packaging

English message IDs provide the fallback. Vietnamese strings live in
`po/vi.po`; keep user-facing literals and catalog entries synchronized.
The executable bundles the singular catalog so Cargo builds can translate
without a system-wide MO installation. Flatpak also installs the gettext MO
compiled from the same PO. Startup reads the persisted locale through the
core worker before constructing translated widgets, without changing process
environment variables after threads have started. **Preferences** language
changes take full effect on restart; dates use the desktop's local time.
Validate catalog syntax with GNU gettext when available:

```sh
msgfmt --check -o /dev/null po/vi.po
```

The actual application must also be exercised with English and Vietnamese
labels, long translated strings and increased font scaling. The existence of
an MO file or a complete catalog is not UI verification. Do not change note
content to translate interface text.

Follow [packaging/flatpak/README.md](../packaging/flatpak/README.md) for the
locked, offline SDK build and disposable installation. The build script
archives the committed tree, so uncommitted source changes are not packaged.
Portal selection, persistence, revocation and storage primitives must be
verified inside the actual sandbox; host ext4 tests are separate evidence.

After a successful **Flatpak verification** workflow, download the
`rs-notes-flatpak-<head-sha>` artifact from that run. It contains
`io.github.lehs_dev.rs_notes.flatpak` and `commit.txt`, with a 14-day retention
period. Record both the PR head and `commit.txt`: a pull-request workflow
normally builds GitHub's temporary merge commit, which can differ from the
branch head used in the artifact name. Check the run's build, translation and
exported-permission results, then use the documented disposable installation
procedure. The uploaded bundle is a development candidate; it does not close
the manual native or portal acceptance gates.

## Audit-tool security maintenance

The current CI keeps cargo-deny **0.22.3** source pinned and verifies its
original published archive and lock before applying a narrowly checked
dependency repair in runner temporary storage. The published lock contains
`serde_json 1.0.154`, affected by
[RUSTSEC-2026-0649](https://rustsec.org/advisories/RUSTSEC-2026-0649.html) and
[RUSTSEC-2026-0650](https://rustsec.org/advisories/RUSTSEC-2026-0650.html).
Both are fixed in **1.0.157**. At the December 8, 2026 maintenance review,
0.22.3 remained the latest published cargo-deny release. In
[Core CI #114](https://github.com/lehs-dev/rs_notes/actions/runs/47905770469),
at PR head `542c01d3cb3835bd2e42e87de709137dfe953454`, its original graph
failed the tool audit while the application audit passed.

CI verifies the actual fixed serde_json archive against its registry checksum,
manifest, existing MIT OR Apache-2.0 license and Rust 1.71 requirement. It then
runs `cargo update --package serde_json --precise 1.0.157` only against the
extracted tool. Full parsed-lock comparison permits exactly that package's
version and checksum to change, preserving all other 187 packages, dependency
edges, source identities and metadata. The complete derived lock is pinned
to SHA-256 `06d34a4e1bbe75cf8f78f8bbc7956806b45eb267783a4ef32e370a5e69ea0cc2`.
The fixed serde_json archive SHA-256 is
`debc07d7854b58dfc9e9b75c1ed833dbc8fa7e5a1458fc0c7e33d217567eb9cc`.

The tool is installed from that same extracted source with `--locked --path`
into a fresh temporary installation root. Its installed binary and retained
lock are checked before separate tool/application audits run. The audited
tool graph is the explicitly derived graph, not a claim that the vulnerable
published lock passed. The application manifests and lock are unchanged.
No advisory ignore, license exception, source allowance or successful-outcome
requirement is added or relaxed; the historical exact webpki-roots exception
and its provenance/dev-only checks remain in place. Final results belong in
the candidate's CI and PR evidence.

This maintenance implements the current app-completion request. It does not
rewrite historical PD approvals or represent a new Human-approved policy
exception. The original archive/lock hashes and historical records below
remain evidence of the unmodified upstream package.

## Historical CORE-001 record

The sections below preserve the original bootstrap dependency decisions and
historical observations. References to an empty window, zero core tests,
missing application features, a pending R2 result or unavailable tools
refer to those earlier revisions. They do not describe the current source or
replace current-candidate verification. Approved dependency/audit policies
remain binding; inspect the current workflows for their implementation.

### Dependency review

Direct external candidates: gtk4 = 0.11.5 (MIT, v4_22), libadwaita = 0.9.2 (MIT binding/sys family, v1_9). The published libadwaita dependency range is gtk4 ^0.11 and glib/gio ^0.22. Both are maintained binding families with matching versions and floor features. See https://docs.rs/crate/gtk4/0.11.5 and https://docs.rs/crate/libadwaita/0.9.2/features. No features above the approved floor or unrelated crates are requested. No direct core dependency. Exact transitive versions, rust-version declarations, active features, licensing, yanked/maintenance/advisory state and actual system requirements remain subject to locked metadata and audit. Do not claim no vulnerabilities from direct metadata alone. System library licenses and distribution notices are separate packaging obligations.

Review lockfile diffs, registry provenance, features, MSRV, license expressions and RustSec advisories before accepting updates. No Git dependencies, arbitrary overrides, insecure downgrades or audit exemptions without review. CI audit policy is inline in ci.yml and denies unknown sources/licenses and yanked/unmaintained dependencies as configured. New licenses/advisory dispositions require Human review. The advisory database is intentionally updated rather than frozen; record the audit date and actual results. No additional tracked audit configuration.

#### Human-approved CORE-001-R1 decisions (2026-12-05)

PD-001: allow only `target-lexicon@0.13.5` with `Apache-2.0 WITH LLVM-exception` via the crate-specific license exception. The [published manifest](https://docs.rs/crate/target-lexicon/0.13.5/source/Cargo.toml) and [license text](https://docs.rs/crate/target-lexicon/0.13.5/source/LICENSE) agree; the [LLVM policy](https://llvm.org/docs/DeveloperPolicy.html) discusses GPL compatibility. This build dependency enters via cfg-expr/system-deps. No global license allowance, license change, application dependency change or exemption from build/dev/source/advisory checks. Human Orchestrator approved PD-001–008 in the CORE-001-R1 task assignment; see [previous handoff](https://github.com/lehs-dev/rs_notes/pull/4#issuecomment-7425086510) for the original proposed disposition.

PD-002: conditional pin to cargo-deny 0.22.3, installed using `cargo +1.100.1 install --locked --version 0.22.3 cargo-deny`. The old 0.22.2 tool installation warned about yanked sha2 0.11.2 in the tool lock, not in the RS Notes graph. [Release 0.22.3](https://github.com/EmbarkStudios/cargo-deny/releases/tag/0.22.3) fixes yank-status parsing and updates tame-index; [upstream manifest](https://github.com/EmbarkStudios/cargo-deny/blob/0.22.3/Cargo.toml) declares Rust 1.95.0 and MIT OR Apache-2.0; [tag lockfile](https://github.com/EmbarkStudios/cargo-deny/blob/0.22.3/Cargo.lock) selects sha2 0.11.3. The [registry index entry](https://github.com/rust-lang/crates.io-index/blob/master/ca/rg/cargo-deny) was inspected: version 0.22.3, published 2026-12-03, not yanked, archive SHA-256 `39c10a2c29076ff15e0d74433ec96de99e81b24b8d96d1d45dd9cea2b6cfd506`. This is independent tooling, not an application MSRV change. The actual published archive could not be fetched in the chat sandbox; CI verifies the registry record and archive checksum before installation, examines the published manifest and locked graph, fetches locked dependencies, logs package versions/licenses/MSRVs/sources and fails on yank warnings. The pinned tool audits its published graph and the application graph separately under the isolated policies specified below. Actual installation and both audit results must be confirmed in final-head CI; no tag-only success claim. Application Cargo.lock is unchanged.


#### Human-approved CORE-001-R2 decisions (2026-12-05)

PD-009: conditional exception for crates.io `webpki-roots@1.0.12` with `CDLA-Permissive-2.0`, only for the cargo-deny 0.22.3 tool graph. [Release](https://github.com/rustls/webpki-roots/releases/tag/v/1.0.12), reviewed release commit `b5d2438fce188490ae60193c187a3b0b02f61d54`, [manifest](https://github.com/rustls/webpki-roots/blob/b5d2438fce188490ae60193c187a3b0b02f61d54/webpki-roots/Cargo.toml), [LICENSE](https://github.com/rustls/webpki-roots/blob/b5d2438fce188490ae60193c187a3b0b02f61d54/webpki-roots/LICENSE), [README](https://github.com/rustls/webpki-roots/blob/b5d2438fce188490ae60193c187a3b0b02f61d54/webpki-roots/README.md) and [registry index](https://github.com/rust-lang/crates.io-index/blob/master/we/bp/webpki-roots) reviewed. Registry entry 1.0.12 is not yanked at review, expected archive SHA-256 `7265c9301c16a8711c992c2d8da90ee77ef54b1ed51482d6dfeb00dc756b1297` matches upstream cargo-deny lock and approved checksum. Upstream `webpki-roots/LICENSE` is a Git symlink (mode 120000, blob `507392e11acc0c90be7c253d42e4cf92d2a929b7`) to `../LICENSE-CCADB`. Cargo publishes the dereferenced file. The [actual upstream license target](https://github.com/rustls/webpki-roots/blob/b5d2438fce188490ae60193c187a3b0b02f61d54/LICENSE-CCADB) is regular file blob `8e84169cf7b2fa0fa8b098acb63a758fa2dc460a`, which matched the observed published LICENSE blob in [initial R2 run 47436401594](https://github.com/lehs-dev/rs_notes/actions/runs/47436401594). That run correctly stopped on the mistaken symlink-object comparison; no exception was activated and both audits were skipped. The comparator now pins the reviewed target bytes (not the symlink bytes); no approval or policy changed. README blob `0f6b7d72a1daf5f89f5fc9a6833bc3055f8dbdd3`. The LICENSE matches the substance of [official CDLA 2.0](https://cdla.dev/permissive-2-0/); retain license text when redistributing data, [CCADB usage terms](https://www.ccadb.org/rootstores/usage) attribution for redistributed data and derived works, and no unauthorized endorsement. This is a tool dev dependency, not permission to use the license in the application or other crates/versions. No redistribution of certificate data is introduced here.

Actual archive verification is a mandatory precondition in CI: retrieve registry record and archive, cross-check actual published cargo-deny lock and approved checksum, check not yanked, inspect manifest and compare LICENSE/README bytes to reviewed upstream Git blob identities, validate VCS metadata if present, print actual published LICENSE/README SHA-256, verify all root edges reaching the crate begin with cargo-deny dev dependencies and confirm absence from both application lock and metadata. Do not create the tool exception configuration if any of these checks fails. Published archive bytes and resulting hashes must be read from actual CI logs; upstream review is not a claim of archive verification.

PD-010: generate `rs-notes-deny.toml` and `cargo-deny-deny.toml` only in runner temporary storage. Parse both TOML files and assert application policy equals the approved R1 policy and tool policy differs only by the exact PD-009 exception. Retain PD-001 exact target-lexicon exception, original global allowlist, include-dev/build, unmaintained/yank, advisory and unknown-source enforcement. Print config paths and SHA-256 hashes. Use explicit manifest/config paths and --locked with advisories, licenses and sources in distinct Tool dependency audit and Application dependency audit steps. Application audit runs even after a tool policy failure if installation and policy preparation succeeded and the job is not canceled. Each step propagates its actual exit code. Final non-canceled outcome check requires installation, preparation and both audit outcomes to be success; skipped/canceled audits are not acceptance. No continue-on-error or policy weakening. Record UTC audit date, logs and actual outcomes. A live RustSec database is intentionally not frozen.

PD-011: only ci.yml and this guide may change. Preserve PD-001–008, all application blobs, Rust toolchain, six required CI job names and five non-audit jobs. Human authorization is the CORE-001-R2 assignment approving PD-009–011; [R1 escalation](https://github.com/lehs-dev/rs_notes/pull/4#issuecomment-7425484689) records the rationale and exact earlier failure. CORE-001-A remains pending actual successful application audit; CORE-001-B original sha2 yank concern resolved at R1 (overall tool license review remained blocked); CORE-001-C pending actual conditional verification and successful tool audit on R2. Final results belong in PR evidence, not a self-referential tracked commit.

### GNOME SDK 50 verification

Host compatibility is not minimum SDK compatibility. GNOME 50 release notes identify GTK 4.22 and libadwaita 1.9 (https://release.gnome.org/50/developers/). PD-008: the previous revision has actual SDK build evidence below. The SDK compiler may differ from the development pin if the actual locked build succeeds; reverify on final head. Do not install Flatpak or SDKs on the Human machine without permission. On a prepared, authorized machine:
```sh
flatpak info org.gnome.Sdk//50
flatpak info --show-metadata org.gnome.Sdk//50
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion gtk4
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion libadwaita-1
flatpak run --command=pkg-config org.gnome.Sdk//50 --modversion glib-2.0
flatpak info org.freedesktop.Sdk.Extension.rust-stable//25.08
flatpak run --command=sh org.gnome.Sdk//50 -c 'export PATH=/usr/lib/sdk/rust-stable/bin:$PATH; command -v rustc && rustc --version && cargo --version'
```
If the compiler is missing, inspect SDK metadata for the matching Freedesktop base branch and the available Rust SDK extension. Install/enable only with approval; record its exact ref, commit and compiler version. Do not assume the host Rust toolchain is visible inside the SDK. Using a clean disposable checkout and Cargo cache directory, stage the locked registry sources with `cargo +1.100.1 fetch --locked`, make only the checkout/cache accessible in the SDK (no broad home/host grant), and run `cargo build --workspace --locked --offline` inside the SDK with its verified compiler. Record SDK/extension refs and commits, exact command/environment, target, compiler/Cargo versions, package versions and exit code. If the SDK compiler differs from the pinned toolchain, record the exact difference and test; escalate incompatibility instead of silently changing the toolchain. A pkg-config check alone is not G1 evidence. No Flatpak application manifest or portal claim in CORE-001. On the prepared SDK, use separate clean checkout and cache paths (set `SDK_CHECKOUT` and `SDK_CACHE` to absolute paths):
```sh
CARGO_HOME="$SDK_CACHE" cargo +1.100.1 fetch --locked --manifest-path "$SDK_CHECKOUT/Cargo.toml"
flatpak run --filesystem="$SDK_CHECKOUT" --filesystem="$SDK_CACHE" \
  --env=CARGO_HOME="$SDK_CACHE" --command=sh org.gnome.Sdk//50 \
  -c 'export PATH=/usr/lib/sdk/rust-stable/bin:$PATH; cd "$1" || exit 1; cargo build --workspace --locked --offline; status=$?; echo "exit=$status"; exit "$status"' sh "$SDK_CHECKOUT"
```
The shell propagates the Cargo status; printing an exit code alone is insufficient.

### CI and governance

Core CI runs on pull_request to main and push to main, contents read-only, no user secrets, checkout pinned to verified upstream v6.0.3 commit df4cb1c069e1874edd31b4311f1884172cec0e10 with credentials not persisted. Ubuntu 26.04 is a CI floor-family environment, not the approved reference OS. Ubuntu 24.04 is the disposable headless runner; the job checks actual absence of GTK/adwaita development modules. Runner image and system package versions may receive security updates; the runner logs identify the actual environment, Rust pin and Cargo.lock fix Rust resolution. Not a bit-for-bit system image guarantee.

Required checks under PD-006 manual enforcement (no settings changes):
- Formatting
- Headless core
- Workspace build, lint and tests
- Candidate MSRV
- Dependency boundaries
- Dependency security and licenses

The temporary first-draft lockfile generation step has been removed. No locked job may pass without a lockfile. Independent Session 04 review at exact PR head and Human authorization are required. Connected login lehs-dev; main reported protected=false and no required check contexts, rulesets returned empty at base assessment. Distinct eligible GitHub reviewer identity is not established; separate AI sessions sharing a login are not separate GitHub approvers. PD-006 approves independent process review plus manual Human merge control for CORE-001, not branch-protection enforcement. Session 04 supplies a written independent review tied to exact final head, not a fabricated formal GitHub approval. Human checks all CI, findings and dispositions and retains sole merge authority. Session 02 verifies actual integrated main and G1 after authorized merge. No repository settings changes, self-approval, self-merge or automatic ready-for-review transition.

### Verification status and limitations

Assessment base 3581ef565d14af3ee40c87885ddc92f3866934d7 (PRs #1–3 merged). Session sandbox is Debian 13, with git/pkg-config but no rustup, rustc, Cargo, GTK/GLib/adwaita pkg-config modules, Flatpak or GitHub DNS connectivity. No local checkout/build/test was possible. Initial PR CI run [47422984583](https://github.com/lehs-dev/rs_notes/actions/runs/47422984583), head 51a627408dafa5e4bcad514e145904658d61c8c8: formatting passed; dependency boundaries generated the lockfile (67 registry packages, 69 total packages) then deliberately failed closed, and locked checks lacking Cargo.lock could not proceed. [Lock generation job](https://github.com/lehs-dev/rs_notes/actions/runs/47422984583/job/145356089520) supplies the generated file. Historical evidence for `ae0f96052101d6f228fa46518421429bc12f0f8b`: [CI run 47423200438](https://github.com/lehs-dev/rs_notes/actions/runs/47423200438), synthetic merge `582804d3dd47ef86731240d1550994504eac9bac`, five of six jobs passed; dependency audit advisories and sources passed, licenses failed (exit 4). Ubuntu 26.04.1 with GTK 4.22.4/libadwaita 1.9.1/GLib 2.88.0; Ubuntu 24.04.5 headless. Rust 1.100.1 and candidate 1.92.0 passed applicable checks, one GTK identity test, zero core tests and Cargo unused dependency warning. The generated lockfile was compared byte-for-byte with CI output.

Historical Codex Local report (2026-12-05 04:14–04:33 +07), same head: Arch Rolling kernel 7.3.6-zen1-2-zen, GNOME/Wayland, GTK 4.24.2/libadwaita 1.10.0/GLib 2.90.2, Rust/Cargo 1.100.1 and Rust 1.92.0. Locked fmt/check/Clippy/build/tests and candidate MSRV passed, graph confirmed core has no dependencies and binding floor features. Native window appeared, title RS Notes confirmed in window manager, closed via Alt+F4 with exit 0; two nonfatal Vulkan initialization warnings (no valid GPU / VK_ERROR_INITIALIZATION_FAILED). Flatpak 1.18.6; org.gnome.Sdk//50 commit cd563444e321f8e8dd90a3b8195d6a7c8c6d92bb2868872420a1d460e4665502, Freedesktop 25.08; rust-stable extension //25.08 commit 09784a9989ae5a7fda6a2280033ca9aa32aac6907961da8b18be4590dd261507. SDK Rust/Cargo 1.98.1, GTK 4.22.5/libadwaita 1.9.4/GLib 2.88.4. Supplied terminal transcript confirms separate checkout/cache, 67 fetched crates, actual offline workspace build in 37.65s and printed exit=0; original command did not propagate the exit code from echo to the outer shell. Versions and clean trees are verifier-reported, not separately printed in that transcript. No direct access to full native logs in Session 03. See [handoff](https://github.com/lehs-dev/rs_notes/pull/4#issuecomment-7425086510).

Historical R1 evidence: [CI run 47433719646](https://github.com/lehs-dev/rs_notes/actions/runs/47433719646), head `d7d45a1aa7db303d9111a252ef7b759d55df83f8`, synthetic merge `495f300123a3391364176c5ad8c457a54e8a123c`, five non-audit jobs passed, tool audit failed (CDLA-Permissive-2.0, webpki-roots 1.0.12, exit 4), application audit not run. Actual published cargo-deny archive checksum verified; published lock SHA-256 `768dcb312952d9dbf1464fa3c48514c477d9f4d62f4145aadf5d9aef2a268ad6`, 188 packages, sha2 0.11.3 only, tame-index 0.28.1; locked install succeeded with no yank warnings. R1 logs confirmed Ubuntu 26.04.1 and Ubuntu 24.04.5, GTK 4.22.4/libadwaita 1.9.1/GLib 2.88.0, Rust 1.100.1 and candidate MSRV 1.92.0. No renewed local evidence at R1.

Current R2 verification: historical results above do not establish final-head CI or local verification. Both distinct audit steps must pass, with actual published webpki-roots verification, policy hash/comparison and exact exit codes recorded. All six CI jobs, published audit-tool graph/install/audit evidence, renewed native smoke and actual SDK locked offline build must be recorded in PR #4 at its resulting exact head. Avoid self-referential commit SHA documentation. Independent review, Human merge authorization and post-merge main CI/Planner G1 closure remain pending. No portal persistence, storage safety, E2 editor, IME or benchmark evidence in bootstrap. Record failures, warnings, skips and blocked work. Do not mark G1 complete or unlock CORE-002 until independent review, approved dispositions and actual integrated verification.
