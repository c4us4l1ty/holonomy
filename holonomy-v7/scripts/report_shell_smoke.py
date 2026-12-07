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
    trace_error = None
    try:
        trace = trace_path.read_text(encoding="utf-8", errors="replace")
    except OSError as error:
        trace = ""
        trace_error = f"could not read syscall trace: {error}"

    internet_sockets = [line for line in trace.splitlines() if re.search(r"AF_INET6?", line)]
    frame_presented = "HOLONOMY_FRAME_PRESENTED" in log
    if status or internet_sockets or not frame_presented or trace_error:
        excerpt = log if len(log) <= 3000 else log[:1500] + "\n... log excerpt ...\n" + log[-1450:]
        details = (
            f"exit status={status}; frame marker={frame_presented}; "
            f"internet sockets={len(internet_sockets)}\n{excerpt}"
        )
        if trace_error:
            details += "\n" + trace_error
        if internet_sockets:
            details += "\n" + "\n".join(internet_sockets[-10:])
        escaped = details.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
        print(f"::error title=GPUI Linux frame smoke test failed::{escaped}")
        return 1

    print("PASS: Xvfb normal event loop presented a frame and exited cleanly with no AF_INET/AF_INET6 socket syscalls")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
