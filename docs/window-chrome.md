# 标题栏与窗口外框

参考 Zed 1.23.3 的
[Linux 控制按钮](https://github.com/zed-industries/zed/blob/96a1b1b5389efff473fc2306f7f8c690f2e1a417/crates/platform_title_bar/src/platforms/platform_linux.rs)
和 [client_side_decorations](https://github.com/zed-industries/zed/blob/96a1b1b5389efff473fc2306f7f8c690f2e1a417/crates/workspace/src/workspace.rs) 的交互与层次。
Note 独立实现，不引入 Zed 的 workspace/UI 依赖。

## 代码归属

`workspace`（`crates/workspace`）拥有标签页、标题栏、关闭确认和提示框渲染。
主窗口和设置窗口共用 [`ui` 的窗口外框](../crates/ui/src/window_frame.rs)。
平台拖动/缩放兼容层及其 Linux `x11rb` 依赖也归属 `ui`。应用入口通过 `workspace` 创建工作区并安装提示框。

依赖方向为 `note → workspace → editor`。每个标签仍持有独立的
`Entity<Editor>`；文档缓冲区、撤销历史、选区、分析任务和滚动状态留在 editor。
工作区通过路径/显示名称/脏状态/焦点查询及临时交互清理接口使用编辑器，
通过 `EditorEvent` 接收打开、新建、关闭和切换标签请求，不直接访问编辑器内部字段。
共享 SVG 资源由 `ui::UiAssets` 提供，由应用入口安装。应用入口不再直接依赖
`editor`；窗口专用矢量控制符号仍由工作区绘制。

## macOS

主窗口和设置窗口采用与 Zed 类似的做法。参考其
[窗口配置](https://github.com/zed-industries/zed/blob/aed37547d8543000494fb69101c05daec5891068/crates/zed/src/zed.rs#L393-L411)、
[标题栏事件处理](https://github.com/zed-industries/zed/blob/aed37547d8543000494fb69101c05daec5891068/crates/platform_title_bar/src/platform_title_bar.rs#L217-L278)
和[系统菜单](https://github.com/zed-industries/zed/blob/aed37547d8543000494fb69101c05daec5891068/crates/zed/src/zed/app_menus.rs)。

- 透明标题栏保留 AppKit 的红黄绿按钮。常规窗口为按钮预留 78 个逻辑像素，全屏时缩至 8。标题栏至少高 34 个逻辑像素，拖动空白区可移动窗口，双击遵循系统设置。
- 活动文档的名称和路径同步到系统窗口。任一标签有未保存修改时，系统关闭按钮显示编辑状态。更新按钮仍在标题栏右侧，标题会在空间不足时截断。
- [系统菜单](../crates/workspace/src/macos.rs)复用工作区命令，应用菜单提供关于、检查更新、设置、服务、隐藏和退出。标题栏不显示 Note 菜单图标。
- `Cmd+H` 隐藏应用，`Cmd+Option+H` 隐藏其他应用，`Cmd+M` 最小化当前窗口，`Cmd+Q` 通过工作区正常关闭流程退出。设置窗口中的“关闭窗口”只关闭设置。
- 主窗口和设置窗口的“最大化／还原”和“最小化”（`Cmd+M`）与 [Zed](https://github.com/zed-industries/zed/blob/v1.33.0/crates/zed/src/zed.rs#L1021-L1037) 一样，直接调用系统的 Zoom 和 Minimize。要退出系统全屏，请使用“视图 → 切换全屏”或绿色窗口按钮。

可在 Linux 上运行 `cargo test --locked -p workspace macos::`，用 GPUI 测试窗口验证布局、菜单分发和退出确认。
在 Mac 上还需检查原生按钮位置、全屏切换、缩放、最小化、双击偏好、菜单快捷键和窗口失焦效果。

## Linux 和 Windows 窗口行为

| 部分 | 行为 |
| --- | --- |
| 窗口图标 | 16px 矢量网格、1.2px 线宽，不依赖 Unicode 字形或系统字体 |
| 控制按钮 | 20px 圆形悬停区、12px 间距；还原图标随真实窗口状态变化 |
| 标签按钮 | 新建与关闭标签也使用相同矢量绘制方式 |
| 标题栏背景 | 标签本身保留状态颜色，其余区域统一使用 title_bar 色 |
| 标题栏拖动 | 左侧标题与标签后的空白区域可拖动；标签、新建和窗口按钮不触发拖动 |
| 客户端外框 | 当前主题的 1px 边线、6px 圆角、8px 透明阴影/缩放区域；内容避开圆角，不盖住边线 |
| 最大化与全屏 | 不绘制额外外框；全屏隐藏窗口控制按钮 |
| 贴边窗口 | 按平台提供的 tiling 状态去掉相应边线、留白和缩放区域 |
| 原生装饰 | 保留系统窗口边框 |
| 文件保护 | 关闭按钮仍经过未保存文件确认，不绕过 workspace 生命周期 |
| 阅读位置 | 最大化、还原和调整宽度只使行布局缓存失效，不主动滚动到光标 |

`scripts/window_frame_smoke.py` 在 Linux X11/XWayland 实际窗口中验证深浅色边线、
最大化/还原、程序请求改变窗口大小后的布局、最小化，以及未保存关闭确认。
截图保留在 `target/window-frame`。

`scripts/window_gestures_smoke.py` 专门验证标题栏背景、空白区域鼠标拖动、
标签操作隔离、边缘/角落拖拽缩小及放大，以及滚动后最大化/还原/缩放的首屏像素保持。
使用真实按下、移动、释放事件；此脚本不使用 `windowsize` 替代鼠标缩放。
截图保留在 `target/window-gestures`。

为兼容部分 XWayland 环境中未生效的 X11 moveresize 请求，`platform_window`
通过 `App::compositor_name()` 判断实际连接的后端。仅在 X11 下，按下拖动后解析
鼠标所在且 PID 属于当前进程的窗口，在持有左键期间提交 EWMH 窗口几何请求。
最多一个后台手势任务，松开或窗口销毁后退出，不在空闲时轮询；窗口管理器仍负责几何约束。
窗口最小逻辑尺寸为 480×320。该路径不是完整窗口管理器的拖动吸附实现。
Wayland 等后端继续使用 GPUI 原生操作。

`window_frame_smoke.py --native-resize` 是保留的旧参数名，其含义为鼠标拖拽检查，
X11 下现在经过上述兼容层；默认模式仍只通过 `xdotool windowsize` 验证布局响应。
macOS、Windows 和原生 Wayland 未运行界面测试。
