"""Shared X11 session for optional native/GPU diagnostics, not UI regressions.

Behavioral regressions belong in #[gpui::test]; see docs/testing.md.
"""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import sqlite3
import struct
import subprocess as sp
import tempfile
import time


def isolated_environment(directory, **settings):
    config, data = directory / "config", directory / "data"
    for channel in ("note", "note-preview", "note-dev"):
        path = config / channel / "settings.json"
        path.parent.mkdir(parents=True)
        path.write_text(json.dumps(settings), encoding="utf-8")
        database = data / channel / "db" / "session.sqlite"
        database.parent.mkdir(parents=True)
        # A supported empty legacy session skips first run. Let Note migrate it.
        db = sqlite3.connect(database)
        try:
            db.executescript("""
                CREATE TABLE session (id INTEGER PRIMARY KEY, roots TEXT NOT NULL, active INTEGER NOT NULL);
                CREATE TABLE documents (position INTEGER PRIMARY KEY, json TEXT NOT NULL);
                INSERT INTO session VALUES (1, '[]', 0);
                PRAGMA user_version=1;
            """)
        finally:
            db.close()
    return {"XDG_CONFIG_HOME": str(config), "XDG_DATA_HOME": str(data)}


def table_header_bounds(image):
    """Find the dark-theme fixture's header independently of pane/window size."""
    from PIL import ImageChops
    header = (0x2f, 0x34, 0x3e)
    channels = [channel.point(lambda value: 255 if value == color else 0)
                for channel, color in zip(image.convert("RGB").split(), header)]
    mask = ImageChops.multiply(ImageChops.multiply(channels[0], channels[1]), channels[2])
    bounds = mask.getbbox()
    assert bounds is not None, "No table header found in the test window"
    left, top, right, bottom = bounds
    assert right - left > 100 and bottom - top >= 30, f"Invalid header bounds: {bounds}"
    return bounds


class Session:
    def __init__(self, window, document, images):
        self.window, self.document, self.images = window, document, images

    def focus(self):
        sp.run(["xdotool", "windowfocus", "--sync", self.window], check=True)
        assert sp.check_output(["xdotool", "getwindowfocus"], text=True).strip() == self.window

    def key(self, *keys):
        self.focus()
        # GPUI reads XKB modifier state while handling events. Keep modifiers
        # down across a compositor frame rather than racing their release.
        sp.run(["xdotool", "key", "--delay", "60", *keys], check=True)
        time.sleep(0.15)

    def type(self, text):
        self.focus()
        assert "\n" not in text
        sp.run(["xdotool", "type", "--clearmodifiers", "--delay", "35", "--", text], check=True)
        time.sleep(0.15)

    def saved(self, check):
        self.key("ctrl+s")
        deadline = time.monotonic() + 12
        retry = time.monotonic() + 0.5
        while True:
            text = self.document.read_text()
            if check(text):
                return text
            if time.monotonic() >= deadline:
                if self.images:
                    self.image("failure")
                raise AssertionError(repr(text))
            # A previous atomic save may have written the file before its UI
            # completion callback runs. Retry after that in-flight save settles.
            if time.monotonic() >= retry:
                self.key("ctrl+s")
                retry = time.monotonic() + 0.5
            time.sleep(0.02)

    def image(self, name=None):
        from PIL import Image
        self.focus()
        sp.run(["xdotool", "windowraise", self.window], check=True)
        time.sleep(0.3)
        raw = self.document.parent / "capture.xwd"
        sp.run(["xwd", "-id", self.window, "-silent", "-out", str(raw)], check=True)
        data = raw.read_bytes()
        header = struct.unpack(">25I", data[:100])
        image = Image.frombytes("RGB", (header[4], header[5]),
                               data[header[0] + header[19] * 12:],
                               "raw", "BGRX" if header[11] == 32 else "BGR", header[12], 1)
        if name and self.images:
            self.images.mkdir(parents=True, exist_ok=True)
            image.save(self.images / f"{name}.png")
        return image

    def click(self, x, y):
        self.focus()
        sp.run(["xdotool", "mousemove", "--sync", "--window", self.window, str(x), str(y)], check=True)
        time.sleep(0.08)
        sp.run(["xdotool", "click", "1"], check=True)
        time.sleep(0.2)

    def menu_action(self, index, x=500, y=80):
        # y=50 is the card's top padding, outside document-surface's
        # mouse handler. Use the first text row in this fixed-size fixture.
        self.focus()
        sp.run(["xdotool", "mousemove", "--window", self.window,
                str(x), str(y), "click", "3"], check=True)
        time.sleep(0.2)
        self.key(*(["Down"] * index), "Return")

    def choose_theme(self, theme):
        """Use the Settings picker in an isolated diagnostic session."""
        index = ("dark", "light", "system").index(theme)
        pid = sp.check_output(["xdotool", "getwindowpid", self.window], text=True).strip()
        def windows():
            return set(sp.check_output(["xdotool", "search", "--all", "--onlyvisible",
                                        "--pid", pid], text=True).splitlines())

        before = windows()
        self.key("ctrl+comma")
        deadline = time.monotonic() + 5
        while not (opened := windows() - before):
            assert time.monotonic() < deadline, "Settings window did not open"
            time.sleep(0.05)
        window, = opened
        picker = Session(window, self.document, self.images)
        picker.type("One Light")  # Only the appearance page and its theme field match.
        # The picker is the last tab stop, even when a Reset button precedes it.
        picker.key("shift+Tab", "Return")
        # Arrow navigation wraps, so start from the first option explicitly.
        picker.key("Home", *(["Down"] * index), "Return", "Escape")


@contextmanager
def session(text, images, additional=(), duplicate=False, *, environment=None):
    with tempfile.TemporaryDirectory(prefix="note-native-") as temporary:
        directory = Path(temporary)
        document = directory / "test.md"
        document.write_text(text)
        paths = [document]
        for index, contents in enumerate(additional):
            path = directory / f"extra-{index}.md"
            path.write_text(contents)
            paths.append(path)
        if duplicate:
            paths.append(document)
        with (directory / "app.log").open("w+") as log:
            app = sp.Popen(["target/debug/note", *map(str, paths)],
                           env={**os.environ, "WAYLAND_DISPLAY": "", **(environment or {})},
                           stdout=log, stderr=log)
            try:
                deadline = time.monotonic() + 10
                while True:
                    result = sp.run(["xdotool", "search", "--all", "--onlyvisible",
                                     "--pid", str(app.pid), "--name", "^Note"], capture_output=True, text=True)
                    windows = result.stdout.splitlines()
                    if result.returncode == 0 and len(windows) == 1:
                        break
                    assert app.poll() is None and time.monotonic() < deadline
                    time.sleep(0.05)
                time.sleep(0.7)
                ui = Session(windows[0], document, images)
                # open_path already focuses the requested editor. Clicking a
                # fixed position can activate another tab before the test starts.
                ui.focus()
                yield ui
            finally:
                app.terminate()
                app.wait(timeout=5)
                log.seek(0)
                output = log.read()
                if output:
                    print(output)
