from __future__ import annotations

import os
import subprocess
import tempfile
import unittest
from pathlib import Path


SCRIPT = Path(__file__).with_name("run_in_network_namespace.sh")


class NetworkNamespaceLauncherTests(unittest.TestCase):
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
        self.assertIn("refusing to run the smoke unsandboxed", result.stderr)

    def test_missing_command_is_usage_error(self) -> None:
        result = subprocess.run(
            ["/bin/bash", str(SCRIPT)], capture_output=True, text=True, check=False
        )
        self.assertEqual(result.returncode, 2)
        self.assertIn("usage:", result.stderr)


if __name__ == "__main__":
    unittest.main()
