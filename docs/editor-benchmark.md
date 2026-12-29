# 大文件编辑器 benchmark

通过[统一入口](benchmarks.md)运行：`cargo bench --locked -p benchmarks -- editor native`。
下文保留各驱动的独立复现方式和性能指标定义。

## 验收口径

“100MiB 能打开”不是“100MiB 所有操作都流畅且渲染正确”。本基准分别记录：

| 指标 | 边界 |
| --- | --- |
| `first_visible_ms` | 原生模式从启动文档加载到首次非空编辑区 CPU 绘制完成；大文件等待权威分析，不把加载提示当作首屏；headless 模式不含文件 I/O |
| `initial_semantic_ms` | 当前视口首次获得完整文档版本的权威块上下文；不是 GPU 呈现时间 |
| `dispatch_ms` | 编辑器滚动/编辑方法的同步执行时间 |
| `surface_cpu_ms` | 文本投影、布局、编辑区绘制命令生成的 CPU 时间 |
| `dispatch_to_paint_ms` | 操作派发到第一轮编辑区 CPU 绘制完成，包含帧调度等待；不含 OS 输入传输和 GPU/compositor 呈现确认 |
| `measure_passes` | 一次采样期间的编辑区测量轮数 |
| `context_ms` / `table_width_ms` / `table_layout_ms` | 编辑区内的块上下文、表格选择/列宽、单元格投影/排版阶段，已包含在 `surface_cpu_ms` 中，不应再相加 |
| `semantic_errors` | 与生成器的独立块范围清单相比，代码/表格/列表/正文投影不匹配的绘制项数 |
| `linux_memory` | `/proc/self/status` 的进程峰值 RSS 和结束时 RSS；不是整个系统的内存使用 |

每个操作保存原始样本及 p50/p95/p99/max（nearest-rank）。不丢弃慢帧，
不把代码块/表格显示成普通文本的帧算作正确，也不伪造后台分析结果。
首次访问、反向滚动、同帧多次滚动、大位移和编辑分组统计。

默认门禁：CPU（同一样本的 dispatch + surface）p95 ≤ 16.7ms；
首次可见和权威块上下文就绪各 ≤ 1000ms；所有操作完成，正确性错误为零。
这些是待达到的目标，不是已经通过的承诺。门禁参数可以显式修改，
但改变预算后不能声称通过了原预算。

## 确定性组合样本

```sh
python3 scripts/editor_benchmark_fixture.py target/performance/mixed-100.md --mib 100
python3 scripts/editor_benchmark_fixture.py target/performance/mixed-wide.md --mib 100 --columns 64
python3 scripts/editor_benchmark_fixture.py target/performance/mixed-unique.md --mib 100 --columns 64 --unique-cells
```

生成器按完整块写入，因此文件至少 100MiB，略大于目标，不在中间截断围栏或表格。
另外生成 `.md.json`，记录 SHA-256、字节数、行数、所有块范围和测试位置。
生成器拒绝覆盖已有样本。不要提交这份 100MiB 文件。

每个重复组包含：

- 20,000 行 Rust 代码块，包含中文、竖线和字面 Markdown 标记；
- 3,000 行嵌套列表/任务项；
- 6,000 行 × 12 列表格，包含中文和行内格式；
- 多个长段落，触发软换行；
- 40 组短列表、短表格、100 行代码块交错。

`--columns 64` 覆盖当前最大列数及横向不可见列的行高计算；`--unique-cells`
让大表格每一行的单元格内容不同，避免只用重复文本高估排版缓存收益。
小文件对照可用 `--mib 1`，实际仍写入一个完整混合组。

在文档开头、中间、末尾的每类大块及交错块附近采样。标准 100MiB 样本
有 15 个测试位置，共 2,820 个操作样本。滚动每组 120 个样本；每类插入、
删除各 40 个样本，后者的 p99 接近最大值，不能替代更长时间的压力测试。

## 原生窗口实测

```sh
cargo build --locked --release -p editor --features benchmarks --example performance
WAYLAND_DISPLAY='' target/release/examples/performance \
  target/performance/mixed-100.md target/performance/native-100.json
python3 scripts/editor_benchmark_report.py target/performance/native-100.json --check
```

上面的环境变量选择 X11/XWayland；使用原生 Wayland 时去掉它。需要实际可用的
显示服务和 GPU。驱动创建独立窗口，不发送系统级鼠标/键盘，不读取用户会话配置，
不保存对样本的编辑。选择新的报告路径，避免覆盖前次结果。

原生驱动直接调用编辑器使用的滚动和编辑方法，通过正常 GPUI 窗口绘制，
每轮绘制后才发下一次操作。因此这是帧节奏下的闭环负载，不是无限积压事件的
开放式输入洪峰，也不等于输入到屏幕发光的测量。运行时不要同时构建或运行其它
性能测试；系统其它进程和窗口合成器仍会影响结果。

