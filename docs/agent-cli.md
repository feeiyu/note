# 用命令行参与 Markdown 审阅

在 Linux、macOS 和 Windows 上，用打开文档的那份 Note 程序执行 `note review`。命令只连接同一用户、同一发布通道的运行中窗口。Stable、Preview、Dev 互不代替。使用自定义数据目录时，命令行与图形界面应使用同一目录。

下文的 `note` 表示对应通道的可执行文件。Linux 和 Windows 的 Preview 包使用 `note-preview`；macOS 可直接运行应用包内的程序，例如 `"/Applications/Note Preview.app/Contents/MacOS/note" review draft.md`。Dev 构建请使用实际编译出的程序路径。

先在 Note 里打开一份有文件名的 Markdown；可以有未保存的修改。命令不启动应用、不直接读写 Markdown 或评论文件。Dev 多开时，目标必须在当前通道中唯一匹配；无法确认时命令会报错。连接方式见[审阅 IPC](review-ipc.md)，对比内容的存放位置与保留规则见[差异快照](comments.md#差异快照)。

## 查看命令帮助

```sh
note --help
note --version
note skills install --help
note review --help
note review edit --help
note help review edit
```

每一级命令都支持 `-h` 和 `--help`。最后两条命令显示同一份编辑参数说明和示例。查看帮助或版本无需启动图形界面。直接运行 `note draft.md` 可打开文件，文件名与命令同名或以短横线开头时用 `note -- review` 或 `note -- -draft.md`。

## 为当前用户全局安装技能

点击标题栏左上角的 Note 图标，选择 **审查 → 安装 Skills → Codex / Claude Code / 其他智能体**。安装一次后，同一用户的所有项目都可以使用 `note-review`。也可以在任意目录运行对应命令。

```sh
note skills install --agent codex
note skills install --agent claude
note skills install --agent generic
```

| 智能体 | 默认安装路径 | 自定义配置目录 |
| --- | --- | --- |
| Codex | `~/.codex/skills/note-review/SKILL.md` | `CODEX_HOME` |
| Claude Code | `~/.claude/skills/note-review/SKILL.md` | `CLAUDE_CONFIG_DIR` |
| generic | `~/.agents/skills/note-review/SKILL.md` | 固定在用户主目录下 |

自定义目录需为绝对路径，替代默认的 `~/.codex` 或 `~/.claude`。三者使用[同一份技能模板](../crates/note/skills/note-review/SKILL.md)。安装时，每条命令都会写入当前 Note 可执行文件的绝对路径。Linux 和 macOS 使用 POSIX shell 语法，Windows 使用 PowerShell 语法。移动程序或切换发布通道后，请在目标版本中重新安装。

安装结果会显示实际路径。内容相同时可以重复安装。内容不同时，命令行会保留原文件并报错，菜单会提供 **备份并更新** 选项。确认后，同一目录下的 `.bak` 文件会保留原内容。旧的项目级技能不会自动移除。

## 开始与读取

在已命名的 Markdown 文档中选择 **审查 → 复制审查命令**，即可把命令交给智能体。没有审查会话时，命令会带上当前文件路径；已有会话时，命令会带上会话 ID 以继续审查。通过 **审查 → 当前评论** 返回评论列表，通过 **审查 → 全部审查改动** 查看本次审查的差异。

```sh
note review ./draft.md
# 显式写法与上面等价
note review start ./draft.md
```

任选一条启动。Note 会沿用当前会话，纳入原文已有的未解决讨论。终端先在标准错误输出 `note review resume <会话 ID>`。用户在 Note 中写好评论并点击评论面板的 **提交** 后，标准输出才返回本轮 JSON。中断等待不会结束审查。需要立即拿到会话 ID 时，加 `--no-wait`。

每次提交产生新的 `round_id`，同一会话的 `session_id` 不变。以下用 `$s` 表示会话 ID，`$r` 表示本轮 ID。等待由 CLI 内部短请求实现，等待用户期间不占用服务端连接。

| 命令 | 用途 |
| --- | --- |
| `note review resume "$s"` | 等待提交。处理中立即返回待回复的意见及讨论上下文。没有待回复的意见时，返回空数组，`next_command` 给出结束本轮的命令。已完成时返回 `completed: true`。可用 `--no-wait` 立即查询。 |
| `note review status "$s"` | 查看 `state`（reviewing、processing、completed）、轮次、未解决数和本轮待回复数。 |
| `note review read "$s"` | 获取实时正文 `text`、正文版本 `document_revision`、保存状态和路径。 |
| `note review list "$s" --pending` | 仅看本轮提交后仍待处理的请求。去掉 `--pending` 可看全部讨论，包括尚未提交的意见。 |
| `note review changes "$s"` | 按顺序查看本机保留的修改记录、轮次、讨论、请求 ID 和作者。 |
| `note review finish-round "$s" --round "$r"` | 检查本轮意见均已回复、解决或失效，归档本轮并交给用户复核。同一轮重复执行复用原结果。 |

`submitted` 是提交时的讨论数，`total` 是会话当前的讨论数，`outstanding` 是本轮仍需回复的数量。比如提交一条讨论后又删除它，三者分别为 1、0、0。此时执行 `finish-round` 或在面板点击 **结束本轮** 即可回到复核，会话仍然保留。

## 添加评论、修改与回复

命令向标准输出写一个 JSON 对象。成功时退出码为 0，失败时查看 `error`。使用 `--json` 从标准输入读字段对象，命令名、路径或会话 ID 仍由命令行指定。同一字段只能提供一次。以下 UUID 和正文版本需要换成实际值。

```sh
note review add "$s" --json <<'JSON'
{"document_revision":"从 read 获取","quote":"计划明天发布","body":"建议写明具体日期。"}
JSON
```

`add` 可以在提交前提出意见。重复引用可带紧邻的 `prefix`、`suffix`。用户点击评论面板的 **提交** 后，使用返回的 `round_id`、各讨论的 `thread_id` 和 `request_revision`。处理中新增或修改的意见留给下一轮。

```sh
note review edit "$s" --json <<'JSON'
{
  "round_id":"00000000-0000-4000-8000-000000000001",
  "document_revision":"从最新 read 获取",
  "edits":[
    {"thread_id":"00000000-0000-4000-8000-000000000002","request_revision":1,"old_text":"计划明天发布","new_text":"计划 6 月 18 日发布"},
    {"thread_id":"00000000-0000-4000-8000-000000000003","request_revision":2,"old_text":"超时时间待定","new_text":"超时时间为 10 秒"}
  ]
}
JSON

note review reply "$s" --json <<'JSON'
{
  "round_id":"00000000-0000-4000-8000-000000000001",
  "replies":[
    {"thread_id":"00000000-0000-4000-8000-000000000002","request_revision":1,"body":"已写明发布日期，请核对。"},
    {"thread_id":"00000000-0000-4000-8000-000000000003","request_revision":2,"body":"已补充 10 秒超时。"}
  ]
}
JSON

note review finish-round "$s" --round "$r" --wait
```

- 可以分次编辑。仅处理一条讨论时，可在顶层提供 `thread_id` 和 `request_revision`，单条回复直接提供 `body`。参数写法见 `note review edit --help` 和 `note review reply --help`。
- 同一讨论的修改做完后再回复。默认关联本轮该讨论的全部改动，也可指定 `change_ids`。同一批回复全部校验通过才会写入，已回复的意见不能再改，直到用户再次提交。
- `add`、`edit` 和 `reply` 支持 `author` 和 `request_id`（UUID）。`outcome: "unknown"` 表示未能确认执行结果，不代表写入失败。超时或断连后先检查当前状态、正文和修改记录，仅在重试相同请求时复用 ID。版本冲突时重新判断意见，避免覆盖新内容。
- `finish-round --wait` 归档后继续等待下一次提交或完成。也可以分开执行 `finish-round` 和 `resume`。仅运行 `resume` 不会归档。只有用户能解决讨论和完成审查。
- 正文和评论可能含未保存的私密信息，仅让可信的本机程序使用此功能。同一用户的进程可以连接，`author` 仅为显示名。

### 命令与内部请求

单条和批量写法使用同一个[请求协议](../crates/workspace/src/review_protocol.rs)。CLI 把顶层的讨论 ID 和意见版本补到相应的编辑项，将单条回复转成只含一项的 `replies`。编辑器逐条检查轮次和意见版本，整批验证通过后才应用修改。

## 编辑的执行顺序

同一请求的 `edits` 按数组顺序应用到临时正文，后一项可匹配前一项产生的文本。若 `old_text` 完全等于当前评论选区，Note 优先替换该选区。否则要求在正文中精确且唯一地匹配，重复时请补充原文上下文。插入可在 `new_text` 中保留原句并追加新内容，删除使用空字符串。任一项失败时整批不应用。

成功的 `edit` 已经修改编辑器缓冲区。若结果包含 `history_error`，表示本地快照未能保存，请不要重复编辑。用 `read` 核实结果，再在原帖说明情况。若编辑已成功而回帖失败，用 `changes` 查询修改 ID，需要时只补发回复。界面的验收和对比操作见[AI 审阅](comments.md#ai-审阅)。
