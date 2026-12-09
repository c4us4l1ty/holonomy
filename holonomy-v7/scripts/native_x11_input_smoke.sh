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
read_head_coordinates() {
    local marker=$1
    local line
    line=$(grep -F "$marker" "$log" | tail -n 1)
    local coordinates
    coordinates=$(sed -nE 's/.*head_x=([0-9]+) head_y=([0-9]+).*/\1 \2/p' <<< "$line")
    if [[ -z "$coordinates" ]]; then
        echo "Could not read shaped caret coordinates for marker: $marker" >&2
        return 1
    fi
    printf '%s\n' "$coordinates"
}

stage="sending caret navigation"
xdotool key --clearmodifiers Left
wait_for_marker 'HOLONOMY_NATIVE_SELECTION=5..5 reversed=false bounds=1 head_x='
read -r offset_5_x offset_5_y < <(read_head_coordinates 'HOLONOMY_NATIVE_SELECTION=5..5 reversed=false bounds=1 head_x=')
stage="sending reversed selection"
xdotool key --clearmodifiers Shift+Left
wait_for_marker 'HOLONOMY_NATIVE_SELECTION=3..5 reversed=true bounds=1 head_x='
read -r offset_3_x offset_3_y < <(read_head_coordinates 'HOLONOMY_NATIVE_SELECTION=3..5 reversed=true bounds=1 head_x=')
stage="drag selecting forward with native X11 pointer events"
xdotool mousemove --sync --window "$window_id" "$offset_3_x" "$offset_3_y"
xdotool mousedown 1
xdotool mousemove --sync --window "$window_id" "$offset_5_x" "$offset_5_y"
xdotool mouseup 1
wait_for_marker 'HOLONOMY_NATIVE_POINTER_SELECTION=3..5 reversed=false bounds=1'
stage="drag selecting backward with native X11 pointer events"
xdotool mousemove --sync --window "$window_id" "$offset_5_x" "$offset_5_y"
xdotool mousedown 1
xdotool mousemove --sync --window "$window_id" "$offset_3_x" "$offset_3_y"
xdotool mouseup 1
wait_for_marker 'HOLONOMY_NATIVE_POINTER_SELECTION=3..5 reversed=true bounds=1'
stage="replacing the reversed mouse selection"
xdotool type --clearmodifiers q
wait_for_marker 'HOLONOMY_NATIVE_TEXT bytes=7 utf16=5 selection=4..4 marked=None'
stage="starting XKB dead-key composition"
xdotool key --clearmodifiers dead_acute
stage="checking marked preedit update"
wait_for_marker 'HOLONOMY_NATIVE_MARKED bytes=9 utf16=6'
grep -Eq '^HOLONOMY_NATIVE_MARKED bytes=9 utf16=6 selection=[0-9]+\.\.[0-9]+ marked=Some\(4\.\.5\)$' "$log"
stage="committing XKB composition"
xdotool key --clearmodifiers e
stage="checking committed composition"
wait_for_marker 'HOLONOMY_NATIVE_TEXT bytes=9 utf16=6'
grep -Eq '^HOLONOMY_NATIVE_TEXT bytes=9 utf16=6 selection=[0-9]+\.\.[0-9]+ marked=None$' "$log"
stage="inserting an LF with the native Return key"
xdotool key --clearmodifiers Return
wait_for_marker 'HOLONOMY_NATIVE_NEWLINE bytes=10 utf16=7 selection=6..6 marked=None'

echo "PASS: X11 key/pointer/compose events exercised caret, forward/reversed drag selection, Unicode replacement, IME preedit/commit, and Enter/newline"
