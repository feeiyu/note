"""Pure geometry regressions; no display or running Note instance required."""
import unittest

from code_block_flicker import CODE_BACKGROUND, EDITOR_BACKGROUND, code_crop


class CodeCropTests(unittest.TestCase):
    def fixture(self, top=80, width=800, pitch=22, missing=None, extra=False):
        height = 4 * pitch + 24

        def pixel(x, y):
            if (20 <= x < width - 20
                    and (top <= y < top + height or extra and 400 <= y < 400 + height)):
                for row in range(4):
                    if row != missing and x == 50 and y == top + 17 + row * pitch:
                        return 0xffffff
                return CODE_BACKGROUND
            return EDITOR_BACKGROUND
        return pixel

    def test_follows_visible_code_without_assuming_fixed_row_height(self):
        for top, width, pitch in [(40, 600, 22), (133, 1440, 34), (170, 1000, 45)]:
            crop = code_crop(width, 700, self.fixture(top, width, pitch))
            x, y, crop_width, crop_height = crop
            self.assertEqual((x, crop_width), (24, width - 48))
            self.assertLess(top + 17, y)
            self.assertLessEqual(y, top + 17 + pitch)
            self.assertEqual(y + crop_height, top + 18 + 3 * pitch)

    def test_rejects_workspace_background(self):
        with self.assertRaisesRegex(AssertionError, "Expected one code block"):
            code_crop(800, 700, lambda x, y: CODE_BACKGROUND)

    def test_rejects_missing_code_line(self):
        for row in range(4):
            with self.assertRaisesRegex(AssertionError, "Expected four code glyph bands"):
                code_crop(800, 700, self.fixture(missing=row))

    def test_rejects_ambiguous_blocks(self):
        with self.assertRaisesRegex(AssertionError, "Expected one code block"):
            code_crop(800, 700, self.fixture(extra=True))


if __name__ == "__main__":
    unittest.main()
