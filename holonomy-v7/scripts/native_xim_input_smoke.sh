#!/usr/bin/env bash
set -euo pipefail

binary=${1:?usage: native_xim_input_smoke.sh BINARY LOG}
log=${2:?usage: native_xim_input_smoke.sh BINARY LOG}

stage="configuring the X11 keyboard"
setxkbmap -layout us -variant intl
export XMODIFIERS=@im=ibus
export GTK_IM_MODULE=ibus

stage="starting the IBus XIM service"
ibus-daemon --daemonize --xim --panel=disable --config=disable

stage="waiting for the IBus XIM engine"
engine_ready=false
for _ in {1..100}; do
    if ibus engine xkb:us:intl:eng >/dev/null 2>&1; then
        engine_ready=true
        break
    fi
    sleep 0.1
done
if [[ "$engine_ready" != true ]]; then
    echo "IBus XIM engine did not become ready" >&2
    ibus engine >&2 || true
    exit 1
fi

stage="launching the GPUI X11 application with XIM enabled"
HOLONOMY_NATIVE_INPUT_SMOKE=1 "$binary" >"$log" 2>&1 &
app_pid=$!
cleanup() {
    kill -TERM "$app_pid" 2>/dev/null || true
    wait "$app_pid" 2>/dev/null || true
    ibus exit >/dev/null 2>&1 || true
    cat "$log"
}
trap cleanup EXIT
trap 'status=$?; detail=$(tail -n 12 "$log" 2>/dev/null | tr "\\n" " "); detail=${detail//%/%25}; echo "::error title=Native XIM input smoke failed::$stage (line $LINENO, status $status). $detail"; exit "$status"' ERR

wait_for_marker() {
    local marker=$1
    for _ in {1..100}; do
        if grep -Fq "$marker" "$log"; then
            return 0
        fi
        sleep 0.1
    done
    echo "Timed out waiting for native XIM marker: $marker" >&2
    return 1
}

stage="locating the GPUI X11 window"
window_id=$(timeout 15s xdotool search --sync --onlyvisible --name '^Holonomy Native Input Smoke$' | head -n 1)
xdotool windowfocus --sync "$window_id"

stage="waiting for GPUI input readiness"
wait_for_marker HOLONOMY_NATIVE_INPUT_READY
stage="moving the native caret"
xdotool key --clearmodifiers Left
wait_for_marker 'HOLONOMY_NATIVE_SELECTION=5..5 reversed=false bounds=1'
stage="selecting Unicode text in reverse"
xdotool key --clearmodifiers Shift+Left
wait_for_marker 'HOLONOMY_NATIVE_SELECTION=3..5 reversed=true bounds=1'
stage="replacing the selected text"
xdotool type --clearmodifiers q
wait_for_marker 'HOLONOMY_NATIVE_TEXT=A🙂qZ'
stage="sending a dead key through IBus XIM"
xdotool key --clearmodifiers apostrophe
stage="checking IBus XIM preedit delivery"
wait_for_marker 'HOLONOMY_NATIVE_MARKED=A🙂q´Z range=Some(4..5)'
stage="committing the IBus XIM composition"
xdotool key --clearmodifiers e
stage="checking IBus XIM commit delivery"
wait_for_marker 'HOLONOMY_NATIVE_TEXT=A🙂qéZ'

echo "PASS: XIM service delivered preedit and commit through the native GPUI X11 input path"
