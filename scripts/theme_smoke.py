"""Real GPUI pixels: global theme switching, syntax, tables, menus and prompts.

Run after cargo build --locked -p note. Requires X11/XWayland, xdotool,
xwd and Pillow, like the other real-window regression scripts.
"""
import argparse
from collections import Counter
import fcntl
from pathlib import Path
import subprocess as sp
import tempfile
import time

from native_session import isolated_environment, session


def rgb(value):
    return (value >> 16, (value >> 8) & 255, value & 255)


def glyph_pixel_count(pixels, color):
    """Allow near-opaque antialiased glyph pixels, not arbitrary blended colors."""
    expected = rgb(color)
    return sum(count for actual, count in pixels.items()
               if all(abs(a - b) <= 2 for a, b in zip(actual, expected)))


def wait_image(ui, predicate, name):
    deadline = time.monotonic() + 5
    while True:
        image = ui.image()
        if predicate(image):
            if ui.images:
                image.save(ui.images / f"{name}.png")
            return image
        assert time.monotonic() < deadline, name


def check_palette(ui, light, name):
    deadline = time.monotonic() + 5
    while True:
        image = ui.image()
        actual = [image.getpixel(p) for p in [(300, 65), (15, 160), (700, 15)]]
        resolved_light = actual[0] == rgb(0xffffff) if light is None else light
        colors = (0xffffff, 0xf5f7fa, 0xe8ecf2) if resolved_light else (0x282c33, 0x2b3038, 0x3b414d)
        if actual == list(map(rgb, colors)):
            light = resolved_light
            break
        assert time.monotonic() < deadline, (actual, colors)
    pixels = Counter(dict((color, count) for count, color in image.crop((380, 34, 1280, 700)).getcolors(600000)))
    for color in ([0xedf0f5, 0xe8eef7, 0xeef3fa]
                  if light else [0x282c33, 0x1e2229, 0x2f343e]):
        assert pixels[rgb(color)] > 8, f"Missing themed color {color:06x}"
    # Small glyphs need not contain many fully opaque pixels under every
    # rasterizer. Keep surface checks exact, but admit a two-level RGB error
    # for syntax ink (including near-opaque antialiasing under wgpu/lavapipe).
    for color in ([0x245da8, 0x885013] if light else
                  [0xb477cf, 0x73ade9, 0x6eb4bf, 0xbf956a, 0xa1c181, 0x5d636f]):
        count = glyph_pixel_count(pixels, color)
        assert count > 8, f"Missing syntax color {color:06x}: {count} near-opaque pixels"
    assert image.getpixel((385, 180)) == rgb(0xedf0f5 if light else 0x1e2229)
    assert image.getpixel((350, 180)) == rgb(0xffffff if light else 0x282c33)
    ui.image(name)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    original = ("plain text\n\n```rust\nfn main() { let number: i32 = 42; let text = \"hello\"; }\n// comment\n```\n\n"
                "> [!NOTE]\n> quote\n\n| H | V |\n| --- | --- |\n| a | b |\n")
    with tempfile.TemporaryDirectory() as fixture, session(
        original, args.screenshots, additional=(original,), duplicate=True,
        environment=isolated_environment(Path(fixture), theme="dark", card_layout=True),
    ) as ui:
        first = ui.document
        second = first.parent / "extra-0.md"
        check_palette(ui, False, "theme-dark")
        ui.key("ctrl+Home", "End")
        ui.key("shift+Home")
        # One Dark uses a translucent selection (#74ade83d), not a solid blue.
        expected = tuple(round((a * 61 + b * 194) / 255) for a, b in zip(rgb(0x74ade8), rgb(0x282c33)))
        wait_image(ui, lambda image: any(
            all(abs(a - b) <= 1 for a, b in zip(color, expected))
            for _, color in image.crop((382, 34, 465, 68)).getcolors(3000)
        ), "theme-dark-selection")
        ui.key("End")
        ui.type("X")
        ui.choose_theme("light")
        check_palette(ui, True, "theme-light")
        ui.saved(lambda s: s == original.replace("plain text", "plain textX", 1))
        ui.key("ctrl+z")
        ui.saved(lambda s: s == original)
        ui.key("ctrl+Tab")
        ui.document = second
        check_palette(ui, True, "theme-light-second-tab")
        ui.choose_theme("dark")
        check_palette(ui, False, "theme-dark-second-tab")
        ui.key("ctrl+Tab")
        ui.document = first
        check_palette(ui, False, "theme-dark-restored")
        # System mode can resolve either way in the user's desktop session.
        ui.choose_theme("system")
        check_palette(ui, None, "theme-system")
        ui.choose_theme("light")
        ui.key("ctrl+Home", "End")
        ui.type("Q")
        ui.key("ctrl+w")
        wait_image(ui, lambda image: image.getpixel((510, 420)) == rgb(0xffffff),
                   "theme-light-prompt")
        ui.key("Escape")
        ui.key("ctrl+z")
        ui.saved(lambda s: s == original)
        # Menu background must use the same active palette.
        sp.run(["xdotool", "mousemove", "--window", ui.window, "500", "80", "click", "3"], check=True)
        time.sleep(0.3)
        wait_image(ui, lambda image: image.getpixel((505, 140)) == rgb(0xffffff),
                   "theme-light-menu")
        ui.key("Escape")
        rendered = ui.image().crop((380, 65, 900, 350)).tobytes()
        ui.key("ctrl+slash")
        # Both modes share the light editor card. Verify the rendering also
        # changes, rather than accepting a no-op with the same background.
        wait_image(ui, lambda image: (
            image.getpixel((300, 65)) == rgb(0xffffff)
            and image.crop((380, 65, 900, 350)).tobytes() != rendered
        ), "theme-light-source")
        ui.key("ctrl+slash")
        ui.saved(lambda s: s == original)
        assert second.read_text() == original
        print("PASS: dark/light/system selection, syntax/table/quote colors, global tabs, prompts, menus, unchanged content and undo")


if __name__ == "__main__":
    with Path("target/.gui-test.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        main()
