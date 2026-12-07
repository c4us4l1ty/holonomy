from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


SCRIPT = Path(__file__).with_name("run_in_network_namespace.sh")


class NetworkNamespaceLauncherTests(unittest.TestCase):
    def test_executes_command_after_network_denial_check_in_same_namespace(self) -> None:
        if shutil.which("unshare") is None:
            self.skipTest("unshare is not installed; fail-closed behavior is covered separately")
        result = subprocess.run(
            [
                str(SCRIPT),
                sys.executable,
                "-c",
                "import errno, socket; s=socket.socket(); s.settimeout(1); "
                "result=s.connect_ex(('192.0.2.1', 9)); "
                "assert result in (errno.ENETUNREACH, errno.EHOSTUNREACH, errno.EPERM, errno.EACCES), result; "
                "print('wrapped-command-ran')",
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        if "cannot create a network namespace" in result.stderr:
            self.skipTest("runner forbids unprivileged namespaces; CI boundary step will fail closed")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("PASS: namespace has loopback only", result.stdout)
        self.assertIn("wrapped-command-ran", result.stdout)

    def test_refuses_unsandboxed_execution_when_namespace_tools_are_missing(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            environment = {**os.environ, "PATH": temporary}
            result = subprocess.run(
                ["/bin/bash", str(SCRIPT), "true"],
                env=environment,
                capture_output=True,
                text=True,
                check=False,
            )

        self.assertEqual(result.returncode, 1)
        self.assertIn("refusing to run the command unsandboxed", result.stderr)

    def test_missing_command_is_usage_error(self) -> None:
        result = subprocess.run(
            ["/bin/bash", str(SCRIPT)], capture_output=True, text=True, check=False
        )
        self.assertEqual(result.returncode, 2)
        self.assertIn("usage:", result.stderr)


if __name__ == "__main__":
    unittest.main()
