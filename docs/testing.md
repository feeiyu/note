# 测试分层与 Python 用例迁移

性能测试独立运行，见[统一基准入口](benchmarks.md)。`cargo bench --locked -p benchmarks -- --list` 列出当前平台的场景，不启动测量。

## 默认运行方式

```sh
cargo test --locked --workspace
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo build --locked -p note
```

单独验证排版和交互链路：

```sh
cargo test --locked -p language
cargo test --locked -p text_input
cargo test --locked -p editor_core
cargo test --locked -p editor_layout
cargo test --locked -p editor multi_cursor::
cargo test --locked -p editor selection::column::tests
cargo test --locked -p editor typography_tests
cargo test --locked -p editor input_tests
cargo test --locked -p editor interaction::tests
cargo test --locked -p workspace
cargo test --locked -p workspace --lib -- local_history:: timeline::
```

[本地历史回归](../crates/workspace/src/local_history/tests.rs)会强制多个路径使用相同的哈希，覆盖编号空洞、并发写入、损坏索引、旧目录迁移和移动中断。另有 1,000 个无关文档的用例，直接统计读取的 `entries.json` 数量，防止查找、保存或容量清理重新引入全量扫描。

工作区评论回归默认检查：面板确实已渲染，正文普通编辑不重建卡片也不重新计算列表；引用内部编辑与撤销要更新卡片。无需启用 `benchmarks`。