基准不修改正式应用的默认行为：仪表代码由 `benchmarks` feature 控制。

## 工作区评论交互：无窗口逐帧基准

```sh
mkdir -p target/performance
env -u DISPLAY -u WAYLAND_DISPLAY cargo bench --locked -p workspace --features benchmarks \
  --bench comment_frames -- target/performance/comments-open.json open 64 80
env -u DISPLAY -u WAYLAND_DISPLAY cargo bench --locked -p workspace --features benchmarks \
  --bench comment_frames -- target/performance/comments-closed.json closed 64 80
env -u DISPLAY -u WAYLAND_DISPLAY cargo bench --locked -p workspace --features benchmarks \
  --bench comment_frames -- target/performance/comments-inside.json open 64 80 inside
python3 scripts/comment_frame_report.py target/performance/comments-open.json target/performance/comments-closed.json target/performance/comments-inside.json
```

参数为新报告路径、`open|closed`、评论线程数（可为 0）、每类往返次数、可选的编辑位置。
默认 `outside` 在引用之外输入，`inside` 在一个已定位的引用中输入并退格，用来对照需要后台更新的情况。每次在临时目录生成
相同的约 1.19 MiB 中英文 Markdown 和真实评论文件。驱动打开完整的 `Workspace`，不恢复用户
会话。等正文、视口和所有评论定位就绪；若面板展开，还要求已实际渲染指定数量的评论卡片，
避免把一个未挂载的列表当成“零重建”。在中部预热后，交替发送左右键、上下滚轮、输入和退格。
校验每步光标或滚动位置、整轮还原的正文；不写回输入文件。

### 参考 Zed 的部分，以及不同之处

