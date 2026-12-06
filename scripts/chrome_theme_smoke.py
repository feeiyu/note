"""Real-window theme relationships, tab separators and close-button states."""
import fcntl
from itertools import groupby
from pathlib import Path
import subprocess as sp
import tempfile
import time

from PIL import Image, ImageChops

from native_session import isolated_environment, session
from mermaid_smoke import wait_picture


def move(ui, x, y):
    ui.image()
    sp.run(["xdotool", "mousemove", "--sync", "--window", ui.window, str(x), str(y)], check=True)
    time.sleep(0.3)


def rgb(value):
    return (value >> 16, (value >> 8) & 255, value & 255)


class ChromeGeometry:
    """Translate the original client-decorated fixture into content coordinates.

    GPUI omits the 8px inset + 1px frame when X11 has no compositor.
    Detect the frame on two distant edges, never from text/antialiased pixels.
    """
    def __init__(self, image):
        frame_colors = {rgb(0x464b57), rgb(0xd1d9e0)}
        top = image.getpixel((image.width // 2, 8))
        left = image.getpixel((8, image.height // 2))
        self.offset = 0 if top == left and top in frame_colors else -9

    def point(self, x, y):
        return x + self.offset, y + self.offset

    def box(self, left, top, right, bottom):
        return (*self.point(left, top), *self.point(right, bottom))

    def bottom(self, image, distance):
        return image.height - distance - self.offset


def tab_span(image, y, background):
    """Read the active tab's solid fill above its label and close icon."""
    matches = (image.getpixel((x, y)) == background for x in range(image.width))
    spans = []
    start = 0
    for match, group in groupby(matches):
        width = sum(1 for _ in group)
        if match and width >= 32:
            spans.append((start, start + width))
        start += width
    assert len(spans) == 1, (y, background, spans)
    return spans[0]


def close_box(span, middle):
    x = span[1] - 20
    return (x - 8, middle - 8, x + 8, middle + 8)


def mark_size(image, box, background):
    crop = image.crop(box)
    ink = ImageChops.difference(crop, Image.new("RGB", crop.size, background)).getbbox()
    return (ink[2] - ink[0], ink[3] - ink[1]) if ink else (0, 0)


def assert_hovered_corner(image, edge, direction, top, bottom, document):
    # The area outside the active tab's curve should keep the neighbor's
    # hover color; inside the curve it should keep the active tab's fill.
    hover = image.getpixel((edge + 12 * direction, top))
    outside = (edge + 6 * direction, bottom - 4)
    inside = (edge + 2 * direction, bottom + 2)
    assert image.getpixel(outside) == hover, (outside, image.getpixel(outside), hover)
    assert image.getpixel(inside) == document, (inside, image.getpixel(inside), document)


def check_inactive_hover(ui, span, top, middle, strip, name, *, dirty=False):
    center = sum(span) // 2
    close_x = span[1] - 20
    tab_sample = (center, top)
    close_sample = (close_x, middle - 7)
    box = close_box(span, middle)

    move(ui, center, middle)
    tab = wait_picture(ui, lambda im: im.getpixel(tab_sample) != strip, f"{name}-tab")
    tab_color = tab.getpixel(tab_sample)
    assert tab.getpixel(close_sample) == tab_color
    mark = mark_size(tab, box, tab_color)
    low, high = (6, 7) if dirty else (8, 10)
    assert all(low <= side <= high for side in mark), mark

    move(ui, close_x, middle)
    close = wait_picture(ui, lambda im: im.getpixel(close_sample) != tab_color, f"{name}-button")
    assert close.getpixel(tab_sample) == tab_color
    mark = mark_size(close, box, close.getpixel(close_sample))
    assert all(8 <= side <= 10 for side in mark), mark

    move(ui, center, middle)
    wait_picture(ui, lambda im: im.crop(box).tobytes() == tab.crop(box).tobytes(),
                 f"{name}-leave-button")
    return close


def fixture(directory, appearance):
    return isolated_environment(directory, theme=appearance, card_layout=True)


def check_chrome(environment, appearance, title, strip, outline, document):
    source = "# Heading\n\nBody\n"
    with session(source, Path("target/chrome-theme"), additional=(source,), duplicate=True,
                 environment=environment) as ui:
        geometry = ChromeGeometry(ui.image())
        point = geometry.point
        move(ui, 700, 400)
        image = wait_picture(ui, lambda im: im.getpixel(point(800, 15)) == rgb(title)
                             and im.getpixel(point(700, 400)) == rgb(document),
                             f"{appearance}-idle")
        assert image.getpixel(point(100, 200)) == rgb(outline)
        assert image.getpixel(point(700, 48)) == rgb(strip)
        assert image.getpixel((700, geometry.bottom(image, 20))) == rgb(title)
        # Current tabs live below the 34px window title bar and are content-sized.
        tab_top = point(0, 48)[1]
        tab_middle = point(0, 60)[1]
        tab_bottom = point(0, 76)[1]
        initial = tab_span(image, tab_top, rgb(document))
        ui.key("ctrl+Tab")
        switched = wait_picture(ui, lambda im: im.getpixel((sum(initial) // 2, tab_top)) == rgb(strip),
                                f"{appearance}-switch-tab")
        first, second = sorted((initial, tab_span(switched, tab_top, rgb(document))))
        assert first[1] <= second[0], (first, second)
        first_center, second_center = (sum(span) // 2 for span in (first, second))
        ui.click(second_center, tab_middle)
        wait_picture(ui, lambda im: im.getpixel((second_center, tab_top)) == rgb(document),
                     f"{appearance}-click-tab")
        ui.click(first_center, tab_middle)
        move(ui, 700, 400)
        image = wait_picture(ui, lambda im: im.getpixel((first_center, tab_top)) == rgb(document),
                             f"{appearance}-restore-tab")
        assert image.getpixel((first_center, tab_bottom)) == rgb(document)
        assert image.getpixel((second_center, tab_bottom)) == rgb(strip)
        active_close, inactive_close = (close_box(span, tab_middle) for span in (first, second))
        active_symbol = image.crop(active_close).tobytes()
        assert all(8 <= side <= 10 for side in mark_size(image, active_close, rgb(document)))
        assert mark_size(image, inactive_close, rgb(strip)) == (0, 0)
        hovered = check_inactive_hover(ui, second, tab_top, tab_middle, rgb(strip),
                                       f"{appearance}-hover-inactive-saved")
        assert hovered.crop(active_close).tobytes() == active_symbol
        assert_hovered_corner(hovered, first[1], 1, tab_top, tab_bottom, rgb(document))
        move(ui, 700, 400)

        # Active tabs still show a close icon on tab hover, even with edits.
        ui.key("ctrl+End")
        ui.type("unsaved")
        dirty = wait_picture(ui, lambda im: im.crop(active_close).tobytes() != active_symbol,
                             f"{appearance}-unsaved-tab")
        dot = dirty.crop(active_close)
        assert all(6 <= side <= 7 for side in mark_size(dirty, active_close, rgb(document)))
        label = (first[0], tab_top, active_close[0], tab_bottom)
        assert dirty.crop(label).tobytes() == image.crop(label).tobytes()
        assert tab_span(dirty, tab_top, rgb(document)) == first
        move(ui, first_center, tab_middle)
        wait_picture(ui, lambda im: im.crop(active_close).tobytes() == active_symbol,
                     f"{appearance}-hover-unsaved-tab")
        move(ui, 700, 400)
        wait_picture(ui, lambda im: im.crop(active_close).tobytes() == dot.tobytes(),
                     f"{appearance}-leave-unsaved-tab")

        # An inactive dirty tab keeps its dot until the pointer reaches the button.
        ui.key("ctrl+Tab")
        inactive = wait_picture(ui, lambda im: im.getpixel((first_center, tab_top)) == rgb(strip),
                                f"{appearance}-inactive-unsaved-tab")
        assert all(6 <= side <= 7 for side in mark_size(inactive, active_close, rgb(strip)))
        hovered = check_inactive_hover(ui, first, tab_top, tab_middle, rgb(strip),
                                       f"{appearance}-hover-inactive-unsaved", dirty=True)
        assert_hovered_corner(hovered, second[0], -1, tab_top, tab_bottom, rgb(document))
        move(ui, 700, 400)
        ui.key("ctrl+Tab")
        saved = ui.saved(lambda text: "unsaved" in text)
        clean = wait_picture(ui, lambda im: im.crop(active_close).tobytes() == active_symbol,
                             f"{appearance}-saved-tab")

        # The inactive tab closes without activating it or editing the first file.
        ui.click(second[1] - 20, tab_middle)
        move(ui, 700, 400)
        after = ui.image(f"{appearance}-closed-inactive")
        assert tab_span(after, tab_top, rgb(document)) == first
        second_tab = (second[0], tab_top, second[1] + 40, tab_bottom)
        assert after.crop(second_tab).tobytes() != clean.crop(second_tab).tobytes()
        assert ui.document.read_text() == saved


def main():
    for appearance, title, strip, outline, document in [
        ("dark", 0x3b414d, 0x2b3038, 0x2b3038, 0x282c33),
        ("light", 0xf6f8fa, 0xeaeef2, 0xf6f8fa, 0xffffff),
    ]:
        with tempfile.TemporaryDirectory(prefix="note-chrome-") as directory:
            check_chrome(fixture(Path(directory), appearance), appearance, title, strip, outline, document)
    print("PASS: theme surfaces, tab switching, and hover states at buttons and joined corners")


if __name__ == "__main__":
    with open("target/.gui-test.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        main()
