#!/usr/bin/env bash
set -euo pipefail

binary=${1:?usage: native_x11_ibus_ime_smoke.sh BINARY LOG}
log=${2:?usage: native_x11_ibus_ime_smoke.sh BINARY LOG}
service_log="${log}.ibus.log"
private_home=${HOME:?run with run_native_x11_ibus_ime_smoke.sh to provide an isolated HOME}
export LANG=C.UTF-8
export LC_ALL=C.UTF-8
export XMODIFIERS=@im=ibus

stage="starting the IBus XIM service"
app_pid=""
cleanup() {
    if [[ -n "$app_pid" ]]; then
        kill -TERM "$app_pid" 2>/dev/null || true
        wait "$app_pid" 2>/dev/null || true
    fi
    ibus exit >/dev/null 2>&1 || true
    if [[ -f "$service_log" ]]; then
        tail -n 60 "$service_log"
    fi
    if [[ -f "$log" ]]; then
        cat "$log"
    fi
}
on_exit() {
    local status=$?
    trap - EXIT
    if [[ "$status" -ne 0 ]]; then
        local detail
        detail=$(tail -n 20 "$log" "$service_log" 2>/dev/null | tr '\r\n' ' ' || true)
        detail=${detail//%/%25}
        echo "::error title=External XIM smoke failed::$stage (status $status). $detail"
    fi
    cleanup
    exit "$status"
}
trap on_exit EXIT

stage="configuring the X11 keyboard"
setxkbmap -layout us
stage="starting IBus and waiting for the libpinyin engine"
ibus-daemon --daemonize --xim --replace >"$service_log" 2>&1
engine_list="$private_home/ibus-engines.txt"
ready=false
for _ in {1..100}; do
    if ibus list-engine >"$engine_list" 2>/dev/null && grep -Fq libpinyin "$engine_list"; then
        ready=true
        break
    fi
    sleep 0.1
done
if [[ "$ready" != true ]]; then
    cat "$service_log" >&2
    cat "$engine_list" >&2 || true
    echo "IBus libpinyin engine did not become available" >&2
    exit 1
fi
stage="selecting the libpinyin engine"
engine_select_log="$private_home/ibus-engine-select.log"
engine_selected=false
for _ in {1..100}; do
    if ibus engine libpinyin >"$engine_select_log" 2>&1; then
        engine_selected=true
        break
    fi
    sleep 0.1
done
if [[ "$engine_selected" != true ]]; then
    cat "$engine_select_log" >&2 || true
    cat "$service_log" >&2 || true
    echo "IBus did not accept the libpinyin engine selection" >&2
    exit 1
fi
stage="launching the XIM-enabled application"
HOLONOMY_NATIVE_INPUT_SMOKE=1 HOLONOMY_NATIVE_XIM_SMOKE=1 "$binary" >"$log" 2>&1 &
app_pid=$!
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
    echo "Timed out waiting for app marker: $marker" >&2
    return 1
}

stage="waiting for XIM-enabled app readiness"
wait_for_marker HOLONOMY_NATIVE_INPUT_READY
stage="composing pinyin through the external XIM service"
xdotool type --clearmodifiers --delay 100 nihao
stage="checking XIM preedit and shaped caret geometry"
wait_for_marker HOLONOMY_NATIVE_MARKED
for _ in {1..100}; do
    if grep -Eq '^HOLONOMY_NATIVE_MARKED=.*nihao.*range=Some\(' "$log"; then
        break
    fi
    sleep 0.1
done
grep -Eq '^HOLONOMY_NATIVE_MARKED=.*nihao.*range=Some\(' "$log"
stage="checking IBus candidate popup placement"
placement_report="$private_home/placement.log"
placement_ready=false
for _ in {1..100}; do
    if python3 scripts/verify_ibus_candidate_placement.py "$log" "$window_id" >"$placement_report" 2>&1; then
        cat "$placement_report"
        placement_ready=true
        break
    fi
    sleep 0.1
done
if [[ "$placement_ready" != true ]]; then
    cat "$placement_report" >&2
    exit 1
fi
stage="committing the selected XIM candidate"
xdotool key --clearmodifiers space
for _ in {1..100}; do
    if grep -Fq '你好' "$log"; then
        break
    fi
    sleep 0.1
done
grep -Fq '你好' "$log"

echo "PASS: external IBus XIM delivered preedit/commit and placed its candidate popup near the shaped caret spot"
