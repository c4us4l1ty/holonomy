from __future__ import annotations

import contextlib
import importlib.util
import io
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch


SCRIPT = Path(__file__).with_name("report_shell_smoke.py")
SPEC = importlib.util.spec_from_file_location("report_shell_smoke", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
reporter = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(reporter)


class ShellSmokeReportTests(unittest.TestCase):
    def run_report(self, log: str, status: str, trace: str) -> tuple[int, str]:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            log_path, status_path, trace_path = (root / name for name in ("log", "status", "trace"))
            log_path.write_text(log, encoding="utf-8")
            status_path.write_text(status, encoding="utf-8")
            trace_path.write_text(trace, encoding="utf-8")
            output = io.StringIO()
            with patch.object(sys, "argv", [str(SCRIPT), str(log_path), str(status_path), str(trace_path)]):
                with contextlib.redirect_stdout(output):
                    result = reporter.main()
        return result, output.getvalue()

    def test_requires_frame_and_verified_internet_socket_denials(self) -> None:
        log = "HOLONOMY_NETWORK_GUARD_ACTIVE\nHOLONOMY_INET_SOCKET_DENIAL_VERIFIED\nHOLONOMY_FRAME_PRESENTED\n"
        trace = (
            "socket(AF_INET, SOCK_STREAM, IPPROTO_IP) = -1 EPERM (Operation not permitted)\n"
            "socket(AF_INET6, SOCK_STREAM, IPPROTO_IP) = -1 EPERM (Operation not permitted)\n"
        )
        result, output = self.run_report(log, "0\n", trace)
        self.assertEqual(result, 0)
        self.assertIn("seccomp blocked both Internet socket families", output)

    def test_fails_when_frame_was_not_presented(self) -> None:
        log = "HOLONOMY_NETWORK_GUARD_ACTIVE\nHOLONOMY_INET_SOCKET_DENIAL_VERIFIED\n"
        trace = (
            "socket(AF_INET, SOCK_STREAM, IPPROTO_IP) = -1 EPERM (Operation not permitted)\n"
            "socket(AF_INET6, SOCK_STREAM, IPPROTO_IP) = -1 EPERM (Operation not permitted)\n"
        )
        result, output = self.run_report(log, "0\n", trace)
        self.assertEqual(result, 1)
        self.assertIn("frame marker=False", output)


    def test_fails_on_unclean_event_loop_exit(self) -> None:
        result, output = self.run_report("HOLONOMY_FRAME_PRESENTED\n", "124\n", "")
        self.assertEqual(result, 1)
        self.assertIn("exit status=124", output)

    def test_fails_if_network_socket_syscall_is_observed(self) -> None:
        result, output = self.run_report(
            "HOLONOMY_FRAME_PRESENTED\n", "0\n", "socket(AF_INET, SOCK_STREAM, IPPROTO_IP) = 3\n"
        )
        self.assertEqual(result, 1)
        self.assertIn("Internet socket probes=1", output)


if __name__ == "__main__":
    unittest.main()
