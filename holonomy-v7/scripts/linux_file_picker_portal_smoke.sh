#!/usr/bin/env bash
set -euo pipefail

binary=${1:?usage: linux_file_picker_portal_smoke.sh LINUX_BINARY}
binary=$(realpath -- "$binary")

for command in dbus-update-activation-environment gdbus openbox xdotool; do
    if ! command -v "$command" >/dev/null 2>&1; then
        echo "FAIL: required Linux portal smoke-test command is missing: $command" >&2
        exit 2
    fi
done
portal_daemon=$(command -v xdg-desktop-portal || true)
for candidate in /usr/libexec/xdg-desktop-portal /usr/lib/xdg-desktop-portal; do
    if [[ -z "$portal_daemon" && -x "$candidate" ]]; then
        portal_daemon=$candidate
    fi
done
if [[ -z "$portal_daemon" ]]; then
    echo "FAIL: the xdg-desktop-portal daemon executable is missing" >&2
    exit 2
fi
document_portal=$(command -v xdg-document-portal || true)
for candidate in /usr/libexec/xdg-document-portal /usr/lib/xdg-document-portal; do
    if [[ -z "$document_portal" && -x "$candidate" ]]; then
        document_portal=$candidate
    fi
done
if [[ -z "$document_portal" ]]; then
    echo "FAIL: the xdg-document-portal executable is missing" >&2
    exit 2
fi
permission_store_daemon=$(command -v xdg-permission-store || true)
for candidate in /usr/libexec/xdg-permission-store /usr/lib/xdg-permission-store; do
    if [[ -z "$permission_store_daemon" && -x "$candidate" ]]; then
        permission_store_daemon=$candidate
    fi
done
if [[ -z "$permission_store_daemon" ]]; then
    echo "FAIL: the xdg-permission-store executable is missing" >&2
    exit 2
fi
gtk_backend=$(command -v xdg-desktop-portal-gtk || true)
for candidate in /usr/libexec/xdg-desktop-portal-gtk /usr/lib/xdg-desktop-portal-gtk \
    /usr/lib/xdg-desktop-portal/xdg-desktop-portal-gtk; do
    if [[ -z "$gtk_backend" && -x "$candidate" ]]; then
        gtk_backend=$candidate
    fi
done
if [[ -z "$gtk_backend" ]]; then
    echo "FAIL: the xdg-desktop-portal-gtk backend executable is missing" >&2
    exit 2
fi
if [[ -z ${DBUS_SESSION_BUS_ADDRESS-} || -z ${DISPLAY-} ]]; then
    echo "FAIL: run this script inside a D-Bus session and an X11 display (for example, dbus-run-session -- xvfb-run ...)" >&2
    exit 2
fi

work_dir=$(mktemp -d "${TMPDIR:-/tmp}/holonomy-file-picker.XXXXXX")
chmod 700 "$work_dir"
active_app_pid=""
app_log=""
wm_pid=""
portal_pid=""
document_portal_pid=""
permission_store_pid=""
portal_log="$work_dir/xdg-desktop-portal.log"
document_portal_log="$work_dir/xdg-document-portal.log"
permission_store_log="$work_dir/xdg-permission-store.log"

cleanup() {
    if [[ -n "$active_app_pid" ]] && kill -0 "$active_app_pid" 2>/dev/null; then
        kill -TERM "$active_app_pid" 2>/dev/null || true
        wait "$active_app_pid" 2>/dev/null || true
    fi
    if [[ -n "$portal_pid" ]] && kill -0 "$portal_pid" 2>/dev/null; then
        kill -TERM "$portal_pid" 2>/dev/null || true
        wait "$portal_pid" 2>/dev/null || true
    fi
    if [[ -n "$wm_pid" ]] && kill -0 "$wm_pid" 2>/dev/null; then
        kill -TERM "$wm_pid" 2>/dev/null || true
        wait "$wm_pid" 2>/dev/null || true
    fi
    if [[ -n "$document_portal_pid" ]] && kill -0 "$document_portal_pid" 2>/dev/null; then
        kill -TERM "$document_portal_pid" 2>/dev/null || true
        wait "$document_portal_pid" 2>/dev/null || true
    fi
    if [[ -n "$permission_store_pid" ]] && kill -0 "$permission_store_pid" 2>/dev/null; then
        kill -TERM "$permission_store_pid" 2>/dev/null || true
        wait "$permission_store_pid" 2>/dev/null || true
    fi
    if [[ ${KEEP_FILE_PICKER_SMOKE_TMP-} == 1 ]]; then
        echo "Portal smoke artifacts retained at: $work_dir"
    else
        rm -rf -- "$work_dir"
    fi
}
trap cleanup EXIT

