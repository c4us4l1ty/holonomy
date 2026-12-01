#!/usr/bin/env python3
"""Check the measured unlock form column, not a modelled one (ImageMagick drill).

The unlock screen is the first thing a user sees, and its two inputs, their labels
and the buttons under them are supposed to share one definite 448 pt column
(`design::FORM_WIDTH`). Nothing in the layout tree proves that: a stray inset, a
percentage child or an auto margin silently narrows the fields while the screenshot
still looks plausible.

So measure the page. The content area is the run of page ground between the rail and
the window edge; the form is centred inside it. For every row of that area, take the
extent of everything that differs from the ground and keep the rows whose extent is
exactly the column width. Text, glyph runs and chrome never produce a run that wide,
so a match is a real control edge. Every kept row must start and end on the same
edges — the drift this gate exists to catch moves one control by a few points and
leaves the rest alone.
"""
import collections
import struct
import subprocess
import sys
from pathlib import Path

# Tokens from crates/holonomy-native/src/design.rs. Change them there first.
FORM_WIDTH = 448
# Antialiasing, an active field's focus ring and rounding all cost a pixel or two.
# A fractional scale costs a little more: the app lays the column out in logical
# points and snaps each edge to the device grid, while this gate derives the
# expected edge from integer screenshot edges, so 150% puts the modelled centre
# ~3 pt away from the painted one. 4 pt is under 1% of the column and still an
# order of magnitude below the alignment this gate exists to catch.
TOLERANCE = 4
# A ground this close to the page is indistinguishable by eye; anything further is
# a control edge.
GROUND_DELTA = 4


def is_ground(row, x, ground):
    at = x * 3
    return (
        abs(row[at] - ground[0]) <= GROUND_DELTA
        and abs(row[at + 1] - ground[1]) <= GROUND_DELTA
        and abs(row[at + 2] - ground[2]) <= GROUND_DELTA
    )


def row_of(pixels, width, y):
    return pixels[y * width * 3:(y + 1) * width * 3]


def page_ground(pixels, width, height):
    """The largest flat area on screen is the page, whether or not a rail is beside it."""
    counts = collections.Counter()
    for y in range(0, height, 7):
        row = row_of(pixels, width, y)
        for x in range(0, width, 7):
            at = x * 3
            counts[(row[at], row[at + 1], row[at + 2])] += 1
    assert counts, 'empty screenshot'
    return counts.most_common(1)[0][0]


def content_bounds(pixels, width, height, ground):
    """The page ground's own outer edges, ignoring whatever is drawn inside them."""
    lefts = collections.Counter()
    rights = collections.Counter()
    for step in range(8, 92, 4):
        y = int(height * step / 100)
        row = row_of(pixels, width, y)
        xs = [x for x in range(width) if is_ground(row, x, ground)]
        if xs:
            lefts[xs[0]] += 1
            rights[xs[-1]] += 1
    assert lefts and rights, 'no page ground found: wrong screenshot?'
    return lefts.most_common(1)[0][0], rights.most_common(1)[0][0]


def check(path, scale):
    header = Path(path).read_bytes()[:24]
    if header[:8] != b'\x89PNG\r\n\x1a\n':
        raise ValueError('expected PNG screenshot')
    width, height = struct.unpack('>II', header[16:24])
    pixels = subprocess.check_output(['convert', path, '-depth', '8', 'rgb:-'])
    assert len(pixels) == width * height * 3
    ground = page_ground(pixels, width, height)
    # The content area sits beside the rail, so the form is centred there and not in
    # the window: measuring the ground's own edges keeps the assertion honest in both
    # the wide and the compact layout.
    content_left, content_right = content_bounds(pixels, width, height, ground)
    content = content_right + 1 - content_left
    form = FORM_WIDTH * scale
    expected_left = content_left + (content - form) / 2
    widths = collections.Counter()
    edges = []
    for y in range(int(height * 0.2), int(height * 0.85)):
        row = row_of(pixels, width, y)
        left = None
        right = None
        for x in range(content_left, content_right + 1):
            if not is_ground(row, x, ground):
                if left is None:
                    left = x
                right = x
        if left is None:
            continue
        widths[right + 1 - left] += 1
        if abs((right + 1 - left) - form) <= TOLERANCE * scale:
            edges.append((left, right + 1))
    observed = ', '.join(f'{w}px x{c}' for w, c in widths.most_common(5))
    if len(edges) < 8:
        raise AssertionError(
            f'could not find the two form fields of a {int(form)}px column '
            f'centred at {int(expected_left)}px; row extents were: {observed}')
    for left, right in edges:
        assert abs(left - expected_left) <= TOLERANCE * scale, (
            f'control escaped the form column: left {left} != {int(expected_left)} '
            f'(row extents: {observed})')
        assert abs(right - (expected_left + form)) <= TOLERANCE * scale, (
            f'control escaped the form column: right {right} != '
            f'{int(expected_left + form)} (row extents: {observed})')
    print(
        f'HOLONOMY_UNLOCK_GEOMETRY rows={len(edges)} column={int(form)} '
        f'content={content} left={edges[0][0]} expected={int(expected_left)} '
        f'aligned=true')


if __name__ == '__main__':
    check(sys.argv[1], float(sys.argv[2]))
