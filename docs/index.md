# Note 文档 / Documentation

## 功能说明 / Features

| 功能 / Feature | 文档 / Guide |
| --- | --- |
| Markdown 编辑 / Markdown editing | [编辑模式、格式和输入行为](markdown-editing.md) |
| PDF 导出 / PDF export | [将当前 Markdown 文档导出为 PDF](markdown-editing.md#导出为-pdf) |
| 评论 / Comments | [选区评论、回复、重新关联与 JSON 文件格式](comments.md) |
| AI 审阅 / AI review | [从命令行发起审阅、安装 Skill 和处理评论](agent-cli.md) · [检查修改与验收](comments.md#ai-审阅) |
| 表格 / Tables | [单元格导航、行列操作与尺寸限制](tables.md) |
| 代码块 / Code blocks | [语言与别名、高亮、自动缩进](code-highlighting.md) |
| 查找与替换 / Find and replace | [文件内查找](search.md) · [全局查找](project-search.md) |
| Vim 模式 / Vim mode | [命令、配置及兼容范围](vim.md) |
| 文档大纲与折叠 / Outline and folding | [导航、章节范围与状态](outline.md) |
| 图片 / Images | [图片预览、剪贴板导入、图床与发布](images.md) |
| Mermaid | [围栏、交互和离线渲染](mermaid.md) |
| 原生白板 / Whiteboards | [Excalidraw 编辑、附件与文件兼容](excalidraw.md) |
| 工作区 / Workspace | [引导页、最近目录、标签与面板](workspace.md) |
| 编辑区分屏 / Split panes | [操作与详细设计](pane-split.md) |
| 命令面板 / Command palette | [搜索、执行与命令清单](command-palette.md) |
| 目录管理 / File tree | [文件操作、过滤与外部修改保护](project-panel.md) |
| 本地历史 / Local History | [文件时间线、快照、版本对比与恢复](local-history.md) |
| 会话恢复 / Session recovery | [检查点、存储位置与恢复边界](session-recovery.md) |
| 外观与设置 / Appearance and settings | [设置](settings.md) · [主题](themes.md) · [窗口外框](window-chrome.md) · [界面语言](internationalization.md) |

## 运行与开发 / Running and development

| 主题 / Topic | 文档 / Guide |
| --- | --- |
| 安装与运行 / Install and run | [快速开始](getting-started.md) · [发布与安装](releases.md) |
| 代码结构 / Source layout | [架构和 crate 职责](architecture.md) |
| 审阅通信 / Review IPC | [AI 审阅与单实例 IPC](review-ipc.md) |
| 初始设计 / Original proposal | [Markdown 双文件对比与审阅修改记录](markdown-compare.md) |
| 性能 / Performance | [统一基准入口与瓶颈分析](benchmarks.md) · [性能模型与实测](performance.md) · [编辑器基准](editor-benchmark.md) |
| 验证 / Validation | [测试与实机诊断](testing.md) · [Markdown 渲染回归](markdown-compatibility.md) |

历史记录与专项核查：[Markdown 重构验证](markdown-refactor-validation.md)、
[Excalidraw 差异核查](excalidraw-parity-audit.md)、[设置审计](settings-audit.md)。
