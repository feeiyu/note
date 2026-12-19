# Vim 多光标性能分析

在 10 万行普通正文上用 **`vipgI`** 创建 10 万个光标，五键合计从 973.13 ms 降至 **8.15 ms**，输入从 132.46 ms 降至 **6.80 ms**，`x` 从 1567.89 ms 降至 **9.37 ms**。编辑耗时包含等待后台计算和提交。优化前后绘制中位数均小于 0.4 ms，主要收益来自减少屏外光标的重复定位、投影和逐次修改 Rope。

最后一键是 Shift+I。基准也验证了小写 `vipgi`，它停留在 Visual Line，只有一个选区。第一次 Esc 回到多光标 Normal，第二次 Esc 收起额外光标。

## 反复在行首和行尾编辑后的内存

[内存基准](../crates/editor/src/performance_vim.rs#L389) 在 10 万行上以 `vipgA` 开始，后续交替按 `I` 和 `A`，每轮逐键输入 6 个 `z` 再按 Esc。12 轮后退出多光标，执行 `ggVGd` 全删。等空文档的语法分析和后台任务完成后采样，再按 `u` 逐字核对恢复的全文，按 Ctrl+R 确认再次清空。保留 256 条历史上限，整个过程没有清空历史。

原样例为 Markdown 渲染模式下的相同文本，每行保留两个尾空格。源码对照为 10 万行变量名各异、长度不一的 C 声明。每列取 5 个独立 GPUI 测试进程的中位数，单位为 MiB。RSS 包括程序、文档、后台解析、剪贴板和分配器保留的驻留页。基准从 Linux 的 `/proc/self/status` 读取 RSS，应用将空闲内存的复用和归还交给系统分配器。

| 采样时点 | 原样例，优化前 | 原样例，优化后 | C 声明，优化后 |
|---|---:|---:|---:|
| 打开后 RSS | 61.7 | 64.8 | 47.8 |
| 第 6 轮 Esc 后 RSS | 271.5 | 133.2 | 136.7 |
| 第 12 轮 Esc 后 RSS | 453.9 | 147.2 | 155.1 |
| 全删后 RSS | 471.5 | 169.2 | 126.7 |

全删后，原样例的 RSS 范围为 163.2–177.6 MiB，C 声明为 105.0–138.7 MiB。另用原样例测量输入提交后的按键处理，五次中位数为 Esc 0.0098 ms、`h` 0.0039 ms、`l` 0.0028 ms、`0` 0.0156 ms 和 `$` 0.0049 ms。计时不包括后台压缩完成或 GPU 呈现。

- 原来每轮撤销记录都保留旧 Rope 的快照。遍布整篇的编辑会重建几乎全部文本，连续的快照很少能共享节点。另有每轮 60 万条字节变化和一次多光标选区。全删会再创建一条可撤销记录。诊断时只在测试副本中清空历史，分配器在用量由 421.1 降到 17.1 MiB，RSS 仍有约 360 MiB，说明还有空闲页未返还系统。
- [规则批次](../crates/text/src/spans.rs#L19) 只保存首条变化、间距和数量。间距或增删长度不同的批次保留每条变化。每个撤销组只在[首批编辑](../crates/editor/src/multi_cursor/lines.rs#L604)时生成选区。另测十万光标[连续追加 100 次](../crates/editor/src/performance_vim.rs#L176)，用 GNU time 的 `%M` 记录测试进程峰值 RSS，五次中位数从 343.0 降至 113.6 MiB。
- [后台压缩](../crates/text/src/archive.rs#L47) 处理已完成的历史记录。覆盖至少四分之一原文、且有至少 8192 个变化或一次覆盖至少 4 MiB 原文的编辑才会触发。Zstd 流式压缩旧文本、选区和不规则变化。压缩期间可用原记录撤销，压缩完成后撤销或重做需要同步解压。重复度低的文件会保留更多历史数据。

在下方“复现”一节的构建环境中运行。设置 `NOTE_MEMORY_ROUNDS=24` 可测试更长的编辑过程。

```sh
for i in 1 2 3 4 5; do
  env -u DISPLAY -u WAYLAND_DISPLAY taskset -c 0-5 cargo test --locked --release -p editor --lib \
    vim_multicursor_memory -- --ignored --nocapture --test-threads=1
  env -u DISPLAY -u WAYLAND_DISPLAY NOTE_MEMORY_CODE=1 taskset -c 0-5 cargo test --locked --release -p editor --lib \
    vim_multicursor_memory -- --ignored --nocapture --test-threads=1
done
```

## 关闭大文件后的内存

[关闭标签页](../crates/workspace/src/workspace.rs#L1282)时，工作区记录文件路径和视图位置，随后移除标签页。[编辑器](../crates/editor/src/lib.rs#L135)销毁时会释放文档的[撤销和重做栈](../crates/text/src/lib.rs#L21)。[解析线程](../crates/language/src/lib.rs#L574)异步退出，glibc 也可能把已释放的内存留在进程中复用。因此关页瞬间的 RSS 无法判断撤销栈是否还在。

[工作区测试](../crates/workspace/src/file_open_tests.rs#L615)打开上述 10 万行 Markdown 临时文件，完成 12 轮编辑后直接关闭标签页并放弃测试副本的修改。每次关页都断言编辑器弱引用已失效。在 Linux 上跑 3 个独立进程，每个进程连续开关 3 次。9 次关页时 RSS 中位数为 149.5 MiB，1 秒后为 112.8 MiB，范围为 110.3–174.9 MiB。1 秒是测试采样间隔，应用在关闭文件时没有安排额外的内存回收任务。

此测试使用无持久化会话的 GPUI 测试窗口，桌面程序还可能暂时保留[会话恢复快照](../crates/workspace/src/workspace.rs#L279)。

在下方“复现”一节的构建环境中运行以下命令。省略 `NOTE_CLOSE_MEMORY` 时，常规回归测试用 256 行验证编辑器释放。

```sh
env -u DISPLAY -u WAYLAND_DISPLAY NOTE_CLOSE_MEMORY=1 taskset -c 0-5 \
  cargo test --locked --release -p workspace --lib \
    --config profile.release.package.gpui.debug-assertions=true \
    --config profile.release.package.gpui-macros.debug-assertions=true \
    --config profile.release.package.editor.debug-assertions=true \
    --config profile.release.package.workspace.debug-assertions=true \
    closing_multicursor -- --nocapture --test-threads=1
```

## 行尾含两个空格的 vipgA 回归

[复现用例](../crates/editor/src/performance_vim.rs#L316) 将同一行重复 10 万次，保留每行最后两个 ASCII 空格，LF 分隔，文末无换行。在 Markdown 渲染模式执行 `vipgA`，在两个空格后追加 `z`，等待提交，再按 Esc、`h`、`l`。每轮校验全文和全部光标的最终位置。表中为五轮中位数，单位为毫秒，修复前已经包含下节的普通行尾优化。

| 操作 | 修复前 | 修复后 |
|---|---:|---:|
| 模拟五键 `vipgA` | 862.58 | 10.90 |
| 追加 `z`，含提交 | 6424.67 | 12.01 |
| Esc | 1378.27 | 0.0067 |
| `h` | 270.41 | 0.0036 |
| `l` | 272.76 | 0.0024 |

原先只要行尾有空格就会展开 10 万个光标，Esc 和移动又逐个计算显示位置。仅去掉样例的尾空格，修复前 Esc 就降到 0.0073 ms。现在[扫描正文](../crates/editor/src/multi_cursor/lines.rs#L208)时只剔除换行符，保留空格，分别记录字符数和字节数。按 Esc 后[再次进入插入模式](../crates/editor/src/multi_cursor/lines.rs#L397)也能沿用共享列。

修复后 Esc、`h`、`l` 各自的绘制中位数为 0.198、0.174、0.168 ms，单独计时。另测追加空格、逗号、中文，以及 Esc 后再按 `A` 追加，四组 Esc 中位数均小于 0.008 ms。结果仅覆盖 GPUI 测试窗口，未计入系统事件排队和 GPU 呈现。若输入尚未提交，Esc 仍可能等待后台任务。

### Normal 模式的 `0` 和 `$`

[按键基准](../crates/editor/src/performance_vim.rs#L370) 在上述 10 万行样例的 `h l` 后依次执行 `0` 和 `$`。每次按键后单独绘制，再检查全部 10 万个光标的位置和紧凑表示。以下为五轮中位数，单位为毫秒。

| 操作 | 跳转优化前 | 跳转优化后 | 优化后单次绘制 |
|---|---:|---:|---:|
| `0` | 777.41 | 0.0141 | 0.2307 |
| `$` | 384.73 | 0.0041 | 0.2143 |

[行首和行末跳转](../crates/editor/src/multi_cursor/lines.rs#L329) 只更新共享列并清除上下移动的目标列。`0` 定位到各行首字符，`$` 定位到各行最后一个字符，包含尾空格，跳过 CRLF。即使先前的 `h/l` 让短行和长行的光标停在不同列，跳转也无需遍历所有行。像 `2$` 这样的跨行命令可能合并光标，仍由通用路径处理。

## 行尾追加 vipgA

[行首和行尾对照基准](../crates/editor/src/performance_vim.rs#L218) 在 10 万行同一段落执行 `vipgA`、输入 `zy`、Esc、`h l h l`。优化前已包含第一轮 `gI` 和 RopeBuilder 改动。以下为五个独立进程的中位数（ms），输入、`h` 和 `l` 各有 10 个样本。每键等待提交，再单独计一次绘制。

| 操作 | 渲染模式，优化前 | 渲染模式，优化后 | 源码模式，优化后 |
|---|---:|---:|---:|
| 最后一键 Shift+A | 731.57 | 5.36 | 4.57 |
| 输入单字符，含提交 | 64.41 | 8.27 | 4.67 |
| Esc 回 Normal | 1071.32 | 0.0091 | 0.0090 |
| `h` | 214.87 | 0.0033 | 0.0022 |
| `l` | 218.13 | 0.0026 | 0.0018 |
| Esc 和移动后的单次绘制 | 0.373 | 0.301 | 0.350 |

- **未等待提交就按 Esc**。把 `z`、`y` 和 Esc 放进同一次 GPUI 更新，中途不绘制。计时从 Esc 开始，包含两次待处理的输入，五轮中位数 **8.30 ms**，范围 8.16–9.23 ms。跳过输入直接 Esc 则为 0.0072 ms。
- **连续追加 100 次**。每键插入 `z`、等待提交并绘制，100 次耗时的 P50 为 7.34 ms，P95 为 **9.32 ms**，最大 10.40 ms。测试调度器可在同一线程执行后台任务，未测真实窗口的事件队列和 GPU 呈现。
- **原因和处理**。过去行尾追加直接展开所有光标，Esc 逐行映射到显示字素，左右移动逐行读取正文和 Markdown 上下文。现在记录行首和不含 CRLF 的正文长度。[共享列](../crates/editor/src/multi_cursor/lines.rs#L31) 可相对行首或行尾定位。普通 Esc、`h/l` 只改共享偏移，短行先碰到边界时[按行长计算落点](../crates/editor/src/multi_cursor/lines.rs#L74)，计算量受行长上限约束。此后若需按不同列编辑，则展开独立光标。
- **编辑和校验**。[批量编辑](../crates/editor/src/multi_cursor/lines.rs#L442) 按各行实际末尾计算字节范围。追加后保持行尾定位，Normal 在末尾执行 `x` 后回退到前一个字符。[对照测试](../crates/editor/src/multi_cursor/lines.rs#L870) 覆盖不等长行、混合 LF/CRLF、中文前缀、反向移动、带次数的删除和撤销。

## 行首插入 vipgI（第一轮实测）

单位为毫秒，每项为五个独立进程的中位数。输入汇总每轮两个单字符，绘制汇总每轮 17 键。前三列是 Markdown 渲染模式，后两列分别控制选区大小和渲染模式。左右、上下分别计时。按键耗时与绘制分开。

| 操作 | 千行千光标 | 万行万光标 | 十万行十万光标 | 十万行千光标 | 十万行十万光标，源码 |
|---|---:|---:|---:|---:|---:|
| 五键 `vipgI` | 0.127 | 0.795 | 8.147 | 0.144 | 7.748 |
| 其中 `p` | 0.046 | 0.331 | 3.170 | 0.055 | 3.170 |
| 其中 `I` | 0.065 | 0.444 | 4.943 | 0.060 | 4.515 |
| 输入一个字符 | 0.103 | 0.676 | 6.803 | 0.093 | 3.993 |
| Backspace | 0.096 | 0.604 | 4.514 | 0.087 | 3.817 |
| Insert → / ← | 0.003 / 0.002 | 0.003 / 0.002 | 0.007 / 0.003 | 0.006 / 0.003 | 0.005 / 0.002 |
| Esc 回 Normal | 0.005 | 0.005 | 0.006 | 0.006 | 0.007 |
| Normal `l` / `h` | 0.003 / 0.002 | 0.003 / 0.002 | 0.004 / 0.003 | 0.004 / 0.003 | 0.003 / 0.002 |
| Normal `x` | 0.143 | 0.839 | 9.365 | 0.123 | 8.574 |
| Normal `k` / `j` | 0.014 / 0.012 | 0.018 / 0.012 | 0.094 / 0.015 | 0.026 / 0.013 | 0.070 / 0.002 |
| Esc 收起多光标 | 0.018 | 0.018 | 0.023 | 0.022 | 0.013 |
| 每键后单次绘制 | 0.294 | 0.272 | 0.289 | 0.327 | 0.306 |

十万光标下，输入、退格、`x` 的按键处理返回中位数依次为 0.007、0.012、0.007 ms。这只反映启动开销。渲染模式 `x` 五轮从 8.55 到 9.70 ms。

### 连续输入

[连续输入基准](../crates/editor/src/performance_vim.rs#L176) 在十万行的每一行行首插入 100 次 `z`。每次都等待提交并显式绘制，再发下一键，最后逐字校验全文。单次运行的 100 个样本，单位为毫秒。

| 范围 | P50 | P95 | P99 | 最大值 |
|---|---:|---:|---:|---:|
| 按键返回 | 0.009 | 0.010 | 0.016 | 0.016 |
| 等待提交在内 | 6.763 | 8.476 | 8.865 | 8.878 |
| 等待提交并绘制 | 7.069 | 8.712 | 9.134 | 9.214 |

GPUI 测试调度器可在同一测试线程运行后台任务。上述提交时间计入了任务本身的工作量，不能据此推算生产环境的 UI 线程占用。连续输入基准逐键提交，不靠把 100 个字符合成一次编辑来降低延迟。它也没有模拟系统排队、输入法、真实 GPU 呈现或语法分析完全追上编辑的时间。

## 统一光标表示和编辑提交后的复测

以下只比较本轮重构前后的版本，两版均已启用批量编辑、紧凑光标和历史压缩。在同一台机器上交替运行 16 轮，每轮交换先后顺序。表中为 GPUI 无界面测试中位数，单位为毫秒，编辑耗时包含后台准备和前台提交，绘制另计。

| 10 万行操作 | 重构前 | 重构后 |
|---|---:|---:|
| `vipgI` 后输入首字符 | 6.4232 | 6.7268 |
| 退格 | 3.6278 | 3.5830 |
| Normal 模式 `x` | 9.8562 | 9.9725 |
| `k` 在顶部合并光标 | 0.0768 | 0.0289 |
| `j` 向下平移 | 0.0216 | 0.0191 |
| 双尾空格样例 `vipgA` 后追加 | 10.8020 | 11.1513 |
| 追加提交后按 Esc | 0.0096 | 0.0097 |
| `h` / `l` | 0.0035 / 0.0025 | 0.0033 / 0.0024 |
| `0` / `$` | 0.0158 / 0.0050 | 0.0143 / 0.0042 |

顶部合并去掉了 ID 数组的复制和搬移。输入和 `x` 的中位数略高，退格略低。本轮另测两次输入都尚未提交时立即按 Esc，单次耗时 7.23 ms，包含等待两批编辑完成。

## 改动及边界

- [选段](../crates/vim/src/operation.rs#L122) 从当前位置用 Rope 行迭代器向前、向后走。[建立光标](../crates/editor/src/multi_cursor/lines.rs#L169) 顺序扫描普通正文，累计行首字节和字符偏移并记录正文长度。Markdown 选区只覆盖部分文档时还要核实语法树中的顶层段落。第一遍仍与选中行数成正比。
- [光标集合](../crates/editor/src/multi_cursor.rs#L12)在显式列表与紧凑行集合之间二选一。两者共用 [`editor_core::CursorIds`](../crates/editor_core/src/lib.rs)。紧凑模式一次预留连续 ID，按行号计算次光标 ID，保留顶部合并时幸存的 ID，省去 10 万个 `u64` 和整组展开缓存。主光标和次光标共享垂直移动目标列。[边界测试](../crates/editor/src/multi_cursor/lines.rs#L742)逐步对照两种表示的 ID、位置、目标列和粘贴顺序。
- 显式光标由 `editor_core` 归并。[事务计划](../crates/editor_core/src/transaction.rs)按源区间稳定排序，合并重叠删除；冲突替换保留排序后的首项，合并涉及主光标时保留主 ID。顺序计算新插入区间，跟踪结构编辑的原选区时按源位置二分查找，复用已算出的区间末端，不为每个端点重新扫描整批修改。
- 两种表示共用[寄存器](../crates/editor/src/multi_cursor.rs#L107)、[历史选区构建](../crates/editor_core/src/lib.rs#L161)和[提交后的状态更新](../crates/editor/src/multi_cursor.rs#L1069)。普通输入和输入法预编辑通过[同一入口](../crates/editor/src/input.rs#L23)换算 UTF-16 范围，预编辑单独处理标记和选区。
- [移动](../crates/editor/src/multi_cursor/lines.rs#L311) 更新共享列，行首的单步上下移动可平移范围或合并边界。绘制只[查询当前行](../crates/editor/src/multi_cursor/lines.rs#L291)，[刷新视口缓存](../crates/editor/src/lib.rs#L912) 通过二分跳过屏外编辑。需要独立端点的命令按需生成光标。
- [批量构建](../crates/text/src/batch.rs#L25) 在原快照上按 UTF-8 字节顺序流过 Rope 块，累计行列坐标，使用 RopeBuilder 构造受影响区间，复用前后未变部分。编辑结果按原有降序提供给历史和解析器。通用 [replace_batch](../crates/text/src/lib.rs#L160) 对稀疏编辑保留逐次修改，避免复制大片无关正文。
- [后台编辑](../crates/editor/src/multi_cursor/lines.rs#L548) 对至少 8192 个规则光标，在 GPUI 后台执行器中准备整批文本、选区及寄存器。连续 ASCII 字母和数字可合并进下一批。后台任务通过单个通道交付结果，前台回调和依赖该结果的命令[共用提交函数](../crates/editor/src/multi_cursor/lines.rs#L654)，每批只消费一次。[提交](../crates/text/src/batch.rs#L89) 校验原快照和版本，整批发布。保存、移动、撤销等依赖结果的操作可能同步等待。前台仍需维护历史、导航、评论等，当前屏和屏外内容一起生效。
- 规则路径适用于至少 256 行无缩进的普通正文，行首为 ASCII 字母、数字或常用汉字，行内及行尾可含[支持的标点和空格](../crates/editor/src/multi_cursor/lines.rs#L145)。折叠、复杂 Markdown、emoji、组合字素、输入法预编辑、跨行或需要各行分别判定编辑落点时沿用通用路径。字节坐标局限于密集编辑内部，光标历史仍用 Unicode 标量，输入法仍用 UTF-16。表中加速比不能外推到这些场景。
- [回归测试](../crates/editor/src/multi_cursor/lines.rs#L686) 覆盖 CRLF、中文和 emoji、光标 ID、寄存器、撤销重做、连续输入后立即保存，以及空格和行尾删除与普通光标路径的一致性。

## 优化前基线（4d47805）

单位为毫秒。前三列是 Markdown 渲染模式，整篇为一个段落。第四列用空行分隔首段和余文。第五列在同一份 Markdown 上打开源码模式。每个操作取 5 个独立进程的中位数，斜线两边分别计时。输入一行汇总每轮连续输入的两个单字符，共 10 个样本。绘制一行汇总每组 17 键 × 5 轮。

| 操作 | 千行千光标 | 万行万光标 | 十万行十万光标 | 十万行千光标 | 十万行十万光标，源码 |
|---|---:|---:|---:|---:|---:|
| `vipgI` 五键同步时间之和 | 8.43 | 103.33 | 973.13 | 9.40 | 149.40 |
| 其中 `p` 选段 | 0.12 | 1.15 | 12.90 | 0.14 | 13.65 |
| 其中 `I` 建光标 | 8.29 | 102.16 | 960.22 | 9.25 | 135.73 |
| Insert 输入单字符 | 1.09 | 12.12 | 132.46 | 1.23 | 135.64 |
| Backspace | 10.79 | 111.68 | 380.25 | 28.90 | 142.55 |
| Insert → / ← | 11.60 / 7.80 | 143.69 / 92.33 | 811.11 / 786.05 | 32.20 / 9.53 | 14.44 / 12.58 |
| Esc 回 Normal | 10.26 | 126.81 | 1169.71 | 11.98 | 97.57 |
| Normal `l` / `h` | 2.44 / 2.44 | 31.87 / 30.78 | 238.36 / 237.31 | 2.42 / 2.28 | 54.70 / 55.74 |
| Normal `x` | 36.68 | 228.46 | 1567.89 | 39.88 | 240.11 |
| Normal `k` / `j` | 8.92 / 3.80 | 106.91 / 44.47 | 414.04 / 387.64 | 24.89 / 4.17 | 90.75 / 91.79 |
| Esc 收起多光标 | 0.019 | 0.152 | 0.040 | 0.024 | 0.024 |
| 每键后单次绘制 | 0.32 | 0.35 | 0.36 | 0.42 | 0.39 |

- 固定十万行，把选区缩到千行，建光标从 960 ms 降到 9.25 ms，输入从 132 ms 降到 1.23 ms。光标数量是主因。相同千光标下，长文档的退格仍慢了约 18 ms，说明文档和索引状态也有影响。
- 源码模式的右移快约 56 倍，Esc 快约 12 倍，`x` 快约 6.5 倍。两种模式输入均超过 130 ms。优化 Markdown 映射能明显改善移动和删除，单靠它无法让十万次文本修改在一帧内完成。
- 以 60 Hz 的 16.7 ms 为参照，千光标的 `x` 已超预算。十万光标的 `x` 五轮范围 1352–1770 ms，该组最慢一次绘制 1.35 ms。按键顺序固定，改变内容后语法分析会异步追赶，因此不能把左右、上下的差值全部归因于方向。

### 基线的同步开销

1. **选段和创建光标。** [Paragraph](../crates/vim/src/operation.rs#L122) 逐行判空。[insert_on_selected_lines](../crates/editor/src/multi_cursor.rs#L814) 展开所有行，逐行求首个非空白位置、映射到显示位置并校验可编辑性。[install_cursors](../crates/editor/src/multi_cursor.rs#L282) 还要分配 ID、排序、合并并重建数组。普通单段的行本来已连续有序。
2. **移动。** [Insert 左右键](../crates/editor/src/multi_cursor/motion.rs#L15) 对每个光标调用 [visual_step_from](../crates/editor/src/editing.rs#L830)，投影行、从显示文本构造临时 Rope、算字素边界，再校验目标。[Normal h/l](../crates/editor/src/vim_commands.rs#L122) 已有 ASCII 快速路径，但每次命令新建的 MotionRows 仍要逐行读正文和块上下文。一行一个光标时，同一行的复用机会很少。
3. **Esc 和 x。** [模式转换](../crates/editor/src/multi_cursor.rs#L373) 对每个光标回退字素，再执行 [vim_normal_at](../crates/editor/src/multi_cursor.rs#L347)。普通行会在 rendered_caret 内投影，随后再投影以检查块光标落点。[x 的范围计算](../crates/editor/src/vim_commands.rs#L504) 先按显示字素投影，接着[复制寄存器、计划删除](../crates/editor/src/vim_commands.rs#L314)，提交后又逐个校正 Normal 落点。第二次 Esc 先清空额外光标，后续只处理主光标。
4. **输入和退格。** [退格计划](../crates/editor/src/editing.rs#L1012) 即使匹配普通正文，也要检查块上下文。[编辑事务](../crates/editor/src/multi_cursor.rs#L990) 保存选区历史、整理修改、计算新位置。本例的字母输入满足稳定批次条件，但 [replace_batch](../crates/text/src/lib.rs#L160) 在基线中逐个调用 replace_text，分别换算字符、字节和行列坐标并修改 Rope。十万光标输入一个字符就是十万次插入。另有需要跟踪原选区的分支会重复线性扫描 changes，本例普通插入不走该分支。
5. **语法和绘制。** [语法请求](../crates/language/src/lib.rs#L311) 超过 256 个增量会转为后台重建。前台仍会通过 [markdown_edit_context](../crates/editor/src/editing.rs#L125) 查询索引，缺失时按 128 行窗口同步补算。相反，[光标绘制](../crates/editor/src/surface.rs#L1888) 已按绘制行二分定位额外光标，十万光标组生成光标后只画了 15 个行项。

### 优化前 CPU 采样

另起进程只跑十万光标渲染模式。Linux perf 以 599 Hz 采集 P 核用户态 cycles，DWARF 栈 65528 字节，覆盖初始化、校验和绘制。7.25 秒内 4404 个样本，以 period 加权。前台测试线程 4309 个样本，占周期 98.23%，语言线程 1.73%，预览和启动线程合计约 0.04%。前台叶子符号中 Ropey 占 50.7%，Tree-sitter 的 ts_ 函数占 15.9%，分配释放约 6.8%，内存复制和填充约 3.1%，其余约 23.5%。全进程最高的三个叶子是 get_chunk_at_line_break、Rope::line 和 ts_node_start_point。

按单调时钟对齐测试输出、扣除绘制后近似分组，输入的 Ropey 叶子占 61.5%，`x` 占 60.3%，`h/l` 的 Tree-sitter 叶子占 29.6%。输出调度可能导致边界偏差。0.3% 的样本叶子未知，40.8% 的栈含未知帧，故采用叶子自耗时和模式对照，未从残缺调用栈推算某个上层函数的精确占比。

## 复现

Intel Core Ultra 7 265H，Linux，Rust 1.100.0，限制在 CPU 0–5 的 P 核。为保留符号和缩短构建时间，使用优化测试构建，关闭 LTO，16 个 codegen units。与发行配置有差异。

```sh
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
export CARGO_PROFILE_RELEASE_STRIP=none
cargo test --locked --release -p editor --lib --no-run
for i in 1 2 3 4 5; do
  env -u DISPLAY -u WAYLAND_DISPLAY taskset -c 0-5 cargo test --locked --release -p editor --lib \
    vim_multicursor_paragraph -- --ignored --nocapture --test-threads=1
  env -u DISPLAY -u WAYLAND_DISPLAY taskset -c 0-5 cargo test --locked --release -p editor --lib \
    vim_multicursor_line_edges -- --ignored --nocapture --test-threads=1
  env -u DISPLAY -u WAYLAND_DISPLAY NOTE_APPEND_CASE=sample taskset -c 0-5 cargo test --locked --release -p editor --lib \
    vim_multicursor_append_edits -- --ignored --nocapture --test-threads=1
done
env -u DISPLAY -u WAYLAND_DISPLAY NOTE_EDGE=append taskset -c 0-5 cargo test --locked --release -p editor --lib \
  vim_multicursor_typing -- --ignored --nocapture --test-threads=1
env -u DISPLAY -u WAYLAND_DISPLAY taskset -c 0-5 cargo test --locked --release -p editor --lib \
  vim_multicursor_typing -- --ignored --nocapture --test-threads=1
```

[按键基准](../crates/editor/src/performance_vim.rs#L77) 每行使用 `alpha beta gamma delta`，LF 分隔，末尾无换行。900 × 500 的 GPUI 测试窗口等待初次索引就绪。计时从 key_down 开始，输入含 replace_text_in_range。每键校验模式、光标数、位置和绘制未触发全量展开，编辑后校验全文。`z`、`y`、退格、右、左、Esc、`l`、`h`、`x` 后正文恢复原样。`k` 使顶部两个光标合并，随后 `j` 移动剩余的 N−1 个光标。

`vim_bench` 输出用例（行数-光标数-源码模式）、操作、含提交毫秒、绘制毫秒和绘制行项数。另有 `vim_dispatch` 输出按键返回毫秒。可设置 `NOTE_VIM_CASE=100000-100000-false` 单跑一个用例。所有基准均需显式指定 `--ignored`。

### 正确性验证

普通 Release 下，优化前后的 editor 测试有相同的 39 个失败项，新增的 8 个编辑器测试均通过。单独给 GPUI、GPUI 宏及编辑器启用调试断言后，以下四个包合计 784 项通过，9 项忽略，0 项失败。性能表使用上面的普通 Release 配置。

```sh
env -u DISPLAY -u WAYLAND_DISPLAY cargo test --locked --release \
  --config profile.release.package.gpui.debug-assertions=true \
  --config profile.release.package.gpui-macros.debug-assertions=true \
  --config profile.release.package.editor.debug-assertions=true \
  -p editor -p vim -p text -p language --no-fail-fast -- --test-threads=2
```
