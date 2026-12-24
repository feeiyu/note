# Note

English | [简体中文](README_zh.md)

Note is a native Markdown editor built with Rust and GPUI, without a WebView.
Write directly in the rendered document, switch to Markdown source, or sketch on a built-in whiteboard.

- **Markdown editing** — format text, check off tasks, edit tables, and read code with syntax highlighting.
- **Markdown Diff** — select two Markdown files in the file tree and compare them in source or WYSIWYG mode.
- **[Local History](docs/local-history.md)** — use the file timeline to capture drafts, compare versions, and restore a snapshot as an undoable edit.
- **[PDF export](docs/markdown-editing.md#导出为-pdf)** — choose **File → Export as PDF…** to export the current buffer, including unsaved edits. No external tools are required.
- **[Review comments](docs/comments.md)** — select a passage, discuss it, and resolve the thread without adding markup to the document.
- **[Native Vim mode](docs/vim.md)** — basic support for Normal, Insert, and Visual modes, with multi-cursor editing.
- **[Excalidraw-style whiteboard](docs/excalidraw.md)** — sketch freely, connect shapes with arrows, and add text or sticky notes. Embed the editable drawing in a Markdown note.

## Inside Note

Note renders Markdown and lets you comment on selected passages.

![Rendered Markdown in Vim Normal mode, with an outline on the left, a flowchart and formula in the document, and comments on the right](docs/images/markdown-comments.png)

Note supports Excalidraw whiteboards.

![Excalidraw whiteboard with connected shapes, a sticky note, and the selected shape’s properties](docs/images/excalidraw-transect.png)

[Documentation](docs/index.md) · [GitHub Releases](https://github.com/feeiyu/note/releases) · [Online documentation](https://github.com/feeiyu/note/blob/HEAD/docs/index.md)
