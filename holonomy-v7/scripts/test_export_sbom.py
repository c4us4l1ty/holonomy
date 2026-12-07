from __future__ import annotations

import importlib.util
import json
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any
from unittest.mock import patch


SCRIPT = Path(__file__).with_name("export_sbom.py")
SPEC = importlib.util.spec_from_file_location("export_sbom", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
exporter = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(exporter)


REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
APP_ID = "path+file:///tmp/project/holonomy-v7#holonomy-v7-app@0.1.0"
LIB_ID = f"{REGISTRY}#example@1.2.3"
CHECKSUM = "a" * 64


def package(
    package_id: str,
    name: str,
    version: str,
    source: str | None,
    manifest_path: Path,
    license: str | None,
) -> dict[str, Any]:
    return {
        "id": package_id,
        "name": name,
        "version": version,
        "source": source,
        "manifest_path": str(manifest_path),
        "license": license,
        "license_file": None,
        "repository": None,
    }


class ExportSbomTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        self.lockfile = self.root / "Cargo.lock"
        self.lockfile.write_text(
            f'''version = 4

[[package]]
name = "holonomy-v7-app"
version = "0.1.0"
dependencies = ["example 1.2.3"]

[[package]]
name = "example"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{CHECKSUM}"
''',
            encoding="utf-8",
        )
        app = package(APP_ID, "holonomy-v7-app", "0.1.0", None, self.root / "Cargo.toml", "MIT")
        library = package(
            LIB_ID,
            "example",
            "1.2.3",
            REGISTRY,
            self.root / "registry-cache" / "example-1.2.3" / "Cargo.toml",
            "MIT OR Apache-2.0",
        )
        self.metadata: dict[str, Any] = {
            "packages": [app, library],
            "workspace_members": [APP_ID],
            "resolve": {
                "nodes": [
                    {"id": APP_ID, "dependencies": [LIB_ID]},
                    {"id": LIB_ID, "dependencies": []},
                ]
            },
        }

    def tearDown(self) -> None:
        self.temporary.cleanup()

    def test_exports_checksums_licenses_and_dependency_edges(self) -> None:
        bom = exporter.build_bom(self.metadata, self.lockfile, self.root)

        self.assertEqual(bom["bomFormat"], "CycloneDX")
        self.assertEqual(bom["specVersion"], "1.5")
        self.assertEqual(len(bom["components"]), 2)
        components = {item["name"]: item for item in bom["components"]}
        self.assertEqual(components["example"]["purl"], "pkg:cargo/example@1.2.3")
        self.assertEqual(
            components["example"]["hashes"], [{"alg": "SHA-256", "content": CHECKSUM}]
        )
        self.assertEqual(
            components["example"]["licenses"],
            [{"license": {"expression": "MIT OR Apache-2.0"}}],
        )
        self.assertNotIn("_summary", bom)
        root = bom["metadata"]["component"]["bom-ref"]
        app_ref = components["holonomy-v7-app"]["bom-ref"]
        library_ref = components["example"]["bom-ref"]
        dependencies = {item["ref"]: item["dependsOn"] for item in bom["dependencies"]}
        self.assertEqual(dependencies[root], [app_ref])
        self.assertEqual(dependencies[app_ref], [library_ref])
        self.assertEqual(dependencies[library_ref], [])

    def test_output_is_stable_when_metadata_order_changes(self) -> None:
        first = exporter.build_bom(self.metadata, self.lockfile, self.root)
        reordered = {
            **self.metadata,
            "packages": list(reversed(self.metadata["packages"])),
            "resolve": {
                "nodes": list(reversed(self.metadata["resolve"]["nodes"]))
            },
        }
        second = exporter.build_bom(reordered, self.lockfile, self.root)
        self.assertEqual(first, second)

    def test_registry_package_without_lockfile_checksum_fails_closed(self) -> None:
        self.lockfile.write_text(
            f'''version = 4

[[package]]
name = "holonomy-v7-app"
version = "0.1.0"
dependencies = ["example 1.2.3"]

[[package]]
name = "example"
version = "1.2.3"
source = "{REGISTRY}"
''',
            encoding="utf-8",
        )
        with self.assertRaisesRegex(ValueError, "no lockfile checksum"):
            exporter.build_bom(self.metadata, self.lockfile, self.root)

    def test_cli_writes_json_artifact(self) -> None:
        metadata_path = self.root / "cargo-metadata.json"
        output_path = self.root / "out" / "holonomy-v7.cdx.json"
        metadata_path.write_text(json.dumps(self.metadata), encoding="utf-8")
        arguments = [
            "export_sbom.py",
            "--metadata",
            str(metadata_path),
            "--lockfile",
            str(self.lockfile),
            "--workspace-root",
            str(self.root),
            "--output",
            str(output_path),
        ]
        with patch.object(sys, "argv", arguments):
            self.assertEqual(exporter.main(), 0)
        self.assertEqual(json.loads(output_path.read_text(encoding="utf-8"))["bomFormat"], "CycloneDX")

    def test_resolved_graph_reference_missing_from_metadata_fails(self) -> None:
        broken = {
            **self.metadata,
            "resolve": {"nodes": [{"id": APP_ID, "dependencies": ["missing-id"]}]},
        }
        with self.assertRaisesRegex(ValueError, "missing from resolved nodes"):
            exporter.build_bom(broken, self.lockfile, self.root)


if __name__ == "__main__":
    unittest.main()
