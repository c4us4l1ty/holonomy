#!/usr/bin/env python3
"""Measure the first screen a new user sees: the empty Home.

The empty state shipped with its buttons on top of the last line of the paragraph. Nothing
in the layout tree said so — a wrapping row handed the text one width to measure and another
to paint — so the gate measures the screenshot instead: the paragraph must finish above the
action row with clear space between them, nothing else may be painted on the action row's
rows, the stack must share one centre with the page column, and the selected rail row must
sit the same distance from both rail edges.

Every colour is derived from the screenshot, so the same code passes in light and dark
themes: the page ground is the most common colour, and a control is the largest single colour
in a band of rows, measured by its own bounding box, which is why a label inside a button
does not hide the button.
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
# A rail row is inset from the rail's own edges; a wash that reaches one of them is a full-width
# block, and "centred" would then be satisfied by zero on both sides.
MIN_RAIL_INSET = 4.0
# A control is at least this wide and this tall; a paragraph line is neither.
MIN_SURFACE_W = 80.0
MIN_SURFACE_H = 20.0
# A control's border, its hover ring and its shadow sit outside the fill it paints.
RING_PT = 4.0

# The last capture's geometry, appended to a failing annotation so one run explains itself.
LAST_GEOMETRY = ''


class NotPainted(Exception):
    """The capture is still a single flat frame: the window has not drawn yet."""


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


def inked_rows(pixels, width, height, x0, x1, background):
    """Every row that carries something, with the first and last inked column.

    The scan runs in from both ends and stops at the first inked column on each side: at 200%
    a capture is 3.5 million pixels, and most of every row is empty."""
    inked = {}
    for y in range(int(height * 0.04), int(height * 0.96)):
        first = None
        for x in range(x0, x1):
            if not alike(at(pixels, width, x, y), background, INK_DELTA):
                first = x
                break
        if first is None:
            continue
        last = first
        for x in range(x1 - 1, first, -1):
            if not alike(at(pixels, width, x, y), background, INK_DELTA):
                last = x
                break
        inked[y] = (first, last)
    return inked


def controls(pixels, width, height, x0, x1, background, scale):
    """Controls on a page or a rail, as (top, bottom, left, right, colour).

    A control is the largest single colour in a band of rows, and it must be big enough to be
    a control rather than a label: a filled button, a segmented track and a selected rail row
    all read that way, while a line of text is too short and a row of chrome is several
    colours with none of them large. Folding the fill's own bounding box out of the band is
    what makes a label inside a button harmless."""
    inked = inked_rows(pixels, width, height, x0, x1, background)
    found = []
    for top, bottom in bands(inked):
        rows = range(top, bottom + 1)
        left = min(inked[y][0] for y in rows)
        right = max(inked[y][1] for y in rows)
        positions = collections.defaultdict(list)
        for y in rows:
            for x in range(left, right + 1):
                colour = at(pixels, width, x, y)
                if not alike(colour, background, SURFACE_DELTA):
                    positions[colour].append((x, y))
        for colour, where in sorted(positions.items(), key=lambda item: -len(item[1])):
            xs = [x for x, _ in where]
            ys = [y for _, y in where]
            wide = max(xs) - min(xs) + 1
            tall = max(ys) - min(ys) + 1
            if wide < MIN_SURFACE_W * scale or tall < MIN_SURFACE_H * scale:
                continue
            filled = len(where) >= MIN_SURFACE_W * MIN_SURFACE_H * scale * scale / 2
            # An outlined button is a border and nothing else: its colour covers two long
            # runs, the top and bottom edges, rather than the whole box.
            per_row = collections.Counter(y for _, y in where)
            wide_rows = [y for y, count in per_row.items() if count >= 0.7 * wide]
            bordered = len(wide_rows) >= 2 and max(wide_rows) - min(wide_rows) >= 0.5 * tall
            if not (filled or bordered):
                continue
            found.append((min(ys), max(ys), min(xs), max(xs), colour))
            break
    return found, inked


def stray_ink(pixels, width, ground, band, extent, fills, scale):
    """The first pixel of the action rows that cannot belong to a control, or None.

    A control explains ink three ways: inside its fill (plus a ring for its border and
    shadow), in a column that is inked through the whole band — a filled button and the two
    sides of an outlined one are both that — and anywhere between two such columns, which is
    the inside of the outlined control. Text painted behind the buttons explains none of them,
    which is how the empty state's paragraph showed up around its action row."""
    top, bottom = band
    rows = list(range(top, bottom + 1))
    left, right = extent
    ring = int(RING_PT * scale)

    acceptable = set()
    for _, _, box_left, box_right, _ in fills:
        acceptable.update(range(box_left - ring, box_right + ring + 1))

    # Rounded corners leave a button's straight sides inked only between them, so the columns
    # that count as structure are the ones inked across the band's middle.
    middle = rows[len(rows) // 5: len(rows) - len(rows) // 5] or rows
    tall = []
    for x in range(left, right + 1):
        if all(
            not alike(at(pixels, width, x, y), ground, INK_DELTA)
            for y in middle
        ):
            tall.append(x)
    pad = int(2 * scale) + 1
    for column in tall:
        acceptable.update(range(column - pad, column + pad + 1))
    for first, second in zip(tall, tall[1:]):
        if 40 * scale <= second - first <= 400 * scale:
            acceptable.update(range(first - pad, second + pad + 1))

    for y in rows:
        for x in range(left, right + 1):
            if x in acceptable:
                continue
            if not alike(at(pixels, width, x, y), ground, INK_DELTA):
                return y, x
    return None


def describe(width, height, ground, found, rects, inked, scale, rail_note):
    """One line of geometry, small enough for an annotation, complete enough to debug by."""
    def band(bounds):
        rows = [y for y in range(bounds[0], bounds[1] + 1) if y in inked]
        if not rows:
            return f'{bounds[0]}-{bounds[1]}:-'
        return (
            f'{bounds[0]}-{bounds[1]}:'
            f'{min(inked[y][0] for y in rows)}-{max(inked[y][1] for y in rows)}'
        )

    geometry = ' '.join(band(bounds) for bounds in found[:10])
    boxes = ' '.join(f'{row[0]}-{row[1]}:{row[2]}-{row[3]}' for row in rects[:16])
    return (
        f'capture {width}x{height} scale {scale} ground {ground}; {rail_note}; '
        f'ink {geometry}; controls {boxes}'
    )


def check(path, scale, rail_only=False):
    global LAST_GEOMETRY
    pixels, width, height = load(path)
    colours = distinct_colours(pixels, width, height)
    if colours < 2:
        flat = collections.Counter(
            at(pixels, width, x, y)
            for x in range(0, width, 7)
            for y in range(0, height, 7)
        ).most_common(1)[0][0]
        raise NotPainted(
            f'{path} is a {width}x{height} frame of one colour rgb{flat}: '
            f'the window has not painted'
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
    rail_rows, _ = controls(pixels, width, height, 0, left, rail_bg, scale)
    if rail_rows:
        extents = collections.Counter((row[2], row[3]) for row in rail_rows)
        (row_left, row_right), _ = extents.most_common(1)[0]
        rail_note = f'rail {left}pt wash {row_left}..{row_right}'
    else:
        rail_note = f'rail {left}pt without a control-sized row'
    LAST_GEOMETRY = f'capture {width}x{height} scale {scale} ground {ground}; {rail_note}'

    if rail_only:
        assert rail_rows, 'no selected rail row: nothing control-sized in the sidebar'
        rail_check(rail_rows, left, scale, report=True)
        return

    rects, inked = controls(pixels, width, height, left, width, ground, scale)
    found = bands(inked)
    LAST_GEOMETRY = describe(width, height, ground, found, rects, inked, scale, rail_note)
    assert rects, 'no control on the page: the empty state did not paint'

    # The page also carries chrome: a search field, view segments, a primary action in the
    # header. Controls are grouped by the rows they share, and the action row is the group
    # with a paragraph above it — chrome sits at the top of the page with nothing above it.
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

    def span_of(bounds):
        rows = [y for y in range(bounds[0], bounds[1] + 1) if y in inked]
        return (
            min(inked[y][0] for y in rows),
            max(inked[y][1] for y in rows),
        )

    def has_paragraph_above(group):
        above = [bounds for bounds in found if bounds[1] <= group[0] - 2]
        if not above:
            return False
        band = above[-1]
        x0, x1 = span_of(band)
        return x1 - x0 >= 100 * scale and band[1] - band[0] + 1 >= 3

    candidates = [group for group in groups if has_paragraph_above(group)]
    assert candidates, 'no action row under a paragraph: the empty state is not on screen'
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

    # Nothing but the controls may share their rows: text painted behind a button is still
    # visible around it, and that is what the empty state did.
    rows_here = [y for y in range(action[0], action[1] + 1) if y in inked]
    extent = (
        min(inked[y][0] for y in rows_here),
        max(inked[y][1] for y in rows_here),
    )
    stray = stray_ink(pixels, width, ground, (action[0], action[1]), extent, rects, scale)
    if stray is not None:
        y, x = stray
        raise AssertionError(
            f'y={y} x={x}: something is painted on the action rows (y={action[0]}'
            f'..{action[1]}) that no control explains: the stack overlaps'
        )

    above = [bounds for bounds in found if bounds[1] < action_top]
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

    for band, name in ((above[0], 'title'), (paragraph, 'paragraph'), (action_band, 'action row')):
        x0, x1 = span_of(band)
        offset = ((x0 + x1) / 2.0 - content_centre) / scale
        if abs(offset) > CENTRE_TOLERANCE:
            raise AssertionError(
                f'{name} centre is {offset:+.1f}pt off the page column: {x0}..{x1} on rows '
                f'{band[0]}..{band[1]} against centre {content_centre:.0f}px'
            )

    assert rail_rows, 'no selected rail row: nothing control-sized in the sidebar'
    inset_left, inset_right = rail_check(rail_rows, left, scale)

    print(
        f'HOLONOMY_HOME_EMPTY ok: gap={gap:.1f}pt '
        f'text={paragraph[0]}..{paragraph[1]} actions={action_top}..{action_bottom} '
        f'rail_inset={inset_left:.1f}/{inset_right:.1f}pt rail={left / scale:.0f}pt '
        f'scale={scale}'
    )


def rail_insets(rail_rows, left, scale):
    """Every control-sized row's insets from the two edges of the rail.

    Not only the most common one: with that, the same frame passes or fails depending on the
    order its rows happen to be scanned in, and one off-centre row is what this measures for.
    """
    for row_left, row_right in sorted({(row[2], row[3]) for row in rail_rows}):
        inset_left = row_left / scale
        inset_right = (left - 1 - row_right) / scale
        if abs(inset_left - inset_right) > CENTRE_TOLERANCE:
            raise AssertionError(
                f'the rail row at x={row_left}..{row_right} sits {inset_left:.1f}pt from the '
                f'left edge of the rail and {inset_right:.1f}pt from the right: its wash is '
                f'not centred'
            )
        if min(inset_left, inset_right) < MIN_RAIL_INSET:
            raise AssertionError(
                f'the rail row at x={row_left}..{row_right} reaches '
                f'{min(inset_left, inset_right):.1f}pt from a rail edge: a row sits inside the '
                f'rail, not across it'
            )
    extents = collections.Counter((row[2], row[3]) for row in rail_rows)
    (row_left, row_right), _ = extents.most_common(1)[0]
    return row_left / scale, (left - 1 - row_right) / scale


def rail_check(rail_rows, left, scale, report=False):
    """The selected row's wash, measured from the two edges of the rail."""
    inset_left, inset_right = rail_insets(rail_rows, left, scale)
    if report:
        print(
            f'HOLONOMY_HOME_EMPTY rail ok: inset={inset_left:.1f}/{inset_right:.1f}pt '
            f'rail={left / scale:.0f}pt scale={scale}'
        )
    return inset_left, inset_right


if __name__ == '__main__':
    arguments = [argument for argument in sys.argv[1:] if argument != '--rail']
    if len(arguments) != 2:
        sys.exit('usage: test-home-empty.py <screenshot.png> <scale> [--rail]')
    try:
        check(arguments[0], float(arguments[1]), rail_only='--rail' in sys.argv)
    except NotPainted as blank:
        # Exit 3 is "capture again later": the drill retries only this status.
        print(f'::error::HOLONOMY_HOME_EMPTY not painted | {blank}')
        print(f'HOLONOMY_HOME_EMPTY pending: {blank}')
        sys.exit(3)
    except AssertionError as failure:
        # A drill's stdout is only readable to someone signed in to the run. An error
        # annotation is readable from the API, so the measured numbers survive the failure.
        print(f'::error::HOLONOMY_HOME_EMPTY {failure} | {LAST_GEOMETRY}')
        raise
