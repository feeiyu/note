#!/usr/bin/env bash
# Build a release executable on a Linux x86_64 host.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -sm) == "Linux x86_64" ]]
target=${1:?Usage: NOTE_RELEASE_CHANNEL=stable bash scripts/build_cross.sh <target>}
case ${NOTE_RELEASE_CHANNEL:-} in
    stable|preview) ;;
    *) echo 'Set NOTE_RELEASE_CHANNEL to stable or preview' >&2; exit 1 ;;
esac
unset DOCS_RS

cache="$PWD/target/release-tools"

# Publish only complete, verified downloads. Recheck the cache on reuse.
download() {
    local url=$1 sha=$2 dest=$3
    if [[ ! -f $dest ]] || ! echo "$sha  $dest" | sha256sum --check --status; then
        curl -fsSL --proto '=https' --retry 3 --retry-all-errors "$url" -o "$work/download"
        echo "$sha  $work/download" | sha256sum --check
        mv "$work/download" "$dest"
    fi
}

# Use rustup's installed target if present. Otherwise extract the standard
# library pinned by the active Rust toolchain into this checkout only.
prepare_rust_target() {
    local libdir sysroot url sha suffix flags
    libdir=$(rustc --print target-libdir --target "$target")
    if compgen -G "$libdir/libstd-*.rlib" >/dev/null; then return; fi
    suffix=${target//-/_}
    flags="CARGO_TARGET_${suffix^^}_RUSTFLAGS"
    if [[ ${!flags:-} == *--sysroot* ]]; then return; fi
    sysroot=$(rustc --print sysroot)
    read -r url sha < <(python3 - "$sysroot" "$target" <<'PY'
from pathlib import Path
import sys
import tomllib

manifest = Path(sys.argv[1]) / "lib/rustlib/multirust-channel-manifest.toml"
if not manifest.is_file():
    sys.exit(f"Install the missing target with rustup target add {sys.argv[2]}")
component = tomllib.loads(manifest.read_text())["pkg"]["rust-std"]["target"][sys.argv[2]]
print(component["xz_url"], component["xz_hash"])
PY
    )
    download "$url" "$sha" "$cache/${url##*/}"
    local std="$cache/rust-std-$sha"
    if [[ ! -d $std ]]; then
        mkdir "$work/std"
        tar -xJf "$cache/${url##*/}" --strip-components=2 -C "$work/std" \
            --wildcards "*/rust-std-$target/lib"
        mv -T "$work/std" "$std" || test -d "$std"
    fi
    export "$flags=${!flags:+${!flags} }--sysroot=$std"
}

# Resolve missing tools and their runtime libraries from the host's signed
# APT indexes. Only download archives; never run package installation scripts.
download_llvm() {
    local dest=$1 deb
    shift
    if ! command -v apt-get >/dev/null || ! command -v dpkg-deb >/dev/null; then
        echo "Install $* before cross-compiling on this host." >&2
        exit 1
    fi
    mkdir -p "$work/debs/partial"
    apt-get -o "Dir::Cache::archives=$work/debs" -o Debug::NoLocking=1 \
        --no-install-recommends --download-only -y install "$@"
    for deb in "$work"/debs/*.deb; do
        [[ -f $deb ]] || continue
        dpkg-deb -x "$deb" "$dest"
    done
}

# Ubuntu ships the LLVM tools in versioned directories, often without
# unversioned commands. Match the Clang used by the Linux build.
prepare_llvm() {
    local major name root="$cache/llvm"
    local missing=()
    local required=(llvm-ar llvm-readobj)
    if [[ $target == *-windows-msvc ]]; then
        required+=(llvm-rc llvm-lib)
    fi
    export PATH="$PATH:$root/usr/bin"
    if ! command -v clang >/dev/null; then
        download_llvm "$root" clang llvm lld
    fi
    if [[ -d $root/usr/lib/x86_64-linux-gnu ]]; then
        export LD_LIBRARY_PATH="$root/usr/lib/x86_64-linux-gnu${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    fi
    major=$(clang -dumpversion)
    major=${major%%.*}
    [[ $major =~ ^[0-9]+$ ]]
    export PATH="$PATH:/usr/lib/llvm-$major/bin:$root/usr/lib/llvm-$major/bin"
    for name in "${required[@]}"; do
        if ! command -v "$name" >/dev/null; then missing+=("llvm-$major"); break; fi
    done
    if [[ $target == *-windows-msvc ]]; then
        required+=(lld-link)
        if ! command -v lld-link >/dev/null; then missing+=("lld-$major"); fi
    else
        required+=(clang++)
    fi
    if (( ${#missing[@]} )); then download_llvm "$root" "${missing[@]}"; fi
    if [[ $target == *-windows-msvc ]] && ! command -v clang-cl >/dev/null; then
        ln -s "$(command -v clang)" "$work/clang-cl"
        export PATH="$work:$PATH"
    fi
    for name in "${required[@]}"; do
        command -v "$name" >/dev/null || { echo "Missing LLVM tool: $name" >&2; exit 1; }
    done
}

# OSXCross Open SDK 15.5 (c5f472a) omits two Foundation notifications
# used by GPUI and bootstrap_register2 used by ipc-channel. Correct only
# these exact link stubs, never the supplied SDK or an Apple SDK.
prepare_open_sdk() {
    local stub system=usr/lib/libSystem.B.tbd
    local foundation=System/Library/Frameworks/Foundation.framework/Versions/C/Foundation.tbd
    [[ -f "$SDKROOT/OpenSDK.json" ]] || return 0
    if ! (cd "$SDKROOT" && sha256sum --check --status <<EOF
4032895fd89dc880582139eaefb98cb8695239b18ba7323590cc92fa291f13c5  $system
5c953901813a26ab67a3547dfbc85fa6d0064b5e0c77dd4564cb4062c24844e4  $foundation
EOF
    ); then
        return 0
    fi
    echo "Preparing private OSXCross Open SDK 15.5 link stubs for $target"
    if [[ $SDKROOT != "$work/MacOSX15.5.sdk" ]]; then
        cp -a "$SDKROOT/." "$work/MacOSX15.5.sdk"
        export SDKROOT="$work/MacOSX15.5.sdk"
    fi
    for stub in "$system" "$foundation"; do
        [[ $(realpath "$SDKROOT/$stub") == "$(realpath "$SDKROOT")/$stub" ]] || return 1
    done
    sed -i '0,/symbols: *\[/s//& _bootstrap_register2,/' "$SDKROOT/$system"
    sed -i '0,/symbols: *\[/s//& _NSProcessInfoPowerStateDidChangeNotification, _NSProcessInfoThermalStateDidChangeNotification,/' "$SDKROOT/$foundation"
}

case "$target" in
    x86_64-pc-windows-msvc)
        if [[ ${NOTE_XWIN_AUTHORIZED:-} != true ]]; then
            echo 'Microsoft SDK/CRT use has not been authorized (NOTE_XWIN_AUTHORIZED).' >&2
            exit 1
        fi
        ;;
    aarch64-apple-darwin|x86_64-apple-darwin)
        # Only the explicitly pinned open SDK needs no proprietary SDK consent.
        if [[ -n ${SDKROOT:-} && ${NOTE_MACOS_SDK_AUTHORIZED:-} != true ]]; then
            echo 'macOS SDK use has not been authorized (NOTE_MACOS_SDK_AUTHORIZED).' >&2
            exit 1
        fi
        ;;
    *) echo "Unsupported cross target: $target" >&2; exit 1 ;;
esac

mkdir -p "$cache"
work=$(mktemp -d "$cache/.prepare-XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
prepare_llvm
prepare_rust_target

cargo_cmd=(cargo)
case "$target" in
    x86_64-pc-windows-msvc)
        if ! command -v cargo-xwin >/dev/null; then
            archive=cargo-xwin-v0.25.0.x86_64-unknown-linux-musl.tar.gz
            download "https://github.com/rust-cross/cargo-xwin/releases/download/v0.25.0/$archive" \
                0f09f9df77889309550cf868f38172b3adc103f6509078c1130c145fc3016a85 "$cache/$archive"
            tar -C "$work" -xzf "$cache/$archive" cargo-xwin
            export PATH="$work:$PATH"
        fi
        # Use the real LLD driver, not rustup's gcc-ld wrapper (which already
        # passes -flavor link). cargo-xwin supplies the target linker flags.
        export XWIN_ARCH=x86_64 XWIN_SDK_VERSION=10.0.26100 XWIN_CRT_VERSION=14.44.17.14
        export XWIN_CACHE_DIR="${XWIN_CACHE_DIR:-$cache/xwin}"
        cargo_cmd=(cargo xwin)
        ;;
    *-apple-darwin)
        if [[ -z ${SDKROOT:-} ]]; then
            archive=MacOSX15.5-open-sdk-c5f472a.tar.xz
            download "https://github.com/tpoechtrager/osxcross-open-sdk/releases/download/c5f472a/$archive" \
                e99d69b2f94c5cd5be9f51bd2aa52ac32c8e2ff452d3e39f8e1d61b2a1fe7f44 "$cache/$archive"
            tar -C "$work" -xJf "$cache/$archive"
            export SDKROOT="$work/MacOSX15.5.sdk"
        fi
        test -s "$SDKROOT/usr/lib/libSystem.tbd"
        prepare_open_sdk
        suffix=${target//-/_}
        export "CC_$suffix=clang" "CXX_$suffix=clang++" "AR_$suffix=llvm-ar"
        export "CFLAGS_$suffix=-isysroot $SDKROOT" "CXXFLAGS_$suffix=-isysroot $SDKROOT"
        linker="$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld"
        test -x "$linker"
        export "CARGO_TARGET_${suffix^^}_LINKER=$linker"
        ;;
esac

shaders=$(TMPDIR="$work" bash scripts/gpui_shaders.sh "$target")
GPUI_SHADERS_DIR="$shaders" "${cargo_cmd[@]}" build --locked --release -p note --bin note \
    --target "$target" --target-dir target

binary=target/$target/release/note
if [[ $target == x86_64-pc-windows-msvc ]]; then binary+=.exe; fi
headers=$(llvm-readobj --file-headers "$binary")
if [[ $target == x86_64-pc-windows-msvc ]]; then
    grep 'Machine: IMAGE_FILE_MACHINE_AMD64' <<< "$headers"
    grep 'IMAGE_FILE_EXECUTABLE_IMAGE' <<< "$headers"
    grep 'Subsystem: IMAGE_SUBSYSTEM_WINDOWS_GUI' <<< "$headers"
else
    grep -Fx "Arch: ${target%%-*}" <<< "$headers"
    grep 'FileType: Executable' <<< "$headers"
fi

# A correct machine header is not enough: reject missing or placeholder shaders.
python3 - "$binary" "$shaders" <<'PY'
import mmap
from pathlib import Path
import sys

with open(sys.argv[1], "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as image:
    for shader in Path(sys.argv[2]).iterdir():
        if shader.suffix in (".cso", ".metallib") and image.find(shader.read_bytes()) < 0:
            sys.exit(f"{shader.name} not embedded in {sys.argv[1]}")
PY
