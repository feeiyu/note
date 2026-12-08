"""Capture real spring trails on X11/XWayland (xdotool, xwd, Pillow).

Run after cargo build --locked -p note. For isolated validation:
VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json \
xvfb-run -a -s '-screen 0 1920x1200x24' python3 scripts/cursor_smoke.py
"""
import argparse
from pathlib import Path
import struct
import subprocess
import tempfile
import time

from PIL import Image, ImageChops
from native_session import isolated_environment, session, table_header_bounds


CARET_RGB = (0xef, 0x4b, 0xd3)


def capture(window):
    raw = subprocess.check_output(["xwd", "-id", window, "-silent"])
    header = struct.unpack(">25I", raw[:100])
    return Image.frombytes(
        "RGB", (header[4], header[5]), raw[header[0] + header[19] * 12:],
        "raw", "BGRX" if header[11] == 32 else "BGR", header[12], 1,
    )


def caret_bounds(image, color=CARET_RGB):
    # Only the test caret uses this color; chrome can share the default accent.
    channels = [
        channel.point(lambda value: 255 if value == component else 0)
        for channel, component in zip(image.split(), color)
    ]
    mask = ImageChops.multiply(ImageChops.multiply(channels[0], channels[1]), channels[2])
    return mask.getbbox()


def record(ui, command, name, directory, min_height=28):
    ui.focus()
    frames = []
    process = subprocess.Popen(["xdotool", *command])
    try:
        deadline = time.monotonic() + 0.4
        while time.monotonic() < deadline:
            frames.append(capture(ui.window))
            time.sleep(0.005)
        assert process.wait(timeout=5) == 0
    finally:
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=5)
    if directory:
        directory.mkdir(parents=True, exist_ok=True)
        frames[0].save(
            directory / f"{name}.gif", save_all=True, append_images=frames[1:],
            duration=20, loop=0,
        )
    boxes = [box for frame in frames if (box := caret_bounds(frame))]
    # A rigid caret is 2px wide and at most 24px high. Require a deformed
    # polygon, not merely a caret present at the destination after the move.
    assert any(b[2] - b[0] > 5 and b[3] - b[1] > min_height for b in boxes), (
        f"{name}: no visible spring trail in {len(frames)} frames: {boxes}"
    )
    print(f"PASS: {name}, visible deformed trail captured in {len(frames)} frames")
    return boxes


def place_caret(ui, *keys):
    # The tab bar occupies the old click target; focus the document body.
    ui.click(445, 100)
    ui.key("ctrl+Home", *keys)
    assert caret_bounds(capture(ui.window)) is not None, "Editor caret is not visible"


def check_focus_handoffs(screenshots, environment):
    original = "".join(f"plain text row {row:03d} with enough room to click\n" for row in range(100))
    with session(original, None, environment=environment) as ui:
        place_caret(ui, *["Down"] * 5, "Right")
        record(ui, ["key", "--delay", "20", "ctrl+f"], "editor-to-find", screenshots)
        ui.type("unmatched query text")
        record(ui, ["key", "--delay", "20", "Home"], "within-find", screenshots,
               min_height=14)
        record(ui, ["key", "--delay", "20", "Escape"], "find-to-editor", screenshots)
        ui.key("ctrl+Home")
        # Wheel-scroll without moving the insertion point, then click visible text.
        subprocess.run(
            ["xdotool", "mousemove", "--window", ui.window, "750", "300",
             "click", "--repeat", "20", "--delay", "10", "5"],
            check=True,
        )
        time.sleep(0.3)
        assert caret_bounds(capture(ui.window)) is None, "Fixture did not hide the document caret"
        record(ui, ["mousemove", "--window", ui.window, "800", "300", "click", "1"],
               "offscreen-to-visible", screenshots)
        ui.saved(lambda text: text == original)
        print("PASS: focus handoffs and offscreen jumps leave document contents unchanged")


def check_table_entry(screenshots, environment):
    original = "before the table\n\n\n\n| first header | second header |\n| --- | --- |\n| first cell | second cell |\n"
    with session(original, None, environment=environment) as ui:
        place_caret(ui, "End")
        left, top, right, bottom = table_header_bounds(capture(ui.window))
        x, y = int(left + (right - left) * 0.75), (top + bottom) // 2
        boxes = record(
            ui, ["mousemove", "--window", ui.window, str(x), str(y), "click", "1"],
            "prose-to-table", screenshots,
        )
        assert any(b[1] < top - 5 and b[2] - b[0] > 5 and b[3] - b[1] > 28
                   for b in boxes), "Table entry trail was clipped to the destination cell"
        ui.saved(lambda text: text == original)
        print("PASS: table entry trail begins outside the destination cell")


def check_block_blink(environment):
    # The inverse glyph is white on blue; the ordinary glyph is black on
    # white. Compare ink bounds, not raw colors (antialiasing differs).
    samples = [("公式：$E=mc^2$。", 2), ("中文，中文", 2), ("中文。中文", 2),
               ("英中文", 1), ("AVATAR", 0), ("左（右", 1), ("ae\u0301b", 1), ("office", 1)]
    with session("\n".join(text for text, _ in samples), None, environment=environment) as ui:
        ui.click(445, 100)
        ui.key("ctrl+Home", "F6")
        for row, (text, column) in enumerate(samples):
            ui.key("g", "g", *(["j"] * row), "0", *(["l"] * column))
            on = off = box = None
            deadline = time.monotonic() + 3
            while time.monotonic() < deadline and (on is None or off is None):
                frame = capture(ui.window)
                bounds = caret_bounds(frame, (0, 0, 255))
                if bounds is None:
                    off = frame
                elif bounds[2] - bounds[0] > 2:
                    on, box = frame, bounds
                time.sleep(0.05)
            assert on and off, f"{text}: did not capture both blink phases"
            plain = off.crop(box).getchannel("R").point(lambda v: 255 if v < 253 else 0).getbbox()
            inverse = on.crop(box).getchannel("R").point(lambda v: 255 if v > 2 else 0).getbbox()
            assert plain and inverse and all(abs(a - b) <= 1 for a, b in zip(plain, inverse)), (
                f"{text}: ink shifted from {plain} to {inverse}"
            )
        print("PASS: inverse glyphs stay in place across real Vim block cursor blinks")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    caret = "#{:02x}{:02x}{:02x}".format(*CARET_RGB)
    for check in (check_focus_handoffs, check_table_entry):
        with tempfile.TemporaryDirectory(prefix="note-cursor-") as temporary:
            environment = isolated_environment(
                Path(temporary), theme="dark", cursor_animation=True, cursor_blink=False,
                theme_overrides={"One Dark": {"caret": caret}},
            )
            check(args.screenshots, environment)
    with tempfile.TemporaryDirectory(prefix="note-blink-") as temporary:
        environment = isolated_environment(
            Path(temporary), theme="light", cursor_animation=False, cursor_blink=True,
            theme_overrides={"One Light": {"caret": "#0000ff", "background": "#ffffff",
                                           "editor_text": "#000000"}},
        )
        check_block_blink(environment)


if __name__ == "__main__":
    main()
