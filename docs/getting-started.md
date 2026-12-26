# 安装与运行

已打包版本的安装步骤、系统要求和签名限制见[发布指南](releases.md)。
如果 macOS 阻止首次打开，请查看[正式版和预览版的处理步骤](../README_zh.md#在-macos-上首次打开)。
发布构建成功不等于对应系统的图形界面已完成验收。

## 从源码运行

在仓库根目录运行。需要 Rust 1.100.0（由 [`rust-toolchain.toml`](../rust-toolchain.toml) 固定）、
系统字体和可用的 GPU 图形会话。

```sh
cargo run --locked -p note
cargo run --locked --release -p note -- first.md second.md
cargo run --locked --release -p note -- /path/to/folder
```

Linux 需要 GPUI 的构建依赖（C/C++ 编译器、pkg-config、fontconfig、FreeType、
XKB、Wayland/X11 开发库等）和 Vulkan 驱动。文件选择器使用系统桌面门户，
需要可用的 `xdg-desktop-portal` 后端。主要的实机验证环境为 Linux X11/XWayland，
平台与图形诊断边界见[测试说明](testing.md)。

[`Cargo.toml`](../Cargo.toml) 中的 `gpui` 和 `gpui_platform` 固定到独立仓库
[`zed-industries/gpui`](https://github.com/zed-industries/gpui) 的同一提交。
更新时保持两者一致并保留 `Cargo.lock`；首次构建需要联网获取 Git 依赖。
交叉编译还要核对 GPUI 预编译 Shader 的输入摘要和压缩包校验值，详见[发布说明](releases.md#cross-builds)。
Linux 使用上游 wgpu 的设备丢失恢复流程，但不能保证所有 GPU 挂起都可恢复。
选择设备及恢复日志输出到 stderr，可用以下方式增加诊断信息：

```sh
RUST_LOG=info RUST_BACKTRACE=full cargo run --locked --release -p note
```

首次启动、打开目录和标签操作见[工作区](workspace.md)。
