from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path


SCRIPT = Path(__file__).with_name("assert_network_namespace.py")
SPEC = importlib.util.spec_from_file_location("assert_network_namespace", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
isolation = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(isolation)


IPV4_HEADER = "Iface Destination Gateway Flags RefCnt Use Metric Mask MTU Window IRTT\n"


class NetworkNamespaceTests(unittest.TestCase):
    def test_loopback_only_namespace_without_default_routes_passes(self) -> None:
        self.assertEqual(isolation.namespace_issues(["lo"], IPV4_HEADER, ""), [])

    def test_non_loopback_interface_fails(self) -> None:
        issues = isolation.namespace_issues(["lo", "eth0"], IPV4_HEADER, "")
        self.assertTrue(any("non-loopback interfaces" in issue for issue in issues))

    def test_ipv4_default_route_fails(self) -> None:
        routes = IPV4_HEADER + "eth0 00000000 0100000A 0003 0 0 100 00000000 0 0 0\n"
        issues = isolation.namespace_issues(["lo"], routes, "")
        self.assertIn("IPv4 default route is present", issues)

    def test_ipv6_default_route_fails(self) -> None:
        route = "0" * 32 + " 00 " + "0" * 32 + " 00 " + "0" * 32 + " 00000000 00 00000000 00000000 eth0\n"
        issues = isolation.namespace_issues(["lo"], IPV4_HEADER, route)
        self.assertIn("IPv6 default route is present", issues)

    def test_missing_loopback_fails(self) -> None:
        issues = isolation.namespace_issues([], IPV4_HEADER, "")
        self.assertIn("loopback interface is missing", issues)


if __name__ == "__main__":
    unittest.main()
