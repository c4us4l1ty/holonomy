#!/usr/bin/env bash
# Install (or remove) the Holonomy desktop entry and hicolor icons for the current user.
#
# A window can publish its own `_NET_WM_ICON`, but GNOME Shell, KDE and every other
# `Icon=`-driven shell only show an icon for a window they can match to an installed
# `.desktop` file. This writes that file plus the icon theme tree under
# $XDG_DATA_HOME (default ~/.local/share) and refreshes the caches when the tools exist.
#
#   scripts/install-desktop-entry.sh              # install for this user
#   scripts/install-desktop-entry.sh --uninstall  # remove it again
#   scripts/install-desktop-entry.sh --data-dir DIR   # install somewhere else (tests)
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
launcher="$root/holonomy"
action=install

while (($#)); do
  case "$1" in
    --uninstall) action=uninstall ;;
    --data-dir) shift; data_dir="${1:?--data-dir needs a directory}" ;;
    --help|-h)
      echo "Usage: scripts/install-desktop-entry.sh [--uninstall] [--data-dir DIR]"
      echo "Installs holonomy.desktop and hicolor icons into \${XDG_DATA_HOME:-~/.local/share}."
      exit 0
      ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

sizes=(16 24 32 48 64 128 256)
apps="$data_dir/applications"
icons="$data_dir/icons/hicolor"

if [[ $action == uninstall ]]; then
  rm -f "$apps/holonomy.desktop"
  for size in "${sizes[@]}"; do rm -f "$icons/${size}x${size}/apps/holonomy.png"; done
  echo "Removed the Holonomy desktop entry and icons from $data_dir."
else
  # A bare `holonomy` would need PATH cooperation; the checkout launcher is exact.
  if [[ ! -x $launcher ]]; then
    echo "missing launcher: $launcher" >&2
    exit 1
  fi
  escaped=${launcher//\\/\\\\}; escaped=${escaped//&/\\&}; escaped=${escaped//|/\\|}
  mkdir -p "$apps"
  sed -e "s|^Exec=.*|Exec=$escaped %U|" \
      "$root/packaging/linux/holonomy.desktop" > "$apps/holonomy.desktop"
  chmod 0644 "$apps/holonomy.desktop"
  for size in "${sizes[@]}"; do
    target="$icons/${size}x${size}/apps"
    mkdir -p "$target"
    cp "$root/packaging/linux/icons/hicolor/${size}x${size}/apps/holonomy.png" "$target/holonomy.png"
    chmod 0644 "$target/holonomy.png"
  done
  # Both caches are optional: a session without these tools still resolves the entry,
  # just without the faster lookup they build.
  if command -v update-desktop-database >/dev/null; then
    update-desktop-database "$apps" >/dev/null 2>&1 || true
  fi
  if command -v gtk-update-icon-cache >/dev/null && [[ -d $icons ]]; then
    gtk-update-icon-cache -f -t "$icons" >/dev/null 2>&1 || true
  fi
  echo "Installed $apps/holonomy.desktop and ${#sizes[@]} icon sizes under $icons."
  echo "Exec: $launcher %U"
fi
