#!/usr/bin/env python3
"""Report the Linux GUI smoke-test result as a check-run annotation."""

from __future__ import annotations

import re
import sys
from pathlib import Path


def main() -> int:
    if len(sys.argv) != 4:
        raise SystemExit("usage: report_shell_smoke.py LOG STATUS TRACE")
    log_path, status_path, trace_path = map(Path, sys.argv[1:])
    try:
        status = int(status_path.read_text(encoding="utf-8").strip())
    except (OSError, ValueError):
        status = 127
    try:
        log = log_path.read_text(encoding="utf-8", errors="replace")
    except OSError as error:
        log = f"could not read smoke log: {error}"
    try:
        trace = trace_path.read_text(encoding="utf-8", errors="replace")
    except OSError as error:
        trace = f"could not read syscall trace: {error}"

    internet_sockets = [line for line in trace.splitlines() if re.search(r"AF_INET6?", line)]
    denied_sockets = [line for line in internet_sockets if re.search(r"= -1 EPERM(?: |$)", line)]
    frame_presented = "HOLONOMY_FRAME_PRESENTED" in log
    guard_active = "HOLONOMY_NETWORK_GUARD_ACTIVE" in log
    denial_verified = "HOLONOMY_INET_SOCKET_DENIAL_VERIFIED" in log
    if status or not frame_presented or not guard_active or not denial_verified or len(internet_sockets) != 2 or len(denied_sockets) != 2:
        excerpt = log if len(log) <= 3000 else log[:1500] + "\n... log excerpt ...\n" + log[-1450:]
        details = (
            f"exit status={status}; frame marker={frame_presented}; seccomp guard={guard_active}; "
            f"denial marker={denial_verified}; Internet socket probes={len(internet_sockets)}; "
            f"EPERM denials={len(denied_sockets)}\n{excerpt}"
        )
        if internet_sockets:
            details += "\n" + "\n".join(internet_sockets[-10:])
        escaped = details.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
        print(f"::error title=GPUI Linux frame/network-guard smoke failed::{escaped}")
        return 1

    print("PASS: Xvfb shell presented a frame; seccomp blocked both Internet socket families while allowing local IPC")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
