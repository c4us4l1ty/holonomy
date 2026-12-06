#!/usr/bin/env python3
"""Exercise GPUI's Linux AT-SPI bridge through an actual desktop accessibility tree.

Run inside a D-Bus session and an X11 display with at-spi2-core, python3-pyatspi,
and xdotool installed. This is an integration smoke, not a screen-reader usability
or announcement-timing qualification.
"""

from __future__ import annotations

import os
import subprocess
import sys
import time
from pathlib import Path

READY_MARKER = "HOLONOMY_NATIVE_INPUT_READY"
EXPECTED_INITIAL_TEXT = "A🙂e\u0301Z"
EXPECTED_UPDATED_TEXT = EXPECTED_INITIAL_TEXT + "q"
EDITOR_NAME = "Markdown source editor"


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
    if len(sys.argv) != 3:
        raise SystemExit("usage: native_accessibility_smoke.py APP_BINARY APP_LOG")
    binary = str(Path(sys.argv[1]).resolve())
    log_path = Path(sys.argv[2]).resolve()
    app_env = os.environ.copy()
    app_env["HOLONOMY_NATIVE_INPUT_SMOKE"] = "1"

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
            subprocess.run(
                ["xdotool", "mousemove", "--window", window_id, "500", "340", "click", "1"],
                check=True,
            )

            editor = wait_for(lambda: find_editor(pyatspi), 25, "AT-SPI TextInput with its stable label")
            role = editor.getRoleName().lower()
            if "text" not in role and "entry" not in role:
                raise AssertionError(f"editor has unexpected AT-SPI role {role!r}")
            try:
                focused = editor.getState().contains(pyatspi.STATE_FOCUSED)
            except Exception:
                focused = False
            if not focused:
                raise AssertionError("AT-SPI editor node is not exposed as focused")

            initial_tree = collect_tree(pyatspi)
            initial_matches = [text for _, text in initial_tree if EXPECTED_INITIAL_TEXT in text]
            if not initial_matches:
                raise AssertionError("AT-SPI tree does not expose the current bounded TextRun value")

            subprocess.run(
                ["xdotool", "type", "--clearmodifiers", "q"],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                text=True,
            )
            wait_for(
                lambda: f"HOLONOMY_NATIVE_TEXT={EXPECTED_UPDATED_TEXT}" in log_path.read_text(
                    encoding="utf-8", errors="replace"
                ),
                10,
                "native text edit marker",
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
            print(
                "PASS: Linux AT-SPI exposes the focused labeled text editor and reflects a native text edit"
            )
            print(f"AT-SPI role: {role}; matching initial/update nodes: {len(initial_matches)}/{len(updated_matches)}")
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
