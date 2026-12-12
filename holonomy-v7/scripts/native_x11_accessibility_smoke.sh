#!/usr/bin/env bash
# Drive GPUI's Linux AT-SPI bridge in a private D-Bus session and X11 display.
#
# This is an integration smoke over the real accessibility bus, not a
# screen-reader usability or announcement-timing qualification: it launches no
# reader and captures no speech. It requires at-spi2-core, python3-pyatspi,
# xdotool, and a running X display.
#
# The private HOME/XDG tree mirrors `linux_file_picker_portal_smoke.sh`: without
# it, GTK and the shader cache try to write to the runner's real HOME and the
# app may refuse to start before any accessibility node exists.
#
# Usage: native_x11_accessibility_smoke.sh BINARY LOG [normal|limit]
set -euo pipefail

binary=${1:?usage: native_x11_accessibility_smoke.sh BINARY LOG [normal|limit]}
log=${2:?usage: native_x11_accessibility_smoke.sh BINARY LOG [normal|limit]}
mode=${3:-normal}
if [[ "$mode" != "normal" && "$mode" != "limit" ]]; then
    echo "usage: native_x11_accessibility_smoke.sh BINARY LOG [normal|limit]" >&2
    exit 2
fi

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
binary=$(cd -- "$(dirname -- "$binary")" && pwd)/$(basename -- "$binary")
log=$(cd -- "$(dirname -- "$log")" && pwd)/$(basename -- "$log")

stage="checking accessibility prerequisites"
# On failure report the script's own transcript *and* the app log: the AT-SPI
# script writes its diagnostics (tree snapshot, traceback) to stderr, and the app
# log alone usually explains only that the app was fine.
report_failure() {
    local status=$?
    local combined
    combined=$(
        echo "--- accessibility smoke transcript ---"
        tail -n 40 "$transcript" 2>/dev/null
        echo "--- app log ---"
        tail -n 40 "$log" 2>/dev/null
    )
    echo "$combined" >&2
    local detail=${combined//%/%25}
    echo "::error title=Native X11 accessibility smoke failed::$stage (status $status). ${detail//$'\n'/ }" 
    exit "$status"
}
trap report_failure ERR

for tool in dbus-run-session dbus-send python3 xdotool; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "::error title=Native X11 accessibility smoke cannot run::$tool is not installed" >&2
        exit 1
    fi
done
if ! python3 -c 'import pyatspi' >/dev/null 2>&1; then
    echo "::error title=Native X11 accessibility smoke cannot run::python3-pyatspi is not installed" >&2
    exit 1
fi
if [[ -z "${DISPLAY:-}" ]]; then
    echo "::error title=Native X11 accessibility smoke cannot run::DISPLAY is unset (run under xvfb-run)" >&2
    exit 1
fi

work_dir=$(mktemp -d -t holonomy-a11y-XXXXXX)
cleanup() {
    status=$?
    rm -rf -- "$work_dir"
    exit "$status"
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
# The accessibility bus is what we are testing, so it must not be disabled by an
# inherited no-bridge setting from the runner image.
unset NO_AT_BRIDGE || true
mkdir -m 700 -p "$HOME" "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME"

transcript="$work_dir/transcript.log"
stage="running the AT-SPI smoke in a private D-Bus session"
dbus-run-session -- python3 "$script_dir/native_accessibility_smoke.py" "$binary" "$log" "$mode" \
    2>&1 | tee "$transcript"

echo "PASS: native X11 accessibility smoke ($mode)"
