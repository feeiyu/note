"""Pixel-oracle regressions without a graphical session."""
import unittest
from unittest.mock import Mock, patch

from PIL import Image, ImageChops, ImageDraw

from mermaid_smoke import (block_bounds, control_delta, controls_hidden, diagram_pixels,
                           hover_controls, selected_preview)


class MermaidSmokeTests(unittest.TestCase):
    def panel(self, light=False, width=1440, origin=(380, 130), mode="preview"):
        image = Image.new("RGB", (width, 920), (255, 255, 255) if light else (40, 44, 51))
        draw = ImageDraw.Draw(image)
        left, top = origin
        right = width - 80
        background = (246, 248, 250) if light else (30, 34, 41)
        draw.rectangle((left, top, right - 1, top + 179), fill=background)
        # A hovered preview control must not count as diagram content.
        if mode == "preview":
            draw.rectangle((right - 50, top + 6, right - 30, top + 25),
                           fill=(220, 232, 250) if light else (43, 55, 70))
        return image, (left, top, right, top + 180)

    def test_rendered_interiors_do_not_require_exact_accent_strokes(self):
        for width, origin in [(1440, (380, 130)), (900, (270, 160))]:
            with self.subTest(width=width):
                image, bounds = self.panel(width=width, origin=origin)
                left, top, _, _ = bounds
                ImageDraw.Draw(image).rectangle(
                    (left + 140, top + 60, left + 189, top + 99), fill=(43, 55, 70))
                self.assertNotIn((116, 173, 232),
                                 [pixel for _, pixel in image.getcolors(width * image.height)])
                self.assertEqual(block_bounds(image), bounds)
                self.assertEqual(diagram_pixels(image), 2000)

    def test_loading_error_and_selected_toolbar_are_not_a_diagram(self):
        image, bounds = self.panel()
        left, top, _, _ = bounds
        ImageDraw.Draw(image).text((left + 20, top + 50), "Mermaid: loading/error",
                                  fill=(220, 224, 229))
        # The hovered edit button uses the same fill as a blue graph node,
        # but must be excluded from the graph detector.
        self.assertEqual(diagram_pixels(image), 0)

    def test_code_syntax_and_caret_are_not_a_diagram(self):
        image, bounds = self.panel(mode="code")
        left, top, _, _ = bounds
        draw = ImageDraw.Draw(image)
        draw.text((left + 20, top + 50), "flowchart LR", fill=(116, 173, 232))
        draw.rectangle((left + 20, top + 80, left + 22, top + 110), fill=(116, 173, 232))
        self.assertEqual(diagram_pixels(image), 0)

    def test_light_theme_requires_light_node_fills(self):
        image, bounds = self.panel(light=True)
        left, top, _, _ = bounds
        ImageDraw.Draw(image).rectangle(
            (left + 140, top + 60, left + 189, top + 99), fill=(210, 227, 245))
        self.assertEqual(diagram_pixels(image), 0)
        self.assertEqual(diagram_pixels(image, light=True), 2000)

    def test_no_panel_does_not_match(self):
        image = Image.new("RGB", (900, 920), (40, 44, 51))
        self.assertIsNone(block_bounds(image))
        self.assertEqual(diagram_pixels(image), 0)

    def test_selection_requires_outline_and_unchanged_bitmap(self):
        before, bounds = self.panel()
        left, top, right, bottom = bounds
        selected = before.copy()
        self.assertFalse(selected_preview(before, selected, bounds))
        ImageDraw.Draw(selected).rounded_rectangle(
            (left, top, right - 1, bottom - 1), radius=8, outline=(116, 173, 232))
        self.assertTrue(selected_preview(before, selected, bounds))
        selected.putpixel(((left + right) // 2, top + 12), (116, 173, 232))
        self.assertFalse(selected_preview(before, selected, bounds))

    def toolbar_frames(self):
        bounds = (20, 20, 260, 140)
        clean = Image.new("RGB", (300, 200), (255, 255, 255))
        shown = clean.copy()
        ImageDraw.Draw(shown).rectangle((208, 24, 255, 47), fill=(47, 52, 62))
        button_hover = shown.copy()
        ImageDraw.Draw(button_hover).rectangle((210, 26, 229, 45), fill=(60, 65, 75))
        partial = clean.copy()
        ImageDraw.Draw(partial).rectangle((210, 26, 229, 45), fill=(60, 65, 75))
        return bounds, clean, shown, button_hover, partial

    def test_stale_hover_frame_reproduces_single_button_difference(self):
        bounds, clean, shown, button_hover, partial = self.toolbar_frames()
        delta = ImageChops.difference(shown, button_hover).getbbox()
        self.assertEqual((delta[2] - delta[0], delta[3] - delta[1]), (20, 20))
        self.assertFalse(controls_hidden(shown, bounds, (255, 255, 255)))
        self.assertTrue(controls_hidden(clean, bounds, (255, 255, 255)))
        self.assertIsNone(control_delta(shown, button_hover, bounds, backdrop=True))
        self.assertIsNone(control_delta(clean, partial, bounds, backdrop=True))
        self.assertEqual(control_delta(clean, shown, bounds, backdrop=True), (208, 24, 256, 48))

    def test_hover_waits_for_hidden_baseline_and_complete_toolbar(self):
        bounds, clean, shown, stale, partial = self.toolbar_frames()
        ui = Mock(window="test-window", images=None)
        # The first capture after each pointer move is deliberately not ready.
        ui.image.side_effect = [stale, stale, clean, partial, shown]
        with patch("mermaid_smoke.sp.run"), patch("mermaid_smoke.time.sleep"):
            hidden, visible, _, edit, expand = hover_controls(
                ui, bounds, backdrop=True, background=(255, 255, 255))
        self.assertIs(hidden, clean)
        self.assertIs(visible, shown)
        self.assertEqual(ui.image.call_count, 5)
        self.assertEqual(edit, (220, 36))
        self.assertEqual(expand, (244, 36))


if __name__ == "__main__":
    unittest.main()
