#!/usr/bin/env python3
"""Measure the first screen a new user sees: the empty Home.

The empty state shipped with its buttons on top of the last line of the paragraph. Nothing
in the layout tree says so — a wrapping row handed the text one width to measure and another
to paint — so the gate measures the screenshot instead: the paragraph must finish above the
action row with clear space between them, nothing else may be painted on the action row's
rows, the stack must share one centre with the page column, and the selected rail row must
sit the same distance from both rail edges.

Every colour is derived from the screenshot, so the same code passes in light and dark
themes: the page ground is the most common colour, the rail is the band beside it.
"""
import collections
import struct
import subprocess
import sys
from pathlib import Path

# A hover wash, a label and a border are all "not ground".
INK_DELTA = 6
# Different enough from the ground to be a surface rather than antialiasing.
SURFACE_DELTA = 10
# Clear space between the paragraph and the buttons, in points. A button's border and a
# line's descenders each cost a pixel, so this is a floor, not the design value.
MIN_GAP = 8.0
# Centring allowance, in points, for the stack and for the rail row.
CENTRE_TOLERANCE = 3.0
# A surface is at least this wide and this tall; a paragraph line is neither.
MIN_SURFACE_W = 80.0
MIN_SURFACE_H = 20.0
# A button's border, its hover ring and its shadow sit outside the flat fill it paints.
RING_PT = 4.0
# Outside that, a control still owns its border radius and its shadow: only this much ink
# beside a button may belong to the button rather than to something painted behind it.
HALO_PT = 16.0
# A one-row band as wide as a control is a border, not a surface.
BORDER_H = 4


def load(path):
    header = Path(path).read_bytes()[:24]
    if header[:8] != b'\x89PNG\r\n\x1a\n':
        raise ValueError('expected PNG screenshot')
    width, height = struct.unpack('>II', header[16:24])
    pixels = subprocess.check_output(['convert', str(path), '-depth', '8', 'rgb:-'])
    if len(pixels) != width * height * 3:
        raise ValueError('screenshot did not decode to RGB8')
    return pixels, width, height


def at(pixels, width, x, y):
    offset = (y * width + x) * 3
    return pixels[offset], pixels[offset + 1], pixels[offset + 2]


def alike(a, b, tolerance):
    return all(abs(a[i] - b[i]) <= tolerance for i in range(3))


# The last capture's geometry, appended to a failing annotation so one run explains itself.
LAST_GEOMETRY = ''


class NotPainted(Exception):
    """The capture is still a single flat frame: the window has not drawn yet."""


def distinct_colours(pixels, width, height, step=7):
    seen = set()
    for y in range(0, height, step):
        for x in range(0, width, step):
            seen.add(at(pixels, width, x, y))
    return len(seen)


def dominant(pixels, width, height, xs, ys):
    counts = collections.Counter()
    for y in ys:
        for x in xs:
            counts[at(pixels, width, x, y)] += 1
    assert counts, 'empty region'
    return counts.most_common(1)[0][0]


def content_left(pixels, width, height, ground):
    """The first column of page ground: everything to its left is the rail."""
    votes = collections.Counter()
    for y in range(int(height * 0.08), int(height * 0.92), 7):
        for x in range(0, width):
            if alike(at(pixels, width, x, y), ground, 2):
                votes[x] += 1
                break
    assert votes, 'no page ground found: wrong screenshot?'
    return votes.most_common(1)[0][0]


def bands(rows):
    """Group row numbers into contiguous bands."""
    out = []
    for y in sorted(rows):
        if out and y == out[-1][1] + 1:
            out[-1][1] = y
        else:
            out.append([y, y])
    return [tuple(band) for band in out]


def flat_runs(pixels, width, height, x0, x1, background):
    """Runs of one flat colour inside a region, as (y, left, right, colour)."""
    runs = []
    for y in range(int(height * 0.04), int(height * 0.96)):
        start, colour = None, None
        for x in range(x0, x1):
            here = at(pixels, width, x, y)
            if colour is not None and alike(here, colour, 2):
                continue
            if start is not None:
                runs.append((y, start, x - 1, colour))
            if alike(here, background, SURFACE_DELTA):
                start, colour = None, None
            else:
                start, colour = x, here
        if start is not None:
            runs.append((y, start, x1 - 1, colour))
    return runs


