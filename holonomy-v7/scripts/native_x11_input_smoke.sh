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
stage="locating native X11 window"
trap 'status=$?; detail=$(tail -n 12 "$log" 2>/dev/null | tr "\\n" " "); detail=${detail//%/%25}; echo "::error title=Native X11 input smoke failed::$stage (line $LINENO, status $status). $detail"; exit "$status"' ERR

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

stage="waiting for app readiness"
wait_for_marker HOLONOMY_NATIVE_INPUT_READY
stage="sending caret navigation"
xdotool key --clearmodifiers Left
wait_for_marker 'HOLONOMY_NATIVE_SELECTION=5..5 reversed=false bounds=1'
stage="sending reversed selection"
xdotool key --clearmodifiers Shift+Left
wait_for_marker 'HOLONOMY_NATIVE_SELECTION=3..5 reversed=true bounds=1'
stage="replacing the reversed selection"
xdotool type --clearmodifiers q
wait_for_marker 'HOLONOMY_NATIVE_TEXT=A🙂qZ'
stage="starting XKB dead-key composition"
xdotool key --clearmodifiers dead_acute
stage="checking marked preedit update"
wait_for_marker 'HOLONOMY_NATIVE_MARKED=A🙂q´Z range=Some(4..5)'
stage="committing XKB composition"
xdotool key --clearmodifiers e
stage="checking committed composition"
wait_for_marker 'HOLONOMY_NATIVE_TEXT=A🙂qéZ'

echo "PASS: X11 key/compose events exercised native caret, reversed-selection bounds, Unicode replacement, preedit, and commit"
