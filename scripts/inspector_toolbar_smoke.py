"""Check the window-wide Mermaid viewer and toolbar alignment (X11/XWayland).

Run after `cargo build -p note`: python3 scripts/inspector_toolbar_smoke.py
Uses DejaVu Sans so the glyph-ink measurement is independent of the desktop font.
"""
import argparse
import fcntl
from pathlib import Path
import subprocess as sp
import tempfile

from PIL import ImageChops
from native_session import isolated_environment, session
from mermaid_smoke import block_bounds, diagram_pixels, hover_controls, wait_picture


def ink_center(image, bounds):
    crop = image.crop(bounds).convert("RGB")
    # Ignore the dark button surface and border; retain text/icon pixels.
    mask = crop.convert("L").point(lambda value: 255 if value > 110 else 0)
    ink = mask.getbbox()
    assert ink is not None, f"No text/icon in {bounds}"
    return bounds[1] + (ink[1] + ink[3]) / 2


def toolbar_fill(image):
    """Locate the dark toolbar without depending on the native window insets."""
    region = image.crop((image.width // 2, 0, image.width - 24, 110))
    channels = [channel.point(lambda value, color=color: 255 if value == color else 0)
                for channel, color in zip(region.split(), (47, 52, 62))]
    bounds = ImageChops.multiply(ImageChops.multiply(channels[0], channels[1]),
                                 channels[2]).getbbox()
    assert bounds is not None, "No toolbar in the top-right of the window"
    return region.crop(bounds)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    source = "Diagram\n\n```mermaid\nflowchart LR\nA[Start] --> B[End]\n```\n\nAfter\n"
    with tempfile.TemporaryDirectory(prefix="note-inspector-") as temporary:
        environment = isolated_environment(
            Path(temporary), theme="dark", card_layout=True, ui_font_family="DejaVu Sans")
        with session(source, args.screenshots, environment=environment) as ui:
            sp.run(["xdotool", "windowsize", "--sync", ui.window, "1440", "920"], check=True)
            preview = wait_picture(
                ui, lambda im: im.size == (1440, 920) and diagram_pixels(im) > 40,
                "inspector-inline")
            _, _, _, _, expand = hover_controls(ui, block_bounds(preview))
            ui.click(*expand)
            # Above and below the document card, even with a client-side frame.
            chrome = ((100, 40), (100, preview.height - 45))
            panel = (30, 34, 41)
            assert all(preview.getpixel(p) != panel for p in chrome)

            def covers_chrome(image):
                return all(image.getpixel(p) == panel for p in chrome)

            wait_picture(ui, covers_chrome, "inspector-opened")
            ui.key("ctrl+w")
            assert covers_chrome(ui.image()), "The viewer must block tab shortcuts"
            for name, key in [("fit", "0"), ("actual", "1"), ("zoom-in", "plus"),
                              ("zoom-out", "minus")]:
                ui.key(key)
                toolbar = toolbar_fill(ui.image(f"inspector-toolbar-{name}"))
                # 4 px padding, 64 px zoom-label button, 4 px gap, 32 px icon button.
                label = ink_center(toolbar, (4, 4, 68, toolbar.height - 4))
                plus = ink_center(toolbar, (72, 4, 104, toolbar.height - 4))
                assert abs(label - plus) <= 1, (
                    f"{name}: percentage center {label}, icon center {plus}"
                )
                print(f"PASS {name}: percentage/icon center difference {label - plus}px")
            ui.key("Escape")
            wait_picture(ui, lambda im: not covers_chrome(im) and diagram_pixels(im) > 40,
                         "inspector-closed")
            ui.saved(lambda contents: contents == source)


if __name__ == "__main__":
    with Path("target/.gui-test.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        main()
