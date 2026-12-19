# 代码结构与职责

Note 使用 Rust 和 GPUI 构建原生界面。工作区管理窗口和文档，编辑器管理文档内容和交互。
Markdown 的渲染与源码模式共享同一份缓冲区，不维护需要反复转换的富文本文档副本。

| 层 | 职责 |
| --- | --- |
| [`note`](../crates/note/src/main.rs) | 应用启动、安装资源、初始化图形平台 |
| [`workspace`](../crates/workspace/src/workspace.rs) · [`onboarding`](../crates/onboarding) | 窗口、标签、目录、会话；启动引导和欢迎页视图 |
| [`editor`](../crates/editor/src/lib.rs) | 输入意图、编辑事务与撤销、选区、输入法、视口和后台任务调度 |
| [`editor_layout`](../crates/editor_layout/src/lib.rs) | 文本排版、软换行、行内媒体、光标与选区几何、命中测试和滚动高度索引 |
| [`text_input`](../crates/text_input/src/lib.rs) | 通用单行和多行输入框，管理各自的选区、输入法组合和撤销历史；与正文共享按词移动的修饰键规则 |
| [`language`](../crates/language) | Markdown 语法、源码映射、编辑规则与标题锚点；不依赖 GPUI、编辑器、Vim 或设置 |
| [`text`](../crates/text) · [`vim`](../crates/vim) | 文本缓冲区与快照、Vim 命令和移动规则；不依赖主题 |
| [`media`](../crates/media/README.md) · [`mermaid`](../crates/mermaid) | 图片与附件、预览缓存和查看器；独立的 Mermaid 布局、SVG 生成与栅格化 |
| [`image_hosting`](../crates/image_hosting/src/lib.rs) | 图床服务接口、图片传输计划、下载到本地、链接检查、发布副本；复用 `media` 的受限读取、解码和附件写入，不依赖编辑器或工作区 |
| [`pdf_export`](../crates/pdf_export) | 将 Markdown 快照与本地资源交给受限的内置 Typst 模板排版，原子写入 PDF；不使用窗口可见区或命令行程序 |
| [`drawing`](../crates/drawing/README.md) · [`drawing_ui`](../crates/drawing_ui/README.md) | Excalidraw 场景和编辑规则；原生画布和控件 |
| [`ui`](../crates/ui/README.md) · [`theme`](../crates/theme) | 公共控件与图标；语义界面颜色与语法配色 |
| [`settings`](../crates/settings) · [`settings_ui`](../crates/settings_ui) · [`i18n`](../crates/i18n) · [`release_channel`](../crates/release_channel) | 配置存储、设置窗口、本地化资源与发布渠道标识 |

每个文本标签持有独立的编辑器实例。工作区通过文档接口读取路径、标题和未保存状态，
通过事件处理打开或关闭标签等请求，不直接操作文档的选区或撤销历史。
纯文本文件复用编辑器的源码显示和输入，在不启动 Markdown 语法分析的情况下工作。
`editor` 负责选择可见行和管理滚动条，`PaintedRow` 将源码字节映射到显示文本。
绘制、鼠标命中和输入法候选框共用 `editor_layout` 的同一份 `TextLayout`；
`editor_layout` 不依赖 `editor`。

[`editor` 的输入处理](../crates/editor/src/editing.rs)按文档版本获取块上下文，优先复用分析结果，
缺失时共用有界解析窗口。[Markdown 编辑规则](../crates/language/src/markdown_edit.rs)基于同一份快照和
按需查询的相邻块规划换行、续行与合并；[列表缩进](../crates/language/src/list_edit.rs)也先验证项目范围。
`LineEdit` 的范围相对输入源码、光标相对替换文本，两者都以 UTF-8 字节计。
`editor` 将计划转换为缓冲区字符位置，负责多光标合并和撤销分组；平台输入法接口另用 UTF-16。

内嵌媒体由编辑器调度；独立图片标签由工作区持有。两者使用同一个受限的图片加载器和查看器，
区别只在展示位置：独立图片留在文档正文区域，从 Markdown 展开的图片覆盖整个工作区。

设置窗口、工作区查找、评论和属性表单使用 `text_input` 自行绘制和闪烁光标。
文档查找和替换框则在绘制时把光标位置、选区、焦点和输入法状态交给 `editor`，
由它在正文与输入框之间切换同一个动画光标。搜索和 Vim 命令仍由 `editor` 处理。
`text_input` 不依赖 `editor`；`settings_ui` 仅在快捷键测试中依赖 `editor`。

GPUI 输入接入及语法分层参考 [GPUI 输入示例](https://github.com/zed-industries/gpui/blob/66c3bc717f3930b216031296cecaadd5b5f78767/crates/gpui/examples/input.rs)
与 [Zed language](https://github.com/zed-industries/zed/tree/main/crates/language)。
代码定位之外，可按[文档索引](index.md)查阅各功能的行为和实现边界。
