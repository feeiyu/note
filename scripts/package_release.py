"""Plan a Note release or build and package one or all release targets."""

import argparse
import hashlib
import json
import math
import os
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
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
SERIES = rf"{NUMBER}\.{NUMBER}"
VERSION = rf"{SERIES}\.{NUMBER}"
TAG = re.compile(rf"v(?P<series>{SERIES})\.(?P<patch>{NUMBER})(?P<preview>-pre)?")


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


def remote_refs(root, remote, *patterns):
    output = subprocess.check_output(
        ["git", "ls-remote", "--refs", "--", remote, *patterns], cwd=root, text=True
    )
    return {ref: sha for sha, ref in (line.split("\t", 1) for line in output.splitlines())}


def require_remote_tip(root, branch, refs):
    current = subprocess.check_output(["git", "branch", "--show-current"], cwd=root, text=True).strip()
    if current != branch:
        raise ValueError(f"Check out {branch} first")
    tip = refs.get(f"refs/heads/{branch}")
    if not tip:
        raise ValueError(f"Missing remote branch {branch}")
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
    if head != tip:
        raise ValueError(f"Expected up-to-date {branch} matching the remote tip")


def check_branch(branch, remote, root=ROOT):
    """Return the next main version without modifying the release base."""
    major, minor, _ = note_version(root).split(".")
    expected = f"v{major}.{minor}.x"
    if branch != expected:
        raise ValueError(f"Current Note version requires branch {expected}")
    refs = remote_refs(root, remote, "refs/heads/main", f"refs/heads/{branch}")
    require_remote_tip(root, "main", refs)
    if subprocess.check_output(["git", "branch", "--list", branch], cwd=root):
        raise ValueError(f"Local branch {branch} already exists")
    if f"refs/heads/{branch}" in refs:
        raise ValueError(f"Cannot recreate existing remote branch {branch}")
    return f"{major}.{int(minor) + 1}.0"


def parse_tag(tag):
    requested = TAG.fullmatch(tag)
    if not requested:
        raise ValueError("Expected vMAJOR.MINOR.PATCH or vMAJOR.MINOR.PATCH-pre")
    return requested


def check_series(requested, tags):
    """A series progresses from Preview to Stable, never back to Preview."""
    patch = int(requested["patch"])
    for name in tags:
        existing = TAG.fullmatch(name)
        if not existing or existing["series"] != requested["series"]:
            continue
        if requested["preview"] and not existing["preview"]:
            raise ValueError(f"v{requested['series']}.x is already Stable ({name}); cannot publish Preview")
        previous = int(existing["patch"])
        promotion = existing["preview"] and not requested["preview"]
        if patch < previous or (patch == previous and not promotion):
            raise ValueError(f"{requested[0]} must be newer than remote tag {name}")


def check_version(tag, remote, root=ROOT):
    """Before tagging, require an existing release branch and a fresh tag."""
    requested = parse_tag(tag)
    branch = f"v{requested['series']}.x"
    refs = remote_refs(root, remote, f"refs/heads/{branch}", f"refs/tags/v{requested['series']}.*")
    require_remote_tip(root, branch, refs)
    check_series(requested, (name.removeprefix("refs/tags/") for name in refs))
    version = note_version(root)
    series, patch = version.rsplit(".", 1)
    if series != requested["series"]:
        raise ValueError(f"Note version {version} does not match {branch}")
    if int(requested["patch"]) < int(patch):
        raise ValueError(f"{tag} would downgrade the Note crate")
    return tag[1:].removesuffix("-pre")


def verify_release(tag, root=ROOT):
    """CI has a detached HEAD, full history, and the tag being published."""
    validate_tag(tag, root)
    requested = parse_tag(tag)
    branch = f"v{requested['series']}.x"
    commits = subprocess.check_output(
        ["git", "rev-parse", f"refs/tags/{tag}^{{commit}}", "HEAD"], cwd=root, text=True
    ).splitlines()
    if commits[0] != commits[1]:
        raise ValueError(f"HEAD does not match release tag {tag}")
    # The branch may have advanced since the atomic push, e.g. on a retry.
    if subprocess.run(["git", "merge-base", "--is-ancestor", "HEAD", f"refs/remotes/origin/{branch}"],
                      cwd=root).returncode:
        raise ValueError(f"Release commit for {tag} is not on origin/{branch}")
    tags = subprocess.check_output(["git", "tag", "--list"], cwd=root, text=True)
    check_series(requested, (name for name in tags.splitlines() if name != tag))


def validate_tag(tag, root=ROOT):
    version = note_version(root)
    if tag not in (f"v{version}", f"v{version}-pre"):
        raise ValueError(f"Tag {tag!r} must be v{version} or v{version}-pre")
    return version


