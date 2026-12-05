#!/usr/bin/env python3
"""Export Cargo.lock to bounded GitHub Actions check-run annotations.

Each invocation emits at most six 4000-character chunks. Use separate workflow
steps for batches because Actions can truncate the number/size of notices per step.
"""

from __future__ import annotations

import base64
import gzip
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CHUNK_SIZE = 4000
BATCH_SIZE = 6


def main() -> int:
    if len(sys.argv) != 2 or not sys.argv[1].isdigit():
        raise SystemExit("usage: export_lock_annotations.py BATCH_INDEX")
    batch = int(sys.argv[1])
    lockfile = ROOT / "Cargo.lock"
    encoded = base64.b64encode(gzip.compress(lockfile.read_bytes(), mtime=0)).decode("ascii")
    chunks = [encoded[i : i + CHUNK_SIZE] for i in range(0, len(encoded), CHUNK_SIZE)]
    start = batch * BATCH_SIZE
    for index in range(start, min(start + BATCH_SIZE, len(chunks))):
        number = index + 1
        print(f"::notice title=cargo-lock-{number:02d}::{number}/{len(chunks)}:{chunks[index]}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
