#!/usr/bin/env python3
"""Reconstruct and compare the checked-in GPUI hardening patch.

This verifies source provenance/replay only. It does not parse Cargo metadata,
compile GPUI, or prove the resulting binary is offline.
"""

from __future__ import annotations

import hashlib
import subprocess
import tarfile
import tempfile
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[1]
VENDOR = ROOT / "vendor" / "zed"
ARCHIVE = VENDOR / "quiet-md-gpui-baseline.tar.gz"
PATCH = VENDOR / "patches" / "0001-offline-no-svg.patch"
EXPECTED_SHA = VENDOR / "quiet-md-gpui-baseline.sha256"
CURRENT = VENDOR / "crates"


def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


def tree_hashes(root: Path) -> dict[str, str]:
    return {
        path.relative_to(root).as_posix(): digest(path)
        for path in sorted(root.rglob("*"))
        if path.is_file()
    }


def main() -> int:
    expected = EXPECTED_SHA.read_text(encoding="utf-8").split()[0]
    actual = digest(ARCHIVE)
    if actual != expected:
        raise SystemExit(f"baseline archive checksum mismatch: {actual} != {expected}")

    with tempfile.TemporaryDirectory(prefix="holonomy-gpui-patch-") as temporary:
        workspace = Path(temporary)
        with tarfile.open(ARCHIVE, "r:gz") as archive:
            members = archive.getmembers()
            for member in members:
                name = PurePosixPath(member.name)
                if name.is_absolute() or ".." in name.parts or name.parts[:1] != ("crates",):
                    raise SystemExit(f"unsafe or unexpected baseline archive member: {member.name}")
                if not (member.isfile() or member.isdir()):
                    raise SystemExit(f"unexpected non-file baseline entry: {member.name}")
            archive.extractall(workspace, members=members)

        subprocess.run(["git", "apply", "--check", str(PATCH)], cwd=workspace, check=True)
        subprocess.run(["git", "apply", str(PATCH)], cwd=workspace, check=True)
        replayed = tree_hashes(workspace / "crates")
        checked_in = tree_hashes(CURRENT)
        if replayed != checked_in:
            missing = sorted(set(checked_in) - set(replayed))
            extra = sorted(set(replayed) - set(checked_in))
            changed = sorted(
                path
                for path in set(replayed) & set(checked_in)
                if replayed[path] != checked_in[path]
            )
            raise SystemExit(
                "patch replay differs from checked-in tree; "
                f"missing={missing[:8]}, extra={extra[:8]}, changed={changed[:8]}"
            )

    print("PASS: pinned Quiet MD GPUI baseline plus local patch exactly reproduces vendor/zed/crates")
    print("LIMIT: replay is not a Cargo build or offline-binary proof")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
