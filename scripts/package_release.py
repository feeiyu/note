"""Validate tag versions and package the already-built Note executable."""

import argparse
import json
import plistlib
import re
import shutil
import subprocess
import tomllib
import zipfile
from pathlib import Path
from typing import NamedTuple

from install_linux import channel_desktop, channel_identity

ROOT = Path(__file__).resolve().parents[1]
COMMIT_LINK = re.compile(
    r"\[([0-9a-f]{7})\]\(https://github\.com/feeiyu/note/commit/([0-9a-f]{40})\)"
)
NUMBER = r"(?:0|[1-9][0-9]*)"
VERSION = rf"{NUMBER}\.{NUMBER}\.{NUMBER}"
TAG = re.compile(rf"v({VERSION})(-pre)?")


class Target(NamedTuple):
    platform: str
    runner: str
    extensions: tuple[str, ...]


TARGETS = {
    "x86_64-unknown-linux-gnu": Target("linux", "ubuntu-22.04", ("deb", "rpm")),
    "x86_64-pc-windows-msvc": Target("windows", "windows-2022", ("zip",)),
    "aarch64-apple-darwin": Target("macos", "macos-15", ("dmg",)),
    "x86_64-apple-darwin": Target("macos", "macos-15-intel", ("dmg",)),
}


def note_version(root):
    version = tomllib.loads((root / "crates/note/Cargo.toml").read_text())["package"]["version"]
    if not re.fullmatch(VERSION, version):
        raise ValueError("Note crate version must be MAJOR.MINOR.PATCH without a suffix")
    return version


def check_version(tag, remote, root=ROOT):
    """Pre-tag check only: CI must also be able to rerun an existing tag."""
    requested = TAG.fullmatch(tag)
    if not requested:
        raise ValueError("Expected vMAJOR.MINOR.PATCH or vMAJOR.MINOR.PATCH-pre")

    def numbers(version):
        return tuple(map(int, version.split(".")))

    version = numbers(requested[1])
    if version < numbers(note_version(root)):
        raise ValueError(f"{tag} would downgrade the Note crate")
    refs = subprocess.check_output(
        ["git", "ls-remote", "--tags", "--refs", "--", remote], cwd=root, text=True
    )
    for line in refs.splitlines():
        name = line.split("\t")[1].removeprefix("refs/tags/")
        existing = TAG.fullmatch(name)
        # For the same numeric version, only Preview -> Stable is allowed.
        if existing and (version, not requested[2]) <= (numbers(existing[1]), not existing[2]):
            raise ValueError(f"{tag} must be newer than remote tag {name}")
    return requested[1]


def validate_tag(tag, root=ROOT):
    version = note_version(root)
    if tag not in (f"v{version}", f"v{version}-pre"):
        raise ValueError(f"Tag {tag!r} must be v{version} or v{version}-pre")
    return version


def release_channel(tag, root=ROOT):
    validate_tag(tag, root)
    return "preview" if tag.endswith("-pre") else "stable"


def build_macos(tag, root):
    # A lightweight tag's contents are the commit message, not release options.
    contents = subprocess.check_output(
        ["git", "tag", "--list", tag, "--format=%(objecttype)%0a%(contents)"],
        cwd=root, text=True,
    )
    kind, _, message = contents.partition("\n")
    if kind == "commit":
        return False
    if kind != "tag":
        raise ValueError(f"Missing or invalid release tag: {tag}")
    options = [line.strip() for line in message.splitlines()
               if re.match(r"\s*Build-macOS\b", line, re.IGNORECASE)]
    if not options:
        return False
    if len(options) != 1 or options[0] not in ("Build-macOS: true", "Build-macOS: false"):
        raise ValueError("Expected exactly one Build-macOS: true or Build-macOS: false")
    return options[0] == "Build-macOS: true"


def release_plan(tag, root=ROOT):
    channel = release_channel(tag, root)
    macos = build_macos(tag, root)
    builds, assets = [], []
    for target, spec in TARGETS.items():
        if spec.platform == "macos" and not macos:
            continue
        builds.append({"os": spec.runner, "target": target})
        assets.extend(f"note-{tag}-{target}.{ext}" for ext in spec.extensions)
    return channel, {"include": builds}, assets


