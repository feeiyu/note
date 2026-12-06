"""Sample actual GPUI pixels while typing, without waiting for parsing.

Build Note, then run `python3 scripts/code_block_flicker.py`.
Requires Linux X11/XWayland, libX11 and xdotool. Focuses its own test window.
The crop is an unchanged Rust fragment; both background and glyph colors must
remain identical during prose edits and edits elsewhere inside the code block.
"""
import ctypes as c
import ctypes.util
import fcntl
import hashlib
from itertools import groupby
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time

from native_session import Session, isolated_environment


class XImage(c.Structure):
    _fields_ = [
        ("width", c.c_int), ("height", c.c_int), ("xoffset", c.c_int),
        ("format", c.c_int), ("data", c.c_void_p), ("byte_order", c.c_int),
        ("bitmap_unit", c.c_int), ("bitmap_bit_order", c.c_int),
        ("bitmap_pad", c.c_int), ("depth", c.c_int), ("bytes_per_line", c.c_int),
        ("bits_per_pixel", c.c_int),
    ]


CODE_BACKGROUND = 0x1e2229
EDITOR_BACKGROUND = 0x282c33


def code_crop(width, height, pixel):
    """Locate this fixture's code block, not the surrounding workspace.

    Its center column is beyond the short source lines. The code background
    must be bounded above/below by the editor background. Find the four body
    lines by their visible ink, then skip the editable comment and observe
    fn/let/}, without assuming a fixed line height or header.
    """
    center = width // 2
    candidates = []
    start = None
    for y in range(height + 1):
        color = pixel(center, y) if y < height else None
        if color == CODE_BACKGROUND:
            if start is None:
                start = y
        elif start is not None:
            if (y - start >= 32 and start > 0
                    and pixel(center, start - 1) == EDITOR_BACKGROUND
                    and color == EDITOR_BACKGROUND):
                candidates.append((start, y))
            start = None
    assert len(candidates) == 1, f"Expected one code block, found {candidates}"
    top, bottom = candidates[0]

    def background_span(y):
        left, right = center, center + 1
        while left > 0 and pixel(left - 1, y) == CODE_BACKGROUND:
            left -= 1
        while right < width and pixel(right, y) == CODE_BACKGROUND:
            right += 1
        return left, right

    left, right = max(map(background_span, range(top, bottom)), key=lambda span: span[1] - span[0])
    assert right - left > 208, "Code block is too narrow for the fixture"
    x = left + 4

    def has_ink(y):
        # Ignore rounded corners and controls on the right of the block.
        return any(pixel(xx, y) != CODE_BACKGROUND for xx in range(left + 8, min(left + 192, center)))

    bands = [list(ys) for ink, ys in groupby(range(top + 4, bottom - 4), has_ink) if ink]
    assert len(bands) == 4, f"Expected four code glyph bands, found {len(bands)}"
    y = (bands[0][-1] + bands[1][0] + 1) // 2
    return x, y, right - left - 8, bands[-1][-1] + 1 - y


