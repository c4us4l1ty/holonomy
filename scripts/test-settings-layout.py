#!/usr/bin/env python3
"""Check actual Settings card edges, not a mock layout (ImageMagick runtime drill)."""
import re
import struct
import subprocess
import sys
from pathlib import Path


def check(path, scale):
    header = Path(path).read_bytes()[:24]
    if header[:8] != b'\x89PNG\r\n\x1a\n':
        raise ValueError('expected PNG screenshot')
    width, height = struct.unpack('>II', header[16:24])
    pixels = subprocess.check_output(['convert', path, '-depth', '8', 'rgb:-'])
    assert len(pixels) == width * height * 3
    column = min(640 * scale, width - (196 + 64) * scale)
    expected_left = (width + 196 * scale - column) / 2
    expected_right = expected_left + column
    # Horizontal card borders / internal rules are long, uninterrupted neutral lines.
    # Text and rounded corners cannot qualify; use both palettes for standalone use.
    rules = []
    for color in (b'\x33\x33\x33', b'\xe5\xe5\xe5'):
        pattern = re.compile(b'(?:' + re.escape(color) + b'){' + str(int(column * 0.8)).encode() + b',}')
        for y in range(int(80 * scale), height):
            row = pixels[y * width * 3:(y + 1) * width * 3]
            for match in pattern.finditer(row):
                left, right = match.start() / 3, match.end() / 3
                if left < 220 * scale:
                    continue
                rules.append((left, right))
    assert len(rules) >= 3, 'could not identify all Settings card rules'
    for left, right in rules:
        assert abs(left - expected_left) <= 4 and abs(right - expected_right) <= 4, (
            f'card escaped shared column: {(left, right)} != {(expected_left, expected_right)}')
    print(f'HOLONOMY_SETTINGS_GEOMETRY rules={len(rules)} column_aligned=true')


if __name__ == '__main__':
    check(sys.argv[1], float(sys.argv[2]))
