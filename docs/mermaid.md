# Mermaid 图表

在 Markdown 中使用
闭合的顶层 ` ```mermaid ` 或 `~~~mermaid` 围栏。图表类型直接由 Merman 识别，
包括围栏内以 YAML 元数据、注释或指令开头的图表。除流程图、时序图、类图、状态图、
ER 图和饼图外，还可使用甘特图、思维导图、C4、Git 分支图、时间线和 XY 图等，
见[示例文档](../tests/fixtures/mermaid.md)。整篇笔记[导出为 PDF](markdown-editing.md#导出为-pdf)
时使用同一渲染引擎和浅色主题；无法渲染的图保留源码。
嵌套在引用或列表中的图、围栏缩放参数、图内链接和单独导出图表不受支持。

悬停预览可编辑或展开。编辑时显示普通代码块，光标离开后后台重新渲染；
等待期间可保留同一图的上次预览。展开时和 Markdown 图片一样覆盖整个 Note 窗口内容区，
包括标题栏、文件树、标签栏和状态栏。展开后可用滚轮或 `+` / `−` 缩放、拖动平移，
`0` 适应窗口，`1` 显示 100%，`Esc` 关闭，最大缩放为 800%。
预览随主题更新，在正文中按可用宽度及 480px 高度上限缩放。
渲染失败可用编辑按钮返回源码；未闭合、超提取限制的块按普通代码处理。
渲染不需要浏览器、Node.js 或在线服务，也不保证与 Mermaid.js 的所有语法和布局一致。

渲染配置参考 [Zed `b30d015` 的原始渲染模块](https://github.com/zed-industries/zed/tree/b30d01564ebc2dc6bdd6811d83fbe847e53d4289/crates/mermaid_render)。

## 渲染配置

Note 使用 `merman 0.12.2`，启用 `all-diagrams`、`svg`、`layout-cytoscape` 和
`layout-dagre`，使用 `resvg 0.46.0` 栅格化。请保留锁文件中的 Merman 子库版本。
使用经典布局，流程图和状态图的默认换行宽度为 200px，不设节点最小宽度。
文字宽度由 `usvg` 使用与预览相同的字体库测量，单次渲染按文本和字体样式缓存宽度，
测量超出工作量预算时取消渲染。`SvgPipeline::resvg_safe()` 将 HTML 标签转换为原生 SVG 文字。
不启用外部 SVG 图像资源加载。

单块提取仍受 16KiB 字节上限保护，但不限制源码行数：多行类成员和空行不等于
高图形复杂度。模型上限为 512 项、嵌套深度 32、布局工作量 1,000,000；
SVG 上限 2 MiB，预览栅格最长边 1600px。清空或淘汰缓存条目时会通知对应任务取消；
Merman 在检查点响应取消，不能强制中止正在执行的操作。
每个编辑器优先渲染可见图，也会沿滚动方向提前约一屏准备预览，按内容和主题缓存最多 8 项。
新请求无需固定等待。渲染与图片、公式共用额度：每编辑器最多 4 个、进程最多 16 个。
展开视图也使用同一额度，缩放或改尺寸时复用 SVG 提高清晰度，最长边为 3200px，不重复 Mermaid 布局。

预览和展开视图使用当前主题的代码块背景。通过 Merman 原生 Theme v2 设置文字、
连线、标签底色及数据系列颜色，并自动修正低对比度配色。流程图等按节点循环使用强调色，
C4 等按元素含义配色。图表类型的识别与这些配色选项无关。
One Dark 对齐 Zed；浅色主题为 One Light。
Mermaid 和图片共用悬停控件，不为控件预留独立行。
Mermaid 的控件叠加在整个背景块右上角；图片预览不绘制背景，控件叠加在实际图片右上角。
左边为 Zed `code.svg`（`</>`）编辑图标，右边为 `maximize.svg` 双箭头展开图标，
两者都是 16px SVG、1.2px 描边。内嵌白板或画框的右侧按钮则跳转到原白板。
按钮通常为 20px 正方形、间距 4px、圆角 4px，
距各自定位区域的上边缘和右边缘均为 6px；极小预览按比例缩小控件以保持在定位区域内。
仅悬停预览时显示。Mermaid 控件默认透明；图片按钮组使用不透明主题底色的圆角底板、
细边框和轻微阴影，与任意图片颜色隔离。鼠标停在按钮上会提示其操作：
编辑 Mermaid 源码、编辑链接、放大预览或打开原白板。
控件显示隐藏不改变布局。编辑时 Mermaid 默认显示为代码块，图片默认在预览上方显示原始引用。
可在[设置](settings.md#preview-editing)中为两类元素分别调整显示方式，并配置共用的编辑触发方式。
编辑会话跟随源码行变化；文本光标离开编辑范围后恢复纯预览。
图片与 Mermaid 共用展开查看器及缩放、平移和模态输入隔离逻辑；
只有 Mermaid 使用 SVG 后台重新栅格化，图片沿用已加载的有界栅格。
展开视图内的按钮仍在悬停面板时显示。图标统一使用 `ui::Icon`，
来源见 [ui 说明](../crates/ui/README.md)，许可见 [LICENSES](../crates/ui/assets/icons/LICENSES)。
切换主题时不复用旧主题的预览回退图像。

## 资源层边界

`media` 管理图片加载、Mermaid 预览缓存、后台任务票据、图片附件及共享图像回收；
`mermaid` 继续负责不依赖 GPUI 的渲染引擎。editor 通过请求/完成接口使用缓存，
不再直接读写缓存条目。普通图片和查看器图像的回收不再借用 Mermaid 缓存。

预览悬停控件和独立 GPUI 查看器也由 `media` 提供；查看器管理缩放、平移、
工具栏和模态输入，通过关闭事件通知宿主。编辑器负责后台调度、行高更新、
文档投影、编辑事务、查看器创建/移除与焦点恢复，不直接访问查看器内部状态。
查看器细节渲染票据同时校验会话与矢量来源，关闭后重开或更换主题不会接收旧结果。
缓存淘汰或清空后，同路径/同内容重新进入缓存时，旧任务不能覆盖新条目；
清空缓存不会提前释放仍在运行的任务额度。
详细生命周期契约见 [media crate](../crates/media/README.md)。

## 可复现对照

```sh
python3 scripts/compare_mermaid_reference.py
# Explicitly allow per-channel 1/255 rounding differences from floating-point color conversion.
python3 scripts/compare_mermaid_reference.py --channel-tolerance 1
```

首次准备需要网络获取固定版本的 Zed 原始渲染模块和图表示例，之后 Cargo 离线运行。
该模块为 GPL-3.0 代码，仅存入 `target/mermaid-reference` 验证目录，
保留许可证，不编入 Note 应用。应用中的 SVG 样式适配是独立实现。
验证脚本需要 Pillow；生成两侧 SVG、PNG、差分图片和 `report.json`。

两侧使用相同字体、resvg 和 2 倍栅格化参数。此脚本显式传入 Zed 背景以验证引擎；
应用按产品要求使用代码块背景，不要求应用背景与 Zed 截图一致。
这是原始渲染模块的离线输出对照，
不是 Zed 整个窗口的截图对照。除原有 12 个样例外，还会读取上游 Gallery 的 38 个样例。
为消除 SVG ID 引入的随机差异，对照时给 Cynefin 的两侧输入设置相同的随机种子。
在 Linux 上，脚本通过临时 Fontconfig 配置让参考渲染器也能找到随附的字重和斜体。
结果不代表所有 Mermaid 语法、所有主题、所有平台字体回退均完全一致。

## 字体来源和许可

`crates/mermaid/assets/IBMPlexSans-*.ttf` 的 Regular、Italic、SemiBold、
SemiBoldItalic 来自 Zed `96a1b1b` 中的 IBM Plex 字体资产。
字体版权属于 IBM，按 SIL Open Font License 1.1 分发，许可证随附于
`crates/mermaid/assets/OFL.txt`。
`scripts/vendor_mermaid_fonts.py` 固定下载版本并验证 SHA-256；
正常构建无需下载字体。中文等缺失字形继续使用系统字体回退。