def release_channel(tag, root=ROOT):
    validate_tag(tag, root)
    return "preview" if tag.endswith("-pre") else "stable"


def build_mode(tag, root):
    # A lightweight tag's contents are the commit message, not release options.
    contents = subprocess.check_output(
        ["git", "tag", "--list", tag, "--format=%(objecttype)%0a%(contents)"],
        cwd=root, text=True,
    )
    kind, _, message = contents.partition("\n")
    if kind == "commit":
        return "cross"
    if kind != "tag":
        raise ValueError(f"Missing or invalid release tag: {tag}")

    lines = [line.strip() for line in message.splitlines()
             if re.match(r"\s*Build-Mode\b", line, re.IGNORECASE)]
    if not lines:
        return "cross"
    if len(lines) != 1 or lines[0] not in ("Build-Mode: cross", "Build-Mode: native"):
        raise ValueError("Expected exactly one Build-Mode: cross or Build-Mode: native")
    return lines[0].split(": ")[1]


def release_plan(tag, root=ROOT):
    channel = release_channel(tag, root)
    return channel, *build_plan(tag, build_mode(tag, root))


def build_plan(tag, mode):
    native, cross, packages, assets = [], [], [], []
    for target, spec in TARGETS.items():
        # Every binary is verified and packaged on its target OS, regardless of build host.
        job = {"target": target, "os": spec.runner}
        packages.append(job)
        if spec.platform == "linux" or mode == "native":
            native.append(job)
        else:
            cross.append(target)
        assets.extend(f"note-{tag}-{target}.{ext}" for ext in spec.extensions)
    return {"native": native, "cross": cross, "package": packages}, assets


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
    """Validate the changelog and add channel-specific macOS first-launch help."""
    channel = release_channel(tag, root)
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
    app, _, _ = channel_identity(channel)
    command = f'`sudo xattr -r -d com.apple.quarantine "/Applications/{app}.app"`'
    chinese += (
        "\n\n## 在 macOS 上首次打开\n\n"
        f"将 `{app}.app` 拖入“应用程序”（`/Applications`）。如果 macOS 阻止首次打开，"
        "请先确认下载来源可信，并对照本版本的 `SHA256SUMS` 校验 DMG。"
        "校验一致后，可在终端中执行以下命令移除该应用的隔离标记，再重新打开："
        f"\n\n{command}"
    )
    english += (
        "\n\n## First launch on macOS\n\n"
        f"Drag `{app}.app` to `/Applications`. If macOS blocks the first launch, "
        "confirm you trust the download and verify the DMG against this release’s `SHA256SUMS`. "
        "Only if it matches, run this command in Terminal to remove the app’s quarantine flag, "
        f"then reopen it:\n\n{command}"
    )
    return start + chinese + end + english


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


def fetch_tool(cache, url, sha256, executable):
    """Extract a pinned Linux distribution into the project, never into /usr."""
    destination = cache / sha256
    if not (destination / executable).is_file():
        with tempfile.TemporaryDirectory(dir=cache) as directory:
            work = Path(directory)
            archive = work / "tool.tar.gz"
            subprocess.run([
                "curl", "-fsSL", "--proto", "=https", "--retry", "3", "--retry-all-errors",
                url, "-o", archive,
            ], check=True)
            with archive.open("rb") as stream:
                if hashlib.file_digest(stream, "sha256").hexdigest() != sha256:
                    raise ValueError(f"Incorrect SHA-256 for {url}")
            unpack = work / "unpack"
            unpack.mkdir()
            subprocess.run(["tar", "-xzf", archive, "-C", unpack, "--strip-components=1"], check=True)
            if not os.access(unpack / executable, os.X_OK):
                raise ValueError(f"Missing executable {executable} in {url}")
            unpack.rename(destination)
    return destination / executable


def deb_tool(cache, package_name, executable):
    """Use authenticated distro packages without installing them system-wide."""
    destination = cache / package_name
    paths = [Path(folder) / executable for folder in ("usr/bin", "usr/sbin", "sbin")]
    if not destination.exists():
        if not shutil.which("apt-get") or not shutil.which("dpkg-deb"):
            raise ValueError(f"Install {package_name} to provide {executable} on this host")
        with tempfile.TemporaryDirectory(dir=cache) as directory:
            work = Path(directory)
            subprocess.run(["apt-get", "download", package_name], cwd=work, check=True)
            archive, = work.glob("*.deb")
            subprocess.run(["dpkg-deb", "-x", archive, work / "unpack"], check=True)
            (work / "unpack").rename(destination)
    for path in paths:
        if os.access(destination / path, os.X_OK):
            return destination / path
    raise ValueError(f"Cannot find {executable} in {package_name}")


