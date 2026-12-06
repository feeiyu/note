"""Actual pointer gestures and reading-anchor regression on Linux X11/XWayland."""
import fcntl
from pathlib import Path
import subprocess as sp
import time

from PIL import ImageChops
from native_session import session
from window_frame_smoke import geometry, control, wait, prop


def drag(ui, x, y, dx, dy):
    ui.focus()
    sp.run(["xdotool", "windowraise", ui.window], check=True)
    time.sleep(0.2)
    sp.run(["xdotool", "mousemove", "--sync", "--window", ui.window, str(x), str(y),
            "mousedown", "1"], check=True)
    time.sleep(0.25)
    try:
        # First motion starts native title-bar dragging; the following steps
        # exercise the gesture while the pointer moves both inside and outside.
        for _ in range(10):
            sp.run(["xdotool", "mousemove_relative", "--sync", "--",
                    str(dx // 10), str(dy // 10)], check=True)
            time.sleep(0.04)
    finally:
        sp.run(["xdotool", "mouseup", "1"], check=True)
    time.sleep(0.5)


def reading_strip(ui, name):
    image = ui.image(name)
    inset = 0 if "MAXIMIZED_VERT" in prop(ui) else 9
    width = image.width - inset * 2 - 224
    left = int(inset + 224 + max(60, (width - 900) / 2))
    return image.crop((left, inset + 34, left + 300, inset + 34 + 100))


def main():
    source = "".join(f"Reading marker {n:04d} unchanged\n" for n in range(500))
    with session(source, Path("target/window-gestures")) as ui:
        image = ui.image("title")
        title = (59, 65, 77)
        assert all(image.getpixel(p) == title for p in [(65, 15), (600, 15), (image.width - 20, 15)])
        assert image.getpixel((120, 15)) != title, "The active tab remains distinct"

        before = geometry(ui)
        drag(ui, 650, 26, 80, 60)
        moved = geometry(ui)
        assert moved["X"] > before["X"] + 30 and moved["Y"] > before["Y"] + 20, (before, moved)
        # A tab click/drag is not a window drag.
        before = geometry(ui)
        drag(ui, 120, 26, 30, 0)
        assert geometry(ui) == before

        for corner, dx, dy in [(False, -100, 0), (True, -60, -60), (True, 80, 60)]:
            ui.image(f"before-resize-{dx}")
            before = geometry(ui)
            drag(ui, before["WIDTH"] - 4,
                 before["HEIGHT"] - 4 if corner else before["HEIGHT"] // 2, dx, dy)
            after = geometry(ui)
            assert abs(after["WIDTH"] - before["WIDTH"] - dx) <= 4, (before, after)
            if corner:
                assert abs(after["HEIGHT"] - before["HEIGHT"] - dy) <= 4, (before, after)

        # Keep caret at document start but scroll the reading viewport away.
        original = reading_strip(ui, "start")
        sp.run(["xdotool", "mousemove", "--window", ui.window, "700", "350",
                "click", "--repeat", "24", "--delay", "35", "5"], check=True)
        time.sleep(0.5)
        anchor = reading_strip(ui, "scrolled")
        assert ImageChops.difference(original, anchor).getbbox(), "Fixture must scroll away from caret"
        control(ui, 54)
        wait(lambda: "MAXIMIZED_VERT" in prop(ui))
        assert ImageChops.difference(anchor, reading_strip(ui, "maximized")).getbbox() is None
        control(ui, 54)
        wait(lambda: "MAXIMIZED_VERT" not in prop(ui))
        assert ImageChops.difference(anchor, reading_strip(ui, "restored")).getbbox() is None
        before = geometry(ui)
        drag(ui, before["WIDTH"] - 4, before["HEIGHT"] // 2, -80, 0)
        assert ImageChops.difference(anchor, reading_strip(ui, "resized-scrolled")).getbbox() is None
        assert ui.document.read_text() == source
    print("PASS: uniform title, blank-area drag, tab isolation, edge/corner shrink/grow, reading anchor")


if __name__ == "__main__":
    with open("target/.gui-test.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        main()
