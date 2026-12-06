"""Deterministic mixed Markdown fixtures and an independent block-kind oracle.

python3 scripts/editor_benchmark_fixture.py target/performance/mixed-100.md --mib 100
No random data, full-file allocation, external dependencies, or overwritten files.
"""
import argparse
import hashlib
import json
from pathlib import Path


def blocks(columns=12, unique_cells=False):
    yield "code", "```rust\n" + (
        "let value = 42; // 中文 code **not markdown** | not a table |\n" * 20000
    ) + "```\n"
    yield "list", (
        "- parent **bold** with `inline code`\n"
        "  - child 中文 [link](https://example.com)\n"
        "    - [x] nested task\n"
    ) * 1000
    header = "| " + " | ".join(f"column {i}" for i in range(columns)) + " |\n"
    delimiter = "|" + ":---|" * columns + "\n"
    row = "| " + " | ".join(f"cell {i} 中文 **bold**" for i in range(columns)) + " |\n"
    body = ("".join(
        "| " + " | ".join(f"row {r} cell {i} 中文 **bold**" for i in range(columns)) + " |\n"
        for r in range(6000)
    ) if unique_cells else row * 6000)
    yield "table", header + delimiter + body
    yield "prose", (
        "Wrapped 中文 text with **bold** and `inline code`. " * 32 + "\n\n"
    ) * 100
    # Many short alternating blocks exercise boundaries and cache replacement,
    # not just scrolling inside one giant block.
    for _ in range(40):
        yield "list", "- first\n  - second\n- [ ] task\n"
        yield "table", "| a | b |\n|---|---|\n| x | y |\n| 中文 | **bold** |\n"
        yield "code", "```\n" + "fdsafdsafsd\n" * 100 + "```\n"


def generate(path, mib, columns=12, unique_cells=False):
    if mib <= 0:
        raise ValueError("--mib must be positive")
    if not 1 <= columns <= 64:
        raise ValueError("--columns must be between 1 and 64")
    manifest_path = path.with_suffix(path.suffix + ".json")
    if path.exists() or manifest_path.exists():
        raise FileExistsError("Choose a new fixture path; refusing to overwrite")
    path.parent.mkdir(parents=True, exist_ok=True)
    regions = []
    digest = hashlib.sha256()
    written = lines = cycles = 0
    templates = [(kind, text.encode(), text.count("\n"))
                 for kind, text in blocks(columns, unique_cells)]
    with path.open("xb") as output:
        while written < mib * 1024 * 1024:
            for index, (kind, data, count) in enumerate(templates):
                output.write(data)
                output.write(b"\n")
                digest.update(data)
                digest.update(b"\n")
                region = {"kind": kind, "start": lines, "end": lines + count}
                if kind == "table":
                    region["columns"] = columns if index == 2 else 2
                regions.append(region)
                lines += count + 1
                written += len(data) + 1
            cycles += 1
    # Probe large blocks at the beginning, middle and end of the file.
    probes = []
    per_cycle = len(templates)
    for cycle in sorted({0, cycles // 2, cycles - 1}):
        for index in range(4):
            region = regions[cycle * per_cycle + index]
            probes.append({
                "kind": region["kind"],
                "row": (region["start"] + region["end"]) // 2,
            })
        # Crossing small list/table/code boundaries is a separate workload.
        region = regions[cycle * per_cycle + 4]
        probes.append({"kind": "boundaries", "row": region["start"]})
    manifest = {
        "schema": 1, "bytes": written, "lines": lines + 1, "table_columns": columns,
        "unique_cells": unique_cells,
        "sha256": digest.hexdigest(), "regions": regions, "probes": probes,
    }
    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n")
    print(json.dumps({k: v for k, v in manifest.items() if k not in ("regions", "probes")}))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--mib", type=int, default=100)
    parser.add_argument("--columns", type=int, default=12)
    parser.add_argument("--unique-cells", action="store_true",
                        help="vary table cell contents by row as well as column")
    args = parser.parse_args()
    generate(args.path, args.mib, args.columns, args.unique_cells)
