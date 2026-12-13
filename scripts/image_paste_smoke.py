"""Native X11 clipboard image -> local attachment -> preview and undo/redo.

Requires xclip, xdotool, xwd and Pillow. Uses the desktop clipboard with test data.
"""
from contextlib import contextmanager
import fcntl
from pathlib import Path
import re
import subprocess as sp
import time

from PIL import Image
from native_session import session
from mermaid_smoke import wait_picture


EMBED = re.compile(r"!\[图片\]\(\./assets/(pasted-image-[0-9]{14}(?:-[0-9]+)?\.png)\)")


@contextmanager
def clipboard_file(path, mime):
    owner = sp.Popen(
        ["xclip", "-selection", "clipboard", "-target", mime, "-in", "-quiet", str(path)],
        stdout=sp.DEVNULL, stderr=sp.DEVNULL)
    try:
        deadline = time.monotonic() + 5
        while True:
            result = sp.run(["xclip", "-selection", "clipboard", "-target", mime, "-out"],
                            capture_output=True, timeout=2)
            if result.returncode == 0 and result.stdout == path.read_bytes():
                break
            assert owner.poll() is None and time.monotonic() < deadline, "Clipboard owner not ready"
            time.sleep(0.05)
        yield
    finally:
        if owner.poll() is None:
            owner.terminate()
        owner.wait(timeout=5)


def main():
    images = Path("target/image-paste")
    original = "Before\nAfter\n"
    with session(original, images) as ui:
        fixture = ui.document.parent / "clipboard.png"
        Image.new("RGBA", (240, 120), (240, 80, 30, 255)).save(fixture)
        with clipboard_file(fixture, "image/png"):
            ui.key("ctrl+Home", "End", "ctrl+v")
            first = ui.saved(lambda text: len(EMBED.findall(text)) == 1)
            assert first.startswith("Before\n![图片](") and first.endswith("\n\nAfter\n"), first
            attachment = ui.document.parent / "assets" / EMBED.findall(first)[0]
            assert attachment.read_bytes() == fixture.read_bytes()
            wait_picture(ui, lambda im: any(count > 100 and color == (240, 80, 30)
                                           for count, color in im.getcolors(im.width * im.height)),
                         "pasted-preview")
            ui.key("ctrl+End", "ctrl+v")
            second = ui.saved(lambda text: len(EMBED.findall(text)) == 2)
            names = EMBED.findall(second)
            assert len(set(names)) == 2, "Repeated pastes must not overwrite attachments"
            ui.key("ctrl+z")
            ui.saved(lambda text: text == first)
            assert all((ui.document.parent / "assets" / name).exists() for name in names)
            ui.key("ctrl+y")
            ui.saved(lambda text: text == second)
            # Format, Paragraph, Insert, Cut, Copy, Paste.
            ui.menu_action(5, y=100)
            third = ui.saved(lambda text: len(EMBED.findall(text)) == 3)
            assert len(set(EMBED.findall(third))) == 3
        text_file = ui.document.parent / "clipboard.txt"
        text_file.write_text("ordinary paste")
        with clipboard_file(text_file, "UTF8_STRING"):
            ui.key("ctrl+End", "ctrl+v")
            ui.saved(lambda text: text == third + "ordinary paste")
        assert len(list((ui.document.parent / "assets").iterdir())) == 3
    print("PASS: native PNG clipboard, keyboard/menu paste, preview, unique files, undo/redo, text fallback")


if __name__ == "__main__":
    Path("target").mkdir(exist_ok=True)
    with Path("target/.gui-test.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        main()
