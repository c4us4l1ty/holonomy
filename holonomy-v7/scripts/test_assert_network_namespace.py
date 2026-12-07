from __future__ import annotations

import errno
import importlib.util
import unittest
from pathlib import Path


SCRIPT = Path(__file__).with_name("assert_network_namespace.py")
SPEC = importlib.util.spec_from_file_location("assert_network_namespace", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
isolation = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(isolation)


IPV4_HEADER = isolation.IPV4_ROUTE_HEADER + "\n"


class NetworkNamespaceTests(unittest.TestCase):
    def test_loopback_only_namespace_without_non_loopback_routes_passes(self) -> None:
        self.assertEqual(isolation.namespace_issues(["lo"], IPV4_HEADER, ""), [])

    def test_non_loopback_interface_fails(self) -> None:
        issues = isolation.namespace_issues(["lo", "eth0"], IPV4_HEADER, "")
        self.assertTrue(any("non-loopback interfaces" in issue for issue in issues))

    def test_ipv4_default_route_fails(self) -> None:
        routes = IPV4_HEADER + "eth0 00000000 0100000A 0003 0 0 100 00000000 0 0 0\n"
        issues = isolation.namespace_issues(["lo"], routes, "")
        self.assertIn("IPv4 route uses a non-loopback interface: eth0", issues)
        self.assertIn("IPv4 default route is present", issues)

    def test_non_default_ipv6_route_fails(self) -> None:
        route = "20010db8000000000000000000000000 40 " + "0" * 32 + " 00 " + "0" * 32 + " 00000000 00 00000000 00000000 eth0\n"
        issues = isolation.namespace_issues(["lo"], IPV4_HEADER, route)
        self.assertIn("IPv6 route uses a non-loopback interface: eth0", issues)

    def test_ipv6_default_route_fails(self) -> None:
        route = "0" * 32 + " 00 " + "0" * 32 + " 00 " + "0" * 32 + " 00000000 00 00000000 00000000 eth0\n"
        issues = isolation.namespace_issues(["lo"], IPV4_HEADER, route)
        self.assertIn("IPv6 default route is present", issues)

    def test_empty_ipv4_route_table_is_accepted_and_probes_cover_egress(self) -> None:
        self.assertEqual(isolation.namespace_issues(["lo"], "", ""), [])

    def test_malformed_ipv4_route_header_fails_closed(self) -> None:
        issues = isolation.namespace_issues(["lo"], "unexpected header\n", "")
        self.assertIn("IPv4 route table has an unexpected format", issues)

    def test_malformed_ipv6_route_fails_closed(self) -> None:
        issues = isolation.namespace_issues(["lo"], IPV4_HEADER, "malformed\n")
        self.assertIn("IPv6 route table contains a malformed entry", issues)

    def test_missing_loopback_fails(self) -> None:
        issues = isolation.namespace_issues([], IPV4_HEADER, "")
        self.assertIn("loopback interface is missing", issues)

    def test_network_probe_accepts_only_kernel_denial_errors(self) -> None:
        for result in (errno.ENETUNREACH, errno.EHOSTUNREACH, errno.EPERM):
            with self.subTest(result=result):
                self.assertIsNone(isolation.network_probe_result_issue("IPv4", result))

    def test_successful_or_inconclusive_network_probe_fails(self) -> None:
        self.assertIn(
            "unexpectedly succeeded",
            isolation.network_probe_result_issue("IPv4", 0) or "",
        )
        self.assertIn(
            "not proven denied",
            isolation.network_probe_result_issue("IPv4", errno.ETIMEDOUT) or "",
        )


if __name__ == "__main__":
    unittest.main()
