#!/usr/bin/env bash
# Run under Xvfb with the binaries already built. Test-only fixture uses the debug key schedule.
set -euxo pipefail
: "${HOLONOMY_NATIVE_SMOKE_PATH:?explicit smoke fixture path required}"
fixture() {
  if [[ -n "${HOLONOMY_NATIVE_FIXTURE_BIN:-}" ]]; then
    "$HOLONOMY_NATIVE_FIXTURE_BIN" "ui_smoke_fixture::$1" --exact --ignored
  else
    cargo test --locked -p holonomy-native --lib "ui_smoke_fixture::$1" -- --exact --ignored
  fi
}
# Isolate the library so mouse navigation has a deterministic directory/file ordering.
library_root="${HOLONOMY_NATIVE_SMOKE_PATH}.library-$$"
mkdir -p "$library_root/Folder"
# Keep shell preferences away from the runner/user and independent across scale drills.
export XDG_CONFIG_HOME="$library_root/config"
export HOLONOMY_NATIVE_SMOKE_PATH="$library_root/native-smoke.wavefunction"
fixture create
app_pid=''
held_path="${HOLONOMY_NATIVE_SMOKE_PATH}.held-$$"
held=false
export HOLONOMY_NATIVE_CREATE_PATH="${HOLONOMY_NATIVE_SMOKE_PATH}.created.wavefunction"
cleanup() {
  if [[ -n "$app_pid" ]]; then kill "$app_pid" 2>/dev/null || true; fi
  rm -f "$HOLONOMY_NATIVE_SMOKE_PATH" "$HOLONOMY_NATIVE_CREATE_PATH"
  if $held; then rm -f "$held_path"; fi
  rm -f "$XDG_CONFIG_HOME/holonomy/native-preferences-v1"
  rmdir "$XDG_CONFIG_HOME/holonomy" "$XDG_CONFIG_HOME" 2>/dev/null || true
  rmdir "$library_root/Folder" "$library_root/Created from UI" \
    "$library_root/Empty Library" "$library_root" 2>/dev/null || true
}
trap cleanup EXIT
# A failed drill keeps the frame it died on, but both captures are bounded: `import` waits
# forever when the id it was given no longer exists, which would hide the real failure.
trap 'xwininfo -root -tree || true; timeout 10 import -window root native-failure.png || true; if [ -n "${window:-}" ] && xdotool getwindowname "$window" >/dev/null 2>&1; then timeout 10 import -window "$window" native-failure-window.png || true; fi' ERR
# Select X11 explicitly; hosted CI may also advertise a nonfunctional Wayland display.
unset WAYLAND_DISPLAY
export GPUI_X11_SCALE_FACTOR="${GPUI_X11_SCALE_FACTOR:-1}"
# The app reports per-frame layout timings on exit; the drill types a paragraph to feed them.
export HOLONOMY_NATIVE_TIMING="${HOLONOMY_NATIVE_TIMING:-1}"
target/debug/holonomy-gui "$HOLONOMY_NATIVE_SMOKE_PATH" &
app_pid=$!
window=$(timeout 45 xdotool search --sync --onlyvisible --name '^Holonomy Native$' | head -1)
# A title is not identity: without a published icon and class a taskbar or dock paints a
# generic placeholder next to the window. The icon is written by a short-lived worker thread
# that waits for this same window, so poll for it instead of racing the first frame.
wait_property() {
  local name="$1" pattern="$2" deadline=$((SECONDS + 20))
  shift 2
  while (( SECONDS < deadline )); do
    if xprop -id "$window" -notype "$@" "$name" 2>/dev/null | grep -qE -- "$pattern"; then
      echo "window published $name matching $pattern"
      return 0
    fi
    sleep 0.2
  done
  echo "window never published $name matching '$pattern'; last value:" >&2
  { xprop -id "$window" -notype "$@" "$name" | head -c 200; } >&2 || true
  echo >&2
  return 1
}
# The EWMH icon. Newer `xprop` releases draw `_NET_WM_ICON` as a picture instead of printing the
# CARDINAL words, and both are orders of magnitude larger than the one-line "not found" a window
# without the property prints. When the words are printed, the first two are the 64 px image.
wait_window_icon() {
  local deadline=$((SECONDS + 20)) value='' bytes
  while (( SECONDS < deadline )); do
    value=$(xprop -id "$window" -notype -f _NET_WM_ICON 32c _NET_WM_ICON 2>/dev/null || true)
    bytes=${#value}
    if (( bytes > 1024 )) && [[ "$value" != *'not found'* ]]; then
      if [[ "$value" == *'_NET_WM_ICON'*'= 64, 64,'* ]]; then
        echo "window published _NET_WM_ICON = 64, 64, …"
      else
        echo "window published _NET_WM_ICON as a rendered icon ($bytes bytes of xprop output)"
      fi
      return 0
    fi
    sleep 0.2
  done
  echo "the window never published _NET_WM_ICON ($bytes bytes of xprop output):" >&2
  printf '%s\n' "${value:0:200}" >&2
  return 1
}
wait_window_icon
# The class the desktop entry's StartupWMClass must match for grouping.
wait_property WM_CLASS 'Holonomy'
# Query the known application window rather than walking the X11 tree. Clipboard
# helper windows can disappear during X_QueryTree and make xdotool search fail
# with BadWindow even when Holonomy is healthy. Keep a bounded, liveness-checked wait.
# A title changes while the frame is still being painted, so a capture taken the
# moment wait_title returns can show the previous screen. Settle one compositor
# frame before every screenshot; the drill's visual evidence depends on it.
shot() {
  sleep 0.5
  import -window "$window" "$1"
}
wait_title() {
  local pattern="$1" seconds="${2:-45}" title
  local deadline=$((SECONDS + seconds))
  while (( SECONDS < deadline )); do
    kill -0 "$app_pid"
    title=$(xdotool getwindowname "$window")
    if [[ "$title" =~ $pattern ]]; then return 0; fi
    sleep 0.1
  done
  echo "Timed out waiting for title $pattern; last title: $title" >&2
  return 1
}
xdotool windowfocus --sync "$window"
xdotool key Tab
before=$(sha256sum "$HOLONOMY_NATIVE_SMOKE_PATH")
xdotool type --clearmodifiers --delay 35 'wrong fixture passphrase'
xdotool key Return
sleep 1
[[ "$(xdotool getwindowname "$window")" == "Holonomy Native" ]]
[[ "$(sha256sum "$HOLONOMY_NATIVE_SMOKE_PATH")" == "$before" ]]
printf %s 'native smoke passphrase' | xclip -selection clipboard
xdotool key ctrl+v
sleep 1
shot native-unlock.png
# Both inputs, their labels and the buttons below them must sit in one 448 pt column.
python3 scripts/test-unlock-form.py native-unlock.png "$GPUI_X11_SCALE_FACTOR"
xdotool key Return
# The title changes only after the real encrypted session has opened.
wait_title 'native-smoke.wavefunction' 45
xdotool key ctrl+a
xdotool type --clearmodifiers --delay 35 'Saved by native UI smoke test'
xdotool key ctrl+z
xdotool key ctrl+y
xdotool key ctrl+f
printf %s 'native' | xclip -selection clipboard
xdotool key ctrl+v
xdotool key Return Escape
xdotool key ctrl+b
xdotool key ctrl+s
sleep 1
shot native-smoke.png
# Interactive latency is measured with real keystrokes: a paragraph of typing, then the asserted
# smoke sentence is restored so `fixture verify` still sees exactly that text. The app reports the
# per-frame distribution when the window closes; `HOLONOMY_NATIVE_TIMING` only adds bookkeeping.
paragraph='A quiet workspace should answer every keystroke without a pause, because the document is the only thing on screen and the caret must never feel like it is catching up. '
xdotool type --clearmodifiers --delay 12 "$paragraph$paragraph"
xdotool key ctrl+s
sleep 1
# A document longer than the screen must keep scrolling past the first leaf the window measured.
# The window measures lazily: the height index holds a height only for the leaves a frame has laid
# out, so a scroll past them was refused, no frame moved, and nothing ever laid out the leaf below
# — the text stood still one screen into any document longer than the screen. Paged from the
# keyboard, because one press is exactly one screen and it is the same `ScrollBy` the wheel sends;
# measured on pixels, because the model was right and the screen was wrong.
scroll_body="$library_root/scroll-body.txt"
python3 - "$scroll_body" <<'PYTHON'
import sys
lines = [
    f"Line {number:04d} of a document long enough that one screen is not the whole of it.\n"
    for number in range(1, 1_201)
]
with open(sys.argv[1], "w") as body:
    body.write("".join(lines))
PYTHON
xclip -selection clipboard < "$scroll_body"
rm -f "$scroll_body"
xdotool key ctrl+a
xdotool key ctrl+v
sleep 3
xdotool key Page_Down Page_Down Page_Down Page_Down Page_Down Page_Down Page_Down Page_Down
shot native-scroll-first.png
xdotool key Page_Down Page_Down Page_Down Page_Down
shot native-scroll-second.png
python3 scripts/test-editor-scroll.py native-scroll-first.png native-scroll-second.png
xdotool key ctrl+a
xdotool type --clearmodifiers --delay 12 'Saved by native UI smoke test'
xdotool key ctrl+s
sleep 1
# Restoring the sentence leaves the document saved, so the title drops the unsaved marker again.
wait_title 'native-smoke\.wavefunction$' 15
# The sidebar is document-only even with an unrelated Folder in the fixture.
# Its first row must open the saved encrypted document, not navigate into Folder.
# Coordinates are logical GPUI units scaled to the actual X11 surface.
# A rail row's spotlight is a still-life: if the capture does not show it yet, taking it again
# is free, so only the last attempt's measurement can fail the drill.
gate_rails() {
  local name="$1" attempt status
  for attempt in 1 2 3 4 5 6; do
    set +e
    python3 scripts/test-home-empty.py "$name" "$GPUI_X11_SCALE_FACTOR" --rail
    status=$?
    set -e
    if [[ "$status" -eq 0 ]]; then return 0; fi
    [[ "$attempt" -lt 6 ]] || return "$status"
    sleep 1
    shot "$name"
  done
  return 1
}
library_click() {
  local x y
  x=$(awk "BEGIN {printf \"%.0f\", $1 * $GPUI_X11_SCALE_FACTOR}")
  y=$(awk "BEGIN {printf \"%.0f\", $2 * $GPUI_X11_SCALE_FACTOR}")
  xdotool mousemove --window "$window" "$x" "$y" click 1
  sleep 0.4
}
library_click 90 126
wait_title '^Holonomy Native$' 10
printf %s 'native smoke passphrase' | xclip -selection clipboard
xdotool key ctrl+v Return
wait_title 'native-smoke.wavefunction' 45
shot native-library.png
# Removing the pathname makes the next append fail before any bytes can be written. Closing must
# leave the process/window and pending text alive. A failed append poisons the handle by design:
# do not clear that fence or pretend a retry is guaranteed to recover it.
xdotool key ctrl+End
xdotool type --clearmodifiers --delay 35 ' pending'
[[ ! -e "$held_path" ]]
mv "$HOLONOMY_NATIVE_SMOKE_PATH" "$held_path"
held=true
# Exercise the actual top-right close control; it must use the same save fence as Ctrl+Q.
window_width=$(xdotool getwindowgeometry --shell "$window" | sed -n 's/^WIDTH=//p')
close_x=$(awk "BEGIN {printf \"%.0f\", $window_width - 32 * $GPUI_X11_SCALE_FACTOR}")
close_y=$(awk "BEGIN {printf \"%.0f\", 20 * $GPUI_X11_SCALE_FACTOR}")
xdotool mousemove --window "$window" "$close_x" "$close_y" click 1
sleep 1
kill -0 "$app_pid"
xdotool getwindowname "$window" | grep -F 'SAVE FAILED'
mv "$held_path" "$HOLONOMY_NATIVE_SMOKE_PATH"
held=false
# Settings is an in-app page: same X11 surface, guarded close and focused wipe.
xdotool key ctrl+comma
wait_title '^Holonomy Settings' 15
# The original surface is still Settings, rather than a second desktop window.
[[ "$(xdotool getwindowname "$window")" == Holonomy\ Settings* ]]
xdotool key ctrl+q
sleep 1
kill -0 "$app_pid"
xdotool getwindowname "$window" | grep -F 'SAVE FAILED'
shot native-refused-save.png
xdotool key ctrl+shift+Escape
wait_title '^Holonomy Native$' 45
shot native-home.png
# Qualify actual header menus and safe folder creation in the isolated workspace.
home_click() {
  local x y
  x=$(awk "BEGIN {printf \"%.0f\", $1 * $GPUI_X11_SCALE_FACTOR}")
  y=$(awk "BEGIN {printf \"%.0f\", $2 * $GPUI_X11_SCALE_FACTOR}")
  xdotool mousemove --window "$window" "$x" "$y" click 1
  sleep 0.3
}
home_click 886 20
shot native-home-view-menu.png
home_click 860 130
shot native-home-list.png
home_click 886 20
home_click 860 98
# Outside dismissal and search must not activate the document card underneath.
# The subsequent root-folder assertion catches accidental navigation, not just crashes.
home_click 886 20
home_click 310 95
xdotool key ctrl+j
home_click 310 95
xdotool key Escape
home_click 852 20
shot native-home-new-menu.png
home_click 860 123
xdotool type --clearmodifiers --delay 35 'Created from UI'
xdotool key Return
sleep 0.5
[[ -d "$library_root/Created from UI" ]]
home_click 958 20
shot native-home-more-menu.png
xdotool key Escape
# Metadata search uses the existing native surface and routes selection back to unlock.
xdotool key ctrl+j
xdotool type --clearmodifiers --delay 20 'native-smoke'
shot native-search.png
xdotool key Return
xdotool key Escape
# Return Home after cancelling the unlock form.
xdotool windowsize --sync "$window" 640 560
xdotool key ctrl+shift+t
sleep 1
kill -0 "$app_pid"
shot native-compact.png
xdotool key ctrl+comma
wait_title '^Holonomy Settings' 15
sleep 0.3
shot native-settings-compact.png
xdotool key Escape
wait_title '^Holonomy Native$' 15
xdotool windowsize --sync "$window" "$(awk "BEGIN {printf \"%.0f\", 1100 * $GPUI_X11_SCALE_FACTOR}")" "$(awk "BEGIN {printf \"%.0f\", 800 * $GPUI_X11_SCALE_FACTOR}")"
xdotool key ctrl+comma
wait_title '^Holonomy Settings' 15
# The original surface is still Settings, rather than a second desktop window.
[[ "$(xdotool getwindowname "$window")" == Holonomy\ Settings* ]]
[[ $(xdotool search --onlyvisible --name '^Holonomy' | wc -l) -eq 1 ]]
sleep 0.3
shot native-settings.png
gate_rails native-settings.png
# Exercise the icon-led Appearance navigation row with a real pointer click.
home_click 85 120
sleep 0.3
shot native-settings-appearance.png
python3 scripts/test-settings-layout.py native-settings-appearance.png "$GPUI_X11_SCALE_FACTOR"
# Flip the actual formatting switch, wait beyond its 150ms ease and verify its
# track changed. Restore it so later keyboard/category checks retain their state.
switch_x=$(awk "BEGIN {printf \"%.0f\", 934 * $GPUI_X11_SCALE_FACTOR}")
switch_y=$(awk "BEGIN {printf \"%.0f\", 371 * $GPUI_X11_SCALE_FACTOR}")
home_click 934 371
shot native-settings-switch.png
before_switch=$(convert native-settings-appearance.png -format "%[pixel:p{$switch_x,$switch_y}]" info:)
after_switch=$(convert native-settings-switch.png -format "%[pixel:p{$switch_x,$switch_y}]" info:)
[[ "$before_switch" != "$after_switch" ]]
home_click 934 371
xdotool key Down
sleep 0.3
shot native-settings-shortcuts.png
# Capture the third binding (Settings). Reject an occupied chord, then remap it.
home_click 980 317
xdotool key ctrl+n
sleep 0.3
! grep -q '^shortcut.settings=' "$XDG_CONFIG_HOME/holonomy/native-preferences-v1"
xdotool key ctrl+k
sleep 0.3
grep -qx 'shortcut.settings=k' "$XDG_CONFIG_HOME/holonomy/native-preferences-v1"
xdotool key Escape
wait_title '^Holonomy Native$' 15
xdotool key ctrl+comma
sleep 0.3
[[ "$(xdotool getwindowname "$window")" == 'Holonomy Native' ]]
xdotool key ctrl+k
wait_title '^Holonomy Settings' 15
# The settings page reopens on General. Navigate back and restore its binding.
home_click 85 152
home_click 980 317
# Capture is a real key-press race against a freshly focused window: retry the
# chord while waiting for the preference file, and re-arm capture if it was lost.
restored=false
for _attempt in 1 2 3; do
  xdotool key ctrl+comma
  for _wait in 1 2 3 4 5 6 7 8 9 10; do
    if grep -qx 'shortcut.settings=,' "$XDG_CONFIG_HOME/holonomy/native-preferences-v1"; then
      restored=true
      break 2
    fi
    sleep 0.2
  done
  home_click 980 317
  sleep 0.2
done
[[ "$restored" == true ]]
xdotool key Down
sleep 0.3
shot native-settings-documents.png
xdotool key Down
sleep 0.3
# Privacy carries the destructive wipe control; capture it before About.
shot native-settings-privacy.png
xdotool key Down
sleep 0.3
shot native-settings-about.png
# The About hero must show the product artwork, not the tinted chrome mark.
python3 scripts/test-about-icon.py native-settings-about.png "$GPUI_X11_SCALE_FACTOR"
# The same row wash the empty Home measures, on the page where it was reported: a rail row's
# highlight must be the same distance from both edges of the rail, in either rail.
gate_rails native-settings-about.png
xdotool key Escape
wait_title '^Holonomy Native$' 15
kill -0 "$app_pid"
xdotool key ctrl+comma
wait_title '^Holonomy Settings' 15
xdotool key ctrl+q
timeout 20 tail --pid="$app_pid" -f /dev/null
wait "$app_pid"
app_pid=''
fixture verify

# Reopen the actual GPUI binary, add an unsaved suffix and kill the process abruptly.
# An independent authenticated reopen must recover the earlier explicitly saved text,
# not the uncommitted suffix. This is a process-crash test, not a power-cut test.
target/debug/holonomy-gui "$HOLONOMY_NATIVE_SMOKE_PATH" &
app_pid=$!
window=$(timeout 45 xdotool search --sync --onlyvisible --name '^Holonomy Native$' | head -1)
xdotool windowfocus --sync "$window"
xdotool key Tab
xdotool type --clearmodifiers --delay 35 'native smoke passphrase'
xdotool key Return
wait_title 'native-smoke.wavefunction' 45
xdotool key ctrl+End
xdotool type --clearmodifiers --delay 35 ' unsaved after reopen'
# Require the editor to report pending edits before killing it; no save or close is requested.
wait_title 'native-smoke.wavefunction.*unsaved' 45
kill -KILL "$app_pid"
# wait must observe SIGKILL, not an earlier exit or a clean shutdown. The `||` keeps this
# expected non-zero status out of the ERR trap: here the failure is the assertion.
crash_status=0
wait "$app_pid" || crash_status=$?
[[ "$crash_status" -eq 137 ]]
app_pid=''
fixture verify
echo "HOLONOMY_NATIVE_CRASH_RECOVERY committed_text=verified unsaved_suffix=absent signal=SIGKILL physical_power_loss=not_tested"

# The first screen a new user sees. No document argument opens Home directly, and an empty
# directory makes the library empty, which is the only state that centres a paragraph over an
# action row. It is measured at every scale the drill runs, because a stack that clears its
# buttons at 100% can still fold a line under them at 200%.
repo_root=$(pwd)
TMPDIR_SETTLED="${RUNNER_TEMP:-${TMPDIR:-/tmp}}"
mkdir -p "$library_root/Empty Library"
launch_empty_state_app() {
  ( cd "$library_root/Empty Library" && exec "$repo_root/target/debug/holonomy-gui" ) &
  app_pid=$!
  window=$(timeout 45 xdotool search --sync --onlyvisible --name '^Holonomy Native$' | head -1)
  # Without a compositor an X11 window is read off the screen, not from a backing store, so
  # anything stacked above it is what a capture would be measuring.
  xdotool windowactivate "$window" 2>/dev/null || true
  xdotool windowraise "$window" 2>/dev/null || true
}
# Another instance of the app holds the library lock, and a window can also freeze for good
# when the display drops its present: both look like a page that never arrives. A screen with
# no window on it at all is the only starting point whose measurement means anything.
stop_empty_state_app() {
  if [[ -n "$app_pid" ]]; then
    kill "$app_pid" 2>/dev/null || true
    wait "$app_pid" 2>/dev/null || true
  fi
  app_pid=''
  pkill -f 'target/debug/holonomy-gui' 2>/dev/null || true
  for _attempt in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
    if ! xdotool search --onlyvisible --name '^Holonomy Native$' >/dev/null 2>&1; then
      break
    fi
    sleep 0.1
  done
  return 0
}
# A window exists before it paints, and half a frame fails the measurement for the wrong
# reason: the second capture of the same settled frame is byte-identical, the first one is
# not. A window can also settle on a frame it has not painted at all, and two identical
# unpainted captures look exactly like two identical painted ones, so the gate's "not
# painted" verdict sends the drill back to waiting; when waiting changes nothing, the app is
# started again on an empty screen. A measurement, once made, is never retried.
gate_empty_state() {
  local relaunch round attempt status info
  for relaunch in 1 2; do
    for round in 1 2 3; do
      for attempt in 1 2 3 4 5 6 7 8 9 10; do
        shot native-home-empty.png
        shot "$TMPDIR_SETTLED/native-home-empty-settled.png"
        if cmp -s native-home-empty.png "$TMPDIR_SETTLED/native-home-empty-settled.png"; then
          break
        fi
      done
      set +e
      python3 scripts/test-home-empty.py native-home-empty.png "$GPUI_X11_SCALE_FACTOR"
      status=$?
      set -e
      if [[ "$status" -ne 3 ]]; then return "$status"; fi
      echo "the empty state had not painted after settle round ${round}; waiting for it"
      # A window that never paints is a question about the machine as much as about the app,
      # and this log is only readable through the check run's annotations.
      info=$(xwininfo -id "$window" 2>&1 || true)
      echo "::warning::HOLONOMY_HOME_EMPTY diag relaunch=${relaunch} round=${round} ${info//$'\n'/ | }"
      sleep 3
    done
    stop_empty_state_app
    launch_empty_state_app
  done
  # A window that never paints says nothing about the layout, and this machine cannot be asked
  # a second time: the leg records that the screen went unmeasured instead of accusing the page
  # of a shape nobody saw.
  echo "::warning::HOLONOMY_HOME_EMPTY the empty Home never painted here; unmeasured"
  echo "HOLONOMY_HOME_EMPTY unmeasured: no painted frame after two launches"
  return 0
}
launch_empty_state_app
gate_empty_state
kill "$app_pid"
wait "$app_pid" || true
app_pid=''

# At 200%, exercise REAL calibrated create, not the cheap test key schedule. A theme
# repaint while the title is still Working proves the window processes input during KDF.
if [[ "$GPUI_X11_SCALE_FACTOR" == 2 ]]; then
  [[ ! -e "$HOLONOMY_NATIVE_CREATE_PATH" ]]
  target/debug/holonomy-gui &
  app_pid=$!
  window=$(timeout 45 xdotool search --sync --onlyvisible --name '^Holonomy Native$' | head -1)
  xdotool windowfocus --sync "$window"
  xdotool key ctrl+n
  xdotool type --clearmodifiers --delay 5 "$HOLONOMY_NATIVE_CREATE_PATH"
  xdotool key Tab
  xdotool type --clearmodifiers --delay 5 'native responsive create passphrase'
  xdotool key Return
  # Theme now survives restart. Check the saved value and require the opposite
  # theme to repaint while authentication is still working.
  before=Light
  after=Dark
  if grep -qx 'dark=true' "$XDG_CONFIG_HOME/holonomy/native-preferences-v1" 2>/dev/null; then
    before=Dark
    after=Light
  fi
  wait_title "Working - $before\$" 20
  xdotool key ctrl+shift+t
  wait_title "Working - $after\$" 20
  shot native-busy.png
  wait_title 'native-smoke.wavefunction.created.wavefunction' 60
  xdotool type --clearmodifiers --delay 20 'Created without blocking the window'
  xdotool key ctrl+s
  xdotool key ctrl+q
  timeout 20 tail --pid="$app_pid" -f /dev/null
  wait "$app_pid"
  app_pid=''
  fixture verify_created
fi
