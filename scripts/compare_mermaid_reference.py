"""Headless comparison against the pinned Zed 1.23.3 renderer.

Downloads GPL-3.0 Zed renderer sources to a validation-only directory under
target/ (or --work-dir), not into the application's crates. Only its tracing
annotation is removed. Both outputs use the same resvg/fonts/scale.
Requires network for the first preparation, the workspace Rust toolchain and Pillow.
"""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
from urllib.request import urlopen

REVISION = "96a1b1b5389efff473fc2306f7f8c690f2e1a417"
ROOT = Path(__file__).resolve().parent.parent


def fetch_tree(remote, destination):
    url = f"https://api.github.com/repos/zed-industries/zed/contents/{remote}?ref={REVISION}"
    with urlopen(url, timeout=30) as response:
        entries = json.load(response)
    destination.mkdir(parents=True, exist_ok=True)
    for entry in entries:
        path = destination / entry["name"]
        if entry["type"] == "dir":
            fetch_tree(entry["path"], path)
        elif path.suffix == ".rs":
            with urlopen(entry["download_url"], timeout=30) as response:
                code = response.read().decode()
            code = code.replace("#[ztracing::instrument(skip_all)]\n", "")
            path.write_text(code)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--work-dir", type=Path, default=ROOT / "target/mermaid-reference")
    parser.add_argument("--prepare-only", action="store_true")
    parser.add_argument("--channel-tolerance", type=int, choices=range(2), default=0,
                        help="0: exact pixels (default); 1: allow one RGB rounding step")
    args = parser.parse_args()
    work = args.work_dir.resolve()
    work.mkdir(parents=True, exist_ok=True)
    if not (work / f"prepared-{REVISION}").exists():
        fetch_tree("crates/mermaid_render/src", work / "upstream")
        with urlopen(f"https://raw.githubusercontent.com/zed-industries/zed/{REVISION}/LICENSE-GPL", timeout=30) as response:
            (work / "LICENSE-GPL").write_bytes(response.read())
        (work / f"prepared-{REVISION}").touch()
    shutil.copyfile(ROOT / "scripts/mermaid_reference_main.rs", work / "main.rs")
    shutil.copyfile(ROOT / "Cargo.lock", work / "Cargo.lock")
    (work / "Cargo.toml").write_text(f'''
[package]
name = "zed-mermaid-reference"
version = "0.0.0"
edition = "2024"
license = "GPL-3.0-or-later"
[workspace]
[features]
test-support = []
[lib]
path = "upstream/mermaid_render.rs"
[[bin]]
name = "mermaid-reference"
path = "main.rs"
[dependencies]
gpui = "=0.2.2"
anyhow = "1"
serde_json = "1"
quick-xml = "=0.41.0"
merman = {{ version = "=0.8.0-alpha.5", default-features = false, features = ["svg", "layout-cytoscape"] }}
resvg = {{ version = "=0.46.0", default-features = false, features = ["text", "system-fonts"] }}
mermaid = {{ path = {json.dumps(str(ROOT / "crates/mermaid"))} }}
''')
    fixtures = [
        ("flow", "flowchart LR\nA[Start] --> B{Ready}\nB -->|Yes| C[Done]\nB -->|No| A"),
        ("sequence", "sequenceDiagram\nAlice->>Bob: Hello\nBob-->>Alice: Hi"),
        ("class", "classDiagram\nAnimal <|-- Duck\nAnimal: +int age\nDuck: +swim()"),
        ("state", "stateDiagram-v2\n[*] --> Active\nActive --> [*]"),
        ("er", "erDiagram\nCUSTOMER ||--o{ ORDER : places"),
        ("pie", 'pie\n"Dogs" : 10\n"Cats" : 5'),
        ("wrapped", 'flowchart TD\nA["A long description that should wrap onto multiple lines instead of making an extremely wide node"] --> B["Second<br/>line"]'),
        ("subgraph", "flowchart LR\nsubgraph Network\nA[Client] --> B[Server]\nend\nB --> C[(Storage)]"),
        ("sequence-controls", "sequenceDiagram\nparticipant A\nparticipant B\nalt Ready\nA->>+B: Work\nNote right of B: Processing\nB-->>-A: Done\nelse Empty\nA->>A: Retry\nend"),
        ("er-attributes", "erDiagram\nCUSTOMER {\nstring name\nint id PK\n}\nCUSTOMER ||--o{ ORDER : places\nORDER {\nint id PK\nint total\n}"),
        ("composite-state", "stateDiagram-v2\n[*] --> Ready\nstate Ready {\n[*] --> Working\nWorking --> Done\n}\nReady --> [*]"),
    ]
    welcome = (ROOT / "tests/fixtures/welcome.md").read_text()
    if "```mermaid" in welcome:
        fixtures.append(("sdk-workers", welcome.rsplit("```mermaid", 1)[1].split("```", 1)[0]))
    fixtures_path = work / "fixtures.json"
    fixtures_path.write_text(json.dumps([dict(name=n, source=s) for n, s in fixtures], ensure_ascii=False))
    if args.prepare_only:
        print(work)
        return
    subprocess.run(["cargo", "run", "--offline", "-j", "4", "--manifest-path", str(work / "Cargo.toml"),
                    "--target-dir", str(ROOT / "target"), "--bin", "mermaid-reference", "--",
                    str(fixtures_path), str(work), str(ROOT / "crates/mermaid/assets")], check=True, cwd=ROOT)
    from PIL import Image, ImageChops, ImageStat
    report = []
    for name, _ in fixtures:
        expected = Image.open(work / f"{name}-zed.png").convert("RGB")
        actual = Image.open(work / f"{name}-note.png").convert("RGB")
        result = dict(name=name, zed_size=expected.size, note_size=actual.size)
        if expected.size == actual.size:
            diff = ImageChops.difference(expected, actual)
            result["mean_channel_error"] = sum(ImageStat.Stat(diff).mean) / 3
            result["identical"] = diff.getbbox() is None
            result["max_channel_error"] = max(high for _, high in diff.getextrema())
            result["within_tolerance"] = result["max_channel_error"] <= args.channel_tolerance
            diff.save(work / f"{name}-diff.png")
        report.append(result)
    (work / "report.json").write_text(json.dumps(report, indent=2))
    print(json.dumps(report, indent=2))
    raise SystemExit(0 if all(r.get("within_tolerance") for r in report) else 1)


if __name__ == "__main__":
    main()
