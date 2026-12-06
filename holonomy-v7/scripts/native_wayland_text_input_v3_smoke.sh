#!/usr/bin/env bash
set -euo pipefail

binary=${1:?usage: native_wayland_text_input_v3_smoke.sh BINARY LOG_DIR}
log_dir=${2:?usage: native_wayland_text_input_v3_smoke.sh BINARY LOG_DIR}
mkdir -p "$log_dir"
log_dir=$(cd "$log_dir" && pwd)
app_log="$log_dir/wayland-app.log"
compositor_log="$log_dir/sway.log"
ime_log="$log_dir/wayland-ime.log"
work_dir=$(mktemp -d)
export XDG_RUNTIME_DIR="$work_dir/runtime"
mkdir -m 700 "$XDG_RUNTIME_DIR"
export WAYLAND_DISPLAY=wayland-holonomy-ime

compositor_pid=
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
    if [[ -n "$compositor_pid" ]]; then
        kill -TERM "$compositor_pid" 2>/dev/null || true
        wait "$compositor_pid" 2>/dev/null || true
    fi
    for file in "$app_log" "$ime_log" "$compositor_log"; do
        if [[ -f "$file" ]]; then
            echo "--- $file ---"
            if [[ "$file" == "$app_log" ]]; then
                grep -E 'HOLONOMY_NATIVE|zwp_text_input_v3|wl_keyboard#.*(enter|leave|key)|panic|error' "$file" | tail -n 100 || true
            else
                tail -n 60 "$file"
            fi
        fi
    done
    rm -rf "$work_dir"
    return "$status"
}
trap cleanup EXIT

protocol_dir="$(dirname "$0")/../vendor/wayland-protocols"
input_method_xml="$protocol_dir/input-method-unstable-v2.xml"
virtual_keyboard_xml="$protocol_dir/virtual-keyboard-unstable-v1.xml"
for protocol_xml in "$input_method_xml" "$virtual_keyboard_xml"; do
    if [[ ! -f "$protocol_xml" ]]; then
        echo "missing pinned Wayland integration protocol XML: $protocol_xml" >&2
        exit 1
    fi
done
wayland-scanner client-header "$input_method_xml" "$work_dir/input-method-unstable-v2-client-protocol.h"
wayland-scanner private-code "$input_method_xml" "$work_dir/input-method-unstable-v2-protocol.c"
wayland-scanner client-header "$virtual_keyboard_xml" "$work_dir/virtual-keyboard-unstable-v1-client-protocol.h"
wayland-scanner private-code "$virtual_keyboard_xml" "$work_dir/virtual-keyboard-unstable-v1-protocol.c"
cc -std=c11 -D_GNU_SOURCE -Wall -Wextra -Werror -I"$work_dir" \
    "$(dirname "$0")/wayland_text_input_v3_ime.c" \
    "$work_dir/input-method-unstable-v2-protocol.c" \
    "$work_dir/virtual-keyboard-unstable-v1-protocol.c" \
    $(pkg-config --cflags --libs wayland-client xkbcommon) -o "$work_dir/wayland-ime"

cat > "$work_dir/sway.conf" <<'EOF'
output * mode 800x600
EOF
# The headless backend has no physical devices. Create a stable seat explicitly
# so Sway always advertises wl_seat and wlroots' input-method/virtual-keyboard
# managers before the test client connects.
WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_HEADLESS_OUTPUTS=1 WLR_HEADLESS_INPUTS=1 \
    sway --unsupported-gpu --config "$work_dir/sway.conf" >"$compositor_log" 2>&1 &
compositor_pid=$!
compositor_socket=
for _ in {1..150}; do
    # Sway also creates a sway-ipc control socket in XDG_RUNTIME_DIR. Select
    # only the Wayland display socket; relying on find's first socket is racy.
    compositor_socket=$(find "$XDG_RUNTIME_DIR" -mindepth 1 -maxdepth 1 -type s \
        -name 'wayland-*' -print -quit)
    [[ -n "$compositor_socket" ]] && break
    kill -0 "$compositor_pid" 2>/dev/null || { cat "$compositor_log" >&2; exit 1; }
    sleep 0.1
done
if [[ -z "$compositor_socket" ]]; then
    echo "Sway headless compositor did not create a Wayland display socket" >&2
    cat "$compositor_log" >&2
    exit 1
