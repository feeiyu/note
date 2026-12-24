# 用命令行参与 Markdown 审阅

在 Linux 上，用与 Note 图形界面相同的用户和运行时目录执行 `note review`。先在 Note 里打开一份有文件名的 Markdown；可以有未保存的修改。命令只连接正在运行的 Note，不启动应用、不直接读写 Markdown 或评论文件。若没有匹配的文档、存在多个匹配，或有实例未能响应探测，命令会报错，而不会任选一个实例写入。

跨平台支持仍在设计中，详见[双向 Channel 设计提案](review-ipc.md)。对比内容的存放位置与保留规则见[差异快照](comments.md#差异快照)。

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

在任意目录运行对应命令。安装一次后，同一用户的所有项目都可以使用该技能。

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

自定义目录需为绝对路径，替代默认的 `~/.codex` 或 `~/.claude`。三者使用[同一份技能模板](../crates/note/skills/note-review/SKILL.md)。安装时记录当前 Note 可执行文件的绝对路径，避免换项目后误用其他同名命令。请使用长期保留的 Note 可执行文件进行安装。

安装结果返回实际路径。内容相同可重复执行，内容不同时会报错并保留已有文件。旧的项目级技能不会自动移除。

## 开始与读取

用户可以先在 Note 中写好评论。`start` 会把当前文档已发表且未解决的讨论纳入本轮，保留讨论 ID 和全部回复。使用 `note review list "$s" --pending` 获取待处理项，并以返回的 `request_revision` 为准。已解决的普通评论、未提交的草稿和已完成的轮次不会被自动纳入。重复启动沿用当前轮次和原有的对比起点。

```sh
note review start ./draft.md
# 用返回的 session_id 替换下面的值
s='00000000-0000-4000-8000-000000000001'
note review status "$s"
note review read "$s"
note review list "$s" --pending
note review list "$s"
note review changes "$s"
```

| 命令 | 返回信息 |
| --- | --- |
| `start PATH` | `session_id`、规范路径 `path` 和是否沿用当前会话 `reused` |
| `status SESSION` | 未解决数 `open`、总数 `total` 和是否已完成 `completed` |
| `read SESSION` | **当前编辑器**的 Markdown 原文 `text`、正文版本 `document_revision`、保存状态 `saved` 和路径 |
| `list SESSION [--pending]` | `threads` 中每条讨论的 `id`、请求版本 `request_revision`、处理状态 `processing_status`、原始引用 `original_quote`、当前引用 `current_quote` 和评论 `comments`。`--pending` 只看待处理的请求。 |
| `changes SESSION` | 按时间查看[本机历史](local-history.md)中的修改记录，含修改 ID、请求 ID、线程 ID、作者与意见版本。修改 ID 即修改后的版本 ID。 |

## 添加评论、修改与回复

审阅操作和技能安装向标准输出写一个 JSON 对象，帮助和版本信息使用纯文本。`success: true` 时退出码为 0；失败时退出码非 0，查看 `error`。把 `--json` 放在具体操作名之后，如 `note review edit "$s" --json`，表示从标准输入读取一个**字段对象**，不含命令名、路径或会话 ID。也可用同名选项，把下划线改为短横线，如 `--document-revision`、`--request-revision`。`--edits` 和 `--change-ids` 的值是完整 JSON 数组。不同来源不能重复指定同一字段。

以下示例中，替换 UUID、版本和原文后再运行。实际使用时，建议用 JSON 序列化工具传递多行文本，不要把文档内容直接拼进 shell 命令。

```sh
note review add "$s" --json <<'JSON'
{"document_revision":"从 read 获取","quote":"计划明天发布","body":"建议写明具体日期。"}
JSON

note review edit "$s" --json <<'JSON'
{
  "thread_id":"00000000-0000-4000-8000-000000000002",
  "request_revision":1,
  "document_revision":"从最新 read 获取",
  "edits":[{"old_text":"计划明天发布","new_text":"计划 6 月 18 日发布"}]
}
JSON

note review reply "$s" --json <<'JSON'
{
  "thread_id":"00000000-0000-4000-8000-000000000002",
  "request_revision":1,
  "body":"已写明发布日期，请核对。",
  "change_ids":["00000000-0000-4000-8000-000000000003"]
}
JSON
```

- `add` 引用当前原文，重复时可补充紧邻的 `prefix`、`suffix`。返回 `thread_id`、`message_id`。
- `edit` 和 `reply` 使用 `list` 中对应讨论的 `id` 与 `request_revision`。修改须基于 `read` 的当前正文版本；每项 `old_text` 要足够长，能唯一定位。用 `edit` 返回的 `change_id` 关联回复；不改正文的回复可以省略 `change_ids`。通过 `read` 再次核对正文及保存状态。
- 写入命令可带 `author`（默认 `Agent`）和 `request_id`（UUID，省略时生成并随结果返回）。不确定写入是否成功时，先检查 `status`、`list`、`read` 和 `changes`，仅在重试原请求时复用同一 ID。若版本已变化，重新读取、判断和组织请求，不要只改版本号强行重试。
- 人工核对回复和正文后，在 Note 里解决讨论并完成审阅。智能体不替人解决或完成。正文和评论可能含未保存的私密信息；仅让可信的本机程序使用此功能。同一用户的进程可以连接，`author` 是显示名，不是身份认证。


## 编辑的执行顺序

同一请求的 `edits` 按数组顺序应用到临时正文，后一项可匹配前一项产生的文本。若 `old_text` 完全等于当前评论选区，Note 优先替换该选区。否则要求在正文中精确且唯一地匹配，重复时请补充原文上下文。插入可在 `new_text` 中保留原句并追加新内容，删除使用空字符串。任一项失败时整批不应用。

成功的 `edit` 已经修改编辑器缓冲区。若结果包含 `history_error`，表示本地快照未能保存，请不要重复编辑。用 `read` 核实结果，再在原帖说明情况。若编辑已成功而回帖失败，用 `changes` 查询修改 ID，需要时只补发回复。界面的验收和对比操作见[AI 审阅](comments.md#ai-审阅)。

## 实际运行示例

下面的示例在 Linux 上用 Note 界面和本地 CLI 完成。用户先在正文中询问重试上限，智能体加入后另提两条意见。第一轮修改后，两条待复核，一条待处理。

![审阅面板与原文高亮](images/review-panel.png)

点击第一条回复右上角的文件增删图标（**查看改动**），分栏显示同一次编辑涉及的正文和表格。此后修改的退避时间未混入这一次对比。

![单次修改的左右对比](images/review-edit.png)

点击评论标题栏的文件增删图标（**整轮改动**）并切换到单栏，能同时看到退避时间和验证计划的变化。

![整轮修改的单栏对比](images/review-round.png)

确认后逐条解决，再点击标题栏的 **✓** 完成审阅。通过 **⋯ → 审阅历史** 查看本轮的原文引用、回复和追问记录。

![完成审阅后的历史记录](images/review-saved.png)