Zed 的 [`editor_render`](https://github.com/zed-industries/zed/blob/954db7a35d0bb4a94def7d26c0e6d2282707d6fd/crates/benchmarks/benches/editor_render.rs)
在测量外建好文本和窗口、聚焦编辑器，再用 `bench_renderer` 反复移动光标。
[`BenchAppContext`](https://github.com/zed-industries/gpui/blob/1d0324f0ad2f57579df13f097c7cf337ffb16bc5/crates/gpui/src/app/bench_context.rs)
使用无桌面窗口的测试平台、真实线程调度和平台字体，向 Criterion 汇总绘制与提交事件；有离屏渲染器时也可以提交场景。
这里同样用平台字体和真实视图，但用 `HeadlessAppContext` 逐步推进测试时钟，保留**每一次**绘制。
GPUI 的 `FrameTimingCollector` 现在跟随测试时钟，单次绘制期间时钟不前进。
因此基准用 `Instant` 记录 GPUI `Window::draw` 的 `profiling` 区间及内部各阶段的真实耗时。
Markdown 分析仍在真正的 worker 线程运行。
关闭光标闪烁/动画，不启用离屏 GPU，专测前台生成场景的开销，不测 OS 输入、等待垂直同步或屏幕呈现。

### JSON 口径

v2 报告的 `workload` 自带操作名称、分组、预期次数；报告工具按这份清单验证样本，无需另配。
v1 历史报告仍按原始六种操作读取。每个操作记录原始 `input_frames` 和随后推进 16 ms 虚拟时间产生的 `followup_frames`；
后者可能为零或多帧。每个元素对应一次真实 `Window::draw`，**微秒**是实时时钟，不是虚拟时间。

| 字段 | 范围 |
| --- | --- |
| `total_us` | GPUI 记录的整个窗口 draw，不含 GPU 提交或显示 |
| `build_us` | 工作区根子树创建视图元素、申请布局节点 |
| `layout_us` | 根子树申请布局结束到其 prepaint 开始，含布局求解 |
| `prepaint_us` | 工作区 prepaint，含编辑区测量、命中区域及需要重新布局的缓存视图 |
| `paint_us` | 工作区 paint，生成/复用场景绘制命令 |
| `other_us` | draw 减上述四段：窗口自身、浮层、帧收尾等，也包含微秒取整余数 |
| `dispatch_us` / `panel_builds` | 每次操作单列的输入处理时间 / 评论列表实际构造次数。若输入先触发同步 draw，dispatch 包含该帧，不要与总绘制时间相加 |
| `row_projections` | 每次操作及其后续帧期间新启动的后台排序与引用比对任务数；不是 CPU 时间。v1 未记录该项 |

分阶段输出为每帧均值，可相加；总耗时 P50/P95 从每帧原始总耗时单独计算。不同于上面的
单编辑器 `surface_cpu_ms`，也不能跟原生键入到像素变化的耗时直接互比。

后台更新评论行后的同机实测（release，每组预热后 480 次操作，其中输入/退格各 80 次）：

| 条件 | 后台评论行计算次数 | 列表重建次数 | 输入/退格触发的整帧 P95 |
| --- | ---: | ---: | ---: |
| 展开 64 条，在引用外编辑 | 0 | 0 | 1.85 ms |
| 展开 64 条，在引用内编辑 | 160 | 160 | 1.81 ms |
| 收起 64 条，在引用内编辑 | 0 | 0 | 1.80 ms |
| 空面板，在正文编辑 | 0 | 0 | 0.77 ms |

`inside` 中每次插入和退格都切换“引用已修改”标签，所以确实需要更新卡片。排序和原文比对不再阻塞输入，
但应用结果后的 160 个后续绘制帧 P95 仍为 **11.33 ms**，不能从输入帧推断整个界面都在 2 ms 内更新。

**用 perf 定位**：构建后直接运行 Cargo 显示的 `target/release/deps/comment_frames-…`
可执行文件（参数同上），避免把 Cargo、编译和链接采进来。设置 `NOTE_BENCH_WAIT=1` 时，
完成预热后会打印主线程 TID 并等回车；在另一个终端执行
`perf record -t TID -e cpu-clock:u -F 299 --call-graph dwarf,32768 -o NAME.data`，
开始采样后再按回车。用 `perf --no-pager report --stdio -i NAME.data` 查看。无 perf 权限时
不要修改全局 sysctl；使用获准的本机 perf 或只运行计时。不要用采样运行的时间代替独立测时结果。

## 无显示服务的布局回归

```sh
NOTE_BENCH_FIXTURE="$PWD/target/performance/mixed-100.md" \
NOTE_BENCH_REPORT="$PWD/target/performance/headless-100.json" \
cargo test --locked --release -p editor \
  performance::tests::mixed_large_document -- --ignored --nocapture
```

使用真实文本缓冲区、后台分析 worker、Editor 和 GPUI 测试窗口，但测试平台的
字体/渲染实现不能代表真实 GPU 性能；报告标记为 `headless-gpui`，不得与原生
报告混用。默认单元测试跳过这个 wall-clock 大文件基准。

普通回归与基准工具自身的验证：

```sh
cargo test --locked -p language -p editor --lib
python3 -m unittest discover -s scripts -p 'test_editor_benchmark*.py'
cargo fmt --all -- --check
```

### 万行多光标

逐行插入、Esc、移动和删除见 [Vim 多光标性能分析](vim-multicursor-performance.md)，覆盖千行、万行和十万行。

```sh
xvfb-run -a cargo test --locked -p editor \
  --config profile.test.package.editor.opt-level=3 \
  --config profile.test.package.language.opt-level=3 \
  --config profile.test.package.text.opt-level=3 \
  --config profile.test.package.ropey.opt-level=3 \
  multicursor_10k_lines -- --ignored --nocapture --test-threads=1
```

内存中生成固定的 10,000 行文档，等待语法索引就绪后，在源码和渲染模式分别测 `g a` 和
三个连续的单字符输入，再用三次 `Backspace` 逐个删除刚输入的字符。检查匹配数量、
编辑后的文本长度、删除是否还原原文以及一次撤销是否恢复原文。
`ga_ms`、`type_ms`、`backspace_ms` 只记录同步编辑器执行时间；不包含绘制、高亮追上最新版本的等待、
操作系统输入法或 GPU 呈现，也不是完整发行版的基准。
`l_ms`、`w_ms`、`j_ms` 分别记录 Vim Normal 模式向右、按词、向下移动所有光标的耗时；
每个键在撤销后从相同位置测三次，不计重设光标和绘制，也不等待撤销后的后台语法分析。

## 正确性和覆盖边界

- 基准检查可见布局项的块类型、源码字节范围、非空视口、有限且非负的滚动偏移，
  以及成对插入/删除后被编辑源码行恢复；样本数据不在结束时写回。
- 普通回归另外检查像素滚动距离守恒、围栏边界、软换行、折叠、字体变化、
  表格导航、编辑历史和源码映射。
- 这不是全 Markdown 兼容性证明，也不是逐像素截图金图测试。
- 编辑负载是可见行中的单字母插入/删除；没有覆盖大范围粘贴、连续换行、
  大表格结构编辑、真实输入法或操作系统输入洪峰。
- 代码块语言注入仍有 256KiB 上限；超大块保留代码块布局，但不做全块语法高亮。
- 超过结构编辑预算的大表格可以按视口渲染和输入单元格文字，但整表重排等操作
  仍受原有安全上限约束。
- 全文块解析和语义索引仍在后台运行。大文件省略巨大块的细节节点，不省略原文；
  稀疏树在编辑后重建省略范围。首次就绪、跨版本更新耗时、
  内存峰值必须单独报告，不能从低滚动 CPU 耗时推断它们也已达标。

## 分阶段定位

```sh
NOTE_BENCH_FIXTURE="$PWD/target/performance/mixed-100.md" \
  cargo test --locked --release -p language benchmark_document_stages -- --ignored --nocapture
```

此命令记录打开、块解析、语义索引及进程内存，不测编辑器帧耗时。
环境变量必须传绝对路径：Cargo 单元测试的工作目录在 crate 内，不是仓库根目录。
