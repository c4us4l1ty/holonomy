import unittest

from generate_spdx_sbom import build_sbom, purl


class GenerateSpdxSbomTests(unittest.TestCase):
    def test_builds_package_entries_and_dependency_relationships(self):
        root_id = "path+file:///workspace#app@0.1.0"
        dep_id = "registry+https://github.com/rust-lang/crates.io-index#sample@1.2.3"
        metadata = {
            "packages": [
                {
                    "id": dep_id,
                    "name": "sample",
                    "version": "1.2.3",
                    "source": "registry+https://github.com/rust-lang/crates.io-index",
                    "license": "MIT OR Apache-2.0",
                    "checksum": "a" * 64,
                },
                {
                    "id": root_id,
                    "name": "app",
                    "version": "0.1.0",
                    "source": None,
                    "license": None,
                    "checksum": None,
                },
            ],
            "workspace_members": [root_id],
            "resolve": {
                "nodes": [
                    {"id": root_id, "deps": [{"pkg": dep_id}]},
                    {"id": dep_id, "deps": []},
                ]
            },
        }

        sbom = build_sbom(metadata, created="2026-12-05T00:00:00Z")
        packages = {package["name"]: package for package in sbom["packages"]}
        self.assertEqual(sbom["spdxVersion"], "SPDX-2.3")
        self.assertEqual(packages["sample"]["licenseDeclared"], "MIT OR Apache-2.0")
        self.assertEqual(packages["sample"]["checksums"][0]["algorithm"], "SHA256")
        self.assertEqual(packages["app"]["downloadLocation"], "NOASSERTION")
        self.assertTrue(
            any(
                relationship["relationshipType"] == "DEPENDS_ON"
                and relationship["spdxElementId"] == packages["app"]["SPDXID"]
                and relationship["relatedSpdxElement"] == packages["sample"]["SPDXID"]
                for relationship in sbom["relationships"]
            )
        )

    def test_adds_registry_checksum_from_lockfile(self):
        package_id = "registry+https://github.com/rust-lang/crates.io-index#sample@1.2.3"
        metadata = {
            "packages": [{
                "id": package_id,
                "name": "sample",
                "version": "1.2.3",
                "source": "registry+https://github.com/rust-lang/crates.io-index",
                "license": "MIT",
            }],
            "workspace_members": [],
            "resolve": {"nodes": []},
        }
        digest = "b" * 64
        lockfile = {
            "package": [{
                "name": "sample",
                "version": "1.2.3",
                "source": "registry+https://github.com/rust-lang/crates.io-index",
                "checksum": digest,
            }]
        }

        package = build_sbom(metadata, lockfile=lockfile)["packages"][0]
        self.assertEqual(package["checksums"], [{"algorithm": "SHA256", "checksumValue": digest}])
        self.assertEqual(package["downloadLocation"], "NOASSERTION")

    def test_purl_escapes_package_component(self):
        self.assertEqual(purl("sample+crate", "1.0.0"), "pkg:cargo/sample%2Bcrate@1.0.0")

    def test_rejects_missing_packages(self):
        with self.assertRaises(ValueError):
            build_sbom({"packages": []})


if __name__ == "__main__":
    unittest.main()
