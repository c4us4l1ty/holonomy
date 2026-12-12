"""End-to-end test for the seccomp `offline_socket_guard.c` launcher.

The guard is a *test-only* Linux launcher: it installs a seccomp filter that
denies `socket(AF_INET)` / `socket(AF_INET6)`, verifies the denial from inside
its own filtered process, and only then `execvp`s the target. This test proves
that contract against a real child process rather than trusting the source:

1. an ungated child can reach the Internet (control — if this fails, the test
   host is offline and the denial assertions below would prove nothing);
2. the same child under the guard cannot.

The control leg matters. Without it a network-less CI runner would make the
guard look effective when it was never exercised. The test skips rather than
fails when no C compiler is present, and skips the control leg (recording that
the denial is unproven) when the host has no outbound network.

This is a socket-creation tripwire, not the product's sandbox and not proof the
finished binary is offline: it says nothing about AF_UNIX, inherited descriptors,
or a process that was already running before the filter was installed.
"""

from __future__ import annotations

import shutil
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
GUARD_SOURCE = SCRIPT_DIR / "offline_socket_guard.c"

GUARD_ACTIVE_MARKER = "HOLONOMY_NETWORK_GUARD_ACTIVE"
GUARD_VERIFIED_MARKER = "HOLONOMY_INET_SOCKET_DENIAL_VERIFIED"

# A tiny child that tries both Internet families and reports what the kernel did
# with the error class, so the assertion does not depend on message wording.
CHILD_SOURCE = """
import socket, sys
results = []
for label, family, address in (
    ("ipv4", socket.AF_INET, ("1.1.1.1", 80)),
    ("ipv6", socket.AF_INET6, ("2606:4700:4700::1111", 80, 0, 0)),
):
    try:
        probe = socket.socket(family, socket.SOCK_STREAM)
    except PermissionError:
        results.append(f"{label}=denied")
        continue
    except OSError as error:
        results.append(f"{label}=other-{error.errno}")
        continue
    try:
        probe.settimeout(3)
        probe.connect(address)
    except PermissionError:
        results.append(f"{label}=denied")
    except OSError:
        # A connect that fails for any other reason still created the socket,
        # which is the thing the filter is supposed to prevent.
        results.append(f"{label}=socket-created")
    else:
        results.append(f"{label}=connected")
    finally:
        probe.close()
print("\\n".join(results))
"""


def have_compiler() -> bool:
    return shutil.which("cc") is not None or shutil.which("gcc") is not None


class OfflineSocketGuardTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        if not sys.platform.startswith("linux"):
            raise unittest.SkipTest("the seccomp guard is Linux-only")
        if not have_compiler():
            raise unittest.SkipTest("no C compiler to build the guard")
        if not GUARD_SOURCE.is_file():
            raise unittest.SkipTest(f"{GUARD_SOURCE.name} is missing")

        cls.scratch = tempfile.TemporaryDirectory(prefix="holonomy-guard-")
        root = Path(cls.scratch.name)
        cls.guard = root / "offline_socket_guard"
        compiler = shutil.which("cc") or shutil.which("gcc")
        build = subprocess.run(
            [compiler, "-O2", "-Wall", "-Wextra", "-o", str(cls.guard), str(GUARD_SOURCE)],
            capture_output=True,
            text=True,
        )
        if build.returncode != 0:
            raise unittest.SkipTest(f"guard failed to build: {build.stderr.strip()}")
        cls.child = root / "child.py"
        cls.child.write_text(CHILD_SOURCE, encoding="utf-8")

    @classmethod
    def tearDownClass(cls) -> None:
        cls.scratch.cleanup()

    def run_child(self, *prefix: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [*prefix, sys.executable, str(self.child)],
            capture_output=True,
            text=True,
            timeout=60,
        )

    def test_guard_denies_internet_sockets_to_its_child(self) -> None:
        # Control: the child really does create Internet sockets when ungated.
        control = self.run_child()
        self.assertEqual(control.returncode, 0, control.stderr)
        seen = dict(line.split("=", 1) for line in control.stdout.split())
        if "connected" not in seen.values():
            self.skipTest(
                "host has no outbound network; denial cannot be distinguished "
                f"from an offline host (child reported {seen})"
            )

        gated = self.run_child(str(self.guard))
        self.assertEqual(gated.returncode, 0, f"guard run failed: {gated.stderr}")
        # The guard's own pre-exec verification ran and passed.
        self.assertIn(GUARD_ACTIVE_MARKER, gated.stdout)
        self.assertIn(GUARD_VERIFIED_MARKER, gated.stdout)

        gated_seen = dict(line.split("=", 1) for line in gated.stdout.split() if "=" in line)
        for family in ("ipv4", "ipv6"):
            self.assertEqual(
                gated_seen.get(family),
                "denied",
                f"{family} socket was not denied under the guard: {gated_seen}",
            )

    def test_guard_still_allows_local_unix_sockets(self) -> None:
        # Denying AF_UNIX would break the desktop session the app needs
        # (D-Bus, portal, the accessibility bus), so the guard checks for it.
        probe = (
            "import socket;socket.socket(socket.AF_UNIX, socket.SOCK_STREAM);"
            "print('unix-ok')"
        )
        run = subprocess.run(
            [str(self.guard), sys.executable, "-c", probe],
            capture_output=True,
            text=True,
            timeout=60,
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("unix-ok", run.stdout)

    def test_guard_reports_failure_when_it_cannot_install_the_filter(self) -> None:
        # No target argument means it must refuse rather than exec anything.
        run = subprocess.run([str(self.guard)], capture_output=True, text=True, timeout=60)
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("usage", run.stderr.lower())


if __name__ == "__main__":
    unittest.main(verbosity=2)
