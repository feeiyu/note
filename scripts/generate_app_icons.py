"""Regenerate committed app icons from note.svg on Linux (librsvg, Cairo, Pillow).

Normal builds use the committed outputs and do not need these dependencies.
"""

import ctypes as C
import ctypes.util
import io
import struct
import tempfile
from pathlib import Path

from PIL import Image

ASSETS = Path(__file__).resolve().parents[1] / "crates/ui/assets/app"


def render_sizes():
    rsvg = C.CDLL(ctypes.util.find_library("rsvg-2") or "librsvg-2.so.2")
    cairo = C.CDLL(ctypes.util.find_library("cairo") or "libcairo.so.2")
    gobject = C.CDLL(ctypes.util.find_library("gobject-2.0") or "libgobject-2.0.so.0")
    for lib, name, args, result in [
        (rsvg, "rsvg_handle_new_from_data", [C.c_char_p, C.c_size_t, C.c_void_p], C.c_void_p),
        (rsvg, "rsvg_handle_render_cairo", [C.c_void_p, C.c_void_p], C.c_int),
        (cairo, "cairo_image_surface_create", [C.c_int, C.c_int, C.c_int], C.c_void_p),
        (cairo, "cairo_create", [C.c_void_p], C.c_void_p),
        (cairo, "cairo_scale", [C.c_void_p, C.c_double, C.c_double], None),
        (cairo, "cairo_surface_write_to_png", [C.c_void_p, C.c_char_p], C.c_int),
        (cairo, "cairo_destroy", [C.c_void_p], None),
        (cairo, "cairo_surface_destroy", [C.c_void_p], None),
        (gobject, "g_object_unref", [C.c_void_p], None),
    ]:
        function = getattr(lib, name)
        function.argtypes = args
        function.restype = result
    data = (ASSETS / "note.svg").read_bytes()
    handle = rsvg.rsvg_handle_new_from_data(data, len(data), None)
    if not handle:
        raise RuntimeError("Cannot parse note.svg")
    images = {}
    try:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "icon.png"
            for size in (16, 24, 32, 48, 64, 128, 256, 512, 1024):
                surface = cairo.cairo_image_surface_create(0, size, size)
                context = cairo.cairo_create(surface)
                try:
                    cairo.cairo_scale(context, size / 512, size / 512)
                    if not rsvg.rsvg_handle_render_cairo(handle, context):
                        raise RuntimeError(f"Cannot render {size}px")
                    if cairo.cairo_surface_write_to_png(surface, str(path).encode()):
                        raise RuntimeError(f"Cannot save {size}px")
                    with Image.open(path) as image:
                        images[size] = image.convert("RGBA")
                finally:
                    cairo.cairo_destroy(context)
                    cairo.cairo_surface_destroy(surface)
    finally:
        gobject.g_object_unref(handle)
    return images


def png_bytes(image):
    buffer = io.BytesIO()
    image.save(buffer, format="PNG")
    return buffer.getvalue()


def main():
    images = render_sizes()
    images[512].save(ASSETS / "note.png")
    # Write each ICO size from its own SVG render, rather than downsampling.
    sizes = (16, 24, 32, 48, 64, 128, 256)
    payloads = [png_bytes(images[size]) for size in sizes]
    offset = 6 + 16 * len(sizes)
    entries = []
    for size, payload in zip(sizes, payloads):
        entries.append(struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0,
                                   1, 32, len(payload), offset))
        offset += len(payload)
    (ASSETS / "note.ico").write_bytes(
        struct.pack("<HHH", 0, 1, len(sizes)) + b"".join(entries + payloads)
    )
    # Modern macOS ICNS PNG elements, including Retina representations.
    chunks = []
    for kind, size in ((b"icp4", 16), (b"icp5", 32), (b"icp6", 64),
                       (b"ic07", 128), (b"ic08", 256), (b"ic09", 512),
                       (b"ic10", 1024), (b"ic11", 32), (b"ic12", 64),
                       (b"ic13", 256), (b"ic14", 512)):
        payload = png_bytes(images[size])
        chunks.append(kind + struct.pack(">I", 8 + len(payload)) + payload)
    body = b"".join(chunks)
    (ASSETS / "note.icns").write_bytes(b"icns" + struct.pack(">I", 8 + len(body)) + body)
    print("Generated note.png, note.ico, note.icns from note.svg")


if __name__ == "__main__":
    main()
