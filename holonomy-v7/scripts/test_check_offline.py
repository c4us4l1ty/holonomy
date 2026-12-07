from __future__ import annotations

import contextlib
import importlib.util
import io
import tempfile
import unittest
from pathlib import Path


SCRIPT = Path(__file__).with_name("check_offline.py")
SPEC = importlib.util.spec_from_file_location("check_offline", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
check_offline = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check_offline)


class OfflinePreflightTests(unittest.TestCase):
    def run_guard(self, root: Path, cargo_tree: Path | None = None) -> tuple[int, str, str]:
        check_offline.ROOT = root
        stdout = io.StringIO()
        stderr = io.StringIO()
        argv = ["--cargo-tree", str(cargo_tree)] if cargo_tree is not None else []
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = check_offline.main(argv)
        return result, stdout.getvalue(), stderr.getvalue()

    def test_clean_workspace_passes(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "Cargo.toml").write_text(
                '[package]\nname = "sample"\nversion = "0.1.0"\n', encoding="utf-8"
            )
            (root / "Cargo.lock").write_text("version = 4\n", encoding="utf-8")
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text("pub fn offline() {}\n", encoding="utf-8")

            result, stdout, stderr = self.run_guard(root)

        self.assertEqual(result, 0, stderr)
        self.assertIn("LIMIT:", stdout)

    def test_missing_lockfile_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "Cargo.toml").write_text(
                '[package]\nname = "sample"\nversion = "0.1.0"\n', encoding="utf-8"
            )

            result, _, stderr = self.run_guard(root)

        self.assertEqual(result, 1)
        self.assertIn("required resolved dependency lockfile is missing", stderr)

    def test_active_cargo_tree_network_dependency_is_flagged(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "Cargo.toml").write_text(
                '[package]\nname = "sample"\nversion = "0.1.0"\n', encoding="utf-8"
            )
            (root / "Cargo.lock").write_text("version = 4\n", encoding="utf-8")
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text("pub fn offline() {}\n", encoding="utf-8")
            tree = root / "linux-dependencies.txt"
            tree.write_text("sample v0.1.0\n└── reqwest v0.12.0\n", encoding="utf-8")

            result, _, stderr = self.run_guard(root, tree)

        self.assertEqual(result, 1)
        self.assertIn("forbidden resolved Linux dependency 'reqwest'", stderr)

    def test_network_svg_and_android_permission_are_flagged(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "Cargo.toml").write_text(
                '[package]\nname = "sample"\nversion = "0.1.0"\n'
                '[target.\'cfg(unix)\'.dependencies]\n'
                'transport = { package = "ureq", version = "1" }\n',
                encoding="utf-8",
            )
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text(
                "use std::net::TcpStream;\nuse gpui::svg;\n"
                "use gpui::SvgRenderer;\nuse open::commands;\n"
                "const OPENER: &str = \"xdg-open\";\n"
                "fn launch(uri: &str) { request.send_uri(uri); }\n",
                encoding="utf-8",
            )
            (root / "icon.svg").write_text("<svg/>", encoding="utf-8")
            (root / "AndroidManifest.xml").write_text(
                '<uses-permission android:name="android.permission.INTERNET"/>\n',
                encoding="utf-8",
            )

            result, stdout, stderr = self.run_guard(root)

        self.assertEqual(result, 1)
        self.assertIn("forbidden dependency 'ureq'", stderr)
        self.assertIn("std::net::", stderr)
        self.assertIn("gpui::svg", stderr)
        self.assertIn("SvgRenderer", stderr)
        self.assertIn("send_uri", stderr)
        self.assertIn("open::commands", stderr)
        self.assertIn("xdg-open", stderr)
        self.assertIn("forbidden SVG asset", stderr)
        self.assertIn("forbidden INTERNET permission", stderr)
        self.assertEqual(stdout, "")


if __name__ == "__main__":
    unittest.main()
