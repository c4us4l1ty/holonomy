#!/usr/bin/env python3
"""Check that Settings → About paints the real app icon, not the tinted mark.

The requirement is visual, so it is measured on a real screenshot from the X11
drill rather than asserted from source. The rest of the window is a neutral grey
shell — rail, cards, text, one black primary button — so a strongly saturated
pixel can only come from the paper-collage artwork in `icon.svg`.

Failures this catches:
  * `img()` silently rendering nothing, which is how this page shipped a flat mark;
  * the icon collapsing back to a tinted single-colour glyph (saturation vanishes);
  * the icon drifting out of the page column or being drawn at the wrong size.

ImageMagick does the pixel work: the mask is a saturation threshold of the actual
screenshot, so no layout is modelled here beyond the two tokens below.
"""
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

# Tokens from crates/holonomy-native/src/design.rs and the About hero. Change them
# there first.
ICON_PT = 96.0
RAIL = 208
SATURATION = '24%'  # the neutral shell stays under ~5%
MIN_COVERAGE = 0.08  # share of the icon square the collage actually fills


def run(*args):
    return subprocess.check_output([str(a) for a in args])


def mask_of(path, target):
    """Write a 0/255 saturation mask and return (width, height, bytes)."""
    run('convert', path, '-colorspace', 'HSL', '-channel', 'G', '-separate', '+channel',
        '-threshold', SATURATION, '-depth', '8', 'pgm:' + str(target))
    data = Path(target).read_bytes()
    # P5 header: magic, width, height, maxval — each token separated by whitespace.
    fields, offset = [], 0
    while len(fields) < 4:
        # A truncated header must fail the gate, not spin in this loop until the job
        # timeout hides the real message.
        if offset >= len(data):
            raise ValueError('truncated PGM header in the saturation mask')
        while offset < len(data) and data[offset:offset + 1].isspace():
            offset += 1
        if data[offset:offset + 1] == b'#':
            while data[offset:offset + 1] not in (b'\n', b''):
                offset += 1
            continue
        start = offset
        while offset < len(data) and not data[offset:offset + 1].isspace():
            offset += 1
        fields.append(data[start:offset])
    offset += 1  # single whitespace after maxval
    width, height = int(fields[1]), int(fields[2])
    return width, height, data[offset:offset + width * height]


def check(path, scale):
    header = Path(path).read_bytes()[:24]
    if header[:8] != b'\x89PNG\r\n\x1a\n':
        raise ValueError('expected PNG screenshot')
    width, height = struct.unpack('>II', header[16:24])
    with tempfile.TemporaryDirectory(prefix='about-icon-') as temp:
        mask_path = Path(temp) / 'mask.pgm'
        mask_w, mask_h, mask = mask_of(path, mask_path)
        assert (mask_w, mask_h) == (width, height), 'mask does not match the screenshot'
        lit = mask.count(255)
        if lit == 0:
            raise AssertionError(
                'no saturated artwork pixels on About: the app icon did not paint'
            )
        box = run('convert', mask_path, '-trim', '-format', '%wx%h%X%Y', 'info:').decode()
    size, rest = box.strip().split('+', 1)
    box_w, box_h = (int(value) for value in size.split('x'))
    left, top = (int(value) for value in rest.split('+'))
    expected = ICON_PT * scale
    if not (expected * 0.45 <= box_w <= expected * 1.05):
        raise AssertionError(
            f'icon spans {box_w}px wide, expected about {expected:.0f}px at scale {scale}'
        )
    if abs(box_w - box_h) > max(6.0, expected * 0.25):
        raise AssertionError(f'icon is not square: {box_w}x{box_h}')
    coverage = lit / float(box_w * box_h)
    if coverage < MIN_COVERAGE:
        raise AssertionError(
            f'artwork covers {coverage:.1%} of its box: a stray tint, not the collage'
        )
    content_left = RAIL * scale
    centre = left + box_w / 2.0
    expected_centre = content_left + (width - content_left) / 2.0
    if abs(centre - expected_centre) > expected * 0.25:
        raise AssertionError(
            f'icon centre {centre:.0f}px is not the column centre {expected_centre:.0f}px'
        )
    print(
        f'ABOUT ICON ok: {box_w}x{box_h}px artwork at ({left},{top}), '
        f'{coverage:.0%} coverage, centre {centre:.0f}px, scale {scale}'
    )


if __name__ == '__main__':
    if len(sys.argv) != 3:
        sys.exit('usage: test-about-icon.py <screenshot.png> <scale>')
    check(sys.argv[1], float(sys.argv[2]))
