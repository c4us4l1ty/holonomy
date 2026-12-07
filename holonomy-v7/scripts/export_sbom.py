#!/usr/bin/env python3
"""Export a deterministic CycloneDX SBOM from locked Cargo metadata.

Run `cargo metadata --locked --format-version 1` first. This inventory records the
resolved package graph and declared license expressions; it is not a legal review,
source-integrity proof, or final-binary inventory.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
import tomllib
import uuid
from pathlib import Path
from typing import Any
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[1]
SBOM_NAMESPACE = uuid.UUID("813e8341-bef8-5a2d-bf6a-61b7b00f7301")


def fail(message: str) -> ValueError:
    return ValueError(f"cannot export Cargo SBOM: {message}")


def read_json(path: Path) -> dict[str, Any]:
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as error:
        raise fail(f"could not read metadata JSON {path}: {error}") from error
    if not isinstance(value, dict):
        raise fail("Cargo metadata root must be a JSON object")
    return value


def read_lock(path: Path) -> dict[tuple[str, str, str | None], dict[str, Any]]:
    try:
        lock = tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
        raise fail(f"could not read Cargo.lock {path}: {error}") from error

    packages: dict[tuple[str, str, str | None], dict[str, Any]] = {}
    for package in lock.get("package", []):
        key = (str(package.get("name", "")), str(package.get("version", "")), package.get("source"))
        if key in packages:
            raise fail(f"duplicate lockfile package identity: {key!r}")
        packages[key] = package
    return packages


def stable_package_identity(package: dict[str, Any], workspace_root: Path) -> str:
    """Return an environment-independent identity for a metadata package."""
    source = package.get("source")
    identity: dict[str, str | None] = {
        "name": str(package["name"]),
        "version": str(package["version"]),
        "source": str(source) if source is not None else None,
    }
    if source is None:
        manifest = Path(str(package.get("manifest_path", "")))
        try:
            identity["manifest"] = manifest.resolve().relative_to(workspace_root.resolve()).as_posix()
        except (OSError, ValueError):
            # Do not leak build-machine paths into a published BOM.
            identity["manifest"] = f"local:{identity['name']}@{identity['version']}"
    return json.dumps(identity, sort_keys=True, separators=(",", ":"))


def package_purl(package: dict[str, Any]) -> str:
    name = quote(str(package["name"]), safe="-._~")
    version = quote(str(package["version"]), safe="-._~")
    return f"pkg:cargo/{name}@{version}"


def build_bom(metadata: dict[str, Any], lockfile: Path, workspace_root: Path) -> dict[str, Any]:
    lock_packages = read_lock(lockfile)
    raw_packages = metadata.get("packages")
    resolve = metadata.get("resolve")
    if not isinstance(raw_packages, list) or not isinstance(resolve, dict):
        raise fail("metadata must contain packages and a resolved dependency graph")

    workspace_root = workspace_root.resolve()
    packages: dict[str, dict[str, Any]] = {}
    refs: dict[str, str] = {}
    lock_entries: dict[str, dict[str, Any]] = {}

    for package in raw_packages:
        if not isinstance(package, dict) or not package.get("id"):
            raise fail("metadata contains a package without an id")
        package_id = str(package["id"])
        if package_id in packages:
            raise fail(f"duplicate Cargo package id {package_id!r}")
        packages[package_id] = package
        key = (str(package.get("name", "")), str(package.get("version", "")), package.get("source"))
        lock_entry = lock_packages.get(key)
        if lock_entry is None:
            raise fail(f"metadata package is missing from Cargo.lock: {key!r}")
        if str(package.get("source") or "").startswith("registry+") and not lock_entry.get("checksum"):
            raise fail(f"registry package has no lockfile checksum: {key!r}")
        lock_entries[package_id] = lock_entry
        identity = stable_package_identity(package, workspace_root)
        refs[package_id] = f"urn:uuid:{uuid.uuid5(SBOM_NAMESPACE, identity)}"

    if len(set(refs.values())) != len(refs):
        raise fail("package identities collide while creating component references")

    nodes_value = resolve.get("nodes")
    if not isinstance(nodes_value, list):
        raise fail("metadata.resolve.nodes must be an array")
    nodes: dict[str, dict[str, Any]] = {}
    for node in nodes_value:
        if not isinstance(node, dict) or not node.get("id"):
            raise fail("resolved graph contains a node without an id")
        node_id = str(node["id"])
        if node_id not in packages:
            raise fail(f"resolved graph references an unknown package {node_id!r}")
        nodes[node_id] = node

    members = metadata.get("workspace_members")
    if not isinstance(members, list) or not members:
        raise fail("metadata.workspace_members must be a non-empty array")
    unknown_members = sorted(str(member) for member in members if str(member) not in packages)
    if unknown_members:
        raise fail(f"workspace members are missing from packages: {unknown_members!r}")
    unresolved_members = sorted(str(member) for member in members if str(member) not in nodes)
    if unresolved_members:
        raise fail(f"workspace members are missing from the resolved graph: {unresolved_members!r}")

    root_ref = f"urn:uuid:{uuid.uuid5(SBOM_NAMESPACE, 'holonomy-v7-workspace-root')}"
    components: list[dict[str, Any]] = []
    for package_id in sorted(nodes, key=lambda item: refs[item]):
        package = packages[package_id]
        component: dict[str, Any] = {
            "type": "library",
            "name": str(package["name"]),
            "version": str(package["version"]),
            "bom-ref": refs[package_id],
            "purl": package_purl(package),
        }
        checksum = lock_entries[package_id].get("checksum")
        if checksum:
            component["hashes"] = [{"alg": "SHA-256", "content": str(checksum)}]
        license_expression = package.get("license")
        if isinstance(license_expression, str) and license_expression.strip():
            component["licenses"] = [{"license": {"expression": license_expression.strip()}}]
        else:
            component["properties"] = [
                {"name": "holonomy:cargo:license-declaration", "value": "NOASSERTION"}
            ]
        license_file = package.get("license_file")
        if isinstance(license_file, str) and license_file:
            component.setdefault("properties", []).append(
                {"name": "holonomy:cargo:license-file", "value": Path(license_file).name}
            )
        source = package.get("source")
        component.setdefault("properties", []).append(
            {"name": "holonomy:cargo:source", "value": str(source) if source else "local-path"}
        )
        repository = package.get("repository")
        if isinstance(repository, str) and repository.startswith(("https://", "http://")):
            component["externalReferences"] = [{"type": "vcs", "url": repository}]
        components.append(component)

    dependency_entries: list[dict[str, Any]] = []
    workspace_refs = sorted(refs[str(member)] for member in members)
    dependency_entries.append({"ref": root_ref, "dependsOn": workspace_refs})
    for package_id in sorted(nodes, key=lambda item: refs[item]):
        node = nodes[package_id]
        dependency_ids = node.get("dependencies", [])
        if not isinstance(dependency_ids, list):
            raise fail(f"resolved dependencies for {package_id!r} must be an array")
        missing = sorted(str(dep) for dep in dependency_ids if str(dep) not in nodes)
        if missing:
            raise fail(f"resolved graph references packages missing from resolved nodes: {missing!r}")
        depends_on = sorted({refs[str(dep)] for dep in dependency_ids})
        dependency_entries.append({"ref": refs[package_id], "dependsOn": depends_on})

    lock_digest = hashlib.sha256(lockfile.read_bytes()).hexdigest()
    bom_material = {
        "lockSha256": lock_digest,
        "components": components,
        "dependencies": dependency_entries,
    }
    bom_digest = hashlib.sha256(
        json.dumps(bom_material, sort_keys=True, separators=(",", ":")).encode("utf-8")
    ).hexdigest()
    serial = uuid.uuid5(SBOM_NAMESPACE, f"holonomy-v7-cyclonedx:{bom_digest}")

    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "serialNumber": f"urn:uuid:{serial}",
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "name": "Holonomy v7 workspace",
                "version": "0.1.0",
                "bom-ref": root_ref,
            },
            "properties": [
                {"name": "holonomy:cargo-lock-sha256", "value": lock_digest},
                {"name": "holonomy:sbom-source", "value": "cargo metadata --locked --format-version 1"},
            ],
        },
        "components": components,
        "dependencies": dependency_entries,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--metadata", type=Path, required=True, help="output of cargo metadata --locked --format-version 1")
    parser.add_argument("--lockfile", type=Path, default=ROOT / "Cargo.lock")
    parser.add_argument("--workspace-root", type=Path, default=ROOT)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)

    try:
        bom = build_bom(read_json(args.metadata), args.lockfile, args.workspace_root)
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(bom, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(error, file=sys.stderr)
        return 1

    edge_count = sum(len(item.get("dependsOn", [])) for item in bom["dependencies"])
    print(
        "PASS: wrote CycloneDX 1.5 SBOM "
        f"({len(bom['components'])} packages, {edge_count} dependency edges)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
