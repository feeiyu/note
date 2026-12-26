#!/usr/bin/env bash
# Pin both GPUI's shader input digest and the downloaded archive's SHA-256.
set -euo pipefail

case "$1" in
    x86_64-pc-windows-msvc)
        inputs=db270063d381044aada257a34a68ca1ddc1b20025257a6050a45d4ff5cd279c0
        sha=517e2ecefd285b5917f67728807d420261b6cb19eafe1b4e462955d929ea0f64
        asset="shaders-d3d11-${inputs:0:12}/gpui-shaders-windows-d3d11.tar.gz"
        ;;
    aarch64-apple-darwin|x86_64-apple-darwin)
        inputs=fc9eed3331b7c7a3fc21e40c6834589bcc74a63bd9381e55d8d627ee5f935476
        sha=aa34818399e78afeaf5da624ae3921f623eed8c5e9efd1d5e2fdf807e30ee786
        asset="shaders-metal-${inputs:0:12}/gpui-shaders-macos-metal.tar.gz"
        ;;
    *) echo "Unsupported shader target: $1" >&2; exit 1 ;;
esac

cd "$(mktemp -d)"
curl -fsSL --retry 3 "https://github.com/zed-industries/gpui/releases/download/$asset" -o shaders.tar.gz
echo "$sha  shaders.tar.gz" | sha256sum --check --status
tar -xzf shaders.tar.gz
test "$(<shaders.sha256)" = "$inputs"
if [[ $1 == *-apple-darwin ]]; then
    test -s shaders.metallib
else
    files=(*.cso)
    test "${#files[@]}" = 16
    for file in "${files[@]}"; do test -s "$file"; done
fi
pwd