def controls(pixels, width, height, x0, x1, background, scale):
    """Every control on a page: a filled button, or the ring of an outlined one.

    Rounded corners make the first and last rows of a control narrower, so a surface's
    extents are the median across its rows rather than any single row's."""
    rows_of = collections.defaultdict(list)
    for y, left, right, colour in flat_runs(pixels, width, height, x0, x1, background):
        if right - left + 1 >= MIN_SURFACE_W * scale:
            rows_of[colour].append((y, left, right))

    rects = []
    edges = collections.defaultdict(list)
    for colour, rows in rows_of.items():
        for top, bottom in bands([row[0] for row in rows]):
            inside = [(left, right) for y, left, right in rows if top <= y <= bottom]
            lefts = sorted(left for left, _ in inside)
            rights = sorted(right for _, right in inside)
            rect = (top, bottom, lefts[len(lefts) // 2], rights[len(rights) // 2])
            if bottom - top + 1 >= MIN_SURFACE_H * scale:
                rects.append(rect)
            elif bottom - top + 1 <= BORDER_H:
                edges[colour].append(rect)

    # An outlined button paints its top and bottom border and nothing in between: pair the
    # two rows that share extents and span a control's height.
    for colour, pair in edges.items():
        for i, first in enumerate(pair):
            for second in pair[i + 1:]:
                if first[1] >= second[0]:
                    continue
                if second[0] - first[1] > 60 * scale:
                    continue
                if abs(first[2] - second[2]) <= 2 and abs(first[3] - second[3]) <= 2:
                    rects.append((first[0], second[1], first[2], first[3]))
    return rects


def describe(left, width, height, ground, found, rects, inked, scale, rail_note):
    """One line of geometry, small enough for an annotation, complete enough to debug by."""
    def box(row):
        return f'{row[0]}-{row[1]}:{row[2]}-{row[3]}'

    def band(bounds):
        rows = [y for y in range(bounds[0], bounds[1] + 1) if y in inked]
        if not rows:
            return f'{bounds[0]}-{bounds[1]}:-'
        x0 = min(inked[y][0] for y in rows)
        x1 = max(inked[y][1] for y in rows)
        return f'{bounds[0]}-{bounds[1]}:{x0}-{x1}'

    bands = ' '.join(band(bounds) for bounds in found[:10])
    return (
        f'capture {width}x{height} scale {scale} ground {ground}; {rail_note}; '
        f'ink {bands}; controls {" ".join(box(row) for row in rects[:16])}'
    )


def check(path, scale):
    pixels, width, height = load(path)
    colours = distinct_colours(pixels, width, height)
    if colours < 4:
        raise NotPainted(
            f'a {width}x{height} capture with {colours} colours is a blank frame, '
            f'not a painted window'
        )
    ground = dominant(pixels, width, height, range(0, width, 5), range(0, height, 5))
    left = content_left(pixels, width, height, ground)
    assert left > 0, (
        f'no rail found: the page ground {ground} reaches x=0 of a {width}x{height} '
        f'capture with {colours} colours'
    )
    content_centre = (left + width) / 2.0

    # The selected rail row, measured first so every failure can quote it.
    rail_bg = dominant(pixels, width, height, range(0, max(1, left - 1), 3), range(0, height, 3))
    rail_rows = [
        row for row in controls(pixels, width, height, 0, left, rail_bg, scale)
        if row[3] - row[2] >= MIN_SURFACE_W * scale
    ]
    if rail_rows:
        extents = collections.Counter((row[2], row[3]) for row in rail_rows)
        (row_left, row_right), _ = extents.most_common(1)[0]
        rail_note = f'rail {left}pt wash {row_left}..{row_right}'
    else:
        rail_note = f'rail {left}pt without a selected row'

    # Everything drawn on the page, banded by row, so text and controls can be separated.
    global LAST_GEOMETRY
    LAST_GEOMETRY = ''
    inked = {}
    for y in range(int(height * 0.04), int(height * 0.96)):
        xs = [
            x for x in range(left, width)
            if not alike(at(pixels, width, x, y), ground, INK_DELTA)
        ]
        if xs:
            inked[y] = (xs[0], xs[-1])
    assert inked, 'nothing drawn on the page: wrong screenshot?'
    found = bands(inked)

    # The page also carries chrome: a search field, view segments, a primary action in the
    # header. The empty state is the row of controls that sits on the page's centre line, a
    # pair rather than a single button, so controls are grouped by the rows they share and
    # the group's span is what must be centred.
    rects = controls(pixels, width, height, left, width, ground, scale)
    LAST_GEOMETRY = describe(left, width, height, ground, found, rects, inked, scale, rail_note)
    assert rects, 'no button on the page: the empty state did not paint'
    groups = []
    for rect in sorted(rects):
        touching = [
            group for group in groups
            if rect[0] <= group[1] + 2 * scale and rect[1] >= group[0] - 2 * scale
        ]
        merged = [rect[0], rect[1], rect[2], rect[3]]
        for group in touching:
            groups.remove(group)
            merged = [
                min(merged[0], group[0]), max(merged[1], group[1]),
                min(merged[2], group[2]), max(merged[3], group[3]),
            ]
        groups.append(merged)
    # The action row is the group that has a paragraph above it. Chrome sits at the top of
    # the page and has nothing above it, so it cannot be mistaken for the empty state even
    # when the stack has drifted off the centre line (which the centring check reports).
    def span_of(band):
        rows_here = [y for y in range(band[0], band[1] + 1) if y in inked]
        return (
            min(inked[y][0] for y in rows_here),
            max(inked[y][1] for y in rows_here),
        )

    def has_paragraph_above(group):
        above = [band for band in found if band[1] <= group[0] - 2]
        if not above:
            return False
        band = above[-1]
        x0, x1 = span_of(band)
        return x1 - x0 >= 100 * scale and band[1] - band[0] + 1 >= 3

    candidates = [group for group in groups if has_paragraph_above(group)]
    assert candidates, 'no action row under a paragraph'
    centred = [
        group for group in candidates
        if abs((group[2] + group[3]) / 2.0 - content_centre) <= CENTRE_TOLERANCE + 5 * scale
    ]
    # The lowest candidate is the stack: chrome never has a paragraph under it, and the empty
    # state is the last thing on the page.
    action = max(centred or candidates, key=lambda group: (group[0], group[3] - group[2]))
    ring = int(RING_PT * scale)
    action_top = action[0] - ring
    action_bottom = action[1] + ring
    action_band = (action_top, action_bottom)

    # Nothing but the controls may share their rows. Text painted behind a button is still
    # visible around it — beside a button, past the end of the row — and that is what the
    # empty state did. Each control owns its width plus a halo for its border and shadow.
    halo = int(HALO_PT * scale)

    def covered(x):
        return any(
            box_left - halo <= x <= box_right + halo
            for _, _, box_left, box_right in rects
        )

    for y in range(action_top, action_bottom + 1):
        if y not in inked:
            continue
        stray = [
            x for x in range(inked[y][0], inked[y][1] + 1)
            if not alike(at(pixels, width, x, y), ground, INK_DELTA) and not covered(x)
        ]
        if stray:
            raise AssertionError(
                f'y={y} x={stray[0]}..{stray[-1]}: something is painted on the action row '
                f'beside the buttons (y={action[0]}..{action[1]}): the stack overlaps'
            )

    above = [band for band in found if band[1] < action_top]
    assert above, 'no title or paragraph above the action row'
    paragraph = above[-1]
    if paragraph[1] + 1 >= action_top:
        raise AssertionError(
            f'the paragraph runs into the action row (text ends y={paragraph[1]}, '
            f'buttons begin y={action_top}): the stack overlaps'
        )
    gap = (action_top - paragraph[1] - 1) / scale
    if gap < MIN_GAP:
        raise AssertionError(
            f'only {gap:.1f}pt between the paragraph and the action row '
            f'(text ends y={paragraph[1]}, buttons begin y={action_top}): cramped'
        )

    def centre_of(band):
        rows_here = [y for y in range(band[0], band[1] + 1) if y in inked]
        assert rows_here, f'band {band} holds no ink'
        x0 = min(inked[y][0] for y in rows_here)
        x1 = max(inked[y][1] for y in rows_here)
        return (x0 + x1) / 2.0, x0, x1

    for band, name in ((above[0], 'title'), (paragraph, 'paragraph'), (action_band, 'action row')):
        centre, x0, x1 = centre_of(band)
        offset = (centre - content_centre) / scale
        if abs(offset) > CENTRE_TOLERANCE:
            raise AssertionError(
                f'{name} centre is {offset:+.1f}pt off the page column: '
                f'{x0}..{x1} on rows {band[0]}..{band[1]} against centre {content_centre:.0f}px'
            )

    assert rail_rows, 'no selected rail row: nothing control-sized in the sidebar'
    inset_left = row_left / scale
    inset_right = (left - 1 - row_right) / scale
    if abs(inset_left - inset_right) > CENTRE_TOLERANCE:
        raise AssertionError(
            f'the rail row sits {inset_left:.1f}pt from the left edge and '
            f'{inset_right:.1f}pt from the right: its wash is not centred'
        )

    print(
        f'HOLONOMY_HOME_EMPTY ok: gap={gap:.1f}pt '
        f'text={paragraph[0]}..{paragraph[1]} actions={action_top}..{action_bottom} '
        f'rail_inset={inset_left:.1f}/{inset_right:.1f}pt rail={left / scale:.0f}pt '
        f'scale={scale}'
    )


if __name__ == '__main__':
    if len(sys.argv) != 3:
        sys.exit('usage: test-home-empty.py <screenshot.png> <scale>')
    try:
        check(sys.argv[1], float(sys.argv[2]))
    except NotPainted as blank:
        # Exit 3 is "capture again later": the drill retries this code only.
        print(f'HOLONOMY_HOME_EMPTY pending: {blank}')
        sys.exit(3)
    except AssertionError as failure:
        # A drill's stdout is only readable to someone signed in to the run. An error
        # annotation is readable from the API, so the measured numbers survive the failure.
        print(f'::error::HOLONOMY_HOME_EMPTY {failure} | {LAST_GEOMETRY}')
        raise
