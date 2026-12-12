#!/usr/bin/env bash
set -euo pipefail

binary=${1:?usage: native_x11_scroll_smoke.sh BINARY LOG}
log=${2:?usage: native_x11_scroll_smoke.sh BINARY LOG}

HOLONOMY_NATIVE_SCROLL_SMOKE=1 "$binary" >"$log" 2>&1 &
app_pid=$!
cleanup() {
    kill -TERM "$app_pid" 2>/dev/null || true
    wait "$app_pid" 2>/dev/null || true
    cat "$log"
}
trap cleanup EXIT
stage="locating native X11 scroll window"
trap 'status=$?; detail=$(tail -n 12 "$log" 2>/dev/null | tr "\\n" " "); detail=${detail//%/%25}; echo "::error title=Native X11 scroll smoke failed::$stage (line $LINENO, status $status). $detail"; exit "$status"' ERR

window_id=$(timeout 15s xdotool search --sync --onlyvisible --name '^Holonomy Native Scroll Smoke$' | head -n 1)
xdotool windowfocus --sync "$window_id"

wait_for_marker() {
    local marker=$1
    for _ in {1..100}; do
        if grep -Fq "$marker" "$log"; then
            return 0
        fi
        sleep 0.1
    done
    echo "Timed out waiting for native scroll marker: $marker" >&2
    return 1
}

stage="waiting for the preview viewport"
wait_for_marker HOLONOMY_NATIVE_SCROLL_READY
ready_line=$(grep -F 'HOLONOMY_NATIVE_SCROLL_READY' "$log" | tail -n 1)
coordinates=$(sed -nE 's/.*viewport_x=([0-9]+) viewport_y=([0-9]+) viewport_width=([0-9]+) viewport_height=([0-9]+).*/\1 \2 \3 \4/p' <<< "$ready_line")
if [[ -z "$coordinates" ]]; then
    echo "Could not read native preview viewport bounds: $ready_line" >&2
    exit 1
fi
read -r viewport_x viewport_y viewport_width viewport_height <<< "$coordinates"
if (( viewport_width <= 0 || viewport_height <= 0 )); then
    echo "Native preview viewport has empty bounds: $ready_line" >&2
    exit 1
fi
# The scroll fixture fills the draft to its own byte cap, so the expected
# `draft_bytes` is read from the READY line rather than hard-coded: the cap has
# moved once already (64 KiB -> 10 MiB) and a literal here silently turns a
# legitimate change into a smoke failure.
ready_draft_bytes=$(sed -nE 's/.*draft_bytes=([0-9]+).*/\1/p' <<< "$ready_line")
if [[ -z "$ready_draft_bytes" ]]; then
    echo "Could not read draft_bytes from the READY line: $ready_line" >&2
    exit 1
fi
[[ "$ready_line" == *"start=0 end=4096 draft_bytes=$ready_draft_bytes selection=0..0 reversed=false"* ]]
scroll_x=$((viewport_x + viewport_width / 2))
scroll_y=$((viewport_y + viewport_height / 2))
xdotool mousemove --sync --window "$window_id" "$scroll_x" "$scroll_y"

stage="checking that native wheel-up at the first window does not wrap"
xdotool click --repeat 3 --delay 8 4
sleep 0.1
if grep -Fq 'HOLONOMY_NATIVE_SCROLL_SHIFT direction=backward' "$log"; then
    echo "Native wheel-up unexpectedly shifted before the draft start" >&2
    exit 1
fi

stage="scrolling forward across the first overlapping preview boundary"
forward_marker="HOLONOMY_NATIVE_SCROLL_SHIFT direction=forward bytes=2048..6144 draft_bytes=$ready_draft_bytes selection=0..0 reversed=false"
for _ in {1..60}; do
    xdotool click --repeat 6 --delay 8 5
    sleep 0.05
    if grep -Fq "$forward_marker" "$log"; then
        break
    fi
done
wait_for_marker "$forward_marker"

stage="scrolling backward to the first preview window"
backward_marker="HOLONOMY_NATIVE_SCROLL_SHIFT direction=backward bytes=0..4096 draft_bytes=$ready_draft_bytes selection=0..0 reversed=false"
for _ in {1..60}; do
    xdotool click --repeat 6 --delay 8 4
    sleep 0.05
    if grep -Fq "$backward_marker" "$log"; then
        break
    fi
done
wait_for_marker "$backward_marker"

stage="checking that native wheel-up at the first window does not wrap"
backward_count_before=$(grep -Fc "$backward_marker" "$log")
xdotool click --repeat 3 --delay 8 4
sleep 0.1
backward_count_after=$(grep -Fc "$backward_marker" "$log")
if [[ "$backward_count_after" != "$backward_count_before" ]]; then
    echo "Native wheel-up wrapped past the draft start" >&2
    exit 1
fi

echo "PASS: X11 wheel events crossed the 4 KiB preview boundary forward and backward while preserving the global selection and draft start boundary"
