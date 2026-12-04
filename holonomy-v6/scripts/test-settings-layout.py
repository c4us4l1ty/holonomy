#!/usr/bin/env python3
"""Check actual Settings card edges, not a mock layout (ImageMagick runtime drill).

The page is measured, not modelled: every group card and every inter-row rule is a
one-pixel neutral line, and all of them must start and end on the same centred
column. Text, controls and the rounded card ring cannot produce a run this long, so
a match is a real shared edge rather than a coincidence of antialiasing.

The rule colour is whatever the palette paints for `hairline()` in the current
theme: `#e5e5e5` on light and a white-alpha composite over the card (`#3c3c3c`) on
dark. Both are neutral, so the detector accepts any mid-grey run instead of
hard-coding one theme's value.
"""
import re
import struct
import subprocess
import sys
from pathlib import Path

# Tokens from crates/holonomy-native/src/design.rs. Change them there first.
RAIL = 208
COLUMN = 640
PAGE_INSET = 32
STATUS_H = 30  # the window footer's rule is full-bleed, not a card edge


def check(path, scale):
    header = Path(path).read_bytes()[:24]
    if header[:8] != b'\x89PNG\r\n\x1a\n':
        raise ValueError('expected PNG screenshot')
    width, height = struct.unpack('>II', header[16:24])
    pixels = subprocess.check_output(['convert', path, '-depth', '8', 'rgb:-'])
    assert len(pixels) == width * height * 3
    rail = RAIL * scale
    column = min(COLUMN * scale, width - rail - 2 * PAGE_INSET * scale)
    # The page centres the column inside the inset content area beside the rail.
    expected_left = rail + (width - rail - column) / 2
    expected_right = expected_left + column
    # A rule is one colour repeated for (almost) the whole column.
    pattern = re.compile(b'(.)(?:\\1){' + str(int(column - 4)).encode() + b',}')
    rules = []
    # Stop above the footer: its one-pixel rule spans the whole content area by
    # design, so it is chrome, not a card edge.
    for y in range(int(80 * scale), height - int((STATUS_H + 1) * scale)):
        row = pixels[y * width * 3:(y + 1) * width * 3]
        for match in pattern.finditer(row):
            value = match.group(1)[0]
            # Neutral mid-grey only: page, card and rail grounds are darker than
            # 0x30, and text is not a single uninterrupted run this long.
            if value < 0x30 or value > 0xF0:
                continue
            left, right = match.start() / 3, match.end() / 3
            if left < rail + PAGE_INSET * scale:
                continue
            rules.append((left, right))
    assert len(rules) >= 3, 'could not identify all Settings card rules'
    for left, right in rules:
        assert abs(left - expected_left) <= 4 * scale and abs(right - expected_right) <= 4 * scale, (
            f'card escaped shared column: {(left, right)} != {(expected_left, expected_right)}')
    print(f'HOLONOMY_SETTINGS_GEOMETRY rules={len(rules)} column_aligned=true')


if __name__ == '__main__':
    check(sys.argv[1], float(sys.argv[2]))