export HOME="$work_dir/home"
export XDG_RUNTIME_DIR="$work_dir/runtime"
export XDG_CONFIG_HOME="$work_dir/config"
export XDG_DATA_HOME="$work_dir/data-home"
export XDG_CACHE_HOME="$work_dir/cache"
export XDG_CURRENT_DESKTOP=Generic
export XDG_SESSION_TYPE=x11
export GSETTINGS_BACKEND=memory
export GDK_BACKEND=x11
mkdir -m 700 -p "$HOME" "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME/xdg-desktop-portal" \
    "$XDG_DATA_HOME/flatpak/db" "$XDG_CACHE_HOME"

# Select the real GTK portal backend explicitly so this test cannot silently use
# a mock/TestPlatform picker or a different desktop's unavailable implementation.
cat >"$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf" <<'EOF'
[preferred]
default=gtk
org.freedesktop.impl.portal.FileChooser=gtk
EOF

mkdir -m 700 "$work_dir/input" "$work_dir/output"
input_markdown="$work_dir/input/private-import.md"
input_other="$work_dir/input/not-markdown.txt"
output_selection_without_extension="$work_dir/output/new-export"
output_markdown="$output_selection_without_extension.md"
printf '# Portal import fixture\n\nSelected through the Linux file chooser.\n' >"$input_markdown"
printf 'This is deliberately not Markdown.\n' >"$input_other"
chmod 600 "$input_markdown" "$input_other"
import_bytes=$(wc -c <"$input_markdown" | tr -d '[:space:]')
expected_export_bytes=$(printf '# Portal export fixture\n\nSaved through the Linux portal.\n' | wc -c | tr -d '[:space:]')

