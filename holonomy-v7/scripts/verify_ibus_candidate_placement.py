#!/usr/bin/env python3
"""Check that a visible IBus XIM candidate popup follows the app's shaped caret spot."""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path


BOUNDS = re.compile(
    r"HOLONOMY_NATIVE_IME_BOUNDS range=(\d+)\.\.(\d+) "
    r"x=(\d+) y=(\d+) width=(\d+) height=(\d+)"
)
MARKED = re.compile(
    r"(?m)^HOLONOMY_NATIVE_MARKED=(.*?) range=Some\((\d+)\.\.(\d+)\)$"
)
PLACEMENT_TOLERANCE_PIXELS = 96


def command_output(*command: str) -> str:
    result = subprocess.run(command, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        raise RuntimeError(
            f"command failed ({result.returncode}): {command!r}\n{result.stderr.strip()}"
        )
    return result.stdout


def shaped_caret_spot(log: str) -> tuple[int, int, int]:
    marked_matches = MARKED.findall(log)
    if not marked_matches:
        raise RuntimeError("app did not report a non-empty XIM marked-text range")
    marked_text, marked_start, marked_end = marked_matches[-1]
    marked_start = int(marked_start)
    marked_end = int(marked_end)
    if marked_start >= marked_end:
        raise RuntimeError(f"app reported an empty XIM marked range {marked_start}..{marked_end}")
    marked_text_end = len(marked_text.encode("utf-16-le")) // 2
    if marked_end != marked_text_end:
        raise RuntimeError(
            "XIM smoke expects the pinyin composition at the end of the draft; "
            f"marked range ends at {marked_end}, draft ends at {marked_text_end} UTF-16 units"
        )

    bounds_matches = BOUNDS.findall(log)
    if not bounds_matches:
        raise RuntimeError("app did not report shaped caret bounds to the XIM backend")
    bounds_start, bounds_end, x, y, width, height = map(int, bounds_matches[-1])
    if (bounds_start, bounds_end) != (marked_end, marked_end):
        raise RuntimeError(
            "latest shaped bounds do not describe the active XIM caret: "
            f"bounds range={bounds_start}..{bounds_end}, "
            f"expected collapsed caret at {marked_end} after marked text "
            f"{marked_start}..{marked_end}"
        )
    return x + width, y + height, marked_end


def geometry_from_xwininfo(window_id: str) -> tuple[int, int]:
    output = command_output("xwininfo", "-id", window_id)
    x = re.search(r"Absolute upper-left X:\s*(-?\d+)", output)
    y = re.search(r"Absolute upper-left Y:\s*(-?\d+)", output)
    if x is None or y is None:
        raise RuntimeError(f"could not parse xwininfo geometry for window {window_id}:\n{output}")
    return int(x.group(1)), int(y.group(1))


def visible_ibus_windows(app_window: str) -> list[str]:
    window_ids = command_output("xdotool", "search", "--onlyvisible", "--name", ".*").split()
    candidates: list[str] = []
    for window_id in window_ids:
        if window_id == app_window:
            continue
        result = subprocess.run(
            ["xprop", "-id", window_id, "WM_CLASS"],
            capture_output=True,
            text=True,
            check=False,
        )
        if result.returncode == 0 and "ibus" in result.stdout.lower():
            candidates.append(window_id)
    return candidates


def main() -> int:
    if len(sys.argv) != 3:
        print("usage: verify_ibus_candidate_placement.py APP_LOG APP_WINDOW_ID", file=sys.stderr)
        return 2

    log_path = Path(sys.argv[1])
    try:
        log = log_path.read_text(encoding="utf-8", errors="replace")
        caret_x, caret_y, caret_utf16 = shaped_caret_spot(log)

        app_geometry = command_output("xdotool", "getwindowgeometry", "--shell", sys.argv[2])
        app_x_match = re.search(r"(?m)^X=(-?\d+)$", app_geometry)
        app_y_match = re.search(r"(?m)^Y=(-?\d+)$", app_geometry)
        if app_x_match is None or app_y_match is None:
            raise RuntimeError(f"could not parse app window geometry:\n{app_geometry}")
        expected_x = int(app_x_match.group(1)) + caret_x
        expected_y = int(app_y_match.group(1)) + caret_y

        candidates = visible_ibus_windows(sys.argv[2])
        if not candidates:
            tree = subprocess.run(
                ["xwininfo", "-root", "-tree"], capture_output=True, text=True, check=False
            ).stdout
            raise RuntimeError(f"no visible IBus window found; X11 tree:\n{tree}")

        inspected: list[tuple[str, int, int]] = []
        for window_id in candidates:
            x, y = geometry_from_xwininfo(window_id)
            inspected.append((window_id, x, y))
            # Allow modest popup/border offsets, but not stale or unrelated spots.
            if (
                abs(x - expected_x) <= PLACEMENT_TOLERANCE_PIXELS
                and abs(y - expected_y) <= PLACEMENT_TOLERANCE_PIXELS
            ):
                print(
                    "PASS: visible IBus XIM window is near shaped caret spot "
                    f"({expected_x},{expected_y}) for UTF-16 caret {caret_utf16}; "
                    f"popup=({x},{y}), window={window_id}"
                )
                return 0

        raise RuntimeError(
            f"IBus popup(s) are not near shaped caret spot ({expected_x},{expected_y}) "
            f"for UTF-16 caret {caret_utf16}; observed={inspected}"
        )
    except (OSError, RuntimeError, ValueError) as error:
        print(f"FAIL: candidate/caret placement was not qualified: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
