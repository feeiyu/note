#!/usr/bin/env bash
# Build the release executable for the host Rust toolchain.
set -euo pipefail
cd "$(dirname "$0")/.."
target=${1:?Usage: NOTE_RELEASE_CHANNEL=stable bash scripts/build_native.sh <target>}
host=$(rustc --print host-tuple | tr -d '\r')
if [[ $target != "$host" ]]; then
    echo "Native build requires host $target, found $host" >&2
    exit 1
fi
case ${NOTE_RELEASE_CHANNEL:-} in
    stable|preview) ;;
    *) echo 'Set NOTE_RELEASE_CHANNEL to stable or preview' >&2; exit 1 ;;
esac
if [[ $target == *-apple-darwin ]]; then
    xcrun --sdk macosx --find metal
fi
cargo build --locked --release -p note --bin note --target "$target" --target-dir target
