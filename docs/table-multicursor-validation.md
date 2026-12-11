# Vim 表格多光标：按键流程与实机截图

在渲染模式的 Note 原生窗口中执行了 **40 组按键流程**。每组从一份相同的测试文档开始；在窗口中选择、编辑、保存，再将**整份 Markdown 逐字节**与预期结果比较。40 组均相符。截图每行是一个用例，从左到右是选区、执行命令、输入后（删除用例不再输入）。每一格保留同一帧的正文和右下角模式状态。

## `v` 跨行选择，再按 `gI` / `gA`

每种范围分别测了 `gI` 和 `gA`，随后输入 `Z`。表内每个选中行只插入一次：`gI` 在第一格开头，`gA` 在最后一格结尾。**表头和表外正文都不是自动加入，而是看选区是否经过该行**。表头下的 Markdown 分隔行和表格前后的空白分隔行保持原样。

| 从哪里开始 | 选择键 | 实际修改的行 |
|---|---|---|
| `Alpha` | `v j` | `Alpha`、`Bravo`；表头、`Delta` 和表外正文不变 |
| `Name` | `v j j` | 表头、`Alpha`、`Bravo`；表外不变 |
| `Bravo` | `v g g`（反向到文首） | 表前正文、表头、`Alpha`、`Bravo`；`Delta` 和表后不变 |
| `Bravo` | `v j j`（正向到表后） | `Bravo`、`Delta`、表后正文；表头和表前不变 |

流程截图：[每行开头插入 `gI`](images/table-multicursor/rows-I-1.png) · [每行末尾追加 `gA`](images/table-multicursor/rows-A-1.png)

## `gl` 多选，再编辑

下面四种匹配范围各执行了八种后续操作。每组都核对了未选中的同词、单元格边界、空格和换行，没有一起被误改。

| 匹配范围 | 从哪里开始 | 替换、删除、大写 `I` / `A` | 小写 `i` / `a`，有无先按 `Esc` |
|---|---|---|---|
| 仅表内，2 处 | `Alpha` 行的 `cat` → `Bravo` 行的 `cat` | [4 组截图](images/table-multicursor/gl-table-1.png) | [4 组截图](images/table-multicursor/gl-table-2.png) |
| 仅表外，2 处 | 表前正文的两个 `red` | [4 组截图](images/table-multicursor/gl-prose-1.png) | [4 组截图](images/table-multicursor/gl-prose-2.png) |
| 表内、表外各 1 处 | `Bravo` 行的 `cat` → 表后正文的 `cat` | [4 组截图](images/table-multicursor/gl-mixed-1.png) | [4 组截图](images/table-multicursor/gl-mixed-2.png) |
| 表前、表内、表后，共 4 处 | 从 `Bravo` 行的 `cat` 连按三次 `gl`，越过文末后从文首继续匹配 | [4 组截图](images/table-multicursor/gl-wrap-1.png) | [4 组截图](images/table-multicursor/gl-wrap-2.png) |

以选中的 `cat` 为例，八种操作的区别是：

| `gl` 后的按键 | 结果 |
|---|---|
| `c`，输入 `Z` / `d` | 整词替换为 `Z` / 整词删除 |
| `I` / `A`，输入 `Z` | `Zcat` / `catZ`：在**选区**开头或末尾输入 |
| `Esc i` / `Esc a`，输入 `Z` | `caZt` / `catZ`：回到多光标 Normal，此时光标在 `t` 上，在**当前字符**之前或之后输入 |
| 直接按 `i` / `a`，再键入 `z` | 仍是 Visual，原文不变。小写键等待文本对象（例如 `iw`），不是进入 Insert；`z` 不是文本对象 |

## 测试条件与原文

使用 `cargo build --locked --offline -p note` 编译当前工作树，在独立 Linux X11 虚拟显示器（Xvfb、Mesa llvmpipe）中启动 Note。用 `xdotool` 向窗口发送鼠标和键盘事件，用 `xwd` 抓取窗口。使用独立配置、启用 Vim，关闭光标闪烁以便截图；未使用日常文档。截图不是 headless 测试合成图。本次未在 macOS、Windows、原生 Wayland 或中文输入法下复测。

```markdown
Outside north cat red red

| Name | Tag |
| --- | --- |
| Alpha | cat blue |
| Bravo | cat blue |
| Delta | end |

Outside south cat
```