def dmg_tools(root):
    cache = root / "target/release-tools"
    cache.mkdir(parents=True, exist_ok=True)
    go = shutil.which("go")
    if go:
        version = subprocess.check_output([go, "version"], text=True)
        match = re.search(r"\bgo(\d+)\.(\d+)", version)
        if match and tuple(map(int, match.groups())) < (1, 24):
            go = None
    if os.uname().machine != "x86_64" and (not go or not shutil.which("rcodesign")):
        raise ValueError("Install Go 1.24+ and rcodesign on non-x86_64 Linux hosts")
    return {
        "go": go or fetch_tool(
            cache, "https://go.dev/dl/go1.27.5.linux-amd64.tar.gz",
            "174b28eaedab04ef98bf14ee72d24122d14f66fcde618c76028b61d9f88fff91", "bin/go",
        ),
        "rcodesign": shutil.which("rcodesign") or fetch_tool(
            cache, "https://github.com/indygreg/apple-platform-rs/releases/download/"
            "apple-codesign/0.29.0/apple-codesign-0.29.0-x86_64-unknown-linux-musl.tar.gz",
            "dbe85cedd8ee4217b64e9a0e4c2aef92ab8bcaaa41f20bde99781ff02e600002", "rcodesign",
        ),
        "dmg2img": shutil.which("dmg2img") or deb_tool(cache, "dmg2img", "dmg2img"),
        "fsck": shutil.which("fsck.hfsplus") or deb_tool(cache, "hfsprogs", "fsck.hfsplus"),
    }


def build_mkdmg(work, go):
    """Build the pinned Linux DMG writer in a private copy, not the Go cache."""
    module = "github.com/leaanthony/dmg@v0.0.0-20260731075144-3d3581c3dfa3"
    info = json.loads(subprocess.check_output([go, "mod", "download", "-json", module], cwd=work))
    if info["Sum"] != "h1:3Fl7lHp9ImQU4Y/0QtO7B/vjlMPKaD6fxgzJ/QZz6Xg=":
        raise ValueError("Unexpected mkdmg module checksum")
    with zipfile.ZipFile(info["Zip"]) as archive:
        archive.extractall(work)
    source = work / module
    # Upstream sets the file-only thread flag on HFS+ folder records.
    # fsck.hfsplus rejects those volumes. Remove this fix when updating the pin.
    structures = source / "hfsplus/structures.go"
    code = structures.read_text()
    folder = "be.PutUint16(data[0:2], recFolder)\n\tbe.PutUint16(data[2:4], flagThreadExists)"
    if code.count(folder) != 1:
        raise ValueError("Unexpected mkdmg folder record format")
    structures.write_text(code.replace(folder, folder.replace("flagThreadExists", "0")))
    tool = work / "mkdmg"
    subprocess.run([go, "build", "-mod=readonly", "-o", tool, "./cmd/mkdmg"], cwd=source, check=True)
    return tool


def linux_dmg(app, output):
    """Local Linux packaging only. CI signs and packages on native macOS."""
    tools = dmg_tools(output.parent.parent)
    subprocess.run([tools["rcodesign"], "sign", "-C", "/dev/null", app], check=True)
    # rcodesign 0.29's verify expects CMS data even for ad-hoc signatures.
    contents = app / "Contents"
    signature = subprocess.check_output([
        tools["rcodesign"], "print-signature-info", "-C", "/dev/null", contents / "MacOS/note",
    ], text=True)
    if "CodeSignatureFlags(ADHOC)" not in signature:
        raise ValueError(f"Missing ad-hoc signature on {app}")
    for slot, path in (("Info (1)", "Info.plist"), ("Resources (3)", "_CodeSignature/CodeResources")):
        digest = hashlib.sha256((contents / path).read_bytes()).hexdigest()
        if f"{slot}: {digest}" not in signature:
            raise ValueError(f"Incorrect signature digest for {path}")
    with tempfile.TemporaryDirectory(dir=output.parent) as directory:
        work = Path(directory)
        tool = build_mkdmg(work, tools["go"])
        dmg = work / output.name
        config = work / "volume.json"
        config.write_text(json.dumps({
            "volume_name": app.stem,
            "output": str(dmg),
            "files": {item.name: str(item) for item in app.parent.iterdir()},
            "applications_symlink": True,
            "volume_icon": str(app / "Contents/Resources/note.icns"),
            "window": {"x": 140, "y": 120, "width": 800, "height": 480},
            "icon": {"size": 80, "text_size": 12, "grid_space": 120},
        }))
        subprocess.run([tool, "-config", config], check=True)
        image = work / "volume.hfs"
        subprocess.run([tools["dmg2img"], "-s", dmg, image], check=True)
        subprocess.run([tools["fsck"], "-fn", image], check=True)
        dmg.replace(output)


