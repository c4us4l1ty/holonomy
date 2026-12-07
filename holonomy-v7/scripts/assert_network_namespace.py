#!/usr/bin/env python3
"""Fail unless running with loopback only and no non-loopback IP route.

This verifies an OS network namespace for a CI smoke process. It does not prove
that the built application is sandboxed when launched outside that namespace.
"""

from __future__ import annotations

import socket
import sys
from pathlib import Path


def namespace_issues(
    interfaces: list[str], ipv4_routes: str, ipv6_routes: str
) -> list[str]:
    issues: list[str] = []
    if "lo" not in interfaces:
        issues.append("loopback interface is missing")
    non_loopback = sorted(set(interfaces) - {"lo"})
    if non_loopback:
        issues.append(f"non-loopback interfaces are present: {non_loopback}")

    for line in ipv4_routes.splitlines()[1:]:
        fields = line.split()
        if len(fields) >= 2 and fields[0] != "lo":
            issues.append(f"IPv4 route uses a non-loopback interface: {fields[0]}")
            if fields[1] == "00000000":
                issues.append("IPv4 default route is present")
            break

    for line in ipv6_routes.splitlines():
        fields = line.split()
        if len(fields) >= 10 and fields[9] != "lo":
            issues.append(f"IPv6 route uses a non-loopback interface: {fields[9]}")
            if fields[0] == "0" * 32 and fields[1] == "00":
                issues.append("IPv6 default route is present")
            break

    return issues


def main() -> int:
    try:
        interfaces = [name for _, name in socket.if_nameindex()]
        ipv4_routes = Path("/proc/net/route").read_text(encoding="ascii")
        ipv6_routes = Path("/proc/net/ipv6_route").read_text(encoding="ascii")
    except (OSError, UnicodeDecodeError) as error:
        print(f"FAIL: could not inspect network namespace: {error}", file=sys.stderr)
        return 1

    issues = namespace_issues(interfaces, ipv4_routes, ipv6_routes)
    if issues:
        print("FAIL: network namespace is not isolated:", file=sys.stderr)
        for issue in issues:
            print(f"- {issue}", file=sys.stderr)
        return 1

    print("PASS: CI process network namespace has only loopback and no non-loopback IPv4/IPv6 route")
    print("LIMIT: this isolation applies to the wrapped CI process, not the shipped application")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