def note_entries(path, body, headings, empty):
    """Keep section, bullet and commit order so translations can be compared."""
    lines = iter(line.rstrip() for line in body.splitlines() if line.strip())
    line = next(lines, "")
    entries = []
    for section, heading in enumerate(headings):
        if line != heading:
            raise ValueError(f"{path}: expected {heading!r}, found {line!r}")
        line = next(lines, "")
        if not line.startswith("- "):
            raise ValueError(f"{path}: missing '- ' entries for {heading}")
        if line == empty:
            line = next(lines, "")
            continue
        while line.startswith("- "):
            summary, _, links = line[2:].partition(" [")
            if not summary.strip() or not links:
                raise ValueError(f"{path}: expected a description and commit link: {line!r}")
            commits = []
            for link in ("[" + links).split():
                match = COMMIT_LINK.fullmatch(link)
                if not match or not match[2].startswith(match[1]):
                    raise ValueError(f"{path}: invalid commit link {link!r}")
                commits.append(match[2])
            entries.append((section, commits))
            line = next(lines, "")
    if line:
        raise ValueError(f"{path}: unexpected line {line!r}")
    if not entries:
        raise ValueError(f"{path}: describe at least one change")
    return entries


def release_notes(tag, root=ROOT):
    """Publish the reviewed Markdown verbatim, with Chinese collapsed on GitHub."""
    validate_tag(tag, root)
    path = root / "docs/releases" / f"{tag}.md"
    body = path.read_text(encoding="utf-8").strip()
    start = "<details>\n<summary>简体中文</summary>\n\n"
    chinese, end, english = body.removeprefix(start).partition("\n\n</details>\n\n")
    if not body.startswith(start) or not end:
        raise ValueError(f"{path}: expected a 简体中文 details block followed by English notes")
    entries = note_entries(path, english, ("## New Features", "## Bug Fixes", "## Improvements"),
                           "- None.")
    translated = note_entries(path, chinese, ("## 新增功能", "## 问题修复", "## 优化"), "- 无。")
    if entries != translated:
        raise ValueError(f"{path}: English and Chinese must link the same commits per entry")
    commits = {sha for _, links in entries for sha in links}
    for sha in sorted(commits):
        if subprocess.run(["git", "merge-base", "--is-ancestor", sha, "HEAD"], cwd=root).returncode:
            raise ValueError(f"{path}: commit {sha} is not in the release history")
    return body


def linux_packages(stage, dist, binary, icons, notices, channel, version):
    _, app_id, name = channel_identity(channel)
    payload = stage / "payload"
    executable = Path("usr/bin") / name
    launcher = Path("usr/share/applications") / f"{app_id}.desktop"
    icon = Path("usr/share/icons/hicolor/512x512/apps") / f"{app_id}.png"
    copyright_file = Path("usr/share/doc") / name / "copyright"
    for path in (executable, launcher, icon, copyright_file):
        (payload / path).parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(binary, payload / executable)
    (payload / executable).chmod(0o755)
    (payload / launcher).write_text(channel_desktop(
        (icons / "com.github.feeiyu.note.desktop").read_text(), channel, icon=Path("/") / icon
    ))
    shutil.copyfile(icons / "note.png", payload / icon)
    shutil.copyfile(notices, payload / copyright_file)

    # Resolve Debian package names and minimum versions from the actual linked ELF.
    (stage / "debian").mkdir()
    (stage / "debian/control").write_text(f"Source: {name}\n")
    (payload / "DEBIAN").mkdir()
    deps = subprocess.check_output(
        ["dpkg-shlibdeps", "-O", payload / executable], cwd=stage, text=True
    ).strip().removeprefix("shlibs:Depends=")
    (payload / "DEBIAN/control").write_text(
        f"Package: {name}\nVersion: {version}\nArchitecture: amd64\n"
        f"Maintainer: feeiyu <feeiyu@users.noreply.github.com>\nDepends: {deps}\n"
        "Description: Native Markdown editor\n"
    )
    deb = dist / f"{stage.name}.deb"
    subprocess.run(["dpkg-deb", "--build", "--root-owner-group", payload, deb], check=True)

    # Reuse the same /usr tree; rpmbuild derives RPM dependencies from its ELF files.
    spec = stage / "note.spec"
    spec.write_text(
        f"Name: {name}\nVersion: {version}\nRelease: 1\n"
        "Summary: Native Markdown editor\nLicense: Apache-2.0\nBuildArch: x86_64\n"
        "\n%description\nNative Markdown editor\n"
        '\n%install\nmkdir -p "%{buildroot}"\ncp -a "%{_sourcedir}/usr" "%{buildroot}/"\n'
        f"\n%files\n/{executable}\n/{launcher}\n/{icon}\n"
        f"%dir /{copyright_file.parent}\n%license /{copyright_file}\n"
    )
    rpm = dist / f"{stage.name}.rpm"
    subprocess.run([
        "rpmbuild", "-bb", "--define", f"_topdir {stage}/rpm",
        "--define", f"_sourcedir {payload}", "--define", f"_rpmdir {dist}",
        "--define", f"_rpmfilename {rpm.name}", "--define", "debug_package %{nil}",
        str(spec),
    ], check=True)
    return deb, rpm


