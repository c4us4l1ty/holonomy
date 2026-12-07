#!/usr/bin/env python3
"""Fail unless this process has a loopback-only namespace and denied egress.

This verifies a Linux namespace for one wrapped process. Application-specific
startup enforcement is implemented and qualified separately.
"""

from __future__ import annotations

import errno
import socket
import sys
from pathlib import Path

IPV4_ROUTE_HEADER = (
    "Iface Destination Gateway Flags RefCnt Use Metric Mask MTU Window IRTT"
)
DENIED_ERRNOS = {
    errno.EACCES,
    errno.EADDRNOTAVAIL,
    errno.EAFNOSUPPORT,
    errno.EHOSTUNREACH,
    errno.ENETDOWN,
    errno.ENETUNREACH,
    errno.EPERM,
    errno.EPROTONOSUPPORT,
}


def namespace_issues(
    interfaces: list[str], ipv4_routes: str, ipv6_routes: str
) -> list[str]:
    issues: list[str] = []
    if "lo" not in interfaces:
        issues.append("loopback interface is missing")
    non_loopback = sorted(set(interfaces) - {"lo"})
    if non_loopback:
        issues.append(f"non-loopback interfaces are present: {non_loopback}")

    ipv4_lines = ipv4_routes.splitlines()
    if ipv4_lines and ipv4_lines[0].split() != IPV4_ROUTE_HEADER.split():
        issues.append("IPv4 route table has an unexpected format")
    else:
        route_entries = ipv4_lines[1:] if ipv4_lines else []
        for line in route_entries:
            fields = line.split()
            if len(fields) < 11:
                issues.append("IPv4 route table contains a malformed entry")
                break
            if fields[0] != "lo":
                issues.append(f"IPv4 route uses a non-loopback interface: {fields[0]}")
                if fields[1] == "00000000":
                    issues.append("IPv4 default route is present")
                break

    for line in ipv6_routes.splitlines():
        fields = line.split()
        if len(fields) < 10:
            issues.append("IPv6 route table contains a malformed entry")
            break
        if fields[9] != "lo":
            issues.append(f"IPv6 route uses a non-loopback interface: {fields[9]}")
            if fields[0] == "0" * 32 and fields[1] == "00":
                issues.append("IPv6 default route is present")
            break

    return issues


def network_probe_result_issue(label: str, result: int | None) -> str | None:
    if result == 0:
        return f"{label} outbound connection unexpectedly succeeded"
    if result in DENIED_ERRNOS:
        return None
    if result is None:
        description = "an unclassified socket error"
    else:
        description = errno.errorcode.get(result, f"errno {result}")
    return f"{label} outbound connection was not proven denied ({description})"


def network_probe_issues() -> list[str]:
    """Exercise real IPv4/IPv6 TCP connects to documentation-only addresses."""
    targets = (
        ("IPv4", socket.AF_INET, ("192.0.2.1", 9)),
        ("IPv6", socket.AF_INET6, ("2001:db8::1", 9, 0, 0)),
    )
    issues: list[str] = []
    for label, family, address in targets:
        try:
            probe = socket.socket(family, socket.SOCK_STREAM)
        except OSError as error:
            issue = network_probe_result_issue(label, error.errno)
            if issue:
                issues.append(issue)
            continue

        try:
            probe.settimeout(1.0)
            result = probe.connect_ex(address)
        except OSError as error:
            result = error.errno
        finally:
            probe.close()

        issue = network_probe_result_issue(label, result)
        if issue:
            issues.append(issue)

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

    issues = network_probe_issues()
    if issues:
        print("FAIL: runtime network-denial probe failed:", file=sys.stderr)
        for issue in issues:
            print(f"- {issue}", file=sys.stderr)
        return 1

    print("PASS: namespace has loopback only, no non-loopback routes, and outbound IPv4/IPv6 TCP probes are denied")
    print("LIMIT: this check covers the wrapped process namespace; application startup enforcement is a separate qualification gate")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
