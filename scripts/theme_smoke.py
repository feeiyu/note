"""Real GPUI pixels: global theme switching, syntax, tables, menus and prompts.

Run after cargo build --locked -p note. Requires X11/XWayland, xdotool,
xwd and Pillow, like the other real-window regression scripts.
"""
import argparse
import fcntl
from pathlib import Path
import subprocess as sp
import tempfile
import time

from native_session import isolated_environment, session


def rgb(value):
    return (value >> 16, (value >> 8) & 255, value & 255)


def background(image, box):
    """Sample the exact dominant fill, not a single pixel of text or a caret."""
    region = image.crop(box)
    return max(region.getcolors(region.width * region.height))[1]


def surface_colors(image):
    # Stay below the tabs and sample across the title, including when the
    # centered filename changes or a dirty indicator shifts the text.
    return (background(image, (270, 380, image.width - 40, 440)),
            background(image, (30, 120, 200, 200)),
            background(image, (100, 12, image.width - 150, 28)))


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
        actual = surface_colors(image)
        resolved_light = actual[0] == rgb(0xffffff) if light is None else light
        colors = (0xffffff, 0xf6f8fa, 0xf6f8fa) if resolved_light else (0x282c33, 0x2b3038, 0x3b414d)
        if actual == tuple(map(rgb, colors)):
            light = resolved_light
            break
        assert time.monotonic() < deadline, (actual, colors)
    # The code, quote and table share a left edge. Locate it inside the
    # editor, not in the sidebar (which uses the light code fill too).
    code = rgb(0xf6f8fa if light else 0x1e2229)
    left = next((x for x in range(260, image.width - 40)
                 if image.getpixel((x, 160)) == code), None)
    assert left is not None, f"Missing code panel: {name}"
    assert background(image, (left - 10, 145, left, 180)) == actual[0]
    assert background(image, (left, 145, left + 500, 180)) == code
    # Check each block separately: One Light shares the code and header fill,
    # while One Dark shares the quote and header fill.
    assert background(image, (left, 230, left + 3, 250)) == rgb(0x0969da if light else 0x74ade8)
    assert background(image, (left + 10, 230, left + 150, 250)) == rgb(0xffffff if light else 0x2f343e)
    assert background(image, (left, 294, left + 150, 307)) == rgb(0xf6f8fa if light else 0x2f343e)
    panel = image.crop((left, 125, image.width - 40, 205))
    pixels = {color: count for count, color in panel.getcolors(panel.width * panel.height)}
    # Small glyphs need not contain many fully opaque pixels under every
    # rasterizer. Keep surface checks exact, but admit a two-level RGB error
    # for syntax ink (including near-opaque antialiasing under wgpu/lavapipe).
    for color in ([0xcf222e, 0x6639ba, 0x953800, 0x0550ae, 0x0a3069, 0x59636e] if light else
                  [0xb477cf, 0x73ade9, 0x6eb4bf, 0xbf956a, 0xa1c181, 0x5d636f]):
        count = glyph_pixel_count(pixels, color)
        assert count > 8, f"Missing syntax color {color:06x}: {count} near-opaque pixels"
    if ui.images:
        image.save(ui.images / f"{name}.png")
    return left


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    if args.screenshots:
        args.screenshots.mkdir(parents=True, exist_ok=True)
    original = ("plain text\n\n```rust\nfn main() { let number: i32 = 42; let text = \"hello\"; }\n// comment\n```\n\n"
                "> [!NOTE]\n> quote\n\n| H | V |\n| --- | --- |\n| a | b |\n")
    with tempfile.TemporaryDirectory() as fixture, session(
        original, args.screenshots, additional=(original,), duplicate=True,
        environment=isolated_environment(Path(fixture), theme="dark", card_layout=True),
    ) as ui:
        first = ui.document
        second = first.parent / "extra-0.md"
        left = check_palette(ui, False, "theme-dark")
        ui.key("ctrl+Home", "End")
        ui.key("shift+Home")
        # One Dark uses a translucent selection (#74ade83d), not a solid blue.
        expected = tuple(round((a * 61 + b * 194) / 255) for a, b in zip(rgb(0x74ade8), rgb(0x282c33)))
        wait_image(ui, lambda image: all(
            abs(a - b) <= 1 for a, b in zip(background(image, (left, 96, left + 64, 110)), expected)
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
        wait_image(ui, lambda image: image.getpixel((image.width // 2, image.height // 2 - 60)) == rgb(0xffffff)
                   and surface_colors(image)[0] != rgb(0xffffff),
                   "theme-light-prompt")
        ui.key("Escape")
        ui.key("ctrl+z")
        ui.saved(lambda s: s == original)
        # Menu background must use the same active palette.
        sp.run(["xdotool", "mousemove", "--window", ui.window, "500", "100", "click", "3"], check=True)
        time.sleep(0.3)
        wait_image(ui, lambda image: background(image, (510, 110, 670, 128)) == rgb(0xddf4ff)
                   and background(image, (510, 140, 670, 180)) == rgb(0xffffff),
                   "theme-light-menu")
        ui.key("Escape")
        rendered = ui.image().crop((380, 65, 900, 350)).tobytes()
        ui.key("ctrl+slash")
        # Both modes share the light editor card. Verify the rendering also
        # changes, rather than accepting a no-op with the same background.
        wait_image(ui, lambda image: (
            surface_colors(image)[0] == rgb(0xffffff)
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
