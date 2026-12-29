# Note

English | [简体中文](README_zh.md)

Note is a native Markdown editor built with Rust and GPUI, without a WebView.
Write directly in the rendered document, switch to Markdown source, or sketch on a built-in whiteboard.

- **Markdown editing** — formatting, task lists, editable tables and syntax highlighting.
- **[Agent Review](docs/agent-cli.md)** — review replies from Codex or Claude Code and inspect individual diffs directly from each comment.
- **[Local History](docs/local-history.md)** — view and restore earlier versions of Markdown files, plain text files and whiteboards. Revisit snapshots of each round of agent edits.
- **Markdown Diff** — compare files, Local History versions, or changes from Agent Review in source or rendered view.
- **[PDF export](docs/markdown-editing.md#导出为-pdf)** — export the current draft, including unsaved edits.
- **[Native Vim mode](docs/vim.md)** — use Normal, Insert and Visual modes with multiple cursors.
- **[Excalidraw-style whiteboard](docs/excalidraw.md)** — sketch diagrams and embed editable drawings in Markdown.

## First launch on macOS

Download the DMG from [GitHub Releases](https://github.com/feeiyu/note/releases) and drag the app to `/Applications`. Note is not notarized by Apple. If macOS blocks the first launch, verify the DMG against the release’s `SHA256SUMS` and proceed only if you trust the download. In Terminal, run **only the command for your channel** to remove the quarantine flag from that app, then reopen it.

| Channel | Command |
| --- | --- |
| Stable | `sudo xattr -r -d com.apple.quarantine "/Applications/Note.app"` |
| Preview | `sudo xattr -r -d com.apple.quarantine "/Applications/Note Preview.app"` |

## Inside Note

### Markdown editing

![Tide notebook in Vim Normal mode with a document outline, Mermaid flowchart, table, formula and task list](docs/images/markdown-editing.png)

### [Review with an agent](docs/agent-cli.md)

Choose **Review → Install Skills** and select Codex, Claude Code, or another compatible agent. Ask it to review the open Markdown file, then select passages, add comments and click **Submit**. The agent replies in each thread and edits the open draft. You can inspect each change, ask for another round and decide when to save.

![Two comments and Codex replies beside the revised passages in a tide pool field guide](docs/images/agent-review.png)

### Whiteboards

Note supports Excalidraw whiteboards.

![Excalidraw whiteboard with connected shapes, a sticky note, and the selected shape’s properties](docs/images/excalidraw-transect.png)

[Documentation](docs/index.md) · [GitHub Releases](https://github.com/feeiyu/note/releases) · [Online documentation](https://github.com/feeiyu/note/blob/HEAD/docs/index.md)
