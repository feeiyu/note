"""Compare menu icon and label ink on X11 at 1x display DPI with a CJK fallback.

Run after cargo build -p note, with e.g. Noto Sans CJK installed.
"""
import argparse
import fcntl
from pathlib import Path
import subprocess as sp
import tempfile

from inspector_toolbar_smoke import ink_center
from mermaid_smoke import block_bounds, diagram_pixels, wait_picture
from native_session import isolated_environment, session


def check_menu(language, scale, screenshots):
    name = f"menu-{language}-{scale}"
    source = "Diagram\n\n```mermaid\nflowchart LR\nA --> B\n```"
    with tempfile.TemporaryDirectory() as directory:
        env = isolated_environment(Path(directory), theme="dark", language=language,
                                   ui_scale=scale, auto_update=False)
        with session(source, screenshots, environment=env) as ui:
            preview = wait_picture(ui, lambda im: diagram_pixels(im) > 40, f"{name}-preview")
            left, top, right, bottom = block_bounds(preview)
            x, y = (left + right) // 2, (top + bottom) // 2
            sp.run(["xdotool", "mousemove", "--window", ui.window, str(x), str(y),
                    "click", "3"], check=True)
            image = ui.image(name)
            # Inside the 1px panel border: 4px padding, 28px rows, and
            # a 1px separator with 4px margins before the copy commands.
            unit = scale / 100
            split = x + 1 + round(32 * unit)
            for row in range(4):
                center = y + 1 + round((18 + 28 * row) * unit)
                if row >= 2:
                    center += 1 + round(8 * unit)
                half = round(11 * unit)
                icon = ink_center(image, (x + 3, center - half, split, center + half))
                label = ink_center(image, (split, center - half, x + round(170 * unit),
                                           center + half))
                assert abs(label - icon) <= 1, f"{name} row {row}: {label=} {icon=}"
                print(f"PASS {name} row {row}: label/icon center difference {label - icon}px")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    with Path("target/.gui-test.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        for language, scale in [("zh-CN", 100), ("zh-CN", 150), ("en", 125)]:
            check_menu(language, scale, args.screenshots)
