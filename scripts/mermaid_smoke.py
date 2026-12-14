"""Real-window Mermaid rendering, editing, error recovery and theme regression."""
import argparse
import fcntl
from pathlib import Path
import subprocess as sp
import tempfile
import time

from PIL import ImageChops, ImageFilter
from native_session import isolated_environment, session


DARK_BLOCK = (30, 34, 41)
LIGHT_BLOCK = (246, 248, 250)


def block_bounds(image, background=DARK_BLOCK):
    """Locate the fixture's code panel, excluding window chrome and toolbar."""
    region = (image.width // 4, 60, image.width - 30, image.height - 60)
    crop = image.crop(region).convert("RGB")
    channels = [channel.point(lambda value, c=c: 255 if value == c else 0)
                for channel, c in zip(crop.split(), background)]
    mask = ImageChops.multiply(ImageChops.multiply(channels[0], channels[1]), channels[2])
    bounds = mask.getbbox()
    if bounds and bounds[2] - bounds[0] > 200 and bounds[3] - bounds[1] >= 34:
        return tuple(value + region[index % 2] for index, value in enumerate(bounds))
    return None


def diagram_pixels(image, *, light=False, sequence=False):
    background = LIGHT_BLOCK if light else DARK_BLOCK
    bounds = block_bounds(image, background)
    if bounds is None:
        return 0
    left, top, right, bottom = bounds
    # Theme v2 uses solid accents for nodes and the node surface for actors.
    # Syntax highlighting shares the accents, so require a solid 5x5 interior.
    fills = ((9, 105, 218), (207, 34, 46), (154, 103, 0)) if light else (
        (116, 173, 232), (190, 80, 70), (191, 149, 106))
    if sequence:
        fills = ((47, 52, 62),)
    crop = image.crop((left, top + 34, right, bottom))
    mask = None
    for color in fills:
        r, g, b = [channel.point(lambda pixel, c=c: 255 if pixel == c else 0)
                   for channel, c in zip(crop.split(), color)]
        solid = ImageChops.multiply(ImageChops.multiply(r, g), b)
        mask = solid if mask is None else ImageChops.lighter(mask, solid)
    return mask.filter(ImageFilter.MinFilter(5)).histogram()[255]


def preview(ui):
    # Leaving the editing block, not a mode button, restores the preview.
    ui.key("ctrl+Home")


def selected_preview(before, after, bounds):
    """The bitmap stays put; only the rounded panel outline becomes selected."""
    left, top, right, bottom = bounds
    # DiagramPaint leaves 12px around the bitmap. Compare it all with hover
    # controls hidden, without including the rounded corners in the crop.
    bitmap = (left + 12, top + 12, right - 12, bottom - 12)
    x, y = (left + right) // 2, (top + bottom) // 2
    edges = ((left, y), (right - 1, y), (x, top), (x, bottom - 1))
    return (all(before.getpixel(p) == DARK_BLOCK and after.getpixel(p) == (116, 173, 232)
                for p in edges)
            and ImageChops.difference(before.crop(bitmap), after.crop(bitmap)).getbbox() is None)


def wait_picture(ui, predicate, name):
    deadline = time.monotonic() + 12
    while True:
        image = ui.image()
        if predicate(image):
            if ui.images:
                ui.images.mkdir(parents=True, exist_ok=True)
                image.save(ui.images / f"{name}.png")
            return image
        if time.monotonic() >= deadline:
            ui.image(f"failure-{name}")
            raise AssertionError(name)

def code(ui):
    _, _, _, edit, _ = hover_controls(ui)
    ui.click(*edit)
    sp.run(["xdotool", "mousemove", "--window", ui.window, "100", "50"], check=True)
    wait_picture(ui, lambda im: diagram_pixels(im) == 0, "mermaid-editing")

def controls_hidden(image, bounds, background):
    """The fixture's entire control area must match its unhovered background."""
    _, top, right, _ = bounds
    region = image.crop((right - 52, top + 4, right - 4, top + 28)).convert("RGB")
    return region.getextrema() == tuple((channel, channel) for channel in background)


def control_delta(hidden, shown, bounds, backdrop=False):
    """Return a complete controls transition, never a single-button hover change."""
    delta = ImageChops.difference(shown.crop(bounds), hidden.crop(bounds)).getbbox()
    if delta is None:
        return None
    width, height = delta[2] - delta[0], delta[3] - delta[1]
    complete = (48 <= width <= 64 and 24 <= height <= 40) if backdrop else (
        25 <= width <= 50 and height <= 20)
    if not complete:
        return None
    left, top, _, _ = bounds
    return left + delta[0], top + delta[1], left + delta[2], top + delta[3]


def hover_controls(ui, bounds=None, backdrop=False, background=None):
    """Synchronize hidden -> shown states before locating either button.

    A fixed sleep plus "any changed pixel" can compare two hovered frames: the
    only delta is then a 20x20 button highlight. Keep the complete-toolbar size
    checks, but wait for the actual hidden baseline and complete shown state.
    Raster callers supply their fixture's known background under the controls.
    """
    ui.focus()
    sp.run(["xdotool", "windowraise", ui.window], check=True)
    time.sleep(0.3)
    initial = ui.image()
    bounds = bounds or block_bounds(initial)
    assert bounds is not None
    left, top, _, bottom = bounds
    if background is None:
        assert not backdrop, "Raster fixture must specify its unhovered control background"
        background = initial.getpixel((left + 60, top + 16))
    sp.run(["xdotool", "mousemove", "--sync", "--window", ui.window,
            str(left + 16), str(bottom + 20)], check=True)
    hidden = wait_picture(ui, lambda im: controls_hidden(im, bounds, background), "hover-hidden")
    sp.run(["xdotool", "mousemove", "--sync", "--window", ui.window,
            str(left + 16), str(top + 16)], check=True)
    shown = wait_picture(
        ui, lambda im: control_delta(hidden, im, bounds, backdrop) is not None,
        "hover-controls")
    rect = control_delta(hidden, shown, bounds, backdrop)
    x1, y1, x2, y2 = rect
    if backdrop:
        right = bounds[2]
        return hidden, shown, rect, (right - 40, top + 16), (right - 16, top + 16)
    return hidden, shown, rect, (x1 + 6, (y1 + y2) // 2), (x2 - 5, (y1 + y2) // 2)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    original = "Diagram\n\n```mermaid\nflowchart LR\nA[Start] --> B[End]\n```\n\nAfter\n"
    with tempfile.TemporaryDirectory() as fixture, session(
        original, args.screenshots, additional=(original,), duplicate=True,
        environment=isolated_environment(Path(fixture), theme="dark", card_layout=True),
    ) as ui:
        first = ui.document
        before = wait_picture(ui, lambda im: diagram_pixels(im) > 40, "mermaid-preview")
        initial_pixels = diagram_pixels(before)
        bounds = block_bounds(before)
        left, top, right, bottom = bounds
        ui.click((left + right) // 2, (top + bottom) // 2)
        sp.run(["xdotool", "mousemove", "--window", ui.window, "100", "50"], check=True)
        wait_picture(ui, lambda im: selected_preview(before, im, bounds), "mermaid-selected")
        code(ui)
        # Code focuses the first source line; Down reaches nodes.
        ui.key("Down", "End")
        ui.type(" --> C[Done]")
        changed = original.replace("B[End]", "B[End] --> C[Done]")
        ui.saved(lambda s: s == changed)
        # The closing fence and block separator aren't editable display rows.
        # Append to the following paragraph to verify that Down left the block.
        ui.key("Down", "End")
        ui.type("outside")
        ui.saved(lambda s: s == changed.replace("\nAfter\n", "\nAfteroutside\n"))
        for _ in "outside":
            ui.key("ctrl+z")
        ui.saved(lambda s: s == changed)
        ui.key("ctrl+Home")
        wait_picture(ui, lambda im: diagram_pixels(im) > 40, "mermaid-caret-leave-preview")
        wait_picture(ui, lambda im: diagram_pixels(im) > initial_pixels + 20, "mermaid-updated")
        code(ui)
        ui.key("Down", "End")
        ui.type("[")
        ui.saved(lambda s: "C[Done][" in s)
        ui.key("ctrl+Home")  # Keep the accent-colored caret outside the diagram crop.
        preview(ui)
        wait_picture(ui, lambda im: diagram_pixels(im) == 0, "mermaid-preview-error")
        ui.key("ctrl+z", "ctrl+Home")
        ui.saved(lambda s: s == changed)
        wait_picture(ui, lambda im: diagram_pixels(im) > 40, "mermaid-error-recovered")
        ui.choose_theme("light")
        wait_picture(ui, lambda im: diagram_pixels(im, light=True) > 40, "mermaid-light")
        ui.key("ctrl+slash")
        wait_picture(ui, lambda im: diagram_pixels(im, light=True) == 0, "mermaid-source-mode")
        ui.saved(lambda s: s == changed)
        ui.key("ctrl+slash")
        wait_picture(ui, lambda im: diagram_pixels(im, light=True) > 40, "mermaid-preview-restored")
        sp.run(["xdotool", "windowsize", ui.window, "900", "920"], check=True)
        wait_picture(ui, lambda im: diagram_pixels(im, light=True) > 20, "mermaid-narrow")
        ui.key("ctrl+Tab")
        ui.document = first.parent / "extra-0.md"
        ui.saved(lambda s: s == original)
        wait_picture(ui, lambda im: diagram_pixels(im, light=True) > 20, "mermaid-second-tab")
        print("PASS: hover editing, preview selection, caret-leave preview, error recovery, themes, resize and independent tabs")

    with tempfile.TemporaryDirectory() as fixture, session(
        "Diagram\n\n```mermaid\nsequenceDiagram\nAlice->>Bob: Hello\nBob-->>Alice: Hi\n```\n",
        args.screenshots, environment=isolated_environment(Path(fixture), theme="dark"),
    ) as ui:
        wait_picture(ui, lambda im: diagram_pixels(im, sequence=True) > 40, "mermaid-sequence")
        print("PASS: sequence diagram rendered in the real GPUI window")

    with tempfile.TemporaryDirectory() as fixture, session(
        original, args.screenshots, environment=isolated_environment(Path(fixture), theme="dark"),
    ) as ui:
        wait_picture(ui, lambda im: diagram_pixels(im) > 40, "mermaid-cache-start")
        code(ui)
        ui.key("Down", "End", "Left")
        # Change a label across more versions than the image cache holds.
        # Each settled version exercises GPU retirement, not just pending jobs.
        for count in range(1, 13):
            ui.type("x")
            ui.saved(lambda s: f"B[End{'x' * count}]" in s)
            preview(ui)
            time.sleep(0.6)
            wait_picture(ui, lambda im: diagram_pixels(im) > 40, f"mermaid-cache-{count}")
            code(ui)
            ui.key("Down", "End", "Left")
        ui.key("ctrl+Home")
        preview(ui)
        wait_picture(ui, lambda im: diagram_pixels(im) > 40, "mermaid-cache-final")
        print("PASS: repeated completed renders and bounded image-cache eviction remain usable")


if __name__ == "__main__":
    with Path("target/.gui-test.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        main()
