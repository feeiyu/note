# AI 审阅与单实例 IPC

[Note CLI](agent-cli.md) 只连接同一用户、同一发布通道的运行中窗口。`review` 在加载图形界面和会话数据库之前执行完毕，不会启动 Note、激活窗口、打开文件或保存正文。文档可以有未保存的修改。

## 连接与路由

普通启动和审阅共用[实例监听器与反向握手](../crates/note/src/instance.rs)。平台端点只投递回连地址和握手信息，不传文档路径、正文或会话 ID。

| 平台 | 实例端点 |
| --- | --- |
| Linux、macOS | [Unix 数据报](../crates/note/src/instance/unix.rs)。按数据目录和发布通道区分，检查私有目录和套接字所有者。路径过长时使用[单实例启动](session-recovery.md#单实例启动)的短路径。 |
| Windows | [本机命名管道](../crates/note/src/instance/windows.rs)。按应用 ID 区分，拒绝远端连接，双方核对对端进程的用户 SID。 |

Stable 和 Preview 各自只有一个主窗口。Dev 允许多开，每个窗口在 `note-dev/instances/` 持有一个[独占文件锁](../crates/note/src/instance/dev.rs)，用编号区分实例端点。窗口退出或崩溃后锁自动释放，编号可复用。只有多个 Dev 窗口同时运行时才需要确认目标归属。

```mermaid
sequenceDiagram
    participant C as CLI
    participant G as 同通道 GUI
    participant W as Workspace
    loop 每个候选窗口
        C->>G: 投递一次性服务地址和随机数
        G-->>C: 回连，交付请求和响应 Channel
        C->>C: 校验发布通道和随机数
        opt Dev 多开
            C->>G: Locate，只有路径或会话 ID
            G->>W: 查找编辑器并保留弱引用
            G-->>C: 是否匹配
        end
    end
    C->>G: 在唯一目标的 Channel 上发送 Execute
    G->>W: 校验目标并执行
    opt 等待执行结果
        G-->>C: Ping
        C->>G: Pong 或 Cancel
    end
    W-->>G: 操作结果
    G-->>C: Finished
```

`start` 按规范化路径定位，其他命令按 `session_id` 定位。Dev 多开时，任何候选窗口无法响应、匹配不唯一或活动编号集合发生变化，CLI 都会中止操作。只有选中的窗口收到完整请求。执行前 [Workspace](../crates/workspace/src/review.rs) 重新检查标签、编辑器身份和路径，拒绝向替换后的编辑器写入。跨进程选择不是全局原子快照。

## 消息与生命周期

[审阅协议](../crates/note/src/instance/review.rs) 用 `note-review-v1://` 区分握手类型。每次回连由 GUI 建立一对类型化 Channel；`Execute` 和 `Finished` 携带 UTF-8 JSON，沿用[审阅业务字段](../crates/workspace/src/review_protocol.rs)。请求上限 8 MiB，响应上限 64 MiB。限制针对业务 JSON，不是底层 IPC 分配的内存上限。同一用户下的本地进程属于信任范围，`author` 仅用于展示。

单次请求最长等待 15 秒，心跳不延长时限。GUI 工作线程处理 IPC 收发，通过有界队列交给主窗口串行执行。CLI 的 `start`、`resume` 和 `finish-round --wait` 通过独立的短请求等待用户提交，不占用长期连接。中断等待不会结束审阅。继续命令写入标准错误，标准输出只写一个最终 JSON 对象。

## 失败恢复

- GUI 在排队期间或准备数据后发现请求已取消时放弃提交。进入编辑事务后继续完成操作和历史记录尝试，断连不回滚正文。
- 已尝试发送 `Execute` 但无法确认结果时，CLI 返回 `outcome: "unknown"`，有 `request_id` 的操作保留原 ID。先用 `status`、`read`、`list` 或 `changes` 核实，不自动重放。
- `finish-round` 按轮次复用归档结果。编辑成功但历史写入失败时返回 `history_error`，缺少[历史回执](comments.md#差异快照)不代表未执行。解决讨论和完成审阅仍由用户决定。
