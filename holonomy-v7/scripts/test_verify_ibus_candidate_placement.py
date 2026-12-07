from __future__ import annotations

import unittest

from verify_ibus_candidate_placement import shaped_caret_spot


VALID_LOG = (
    "HOLONOMY_NATIVE_MARKED=A🙂e\u0301Znihao range=Some(6..11)\n"
    "HOLONOMY_NATIVE_IME_BOUNDS range=11..11 x=100 y=200 width=1 height=20\n"
)


class IBusCandidatePlacementTests(unittest.TestCase):
    def test_uses_bounds_for_the_active_utf16_composition_caret(self) -> None:
        self.assertEqual(shaped_caret_spot(VALID_LOG), (101, 220, 11))

    def test_rejects_stale_bounds_from_before_the_composition(self) -> None:
        stale = VALID_LOG.replace("range=11..11", "range=6..6")
        with self.assertRaisesRegex(RuntimeError, "do not describe the active XIM caret"):
            shaped_caret_spot(stale)

    def test_rejects_geometry_when_the_composition_is_not_at_draft_end(self) -> None:
        log = VALID_LOG.replace("A🙂e\u0301Znihao", "A🙂e\u0301Znihao! ")
        with self.assertRaisesRegex(RuntimeError, "expects the pinyin composition at the end"):
            shaped_caret_spot(log)


if __name__ == "__main__":
    unittest.main()
