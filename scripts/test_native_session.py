"""Pure screenshot-locator regressions; no desktop session required."""
import unittest

from PIL import Image, ImageDraw
from native_session import table_header_bounds


class TableHeaderBoundsTests(unittest.TestCase):
    def test_header_tracks_window_and_pane_geometry(self):
        for size, bounds in [((1456, 936), (394, 66, 1292, 107)),
                             ((900, 600), (280, 80, 850, 121))]:
            with self.subTest(size=size):
                image = Image.new("RGB", size, (40, 44, 51))
                draw = ImageDraw.Draw(image)
                left, top, right, bottom = bounds
                draw.rectangle((left, top, right - 1, bottom - 1), fill=(47, 52, 62))
                # Text and column borders interrupt the header background.
                draw.text((left + 10, top + 10), "Item", fill="white")
                draw.line(((left + right) // 2, top, (left + right) // 2, bottom),
                          fill=(70, 75, 87))
                self.assertEqual(table_header_bounds(image), bounds)

    def test_missing_header_fails_instead_of_clicking_guessed_coordinates(self):
        with self.assertRaisesRegex(AssertionError, "No table header"):
            table_header_bounds(Image.new("RGB", (900, 600), (40, 44, 51)))


if __name__ == "__main__":
    unittest.main()
