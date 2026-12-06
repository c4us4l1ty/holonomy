#!/usr/bin/env bash
set -euo pipefail

binary=${1:?usage: native_x11_input_smoke.sh BINARY LOG}
log=${2:?usage: native_x11_input_smoke.sh BINARY LOG}

setxkbmap -layout us -variant intl
HOLONOMY_NATIVE_INPUT_SMOKE=1 "$binary" >"$log" 2>&1 &
app_pid=$!
cleanup() {
    kill -TERM "$app_pid" 2>/dev/null || true
    wait "$app_pid" 2>/dev/null || true
    cat "$log"
}
trap cleanup EXIT

window_id=$(timeout 15s xdotool search --sync --onlyvisible --name '^Holonomy Native Input Smoke$' | head -n 1)
xdotool windowfocus --sync "$window_id"

wait_for_marker() {
    local marker=$1
    for _ in {1..100}; do
        if grep -Fq "$marker" "$log"; then
            return 0
        fi
        sleep 0.1
    done
    echo "Timed out waiting for native input marker: $marker" >&2
    return 1
}

wait_for_marker HOLONOMY_NATIVE_INPUT_READY
xdotool key --clearmodifiers Left
wait_for_marker 'HOLONOMY_NATIVE_SELECTION=5..5 reversed=false bounds=1'
xdotool key --clearmodifiers Shift+Left
wait_for_marker 'HOLONOMY_NATIVE_SELECTION=3..5 reversed=true bounds=1'
xdotool type --clearmodifiers q
wait_for_marker 'HOLONOMY_NATIVE_TEXT=A🙂qZ'
xdotool key --clearmodifiers apostrophe
wait_for_marker 'HOLONOMY_NATIVE_MARKED=A🙂q´Z range=Some(4..5)'
xdotool key --clearmodifiers e
wait_for_marker 'HOLONOMY_NATIVE_TEXT=A🙂qéZ'

echo "PASS: X11 key/compose events exercised native caret, reversed-selection bounds, Unicode replacement, preedit, and commit"
