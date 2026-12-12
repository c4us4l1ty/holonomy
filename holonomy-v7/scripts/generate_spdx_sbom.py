#!/usr/bin/env python3
"""Build a small SPDX 2.3 package/dependency SBOM from `cargo metadata` JSON.

This inventories resolved Cargo packages and declared licenses. It does not audit
source contents, licenses, the final binary, runtime loading, or unreachable code.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import tomllib
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import quote


def spdx_id(package_id: str) -> str:
    return "SPDXRef-Package-" + hashlib.sha256(package_id.encode("utf-8")).hexdigest()[:24]


def purl(name: str, version: str) -> str:
    return f"pkg:cargo/{quote(name, safe='._-')}@{quote(version, safe='.+-_')}"


def build_sbom(metadata: dict, created: str | None = None, lockfile: dict | None = None) -> dict:
    packages = metadata.get("packages")
    resolve = metadata.get("resolve") or {}
    if not isinstance(packages, list) or not packages:
        raise ValueError("cargo metadata must contain a non-empty packages array")

    checksums = {}
    for locked in (lockfile or {}).get("package", []):
        key = (locked.get("name"), locked.get("version"), locked.get("source"))
        if locked.get("checksum"):
            checksums[key] = locked["checksum"]

    by_id = {package["id"]: package for package in packages}
    identifiers = {package_id: spdx_id(package_id) for package_id in by_id}
    output_packages = []

    for package in sorted(packages, key=lambda item: (item["name"], item["version"], item["id"])):
        license_value = package.get("license")
        declared_license = license_value if license_value and re.fullmatch(r"[A-Za-z0-9.+() :,-]+", license_value) else "NOASSERTION"
        entry = {
            "name": package["name"],
            "SPDXID": identifiers[package["id"]],
            "versionInfo": package["version"],
            "downloadLocation": "NOASSERTION",
            "filesAnalyzed": False,
            "licenseConcluded": "NOASSERTION",
            "licenseDeclared": declared_license,
            "copyrightText": "NOASSERTION",
            "externalRefs": [
                {
                    "referenceCategory": "PACKAGE-MANAGER",
                    "referenceType": "purl",
                    "referenceLocator": purl(package["name"], package["version"]),
                }
            ],
        }
        checksum = package.get("checksum") or checksums.get(
            (package["name"], package["version"], package.get("source"))
        )
        if isinstance(checksum, str) and re.fullmatch(r"[0-9a-fA-F]{64}", checksum):
            entry["checksums"] = [{"algorithm": "SHA256", "checksumValue": checksum.lower()}]
        if package.get("source"):
            entry["sourceInfo"] = f"Cargo source: {package['source']}"
        output_packages.append(entry)

    relationships = []
    workspace_ids = set(metadata.get("workspace_members", []))
    for package_id in sorted(workspace_ids):
        if package_id in identifiers:
            relationships.append(
                {
                    "spdxElementId": "SPDXRef-DOCUMENT",
                    "relationshipType": "DESCRIBES",
                    "relatedSpdxElement": identifiers[package_id],
                }
            )
    for node in resolve.get("nodes", []):
        source_id = node.get("id")
        if source_id not in identifiers:
            continue
        for dependency in node.get("deps", []):
            target_id = dependency.get("pkg")
            if target_id in identifiers:
                relationships.append(
                    {
                        "spdxElementId": identifiers[source_id],
                        "relationshipType": "DEPENDS_ON",
                        "relatedSpdxElement": identifiers[target_id],
                    }
                )

    source_digest = hashlib.sha256(
        json.dumps(
            {"metadata": metadata, "lockfile": lockfile or {}},
            sort_keys=True,
            separators=(",", ":"),
        ).encode("utf-8")
    ).hexdigest()
    timestamp = created or datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")
    return {
        "spdxVersion": "SPDX-2.3",
        "dataLicense": "CC0-1.0",
        "SPDXID": "SPDXRef-DOCUMENT",
        "name": "Holonomy v7 Cargo resolved packages",
        "documentNamespace": f"https://holonomy.invalid/spdx/holonomy-v7/{source_digest}",
        "creationInfo": {
            "created": timestamp,
            "creators": ["Tool: holonomy-v7-generate-spdx-sbom"],
        },
        "documentDescribes": sorted(identifiers[package_id] for package_id in workspace_ids if package_id in identifiers),
        "packages": output_packages,
        "relationships": relationships,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("metadata", type=Path, help="JSON output from cargo metadata --format-version 1")
    parser.add_argument("output", type=Path, help="output SPDX JSON path")
    parser.add_argument("--lockfile", type=Path, help="Cargo.lock used to attach registry SHA256 checksums")
    args = parser.parse_args(argv)
    try:
        metadata = json.loads(args.metadata.read_text(encoding="utf-8"))
        lockfile = tomllib.loads(args.lockfile.read_text(encoding="utf-8")) if args.lockfile else None
        sbom = build_sbom(metadata, lockfile=lockfile)
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(sbom, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    except (OSError, json.JSONDecodeError, KeyError, TypeError, ValueError) as error:
        print(f"SBOM generation failed: {error}", file=sys.stderr)
        return 1
    print(f"PASS: wrote SPDX 2.3 SBOM with {len(sbom['packages'])} packages and {len(sbom['relationships'])} relationships to {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
