"""Geometry tests for the optional native chrome pixel diagnostic."""
import unittest
from PIL import Image, ImageDraw

from chrome_theme_smoke import ChromeGeometry, tab_span


class ChromeGeometryTests(unittest.TestCase):
    def test_server_decorations_have_no_client_inset(self):
        geometry = ChromeGeometry(Image.new("RGB", (1440, 920), (30, 34, 41)))
        self.assertEqual(geometry.point(100, 12), (91, 3))
        self.assertEqual(geometry.box(234, 18, 254, 34), (225, 9, 245, 25))
        self.assertEqual(geometry.bottom(Image.new("RGB", (1440, 920)), 42), 887)

    def test_client_decorations_retain_original_coordinates_in_both_themes(self):
        for color in [(70, 75, 87), (209, 217, 224)]:
            image = Image.new("RGB", (1440, 920))
            image.putpixel((720, 8), color)
            image.putpixel((8, 460), color)
            geometry = ChromeGeometry(image)
            self.assertEqual(geometry.point(100, 12), (100, 12))
            self.assertEqual(geometry.box(234, 18, 254, 34), (234, 18, 254, 34))
            self.assertEqual(geometry.bottom(image, 42), 878)

    def test_single_matching_pixel_is_not_a_frame(self):
        image = Image.new("RGB", (1440, 920))
        image.putpixel((720, 8), (70, 75, 87))
        self.assertEqual(ChromeGeometry(image).offset, -9)

    def test_tab_span_follows_content_width_and_ignores_specks(self):
        image = Image.new("RGB", (900, 600), (234, 238, 242))
        draw = ImageDraw.Draw(image)
        draw.rectangle((238, 38, 353, 46), fill="white")
        draw.line((700, 42, 703, 42), fill="white")
        self.assertEqual(tab_span(image, 42, (255, 255, 255)), (238, 354))
        with self.assertRaises(AssertionError):
            tab_span(image, 37, (255, 255, 255))


if __name__ == "__main__":
    unittest.main()
