# 文件内查找与替换

要跨文件查找，请使用[全局查找面板](project-search.md)。

`Ctrl/Cmd+F` 打开查找，`Ctrl+H` 展开替换。macOS 也可用 `Cmd+Shift+H` 展开替换，`Cmd+H` 隐藏 Note。打开时可用单行选区填充查询，
支持大小写、整词和正则，显示匹配计数并高亮可见匹配。无效正则不能执行替换。

| 操作 | 快捷键 |
| --- | --- |
| 下一处／上一处 | 查询框中 `Enter` / `Shift+Enter`，或 `F3` / `Shift+F3`、`Ctrl/Cmd+G` / `Ctrl/Cmd+Shift+G` |
| 切换查找／替换输入框 | `Tab` / `Shift+Tab` |
| 替换当前并寻找下一处 | 替换框中 `Enter` |
| 全部替换 | 替换框中 `Ctrl/Cmd+Enter` |
| 关闭并返回正文 | `Esc` |

[`editor` 搜索](../crates/editor/src/search.rs)在后台匹配当前缓冲区的原始 Markdown；
可切换到源码查看隐藏标记。编辑及撤销、重做会刷新结果。全部替换是一次撤销操作，
不触发 Markdown 自动补全。正则替换支持 `$1`、`${name}` 和 `$$`；
字面替换不会展开捕获组。字段为单行，跨行查询可用正则 `\n`。
查找和替换框的撤销与文档分离，输入法预编辑到提交算作一次编辑。

## 参考实现

本次对照 Zed `main` 分支中的以下组件（链接随上游更新，不是固定版本截图）：

| 源码 | 职责 |
| --- | --- |
| [`buffer_search.rs`](https://github.com/zed-industries/zed/blob/main/crates/search/src/buffer_search.rs) | 搜索栏的两行布局、选项分组、操作列、计数、错误和关闭按钮 |
| [`search_bar.rs`](https://github.com/zed-industries/zed/blob/main/crates/search/src/search_bar.rs) | 输入框边框、内边距、文本样式和图标动作按钮 |
| [`toolbar.rs`](https://github.com/zed-industries/zed/blob/main/crates/workspace/src/toolbar.rs) | pane 内 `Secondary` 工具栏的位置、背景、底部分隔线及间距 |
| [`search_input.rs`](https://github.com/zed-industries/zed/blob/main/crates/ui/src/utils/search_input.rs) | 输入列最大宽度 1200px |
| [`icon.rs`](https://github.com/zed-industries/zed/blob/main/crates/ui/src/components/icon.rs) | 16px 默认图标、方形按钮的尺寸与留白 |

## 布局规则

Zed 的普通文件搜索不是横跨侧栏的全局表单，而是当前编辑 pane 内的工具栏：

```text
正文 pane
┌─────────────────────────────────────────────────────────────────┐
│ [ 查找文本                         Aa  ab  .* ]  替换 │ ‹ › 1/3 × │
│ [ 替换文本                                   ]  替换当前 全部替换 │
├─────────────────────────────────────────────────────────────────┤
│ 正文                                                            │
└─────────────────────────────────────────────────────────────────┘
```

示意中的操作名称用于说明含义，实际界面使用图标和悬停提示。

| 规则 | Zed | Note 对齐方式 |
| --- | --- | --- |
| 归属 | 当前 pane 的工具栏 | 位于正文卡片内部，大纲位置不变 |
| 输入列 | 两行使用同一宽度，最小 128px，最大 1200px | 两行共用相同约束 |
| 输入框 | 最小高度 32px，左 8px / 右 4px 内边距，1px 边框 | 单行固定 32px，边框由容器统一绘制 |
| 选项 | 大小写、整词、正则在查找框内部右侧 | 相同排列 |
| 操作列 | 替换开关，模式相关按钮，分隔线，左右导航，计数 | 只显示 Note 已支持的操作，保留分组顺序 |
| 替换行 | 输入列与第一行对齐，操作列放两个替换图标 | 相同排列和对齐 |
| 工具栏间距 | 默认约横向 8px / 纵向 6px，行间距 8px | 固定采用这些尺寸 |
| 图标按钮 | 默认 16px 图标、约 20px 方形按钮 | 使用 Zed 原始 SVG，以 GPUI `svg()` 渲染；保留主题着色和相同尺寸 |
| 匹配计数 | 小字号文本，与导航按钮居中排列 | 使用 `DejaVu Sans` 的 12px 文本，显式指定 20px 高度和行高，与按钮共享垂直中心，避免默认字体的字形偏移 |
| 按钮状态 | 透明常态，悬停底色，选中强调色，禁用淡化 | 复用 Note 的主题与 toggle 样式 |
| 文本 | buffer 字体、约 14px 文本 | 使用 Note 源码字体 `DejaVu Sans Mono`，14px |
| 错误 | 无匹配查询变色，非法正则边框变色并显示说明 | 使用主题 caution 前景色；无结果时禁用导航/替换 |
| 关闭 | 第一行最右侧 | 始终保留，不因窄 pane 隐藏 |

## 适配边界

- Note 保留自身的卡片外观和深浅主题，不复制 Zed 整个工作区。
- 常规操作列宽 256px；正文 pane 小于 520px 时使用 80px 紧凑列，隐藏计数和分隔线，保留替换开关、导航、关闭及第二行替换操作。
- Note 的输入框仍为单行；Zed 使用可自动增高的 Editor。此次调整不改变搜索语义。
- 不显示尚未实现的“选区内搜索”“选中所有匹配”等按钮。
- 图标固定取自 Zed 提交 `322cd509dcccaee1f6bc44725d270598ae8171ad`，原始资源、来源和许可保留在 `crates/ui/assets/icons/`；通过 `ui::UiAssets` 编译内嵌，无运行时文件或网络依赖。搜索使用 `ui::Icon` 和 `icon_button`；搜索栏尺寸、输入与业务状态仍由 editor 管理。

## 验证

- GPUI 布局测试覆盖深浅主题及 1440 / 800 / 480px 窗口：大纲位置不变、两行输入对齐、选项位于框内、20px 按钮、8px 行间距、关闭按钮不越界。
- `cargo test -p editor input_tests::search_replace_keyboard_routing_and_focus_isolation` 通过 GPUI 事件验证输入、查找、替换、撤销/重做和焦点隔离。
- 实际截图检查覆盖深色、浅色及窄窗口。未声称与 Zed 实机逐像素一致。
