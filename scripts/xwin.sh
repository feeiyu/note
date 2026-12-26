# Sourced by build_cross.sh after authorization. CI hashes this file to key
# the Microsoft SDK/CRT cache independently of Rust and Cargo dependencies.
# The runner must use the version in the cache key, even if its image changes.
if [[ ${GITHUB_ACTIONS:-} == true ]] || ! command -v cargo-xwin >/dev/null; then
    xwin_version=0.25.0
    archive="cargo-xwin-v$xwin_version.x86_64-unknown-linux-musl.tar.gz"
    download "https://github.com/rust-cross/cargo-xwin/releases/download/v$xwin_version/$archive" \
        0f09f9df77889309550cf868f38172b3adc103f6509078c1130c145fc3016a85 "$cache/$archive"
    tar -C "$work" -xzf "$cache/$archive" cargo-xwin
    export PATH="$work:$PATH"
fi
export XWIN_ARCH=x86_64 XWIN_SDK_VERSION=10.0.26100 XWIN_CRT_VERSION=14.44.17.14
export XWIN_CACHE_DIR="${XWIN_CACHE_DIR:-$cache/xwin}"
