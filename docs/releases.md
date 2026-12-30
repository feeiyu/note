# Tag releases

The [release workflow](../.github/workflows/release.yml) follows Zed's
[release pipeline](https://github.com/zed-industries/zed/blob/main/.github/workflows/release.yml):
tag-triggered platform builds, separate packaging, artifact collection, then
release upload. Linux builds natively on Ubuntu 22.04. By default Windows and
both Macs [cross-compile on Linux](#cross-builds) and run native
verification before publication. Use `--native` to build on each target OS.

## Build packages without publishing

In **Actions → Release → Run workflow**, select a trusted branch and leave
`publish` unchecked. The defaults build Preview for Linux, Windows and both Macs.
Choose `stable` for the Stable channel or check `native` to compile on each target OS instead of
[cross-compiling](#cross-builds).

These runs use the version in `crates/note/Cargo.toml` (with `-pre` for Preview)
and the selected options, even if the selected ref is a tag. They run the same
build, packaging and platform checks without requiring release notes, creating
a tag or publishing a GitHub Release. Download the `release-<target>` artifacts
from the run summary within seven days.

## Cut a version branch

Develop features on `main`. Both Preview and Stable ship from the tip of the
same `vMAJOR.MINOR.x` branch. Cut it **before** the first Preview; do not wait
for Stable. The [release-branch skill](../.agents/skills/release-branch/SKILL.md)
pushes two refs atomically: the new branch at the original main commit and a
commit on main advancing Note to the next minor version with patch zero. It
creates no tag and publishes nothing. Only the Note entries in
`crates/note/Cargo.toml` and `Cargo.lock` change on main.

| Operation | Version branch | Main after the operation |
| --- | --- | --- |
| `/release-branch v0.4.x` (initial migration from `0.4.2`) | `v0.4.x` retains `0.4.2` | `0.5.0` |
| `/release-branch v0.5.x` when the next features are ready | `v0.5.x` starts at `0.5.0` | `0.6.0` |
| `/release v0.5.0-pre` | Preview from `v0.5.x` | `0.6.0` |
| `/release v0.4.3` | Stable fix from `v0.4.x` | `0.6.0` |
| `/release v0.5.1` | Stable from `v0.5.x` including its latest fixes | `0.6.0` |

Before cutting, run `python3 scripts/package_release.py check-branch --branch v0.5.x --remote origin`
with the intended series and verified remote. It requires up-to-date main,
matching major/minor and no existing branch, and prints the next main version.
For the initial migration, review everything since `v0.4.2` before cutting:
include the release tooling, not new features.

Base fixes on the affected branch and land with `/land --target v0.4.x`, for
example. Transfer individual fixes with `git cherry-pick -x` and test them on
the other affected branches, including main. Never merge a whole development
or release branch across series.

## Publish

Use the [release skill](../.agents/skills/release/SKILL.md) with an explicit
tag: `/release <tag> [--native]`. It selects the existing version branch,
**pushes the version commit and tag** and starts automatic publication.
It never chooses a version for you or creates a missing branch.

Both channels ship Linux, Windows, Apple Silicon and Intel Mac on GitHub-hosted
runners. `--native` changes only the build hosts. It does
not need the Microsoft cross-build authorization. The package names, channels
and publication steps are identical.

The tag must be `vMAJOR.MINOR.PATCH` or `vMAJOR.MINOR.PATCH-pre`, without
leading zeros. Compare patch numbers **within the series**, including tags
from failed builds. Preview is a GitHub prerelease, never Latest. Stable can
use the latest Preview's number or a higher patch. After the first Stable tag,
the series accepts only higher Stable patches. A newer series does not block
fixes on an older branch.

### Manual equivalent

1. Check the [cross prerequisites](#cross-builds) unless using `--native`.
   Start on the clean, up-to-date `vMAJOR.MINOR.x` branch matching the tag.
   Verify the remote, fetch tags
   and check that the requested tag is absent locally. Run
   `python3 scripts/package_release.py check-version --tag "$TAG" --remote origin`
   before editing, substituting the verified remote. This checks remote tags,
   including failed builds, and prints the plain Cargo version.
2. Set `[package].version` in `crates/note/Cargo.toml` and the `note` entry in
   `Cargo.lock` to that number, without `v` or `-pre`. Leave other crates alone.
   Prepare [release notes](#release-notes) for the exact tag, run the skill's
   checks, and commit the notes and any version changes.
3. Recheck the remote branch and version. Create an annotated tag and inspect
   the plan **before** pushing. For example, with `TAG` set to `v0.5.0-pre`,
   on `v0.5.x` with `origin` verified:

   ```sh
   git tag -a "$TAG" -m "Note $TAG" -m "Build-Mode: cross"
   python3 scripts/package_release.py plan --tag "$TAG"
   git push --atomic origin HEAD:refs/heads/v0.5.x "refs/tags/$TAG:refs/tags/$TAG"
   ```

`--native` writes `Build-Mode: native`. Missing modes and lightweight tags
default to `cross`; commit messages are ignored. Duplicate or invalid modes
fail validation. On publishing runs CI checks that the tag commit belongs to
the matching remote version branch and validates the series against other tags.
The plan divides targets between
[build_native.yaml](../.github/workflows/build_native.yaml) and
[build_cross.yaml](../.github/workflows/build_cross.yaml). Linux always uses
`build_native.yaml`. Windows and both Macs use `build_cross.yaml`
unless `--native` is set.

Both build workflows only compile and upload `binary-<target>` artifacts.
The `package` matrix in [release.yml](../.github/workflows/release.yml) runs
on each target OS regardless of where the binary was built. It runs channel
and updater tests, checks Linux libraries and creates DEB/RPM packages,
creates and tests the Windows ZIP, or signs the macOS app and creates and
verifies the DMG. Only `release-<target>` packages go to the publish job.

All selected builds must succeed before publishing. The workflow creates a
draft, uploads the packages and `SHA256SUMS`, then publishes the release.
Upload failure leaves a draft, not a publicly visible partial release.
Tags are immutable: to change a published package, release a new version.

Only the publish job has `contents: write`. The built-in `GITHUB_TOKEN` is
sufficient; no personal token or signing secrets are needed. Repository/organization
policy must allow Actions and release creation.

Use **Re-run failed jobs** after a failure, or manually run the workflow on
the existing tag with `publish` checked. Like a tag push, this takes the channel
and build mode from the tag, ignoring the other manual inputs. Publishing
from a branch is rejected before compilation. Retry before a newer tag supersedes
the failed one in the same series. Existing drafts can be resumed;
published releases are deliberately not overwritten.

## Cross builds

By default all application compilation runs on GitHub-hosted Ubuntu. Linux
stays on `ubuntu-22.04` for glibc 2.35 compatibility. Windows and both Macs
use `ubuntu-24.04` and the same Cargo toolchain as local
builds. A failed build or verification blocks publication; CI never silently
switches modes.

| Target | Linux build host and tools | Native verification |
| --- | --- | --- |
| Windows x64 MSVC | `ubuntu-24.04`, Cargo + cargo-xwin | `windows-2022`: extract ZIP, check channel, run `--version` and channel/updater tests |
| Apple Silicon | `ubuntu-24.04`, Cargo + OSXCross Open SDK + rust-lld | `macos-15`: verify architecture and deployment target, sign, create and verify DMG, run `--version` |
| Intel Mac | `ubuntu-24.04`, same as Apple Silicon | `macos-15-intel`: same checks as Apple Silicon |

Before tagging, verify the GitHub Actions repository variable
`NOTE_XWIN_AUTHORIZED=true`. Set it only after an authorized operator has
reviewed and accepted [Microsoft's SDK/CRT terms](https://go.microsoft.com/fwlink/?LinkId=2086102)
for CI. Both Mac targets use the pinned open SDK with `SDKROOT` unset. They
need neither a preinstalled Apple SDK nor `NOTE_MACOS_SDK_AUTHORIZED`.

[build_cross.sh](../scripts/build_cross.sh) prepares missing Rust targets and
SDKs. CI caches Cargo dependencies separately for each target, excluding
`target/release-tools/`. The script checks the executable architecture and
embedded D3D11 or Metal shader bytes.
[gpui_shaders.sh](../scripts/gpui_shaders.sh) pins and checks the official
[GPUI shader](https://github.com/zed-industries/gpui/releases) input digests
and archive hashes.
Recheck both pins on GPUI upgrades.

To test compilation without publishing, run [Cross build](../.github/workflows/build_cross.yaml)
on a trusted ref and select a target and channel. This produces only the
binary; native verification, signing, packaging and publication require the
release workflow.

### Optional Windows SDK cache

By default each Windows cross build prepares its own Microsoft SDK and CRT.
Enable shared caching **only after** confirming the terms allow storage in
GitHub Actions caches. Workflows for pull requests from forks can read caches
from the base branch. To opt in, set the Actions repository variable
`NOTE_XWIN_CACHE_AUTHORIZED=true` in addition to `NOTE_XWIN_AUTHORIZED=true`.
Turning off the variable stops future use but does not delete existing caches.

Run **Cross build** on the default branch for `x86_64-pc-windows-msvc` to
seed the cache immediately. New release tags can reuse the default branch's
cache, not another tag's. A scheduled job also refreshes it at least every five
days, running `bash scripts/build_cross.sh --cache-xwin` only on a miss and
never compiling Note. Only `target/release-tools/xwin` is shared separately.
The key tracks [the cargo-xwin, architecture, SDK and CRT pins](../scripts/xwin.sh),
not `Cargo.lock`. Check **Cache Windows SDK and MSVC CRT** in the run log
or **Actions → Caches** for entries starting with `xwin-`.

## Local builds and packages

On **Linux x86_64**, use the checked-out Note version with or without `-pre`.
No Git tag, GitHub credentials or publication is involved. Install Python
3.11+, `curl`, `tar`, `xz-utils`, `dpkg-dev` and `rpm`. Compiling also needs
the project's Rust toolchain and [Linux build dependencies](getting-started.md).
On Ubuntu/Debian, make sure the APT package indexes are current.

For Windows builds (including `all --build`), set `NOTE_XWIN_AUTHORIZED=true`
in the local environment **only after** accepting the
[Microsoft SDK/CRT terms](https://go.microsoft.com/fwlink/?LinkId=2086102).
Packaging existing binaries does not need this permission.

```sh
# Compile all four targets, then create DEB, RPM, ZIP, two DMGs and SHA256SUMS.
python3 scripts/package_release.py package --tag v0.4.0-pre --target all --build
(cd dist && sha256sum -c SHA256SUMS)

# Package existing binaries only, for example after downloading CI artifacts.
python3 scripts/package_release.py package --tag v0.4.0-pre --target all

# Build and package just the host's Linux binary.
python3 scripts/package_release.py package --tag v0.4.0-pre --target x86_64-unknown-linux-gnu --build
```

`--build` sets `NOTE_RELEASE_CHANNEL` from the tag and calls the same
[native](../scripts/build_native.sh) and [cross](../scripts/build_cross.sh)
scripts as CI. Without it, supply the matching version **and channel** in
`target/<target>/release/note` (`note.exe` on Windows). Packaging cannot
convert an existing binary to a different channel. The `all` target always
includes both Macs and ignores release tag build options.

The local scripts reuse installed tools, then prepare missing dependencies
under `target/release-tools/`. They do not run `sudo`, install system packages
or change rustup's installed targets. GitHub archives and Go are pinned by
SHA-256. Keep this cache local; it may include the Microsoft SDK and CRT.

| Task | Automatic setup on Linux x86_64 |
| --- | --- |
| Cargo cross builds | Missing Rust standard libraries from rustup's pinned manifest; Clang and LLVM tools from APT when absent |
| Windows | `cargo-xwin` 0.25.0, `clang-cl`, LLVM resource tools and `lld-link`; xwin provisions the authorized SDK/CRT |
| macOS (both architectures) | With `SDKROOT` unset, download the full [OSXCross Open SDK 15.5](https://github.com/tpoechtrager/osxcross-open-sdk/releases/tag/c5f472a) and use Rust's `rust-lld`. No Apple SDK download or authorization flag is needed for this open SDK. |
| Local DMGs | [rcodesign 0.29.0](https://github.com/indygreg/apple-platform-rs/releases/tag/apple-codesign/0.29.0), Go if missing or older than 1.24, `dmg2img` and `fsck.hfsplus` (`hfsprogs`) |

If supplying your own `SDKROOT`, confirm authorization and set
`NOTE_MACOS_SDK_AUTHORIZED=true`. The script only adjusts the two known open
SDK link stubs by checksum in a private copy, never the supplied SDK.
On hosts without APT, provide Clang, LLVM, LLD, `dmg2img` and `fsck.hfsplus`
on `PATH`. The DMG writer needs Go module access on first use. Local signing
and filesystem checks do not replace the native macOS verification in CI.

## Release notes

Before tagging, write `docs/releases/<tag>.md` (including `-pre` for Preview).
See [v0.3.3-pre](releases/v0.3.3-pre.md) for an example. `/release` prepares
this file as part of the version commit. For a manual release, review the commits
and diff since the highest **earlier published version in the same channel**. A Stable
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

Check the changelog before tagging, substituting the intended tag:

```sh
python3 scripts/package_release.py notes --tag v0.3.3-pre
```

The command previews the exact GitHub Release body even before tagging.
It adds [first-launch instructions](#first-launch-on-macos)
in both languages, using `Note.app` for Stable or `Note Preview.app` for Preview.
Do not duplicate these instructions in the changelog.

For publishing runs, the workflow checks before building that the entries in each section link to
the same commits in both languages, that short labels match, and that each
commit belongs to the tagged history. It uses the validated
Markdown as the GitHub Release body, including when resuming a draft.

## Side-by-side channels

The workflow passes `stable` or `preview` as `NOTE_RELEASE_CHANNEL` when compiling,
using the validated tag for publishing runs or `channel` for test builds.
The application identity is fixed at build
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

Extract Windows ZIPs into separate directories. On macOS, follow the
[first-launch instructions](#first-launch-on-macos). On Linux, install the `.deb` or `.rpm` for your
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

Installed Stable and Preview builds check for updates on startup and hourly
thereafter by default. Disable **Settings → Appearance → Automatic updates**
(`"auto_update": false`) to turn off background checks and downloads. The switch
applies immediately and does not disable manual checks. Dev never checks or
downloads. See **Help → About** to identify a running build.
Choose **Help → Check for Updates** in the title bar, or search for **Check for
Updates** in the command palette (`Ctrl+Shift+P`, `Cmd+Shift+P` on macOS), to
check immediately. A manual check reports when no newer build is available,
when checking fails, or when the installation does not support updates.

**Settings → Appearance → Update source** applies to the next check and its
download. Both sources work without signing in and use the same
[update proxy](settings.md).

- **Automatic** (`"update_source": "auto"`, also the default for older settings)
  checks the public `feeiyu/note` release lists on [GitHub](https://github.com/feeiyu/note/releases)
  and [GitCode](https://gitcode.com/feeiyu/note/releases) in parallel. If one site
  fails or times out, Note uses the other. If both fail, the check fails.
- **GitHub** (`"github"`) or **GitCode** (`"gitcode"`) uses only that site, even
  if it is unavailable or missing a release.

Note selects the highest newer version matching the installed channel, target
and package format, not the first response. It skips drafts and requires the
tag and prerelease flag to agree. If both sites offer the same version, Note
uses the faster response and can restart a failed network download from the
other site **only** when the filename, byte count and SHA-256 digest match.
If the metadata conflicts, Automatic uses GitHub only. Note never retries with
an older version or combines partial downloads.

Note verifies the downloaded byte count and SHA-256 against the selected
release's metadata before enabling **Restart to Update**. Missing or invalid
verification data stops the update. While the package is downloading, the
title bar shows a progress ring. Hover over the ring or **Restart to Update**
to see the version, download status and the selected release's Markdown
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
| macOS Apple Silicon | `aarch64-apple-darwin` | `.dmg`; drag `Note.app` or `Note Preview.app` to Applications |
| macOS Intel | `x86_64-apple-darwin` | `.dmg`; drag `Note.app` or `Note Preview.app` to Applications |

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

Windows packages are unsigned. If SmartScreen warns you, verify the download
and approve only the specific app if you trust it.

### First launch on macOS

Download the DMG for your Mac from [GitHub Releases](https://github.com/feeiyu/note/releases)
and drag the app to `/Applications`. Note has an ad-hoc signature, not an
Apple Developer ID signature or notarization. If macOS blocks the first launch:

1. Run `shasum -a 256` followed by the path to the downloaded DMG. Compare the
   result with the entry for that filename in the same release’s `SHA256SUMS`.
   Stop if the digest differs or you do not trust the source.
2. Try **System Settings → Privacy & Security → Open Anyway** for Note.
   If that option is unavailable, run **only the command for the installed
   channel** in Terminal, then open the app again. This removes the quarantine
   flag from that app and its contents. Do not disable Gatekeeper globally.

| Channel | Command |
| --- | --- |
| Stable | `sudo xattr -r -d com.apple.quarantine "/Applications/Note.app"` |
| Preview | `sudo xattr -r -d com.apple.quarantine "/Applications/Note Preview.app"` |

## Verification boundaries

CI uses `bash scripts/build_native.sh <target>` for native builds and
`bash scripts/build_cross.sh <target>` for cross builds. It checks
Linux's linked libraries. It does not launch the GUI or certify platform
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
Apple signing/DMG commands are mocked in these unit tests. Release CI always
uses macOS runners for `codesign`, `hdiutil` and native startup checks.
