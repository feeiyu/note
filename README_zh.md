# Note

[English](README.md) | 简体中文

Note 是用 Rust 和 GPUI 构建的原生 Markdown 编辑器，不依赖 WebView。
可以直接编辑渲染后的正文、切换到 Markdown 源码，也可以在内置白板上画图。

- **Markdown 编辑** — 支持文本格式、任务列表、表格编辑和代码高亮。
- **[智能体审查（Agent Review）](docs/agent-cli.md)** — Codex 或 Claude Code 逐条回复，每条评论下可单独查看对应的修改差异。
- **[本地历史](docs/local-history.md)** — 查看和恢复 Markdown、普通文本及白板的历史版本，也可回看智能体每轮修改的快照。
- **Markdown 对比** — 在源码或渲染视图中对比文件、历史版本或智能体审查中的改动。
- **[PDF 导出](docs/markdown-editing.md#导出为-pdf)** — 导出当前草稿，包含未保存的修改。
- **[原生 Vim 模式](docs/vim.md)** — 支持普通、插入、可视模式和多光标编辑。
- **[Excalidraw 风格白板](docs/excalidraw.md)** — 绘制图表，在 Markdown 中嵌入可编辑的白板。

## 在 macOS 上首次打开

从 [GitHub Releases](https://github.com/feeiyu/note/releases) 下载 DMG，将应用拖入“应用程序”（`/Applications`）。Note 尚未通过 Apple 公证。如果 macOS 阻止首次打开，请先对照该版本的 `SHA256SUMS` 校验 DMG。确认来源可信且校验一致后，在终端中**只执行所安装版本对应的命令**，移除该应用的隔离标记，再重新打开。

| 版本 | 命令 |
| --- | --- |
| 正式版（Stable） | `sudo xattr -r -d com.apple.quarantine "/Applications/Note.app"` |
| 预览版（Preview） | `sudo xattr -r -d com.apple.quarantine "/Applications/Note Preview.app"` |

## 应用截图

### Markdown 编辑

![Vim 普通模式下的《潮汐观察笔记》，左侧显示文档大纲，正文包含 Mermaid 流程图、表格、公式和任务列表](docs/images/markdown-editing-zh.png)

### [与智能体一起审查文档](docs/agent-cli.md)

在标题栏选择 **审查 → 安装 Skills**，选中 Codex、Claude Code 或其他兼容的智能体。让智能体审查已打开的 Markdown 文档，选中段落添加评论，再点击 **提交**。智能体会逐条回复并直接修改当前草稿。你可以查看每处改动、继续追问，确认后再保存。

![《海岸观察手册》中高亮的修改段落，右侧显示对应的评论、Codex 回复和查看改动按钮](docs/images/agent-review-zh.png)

### 白板

Note 支持 Excalidraw 白板。

![Excalidraw 白板中的图形、连接箭头和便签，左侧显示所选图形的属性](docs/images/excalidraw-transect.png)

[文档索引](docs/index.md) · [下载发布版本](https://github.com/feeiyu/note/releases) · [在线文档](https://github.com/feeiyu/note/blob/HEAD/docs/index.md)
