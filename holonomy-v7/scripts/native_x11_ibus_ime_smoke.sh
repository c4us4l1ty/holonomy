#!/usr/bin/env bash
set -euo pipefail

binary=${1:?usage: native_x11_ibus_ime_smoke.sh BINARY LOG}
log=${2:?usage: native_x11_ibus_ime_smoke.sh BINARY LOG}
service_log="${log}.ibus.log"
private_home=${HOME:?run with run_native_x11_ibus_ime_smoke.sh to provide an isolated HOME}
export LANG=C.UTF-8
export LC_ALL=C.UTF-8
export XMODIFIERS=@im=ibus

# IMdkit publishes XIM_SERVERS without a leading underscore.
xim_server_property=XIM_SERVERS
xim_server_log="$private_home/x11-xim-servers.txt"
xim_debug_log="$private_home/ibus-x11-debug.log"
xim_property_watch_log="$private_home/x11-xim-servers-watch.txt"
x11_window_tree_log="$private_home/x11-window-tree.txt"
x11_window_info_log="$private_home/x11-ibus-window-info.txt"
engine_select_log="$private_home/ibus-engine-select.log"
engine_query_log="$private_home/ibus-engine-query.log"
engine_after_focus_log="$private_home/ibus-engine-after-focus.log"
engine_after_focus_select_log="$private_home/ibus-engine-after-focus-select.log"
engine_enabled_setting="$private_home/ibus-enable-by-default.txt"
ibus_process_log="$private_home/ibus-processes.txt"