def main():
    lib = c.CDLL(ctypes.util.find_library("X11"))
    lib.XOpenDisplay.argtypes = [c.c_char_p]
    lib.XOpenDisplay.restype = c.c_void_p
    lib.XGetImage.argtypes = [c.c_void_p, c.c_ulong, c.c_int, c.c_int,
                             c.c_uint, c.c_uint, c.c_ulong, c.c_int]
    lib.XGetImage.restype = c.POINTER(XImage)
    lib.XDestroyImage.argtypes = [c.POINTER(XImage)]
    lib.XGetPixel.argtypes = [c.POINTER(XImage), c.c_int, c.c_int]
    lib.XGetPixel.restype = c.c_ulong
    lib.XCloseDisplay.argtypes = [c.c_void_p]
    display = lib.XOpenDisplay(None)
    assert display, "No X11 display"
    with tempfile.TemporaryDirectory(prefix="note-flicker-") as directory:
        path = Path(directory) / "flicker.md"
        source = ("edit here\n\n```rust\n// edit code here\n"
                  "fn main() {\n    let answer = 42;\n}\n```\n")
        path.write_text(source, encoding="utf-8")
        environment = isolated_environment(Path(directory), theme="dark", card_layout=False)
        with (Path(directory) / "app.log").open("w+") as log:
            app = sp.Popen(["target/debug/note", str(path)],
                           env={**os.environ, "WAYLAND_DISPLAY": "", **environment},
                           stdout=log, stderr=log)
            try:
                deadline = time.monotonic() + 10
                while True:
                    result = sp.run(["xdotool", "search", "--all", "--onlyvisible",
                                     "--pid", str(app.pid), "--name", "^Note"],
                                    capture_output=True, text=True)
                    ids = result.stdout.splitlines()
                    if result.returncode == 0 and len(ids) == 1:
                        window = ids[0]
                        break
                    assert app.poll() is None and time.monotonic() < deadline
                    time.sleep(0.05)
                sp.run(["xdotool", "windowraise", window], check=True)
                sp.run(["xdotool", "windowfocus", "--sync", window], check=True)
                time.sleep(1)

                def keys(*values):
                    focused = sp.check_output(["xdotool", "getwindowfocus"], text=True).strip()
                    assert focused == window, "Refusing to type into another window"
                    sp.run(["xdotool", "key", "--delay", "60", *values], check=True)
                    time.sleep(0.2)

                geometry = sp.check_output(["xdotool", "getwindowgeometry", "--shell", window], text=True)
                geometry = dict(line.split("=", 1) for line in geometry.splitlines())
                width, height = int(geometry["WIDTH"]), int(geometry["HEIGHT"])
                image = lib.XGetImage(display, int(window), 0, 0, width, height,
                                      c.c_ulong(-1).value, 2)
                assert image, "XGetImage failed while locating code"
                try:
                    x, y, crop_width, crop_height = code_crop(
                        width, height,
                        lambda xx, yy: lib.XGetPixel(image, xx, yy) & 0xFFFFFF,
                    )
                finally:
                    lib.XDestroyImage(image)
                print(f"Observed code crop: {x},{y} {crop_width}x{crop_height}")

                def capture():
                    image = lib.XGetImage(display, int(window), x, y, crop_width,
                                          crop_height, c.c_ulong(-1).value, 2)
                    assert image, "XGetImage failed"
                    try:
                        pixel = lib.XGetPixel(image, 0, 0) & 0xFFFFFF
                        assert pixel == CODE_BACKGROUND, f"Code background disappeared: {pixel:#x}"
                        data = c.string_at(image.contents.data,
                                           image.contents.bytes_per_line * image.contents.height)
                        return hashlib.sha256(data).digest()
                    finally:
                        lib.XDestroyImage(image)

                failures = 0
                suffix = "x" * 16
                prose_edited = source.replace("edit here", f"edit here{suffix}")
                code_edited = prose_edited.replace("// edit code here", f"// edit code here{suffix}")
                insert = ["type", "--clearmodifiers", "--delay", "60", "--", suffix]
                ui = Session(window, path, None)
                # The Markdown separator and opening fence have no caret stop.
                for name, navigation, action, expected in [
                    ("edit outside code", ("ctrl+Home", "End"), insert, prose_edited),
                    ("edit inside code", ("ctrl+Home", "Down", "End"), insert, code_edited),
                    ("delete inside code", ("End",),
                     ["key", "--repeat", "16", "--repeat-delay", "60", "BackSpace"], prose_edited),
                    ("undo code edits", ("End",),
                     ["key", "--repeat", "16", "--repeat-delay", "60", "ctrl+z"], code_edited),
                    # Keep the caret before the deletions so it cannot drift
                    # into the observed (otherwise unchanged) code fragment.
                    ("redo code edits", ("Home",),
                     ["key", "--repeat", "16", "--repeat-delay", "60", "ctrl+y"], prose_edited),
                ]:
                    keys(*navigation)
                    reference = capture()
                    typing = sp.Popen(["xdotool", *action])
                    deadline = time.monotonic() + 10
                    settled = None
                    samples = changed = 0
                    try:
                        while True:
                            if typing.poll() is not None and settled is None:
                                assert typing.returncode == 0
                                settled = time.monotonic() + 0.3
                            if settled is not None and time.monotonic() >= settled:
                                break
                            assert time.monotonic() < deadline
                            try:
                                changed += capture() != reference
                            except AssertionError as error:
                                if not str(error).startswith("Code background disappeared"):
                                    raise
                                changed += 1
                            samples += 1
                            time.sleep(0.005)
                    finally:
                        if typing.poll() is None:
                            typing.terminate()
                        typing.wait(timeout=5)
                    assert samples >= 30, "Insufficient frame samples"
                    print(f"{name}: {samples} samples, {changed} changed code frames")
                    failures += changed
                    # A stable crop is not a pass if input went to the wrong
                    # row or the window ignored the shortcut.
                    ui.saved(lambda actual: actual == expected)
                assert failures == 0, f"Code block flickered in {failures} sampled frames"
                print("PASS: unchanged code pixels stayed stable throughout editing")
            finally:
                app.terminate()
                app.wait(timeout=5)
                lib.XCloseDisplay(display)
                log.seek(0)
                output = log.read()
                if output:
                    print(output)


if __name__ == "__main__":
    with Path("target/.gui-test.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        main()
