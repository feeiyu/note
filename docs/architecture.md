# 代码结构与职责

Note 使用 Rust 和 GPUI 构建原生界面。工作区管理窗口和文档，编辑器管理文档内容和交互。
Markdown 的渲染与源码模式共享同一份缓冲区，不维护需要反复转换的富文本文档副本。

| 层 | 职责 |
| --- | --- |
| [`note`](../crates/note/src/main.rs) | 应用启动、安装资源、初始化图形平台 |
| [`workspace`](../crates/workspace/src/workspace.rs) · [`onboarding`](../crates/onboarding) | 窗口、标签、目录、会话；启动引导和欢迎页视图 |
| [`local_history`](../crates/workspace/src/local_history.rs) · [`timeline`](../crates/workspace/src/timeline.rs) | 文档快照、版本引用与清理，文件时间线和只读对比。详见[本地历史](local-history.md) |
| [`editor`](../crates/editor/src/lib.rs) | 输入意图、选区投影、编辑提交与撤销分组、输入法、视口、评论交互和 GPUI 任务执行 |
| [`editor_core`](../crates/editor_core/src/lib.rs) | 有向选区、光标身份与归并、多光标编辑计划和端点映射；仅依赖 `text` 和 `vim` |
| [`editor_layout`](../crates/editor_layout/src/lib.rs) | 文本排版、软换行、行内媒体、光标与选区几何、命中测试和滚动高度索引 |
| [`text_input`](../crates/text_input/src/lib.rs) | 通用单行和多行输入框，管理各自的选区、输入法组合和撤销历史；与正文共享按词移动的修饰键规则 |
| [`language`](../crates/language) | Markdown 语法、源码映射、编辑规则与标题锚点；不依赖 GPUI、编辑器、Vim 或设置 |
| [`text`](../crates/text) · [`vim`](../crates/vim) | 文本缓冲区与快照、Vim 命令和移动规则；不依赖主题 |
| [`note_comments`](../crates/note_comments/src/lib.rs) | 讨论、锚点与位置历史、列表投影、评论快照和配套文件读写；不依赖 GPUI、编辑器或工作区 |
| [`media`](../crates/media/README.md) · [`mermaid`](../crates/mermaid) | 图片与附件、预览缓存、任务配额与调度、查看器；独立的 Mermaid 布局、SVG 生成与栅格化 |
| [`image_hosting`](../crates/image_hosting/src/lib.rs) | 图床服务接口、图片传输计划、下载到本地、链接检查、发布副本；复用 `media` 的受限读取、解码和附件写入，不依赖编辑器或工作区 |
| [`pdf_export`](../crates/pdf_export) | 将 Markdown 快照与本地资源交给受限的内置 Typst 模板排版，原子写入 PDF；不使用窗口可见区或命令行程序 |
| [`drawing`](../crates/drawing/README.md) · [`drawing_ui`](../crates/drawing_ui/README.md) | Excalidraw 场景和编辑规则；原生画布和控件 |
| [`ui`](../crates/ui/README.md) · [`theme`](../crates/theme) | 公共控件与图标；语义界面颜色与语法配色 |
| [`settings`](../crates/settings) · [`settings_ui`](../crates/settings_ui) · [`i18n`](../crates/i18n) · [`release_channel`](../crates/release_channel) | 配置存储、设置窗口、本地化资源与发布渠道标识 |

[中央窗格树](pane-split.md)管理各类文档的布局和焦点。每个文本标签持有独立的编辑器实例，
同一文档的多个视图通过[共享缓冲区](../crates/editor/src/split.rs)复用正文和撤销栈。
工作区通过文档接口读取路径、标题和未保存状态，
通过事件处理打开或关闭标签等请求，不直接操作文档的选区或撤销历史。
纯文本文件复用编辑器的源码显示和输入，在不启动 Markdown 语法分析的情况下工作。
`editor` 负责选择可见行和管理滚动条，`PaintedRow` 将源码字节映射到显示文本。
绘制、鼠标命中和输入法候选框共用 `editor_layout` 的同一份 `TextLayout`；
`editor_layout` 不依赖 `editor`。

[`editor` 的输入处理](../crates/editor/src/editing.rs)按文档版本获取块上下文，优先复用分析结果，
缺失时共用有界解析窗口。[Markdown 编辑规则](../crates/language/src/markdown_edit.rs)基于同一份快照和
按需查询的相邻块规划换行、续行与合并；[列表缩进](../crates/language/src/list_edit.rs)也先验证项目范围。
`LineEdit` 的范围相对输入源码、光标相对替换文本，两者都以 UTF-8 字节计。
`editor` 将计划换算为缓冲区的 Unicode 标量索引；平台输入法接口的 UTF-16 范围也在这里换算。

`editor_core` 复用 `vim` 的可视选区规则，保留锚点与活动端的方向，按半开区间合并显式光标。
首个光标是主光标，其余按文档顺序排列。[事务计划](../crates/editor_core/src/transaction.rs)
在修改前的坐标上合并重叠删除、裁决冲突替换，算出修改后的插入范围和选区，输出降序编辑批次。
仅改变选区时不写正文。`editor` 负责投影矩形选区和行内语法、校验批量编辑条件、提交到 `text::Buffer`，
并同步撤销、导航、评论、折叠与分析。稠密行光标只预留连续 ID，仍按可见行查询并由宿主调度后台编辑，
详见[多光标性能与边界](vim-multicursor-performance.md#改动及边界)。

正文与矩形拖选共用 `SelectionDrag`。表格边缘的悬停、延迟工具栏、行列选择和拖放由
[`TableInteraction`](../crates/editor/src/interaction.rs) 管理；几何和 GPUI 任务只存在于宿主。

每个标签的 [`note_comments::Session`](../crates/note_comments/src/session.rs) 按编辑事务的字节范围更新锚点。
撤销和重做只恢复位置，保留后来发表的回复和解决状态。工作区恢复沿用 `editor::CommentSnapshot`
及[评论配套文件](comments.md)的编码；保存按同一份正文快照更新锚点并校验磁盘版本。
`editor` 管理草稿、焦点、面板和任务时序。仅移动引用的普通编辑沿用列表顺序；
需要重算时由 `note_comments` 在后台判断绑定状态并排序，面板只接收当前讨论和位置版本的结果。

内嵌媒体由 `editor` 划定可见区和预取范围，`media::PreviewScheduler` 在图片、Mermaid 和公式之间
轮转分配共有的槽位，先处理屏内请求。编辑器在 GPUI 后台执行任务并把结果交回缓存。
独立图片标签由工作区持有。两者使用同一个受限的图片加载器和查看器，
区别只在展示位置：独立图片留在文档正文区域，从 Markdown 展开的图片覆盖整个工作区。

设置窗口、工作区查找、评论和属性表单使用 `text_input` 自行绘制和闪烁光标。
文档查找和替换框则在绘制时把光标位置、选区、焦点和输入法状态交给 `editor`，
由它在正文与输入框之间切换同一个动画光标。搜索和 Vim 命令仍由 `editor` 处理。
`text_input` 不依赖 `editor`；`settings_ui` 仅在快捷键测试中依赖 `editor`。

GPUI 输入接入及语法分层参考 [GPUI 输入示例](https://github.com/zed-industries/gpui/blob/1d0324f0ad2f57579df13f097c7cf337ffb16bc5/crates/gpui/examples/input.rs)
与 [Zed language](https://github.com/zed-industries/zed/tree/main/crates/language)。
代码定位之外，可按[文档索引](index.md)查阅各功能的行为和实现边界。