stage="starting the IBus XIM service"
app_pid=""
ibus_pid=""
ibus_x11_pid=""
xim_property_watch_pid=""
cleanup() {
    if [[ -n "$app_pid" ]]; then
        kill -TERM "$app_pid" 2>/dev/null || true
        wait "$app_pid" 2>/dev/null || true
    fi
    if [[ -n "$ibus_x11_pid" ]]; then
        kill -TERM "$ibus_x11_pid" 2>/dev/null || true
        wait "$ibus_x11_pid" 2>/dev/null || true
    fi
    if [[ -n "$ibus_pid" ]]; then
        kill -TERM "$ibus_pid" 2>/dev/null || true
        wait "$ibus_pid" 2>/dev/null || true
    fi
    if [[ -n "$xim_property_watch_pid" ]]; then
        kill -TERM "$xim_property_watch_pid" 2>/dev/null || true
        wait "$xim_property_watch_pid" 2>/dev/null || true
    fi
    if [[ -f "$service_log" ]]; then
        tail -n 60 "$service_log"
    fi
    if [[ -f "$log" ]]; then
        cat "$log"
    fi
    for diagnostic in "$xim_server_log" "$xim_debug_log" "$xim_property_watch_log" "$x11_window_tree_log" "$x11_window_info_log" "$engine_select_log" "$engine_query_log" "$engine_after_focus_log" "$engine_after_focus_select_log" "$engine_enabled_setting" "$ibus_process_log"; do
        if [[ -s "$diagnostic" ]]; then
            printf '\n--- %s ---\n' "$diagnostic"
            cat "$diagnostic"
        fi
    done
}
on_exit() {
    local status=$?
    trap - EXIT
    if [[ "$status" -ne 0 ]]; then
        local detail
        # Keep the workflow annotation ASCII-only; raw app/IBus logs are still printed below.
        detail=$(tail -n 20 "$log" "$service_log" "$xim_server_log" "$xim_debug_log" "$xim_property_watch_log" "$x11_window_tree_log" "$x11_window_info_log" "$engine_select_log" "$engine_query_log" "$engine_after_focus_log" "$engine_after_focus_select_log" "$engine_enabled_setting" "$ibus_process_log" 2>/dev/null | LC_ALL=C tr -cd '\11\12\15\40-\176' | tr '\r\n' ' ' || true)
        detail=${detail//%/%25}
        echo "::error title=External XIM smoke failed::$stage (status $status). $detail"
    fi
    cleanup
    exit "$status"
}
trap on_exit EXIT

stage="configuring the X11 keyboard"
setxkbmap -layout us
stage="preserving the system keyboard layout in IBus"
keyboard_layout_setting="$private_home/use-system-keyboard-layout.txt"
if ! gsettings set org.freedesktop.ibus.general use-system-keyboard-layout true \
    || ! gsettings get org.freedesktop.ibus.general use-system-keyboard-layout >"$keyboard_layout_setting" \
    || ! grep -Fxq true "$keyboard_layout_setting"; then
    cat "$keyboard_layout_setting" >&2 || true
    echo "Could not configure IBus to retain the system keyboard layout" >&2
    exit 1
fi
stage="enabling the selected IBus engine by default in focused contexts"
if ! gsettings set org.freedesktop.ibus.general enable-by-default true \
    || ! gsettings get org.freedesktop.ibus.general enable-by-default >"$engine_enabled_setting" \
    || ! grep -Fxq true "$engine_enabled_setting"; then
    cat "$engine_enabled_setting" >&2 || true
    echo "Could not configure IBus to enable the selected engine by default" >&2
    exit 1
fi
stage="starting IBus and waiting for the libpinyin engine"
ibus-daemon --replace --verbose >"$service_log" 2>&1 &
ibus_pid=$!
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
stage="selecting and verifying the libpinyin global engine"
engine_selected=false
for _ in {1..100}; do
    if ibus engine libpinyin >"$engine_select_log" 2>&1; then
        selection_status=0
    else
        selection_status=$?
    fi
    if ibus engine >"$engine_query_log" 2>&1 && grep -Fxq libpinyin "$engine_query_log"; then
        engine_selected=true
        if [[ "$selection_status" -ne 0 ]]; then
            echo "IBus reports libpinyin as the global engine despite ibus engine returning status $selection_status" >&2
        fi
        break
    fi
    sleep 0.1
done
if [[ "$engine_selected" != true ]]; then
    cat "$engine_select_log" >&2 || true
    cat "$engine_query_log" >&2 || true
    cat "$service_log" >&2 || true
    echo "IBus did not report libpinyin as its global engine after selection" >&2
    exit 1
fi
stage="starting IBus XIM server with verbose diagnostics"
ibus_x11_bin=$(command -v ibus-x11 || true)
if [[ -z "$ibus_x11_bin" ]]; then
    for candidate in /usr/libexec/ibus-x11 /usr/lib/ibus/ibus-x11; do
        if [[ -x "$candidate" ]]; then
            ibus_x11_bin=$candidate
            break
        fi
    done
fi
if [[ -z "$ibus_x11_bin" ]]; then
    echo "Could not locate the IBus XIM server executable" >&2
    exit 1
fi
stage="starting IBus XIM server with verbose diagnostics"
G_MESSAGES_DEBUG=all "$ibus_x11_bin" --debug=5 >"$xim_debug_log" 2>&1 &
ibus_x11_pid=$!
stage="waiting for XIM server registration after selecting libpinyin"
xim_server_ready=false
for _ in {1..100}; do
    if ! kill -0 "$ibus_x11_pid" 2>/dev/null; then
        break
    fi
    xprop -root "$xim_server_property" >"$xim_server_log" 2>&1 || true
    if grep -Fq 'ibus' "$xim_server_log"; then
        xim_server_ready=true
        break
    fi
    sleep 0.1
done
if [[ "$xim_server_ready" != true ]]; then
    ps -eo pid,ppid,args | grep -E '[i]bus-(daemon|x11|ui-gtk3|engine-libpinyin)' >"$ibus_process_log" || true
    ps -o pid,ppid,stat,wchan:32,args -p "$ibus_x11_pid" >>"$ibus_process_log" 2>&1 || true
    xwininfo -root -tree >"$x11_window_tree_log" 2>&1 || true
    if x11_server_window=$(awk '/"ibus-xim"/ { print $1; exit }' "$x11_window_tree_log") && [[ -n "$x11_server_window" ]]; then
        xwininfo -id "$x11_server_window" >"$x11_window_info_log" 2>&1 || true
    else
        echo "No ibus-xim window found in the X11 root window tree" >"$x11_window_info_log"
    fi
    for pid in $(ps -eo pid=,comm= | awk '$2 == "ibus-x11" { print $1 }'); do
        printf '\nIBus X11 process %s environment:\n' "$pid" >>"$ibus_process_log"
        tr '\0' '\n' <"/proc/$pid/environ" | grep -E '^(DISPLAY|XAUTHORITY|HOME|XDG_RUNTIME_DIR|XMODIFIERS)=' >>"$ibus_process_log" || true
    done
    cat "$xim_server_log" >&2 || true
    cat "$engine_query_log" >&2 || true
    cat "$ibus_process_log" >&2 || true
    cat "$service_log" >&2 || true
    echo "IBus did not publish an XIM server in the root XIM_SERVERS property" >&2
    exit 1
fi
stage="watching root XIM server-property changes after registration"
xprop -root -spy "$xim_server_property" >"$xim_property_watch_log" 2>&1 &
xim_property_watch_pid=$!
sleep 0.1
if ! kill -0 "$xim_property_watch_pid" 2>/dev/null; then
    echo "xprop -spy exited after XIM_SERVERS appeared" >>"$xim_property_watch_log"
    xim_property_watch_pid=""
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

wait_for_ibus_log_count() {
    local marker=$1
    local expected=$2
    local count
    for _ in {1..100}; do
        count=$(grep -Fc "$marker" "$xim_debug_log" || true)
        if [[ "$count" -ge "$expected" ]]; then
            return 0
        fi
        sleep 0.1
    done
    echo "Timed out waiting for $expected IBus XIM log entries: $marker" >&2
    return 1
}

assert_single_xim_ic() {
    local count
    count=$(grep -Fc XIM_CREATE_IC "$xim_debug_log" || true)
    if [[ "$count" -ne 1 ]]; then
        echo "Expected one XIM input context, observed $count" >&2
        return 1
    fi
}

stage="waiting for XIM-enabled app readiness"
wait_for_marker HOLONOMY_NATIVE_INPUT_READY
stage="verifying IBus received XIM input-context focus"
wait_for_ibus_log_count XIM_SET_IC_FOCUS 1
assert_single_xim_ic
stage="selecting and verifying libpinyin for the focused XIM context"
engine_selected_after_focus=false
for _ in {1..100}; do
    ibus engine libpinyin >"$engine_after_focus_select_log" 2>&1 || true
    if ibus engine >"$engine_after_focus_log" 2>&1 && grep -Fxq libpinyin "$engine_after_focus_log"; then
        engine_selected_after_focus=true
        break
    fi
    sleep 0.1
done
if [[ "$engine_selected_after_focus" != true ]]; then
    cat "$engine_after_focus_select_log" >&2 || true
    cat "$engine_after_focus_log" >&2 || true
    echo "IBus did not retain libpinyin after selecting it for the focused XIM context" >&2
    exit 1
fi
# Let the focused XIM context finish attaching the selected engine before key input.
sleep 0.2
xprop -root "$xim_server_property" >"$xim_server_log" 2>&1 || true
ps -eo pid,ppid,args | grep -E '[i]bus-(daemon|x11|ui-gtk3|engine-libpinyin)' >"$ibus_process_log" || true
stage="composing pinyin through the external XIM service"
xdotool type --clearmodifiers --delay 100 nihao
stage="checking XIM preedit and shaped caret geometry"
wait_for_marker HOLONOMY_NATIVE_MARKED
for _ in {1..100}; do
    if grep -Eq '^HOLONOMY_NATIVE_MARKED bytes=15 utf16=8 selection=[0-9]+\.\.[0-9]+ marked=Some\(6\.\.8\)$' "$log"; then
        break
    fi
    sleep 0.1
done
grep -Eq '^HOLONOMY_NATIVE_MARKED bytes=15 utf16=8 selection=[0-9]+\.\.[0-9]+ marked=Some\(6\.\.8\)$' "$log"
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
# Require a separate unmarked callback after the composing-text callback.
commit_marker='^HOLONOMY_NATIVE_TEXT bytes=15 utf16=8 selection=[0-9]+\.\.[0-9]+ marked=None$'
for _ in {1..100}; do
    if grep -Eq "$commit_marker" "$log"; then
        break
    fi
    sleep 0.1
done
grep -Eq "$commit_marker" "$log"
stage="checking XIM focus-out and focus-in lifecycle"
root_window=$(xwininfo -root | sed -n 's/^xwininfo: Window id: \([^ ]*\).*/\1/p')
[[ -n "$root_window" ]]
unset_focus_count=$(grep -Fc XIM_UNSET_IC_FOCUS "$xim_debug_log" || true)
set_focus_count=$(grep -Fc XIM_SET_IC_FOCUS "$xim_debug_log" || true)
xdotool windowfocus --sync "$root_window"
wait_for_ibus_log_count XIM_UNSET_IC_FOCUS "$((unset_focus_count + 1))"
xdotool windowfocus --sync "$window_id"
wait_for_ibus_log_count XIM_SET_IC_FOCUS "$((set_focus_count + 1))"
assert_single_xim_ic

echo "PASS: external IBus XIM delivered preedit/commit, placed its candidate popup near the shaped caret spot, and reused one IC across focus changes"