fi
export WAYLAND_DISPLAY=${compositor_socket##*/}

mkfifo "$work_dir/ime-control"
exec 3<>"$work_dir/ime-control"
HOLONOMY_WAYLAND_DIAGNOSTICS=1 "$work_dir/wayland-ime" <&3 >"$ime_log" 2>&1 &
ime_pid=$!
for _ in {1..100}; do
    grep -Fq VK_READY "$ime_log" 2>/dev/null && break
    kill -0 "$ime_pid" 2>/dev/null || { cat "$ime_log" >&2; exit 1; }
    sleep 0.1
done
if ! grep -Fq VK_READY "$ime_log"; then
    echo "virtual Wayland keyboard did not become ready" >&2
    exit 1
fi

stage="launching native GPUI Wayland window"
WAYLAND_DEBUG=client HOLONOMY_NATIVE_INPUT_SMOKE=1 HOLONOMY_NATIVE_WAYLAND_INPUT_SMOKE=1 "$binary" >"$app_log" 2>&1 &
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

wait_for_app_marker_count() {
    local marker=$1
    local expected_count=$2
    for _ in {1..150}; do
        local observed_count
        observed_count=$(grep -F -c "$marker" "$app_log" 2>/dev/null || true)
        [[ "$observed_count" -ge "$expected_count" ]] && return 0
        kill -0 "$app_pid" 2>/dev/null || { tail -n 80 "$app_log" >&2; return 1; }
        sleep 0.1
    done
    echo "Timed out waiting for $expected_count occurrences of GPUI Wayland marker: $marker" >&2
    return 1
}

last_cursor_rectangle() {
    grep -E 'zwp_text_input_v3[#@][0-9]+\.set_cursor_rectangle\([[:space:]]*-?[0-9]+,[[:space:]]*-?[0-9]+,[[:space:]]*[1-9][0-9]*,[[:space:]]*[1-9][0-9]*\)' "$app_log" \
        | sed -E 's/.*set_cursor_rectangle\(([^)]*)\).*/\1/' | tail -n 1 || true
}

wait_for_cursor_rectangle() {
    for _ in {1..100}; do
        local current
        current=$(last_cursor_rectangle)
        if [[ -n "$current" ]]; then
            printf '%s\n' "$current"
            return 0
        fi
        kill -0 "$app_pid" 2>/dev/null || { tail -n 80 "$app_log" >&2; return 1; }
        sleep 0.1
    done
    echo "Wayland text-input client never received a non-empty cursor rectangle" >&2
    return 1
}

wait_for_cursor_rectangle_change() {
    local previous=$1
    for _ in {1..100}; do
        local current
        current=$(last_cursor_rectangle)
        if [[ -n "$current" && "$current" != "$previous" ]]; then
            printf '%s\n' "$current"
            return 0
        fi
        kill -0 "$app_pid" 2>/dev/null || { tail -n 80 "$app_log" >&2; return 1; }
        sleep 0.1
    done
    echo "Wayland cursor rectangle did not change from '$previous'" >&2
    return 1
}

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

stage="waiting for GPUI text-input-v3 activation"
wait_for_app_marker HOLONOMY_NATIVE_INPUT_READY
# Keep a wlroots virtual keyboard registered for the whole session. A Shift
# press/release moves focus onto the GPUI surface without modifying its text.
send_ime_command focus
for _ in {1..100}; do
    grep -Fq IME_ACTIVATED "$ime_log" 2>/dev/null && break
    kill -0 "$ime_pid" 2>/dev/null || { cat "$ime_log" >&2; exit 1; }
    sleep 0.1
done
if ! grep -Fq IME_ACTIVATED "$ime_log"; then
    echo "compositor did not activate the input method for the focused GPUI window" >&2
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

# The IME helper stays connected while the shell controls each protocol batch on fd 3.
stage="sending native text-input-v3 preedit"
send_ime_command preedit
wait_for_app_marker 'HOLONOMY_NATIVE_MARKED=A🙂éΩZ'

stage="cancelling and unmarking native preedit"
send_ime_command cancel
wait_for_app_marker 'HOLONOMY_NATIVE_MARKED=A🙂éZ range=None'

stage="sending a second preedit and committing text"
send_ime_command preedit
wait_for_app_marker_count 'HOLONOMY_NATIVE_MARKED=A🙂éΩZ' 2
send_ime_command commit
wait_for_app_marker 'HOLONOMY_NATIVE_TEXT=A🙂ééZ'

stage="checking candidate rectangle after caret movement"
initial_rectangle=$(wait_for_cursor_rectangle)
send_ime_command left
wait_for_app_marker 'HOLONOMY_NATIVE_SELECTION=5..5 reversed=false bounds=1'
left_rectangle=$(wait_for_cursor_rectangle_change "$initial_rectangle")
stage="checking candidate rectangle for reversed selection head"
send_ime_command shift-left
wait_for_app_marker 'HOLONOMY_NATIVE_SELECTION=3..5 reversed=true bounds=1'
reversed_rectangle=$(wait_for_cursor_rectangle_change "$left_rectangle")
stage="deleting the native reversed selection"
send_ime_command backspace
wait_for_app_marker 'HOLONOMY_NATIVE_TEXT=A🙂éZ'

echo "PASS: Wayland text-input-v3 preedit/cancel/commit, caret movement, reversed selection, candidate rectangles ($initial_rectangle -> $left_rectangle -> $reversed_rectangle), and deletion"