`editor_core` 不需要 GPUI。它验证有向选区、字素、主光标与 ID、重叠和空操作，
并用从右到左逐次应用编辑的结果对照批量端点映射。`editor` 集成测试另覆盖输入法的
UTF-16 局部替换、撤销重做、矩形选区、表格延迟和拖放取消，以及紧凑光标与显式光标的对照。
十万行用例需[单独运行](vim-multicursor-performance.md#复现)。

GPUI 测试不需要显示服务器、xdotool、xwd、Pillow 或正在运行的 Note。
首次构建仍需要项目正常的 Rust/Linux 开发依赖。磁盘空间受限时可在命令前设置
`CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0`，不关闭断言。

Markdown/Typora 对比样例和回归范围见 [Markdown 渲染回归](markdown-compatibility.md)。
自动化覆盖解析、源码映射、字体属性、脚注布局命中、SVG 资源限制；
真实字体回退和 GPU 像素结果仍需要打开同一份样例检查。

## GPUI 测试参考

参考独立 [GPUI 仓库](https://github.com/zed-industries/gpui/tree/1d0324f0ad2f57579df13f097c7cf337ffb16bc5) 中的：

- `crates/gpui/src/test.rs`：测试调度器、种子和 `#[gpui::test]`。
- `crates/gpui/examples/testing.rs`：`TestAppContext`、`VisualTestContext`、
  绘制后的事件派发以及 `run_until_parked`。

沿用本项目已经启用的 GPUI `test-support`，不引入 Zed workspace 依赖或复制其业务代码。
`editor_layout` 用 `gpui::Empty` 提供排版窗口，独立验证软换行、命中和选区坐标。
交互测试构造真实的 Editor/Workspace，经过键盘映射、焦点和元素事件处理，
断言源码、撤销、布局及焦点。鼠标操作使用布局边界或 debug selector，
而不是屏幕固定坐标。异步 GPUI 任务通过调度器推进，不靠墙钟 sleep。

## 价值分析和迁移决策

不是一个 Python 文件对应一个 Rust 文件。重复的行为复用已有测试；仅为
xdotool、截图定位、保存重试、闪烁等待服务的逻辑不迁入产品测试。

下表路径均相对 `crates/`；测试函数名可作为 `cargo test` 的过滤器。

| 原脚本 | 判断与处理 | Rust 覆盖位置 |
| --- | --- | --- |
| `ui_smoke.py` | 标题、源码模式、围栏已有覆盖；补齐各类列表/引用续行、空嵌套列表退出及快捷键保存/撤销后再保存，删除脚本 | `language/src/markdown_edit/tests.rs`、`language/src/list_edit.rs`；`editor/src/editing.rs`、`editor/src/list_tests.rs`、`editor/src/input_tests.rs` 的键盘、输入法坐标与撤销测试 |
| `search_smoke.py` | 算法测试不能替代输入路由；新增完整替换/撤销/重做、重开查询、无匹配后输入及焦点隔离链路，删除脚本 | `editor/src/input_tests.rs::search_replace_keyboard_routing_and_focus_isolation`；`editor/src/search.rs` |
| `wrap_table_smoke.py` | 保留有价值的键盘、命中和编辑操作；已有四方向离表测试不重复迁移 | `editor/src/input_tests.rs` 的换行、表格快捷键及建表测试；`editor/src/table.rs`；`editor/src/surface.rs` |
| `workspace_smoke.py` | 事件订阅与独立撤销、非活动脏标签关闭保护值得补充；重复路径及 Enter 锚点已有测试 | `workspace/src/workspace.rs::tabs_keep_independent_edits_undo_and_inactive_close_protection`；`editor/src/navigation.rs` |
| 同上：表格悬停行列操作 | 固定像素猜按钮不可靠；改为绘制边界定位，实际鼠标点击，校验目标与撤销 | `editor/src/interaction.rs::table_hover_actions_edit_the_target_and_undo` |
| `settings_smoke.py` | 持久化、单例窗口、字段独立修改、关闭后焦点、Tab 宽度与 Vim 默认值已有更细测试，删除重复脚本 | `settings/src/lib.rs`、`settings_ui/src/settings_window.rs`、`workspace/src/workspace.rs`、`editor/src/input.rs` |
| `typography_smoke.py`、`interface_smoke.py` | 字体、缩放、布局、IME、设置保存及恢复已有 GPUI 测试，删除重复脚本 | `editor/src/typography_tests.rs`、`text_input/src/lib.rs`、`settings_ui/src/settings_window.rs` |
| `vim_smoke.py` | 两种文档模式下的 Visual/Normal/Insert、撤销和输入门控已覆盖，删除 | `editor/src/vim.rs::modal_keys_selection_and_input_gating` 等 |
| `image_navigation_smoke.py` | EOF 图片出入、可见光标、输入和撤销已有覆盖，删除 | `editor/src/images.rs` |
| `scrollbar_smoke.py` | 闲置隐藏、悬停显示、拖出释放、选区保持、长行滚动和 EOF 已覆盖，删除 | `editor/src/surface.rs` 的 scrollbar/wrapped_single_line/down_at_trailing_preview 测试；`editor_layout/src/height_index.rs` |
| `mermaid_inspector_smoke.py` | 模态输入隔离、关闭/重开、焦点、缩放/拖拽已有覆盖，删除 | `editor/src/mermaid_inspector.rs`、`media/src/inspector.rs` |
| `mermaid_hover_smoke.py` | 预览编辑、离开恢复、控件命中、图片 source mapping 已覆盖，删除 | `editor/src/surface.rs::media_edit_buttons_reveal_source_until_caret_leaves`；`editor/src/mermaid.rs`；`media/src/preview_controls.rs` |
| `test_ui_smoke.py`、`test_workspace_smoke.py`、`test_scrollbar_smoke.py` | 只测试旧 harness 的重试/定位/指针干扰，不是产品回归；随 harness 删除，不迁移 | — |
| `test_wrap_table_smoke.py` | 表头像素定位仍被光标实机诊断使用；更名为 `test_native_session.py` | 只维护剩余原生诊断工具，不作为 GPUI 覆盖 |

`wrap_table_smoke.py` 中仍被原生诊断工具使用的会话/截图辅助代码收敛为
`scripts/native_session.py`，移除了行为测试入口和不再使用的表格操作辅助函数。

## PDF 导出依赖与排版回归

Note 固定使用 [Typst 0.15.1 的 Note 分支](https://github.com/feeiyu/typst/tree/note-pdf-0.15.1)。
`Cargo.toml` 中 `typst`、`typst-kit`、`typst-pdf` 必须指向同一提交并关闭默认特性，
只给 `typst-kit` 启用 `scan-fonts`。升级时同时更新三处 `rev` 和 `Cargo.lock`。
不要单独启用 `full`，否则 Cargo 合并特性后会重新引入完整引擎。

精简配置去掉文献引用、WebAssembly 插件、HTML 和整篇文档的 SVG 输出、外部 PDF 页面
嵌入。断词词典只保留 `print.typ` 使用的默认语言英语，不影响中文字体回退。
保留原生数学排版、SVG 输入和 PDF 输出。`hayro-syntax` 仍是解析测试产物的开发依赖，
检查正式依赖时使用 `cargo tree --locked -p note -e normal`，不要只搜索锁文件。

运行 `cargo test --locked -p pdf_export`，检查 Markdown、Mermaid 和公式样例导出、
长表格分页、代码换行以及正文和代码的独立字体设置。

## 有意保留的诊断工具

**没有把 GPUI 测试平台的绘制/状态断言声称为真实 GPU、操作系统或窗口管理器验证。**
下面的工具仍有不可替代的实机诊断价值，所以没有为了清空 Python 而删除或伪迁移。
它们需要人工选择合适的桌面环境运行，不属于默认自动化回归入口；原有行为链路
仍用于驱动待观察的原生状态，并不表示需要再新增一套 Python 行为测试。

| 工具 | 保留原因 / GPUI 的边界 |
| --- | --- |
| `code_block_flicker.py`、`cursor_smoke.py` | 连续真实帧中的像素稳定性、变形光标轨迹；headless 状态正确不保证实际呈现不闪烁 |
| `theme_smoke.py`、`chrome_theme_smoke.py`、`inspector_toolbar_smoke.py`、`menu_alignment_smoke.py` | GPU 最终颜色、字形墨迹与图标像素对齐；布局矩形和主题常量不等同最终像素 |
| `mermaid_smoke.py` | 实际图像上屏、错误恢复后的画面、完成渲染后的 GPU 资源淘汰 |
| `window_frame_smoke.py`、`window_gestures_smoke.py` | EWMH 最大化/最小化、X11 原生拖拽/缩放与合成器阅读位置 |
| `image_paste_smoke.py` | 外部 xclip 所有者到应用的原生 PNG 剪贴板传输；GPUI 测试剪贴板不验证该协议 |
| `test_code_block_flicker.py`、`test_mermaid_smoke.py`、`test_theme_smoke.py`、`test_native_session.py` | 上述诊断工具仍在使用的像素 oracle 自测；不是产品用例，不机械翻译为 GPUI |
| `compare_mermaid_reference.py`、`mermaid_reference_main.rs` | 隔离的上游 renderer 对照工具，不是 UI 事件测试 |
| `package_release.py`、`test_package_release.py` | 发布归档及平台格式校验，与 GPUI 无关，release CI 仍依赖它们 |

剩余 Python 辅助逻辑可运行：

```sh
python3 -m unittest discover -s scripts -p 'test_*.py'
```

这需要 Pillow，但不会启动真实窗口。原生诊断脚本本身需要先构建 Note，
并安装 X11 工具及各脚本注明的依赖。不要在有人输入的桌面运行；
文件锁无法隔离人的鼠标/键盘操作。

例如，验证动画光标的真实帧可以运行：

```sh
python3 scripts/cursor_smoke.py --screenshots target/cursor-screenshots
```

需要 X11/XWayland、xdotool、xwd 和 Pillow，也可使用 Xvfb 与 Mesa lavapipe。
其他诊断参数见各脚本的 `--help`。大文件端到端性能另见[编辑器基准](editor-benchmark.md)，
不要用无窗口的解析或文件 I/O 计时代替事件到实际画面的延迟。

删除的设置脚本还曾检查窗口管理器实际居中位置及进程重启后的设置应用；
对应的持久化和窗口生命周期有 Rust 测试，但不等价于跨进程/WM 检查。
这些属于手动平台验收边界。Windows、macOS、原生 Wayland、真实 IME 和
逐帧延迟也不由这次 GPUI 迁移证明。
