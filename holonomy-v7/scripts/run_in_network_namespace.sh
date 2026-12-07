#!/usr/bin/env bash
set -euo pipefail

if (($# == 0)); then
    echo "usage: run_in_network_namespace.sh COMMAND [ARG ...]" >&2
    exit 2
fi

# Do not fall back to an unsandboxed execution. Try a direct network namespace,
# then an unprivileged user+network namespace, then sudo. Every route must create
# a fresh network namespace before the requested command is launched.
if command -v unshare >/dev/null 2>&1 && unshare --net --fork -- true >/dev/null 2>&1; then
    exec unshare --net --fork "$@"
fi

if command -v unshare >/dev/null 2>&1 && unshare --user --map-root-user --net --fork -- true >/dev/null 2>&1; then
    exec unshare --user --map-root-user --net --fork "$@"
fi

if command -v sudo >/dev/null 2>&1 && sudo -n unshare --net --fork -- true >/dev/null 2>&1; then
    exec sudo -n unshare --net --fork "$@"
fi

echo "FAIL: cannot create a network namespace; refusing to run the smoke unsandboxed" >&2
exit 1
