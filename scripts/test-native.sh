#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Real GTK/Wayland smoke coverage in a disposable environment. This does not
# replace reference GNOME IME, Orca, external clipboard or portal acceptance.
set -euo pipefail

if [[ ${1:-} != --session ]]; then
    fixture=$(mktemp -d "${TMPDIR:-/tmp}/rs-notes-native.XXXXXX")
    cleanup_fixture() {
        if [[ -f "$fixture/.rs-notes-native-fixture" ]]; then
            rm -rf -- "$fixture"
        fi
    }
    trap cleanup_fixture EXIT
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
    export TMPDIR="$fixture/tmp"
    export RS_NOTES_FS_TEST_ROOT="$fixture/fs"
    dbus-run-session -- bash "${BASH_SOURCE[0]}" --session "$fixture"
    exit
fi

fixture=${2:?missing fixture directory}
test "${RS_NOTES_NATIVE_TEST_ROOT:-}" = "$fixture"
test -f "$fixture/.rs-notes-native-fixture"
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

# Separate processes are required: GTK initialization is thread-affine even
# when Rust's test harness is told to execute tests sequentially.
cargo test -p notes-gtk --locked \
    editor::tests::native_buffer_projection_tags_selection_history_and_clipboard \
    -- --exact --ignored --nocapture --test-threads=1
cargo test -p notes-gtk --locked \
    window::tests::native_shell_edit_search_move_trash_restore \
    -- --exact --ignored --nocapture --test-threads=1
