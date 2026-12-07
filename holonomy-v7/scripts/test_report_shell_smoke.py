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
    def run_report(self, log: str, status: str, trace: str | None) -> tuple[int, str]:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            log_path, status_path, trace_path = (root / name for name in ("log", "status", "trace"))
            log_path.write_text(log, encoding="utf-8")
            status_path.write_text(status, encoding="utf-8")
            if trace is not None:
                trace_path.write_text(trace, encoding="utf-8")
            output = io.StringIO()
            with patch.object(sys, "argv", [str(SCRIPT), str(log_path), str(status_path), str(trace_path)]):
                with contextlib.redirect_stdout(output):
                    result = reporter.main()
        return result, output.getvalue()

    def test_requires_clean_exit_presented_frame_and_no_internet_sockets(self) -> None:
        result, output = self.run_report("HOLONOMY_FRAME_PRESENTED\n", "0\n", "")
        self.assertEqual(result, 0)
        self.assertIn("presented a frame", output)

    def test_fails_when_frame_was_not_presented(self) -> None:
        result, output = self.run_report("HOLONOMY_WINDOW_OPENED\n", "0\n", "")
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
        self.assertIn("internet sockets=1", output)

    def test_fails_closed_when_syscall_trace_is_missing(self) -> None:
        result, output = self.run_report("HOLONOMY_FRAME_PRESENTED\n", "0\n", None)
        self.assertEqual(result, 1)
        self.assertIn("could not read syscall trace", output)


if __name__ == "__main__":
    unittest.main()
