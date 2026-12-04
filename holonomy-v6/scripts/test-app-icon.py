#!/usr/bin/env python3
"""App-icon invariants: one artwork, committed rasters, a matching desktop entry, an installer.

No Rust toolchain, display or GUI is required. This is the check that would have caught the
original defect: `icon.svg` was packaged, embedded and tested while no window, launcher or
desktop shell could ever show it.
"""
import re
import struct
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ICON_SVG = ROOT / 'crates/holonomy-native/assets/icon.svg'
CRATE = ROOT / 'crates/holonomy-native'
WINDOW_ICON_RS = ROOT / 'crates/holonomy-native/src/window_icon.rs'
DESKTOP = ROOT / 'packaging/linux/holonomy.desktop'
THEME = ROOT / 'packaging/linux/icons/hicolor'
INSTALLER = ROOT / 'scripts/install-desktop-entry.sh'
RASTER_SIZES = (64, 128)
THEME_SIZES = (16, 24, 32, 48, 64, 128, 256)


def desktop_keys(path=DESKTOP):
    """Parse the entry's key/value lines; enough for a `.desktop` file, no INI dependency."""
    keys = {}
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line or line.startswith(('#', '[')):
            continue
        key, _, value = line.partition('=')
        keys[key] = value
    return keys


def png_size(path):
    """Width, height and colour type straight from the IHDR chunk."""
    data = path.read_bytes()
    assert data[:8] == b'\x89PNG\r\n\x1a\n', f'{path} is not a PNG'
    assert data[12:16] == b'IHDR', f'{path} has no IHDR'
    width, height, depth, colour = struct.unpack('>IIBB', data[16:26])
    return width, height, depth, colour


class AppIconTests(unittest.TestCase):
    def test_root_and_crate_artwork_are_the_same_icon(self):
        self.assertEqual((ROOT / 'icon.svg').read_bytes(), ICON_SVG.read_bytes(),
                         'the repository icon and the packaged icon must not drift apart')
        source = ICON_SVG.read_text()
        self.assertIn('viewBox="0 0 520 520"', source)
        self.assertNotIn('<script', source)

    def test_window_constants_point_at_the_committed_rasters(self):
        source = WINDOW_ICON_RS.read_text()
        app_id = re.search(r'pub const APP_ID: &str = "([^"]+)"', source)
        self.assertIsNotNone(app_id, 'window_icon.rs must declare APP_ID')
        self.assertEqual(app_id.group(1), 'Holonomy')
        self.assertEqual(desktop_keys().get('StartupWMClass'), app_id.group(1),
                         'StartupWMClass must equal the window app id or the dock splits')
        for size in RASTER_SIZES:
            self.assertIn(f'assets/app-icon-{size}.rgba', source,
                          f'window_icon.rs must embed the {size}px raster')
        sizes = re.search(r'pub const ICON_SIZES: \[u32; \d+\] = \[([^\]]+)\]', source)
        self.assertIsNotNone(sizes, 'window_icon.rs must declare ICON_SIZES')
        self.assertEqual(tuple(int(value) for value in sizes.group(1).split(',')), RASTER_SIZES)

    def test_rasters_are_complete_rgba_of_the_declared_size(self):
        for size in RASTER_SIZES:
            path = ROOT / f'crates/holonomy-native/assets/app-icon-{size}.rgba'
            pixels = path.read_bytes()
            self.assertEqual(len(pixels), size * size * 4, f'{path.name} is not {size}px RGBA')
            self.assertEqual(pixels[3], 0, f'{path.name} corner is transparent')
            centre = (size // 2 * size + size // 2) * 4
            self.assertEqual(pixels[centre + 3], 255, f'{path.name} centre is opaque')
            colours = {pixels[offset:offset + 3] for offset in range(0, len(pixels), 4)
                       if pixels[offset + 3] == 255}
            self.assertGreater(len(colours), 64, f'{path.name} lost the collage')

    def test_about_page_raster_is_the_theme_icon(self):
        # The About page paints this bitmap through `img()`; it must be the same
        # artwork the dock installs, or the in-app icon and the shell icon drift.
        in_app = ROOT / 'crates/holonomy-native/assets/app-icon.png'
        self.assertTrue(in_app.is_file(), 'missing the in-app About icon raster')
        self.assertEqual(in_app.read_bytes(),
                         (THEME / '256x256/apps/holonomy.png').read_bytes(),
                         'the About raster and the 256px theme icon must not drift apart')
        width, height, depth, colour = png_size(in_app)
        self.assertEqual((width, height), (256, 256))
        self.assertEqual(depth, 8)
        self.assertEqual(colour, 6, 'the About raster must keep its alpha channel')
        self.assertIn('"../assets/app-icon.png"',
                      (CRATE / 'src/chrome.rs').read_text(),
                      'chrome.rs must embed the About raster')

    def test_icon_theme_covers_every_installed_size(self):
        for size in THEME_SIZES:
            path = THEME / f'{size}x{size}/apps/holonomy.png'
            self.assertTrue(path.is_file(), f'missing {path.relative_to(ROOT)}')
            width, height, depth, colour = png_size(path)
            self.assertEqual((width, height), (size, size), f'{path.name} size disagrees with its folder')
            self.assertEqual(depth, 8)
            self.assertIn(colour, (2, 3, 6), f'{path.name} must stay a full-colour PNG')
        self.assertTrue((THEME / '48x48/apps/holonomy.png').is_file(),
                        'a shell needs at least one size at or above 48px')

    def test_desktop_entry_is_launchable_and_names_the_theme_icon(self):
        keys = desktop_keys()
        self.assertEqual(keys.get('Type'), 'Application')
        self.assertEqual(keys.get('Name'), 'Holonomy')
        self.assertEqual(keys.get('Icon'), 'holonomy', 'Icon is a theme name, not a path')
        self.assertEqual(keys.get('Terminal'), 'false')
        self.assertIn('Utility', keys.get('Categories', ''))
        self.assertTrue(keys.get('Exec'), 'the entry must launch something')
        self.assertNotIn('@', keys['Exec'], 'no unsubstituted placeholder may ship')

    def test_installer_writes_and_removes_the_entry(self):
        with tempfile.TemporaryDirectory(prefix='holonomy-desktop-') as temp:
            data = Path(temp) / 'share'
            run = ['bash', str(INSTALLER), '--data-dir', str(data)]
            subprocess.run(run, check=True, capture_output=True, text=True)
            entry = data / 'applications/holonomy.desktop'
            self.assertTrue(entry.is_file())
            installed = desktop_keys(entry)
            self.assertEqual(installed.get('StartupWMClass'), 'Holonomy')
            launcher = str(ROOT / 'holonomy')
            self.assertTrue(installed['Exec'].startswith(f'{launcher} '),
                            f'Exec must call the checkout launcher, not PATH: {installed["Exec"]}')
            for size in THEME_SIZES:
                icon = data / f'icons/hicolor/{size}x{size}/apps/holonomy.png'
                self.assertTrue(icon.is_file(), f'installer skipped {size}px')
                self.assertEqual(png_size(icon)[:2], (size, size))
            subprocess.run(run + ['--uninstall'], check=True, capture_output=True, text=True)
            self.assertFalse(entry.exists(), 'uninstall must remove the entry')
            for size in THEME_SIZES:
                self.assertFalse((data / f'icons/hicolor/{size}x{size}/apps/holonomy.png').exists())


if __name__ == '__main__':
    unittest.main()
