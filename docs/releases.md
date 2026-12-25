# Tag releases

The [release workflow](../.github/workflows/release.yml) follows Zed's
[release pipeline](https://github.com/zed-industries/zed/blob/main/.github/workflows/release.yml):
tag-triggered platform builds, separate packaging, artifact collection, then
release upload. It uses GitHub-hosted runners rather than Zed's private runners
and signing infrastructure. Native dependency requirements were checked against
the Zed revision pinned in `Cargo.toml`.

## Publish

Use the [release skill](../.agents/skills/release/SKILL.md) with an explicit
tag: `/release <tag> [--mac]`. This **pushes the version commit and tag** and
starts automatic publication. It never chooses a version for you.

| Example | Channel | Platforms |
| --- | --- | --- |
| `/release v0.3.6-pre` | Preview (prerelease, never Latest) | Linux, Windows |
| `/release v0.3.6-pre --mac` | Preview | Linux, Windows, both macOS architectures |
| `/release v0.3.6` | Stable | Linux, Windows |
| `/release v0.3.6 --mac` | Stable | Linux, Windows, both macOS architectures |

The tag must be `vMAJOR.MINOR.PATCH` or `vMAJOR.MINOR.PATCH-pre`, without
leading zeros. Compare versions numerically across both channels, with Preview
before Stable for the same number. The skill rejects existing tags and
downgrades, including publishing a Preview after the same Stable. It allows
major/minor jumps and a Stable release of the latest Preview's number.

### Manual equivalent

1. Start on a clean, up-to-date target branch. Verify the remote, fetch tags
   and check that the requested tag is absent locally. Run
   `python3 scripts/package_release.py check-version --tag "$TAG" --remote origin`
   before editing, substituting the verified remote. This checks remote tags,
   including failed builds, and prints the plain Cargo version.
2. Set `[package].version` in `crates/note/Cargo.toml` and the `note` entry in
   `Cargo.lock` to that number, without `v` or `-pre`. Leave other crates alone.
   Prepare [release notes](#release-notes) for the exact tag, run the skill's
   checks, and commit the notes and any version changes.
3. Recheck the remote branch and version. Create an annotated tag with a
   `Build-macOS` trailer and inspect the plan **before** pushing. For example,
   with `TAG` set to the requested tag, on `main` with `origin` verified:

   ```sh
   git tag -a "$TAG" -m "Note $TAG" -m "Build-macOS: false"
   python3 scripts/package_release.py plan --tag "$TAG"
   git push --atomic origin HEAD:refs/heads/main "refs/tags/$TAG:refs/tags/$TAG"
   ```

`--mac` writes `Build-macOS: true` instead. Missing trailers and lightweight
tags default to Linux and Windows only; commit messages are ignored. Duplicate
or invalid `Build-macOS` options fail validation. The same plan selects runners
and expected packages. No macOS runner starts unless requested.

All selected builds must succeed before publishing. The workflow creates a
draft, uploads the packages and `SHA256SUMS`, then publishes the release.
Upload failure leaves a draft, not a publicly visible partial release.
Tags are immutable: to change platforms after publication, release a new version.

Only the publish job has `contents: write`. The built-in `GITHUB_TOKEN` is
sufficient; no personal token or signing secrets are needed. Repository/organization
policy must allow Actions and release creation.

The Apple Silicon build uses `macos-15`; Intel uses `macos-15-intel`.
The `v0.0.3-pre` release was blocked by GitHub's scheduled `macos-14` runner
brownout before the Apple Silicon job started, not by a compilation failure.
That image retires on November 2, 2026; see the
[runner retirement notice](https://github.com/actions/runner-images/issues/13518).
Runner-image migration does not change the configured macOS deployment target.

Use **Re-run failed jobs** after a failure, or run the workflow manually against
the existing tag. Manual runs against branches are rejected. Existing drafts
can be resumed; published releases are deliberately not overwritten.

## Release notes

Before tagging, write `docs/releases/<tag>.md` (including `-pre` for Preview).
See [v0.3.3-pre](releases/v0.3.3-pre.md) for an example. `/release` prepares
this file as part of the version commit. For a manual release, review the commits
and diff since the last **published release in the same channel**. A Stable
release should cover changes since the previous Stable, not just the last Preview.

Use a single bilingual Markdown file. GitHub displays the same body to everyone:
start with `<details>` and `<summary>简体中文</summary>` on separate lines,
leave a blank line, then write the Chinese notes. Leave blank lines before and
after `</details>` and write the English notes below it. This keeps English
visible by default and lets readers expand Chinese at the top of the release.
Keep the wrapper as shown in the example; Note uses it to select the translation.

Use these headings in order, with one `- ` bullet per line:

| English | Simplified Chinese | What to describe |
| --- | --- | --- |
| `## New Features` | `## 新增功能` | What people can now do and where to find it |
| `## Bug Fixes` | `## 问题修复` | When the problem occurred and what now works |
| `## Improvements` | `## 优化` | Which operation improved and how |

Write concise descriptions, not commit titles. Use `- None.` / `- 无。` for a
category with no changes. Keep the same item order and commit links in both
languages. End each change with the relevant commit link(s)
from `git log --format='%H %s' <previous-tag>..HEAD`, separated by spaces.
Use the first seven hex digits as the label and the full SHA in the URL:

```markdown
- Navigate across tabs with `Ctrl+O` and `Ctrl+I` in Vim. [c437991](https://github.com/feeiyu/note/commit/c4379919528f27e4335e8c6fcf710d8d774dff80)
```

Check the exact text before tagging, substituting the intended tag:

```sh
python3 scripts/package_release.py notes --tag v0.3.3-pre
```

Before building, the workflow checks that the entries in each section link to
the same commits in both languages, that short labels match, and that each
commit belongs to the tagged history. It uses the validated
Markdown as the GitHub Release body, including when resuming a draft.

## Side-by-side channels

The workflow validates the tag, derives `stable` or `preview`, and passes it as
`NOTE_RELEASE_CHANNEL` when compiling. The application identity is fixed at build
time; setting an environment variable when launching cannot change the channel.
There is no separately maintained channel file in the source tree.

| Identity | Stable | Preview |
| --- | --- | --- |
| Display name | Note | Note Preview |
| Application ID | `com.github.feeiyu.note` | `com.github.feeiyu.note.preview` |
| macOS bundle | `Note.app` | `Note Preview.app` |
| Windows executable | `note.exe` | `note-preview.exe` |
| Linux executable | `note` | `note-preview` |
| Linux system package | `/usr/bin/note` | `/usr/bin/note-preview` |
| Settings below the existing config root | `note/settings.json` | `note-preview/settings.json` |

The config root is `%APPDATA%` on Windows and `$XDG_CONFIG_HOME` (falling back to
`~/.config`) on Linux/macOS. The Linux data root defaults to `~/.local/share`.
Stable retains its existing paths. Preview starts with separate settings; neither
channel migrates or overwrites the other's settings. Opened Markdown files are
ordinary shared user files, not copies isolated by channel.

Extract Windows ZIPs into separate directories. On macOS, drag each differently
named app into Applications. On Linux, install the `.deb` or `.rpm` for your
distribution. The `note` and `note-preview` packages install separate executables,
desktop entries and icons. A launcher from an older per-user installation takes
precedence over the system one; remove the old per-user desktop entry if needed.

For local source builds, derive the channel from the intended tag just as CI does:

```sh
TAG=v0.0.1-pre
export NOTE_RELEASE_CHANNEL="$(python3 scripts/package_release.py channel --tag "$TAG")"
cargo build --locked --release -p note
python3 scripts/install_linux.py --binary target/release/note --channel "$NOTE_RELEASE_CHANNEL"
```

Source installation requires a binary built for the specified channel; it does not
rebuild or convert binaries. Builds without `NOTE_RELEASE_CHANNEL` use **Dev**
(`Note Dev`, `com.github.feeiyu.note.dev`, `note-dev` settings and session
directories), as does `NOTE_RELEASE_CHANNEL=dev`. The source installer also
defaults to Dev. Invalid channel values fail compilation. Both published channels use Cargo's
`--release` profile in release CI.

Release builds strip symbols and use `opt-level = "s"` for Merman and its
layout engines. For local profiling with symbol names, build with
`CARGO_PROFILE_RELEASE_STRIP=none cargo build --locked --release -p note`.

Stable and Preview are built separately, even when their crate version matches.
Do not promote a Preview package by changing only its GitHub prerelease flag:
its application identity is different. Both channels retain the existing automatic
publication after all builds succeed.

## In-app updates

Installed Stable and Preview builds check `feeiyu/note` GitHub Releases on
startup and hourly thereafter by default. Disable **Settings → Appearance →
Automatic updates** (`"auto_update": false`) to turn off background checks and
downloads. The switch applies immediately and does not disable manual checks.
Each selects the highest newer numeric version
with both the matching tag and GitHub prerelease flag, skipping drafts. Dev
never checks or downloads. See **Help → About** to identify a running build.
Choose **Help → Check for Updates** in the title bar, or search for **Check for
Updates** in the command palette (`Ctrl+Shift+P`, `Cmd+Shift+P` on macOS), to
check immediately. A manual check reports when no newer build is available,
when checking fails, or when the installation does not support updates.

Note downloads only the package for the installed format and Rust target. It
checks the byte count and SHA-256 digest from GitHub's release asset metadata
before enabling **Restart to Update**. While the package is downloading, the
title bar shows a progress ring. Hover over the ring or **Restart to Update**
to see the version, download status and the selected GitHub Release's Markdown
notes. Note chooses English or Simplified Chinese using the current interface
language, including **System**. Switching languages does not trigger another
download. Older single-language releases display their original text.
Move into the tooltip to scroll longer notes or click a short commit ID
to open its GitHub page in the browser. Only commit URLs for `feeiyu/note`
are interactive. If the release has no description, only the status appears.
The ready control has two separate targets: **Restart to Update** installs the
verified package, while **×** hides the reminder without deleting the download.
**Check for Updates** brings it back. Neither state opens a dialog or takes
editor focus. Network or checksum
errors leave the running version untouched and are retried on the next check.

Linux system packages use `pkexec` with `apt-get` or `dnf`, so the desktop
may ask for administrator authorization. Per-user Linux installations made by
`install_linux.py` use `dpkg-deb` to extract the executable without elevation.
Windows updates replace the executable in the extracted ZIP directory; macOS
updates replace the installed `.app` when a DMG exists for the running target.
macOS clients skip releases without a matching DMG and can upgrade directly to
the next matching version. Cargo build directories on Linux and unbundled macOS
binaries are not installation destinations.

Restart waits for the workspace recovery checkpoint. If unposted comments or
another unfinished action prevent a safe restart, the current window stays open.
The first upgrade from a build that predates the updater must be installed manually.

## Downloads

Every filename includes the tag and Rust target triple.

| Platform | Target | Package / use |
| --- | --- | --- |
| Linux x86_64 | `x86_64-unknown-linux-gnu` | `.deb` or `.rpm`; install with `sudo apt install ./<filename>.deb` or `sudo dnf install ./<filename>.rpm` |
| Windows x86_64 | `x86_64-pc-windows-msvc` | `.zip`; run `note.exe` or `note-preview.exe` |
| macOS Apple Silicon (`--mac`) | `aarch64-apple-darwin` | `.dmg`; drag `Note.app` or `Note Preview.app` to Applications |
| macOS Intel (`--mac`) | `x86_64-apple-darwin` | `.dmg`; drag `Note.app` or `Note Preview.app` to Applications |

Linux builds use Ubuntu 22.04 (glibc 2.35); they are not static binaries or
AppImages. Install system fonts, fontconfig/FreeType, XKB/X11/Wayland libraries,
Vulkan drivers and a suitable xdg-desktop-portal backend. On Ubuntu 22.04:

```sh
sudo apt-get install libfontconfig1 libfreetype6 libxkbcommon0 libxkbcommon-x11-0 \
  libxcb1 libwayland-client0 libwayland-cursor0 libegl1 libvulkan1 \
  mesa-vulkan-drivers xdg-desktop-portal
```

The appropriate portal backend and GPU driver depend on your desktop/hardware.
Third-party notices are in `/usr/share/doc/<package>/copyright` on Linux and in
the Windows ZIP comment (view with `unzip -z <filename>.zip`).
Windows may need the Microsoft Visual C++ 2015–2022 x64 Redistributable.
macOS bundles target macOS 11 or later. All platforms need a supported GPU.
Fonts, icons and Metal shader data used from the repository/GPUI are embedded
at build time; the source checkout is not required to run the packages.

Windows packages are unsigned. macOS bundles have only an ad-hoc signature,
**not** a Developer ID signature or Apple notarization. SmartScreen/Gatekeeper
may block or warn about them; verify the download and use the OS's per-app
approval mechanism only if you trust it. Do not disable security globally.
Production signing/notarization and installers are follow-up work.

## Verification boundaries

CI builds with `cargo build --locked --release -p note --target <target>` and
checks Linux's linked libraries. It does not launch the GUI or certify platform
compatibility. Smoke-test each downloaded package in a graphical desktop before
announcing it as production-ready.

Local packaging tests (Python 3.11+; on Ubuntu x86_64 install `dpkg-dev`, `rpm`,
`rpm2cpio` and `cpio`):

```sh
python3 -m unittest discover -s scripts -p 'test_package_release.py'
python3 -m unittest discover -s scripts -p 'test_install_linux.py'
python3 scripts/package_release.py validate --tag v0.0.1
python3 scripts/package_release.py channel --tag v0.0.1-pre
NOTE_RELEASE_CHANNEL=stable cargo test --locked -p release_channel
NOTE_RELEASE_CHANNEL=preview cargo test --locked -p release_channel
```

The tests inspect both channels' ZIP contents, tag validation and macOS bundle
metadata. On Linux they also build DEB and RPM packages with a test executable,
query their metadata and extract them to check the channel-specific payloads.
Apple signing/DMG commands are mocked in these unit tests;
actual signing and image creation execute only on macOS runners.
