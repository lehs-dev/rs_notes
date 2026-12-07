#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Real GTK/Wayland smoke coverage in a disposable environment. This does not
# replace reference GNOME IME, Orca, external clipboard or portal acceptance.
set -euo pipefail

if [[ ${1:-} != --session ]]; then
    if [[ -z ${RS_NOTES_SCREENSHOT_DIR:-} ]]; then
        RS_NOTES_SCREENSHOT_DIR=$(mktemp -d "${TMPDIR:-/tmp}/rs-notes-ui.XXXXXX")
    fi
    export RS_NOTES_SCREENSHOT_DIR
    test "${RS_NOTES_SCREENSHOT_DIR:0:1}" = /
    mkdir -p -- "$RS_NOTES_SCREENSHOT_DIR"
    test ! -L "$RS_NOTES_SCREENSHOT_DIR"
    shopt -s nullglob dotglob
    existing_images=("$RS_NOTES_SCREENSHOT_DIR"/*)
    shopt -u nullglob dotglob
    if (( ${#existing_images[@]} != 0 )); then
        printf 'Screenshot output must be an empty directory.\n' >&2
        exit 2
    fi
    git rev-parse HEAD > "$RS_NOTES_SCREENSHOT_DIR/commit.txt"
    cleanup_fixture() {
        if [[ -n ${fixture:-} && -f "$fixture/.rs-notes-native-fixture" ]]; then
            rm -rf -- "$fixture"
        fi
    }
    trap cleanup_fixture EXIT
    result=0
    # Every GTK test has its own process, data and compositor. Keep rendering
    # evidence even when an earlier case fails, and propagate every failure.
    for native_case in editor rich-input lifecycle visual; do
        fixture=$(mktemp -d "${TMPDIR:-/tmp}/rs-notes-native.XXXXXX")
        printf '%s\n' 'RS Notes disposable native smoke fixture' > "$fixture/.rs-notes-native-fixture"
        for directory in runtime config state data cache tmp fs; do
            install -d -m 700 "$fixture/$directory"
        done
        export RS_NOTES_NATIVE_TEST_ROOT="$fixture"
        export XDG_RUNTIME_DIR="$fixture/runtime"
        export XDG_CONFIG_HOME="$fixture/config"
        export XDG_STATE_HOME="$fixture/state"
        export XDG_DATA_HOME="$fixture/data"
        export XDG_CACHE_HOME="$fixture/cache"
        export RS_NOTES_FS_TEST_ROOT="$fixture/fs"
        if dbus-run-session -- bash "${BASH_SOURCE[0]}" --session "$fixture" "$native_case"; then
            printf 'Native %s: passed\n' "$native_case"
        else
            result=$?
            printf 'Native %s: failed (exit %s)\n' "$native_case" "$result" >&2
        fi
        cleanup_fixture
    done
    printf 'Actual GTK screenshots: %s\n' "$RS_NOTES_SCREENSHOT_DIR"
    exit "$result"
fi

fixture=${2:?missing fixture directory}
native_case=${3:?missing native case}
test "${RS_NOTES_NATIVE_TEST_ROOT:-}" = "$fixture"
test -f "$fixture/.rs-notes-native-fixture"
export TMPDIR="$fixture/tmp"
export GDK_BACKEND=wayland
export GSK_RENDERER=cairo
export WAYLAND_DISPLAY=rs-notes-smoke
unset DISPLAY
weston --backend=headless --renderer=pixman --no-config --idle-time=0 \
    --width=1440 --height=1000 --socket="$WAYLAND_DISPLAY" \
    --log="$fixture/weston.log" &
compositor_pid=$!
cleanup_compositor() {
    test_status=$?
    kill "$compositor_pid" 2>/dev/null || true
    wait "$compositor_pid" 2>/dev/null || true
    if [[ $test_status != 0 ]]; then
        cat "$fixture/weston.log"
    fi
    return "$test_status"
}
trap cleanup_compositor EXIT
for _ in {1..100}; do
    if [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]]; then
        break
    fi
    kill -0 "$compositor_pid"
    sleep 0.1
done
test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"

case "$native_case" in
    editor)
        native_test=editor::tests::native_buffer_projection_tags_selection_history_and_clipboard
        ;;
    lifecycle)
        native_test=window::tests::native_shell_edit_search_move_trash_restore
        ;;
    rich-input)
        native_test=window::tests::native_rich_typing_keeps_committed_text
        ;;
    visual)
        native_test=window::tests::native_visual_layout_evidence
        ;;
    *)
        printf 'Unknown native case: %s\n' "$native_case" >&2
        exit 2
        ;;
esac
cargo test -p notes-gtk --locked "$native_test" \
    -- --exact --ignored --nocapture --test-threads=1
