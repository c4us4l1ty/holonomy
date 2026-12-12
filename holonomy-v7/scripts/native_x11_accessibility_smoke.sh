#!/usr/bin/env bash
# Drive GPUI's Linux AT-SPI bridge in a private D-Bus session and X11 display.
#
# This is an integration smoke over the real accessibility bus, not a
# screen-reader usability or announcement-timing qualification: it launches no
# reader and captures no speech. It requires at-spi2-core, python3-pyatspi,
# xdotool, and a running X display.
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

stage="checking accessibility prerequisites"
trap 'status=$?; detail=$(tail -n 12 "$log" 2>/dev/null | tr "\n" " "); detail=${detail//%/%25}; echo "::error title=Native X11 accessibility smoke failed::$stage (line $LINENO, status $status). $detail"; exit "$status"' ERR

for tool in dbus-run-session dbus-send python3; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "::error title=Native X11 accessibility smoke cannot run::$tool is not installed" >&2
        exit 1
    fi
done
if ! python3 -c 'import pyatspi' >/dev/null 2>&1; then
    echo "::error title=Native X11 accessibility smoke cannot run::python3-pyatspi is not installed" >&2
    exit 1
fi

stage="running the AT-SPI smoke in a private D-Bus session"
dbus-run-session -- python3 "$script_dir/native_accessibility_smoke.py" "$binary" "$log" "$mode"

echo "PASS: native X11 accessibility smoke ($mode)"
