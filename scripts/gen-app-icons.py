#!/usr/bin/env python3
"""Regenerate the committed app-icon rasters from `crates/holonomy-native/assets/icon.svg`.

`icon.svg` is the only source of the artwork. Two derived sets are committed because the
window cannot rasterize SVG at run time and a desktop shell cannot read SVG for `Icon=`:

* `crates/holonomy-native/assets/app-icon-<n>.rgba` — straight-alpha RGBA, top-left origin.
  This is the payload of the X11 `_NET_WM_ICON` property written by
  `crates/holonomy-native/src/window_icon.rs`.
* `packaging/linux/icons/hicolor/<n>x<n>/apps/holonomy.png` — the freedesktop icon theme
  tree that `scripts/install-desktop-entry.sh` installs and `Icon=holonomy` resolves.

The 256 px theme icon is also copied to `crates/holonomy-native/assets/app-icon.png`,
which the About page paints through `img()` — the same artwork the dock shows.

Requirements: `pip install pillow`, plus one SVG rasterizer: `rsvg-convert` (librsvg),
`cairosvg`, or ImageMagick with an SVG delegate. The committed rasters were rendered by
librsvg; a different renderer shifts a few noise pixels, which is fine — the artwork is the
contract, not the bytes. `scripts/test-app-icon.py` checks the structural invariants.
"""
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SVG = ROOT / 'crates/holonomy-native/assets/icon.svg'
RASTERS = (64, 128)
THEME = (16, 24, 32, 48, 64, 128, 256)


def render(size, target):
    """Write a `size`×`size` PNG of the artwork to `target`."""
    if shutil.which('rsvg-convert'):
        subprocess.run(['rsvg-convert', '-w', str(size), '-h', str(size), '-o', str(target), str(SVG)],
                       check=True)
        return
    try:
        import cairosvg
    except ImportError:
        cairosvg = None
    if cairosvg is not None:
        cairosvg.svg2png(url=str(SVG), write_to=str(target), output_width=size, output_height=size)
        return
    for tool in ('magick', 'convert'):
        if shutil.which(tool):
            subprocess.run([tool, '-background', 'none', str(SVG), '-resize', f'{size}x{size}',
                            str(target)], check=True)
            return
    sys.exit('need rsvg-convert, cairosvg, or ImageMagick with an SVG delegate')


def main():
    written = []
    with tempfile.TemporaryDirectory(prefix='holonomy-icons-') as temp:
        for size in sorted(set(RASTERS) | set(THEME)):
            png = Path(temp) / f'{size}.png'
            render(size, png)
            image = Image.open(png).convert('RGBA')
            if image.size != (size, size):
                sys.exit(f'{size}px raster came back as {image.size}')
            if size in RASTERS:
                target = ROOT / f'crates/holonomy-native/assets/app-icon-{size}.rgba'
                target.write_bytes(image.tobytes())
                written.append(target)
            if size in THEME:
                target = ROOT / f'packaging/linux/icons/hicolor/{size}x{size}/apps/holonomy.png'
                target.parent.mkdir(parents=True, exist_ok=True)
                image.save(target, format='PNG', optimize=True)
                written.append(target)
                if size == 256:
                    # One artwork for the dock, the window and the About page.
                    in_app = ROOT / 'crates/holonomy-native/assets/app-icon.png'
                    in_app.write_bytes(target.read_bytes())
                    written.append(in_app)
    for target in written:
        print(f'{target.relative_to(ROOT)}  {target.stat().st_size} bytes')


if __name__ == '__main__':
    main()
