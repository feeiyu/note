# AI 审阅的跨平台双向 Channel 设计

**状态为设计提案，尚未实现。** 当前 [Note CLI](agent-cli.md) 仅在 Linux 支持 `note review`。本提案为 Linux、macOS 和 Windows 设计同一套请求与响应协议，沿用现有命令、JSON 输入输出和人工验收流程。

## 设计决定

采用 Zed 的反向握手机制。CLI 创建一次性服务，选定的 Note 窗口回连，建立两条方向相反的类型化 Channel。一次命令使用一对 Channel，可以在最终结果前传递心跳和取消消息。审阅轮次可以跨越多次命令，退出 CLI 不会结束审阅。

Note 保留[现有的多实例探测](../crates/note/src/review_ipc.rs)。文档中可能有尚未落盘的修改，CLI 必须找到持有目标缓冲区的唯一窗口。没有匹配时提示用户先打开文档，不启动 GUI，也不从磁盘另开一份。普通 Markdown 双文件对比和 Skill 安装无需建立连接。

### 与 Zed 的对应关系

参考 Zed 提交 `b30d0156` 的 [CLI 入口](https://github.com/zed-industries/zed/blob/b30d01564ebc2dc6bdd6811d83fbe847e53d4289/crates/cli/src/main.rs#L544-L546)、[握手类型](https://github.com/zed-industries/zed/blob/b30d01564ebc2dc6bdd6811d83fbe847e53d4289/crates/cli/src/cli.rs#L8-L12) 和 [GUI 回连](https://github.com/zed-industries/zed/blob/b30d01564ebc2dc6bdd6811d83fbe847e53d4289/crates/zed/src/zed/open_listener.rs#L447-L476)。

| 阶段 | Zed | Note 提案 |
| --- | --- | --- |
| 找到 GUI | 向已有实例投递 `zed-cli://…`，必要时启动应用 | 对本机候选窗口发起只读探测，匹配总数必须为 1 |
| 交付回连地址 | Linux 用 Unix 数据报，macOS 应用包用 Launch Services，Windows 用命名管道 | 沿用已核验对端身份的探测连接，只向选中的窗口交付一次性地址 |
| 建立业务通道 | GUI 创建请求及响应 Channel，把相应端点传回 CLI | 采用同样的端点方向，增加版本协商和本次连接校验 |
| 处理结果 | 可以输出多条消息、等待文件关闭或请求交互 | CLI 内部处理控制消息，标准输出仍然只写一个最终 JSON 对象 |

## 一次命令的时序

```mermaid
sequenceDiagram
    participant C as Note CLI
    participant D as 各窗口的发现端点
    participant W as 唯一匹配的窗口
    participant E as Workspace 与 Editor
    C->>D: 核验对端并发送 Probe
    D-->>C: 版本、窗口标识、匹配数
    alt 无匹配、多匹配或无法确认
        C->>C: 返回错误，结束命令
    else 唯一匹配
        C->>C: 创建一次性握手服务
        C->>W: 在原连接发送 Connect
        W->>W: 创建请求与响应 Channel
        W-->>C: 回连并交付 Handshake
        C->>W: 请求通道发送 Execute
        W->>E: 重验目标、状态和版本
        opt 等待操作完成
            W-->>C: 响应通道发送 Ping
            C->>W: 请求通道发送 Pong 或 Cancel
        end
        E-->>W: 返回操作结果
        W-->>C: 响应通道发送 Finished
        C->>C: 输出 JSON 并释放通道
    end
```

### 1. 发现与选择窗口

每个窗口在当前用户的私有运行目录发布一条实例记录，包含随机 `instance_id`、协议版本和本地端点名。先监听成功再原子发布，退出时删除自己的记录。记录中不含文档路径、正文、审阅 ID 或握手凭据。

| 平台 | 发现连接与身份检查 |
| --- | --- |
| Linux | 复用现有用户私有目录和 Unix Stream Socket，双方用 [SO_PEERCRED](https://man7.org/linux/man-pages/man7/unix.7.html) 核对有效 UID |
| macOS | 使用用户私有目录和 Unix Stream Socket，双方用 [getpeereid](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man3/getpeereid.3.html) 核对有效 UID，覆盖临时目录路径过长的情况 |
| Windows | 在当前用户的 LocalAppData 下发布实例记录。使用本机命名管道，显式设置[访问控制](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights)，拒绝远端连接，双方核对对端用户 SID |

发现连接使用带长度上限的版本化消息，先确认兼容性，再发送目标。沿用 `start` 按规范路径、其他命令按 `session_id` 查询的规则。探测只返回匹配数和连接所需的信息。确认失效的记录可清理，权限异常、超时、未知版本或无效响应均中止本次操作。禁止跳过未响应窗口后向其余窗口写入。

匹配成功时由窗口暂存该次探测对应的编辑器弱引用。执行前再次确认该编辑器仍然打开且目标一致。如果文档已关闭、改名或被另一标签重新打开，终止此次请求。多进程探测无法提供全局原子快照，发现记录集合变化时应重新探测，不能把一次写入改投另一个实例。

### 2. 一次性握手与两个 Channel

采用 [ipc-channel](https://docs.rs/crate/ipc-channel/0.19.0/source/README.md) 的可传递端点。CLI 为唯一目标创建 [IpcOneShotServer](https://docs.rs/ipc-channel/latest/ipc_channel/ipc/struct.IpcOneShotServer.html)，经已验证的发现连接发送 `Connect`，携带协商版本、服务名、实例 ID 和一次性随机数。GUI 创建两条 Channel，用一次性服务回传下面的端点。

| 通道 | CLI 持有 | GUI 持有 |
| --- | --- | --- |
| 请求 | `IpcSender<ReviewRequest>` | `IpcReceiver<ReviewRequest>` |
| 响应 | `IpcReceiver<ReviewResponse>` | `IpcSender<ReviewResponse>` |

握手消息包含版本、实例 ID、随机数、请求发送端和响应接收端。CLI 校验全部一致后才发送业务数据。服务名和随机数只用于本次连接，不放进公开 URL、进程参数或日志。一次性服务只负责交付通道。最终选用的库版本须验证端点权限、连接超时、异常输入和跨平台句柄清理。

同一系统用户下的本地进程仍处于现有信任范围内。随机数用于绑定本次握手，不能代替平台身份校验。`author` 仅用于显示。

### 3. 消息与生命周期

| 方向 | 消息 | 语义 |
| --- | --- | --- |
| CLI → GUI | `Execute` | 每对通道只接受一次，携带现有审阅命令和字段 |
| GUI → CLI | `Ping` | 操作等待期间检查 CLI 是否还在 |
| CLI → GUI | `Pong` | 确认连接存活，不延长操作总时限 |
| CLI → GUI | `Cancel` | 请求取消尚未提交的操作 |
| GUI → CLI | `Finished` | 唯一终态，包含现有结构化成功或失败结果 |

传输层以 Rust 枚举区分消息。首版在 `Execute` 和 `Finished` 中承载有界的 UTF-8 JSON 字节，交给现有 [CLI](../crates/note/src/cli.rs) 和 [Workspace](../crates/workspace/src/review.rs) 适配。握手版本和业务 `request_id` 各自独立。心跳、握手和调试消息不得混入标准输出。成功退出码为 0，失败为非零。

保留现有 8 MiB 请求、64 MiB 响应和 15 秒命令总时限。发现、握手和业务执行共享同一截止时间。收发和阻塞等待在工作线程处理，用有界队列衔接 GPUI。窗口串行执行写操作，接收控制消息的任务独立运行。不得在 UI 线程等待 `accept`、`recv` 或通道背压。超时和退出必须释放等待中的任务、操作系统句柄及临时端点，验收时检查阻塞调用能否真正退出。

### 4. 写入与失败恢复

- `start / read / list / status / add / edit / reply / changes` 保持现有语义。GUI 在提交前核对文档版本、意见版本和评论文件状态。人工解决讨论、完成审阅的权限不变。
- 若取消发生在提交前，放弃排队的请求。已进入编辑事务时，继续完成事务及历史记录尝试。客户端断开不会撤销正文，也不会触发自动保存。
- 已发送 `Execute` 却未收到 `Finished` 时，CLI 报告结果未知，并保留写操作的 `request_id`。先用 `read`、`list`、`changes` 或 `status` 核实，禁止自动换实例或生成新 ID 重放。
- 沿用现有去重规则。编辑成功但历史写入失败时仍返回 `history_error`，不能把缺少历史记录当作编辑未执行的证据。有关本地快照的保留范围见[差异快照](comments.md#差异快照)。

## 迁移与验收

1. 把[当前 Linux IPC](../crates/note/src/review_ipc.rs) 的实例发现、业务协议和传输分开。先在 Linux 跑通反向握手与双向 Channel，再接入 macOS 和 Windows。保留现有 [GPUI 调度入口](../crates/note/src/main.rs)。
2. Linux 迁移期间识别旧版 Socket。新版 CLI 遇到可能持有目标的旧实例时提示升级或重启。切换期间要验证旧 CLI 也不会漏掉新版窗口并误写。新协议版本不兼容时在交付 Channel 之前失败。
3. 三个平台分别运行真实 CLI 与 GUI 进程测试。覆盖空实例、唯一匹配、同文档多开、不同用户、握手信息不符、失效端点、超时、窗口在探测后关闭、版本冲突及消息大小边界。
4. 验证长操作可双向收发心跳，取消和断连按提交边界处理。重复执行相同请求只产生一次可确认的编辑，标准输出只有一个 JSON 结果。检查进程退出后没有遗留监听或阻塞线程。
5. 端到端验证用户先评论、智能体加入、编辑、回复、打开单次和整轮 Diff、人工验收。普通文件对比、原文标签独立关闭及[本机历史存储](comments.md#差异快照)保持不变。
