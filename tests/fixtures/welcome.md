# A quieter place to think

Welcome to **Note** — a native Markdown workspace built with GPUI.

Write directly in the document. Switch to source whenever you need it.

## Made for your flow

- WYSIWYG editing with a source-mode switch
- An outline that follows your headings
- Incremental parsing, persistent text, and a virtualized viewport
- 中文输入 · Unicode · 🦀

## Code, in full color

```rust
fn main() {
    let message = "Hello, Markdown!";
    println!("{message}");
}
```

```python
def greet(name):
    # Small ideas become great things.
    return f"Hello, {name}"
```

## Keep it simple

Try **bold**, *emphasis*, `inline code`, and [a link](https://zed.dev).

> A good tool gets out of the way.

- [x] Start with an idea
- [ ] Make it your own

## Tables that you can edit

| Feature | Status | Shortcut |
| :--- | :---: | ---: |
| Soft wrapping | Ready | Automatic |
| Editable tables | Ready | Ctrl/Cmd+T |
| New table row | Ready | Ctrl/Cmd+Enter |

Click a cell to edit. Tab moves between cells; Shift+Enter adds a line inside a cell.

## Keyboard first

Ctrl/Cmd+O opens a file. Ctrl/Cmd+S saves.
Ctrl/Cmd+Z undoes an edit. Ctrl/Cmd+Shift+Z redoes it.
Use Shift+arrows or drag to select, and Page Up/Down to navigate.


```mermaid
flowchart LR
    SDK[SDK] -->|同节点| W0[Worker0 绑定]
    SDK -->|同节点| W1[Worker1 非绑定]
    SDK -->|跨节点| W2[Worker2 远端]
    W0 ---|shm fd-passing| SDK
    W1 ---|shm fd-passing 待激活| SDK
    W2 ---|brpc RPC payload| SDK
```
