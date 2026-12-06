"""Unit checks for the real-window theme probe's glyph color tolerance."""
from collections import Counter
import unittest

from theme_smoke import glyph_pixel_count, rgb


class GlyphPixelTests(unittest.TestCase):
    def test_counts_exact_and_near_opaque_ink(self):
        pixels = Counter({
            rgb(0xa1c181): 7,
            (160, 192, 128): 3,
            (159, 191, 128): 3,
            (160, 192, 129): 1,
        })
        self.assertEqual(glyph_pixel_count(pixels, 0xa1c181), 14)

    def test_rejects_missing_wrong_and_more_transparent_colors(self):
        pixels = Counter({
            rgb(0x1e2229): 10000,
            rgb(0xacb2be): 100,
            rgb(0xb477cf): 100,
            (159, 190, 127): 100,
        })
        self.assertEqual(glyph_pixel_count(pixels, 0xa1c181), 0)
        self.assertEqual(glyph_pixel_count(Counter(), 0xa1c181), 0)


if __name__ == "__main__":
    unittest.main()