fail() {
    echo "FAIL: $*" >&2
    for log in "$work_dir"/*.log; do
        if [[ -f "$log" ]]; then
            echo "--- $log ---" >&2
            tail -n 12 "$log" >&2 || true
        fi
    done
    if command -v xdotool >/dev/null 2>&1; then
        local focused_window focused_name
        focused_window=$(xdotool getwindowfocus 2>/dev/null || true)
        focused_name=$(xdotool getwindowname "$focused_window" 2>/dev/null || true)
        echo "X11 focus: window=${focused_window:-none} title=${focused_name:-unknown}" >&2
        for pattern in '^Holonomy File Picker Smoke$' '^(Open|Save) File$'; do
            local visible_windows
            visible_windows=$(xdotool search --onlyvisible --name "$pattern" 2>/dev/null || true)
            echo "X11 visible windows ($pattern): ${visible_windows:-none}" >&2
        done
    fi
    return 1
}

# dbus-run-session starts before this script creates a private HOME and XDG
# runtime/data tree. Copy the final environment into D-Bus activation so any
# service it must activate cannot inherit the caller's unrelated paths.
dbus-update-activation-environment --all

openbox --sm-disable >"$work_dir/openbox.log" 2>&1 &
wm_pid=$!
sleep 0.5
if ! kill -0 "$wm_pid" 2>/dev/null; then
    fail "the X11 window manager exited during startup" || true
    exit 1
fi

bus_name_has_owner() {
    local reply
    reply=$(gdbus call --session \
        --dest org.freedesktop.DBus \
        --object-path /org/freedesktop/DBus \
        --method org.freedesktop.DBus.NameHasOwner "$1" 2>/dev/null || true)
    [[ "$reply" == "(true,)" ]]
}

"$permission_store_daemon" >"$permission_store_log" 2>&1 &
permission_store_pid=$!
permission_store_introspection="$work_dir/permission-store-introspection.txt"
permission_store_ready=0
for _ in {1..100}; do
    if bus_name_has_owner org.freedesktop.impl.portal.PermissionStore \
        && gdbus introspect --session \
            --dest org.freedesktop.impl.portal.PermissionStore \
            --object-path /org/freedesktop/impl/portal/PermissionStore \
            >"$permission_store_introspection" 2>/dev/null \
        && grep -Fq 'org.freedesktop.impl.portal.PermissionStore' "$permission_store_introspection"; then
        permission_store_ready=1
        break
    fi
    if ! kill -0 "$permission_store_pid" 2>/dev/null; then
        fail "xdg-permission-store exited before exposing its D-Bus interface" || true
        exit 1
    fi
    sleep 0.1
done
if ((permission_store_ready == 0)); then
    fail "xdg-permission-store did not become ready" || true
    exit 1
fi

"$document_portal" >"$document_portal_log" 2>&1 &
document_portal_pid=$!
document_portal_introspection="$work_dir/document-portal-introspection.txt"
document_portal_ready=0
for _ in {1..100}; do
    if bus_name_has_owner org.freedesktop.portal.Documents \
        && gdbus introspect --session \
            --dest org.freedesktop.portal.Documents \
            --object-path /org/freedesktop/portal/documents \
            >"$document_portal_introspection" 2>/dev/null \
        && grep -Fq 'org.freedesktop.portal.Documents' "$document_portal_introspection"; then
        document_portal_ready=1
        break
    fi
    if ! kill -0 "$document_portal_pid" 2>/dev/null; then
        fail "xdg-document-portal exited before exposing its D-Bus interface" || true
        exit 1
    fi
    sleep 0.1
done
if ((document_portal_ready == 0)); then
    fail "xdg-document-portal did not become ready" || true
    exit 1
fi

"$portal_daemon" --replace --verbose >"$portal_log" 2>&1 &
portal_pid=$!

portal_introspection="$work_dir/portal-introspection.txt"
portal_ready=0
for _ in {1..100}; do
    if bus_name_has_owner org.freedesktop.portal.Desktop \
        && gdbus introspect --session \
            --dest org.freedesktop.portal.Desktop \
            --object-path /org/freedesktop/portal/desktop \
            >"$portal_introspection" 2>/dev/null \
        && grep -Fq 'org.freedesktop.portal.FileChooser' "$portal_introspection"; then
        portal_ready=1
        break
    fi
    if ! kill -0 "$portal_pid" 2>/dev/null; then
        fail "xdg-desktop-portal exited before exposing FileChooser" || true
        exit 1
    fi
    sleep 0.1
done
if ((portal_ready == 0)); then
    fail "the GTK-backed FileChooser portal interface did not become ready" || true
    exit 1
fi
echo "PASS: private D-Bus, document portal, permission store, and GTK FileChooser interface are ready"

wait_for_app_window() {
    local app_pid=$1
    local window_id=""
    for _ in {1..300}; do
        window_id=$(xdotool search --onlyvisible --name '^Holonomy File Picker Smoke$' 2>/dev/null | head -n 1 || true)
        if [[ -n "$window_id" ]]; then
            printf '%s\n' "$window_id"
            return 0
        fi
        if ! kill -0 "$app_pid" 2>/dev/null; then
            break
        fi
        sleep 0.1
    done
    fail "timed out waiting for the real GPUI X11 file-picker smoke window" || true
    return 1
}

wait_for_chooser() {
    local title_pattern=$1
    local app_pid=$2
    local window_id=""
    for _ in {1..300}; do
        window_id=$(xdotool search --onlyvisible --name "$title_pattern" 2>/dev/null | head -n 1 || true)
        if [[ -n "$window_id" ]]; then
            printf '%s\n' "$window_id"
            return 0
        fi
        if ! kill -0 "$app_pid" 2>/dev/null; then
            break
        fi
        sleep 0.1
    done
    fail "timed out waiting for the actual GTK portal chooser titled '$title_pattern'" || true
    return 1
}

wait_for_marker_and_exit() {
    local marker=$1
    local log=$2
    local app_pid=$3
    for _ in {1..300}; do
        if grep -Fq "$marker" "$log"; then
            break
        fi
        if ! kill -0 "$app_pid" 2>/dev/null; then
            break
        fi
        sleep 0.1
    done
    if ! grep -Fq "$marker" "$log"; then
        fail "app did not report expected file-picker result '$marker'" || true
        return 1
    fi
    local status=0
    wait "$app_pid" || status=$?
    active_app_pid=""
    if ((status != 0)); then
        fail "app exited with status $status after file-picker result '$marker'" || true
        return 1
    fi
}

start_app() {
    local mode=$1
    app_log="$work_dir/$mode-$RANDOM.log"
    HOLONOMY_FILE_PICKER_SMOKE="$mode" "$binary" >"$app_log" 2>&1 &
    active_app_pid=$!
}

chooser_is_visible() {
    local window_id=$1
    xdotool search --onlyvisible --name '^(Open|Save) File$' 2>/dev/null \
        | grep -Fxq "$window_id"
}

activate_window() {
    local window_id=$1
    xdotool windowactivate --sync "$window_id" 2>/dev/null \
        || xdotool windowfocus --sync "$window_id"
}

choose_path_in_portal() {
    local window_id=$1
    local path=$2
    activate_window "$window_id"
    sleep 0.4
    xdotool key --clearmodifiers ctrl+l
    sleep 0.4
    # GTK's location entry can miss characters when XTEST input is sent too
    # quickly while the portal dialog is still acquiring focus.
    xdotool type --clearmodifiers --delay 10 "$path"
    sleep 0.2
    xdotool key --clearmodifiers Return

    # A file path may first be committed into the chooser's location entry;
    # GTK then keeps the dialog visible with that file selected. Only send the
    # second Return while the actual dialog is still mapped, never merely
    # because its hidden X window still exists.
    for _ in {1..30}; do
        if ! chooser_is_visible "$window_id"; then
            return 0
        fi
        sleep 0.1
    done
    activate_window "$window_id"
    xdotool key --clearmodifiers Return
    for _ in {1..50}; do
        if ! chooser_is_visible "$window_id"; then
            return 0
        fi
        sleep 0.1
    done
    fail "GTK portal chooser remained visible after selecting '$path'" || return 1
}

run_import() {
    local chosen_path=$1
    local expected_result=$2
    start_app import
    local log=$app_log
    local app_window
    app_window=$(wait_for_app_window "$active_app_pid")
    activate_window "$app_window"
    sleep 0.2
    xdotool key --clearmodifiers ctrl+o
    local chooser
    chooser=$(wait_for_chooser 'Open File' "$active_app_pid")
    if [[ "$chosen_path" == CANCEL ]]; then
        activate_window "$chooser"
        xdotool key --clearmodifiers Escape
    else
        choose_path_in_portal "$chooser" "$chosen_path"
    fi
    wait_for_marker_and_exit "HOLONOMY_FILE_PICKER_IMPORT result=$expected_result" "$log" "$active_app_pid"
}

run_import "$input_markdown" "imported bytes=$import_bytes"
echo "PASS: real GTK portal OpenFile chooser selected and app read a mode-0600 Markdown file ($import_bytes bytes)"

run_import "$input_other" "invalid-extension"
echo "PASS: Linux portal exposes the unfiltered selection; app rejects a non-.md file before import"

run_import CANCEL "cancelled"
echo "PASS: cancelling the real GTK portal OpenFile chooser returns cleanly without importing"

start_app export
log=$app_log
app_window=$(wait_for_app_window "$active_app_pid")
activate_window "$app_window"
sleep 0.2
xdotool key --clearmodifiers ctrl+s
chooser=$(wait_for_chooser 'Save File' "$active_app_pid")
choose_path_in_portal "$chooser" "$output_selection_without_extension"
wait_for_marker_and_exit "HOLONOMY_FILE_PICKER_EXPORT result=saved bytes=$expected_export_bytes" "$log" "$active_app_pid"
if [[ ! -f "$output_markdown" ]]; then
    fail "the portal-selected export path was not created" || exit 1
fi
actual_mode=$(stat -c '%a' -- "$output_markdown")
if [[ "$actual_mode" != 600 ]]; then
    fail "new export mode was $actual_mode, expected owner-only 600" || exit 1
fi
if ! cmp -s "$output_markdown" <(printf '# Portal export fixture\n\nSaved through the Linux portal.\n'); then
    fail "exported Markdown bytes differ from the fixture" || exit 1
fi

echo "PASS: real GTK portal SaveFile chooser returned the path; app created mode-0600 export with exact bounded fixture bytes"

start_app export
log=$app_log
app_window=$(wait_for_app_window "$active_app_pid")
activate_window "$app_window"
sleep 0.2
xdotool key --clearmodifiers ctrl+s
chooser=$(wait_for_chooser 'Save File' "$active_app_pid")
activate_window "$chooser"
xdotool key --clearmodifiers Escape
wait_for_marker_and_exit "HOLONOMY_FILE_PICKER_EXPORT result=cancelled" "$log" "$active_app_pid"
if [[ -e "$work_dir/output/cancelled.md" ]]; then
    fail "cancelling the SaveFile portal unexpectedly created a file" || exit 1
fi
echo "PASS: cancelling the real GTK portal SaveFile chooser created no file"
echo "PASS: Linux portal file-picker smoke completed (GTK backend, X11/Xvfb, private D-Bus session)"
