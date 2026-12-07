#!/usr/bin/env python3
"""Static preflight guard for v7's offline/no-SVG dependency boundary.

This is a tripwire, not proof that the resulting binary has no network capability.
Release qualification still needs dependency-graph, binary, syscall, manifest, and
runtime inspection as specified by PRD.md.
"""

from __future__ import annotations

import argparse
import re
import sys
import tomllib
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
DEPENDENCY_SECTIONS = {"dependencies", "dev-dependencies", "build-dependencies"}
FORBIDDEN_PACKAGES = {
    # Network clients and protocols; do not link these into the protected product.
    "async-tungstenite",
    "curl",
    "http-client",
    "hyper",
    "isahc",
    "open",
    "reqwest",
    "surf",
    "tokio-tungstenite",
    "tungstenite",
    "ureq",
    "webbrowser",
    # SVG parsers/renderers are outside the v7 asset policy.
    "resvg",
    "svg",
    "svgtypes",
    "usvg",
}
FORBIDDEN_RUST = (
    re.compile(r"\bstd\s*::\s*net\s*::"),
    re.compile(r"\b(?:TcpStream|TcpListener|UdpSocket)\b"),
    re.compile(r"\b(?:async_tungstenite|http_client|reqwest|resvg|svg|svgtypes|tungstenite|ureq|usvg)\s*::"),
    re.compile(r"\b(?:gpui_web|gpui_hot_reload|subsecond)\b"),
    re.compile(r"\b(?:SvgRenderer|RenderSvgParams|svg_renderer)\b"),
    re.compile(r"\bImageFormat\s*::\s*Svg\b"),
    re.compile(r"\.\s*send_uri\s*\("),
    re.compile(r"\bopen\s*::\s*commands\b"),
    re.compile(r"\bxdg-open\b"),
    re.compile(r"\bashpd\s*::\s*desktop\s*::\s*open_uri\b"),
    re.compile(r"\bgpui\s*::\s*svg\b"),
)


def normalize(name: str) -> str:
    return name.lower().replace("_", "-")


def workspace_files(pattern: str) -> list[Path]:
    ignored = {".git", "target"}
    return sorted(
        path
        for path in ROOT.rglob(pattern)
        if not any(part in ignored for part in path.relative_to(ROOT).parts)
    )


def dependency_issues(value: Any, path: Path, table_path: tuple[str, ...] = ()) -> list[str]:
    issues: list[str] = []
    if isinstance(value, dict):
        for key, child in value.items():
            if key in DEPENDENCY_SECTIONS and isinstance(child, dict):
                for alias, spec in child.items():
                    package = spec.get("package", alias) if isinstance(spec, dict) else alias
                    normalized = normalize(str(package))
                    if normalized in FORBIDDEN_PACKAGES:
                        section = ".".join((*table_path, key))
                        issues.append(f"{path}: forbidden dependency {package!r} in [{section}]")
            issues.extend(dependency_issues(child, path, (*table_path, key)))
    elif isinstance(value, list):
        for child in value:
            issues.extend(dependency_issues(child, path, table_path))
    return issues


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--cargo-tree",
        type=Path,
        help="also audit an active Cargo dependency tree (for example, Linux normal dependencies)",
    )
    args = parser.parse_args(argv)

    issues: list[str] = []
    for manifest in workspace_files("Cargo.toml"):
        try:
            parsed = tomllib.loads(manifest.read_text(encoding="utf-8"))
        except (OSError, tomllib.TOMLDecodeError) as error:
            issues.append(f"{manifest}: cannot parse Cargo manifest: {error}")
            continue
        issues.extend(dependency_issues(parsed, manifest.relative_to(ROOT)))

    lockfile = ROOT / "Cargo.lock"
    if not lockfile.is_file():
        issues.append("Cargo.lock: required resolved dependency lockfile is missing")
    else:
        try:
            lock = tomllib.loads(lockfile.read_text(encoding="utf-8"))
            for package in lock.get("package", []):
                name = normalize(str(package.get("name", "")))
                if name in FORBIDDEN_PACKAGES:
                    issues.append(f"Cargo.lock: forbidden resolved package {package['name']!r}")
        except (OSError, tomllib.TOMLDecodeError) as error:
            issues.append(f"Cargo.lock: cannot parse lockfile: {error}")

    for asset in workspace_files("*"):
        if asset.is_file() and asset.suffix.lower() in {".svg", ".svgz"}:
            issues.append(f"forbidden SVG asset: {asset.relative_to(ROOT)}")
        if asset.is_file() and asset.name == "AndroidManifest.xml":
            try:
                manifest_text = asset.read_text(encoding="utf-8")
            except (OSError, UnicodeDecodeError) as error:
                issues.append(f"{asset}: cannot inspect Android manifest: {error}")
            else:
                if "android.permission.INTERNET" in manifest_text:
                    issues.append(f"{asset}: declares forbidden INTERNET permission")

    if args.cargo_tree is not None:
        try:
            tree_text = args.cargo_tree.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as error:
            issues.append(f"{args.cargo_tree}: cannot inspect Cargo dependency tree: {error}")
        else:
            for match in re.finditer(r"(?m)^[\s├└│─]*([A-Za-z0-9_-]+) v\d", tree_text):
                package = normalize(match.group(1))
                if package in FORBIDDEN_PACKAGES:
                    issues.append(
                        f"{args.cargo_tree}: forbidden resolved Linux dependency {match.group(1)!r}"
                    )

    for source in workspace_files("*.rs"):
        try:
            text = source.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as error:
            issues.append(f"{source}: cannot inspect Rust source: {error}")
            continue
        for pattern in FORBIDDEN_RUST:
            match = pattern.search(text)
            if match:
                line = text.count("\n", 0, match.start()) + 1
                issues.append(f"{source.relative_to(ROOT)}:{line}: flagged offline/SVG API {match.group(0)!r}")

    if issues:
        print("v7 static offline/SVG preflight failed:", file=sys.stderr)
        for issue in issues:
            print(f"- {issue}", file=sys.stderr)
        return 1

    print("PASS: no statically flagged network clients, SVG parsers/assets, or Android INTERNET permission")
    print("LIMIT: this preflight does not prove the final binary or all transitive code is offline")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
