#!/usr/bin/env bash
set -euo pipefail

binary=${1:?usage: native_wayland_text_input_v3_smoke.sh BINARY LOG_DIR}
log_dir=${2:?usage: native_wayland_text_input_v3_smoke.sh BINARY LOG_DIR}
mkdir -p "$log_dir"
log_dir=$(cd "$log_dir" && pwd)
app_log="$log_dir/wayland-app.log"
weston_log="$log_dir/weston.log"
ime_log="$log_dir/wayland-ime.log"
work_dir=$(mktemp -d)
export XDG_RUNTIME_DIR="$work_dir/runtime"
mkdir -m 700 "$XDG_RUNTIME_DIR"
export WAYLAND_DISPLAY=wayland-holonomy-ime

weston_pid=
app_pid=
ime_pid=
cleanup() {
    local status=$?
    if [[ -n "$ime_pid" ]]; then
        kill "$ime_pid" 2>/dev/null || true
        wait "$ime_pid" 2>/dev/null || true
    fi
    if [[ -n "$app_pid" ]]; then
        kill -TERM "$app_pid" 2>/dev/null || true
        wait "$app_pid" 2>/dev/null || true
    fi
    if [[ -n "$weston_pid" ]]; then
        kill -TERM "$weston_pid" 2>/dev/null || true
        wait "$weston_pid" 2>/dev/null || true
    fi
    for file in "$app_log" "$ime_log" "$weston_log"; do
        if [[ -f "$file" ]]; then
            echo "--- $file ---"
            tail -n 60 "$file"
        fi
    done
    rm -rf "$work_dir"
    return "$status"
}
trap cleanup EXIT

protocol_root=$(pkg-config --variable=pkgdatadir wayland-protocols 2>/dev/null || true)
if [[ -z "$protocol_root" ]]; then
    protocol_root=/usr/share/wayland-protocols
fi
protocol_dir="$protocol_root/unstable/input-method"
protocol_xml="$protocol_dir/input-method-unstable-v2.xml"
if [[ ! -f "$protocol_xml" ]]; then
    echo "missing text-input-v3 companion input-method-v2 protocol XML: $protocol_xml" >&2
    exit 1
fi
wayland-scanner client-header "$protocol_xml" "$work_dir/input-method-unstable-v2-client-protocol.h"
wayland-scanner private-code "$protocol_xml" "$work_dir/input-method-unstable-v2-protocol.c"
cc -std=c11 -Wall -Wextra -Werror -I"$work_dir" \
    "$(dirname "$0")/wayland_text_input_v3_ime.c" \
    "$work_dir/input-method-unstable-v2-protocol.c" \
    $(pkg-config --cflags --libs wayland-client) -o "$work_dir/wayland-ime"

weston --backend=headless --renderer=pixman --socket="$WAYLAND_DISPLAY" \
    --idle-time=0 --no-config --log="$weston_log" > /dev/null 2>&1 &
weston_pid=$!
for _ in {1..100}; do
    [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] && break
    kill -0 "$weston_pid" 2>/dev/null || { cat "$weston_log" >&2; exit 1; }
    sleep 0.1
done
if [[ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]]; then
    echo "Weston headless compositor did not create its Wayland socket" >&2
    exit 1
fi

mkfifo "$work_dir/ime-control"
exec 3<>"$work_dir/ime-control"
"$work_dir/wayland-ime" <&3 >"$ime_log" 2>&1 &
ime_pid=$!

stage="launching native GPUI Wayland window"
WAYLAND_DEBUG=client HOLONOMY_NATIVE_WAYLAND_INPUT_SMOKE=1 "$binary" >"$app_log" 2>&1 &
app_pid=$!
wait_for_app_marker() {
    local marker=$1
    for _ in {1..150}; do
        grep -Fq "$marker" "$app_log" 2>/dev/null && return 0
        kill -0 "$app_pid" 2>/dev/null || { tail -n 80 "$app_log" >&2; return 1; }
        sleep 0.1
    done
    echo "Timed out waiting for GPUI Wayland marker: $marker" >&2
    return 1
}

stage="waiting for GPUI text-input-v3 activation"
wait_for_app_marker HOLONOMY_NATIVE_INPUT_READY
for _ in {1..100}; do
    grep -Fq IME_ACTIVATED "$ime_log" 2>/dev/null && break
    kill -0 "$ime_pid" 2>/dev/null || { cat "$ime_log" >&2; exit 1; }
    sleep 0.1
done
if ! grep -Fq IME_ACTIVATED "$ime_log"; then
    echo "Weston did not activate the input method for the focused GPUI window" >&2
    exit 1
fi
for _ in {1..100}; do
    grep -Fq IME_READY "$ime_log" 2>/dev/null && break
    kill -0 "$ime_pid" 2>/dev/null || { cat "$ime_log" >&2; exit 1; }
    sleep 0.1
done
if ! grep -Fq IME_READY "$ime_log"; then
    echo "input method did not receive text-input-v3 state after activation" >&2
    exit 1
fi

send_ime_command() {
    local command=$1
    printf '%s\n' "$command" >&3
    local expected="IME_SENT=$command"
    for _ in {1..100}; do
        grep -Fq "$expected" "$ime_log" 2>/dev/null && return 0
        kill -0 "$ime_pid" 2>/dev/null || { cat "$ime_log" >&2; return 1; }
        sleep 0.1
    done
    echo "Timed out waiting for input method command: $command" >&2
    return 1
}

# The IME helper stays connected while the shell controls each protocol batch on fd 3.
stage="sending native text-input-v3 preedit"
send_ime_command preedit
wait_for_app_marker 'HOLONOMY_NATIVE_MARKED=A🙂éΩZ'

stage="cancelling and unmarking native preedit"
send_ime_command cancel
wait_for_app_marker 'HOLONOMY_NATIVE_TEXT=A🙂éZ'

stage="sending a second preedit and committing text"
send_ime_command preedit
wait_for_app_marker 'HOLONOMY_NATIVE_MARKED=A🙂éΩZ'
send_ime_command commit
wait_for_app_marker 'HOLONOMY_NATIVE_TEXT=A🙂ééZ'

stage="checking Wayland caret rectangle requests"
if ! grep -Eq 'zwp_text_input_v3@[0-9]+\.set_cursor_rectangle\([[:space:]]*-?[0-9]+,[[:space:]]*-?[0-9]+,[[:space:]]*[1-9][0-9]*,[[:space:]]*[1-9][0-9]*\)' "$app_log"; then
    echo "GPUI did not send a non-empty text-input-v3 caret rectangle" >&2
    exit 1
fi

echo "PASS: real Wayland text-input-v3 preedit, cancellation/unmark, commit, and caret rectangle"
