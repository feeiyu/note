"""Reproduce the vendored diagram fonts from the pinned Zed reference.

These are unmodified IBM Plex Sans font files, licensed under SIL OFL 1.1.
Normal builds use the checked-in files and never fetch fonts from the network.
"""
import hashlib
from pathlib import Path
from urllib.request import urlopen

REVISION = "96a1b1b5389efff473fc2306f7f8c690f2e1a417"
FONTS = {
    "IBMPlexSans-Regular.ttf": "975dcda37d80f038dcd143c22e33ca2d97a0cc5a929aace1c749153b0fe1afa5",
    "IBMPlexSans-Italic.ttf": "a9c6ef9942c49e49d11e11a6dacc0b3a087978757e9b22a06b8ac22a6400fb15",
    "IBMPlexSans-SemiBold.ttf": "a20caf8286023a6a7a85e40b1d2a4ae9fc3e3b1f9eda8f4c542dd4986af67bb1",
    "IBMPlexSans-SemiBoldItalic.ttf": "147106b619423a82b40f6d64bace074ad5b786e59f48023bda69d63b1755fb82",
}


def main():
    destination = Path(__file__).resolve().parent.parent / "crates/mermaid/assets"
    destination.mkdir(parents=True, exist_ok=True)
    for name, expected in FONTS.items():
        with urlopen(f"https://raw.githubusercontent.com/zed-industries/zed/{REVISION}/assets/fonts/ibm-plex-sans/{name}", timeout=30) as response:
            data = response.read()
        assert hashlib.sha256(data).hexdigest() == expected, name
        (destination / name).write_bytes(data)
        print(f"{name}: verified {len(data)} bytes")


if __name__ == "__main__":
    main()
