# Mermaid 示例

使用 Preview / Code 按钮切换图形预览和源码编辑。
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
