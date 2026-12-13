"""Unit checks for the real-window theme probe's surface and glyph samples."""
from collections import Counter
import unittest

from PIL import Image, ImageDraw
from theme_smoke import glyph_pixel_count, rgb, surface_colors


class SurfaceColorTests(unittest.TestCase):
    def test_title_text_and_inactive_tabs_do_not_change_surface_samples(self):
        for colors in [(0x282c33, 0x2b3038, 0x3b414d), (0xffffff, 0xf6f8fa, 0xf6f8fa)]:
            with self.subTest(colors=colors):
                document, sidebar, title = map(rgb, colors)
                image = Image.new("RGB", (1440, 920), document)
                draw = ImageDraw.Draw(image)
                draw.rectangle((0, 0, 1439, 33), fill=title)
                draw.rectangle((0, 34, 239, 880), fill=sidebar)
                draw.rectangle((245, 34, 1439, 69), fill="gray")
                draw.rectangle((675, 10, 765, 22), fill="black")
                self.assertEqual(surface_colors(image), (document, sidebar, title))
                draw.rectangle((0, 0, 1439, 33), fill="red")
                self.assertEqual(surface_colors(image)[2], rgb(0xff0000))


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
