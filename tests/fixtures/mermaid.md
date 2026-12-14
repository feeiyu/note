# Mermaid 示例

双击图表编辑源码，光标离开后恢复预览。
点击“展开”打开大图，滚轮缩放、左键拖动平移，按 Esc 关闭。

```mermaid
flowchart LR
    A[开始] --> B{检查}
    B -->|通过| C[完成]
    B -->|重试| A
```

## 请求时序

```mermaid
sequenceDiagram
    participant Client
    participant Worker
    Client->>Worker: Get
    Worker-->>Client: Value
```

## 状态转换

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Running
    Running --> Done
    Done --> [*]
```

## 版本排期

```mermaid
---
title: Release plan
---
gantt
    dateFormat YYYY-MM-DD
    section Editor
    Preview :preview, 2026-01-05, 3d
    Tests   :after preview, 2d
```

## 笔记结构

```mermaid
%% Attachments stay next to the note.
mindmap
  root((Note))
    Markdown
      Tables
      Diagrams
    Assets
```

## 系统上下文

```mermaid
C4Context
Person(author, "Author")
System(editor, "Note")
Rel(author, editor, "Writes documents")
```

## 性能数据

```mermaid
xychart-beta
    title "Preview latency"
    x-axis ["Small", "Medium", "Large"]
    y-axis "ms" 0 --> 50
    bar [8, 15, 40]
```

## 工作流

```mermaid
agentflow-beta TB
flow notes["Notes"]
  draft["Draft"] --> revise["Review"]
end
```

## 用例

```mermaid
usecase-beta
actor Writer("Writer")
Publish("Publish PDF")
Writer --> Publish
```
