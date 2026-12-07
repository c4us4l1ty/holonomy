#!/usr/bin/env bash
set -euo pipefail

if (($# == 0)); then
    echo "usage: run_in_network_namespace.sh COMMAND [ARG ...]" >&2
    exit 2
fi

script_path=${BASH_SOURCE[0]}
script_dir=${script_path%/*}
if [[ "$script_dir" == "$script_path" ]]; then
    script_dir=.
fi
script_dir=$(cd -- "$script_dir" && pwd -P)
assertion="$script_dir/assert_network_namespace.py"

run_in_namespace() {
    local mode=$1
    shift
    if [[ "$mode" == direct ]]; then
        exec unshare --net --fork -- /bin/bash -c 'python3 "$1" && shift && exec "$@"' _ "$assertion" "$@"
    fi
    exec unshare --user --map-current-user --net --fork -- /bin/bash -c 'python3 "$1" && shift && exec "$@"' _ "$assertion" "$@"
}

run_in_privileged_namespace() {
    local caller_gid
    caller_gid=$(id -g)
    exec sudo -n unshare --net --fork -- setpriv --reuid "$UID" --regid "$caller_gid" --clear-groups -- \
        /bin/bash -c 'python3 "$1" && shift && exec "$@"' _ "$assertion" "$@"
}

# Do not fall back to an unsandboxed execution. The privileged path below is
# only for namespace creation and drops to the caller UID before running either
# the assertion or command; the requested command is never run as root.
if command -v unshare >/dev/null 2>&1 && unshare --net --fork -- true >/dev/null 2>&1; then
    run_in_namespace direct "$@"
fi

if command -v unshare >/dev/null 2>&1 && unshare --user --map-current-user --net --fork -- true >/dev/null 2>&1; then
    run_in_namespace userns "$@"
fi

if command -v sudo >/dev/null 2>&1 \
    && command -v setpriv >/dev/null 2>&1 \
    && sudo -n unshare --net --fork -- true >/dev/null 2>&1; then
    run_in_privileged_namespace "$@"
fi

echo "FAIL: cannot create a network namespace; refusing to run the command unsandboxed" >&2
exit 1
