#!/usr/bin/env python3
"""Check that paging down keeps moving the document, past the first leaf it measured.

The native window's height index is *measured*, not known: a leaf has a height only once a frame
has laid it out, and a frame lays out the screen it draws. A scroll past that index was clamped
away, so the request was refused, no frame moved, and nothing ever laid out the leaf below — the
text stood still one screen into any document longer than the screen, and no shell test could see
it because every one of them reflows first. The shell now measures ahead of the request; this is
the check that the **screen** follows, not just the model.

Two captures, taken a few pages apart and both well past the first leaf, must differ. A caret
blink moves a few hundred pixels and nothing else on the page moves while the drill holds still,
so the bar below is orders of magnitude away from a coincidence.
"""
import struct
import subprocess
import sys
from pathlib import Path

TOLERANCE = 12  # per channel: antialiasing and a caret blink are not movement
CHANGED = 0.02  # share of the window that must differ between the two pages


def pixels(path):
    header = Path(path).read_bytes()[:24]
    if header[:8] != b'\x89PNG\r\n\x1a\n':
        raise SystemExit(f'{path}: expected PNG screenshot')
    width, height = struct.unpack('>II', header[16:24])
    raw = subprocess.check_output(['convert', path, '-depth', '8', 'rgb:-'])
    if len(raw) != width * height * 3:
        raise SystemExit(f'{path}: {len(raw)} bytes for a {width}x{height} image')
    return width, height, raw


def differing(before, after):
    """Pixels whose colour moved by more than the tolerance, counted once per pixel."""
    changed = 0
    for offset in range(0, len(before), 3):
        if (
            abs(before[offset] - after[offset]) > TOLERANCE
            or abs(before[offset + 1] - after[offset + 1]) > TOLERANCE
            or abs(before[offset + 2] - after[offset + 2]) > TOLERANCE
        ):
            changed += 1
    return changed


def main(first, second):
    width, height, before = pixels(first)
    other_width, other_height, after = pixels(second)
    if (width, height) != (other_width, other_height):
        raise SystemExit(
            f'window size changed between captures: {(width, height)} != {(other_width, other_height)}'
        )
    total = width * height
    changed = differing(before, after)
    share = changed / total
    if share < CHANGED:
        raise SystemExit(
            f'the page key did not move the document: {changed} of {total} pixels changed '
            f'({share:.2%}), needs {CHANGED:.0%}'
        )
    print(f'HOLONOMY_EDITOR_SCROLL changed={share:.1%} pixels={changed} size={width}x{height}')


if __name__ == '__main__':
    main(*sys.argv[1:3])
