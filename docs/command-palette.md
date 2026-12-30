# 命令面板与 Action 盘点

用 `Ctrl+Shift+P`（macOS：`Cmd+Shift+P`）或 **视图 → 命令面板** 打开。
面板只列出打开时当前工作区可用的命令，例如欢迎页不列出保存，
白板不列出 Markdown 格式化。命令仍由原有处理器执行，关闭标签等操作仍走原有确认流程。

中文界面可以用中文或英文搜索。例如输入 `查找并替换` 或 `Find and replace`，
都会找到同一个命令。结果第一行显示中文，第二行显示英文，命中处在对应行高亮。
英文界面只显示英文。这里参考了 [VS Code 的命令面板](https://github.com/microsoft/vscode/blob/main/src/vs/platform/quickinput/browser/commandsQuickAccess.ts)：
用本地化标签和英文原文分别匹配，将英文原文作为结果的副标题。

从命令面板或标题栏的 **帮助 → 检查更新** 可手动检查更新，详见[应用内更新说明](releases.md#in-app-updates)。

## 列表快捷键

命令面板、[快速打开文件](workspace.md#快速打开文件)、设置下拉列表、应用菜单以及编辑器、标签、文件树和时间线的右键菜单共用以下快捷键。
在 **设置 → 快捷键** 搜索 `menu.` 可以修改绑定。

| 操作 | 默认快捷键 |
| --- | --- |
| 下一项 / 上一项（首尾循环） | `↓` / `↑`、`Ctrl+N` / `Ctrl+P` |
| 第一项 / 最后一项 | `Home` / `End`、`PageUp` / `PageDown`（可加 `Shift`）；macOS 也可用 `Cmd+↑` / `Cmd+↓` |
| 确认 | `Enter` |
| 取消或退回上一级 | `Esc`；Linux 和 macOS 也可用 `Ctrl+Esc`，macOS 还可用 `Cmd+Esc` |
| 进入子菜单 / 返回上一级 | `→` / `←`（仅多级菜单） |

快速打开文件时，`Tab` 用于补全路径。

## Zed 的逻辑和界面

参考本地 `/home/liuyan/code/zed`，提交 `d93bf74085`。

| 环节 | Zed 的做法 | Note 的实现 |
| --- | --- | --- |
| 入口、候选来源 | `command_palette::Toggle` 打开工作区模态层；从调用前的焦点路径取 `window.available_actions`，过滤隐藏项并把 Action 名变成可读文案。见 `crates/command_palette/src/command_palette.rs:78–155`。 | Note 很多用户命令不是 GPUI Action。因此从应用菜单共用的[命令目录](../crates/workspace/src/commands.rs)枚举，用同一 `enabled` 规则收录，确认时再检查一次。 |
| 搜索与排序 | 查询归一化，后台模糊匹配；历史参与排序，支持查询历史和别名。见同文件 `:580–710`。 | 当前目录规模小，同步搜索：不分大小写，忽略空格和标点，优先精确、前缀和连续片段，再匹配不连续字符；也可以搜分类加命令名，或命令标识。匹配分相同则优先当前窗口最近执行项，历史不跨重启。 |
| 界面 | 模态层在窗口上方居中，通用 Picker 放搜索框和滚动列表。行内高亮命中文字，右侧显示调用前焦点下的快捷键；页脚提供修改绑定入口。见 `crates/workspace/src/modal_layer.rs:288`、`crates/command_palette/src/command_palette.rs:764–835`。 | [面板](../crates/workspace/src/command_palette.rs)沿用 Note 主题与单行输入：顶部搜索框、下方滚动结果、选中行高亮、分类与现有菜单快捷键提示；无结果时明确提示。快捷键提示来自菜单，不是可编辑键位。 |
| 确认与退出 | 先恢复原焦点、关闭，再派发 Action。见 `crates/command_palette/src/command_palette.rs:714–761`。 | ↑/↓ 导航，Enter 或点击执行；Esc、再次按打开键和点击外部关闭。执行前恢复原焦点，再调用菜单共用的命令处理器；命令也可以主动接管焦点，例如“查找”。 |

## Note 有哪些用户命令？

应用菜单和命令面板共享下列入口，面板不列出自身。详细命令名与参数见
[`Category::items`](../crates/workspace/src/commands.rs#L57)。

| 分类 | 收录的命令 |
| --- | --- |
| 文件 | 新建文档／白板、打开文件／目录、重新打开关闭的文件、打开最近文件或目录、清除最近文件、保存、另存为、导出为 PDF（Markdown）；关闭当前／其他／左侧／右侧／未修改／全部标签；设置、退出 Note |
| 编辑／选择 | 撤销、重做、剪切、复制、粘贴、全选、取消选择（文档和可编辑白板）；查找、替换、添加评论（Markdown） |
| 格式 | 粗体、斜体、删除线、行内代码、高亮、清除格式；一级至六级标题、正文、无序／有序／任务列表、引用；插入表格、提示块、代码块、分隔线、白板（Markdown） |
| 视图 | 文件面板、大纲、评论、白板工具、Markdown 源码模式、[沉浸式写作](markdown-editing.md#沉浸式写作)、专注模式、打字机模式、切换全屏、卡片布局、Vim 模式（按上下文收录） |
| 转到 | [快速打开文件](workspace.md#快速打开文件)、后退／前进、上一个／下一个标签、文档开头／结尾、上一处／下一处查找匹配 |
| 窗口／帮助 | 向四个方向拆分、聚焦相邻窗格、最大化或还原当前窗格、合并全部窗格、最小化、最大化／还原、关闭窗口、关于、检查更新、返回引导、使用文档、反馈问题 |

### 其他动作及其归属

| 来源 | 现有动作与面板边界 |
| --- | --- |
| [GPUI 工作区与标签 Action](../crates/workspace/src/tab_menu.rs)、[打开目录](../crates/workspace/src/project_panel.rs#L74) | `OpenFolder`、参数化的 `CloseTabs` 已通过共享目录提供。不会把参数化类型直接当作一条可执行命令。 |
| [文件树 Action](../crates/workspace/src/project_actions.rs#L8)、[文件树导航](../crates/workspace/src/project_panel.rs#L164) | 新建文件／目录／白板、复制相对／绝对路径、在文件管理器中打开、重命名、移入回收站、永久删除、移除根目录、移动、取消、展开／折叠全部；另有上下移动、展开、折叠、打开、定位父级等导航。这些操作以文件树选中项或拖放目标为上下文，未纳入面板。 |
| [Markdown 命令](../crates/editor/src/interaction.rs#L265)、[编辑器按键路由](../crates/editor/src/input.rs#L50)、[Vim](../crates/editor/src/vim.rs#L8) | 公开编辑命令已按上表接入；表格行列操作、光标移动、快捷格式工具栏、Vim 模式内的动作等仍由相应编辑控件处理。 |
| [白板命令与工具](../crates/drawing_ui/src/interaction.rs#L6)、[白板链接 Action](../crates/drawing_ui/src/lib.rs#L43) | 剪贴板、撤销重做、选择走共享目录。选形状工具、画布缩放、对象层级／对齐、编辑对象链接等仍留在白板控件。 |
| [设置窗口 Action](../crates/settings_ui/src/settings_window.rs#L71)、[引导 Intent](../crates/onboarding/src/lib.rs#L31) | “打开设置”和“返回引导”已收录。关闭设置、聚焦设置搜索、重置界面、结束引导及引导里的设置控件留在各自页面。 |