def package(tag, target, root=ROOT):
    version = validate_tag(tag, root)
    channel = release_channel(tag, root)
    app_name, app_id, executable_name = channel_identity(channel)
    platform = TARGETS[target].platform
    name = f"note-{tag}-{target}"
    binary = root / "target" / target / "release" / ("note.exe" if platform == "windows" else "note")
    if not binary.is_file():
        raise FileNotFoundError(binary)
    icons = root / "crates/ui/assets/app"
    required = ("note.icns",) if platform == "macos" else (
        ("note.ico",) if platform == "windows" else ("note.png", "com.github.feeiyu.note.desktop")
    )
    for filename in required:
        if not (icons / filename).is_file():
            raise FileNotFoundError(icons / filename)
    # Isolate each package and replace staging only, never the build directory.
    stage = root / "target" / "release-packages" / name
    if stage.exists():
        shutil.rmtree(stage)
    stage.mkdir(parents=True)
    dist = root / "dist"
    dist.mkdir(exist_ok=True)
    notices = root / "THIRD_PARTY_NOTICES.txt"
    if platform == "linux":
        return linux_packages(stage, dist, binary, icons, notices, channel, version)
    (stage / "RELEASE_CHANNEL").write_text(channel + "\n")
    if platform == "macos":
        for filename in ("README.md", "README_zh.md", "THIRD_PARTY_NOTICES.txt"):
            shutil.copy2(root / filename, stage / filename)
        app = stage / f"{app_name}.app"
        contents = app / "Contents"
        (contents / "MacOS").mkdir(parents=True)
        (contents / "Resources").mkdir()
        shutil.copy2(icons / "note.icns", contents / "Resources/note.icns")
        shutil.copy2(root / "THIRD_PARTY_NOTICES.txt", contents / "Resources/THIRD_PARTY_NOTICES.txt")
        executable = contents / "MacOS" / "note"
        shutil.copy2(binary, executable)
        executable.chmod(0o755)
        with (contents / "Info.plist").open("wb") as stream:
            plistlib.dump({
                "CFBundleName": app_name,
                "CFBundleDisplayName": app_name,
                "CFBundleIdentifier": app_id,
                "CFBundleExecutable": "note",
                "CFBundleIconFile": "note.icns",
                "CFBundlePackageType": "APPL",
                "CFBundleShortVersionString": version.split("-")[0],
                "CFBundleVersion": version.split("-")[0],
                "LSMinimumSystemVersion": "11.0",
                "NSHighResolutionCapable": True,
            }, stream)
        # Ad-hoc signing enables local execution, but is not Developer ID signing.
        subprocess.run(["codesign", "--force", "--sign", "-", str(app)], check=True)
        subprocess.run(["codesign", "--verify", "--strict", str(app)], check=True)
        (stage / "Applications").symlink_to("/Applications")
        subprocess.run([
            "hdiutil", "create", "-volname", app_name, "-srcfolder", str(stage),
            "-ov", "-format", "UDZO", str(dist / (name + ".dmg")),
        ], check=True)
        return (dist / (name + ".dmg"),)
    shutil.copy2(binary, stage / (executable_name + ".exe"))
    shutil.copy2(icons / "note.ico", stage / "note.ico")
    output = dist / (name + ".zip")
    with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as archive:
        for path in stage.iterdir():
            archive.write(path, f"{name}/{path.name}")
        comment = notices.read_bytes()
        if len(comment) > zipfile.ZIP_MAX_COMMENT:
            raise ValueError("Third-party notices exceed the ZIP comment limit")
        archive.comment = comment
    return (output,)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("check-version", "validate", "channel", "plan", "notes", "package"))
    parser.add_argument("--tag", required=True)
    parser.add_argument("--remote")
    parser.add_argument("--target", choices=TARGETS)
    args = parser.parse_args()
    if args.command == "check-version":
        if not args.remote:
            parser.error("check-version requires --remote")
        print(check_version(args.tag, args.remote))
    elif args.command == "validate":
        print(validate_tag(args.tag))
    elif args.command == "channel":
        print(release_channel(args.tag))
    elif args.command == "plan":
        channel, matrix, assets = release_plan(args.tag)
        print(f"channel={channel}")
        print(f"matrix={json.dumps(matrix)}")
        print(f"assets={' '.join(assets)}")
    elif args.command == "notes":
        print(release_notes(args.tag))
    else:
        if not args.target:
            parser.error("package requires --target")
        print(*package(args.tag, args.target), sep="\n")


if __name__ == "__main__":
    main()
