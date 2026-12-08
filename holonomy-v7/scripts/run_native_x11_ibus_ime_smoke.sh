#!/usr/bin/env bash
set -euo pipefail

binary=${1:?usage: run_native_x11_ibus_ime_smoke.sh BINARY LOG}
log=${2:?usage: run_native_x11_ibus_ime_smoke.sh BINARY LOG}
private_home=$(mktemp -d)
trap 'rm -rf "$private_home"' EXIT

export HOME="$private_home"
export XDG_CONFIG_HOME="$private_home/.config"
export XDG_CACHE_HOME="$private_home/.cache"
export XDG_DATA_HOME="$private_home/.local/share"
export XDG_RUNTIME_DIR="$private_home/run"
export LANG=C.UTF-8
export LC_ALL=C.UTF-8
export XMODIFIERS=@im=ibus
mkdir -m 700 -p "$XDG_RUNTIME_DIR"

# Start both services after Xvfb so D-Bus-activated IBus components inherit
# the same DISPLAY and private HOME as the XIM daemon and client.
xvfb-run -a -s "-noreset" dbus-run-session -- bash scripts/native_x11_ibus_ime_smoke.sh "$binary" "$log"
