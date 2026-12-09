from __future__ import annotations

import unittest

from verify_ibus_candidate_placement import shaped_caret_spot


VALID_LOG = (
    "HOLONOMY_NATIVE_MARKED bytes=15 utf16=8 selection=8..8 marked=Some(6..8)\n"
    "HOLONOMY_NATIVE_IME_BOUNDS range=8..8 x=100 y=200 width=1 height=20\n"
)


class IBusCandidatePlacementTests(unittest.TestCase):
    def test_uses_bounds_for_the_active_utf16_composition_caret(self) -> None:
        self.assertEqual(shaped_caret_spot(VALID_LOG), (101, 220, 8))

    def test_rejects_stale_bounds_from_before_the_composition(self) -> None:
        stale = VALID_LOG.replace("range=8..8", "range=6..6")
        with self.assertRaisesRegex(RuntimeError, "do not describe the active XIM caret"):
            shaped_caret_spot(stale)

    def test_rejects_geometry_when_the_composition_is_not_at_draft_end(self) -> None:
        log = VALID_LOG.replace("utf16=8", "utf16=9")
        with self.assertRaisesRegex(RuntimeError, "expects the pinyin composition at the end"):
            shaped_caret_spot(log)

    def test_smoke_fixture_contains_no_preedit_text(self) -> None:
        self.assertNotIn("你好", VALID_LOG)


if __name__ == "__main__":
    unittest.main()
