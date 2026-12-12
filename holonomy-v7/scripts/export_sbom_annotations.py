#!/usr/bin/env python3
"""Export a compressed SPDX JSON inventory as bounded GitHub annotations.

This is an alternate review path for environments that cannot download Actions
artifacts. Each invocation emits no more than six 4000-character annotations.
"""

from __future__ import annotations

import base64
import gzip
import sys
from pathlib import Path

CHUNK_SIZE = 4000
BATCH_SIZE = 6


def encoded_chunks(sbom_path: Path) -> list[str]:
    encoded = base64.b64encode(gzip.compress(sbom_path.read_bytes(), mtime=0)).decode("ascii")
    return [encoded[index : index + CHUNK_SIZE] for index in range(0, len(encoded), CHUNK_SIZE)]


def format_batch(chunks: list[str], batch: int) -> list[str]:
    start = batch * BATCH_SIZE
    return [
        f"::notice title=cargo-sbom-{index + 1:02d}::{index + 1}/{len(chunks)}:{chunks[index]}"
        for index in range(start, min(start + BATCH_SIZE, len(chunks)))
    ]


def main() -> int:
    if len(sys.argv) != 3 or not sys.argv[2].isdigit():
        raise SystemExit("usage: export_sbom_annotations.py SBOM_JSON BATCH_INDEX")
    sbom_path = Path(sys.argv[1])
    batch = int(sys.argv[2])
    chunks = encoded_chunks(sbom_path)
    for notice in format_batch(chunks, batch):
        print(notice)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
