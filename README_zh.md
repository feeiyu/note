# Note

[English](README.md) | 简体中文

Note 是用 Rust 和 GPUI 构建的原生 Markdown 编辑器，不依赖 WebView。
可以直接编辑渲染后的正文、切换到 Markdown 源码，也可以在内置白板上画图。

- **Markdown 编辑**：支持文字格式、任务列表、可编辑表格和代码高亮。
- **Markdown 对比** — 在文件树中选择两个 Markdown 文件，可在源码模式或所见即所得模式下对比。
- **[本地历史](docs/local-history.md)** — 在文件时间线中记录草稿、对比版本，恢复后可以撤销。
- **[PDF 导出](docs/markdown-editing.md#导出为-pdf)**：从标题栏「文件 → 导出为 PDF…」导出当前正文，包括未保存的修改，无需安装外部工具。
- **[文档评论](docs/comments.md)**：选中原文发起讨论、回复或解决评论，Markdown 不插入任何标记。
- **[原生 Vim 模式](docs/vim.md)**：支持 Normal、Insert 和 Visual 三种基本模式，以及多光标编辑。
- **[Excalidraw 风格白板](docs/excalidraw.md)**：支持自由手绘、用箭头连接图形、添加文字和便签；白板可嵌入 Markdown 预览，原图仍可编辑。

## 应用截图

Note 支持 Markdown 渲染，也可以选中段落添加评论。

![Vim 普通模式下渲染的 Markdown：左侧是大纲，正文包含流程图和公式，右侧是评论](docs/images/markdown-comments.png)

Note 支持 Excalidraw 白板。

![Excalidraw 白板中的图形、连接箭头和便签，左侧显示所选图形的属性](docs/images/excalidraw-transect.png)

[文档索引](docs/index.md) · [下载发布版本](https://github.com/feeiyu/note/releases) · [在线文档](https://github.com/feeiyu/note/blob/HEAD/docs/index.md)
