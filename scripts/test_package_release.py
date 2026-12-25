import plistlib
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

from package_release import (
    TARGETS, check_version, package, release_channel, release_notes, release_plan, validate_tag,
)


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        (self.root / "crates/note").mkdir(parents=True)
        self.manifest = self.root / "crates/note/Cargo.toml"
        self.manifest.write_text('[package]\nname = "note"\nversion = "0.1.0"\n')
        for name in ("README.md", "README_zh.md"):
            (self.root / name).write_text("readme")
        (self.root / "THIRD_PARTY_NOTICES.txt").write_text("test notices")
        self.icons = self.root / "crates/ui/assets/app"
        self.icons.mkdir(parents=True)
        for name in ("note.icns", "note.ico", "note.png"):
            (self.icons / name).write_bytes(f"test {name}".encode())
        (self.icons / "com.github.feeiyu.note.desktop").write_bytes(
            (Path(__file__).resolve().parents[1]
             / "crates/ui/assets/app/com.github.feeiyu.note.desktop").read_bytes()
        )

    def binary(self, target):
        name = "note.exe" if "windows" in target else "note"
        path = self.root / "target" / target / "release" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"test executable")

    def git(self, *args):
        subprocess.run([
            "git", "-c", "user.name=Test", "-c", "user.email=test@example.org",
            "-c", "commit.gpgSign=false", "-c", "tag.gpgSign=false", *args,
        ], cwd=self.root, check=True, stdout=subprocess.DEVNULL)

    def init_repo(self):
        self.git("init", "-q")
        self.git("commit", "--allow-empty", "-m", "Commit", "-m", "Build-macOS: true")

    def test_version_order_and_preview_promotion(self):
        self.init_repo()
        self.git("tag", "v0.1.9-pre")
        self.git("tag", "v1.0.0-rc.1")
        self.git("tag", "-a", "v0.1.8", "-m", "Previous stable")
        for tag in ("v0.1.9-pre", "v0.1.8", "v0.1.8-pre", "v0.1.7", "v0.1.09", "v0.2.0-rc"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                check_version(tag, ".", self.root)
        for tag in ("v0.1.9", "v0.1.10-pre", "v0.2.0", "v1.0.0"):
            self.assertEqual(check_version(tag, ".", self.root), tag[1:].removesuffix("-pre"))
        self.git("tag", "v0.1.10")
        with self.assertRaises(ValueError):
            check_version("v0.1.10-pre", ".", self.root)
        self.manifest.write_text('[package]\nversion = "0.3.0"\n')
        with self.assertRaisesRegex(ValueError, "downgrade"):
            check_version("v0.2.0", ".", self.root)

    def test_platform_plan_for_both_channels(self):
        self.init_repo()
        linux = "x86_64-unknown-linux-gnu"
        windows = "x86_64-pc-windows-msvc"
        arm = "aarch64-apple-darwin"
        intel = "x86_64-apple-darwin"
        for tag, channel in (("v0.1.0", "stable"), ("v0.1.0-pre", "preview")):
            for mac in ("false", "true"):
                with self.subTest(tag=tag, mac=mac):
                    self.git("tag", "-a", tag, "-m", f"Note {tag}", "-m", f"Build-macOS: {mac}")
                    builds = [{"os": "ubuntu-22.04", "target": linux},
                              {"os": "windows-2022", "target": windows}]
                    assets = [f"note-{tag}-{linux}.deb", f"note-{tag}-{linux}.rpm",
                              f"note-{tag}-{windows}.zip"]
                    if mac == "true":
                        builds.extend([{"os": "macos-15", "target": arm},
                                       {"os": "macos-15-intel", "target": intel}])
                        assets.extend([f"note-{tag}-{arm}.dmg", f"note-{tag}-{intel}.dmg"])
                    self.assertEqual(release_plan(tag, self.root), (channel, {"include": builds}, assets))
                    self.git("tag", "-d", tag)

    def test_legacy_tags_ignore_commit_message_and_default_to_no_mac(self):
        self.init_repo()
        self.git("tag", "v0.1.0")
        self.git("tag", "-a", "v0.1.0-pre", "-m", "Note v0.1.0-pre")
        for tag in ("v0.1.0", "v0.1.0-pre"):
            _, matrix, assets = release_plan(tag, self.root)
            self.assertEqual(len(matrix["include"]), 2)
            self.assertFalse(any(asset.endswith(".dmg") for asset in assets))

    def test_invalid_platform_options_fail_before_building(self):
        self.init_repo()
        with self.assertRaisesRegex(ValueError, "Missing"):
            release_plan("v0.1.0", self.root)
        for option in ("Build-macOS: yes", "Build-macOS:", "Build-macOS=true",
                       "Build-macOS: true\nBuild-macOS: true",
                       "Build-macOS: false\nBuild-macOS: true"):
            with self.subTest(option=option), self.assertRaisesRegex(ValueError, "Build-macOS"):
                self.git("tag", "-a", "v0.1.0", "-m", "Note", "-m", option)
                release_plan("v0.1.0", self.root)
            self.git("tag", "-d", "v0.1.0")

    def test_tag_validation(self):
        self.assertEqual(validate_tag("v0.1.0", self.root), "0.1.0")
        self.assertEqual(validate_tag("v0.1.0-pre", self.root), "0.1.0")
        self.assertEqual(release_channel("v0.1.0", self.root), "stable")
        self.assertEqual(release_channel("v0.1.0-pre", self.root), "preview")
        for tag in ("v0.2.0", "v0.2.0-pre", "0.1.0", "v0.1.0/../../bad",
                    "v0.1.0-rc.1", "v0.1.0-pre.1", "v00.1.0", "v0.1.0+build"):
            with self.assertRaises(ValueError):
                validate_tag(tag, self.root)
        for version in ("0.1.0-pre", "00.1.0", "0.1"):
            self.manifest.write_text(f'[package]\nversion = "{version}"\n')
            with self.assertRaises(ValueError):
                validate_tag(f"v{version}", self.root)

    def test_release_notes_are_tag_specific_and_preserve_markdown(self):
        directory = self.root / "docs/releases"
        directory.mkdir(parents=True)
        first, second = "a" * 40, "b" * 40
        links = " ".join(f"[{sha[:7]}](https://github.com/feeiyu/note/commit/{sha})"
                         for sha in (first, second))
        body = ("<details>\n<summary>简体中文</summary>\n\n"
                f"## 新增功能\n- 支持**多光标**。 {links}\n## 问题修复\n- 无。\n"
                f"## 优化\n- 加快 `Vim` 编辑。 {links}\n\n</details>\n\n"
                f"## New Features\n\n- Add **multi-cursor** support. {links}\n\n"
                f"## Bug Fixes\n\n- None.\n\n## Improvements\n\n- Speed up `Vim`. {links}")
        (directory / "v0.1.0-pre.md").write_text(body + "\n", encoding="utf-8")
        with patch("package_release.subprocess.run") as git:
            git.return_value.returncode = 0
            self.assertEqual(release_notes("v0.1.0-pre", self.root), body)
            self.assertEqual([call.args[0] for call in git.call_args_list], [
                ["git", "merge-base", "--is-ancestor", sha, "HEAD"] for sha in (first, second)
            ])
            git.return_value.returncode = 1
            with self.assertRaisesRegex(ValueError, "not in the release history"):
                release_notes("v0.1.0-pre", self.root)
        with self.assertRaises(FileNotFoundError):
            release_notes("v0.1.0", self.root)
        with self.assertRaises(ValueError):
            release_notes("v0.1.1-pre", self.root)

    def test_release_notes_require_all_categories_and_real_changes(self):
        path = self.root / "docs/releases/v0.1.0.md"
        path.parent.mkdir(parents=True)
        link = f"[aaaaaaa](https://github.com/feeiyu/note/commit/{'a' * 40})"
        other = f"[bbbbbbb](https://github.com/feeiyu/note/commit/{'b' * 40})"
        item = f"Speed up launch. {link}"
        english = f"## New Features\n- None.\n## Bug Fixes\n- None.\n## Improvements\n- {item}"
        chinese = ("<details>\n<summary>简体中文</summary>\n\n## 新增功能\n- 无。\n"
                   f"## 问题修复\n- 无。\n## 优化\n- 加快启动。 {link}\n\n</details>\n\n")
        valid = chinese + english
        for body in ("", "Full Changelog: ...", english, chinese, valid.replace("## Bug Fixes", ""),
                     valid.replace("## 优化", ""), valid.replace("</details>", ""),
                     valid.replace(link, other, 1),
                     valid.replace(f"加快启动。 {link}", "无。"),
                     valid.replace("- None.", "- "), valid.replace(f"- {item}", ""),
                     valid.replace(item, "None."), valid + "\n## Improvements\n- None.",
                     valid.replace(link, ""), valid.replace("github.com", "example.com"),
                     valid.replace("[aaaaaaa]", "[bbbbbbb]"), valid.replace(item, link),
                     valid + "\n- Another improvement without a commit."):
            with self.subTest(body=body), self.assertRaises(ValueError):
                path.write_text(body, encoding="utf-8")
                release_notes("v0.1.0", self.root)

    def test_missing_binary(self):
        with self.assertRaises(FileNotFoundError):
            package("v0.1.0", next(iter(TARGETS)), self.root)

    def test_windows_archive(self):
        target = "x86_64-pc-windows-msvc"
        self.binary(target)
        output, = package("v0.1.0", target, self.root)
        with zipfile.ZipFile(output) as archive:
            self.assertCountEqual(archive.namelist(), [
                f"note-v0.1.0-{target}/{name}" for name in ("note.exe", "note.ico", "RELEASE_CHANNEL")
            ])
            self.assertEqual(archive.comment, b"test notices")
            self.assertEqual(archive.read(f"note-v0.1.0-{target}/note.exe"), b"test executable")
            self.assertEqual(archive.read(f"note-v0.1.0-{target}/note.ico"), b"test note.ico")
            self.assertIsNone(archive.testzip())

    def test_preview_windows_archive(self):
        target = "x86_64-pc-windows-msvc"
        self.binary(target)
        output, = package("v0.1.0-pre", target, self.root)
        with zipfile.ZipFile(output) as archive:
            prefix = f"note-v0.1.0-pre-{target}"
            self.assertEqual(archive.read(f"{prefix}/note-preview.exe"), b"test executable")
            self.assertEqual(archive.read(f"{prefix}/RELEASE_CHANNEL"), b"preview\n")
            self.assertNotIn(f"{prefix}/note.exe", archive.namelist())

    @unittest.skipUnless(sys.platform == "linux", "requires Linux packaging tools")
    def test_linux_packages(self):
        target = "x86_64-unknown-linux-gnu"
        self.binary(target)
        shutil.copyfile("/bin/true", self.root / "target" / target / "release/note")
        for tag, executable, app_id in (
            ("v0.1.0", "note", "com.github.feeiyu.note"),
            ("v0.1.0-pre", "note-preview", "com.github.feeiyu.note.preview"),
        ):
            deb, rpm = package(tag, target, self.root)
            self.assertEqual(deb.name, f"note-{tag}-{target}.deb")
            self.assertEqual(rpm.name, f"note-{tag}-{target}.rpm")
            self.assertEqual(subprocess.check_output(
                ["dpkg-deb", "-f", deb, "Package"], text=True
            ).strip(), executable)
            self.assertEqual(subprocess.check_output(
                ["rpm", "-qp", "--qf", "%{NAME} %{VERSION} %{ARCH}", rpm], text=True
            ), f"{executable} 0.1.0 x86_64")
            for archive in (deb, rpm):
                dest = self.root / f"extract-{tag}{archive.suffix}"
                dest.mkdir()
                if archive == deb:
                    subprocess.run(["dpkg-deb", "-x", deb, dest], check=True)
                else:
                    cpio = subprocess.check_output(["rpm2cpio", rpm])
                    subprocess.run(["cpio", "-id", "--quiet"], input=cpio, cwd=dest, check=True)
                binary = dest / "usr/bin" / executable
                launcher = dest / "usr/share/applications" / f"{app_id}.desktop"
                icon = dest / "usr/share/icons/hicolor/512x512/apps" / f"{app_id}.png"
                copyright_file = dest / "usr/share/doc" / executable / "copyright"
                # rpmbuild can also generate a .build-id symlink to the ELF.
                self.assertCountEqual((p for p in dest.rglob("*") if p.is_file() and not p.is_symlink()),
                                      (binary, launcher, icon, copyright_file))
                subprocess.run([binary], check=True)
                self.assertIn(f"Exec={executable} %F\n", launcher.read_text())
                self.assertIn(f"Icon=/{icon.relative_to(dest)}\n", launcher.read_text())
                self.assertEqual(icon.read_bytes(), (self.icons / "note.png").read_bytes())
                self.assertEqual(copyright_file.read_text(), "test notices")
        self.assertEqual(len(list((self.root / "dist").iterdir())), 4)

    def test_missing_icon_fails_before_staging(self):
        for target in TARGETS:
            self.binary(target)
        for path in self.icons.iterdir():
            path.unlink()
        for target in TARGETS:
            with self.assertRaises(FileNotFoundError):
                package("v0.1.0", target, self.root)
        self.assertFalse((self.root / "target/release-packages").exists())

    def test_macos_bundle(self):
        for target in ("aarch64-apple-darwin", "x86_64-apple-darwin"):
            self.binary(target)
            with patch("package_release.subprocess.run") as run:
                output, = package("v0.1.0", target, self.root)
            contents = self.root / "target/release-packages" / f"note-v0.1.0-{target}/Note.app/Contents"
            with (contents / "Info.plist").open("rb") as stream:
                info = plistlib.load(stream)
            self.assertEqual(info["CFBundleExecutable"], "note")
            self.assertEqual(info["CFBundleIconFile"], "note.icns")
            self.assertEqual((contents / "Resources/note.icns").read_bytes(), b"test note.icns")
            self.assertEqual(info["CFBundleShortVersionString"], "0.1.0")
            self.assertTrue((contents / "MacOS/note").is_file())
            self.assertEqual(run.call_count, 3)
            self.assertEqual(run.call_args.args[0][-1], str(output))
            self.assertTrue(run.call_args.kwargs["check"])

    def test_preview_macos_bundle(self):
        for target in ("aarch64-apple-darwin", "x86_64-apple-darwin"):
            self.binary(target)
            with patch("package_release.subprocess.run") as run:
                package("v0.1.0-pre", target, self.root)
            contents = self.root / "target/release-packages" / (
                f"note-v0.1.0-pre-{target}/Note Preview.app/Contents"
            )
            with (contents / "Info.plist").open("rb") as stream:
                info = plistlib.load(stream)
            self.assertEqual(info["CFBundleName"], "Note Preview")
            self.assertEqual(info["CFBundleDisplayName"], "Note Preview")
            self.assertEqual(info["CFBundleIdentifier"], "com.github.feeiyu.note.preview")
            self.assertEqual(info["CFBundleShortVersionString"], "0.1.0")
            self.assertEqual(info["CFBundleVersion"], "0.1.0")
            self.assertTrue((contents / "MacOS/note").is_file())
            self.assertEqual(run.call_args.args[0][3], "Note Preview")


if __name__ == "__main__":
    unittest.main()
