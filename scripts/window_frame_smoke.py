"""Linux X11/XWayland: themed frame, vector controls, resize and close protection.

Requires X11/XWayland, xdotool, xwd and Pillow; see docs/testing.md.
Screenshots are retained under target/window-frame.
"""
import argparse
import fcntl
from pathlib import Path
import subprocess as sp
import time

from native_session import session


def prop(ui, name="_NET_WM_STATE"):
    return sp.check_output(["xprop", "-id", ui.window, name], text=True)


def geometry(ui):
    values = sp.check_output(["xdotool", "getwindowgeometry", "--shell", ui.window], text=True)
    return {k: int(v) for k, v in (line.split("=") for line in values.splitlines())}


def wait(predicate):
    deadline = time.monotonic() + 8
    while not predicate():
        assert time.monotonic() < deadline, "Window state did not change"
        time.sleep(0.1)
    time.sleep(0.6)  # Wait for compositor animation and GPUI layout.


def control(ui, offset):
    sp.run(["xdotool", "windowactivate", "--sync", ui.window], check=True)
    time.sleep(0.6)
    ui.image()  # Raise and synchronize the settled frame before hit testing.
    maximized = "MAXIMIZED_VERT" in prop(ui)
    ui.click(geometry(ui)["WIDTH"] - offset - (0 if maximized else 9),
             17 if maximized else 26)
    time.sleep(0.5)


def assert_border(ui, color, name):
    image = ui.image(name)
    w, h = image.size
    for position in [(8, h // 2), (w - 9, h // 2), (w // 2, 8), (w // 2, h - 9)]:
        assert image.getpixel(position) == color, (position, image.getpixel(position), color)
    return image


def theme(ui, index):
    ui.focus()
    sp.run(["xdotool", "mousemove", "--sync", "--window", ui.window, "500", "100",
            "click", "3"], check=True)
    time.sleep(0.8)
    ui.click(600, 118 + 28 * index)
    time.sleep(0.8)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--native-resize", action="store_true",
                        help="Also test compositor drag-resize; synthetic XWayland drags may be rejected")
    args = parser.parse_args()
    shots = Path("target/window-frame")
    with session("# Frame\n\nUnchanged\n", shots) as ui:
        assert_border(ui, (70, 75, 87), "dark")
        theme(ui, 17)
        assert_border(ui, (211, 217, 226), "light")
        theme(ui, 16)
        assert_border(ui, (70, 75, 87), "dark-again")
        control(ui, 54)  # Maximize
        wait(lambda: "MAXIMIZED_VERT" in prop(ui))
        enlarged = ui.image("maximized")
        assert enlarged.getpixel((0, enlarged.height // 2)) != (70, 75, 87)
        control(ui, 54)  # Restore
        wait(lambda: "MAXIMIZED_VERT" not in prop(ui))
        assert_border(ui, (70, 75, 87), "restored")
        # A compositor resize starts from the outer strip, not an editor gesture.
        before = geometry(ui)
        if args.native_resize:
            sp.run(["xdotool", "mousemove", "--sync", "--window", ui.window,
                    str(before["WIDTH"] - 4), str(before["HEIGHT"] // 2), "mousedown", "1"], check=True)
            time.sleep(0.2)
            sp.run(["xdotool", "mousemove_relative", "--sync", "--", "-90", "0"], check=True)
            time.sleep(0.3)
            sp.run(["xdotool", "mouseup", "1"], check=True)
        else:
            sp.run(["xdotool", "windowsize", ui.window, str(before["WIDTH"] - 90),
                    str(before["HEIGHT"])], check=True)
        wait(lambda: geometry(ui)["WIDTH"] < before["WIDTH"] - 30)
        assert_border(ui, (70, 75, 87), "resized")
        ui.click(500, 100)
        ui.key("ctrl+End")
        ui.type("unsaved")
        control(ui, 22)  # Close must prompt for unsaved edits.
        assert "Note" in sp.check_output(["xdotool", "getwindowname", ui.window], text=True)
        ui.image("close-prompt")
        ui.key("Escape")
        ui.saved(lambda text: "unsaved" in text)
        time.sleep(1.)  # The save completion callback clears the dirty flag.
        control(ui, 22)
        try:
            wait(lambda: sp.run(["xdotool", "getwindowname", ui.window],
                               capture_output=True).returncode != 0)
        except AssertionError:
            ui.image("close-failure")
            raise
    with session("Minimize\n", shots) as ui:
        control(ui, 86)
        wait(lambda: "Iconic" in prop(ui, "WM_STATE") or "HIDDEN" in prop(ui))
    print("PASS: dark/light frame, maximize/restore, resized layout, minimize, guarded close")
    if not args.native_resize:
        print("Native edge drag not checked; use --native-resize on a compatible compositor")


if __name__ == "__main__":
    with open("target/.gui-test.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        main()
