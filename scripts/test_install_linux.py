import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from install_linux import APP_ID, data_home, exec_argument, install


class InstallTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.binary = self.root / "note"
        self.binary.write_bytes(b"executable fixture")
        self.binary.chmod(0o755)
        self.svg = self.root / "note.svg"
        self.svg.write_text("<svg/>")
        self.desktop = Path(__file__).resolve().parents[1] / (
            "crates/ui/assets/app/com.github.feeiyu.note.desktop"
        )

    def test_install_and_upgrade(self):
        destination = self.root / "user data"
        for payload in (b"first version", b"second version"):
            self.binary.write_bytes(payload)
            binary, desktop, icon = install(
                self.binary, self.svg, self.desktop, destination, refresh=False
            )
            self.assertEqual(binary.read_bytes(), payload)
            self.assertEqual(binary.stat().st_mode & 0o777, 0o755)
            self.assertEqual(icon.read_bytes(), self.svg.read_bytes())
            text = desktop.read_text()
            self.assertIn(f"Exec={exec_argument(binary)} %F\n", text)
            self.assertIn(f"Icon={icon}\n", text)
            self.assertEqual(desktop.stem, APP_ID + ".dev")
            self.assertEqual(binary, destination / "note-dev/bin/note-dev")

    def test_invalid_input_does_not_install(self):
        self.binary.chmod(0o644)
        destination = self.root / "data"
        with self.assertRaises(ValueError):
            install(self.binary, self.svg, self.desktop, destination)
        self.assertFalse(destination.exists())

    def test_missing_icon_does_not_install(self):
        destination = self.root / "data"
        with self.assertRaises(FileNotFoundError):
            install(self.binary, self.root / "missing.svg", self.desktop, destination)
        self.assertFalse(destination.exists())

    def test_preview_upgrade_preserves_stable(self):
        destination = self.root / "data"
        stable = install(self.binary, self.svg, self.desktop, destination, refresh=False, channel="stable")
        stable_bytes = [path.read_bytes() for path in stable]
        for payload in (b"preview one", b"preview two"):
            self.binary.write_bytes(payload)
            preview = install(
                self.binary, self.svg, self.desktop, destination,
                refresh=False, channel="preview",
            )
            self.assertEqual(preview[0].read_bytes(), payload)
            self.assertEqual(preview[0], destination / "note-preview/bin/note-preview")
            self.assertIn("Name=Note Preview\n", preview[1].read_text())
            self.assertIn(f"Icon={preview[2]}\n", preview[1].read_text())
            self.assertIn("StartupWMClass=com.github.feeiyu.note.preview\n",
                          preview[1].read_text())
            self.assertEqual([path.read_bytes() for path in stable], stable_bytes)

    def test_icon_path_uses_desktop_string_escaping(self):
        destination = self.root / 'user data 50% "icons" \\'
        _, desktop, icon = install(
            self.binary, self.svg, self.desktop, destination, refresh=False
        )
        value = next(line.removeprefix("Icon=") for line in desktop.read_text().splitlines()
                     if line.startswith("Icon="))
        self.assertEqual(value, str(icon).replace("\\", "\\\\"))
        self.assertTrue(icon.is_file())

    def test_missing_icon_entry_does_not_install(self):
        desktop = self.root / "missing-icon.desktop"
        desktop.write_text("\n".join(
            line for line in self.desktop.read_text().splitlines()
            if not line.startswith("Icon=")
        ))
        destination = self.root / "data"
        with self.assertRaisesRegex(ValueError, "exactly one Icon"):
            install(self.binary, self.svg, desktop, destination, refresh=False)
        self.assertFalse(destination.exists())

    def test_exec_escaping(self):
        self.assertEqual(exec_argument('/a b/50%/note'), '"/a b/50%%/note"')
        self.assertEqual(exec_argument('/a"$`/note'), '"/a\\\\"\\\\$\\\\`/note"')
        with self.assertRaises(ValueError):
            exec_argument("/bad\npath")

    def test_xdg_root(self):
        with patch.dict(os.environ, {"XDG_DATA_HOME": str(self.root)}):
            self.assertEqual(data_home(), self.root)
        with patch.dict(os.environ, {"XDG_DATA_HOME": "relative"}):
            self.assertEqual(data_home(), Path.home() / ".local/share")


if __name__ == "__main__":
    unittest.main()
