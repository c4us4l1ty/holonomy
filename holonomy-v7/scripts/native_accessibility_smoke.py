#!/usr/bin/env python3
"""Exercise GPUI's Linux AT-SPI bridge through an actual desktop accessibility tree.

Run inside a D-Bus session and an X11 display with at-spi2-core, python3-pyatspi,
and xdotool installed. This is an integration smoke, not a screen-reader usability
or announcement-timing qualification.
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
import time
from pathlib import Path

READY_MARKER = "HOLONOMY_NATIVE_INPUT_READY"
EXPECTED_INITIAL_TEXT = "A🙂e\u0301Z"
EXPECTED_UPDATED_TEXT = EXPECTED_INITIAL_TEXT + "q"
EXPECTED_MULTILINE_TEXT = EXPECTED_UPDATED_TEXT + "\n"
ACCESSIBILITY_LIMIT_PREFIX = "x" * (4 * 1024 - 1)
EDITOR_NAME = "Markdown source editor"


def utf16_len(text: str) -> int:
    return len(text.encode("utf-16-le")) // 2


def descendants(node):
    yield node
    try:
        count = node.childCount
    except Exception:
        return
    for index in range(count):
        try:
            child = node.getChildAtIndex(index)
        except Exception:
            continue
        if child is not None:
            yield from descendants(child)


def node_text(node) -> str:
    values = []
    try:
        values.append(str(node.name or ""))
    except Exception:
        pass
    try:
        text = node.queryText()
        values.append(str(text.getText(0, -1) or ""))
    except Exception:
        pass
    try:
        value = node.queryValue()
        values.append(str(value.currentValue))
    except Exception:
        pass
    return "\n".join(values)


def find_editor(pyatspi):
    desktop = pyatspi.Registry.getDesktop(0)
    for node in descendants(desktop):
        try:
            if node.name == EDITOR_NAME:
                return node
        except Exception:
            continue
    return None


def collect_tree(pyatspi):
    desktop = pyatspi.Registry.getDesktop(0)
    nodes = list(descendants(desktop))
    return [(node, node_text(node)) for node in nodes]


def text_selection_state(editor):
    text = editor.queryText()
    count = text.getNSelections()
    selection = text.getSelection(0) if count else None
    offsets = tuple(selection[:2]) if selection is not None else None
    return count, offsets, text.caretOffset


def wait_for(predicate, timeout: float, description: str):
    deadline = time.monotonic() + timeout
    last_error = None
    while time.monotonic() < deadline:
        try:
            value = predicate()
            if value:
                return value
        except Exception as error:  # Accessibility services can restart during startup.
            last_error = error
        time.sleep(0.2)
    suffix = f" (last error: {last_error})" if last_error else ""
    raise RuntimeError(f"timed out waiting for {description}{suffix}")


def main() -> int:
    if len(sys.argv) not in (3, 4):
        raise SystemExit("usage: native_accessibility_smoke.py APP_BINARY APP_LOG [limit]")
    binary = str(Path(sys.argv[1]).resolve())
    log_path = Path(sys.argv[2]).resolve()
    mode = sys.argv[3] if len(sys.argv) == 4 else "normal"
    if mode not in {"normal", "limit"}:
        raise SystemExit(f"unknown accessibility smoke mode: {mode}")
    app_env = os.environ.copy()
    app_env["HOLONOMY_NATIVE_INPUT_SMOKE"] = "1"
    if mode == "limit":
        app_env["HOLONOMY_NATIVE_ACCESSIBILITY_LIMIT_SMOKE"] = "1"

    with log_path.open("w", encoding="utf-8") as app_log:
        app = subprocess.Popen([binary], env=app_env, stdout=app_log, stderr=subprocess.STDOUT)
        try:
            wait_for(
                lambda: READY_MARKER in log_path.read_text(encoding="utf-8", errors="replace"),
                20,
                "native GPUI window readiness",
            )

            import pyatspi

            # AccessKit's Unix adapter intentionally exports its tree only when
            # the AT-SPI status service reports an active screen reader. Toggle
            # that status in this private dbus-run-session to exercise the real
            # accessibility bus without launching a full desktop screen reader.
            time.sleep(1)
            subprocess.run(
                [
                    "dbus-send",
                    "--session",
                    "--print-reply",
                    "--dest=org.a11y.Bus",
                    "/org/a11y/bus",
                    "org.freedesktop.DBus.Properties.Set",
                    "string:org.a11y.Status",
                    "string:IsEnabled",
                    "variant:boolean:true",
                ],
                check=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )

            window_id = subprocess.check_output(
                ["xdotool", "search", "--onlyvisible", "--name", "Holonomy Native Input Smoke"],
                text=True,
            ).splitlines()[0]
            subprocess.run(["xdotool", "windowfocus", "--sync", window_id], check=True)

            editor = wait_for(lambda: find_editor(pyatspi), 25, "AT-SPI TextInput with its stable label")
            role = editor.getRoleName().lower()
            if "text" not in role and "entry" not in role:
                raise AssertionError(f"editor has unexpected AT-SPI role {role!r}")

            # Click the editor where the accessibility tree says it is, rather
            # than at a hard-coded offset: the shell has a toolbar above the
            # editor, so a fixed point silently lands on a button and the editor
            # never takes focus. Resolve the node's own extents instead.
            extents = editor.queryComponent().getExtents(pyatspi.DESKTOP_COORDS)
            if extents.width <= 0 or extents.height <= 0:
                raise AssertionError(
                    f"AT-SPI editor node reports empty extents {extents.width}x{extents.height}"
                )
            click_x = extents.x + extents.width // 2
            click_y = extents.y + extents.height // 2
            subprocess.run(["xdotool", "mousemove", "--sync", str(click_x), str(click_y)], check=True)
            subprocess.run(["xdotool", "click", "1"], check=True)

            wait_for(
                lambda: editor.getState().contains(pyatspi.STATE_FOCUSED),
                10,
                f"AT-SPI editor focus (clicked {click_x},{click_y} inside {extents.width}x{extents.height})",
            )

            initial_tree = collect_tree(pyatspi)
            initial_marker = (
                ACCESSIBILITY_LIMIT_PREFIX[:32] if mode == "limit" else EXPECTED_INITIAL_TEXT
            )
            initial_matches = [text for _, text in initial_tree if initial_marker in text]
            if not initial_matches:
                raise AssertionError("AT-SPI tree does not expose the current bounded TextRun value")

            if mode == "limit":
                subprocess.run(["xdotool", "key", "--clearmodifiers", "End"], check=True)
                wait_for(
                    lambda: text_selection_state(editor)
                    == (0, None, len(ACCESSIBILITY_LIMIT_PREFIX)),
                    5,
                    "caret at the end of the AT-SPI limit fixture",
                )
                initial_value = editor.queryText().getText(0, -1)
                if initial_value != ACCESSIBILITY_LIMIT_PREFIX:
                    raise AssertionError(
                        f"AT-SPI limit fixture has unexpected initial text length {len(initial_value)}"
                    )
                accepted_value = ACCESSIBILITY_LIMIT_PREFIX + "q"
                subprocess.run(
                    ["xdotool", "type", "--clearmodifiers", "q"],
                    check=True,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.PIPE,
                    text=True,
                )
                wait_for(
                    lambda: editor.queryText().getText(0, -1) == accepted_value,
                    10,
                    "AT-SPI value update to the 4 KiB editor limit",
                )
                # Observe input delivery and the draft independently of AT-SPI.
                # End is a synchronization marker: the app logs its draft and
                # caret *before* handling this subsequent key. Only lengths and
                # offsets are logged, never document content.
                before = log_path.stat().st_size
                subprocess.run(
                    ["xdotool", "type", "--clearmodifiers", "z"],
                    check=True,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.PIPE,
                    text=True,
                )

                def new_log():
                    with log_path.open("r", encoding="utf-8", errors="replace") as log:
                        log.seek(before)
                        return log.read()

                wait_for(
                    lambda: "HOLONOMY_BOUNDARY_KEY_DELIVERED" in new_log()
                    or "HOLONOMY_BOUNDARY_INPUT_CALLBACK" in new_log(),
                    10,
                    "native input delivery after z",
                )
                # Give any text-input callback time to follow the key event;
                # this is a bounded integration observation, not an IME timing proof.
                time.sleep(0.5)
                subprocess.run(["xdotool", "key", "--clearmodifiers", "End"], check=True)
                snapshot = wait_for(
                    lambda: re.search(
                        r"HOLONOMY_BOUNDARY_SNAPSHOT bytes=(\d+) utf16=(\d+) "
                        r"selection=(\d+)\.\.(\d+)",
                        new_log(),
                    ),
                    10,
                    "post-input draft snapshot before End navigation",
                )
                length, utf16, start, end = map(int, snapshot.groups())
                if (length, utf16, start, end) == (4096, 4096, 4096, 4096):
                    outcome = "unchanged"
                    expected_value = accepted_value
                elif (length, utf16, start, end) == (4097, 4097, 4097, 4097):
                    outcome = "inserted"
                    expected_value = (accepted_value + "z")[-4096:]
                else:
                    raise AssertionError(
                        f"unexpected draft/caret after native input: "
                        f"{length=} {utf16=} {start=} {end=}"
                    )
                wait_for(
                    lambda: editor.queryText().getText(0, -1) == expected_value,
                    10,
                    "AT-SPI value matching the observed draft window",
                )
                print(
                    f"::notice title=Native boundary observation::draft={outcome}, "
                    f"bytes={length}, caret={start}..{end}; "
                    "AT-SPI value matches the bounded window"
                )
                return 0

            subprocess.run(["xdotool", "key", "--clearmodifiers", "End"], check=True)
            wait_for(
                lambda: text_selection_state(editor) == (0, None, len(EXPECTED_INITIAL_TEXT)),
                5,
                "native caret placement at the initial text end",
            )

            subprocess.run(
                ["xdotool", "type", "--clearmodifiers", "q"],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                text=True,
            )
            # The shell's marker reports counts and the selection, not the text
            # itself — deliberately, so an app log never carries document
            # content. Wait on the UTF-16 length changing, and let the AT-SPI
            # value checks below be the assertion about the actual characters.
            updated_utf16 = utf16_len(EXPECTED_UPDATED_TEXT)
            wait_for(
                lambda: f"utf16={updated_utf16} " in log_path.read_text(
                    encoding="utf-8", errors="replace"
                ),
                10,
                f"native text edit marker (utf16={updated_utf16})",
            )
            updated_matches = wait_for(
                lambda: [
                    text
                    for _, text in collect_tree(pyatspi)
                    if EXPECTED_UPDATED_TEXT in text
                ],
                10,
                "AT-SPI TextRun value update after native editing",
            )
            # The shell converts its internal UTF-16 offsets to AccessKit
            # *character* indices before exposing them, so AT-SPI reports code
            # points: the fixture's 🙂 counts once here, not twice.
            end_offset = len(EXPECTED_UPDATED_TEXT)
            subprocess.run(["xdotool", "key", "--clearmodifiers", "Left"], check=True)
            wait_for(
                lambda: text_selection_state(editor) == (0, None, end_offset - 1),
                5,
                "AT-SPI caret movement before the final grapheme",
            )
            subprocess.run(["xdotool", "key", "--clearmodifiers", "Shift+Left"], check=True)
            reversed_selection = wait_for(
                lambda: (
                    state
                    if (state := text_selection_state(editor)) == (1, (end_offset - 2, end_offset - 1), end_offset - 2)
                    else None
                ),
                5,
                "AT-SPI reversed native text selection",
            )

            subprocess.run(["xdotool", "key", "--clearmodifiers", "Home"], check=True)
            wait_for(
                lambda: text_selection_state(editor) == (0, None, 0),
                5,
                "native caret placement at the text start",
            )
            subprocess.run(["xdotool", "key", "--clearmodifiers", "Shift+Right"], check=True)
            forward_selection = wait_for(
                lambda: (
                    state
                    if (state := text_selection_state(editor)) == (1, (0, 1), 1)
                    else None
                ),
                5,
                "AT-SPI forward native text selection",
            )

            subprocess.run(["xdotool", "key", "--clearmodifiers", "End"], check=True)
            wait_for(
                lambda: text_selection_state(editor) == (0, None, end_offset),
                5,
                "native caret placement before the multiline edit",
            )
            subprocess.run(["xdotool", "key", "--clearmodifiers", "Return"], check=True)
            wait_for(
                lambda: editor.queryText().getText(0, -1) == EXPECTED_MULTILINE_TEXT,
                10,
                "AT-SPI multiline text update",
            )
            multiline_tree = collect_tree(pyatspi)
            if not any(EXPECTED_MULTILINE_TEXT in value for _, value in multiline_tree):
                raise AssertionError("AT-SPI tree does not preserve the native multiline value")

            subprocess.run(["xdotool", "key", "--clearmodifiers", "BackSpace"], check=True)
            wait_for(
                lambda: editor.queryText().getText(0, -1) == EXPECTED_UPDATED_TEXT,
                10,
                "AT-SPI backward deletion of the final newline",
            )
            subprocess.run(["xdotool", "key", "--clearmodifiers", "Home"], check=True)
            wait_for(
                lambda: text_selection_state(editor) == (0, None, 0),
                5,
                "native caret placement before forward deletion",
            )
            subprocess.run(["xdotool", "key", "--clearmodifiers", "Delete"], check=True)
            wait_for(
                lambda: editor.queryText().getText(0, -1) == EXPECTED_UPDATED_TEXT[1:],
                10,
                "AT-SPI forward deletion of the first grapheme",
            )

            print(
                "PASS: AT-SPI exposes focused text editing, forward/reversed selection, multiline edits, and backward/forward deletion"
            )
            print(
                f"AT-SPI role: {role}; matching value nodes: "
                f"{len(initial_matches)}/{len(updated_matches)}; "
                f"selection states: {reversed_selection}/{forward_selection}"
            )
            return 0
        except Exception:
            try:
                print("--- AT-SPI desktop snapshot ---", file=sys.stderr)
                for node, _ in collect_tree(pyatspi):
                    try:
                        state = node.getState()
                        focused = state.contains(pyatspi.STATE_FOCUSED)
                        focusable = state.contains(pyatspi.STATE_FOCUSABLE)
                        print(
                            f"{node.getRoleName()!s}: {node.name!r} focused={focused} focusable={focusable}",
                            file=sys.stderr,
                        )
                    except Exception:
                        continue
            except Exception as diagnostic_error:
                print(f"Could not snapshot AT-SPI tree: {diagnostic_error}", file=sys.stderr)
            print("--- GPUI app log ---", file=sys.stderr)
            print(log_path.read_text(encoding="utf-8", errors="replace")[-12000:], file=sys.stderr)
            raise
        finally:
            app.terminate()
            try:
                app.wait(timeout=5)
            except subprocess.TimeoutExpired:
                app.kill()
                app.wait(timeout=5)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"FAIL: native Linux accessibility smoke: {error}", file=sys.stderr)
        raise
