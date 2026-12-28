import hashlib
import json
import os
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
    TARGETS, check_branch, check_version, dmg_tools, fetch_tool, macos_dmg, package, package_targets,
    release_channel, release_notes, release_plan, validate_tag, verify_release,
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
        self.git("init", "-q", "-b", "main")
        self.git("commit", "--allow-empty", "-m", "Commit", "-m", "Build-Mode: native")

    def plan_cli(self, *args):
        scripts = self.root / "scripts"
        scripts.mkdir(exist_ok=True)
        for name in ("package_release.py", "install_linux.py"):
            shutil.copyfile(Path(__file__).with_name(name), scripts / name)
        output = subprocess.check_output(
            [sys.executable, "scripts/package_release.py", "plan", *args],
            cwd=self.root, text=True, stderr=subprocess.STDOUT,
        )
        return dict(line.split("=", 1) for line in output.splitlines())

    def test_cut_preserves_patch_on_release_branch_and_advances_main(self):
        self.init_repo()
        self.manifest.write_text('[package]\nversion = "0.4.2"\n')
        self.git("add", "crates/note/Cargo.toml")
        self.git("commit", "-m", "Release tooling")
        self.git("clone", "-q", "--bare", ".", "remote.git")
        next_version = check_branch("v0.4.x", "remote.git", self.root)
        self.assertEqual(next_version, "0.5.0")
        self.manifest.write_text(f'[package]\nversion = "{next_version}"\n')
        self.git("commit", "-am", "Start development")
        self.git("push", "-q", "--atomic", "remote.git", "HEAD^:refs/heads/v0.4.x", "HEAD:refs/heads/main")
        self.assertEqual(check_branch("v0.5.x", "remote.git", self.root), "0.6.0")
        self.git("fetch", "-q", "remote.git", "refs/heads/v0.4.x:refs/heads/v0.4.x")
        self.git("switch", "-q", "v0.4.x")
        self.assertIn('version = "0.4.2"', self.manifest.read_text())
        self.assertEqual(check_version("v0.4.3", "remote.git", self.root), "0.4.3")
        with self.assertRaisesRegex(ValueError, "Check out main"):
            check_branch("v0.4.x", "remote.git", self.root)
        self.git("commit", "--allow-empty", "-m", "Unpushed")
        with self.assertRaisesRegex(ValueError, "up-to-date"):
            check_version("v0.4.3", "remote.git", self.root)

    def test_cut_rejects_wrong_series_existing_branch_and_stale_main(self):
        self.init_repo()
        self.git("clone", "-q", "--bare", ".", "remote.git")
        for branch in ("v0.2.x", "v0.01.x", "v0.1.0", "main"):
            with self.subTest(branch=branch), self.assertRaises(ValueError):
                check_branch(branch, "remote.git", self.root)
        self.git("commit", "--allow-empty", "-m", "Unpushed")
        with self.assertRaisesRegex(ValueError, "up-to-date"):
            check_branch("v0.1.x", "remote.git", self.root)
        self.git("push", "-q", "remote.git", "HEAD:refs/heads/main", "HEAD:refs/heads/v0.1.x")
        with self.assertRaisesRegex(ValueError, "remote branch"):
            check_branch("v0.1.x", "remote.git", self.root)
        self.git("branch", "v0.1.x")
        with self.assertRaisesRegex(ValueError, "Local branch"):
            check_branch("v0.1.x", "remote.git", self.root)

    def test_version_order_and_preview_promotion(self):
        self.init_repo()
        self.git("switch", "-qc", "v0.1.x")
        self.git("tag", "v0.1.9-pre")
        self.git("tag", "v1.0.0-rc.1")
        self.git("tag", "-a", "v0.0.8", "-m", "Previous stable")
        for tag in ("v0.1.9-pre", "v0.1.8", "v0.1.8-pre", "v0.1.7", "v0.1.09", "v0.2.0-rc"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                check_version(tag, ".", self.root)
        for tag in ("v0.1.9", "v0.1.10-pre", "v0.1.10"):
            self.assertEqual(check_version(tag, ".", self.root), tag[1:].removesuffix("-pre"))
        self.manifest.write_text('[package]\nversion = "0.1.11"\n')
        with self.assertRaisesRegex(ValueError, "downgrade"):
            check_version("v0.1.10", ".", self.root)

    def test_stable_hotfix_after_next_preview_and_no_return_to_preview(self):
        self.init_repo()
        self.git("switch", "-qc", "v0.1.x")
        self.git("tag", "v0.1.0")
        self.git("tag", "v0.2.0-pre")
        self.assertEqual(check_version("v0.1.1", ".", self.root), "0.1.1")
        for tag in ("v0.1.0", "v0.1.0-pre", "v0.1.1-pre"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                check_version(tag, ".", self.root)

    def test_release_requires_matching_existing_branch_and_manifest(self):
        self.init_repo()
        self.git("branch", "v0.1.x")
        with self.assertRaisesRegex(ValueError, "Check out v0.1.x"):
            check_version("v0.1.0-pre", ".", self.root)
        self.git("clone", "-q", "--bare", ".", "remote.git")
        self.git("switch", "-qc", "v0.2.x")
        with self.assertRaisesRegex(ValueError, "Missing remote"):
            check_version("v0.2.0", "remote.git", self.root)
        with self.assertRaisesRegex(ValueError, "does not match"):
            check_version("v0.2.0", ".", self.root)

    def test_ci_allows_retry_on_release_history_but_not_main_or_preview_after_stable(self):
        self.init_repo()
        self.git("tag", "v0.1.0")
        self.git("branch", "v0.1.x")
        self.git("commit", "--allow-empty", "-m", "New feature")
        self.git("update-ref", "refs/remotes/origin/v0.1.x", "v0.1.x")
        with self.assertRaisesRegex(ValueError, "does not match release tag"):
            verify_release("v0.1.0", self.root)
        self.git("tag", "v0.1.0-pre")
        with self.assertRaisesRegex(ValueError, "not on origin/v0.1.x"):
            verify_release("v0.1.0-pre", self.root)
        self.git("switch", "-q", "v0.1.x")
        self.git("commit", "--allow-empty", "-m", "Fix")
        self.git("update-ref", "refs/remotes/origin/v0.1.x", "HEAD")
        self.git("switch", "-q", "--detach", "v0.1.0")
        verify_release("v0.1.0", self.root)
        self.git("tag", "v0.1.1-pre")
        self.manifest.write_text('[package]\nversion = "0.1.1"\n')
        with self.assertRaisesRegex(ValueError, "already Stable"):
            verify_release("v0.1.1-pre", self.root)

    def test_platform_plan_for_both_channels(self):
        self.init_repo()
        linux = "x86_64-unknown-linux-gnu"
        windows = "x86_64-pc-windows-msvc"
        arm = "aarch64-apple-darwin"
        intel = "x86_64-apple-darwin"
        for tag, channel in (("v0.1.0", "stable"), ("v0.1.0-pre", "preview")):
            for mode in ("cross", "native"):
                with self.subTest(tag=tag, mode=mode):
                    self.git("tag", "-a", tag, "-m", f"Note {tag}", "-m", f"Build-Mode: {mode}")
                    packages = [{"os": "ubuntu-22.04", "target": linux},
                                {"os": "windows-2022", "target": windows},
                                {"os": "macos-15", "target": arm},
                                {"os": "macos-15-intel", "target": intel}]
                    assets = [f"note-{tag}-{linux}.deb", f"note-{tag}-{linux}.rpm",
                              f"note-{tag}-{windows}.zip", f"note-{tag}-{arm}.dmg",
                              f"note-{tag}-{intel}.dmg"]
                    matrices = {
                        "native": packages if mode == "native" else packages[:1],
                        "cross": [] if mode == "native" else [windows, arm, intel],
                        "package": packages,
                    }
                    self.assertEqual(release_plan(tag, self.root), (channel, matrices, assets))
                    self.git("tag", "-d", tag)

                    # A manual build must produce the same packages without a Git tag.
                    args = ["--channel", channel]
                    if mode == "native":
                        args.append("--native")
                    values = self.plan_cli(*args)
                    self.assertEqual(values["tag"], tag)
                    self.assertEqual(values["channel"], channel)
                    self.assertEqual(values["assets"].split(), assets)
                    for name, jobs in matrices.items():
                        self.assertEqual(json.loads(values[name]), jobs)

    def test_all_tags_include_both_macs_and_ignore_commit_message(self):
        self.init_repo()
        self.git("tag", "v0.1.0")
        self.git("tag", "-a", "v0.1.0-pre", "-m", "Note v0.1.0-pre", "-m", "Build-macOS: false")
        for tag in ("v0.1.0", "v0.1.0-pre"):
            _, matrices, assets = release_plan(tag, self.root)
            self.assertEqual(len(matrices["package"]), 4)
            self.assertEqual(len(matrices["cross"]), 3)
            self.assertEqual(sum(asset.endswith(".dmg") for asset in assets), 2)

    def test_native_plan_outputs_empty_cross_list_for_ci(self):
        self.init_repo()
        self.git("tag", "-a", "v0.1.0", "-m", "Build-Mode: native")
        values = self.plan_cli("--tag", "v0.1.0")
        self.assertEqual(values["tag"], "v0.1.0")
        self.assertEqual(values["cross"], "[]")
        self.assertEqual(values["native"], values["package"])

    def test_manual_options_cannot_override_a_tag(self):
        self.init_repo()
        self.git("tag", "v0.1.0")
        for options in (["--channel", "preview"], ["--macos"], ["--native"]):
            with self.subTest(options=options), self.assertRaises(subprocess.CalledProcessError) as error:
                self.plan_cli("--tag", "v0.1.0", *options)
            self.assertEqual(error.exception.returncode, 2)

    def test_missing_tag_and_removed_platform_options_fail(self):
        self.init_repo()
        with self.assertRaisesRegex(ValueError, "Missing"):
            release_plan("v0.1.0", self.root)
        for option in ("--mac", "--macos"):
            with self.subTest(option=option), self.assertRaises(subprocess.CalledProcessError) as error:
                self.plan_cli("--channel", "preview", option)
            self.assertEqual(error.exception.returncode, 2)

    def test_invalid_build_modes_fail_before_building(self):
        self.init_repo()
        for option in ("Build-Mode: auto", "Build-Mode:", "Build-Mode=native", "build-mode: native",
                       "Build-Mode: cross\nBuild-Mode: cross", "Build-Mode: native\nBuild-Mode: cross"):
            with self.subTest(option=option), self.assertRaisesRegex(ValueError, "Build-Mode"):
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
            notes = release_notes("v0.1.0-pre", self.root)
            for section in body.split("</details>"):
                self.assertIn(section.strip(), notes)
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

    def test_first_launch_help_matches_the_tag_and_channel(self):
        self.init_repo()
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=self.root, text=True).strip()
        link = f"[{sha[:7]}](https://github.com/feeiyu/note/commit/{sha})"
        body = ("<details>\n<summary>简体中文</summary>\n\n"
                f"## 新增功能\n- 功能。 {link}\n## 问题修复\n- 无。\n## 优化\n- 无。\n\n</details>\n\n"
                f"## New Features\n- Feature. {link}\n## Bug Fixes\n- None.\n## Improvements\n- None.")
        directory = self.root / "docs/releases"
        directory.mkdir(parents=True)
        for tag, app in (("v0.1.0", "Note"), ("v0.1.0-pre", "Note Preview")):
            (directory / f"{tag}.md").write_text(body, encoding="utf-8")
            notes = release_notes(tag, self.root)
            self.git("tag", "-a", tag, "-m", f"Note {tag}")
            self.assertEqual(release_notes(tag, self.root), notes)
            chinese, english = notes.split("</details>")
            for section in (chinese, english):
                self.assertEqual(section.count("sudo xattr"), 1)
                self.assertIn(f'`sudo xattr -r -d com.apple.quarantine "/Applications/{app}.app"`',
                              section)
                self.assertLess(section.index("SHA256SUMS"), section.index("sudo xattr"))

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

    @unittest.skipUnless(sys.platform == "linux", "requires a Linux host")
    def test_build_all_uses_ci_scripts_and_checksums_only_requested_packages(self):
        dist = self.root / "dist"
        dist.mkdir()
        (dist / "old.zip").write_bytes(b"old")

        def fake_package(tag, target, root):
            outputs = []
            for ext in TARGETS[target].extensions:
                path = root / "dist" / f"note-{tag}-{target}.{ext}"
                path.write_bytes(target.encode())
                outputs.append(path)
            return outputs

        with (
            patch("package_release.subprocess.check_output", return_value="x86_64-unknown-linux-gnu\n"),
            patch("package_release.subprocess.run") as run,
            patch("package_release.package", side_effect=fake_package),
        ):
            outputs = package_targets("v0.1.0-pre", "all", build=True, root=self.root)
        self.assertEqual([call.args[0] for call in run.call_args_list], [
            ["bash", "scripts/build_native.sh", "x86_64-unknown-linux-gnu"],
            ["bash", "scripts/build_cross.sh", "x86_64-pc-windows-msvc"],
            ["bash", "scripts/build_cross.sh", "aarch64-apple-darwin"],
            ["bash", "scripts/build_cross.sh", "x86_64-apple-darwin"],
        ])
        for call in run.call_args_list:
            self.assertEqual(call.kwargs["env"]["NOTE_RELEASE_CHANNEL"], "preview")
            self.assertTrue(call.kwargs["check"])
        self.assertEqual(len(outputs), 6)
        self.assertEqual(outputs[-1], dist / "SHA256SUMS")
        self.assertEqual(outputs[-1].read_text().splitlines(), [
            f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}" for path in outputs[:-1]
        ])

    def test_failed_build_never_packages_an_old_binary(self):
        target = "x86_64-pc-windows-msvc"
        self.binary(target)
        with (
            patch("package_release.subprocess.check_output", return_value=target),
            patch("package_release.subprocess.run", side_effect=subprocess.CalledProcessError(1, "build")),
            self.assertRaises(subprocess.CalledProcessError),
        ):
            package_targets("v0.1.0", target, build=True, root=self.root)
        self.assertFalse((self.root / "dist").exists())

    @unittest.skipUnless(sys.platform == "linux" and os.uname().machine == "x86_64", "Linux x64 cross builds")
    def test_cross_build_rejects_unapproved_sdks_before_setup(self):
        scripts = self.root / "scripts"
        scripts.mkdir()
        script = scripts / "build_cross.sh"
        shutil.copyfile(Path(__file__).with_name(script.name), script)
        for target, extra, expected in (
            ("--cache-xwin", {}, "NOTE_XWIN_AUTHORIZED"),
            ("x86_64-pc-windows-msvc", {}, "NOTE_XWIN_AUTHORIZED"),
            ("aarch64-apple-darwin", {"SDKROOT": "/custom.sdk"}, "NOTE_MACOS_SDK_AUTHORIZED"),
            ("x86_64-apple-darwin", {"SDKROOT": "/custom.sdk"}, "NOTE_MACOS_SDK_AUTHORIZED"),
        ):
            with self.subTest(target=target):
                result = subprocess.run(
                    ["bash", script, target], text=True, capture_output=True,
                    env={"PATH": os.environ["PATH"], "NOTE_RELEASE_CHANNEL": "preview", **extra},
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(expected, result.stderr)
                self.assertFalse((self.root / "target").exists())

    @unittest.skipUnless(sys.platform == "linux" and os.uname().machine == "x86_64", "Linux x64 cross builds")
    def test_xwin_warmup_uses_pinned_sdk_without_building(self):
        scripts = self.root / "scripts"
        scripts.mkdir()
        for name in ("build_cross.sh", "xwin.sh"):
            shutil.copyfile(Path(__file__).with_name(name), scripts / name)
        # No compiler, channel, network or Microsoft files needed.
        tool = scripts / "cargo-xwin"
        tool.write_text(
            '#!/bin/bash\nset -eu\n'
            'test -n "$XWIN_SDK_VERSION"\ntest -n "$XWIN_CRT_VERSION"\n'
            'echo "$* $XWIN_ARCH $XWIN_CACHE_DIR"\n'
        )
        tool.chmod(0o755)
        result = subprocess.check_output(
            ["bash", scripts / "build_cross.sh", "--cache-xwin"], text=True,
            env={"PATH": f"{scripts}:{os.environ['PATH']}", "NOTE_XWIN_AUTHORIZED": "true"},
        )
        self.assertEqual(result.strip(), f"cache xwin x86_64 {self.root}/target/release-tools/xwin")

    @unittest.skipUnless(sys.platform == "linux" and os.uname().machine == "x86_64", "Linux x64 cross builds")
    def test_open_sdk_download_is_pinned_and_fails_closed(self):
        scripts = self.root / "scripts"
        scripts.mkdir()
        script = scripts / "build_cross.sh"
        shutil.copyfile(Path(__file__).with_name(script.name), script)
        # Stop at the download boundary: no real compiler, SDK or network needed.
        for command, body in {
            "clang": "echo 18.1.3",
            "clang++": "exit 1",
            "llvm-ar": "exit 1",
            "llvm-readobj": "exit 1",
            "rustc": "echo /nonexistent",
            "curl": 'echo "$@" >&2; echo corrupt > "${!#}"',
        }.items():
            path = scripts / command
            path.write_text(f"#!/bin/bash\n{body}\n")
            path.chmod(0o755)
        result = subprocess.run(
            ["bash", script, "aarch64-apple-darwin"], text=True, capture_output=True,
            env={"PATH": f"{scripts}:{os.environ['PATH']}", "NOTE_RELEASE_CHANNEL": "stable",
                 "CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS": "--sysroot=/test"},
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("github.com/tpoechtrager/osxcross-open-sdk/releases/", result.stderr)
        self.assertNotIn("macosx-sdks", result.stderr)
        self.assertEqual(list((self.root / "target/release-tools").iterdir()), [])

    @unittest.skipUnless(sys.platform == "linux", "Linux DMG tools only")
    def test_dmg_tools_prefer_existing_commands(self):
        with (
            patch("package_release.shutil.which", side_effect=lambda name: f"/custom/{name}"),
            patch("package_release.subprocess.check_output", return_value="go version go1.24.1 linux/amd64"),
            patch("package_release.subprocess.run") as run,
        ):
            tools = dmg_tools(self.root)
        self.assertEqual(tools["rcodesign"], "/custom/rcodesign")
        self.assertEqual(tools["go"], "/custom/go")
        self.assertEqual(tools["fsck"], "/custom/fsck.hfsplus")
        run.assert_not_called()

    @unittest.skipUnless(sys.platform == "linux" and os.uname().machine == "x86_64", "Linux x64 DMG tools")
    def test_dmg_tools_provision_missing_commands_and_old_go(self):
        with (
            patch("package_release.shutil.which", side_effect=lambda name: "/usr/bin/go" if name == "go" else None),
            patch("package_release.subprocess.check_output", return_value="go version go1.22.0 linux/amd64"),
            patch("package_release.fetch_tool", side_effect=lambda *args: args[-1]) as fetch,
            patch("package_release.deb_tool", side_effect=lambda *args: args[-1]) as deb,
        ):
            tools = dmg_tools(self.root)
        self.assertEqual(tools, {"go": "bin/go", "rcodesign": "rcodesign", "fsck": "fsck.hfsplus",
                                 "dmg2img": "dmg2img"})
        self.assertEqual(fetch.call_count, 2)
        self.assertEqual({c.args[1] for c in deb.call_args_list}, {"hfsprogs", "dmg2img"})

    def test_tool_digest_mismatch_never_extracts_or_caches(self):
        def corrupt_download(args, **kwargs):
            self.assertEqual(args[0], "curl")
            Path(args[-1]).write_bytes(b"corrupt")

        cache = self.root / "tools"
        cache.mkdir()
        with patch("package_release.subprocess.run", side_effect=corrupt_download):
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                fetch_tool(cache, "https://example.invalid/tool", "0" * 64, "tool")
        self.assertEqual(list(cache.iterdir()), [])

    @patch("package_release.sys.platform", "linux")
    def test_local_mac_packaging_does_not_invoke_apple_tools(self):
        target = "aarch64-apple-darwin"
        self.binary(target)
        with patch("package_release.linux_dmg") as dmg:
            output, = package("v0.1.0-pre", target, self.root)
        app, path = dmg.call_args.args
        self.assertEqual(app.name, "Note Preview.app")
        self.assertEqual(path, output)
        self.assertEqual((app / "Contents/MacOS/note").read_bytes(), b"test executable")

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

    @patch("package_release.sys.platform", "darwin")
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
            command = run.call_args.args[0]
            self.assertEqual(command[command.index("-size") + 1], "128m")
            self.assertEqual(command[-1], str(output))
            self.assertTrue(run.call_args.kwargs["check"])

    def test_macos_dmg_reserves_space_for_the_whole_staging_directory(self):
        stage = self.root / "stage"
        app = stage / "Note Preview.app"
        app.mkdir(parents=True)
        with (app / "note").open("wb") as binary:
            binary.truncate(65 * 1024 * 1024)
        # Files beside the app count, but a link must not count its target twice.
        (stage / "README.md").write_text("readme")
        (stage / "link").symlink_to(app / "note")
        with patch("package_release.subprocess.run") as run:
            macos_dmg(app, self.root / "note.dmg")
        command = run.call_args.args[0]
        self.assertEqual(command[:2], ["hdiutil", "create"])
        self.assertEqual(command[command.index("-size") + 1], "130m")
        self.assertEqual(command[command.index("-format") + 1], "UDZO")

    @patch("package_release.sys.platform", "darwin")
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