def macos_dmg(app, output):
    # Ad-hoc signing enables local execution, but is not Developer ID signing.
    subprocess.run(["codesign", "--force", "--sign", "-", str(app)], check=True)
    subprocess.run(["codesign", "--verify", "--strict", str(app)], check=True)
    stage = app.parent
    (stage / "Applications").symlink_to("/Applications")

    # hdiutil can underestimate the space needed for the temporary filesystem.
    # Size the uncompressed volume after signing, without following symlinks.
    mib = 1024 * 1024
    payload = sum(path.stat().st_size for path in stage.rglob("*")
                  if not path.is_symlink() and path.is_file())
    size_mib = max(128, math.ceil(payload / mib) + 64)
    free_mib = shutil.disk_usage(output.parent).free // mib
    print(f"DMG: staged {payload / mib:.2f} MiB, volume {size_mib} MiB, "
          f"host free {free_mib} MiB", flush=True)
    subprocess.run([
        "hdiutil", "create", "-volname", app.stem, "-srcfolder", str(stage),
        "-size", f"{size_mib}m", "-ov", "-format", "UDZO", str(output),
    ], check=True)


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
        output = dist / (name + ".dmg")
        if sys.platform == "linux":
            linux_dmg(app, output)
        else:
            macos_dmg(app, output)
        return (output,)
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


def package_targets(tag, target, *, build=False, root=ROOT):
    channel = release_channel(tag, root)
    targets = list(TARGETS) if target == "all" else [target]
    if target == "all" and (sys.platform != "linux" or os.uname().machine != "x86_64"):
        raise ValueError("Packaging all targets requires a Linux x86_64 host")
    if build:
        host = subprocess.check_output(
            ["rustc", "--print", "host-tuple"], cwd=root, text=True,
        ).strip()
        for triple in targets:
            script = "build_native.sh" if triple == host else "build_cross.sh"
            subprocess.run(
                ["bash", f"scripts/{script}", triple], cwd=root, check=True,
                env={**os.environ, "NOTE_RELEASE_CHANNEL": channel},
            )
    outputs = [path for triple in targets for path in package(tag, triple, root)]
    if target == "all":
        checksums = root / "dist/SHA256SUMS"
        lines = []
        for path in outputs:
            with path.open("rb") as stream:
                digest = hashlib.file_digest(stream, "sha256").hexdigest()
            lines.append(f"{digest}  {path.name}\n")
        checksums.write_text("".join(lines))
        outputs.append(checksums)
    return outputs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=(
        "check-branch", "check-version", "verify-release", "validate", "channel", "plan", "notes", "package",
    ))
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--branch", help="Version branch to cut from main (vMAJOR.MINOR.x)")
    source.add_argument("--tag")
    source.add_argument("--channel", choices=("preview", "stable"), help="Plan without a Git tag")
    parser.add_argument("--native", action="store_true", help="Use native builds with plan --channel")
    parser.add_argument("--remote")
    parser.add_argument("--target", choices=[*TARGETS, "all"], help="Rust target or all (Linux host)")
    parser.add_argument("--build", action="store_true", help="Compile before packaging using the CI scripts")
    args = parser.parse_args()
    if (args.branch is not None) != (args.command == "check-branch"):
        parser.error("--branch is required and only valid with check-branch")
    if args.channel and args.command != "plan":
        parser.error("--channel is only valid with plan")
    if args.native and not args.channel:
        parser.error("--native requires plan --channel; tagged builds use the tag mode")
    if args.build and args.command != "package":
        parser.error("--build is only valid with package")
    if args.command in ("check-branch", "check-version") and not args.remote:
        parser.error(f"{args.command} requires --remote")
    if args.command == "check-branch":
        print(check_branch(args.branch, args.remote))
    elif args.command == "check-version":
        print(check_version(args.tag, args.remote))
    elif args.command == "verify-release":
        verify_release(args.tag)
    elif args.command == "validate":
        print(validate_tag(args.tag))
    elif args.command == "channel":
        print(release_channel(args.tag))
    elif args.command == "plan":
        if args.channel:
            channel = args.channel
            tag = f"v{note_version(ROOT)}" + ("-pre" if channel == "preview" else "")
            matrices, assets = build_plan(tag, "native" if args.native else "cross")
        else:
            tag = args.tag
            channel, matrices, assets = release_plan(tag)
        print(f"tag={tag}")
        print(f"channel={channel}")
        for name, jobs in matrices.items():
            print(f"{name}={json.dumps(jobs)}")
        print(f"assets={' '.join(assets)}")
    elif args.command == "notes":
        print(release_notes(args.tag))
    else:
        if not args.target:
            parser.error("package requires --target")
        try:
            outputs = package_targets(args.tag, args.target, build=args.build)
        except (ValueError, FileNotFoundError, subprocess.CalledProcessError) as error:
            parser.error(str(error))
        print(*outputs, sep="\n")


if __name__ == "__main__":
    main()
