# Note 与 Excalidraw 官网绘图差异核查

## 结论与验证范围

当前 Note 是原生绘制的 Excalidraw 功能子集，不是官网编辑器的完整移植。
差异分为交互语义、场景模型能力、文件与剪贴板互操作三个层次，不能只补属性按钮。
初次核查只分析，不修改实现；下文清单保留修复前的观察，代码行号以核查基线为参考。

### 第一批修复进度

用户随后批准修复第一批：01–04、07–11。实现已补齐工具/悬停光标、上下文命中、
Enter/双击文字入口、Esc 提交、编辑中居中/折行及 Shift 线条方向约束。
05/06 及其他后续能力不在第一批范围内。

原生光标仍有一个明确差别：当前 GPUI 没有官网的四向 `move` 光标，使用十字悬停
和握手拖动。文字编辑预览与提交共用排版，软换行保持原文坐标，不增加原文换行。
具体行为矩阵及草稿、恢复、提交一致性检查见
[第一批交互回归测试](../crates/drawing_ui/src/parity_tests.rs#L1)。

第一批原生窗口复验已覆盖：四种工具光标区分、空心/带文字形状内部选择和拖动、
非中心位置双击后的居中输入、Enter 编辑、Esc 提交、长文字实时折行、一次撤销、
空白双击及 Shift 水平线。截图中的短/长文字，编辑中与提交后的文字包围框一致。
复验环境仍为隔离的 Linux X11/Xvfb + llvmpipe，不代表跨平台或真实输入法验收。

### 第二批修复进度

用户批准 05/06/20–23，明确暂不处理字体（24）。现已增加：

| 能力 | 实现与验证 |
| --- | --- |
| 垂直对齐 | 形状标签上／中／下；编辑草稿与提交一致；矩形、椭圆、菱形自动测试 |
| 路径 | 直线、曲线、拐角；多点创建、插点、移动／删除内部顶点，单次手势撤销 |
| 端点与文字 | 15 种端点选项；箭头文字编辑、沿路径移动、连线留白；预览与编辑器共用绘制 |
| 绑定与路由 | 历史和现代绑定、自连接、正交路由、固定线段、节点变更后重新连接；保存重开及资源边界测试 |
| 原生验证 | 隔离 X11 窗口打开示例，Enter 编辑、Esc 提交、保存；逐点创建折线、一次撤销 |
| 官网验证 | 将 Note 保存的 12 元素测试场景载入当前官网，调用官网保存，再用 Note 原生窗口重开、编辑和保存；编辑顶点、路径类型、端点样式、文字和垂直对齐保留，官网补充索引／版本等元数据 |
| 自动检查 | `drawing/drawing_ui/editor/workspace/media/i18n` 测试 614 项通过、1 项既有基准忽略；`note` debug 构建、相关包 Clippy `-D warnings`、格式和差异空白检查通过 |

字体和笔触兼容边界保持不变，不能直接打开带不支持字体或手绘风格的任意官网文件。
本批不是完整官网实现的逐行移植；复杂重叠节点、极短端段、连续固定段和全部基数标记
仍缺少官网端到端组合验收，不宣称逐像素一致。具体当前操作与边界以
[使用说明](excalidraw.md#文件兼容范围)为准；下方原始差异表保留为修复前基线。

| 项目 | 本轮记录 |
| --- | --- |
| 基线 | Note `26a3182`；2026-11-17 实际访问 `https://excalidraw.com/`，不是用旧版官网源码代替线上行为 |
| 编译 | `cargo build --locked -p note`，成功 |
| 运行 | `cargo run --locked -p note -- <临时场景.excalidraw>`，成功 |
| 原生交互 | Linux X11 / Xvfb 原生窗口，llvmpipe Vulkan；鼠标、键盘输入、窗口截图、保存后的 JSON 相互核对 |
| 官网交互 | Chrome headless，使用浏览器调试协议发送鼠标、键盘事件，读取实际属性面板、光标样式、文本编辑框和截图 |
| 自动测试 | `cargo test --locked -p drawing -p drawing_ui --no-fail-fast`，133 项通过，0 失败 |
| 隔离 | 使用临时场景、浏览器配置及 Note 配置/数据目录，没有修改用户现有图或个人设置 |
| 未覆盖 | Windows、macOS、原生 Wayland、真实中文输入法、触控、硬件 GPU 性能、大场景性能、实时协作端到端 |

证据等级：

- **实测**：两端执行了相关操作，Note 结果还与实现核对。
- **界面＋代码**：官网实际显示该入口/选项，Note 代码或明确的格式边界不支持；未对官网该功能做完整端到端测试。
- **代码边界**：由当前实现确认限制；不能当作两端已经完整实测。

这是本轮发现的清单，不代表官网所有组合状态和功能已经穷尽。

### 箭头连接悬停补充核查

本次另行访问当前 `https://excalidraw.com/`，用隔离 Chromium 的鼠标／键盘事件
创建元素、悬停、拖动箭头起点与终点，并核对截图和官网的连接候选状态。
Note 使用隔离 X11/Xvfb 原生窗口核对实际蓝色轮廓及连接点，不改动用户现有绘图。

| 场景／元素 | 官网实测 | Note 本次处理 |
| --- | --- | --- |
| 矩形、椭圆、菱形 | 沿自身轮廓高亮，不统一画矩形包围框 | 共用实际轮廓，包含圆角与旋转 |
| 独立文字 | 矩形外框高亮，可绑定箭头 | 提示和实际绑定一并支持，保存、移动、删除与撤销保持关系一致 |
| 普通直线／曲线箭头工具 | 本轮浏览器会话只显示附近点；用户随后明确要求以悬停元素时显示全部连接点的效果为准 | 已修正为悬停目标即显示四点，包含内部；显示与吸附距离分离，活动点蓝色 |
| 拐角箭头工具 | 四个连接点，未吸附点灰色、吸附点蓝色 | 四点提示与实际连接使用同一候选解析 |
| 已含箭头起点／终点的形状 | 仍可作为新箭头的悬停连接目标 | 不因已有绑定而排除 |
| 拖动已有箭头任一端点 | 拖起点、拖终点均高亮当前候选目标；另一端不跟着高亮 | 两端共用解析，支持改绑、移到空白及取消；Alt 优先内部绑定，Ctrl/Cmd 暂停绑定 |
| 线条、箭头本身、自由绘制笔迹 | 没有连接目标高亮 | 线条、箭头排除；不扩展笔迹模型 |
| 图片 | 图片矩形外框及连接点高亮 | 仅核查；Note 尚无绘图图片模型，本次不扩展 |
| 画框 | 边框附近可高亮；远离边框的内部不触发 | 仅核查；Note 尚无画框模型，本次不扩展 |

图片核查使用现场生成的纯色 PNG；headless 浏览器的文件选择器由内存文件句柄提供
该图片，不代表系统文件对话框验收。没有调用分享、远程协作或云保存。
Note 的候选容差仍为既有的 `10 / zoom` 场景单位，不宣称与官网所有缩放倍率下
的磁吸范围或路由算法逐像素一致。

自动回归覆盖形状／旋转／圆角／缩放／箭头类型矩阵、两端拖动、静止指针切换 Alt、
实际连接点绘制、浮动控件遮挡和清除、浅深主题、文本目标编解码及关系生命周期。
参见 [连接提示回归](../crates/drawing_ui/src/binding_tests.rs#L1)。

## 一、用户提出的六项

| 编号 | 更准确的差异描述 | 官网 | Note | 证据 / 位置 | 建议 |
| --- | --- | --- | --- | --- | --- |
| 01 | 光标应跟随工具、命中目标及手势变化，而不是“所有矩形上都显示十字” | 绘图工具是 `crosshair`；选择工具在可移动元素上是 `move`，视觉上可能像四向十字；抓手是 `grab`；未命中空心图形内部是 `auto` | 实测 V/R/H/T 工具在普通画布上的光标像素相同；只给选区控制点设置不同光标 | 实测；[selection.rs:213](../crates/drawing_ui/src/selection.rs#L213)、[lib.rs:456](../crates/drawing_ui/src/lib.rs#L456) | 补齐工具、悬停目标、拖动状态的光标规则 |
| 02 | 内部点击是否选中，取决于填充、绑定文字、选中状态 | 未选中且无文字的透明矩形，内部点击也不选中；有填充，或包含绑定文字时，内部空白可选中 | 有填充时能内部选中；透明形状即使带绑定文字，内部空白仍不能选中。点文字本身或边框可以 | 实测；[interaction.rs:174](../crates/drawing_ui/src/interaction.rs#L174)、[geometry.rs:312](../crates/drawing/src/geometry.rs#L312) | 命中规则需要场景和选择上下文，不能一律改成填满所有空心形状 |
| 03 | 双击形状插入文字：编辑中位置与提交后位置不一致 | 输入过程中就在容器中央 | 新文字从双击坐标开始，提交后才居中；不是“保存结果永远不居中” | 实测；[text_input.rs:288](../crates/drawing_ui/src/text_input.rs#L288)、[text_input.rs:138](../crates/drawing_ui/src/text_input.rs#L138)、[relations.rs:66](../crates/drawing/src/relations.rs#L66) | 编辑草稿与最终文字共用容器排版 |
| 04 | 选中形状后 Enter 添加或编辑绑定文字 | 支持 | 没有对应的非编辑态 Enter 分支，无响应 | 实测；[interaction.rs:551](../crates/drawing_ui/src/interaction.rs#L551) | 复用双击的目标选择与进入编辑逻辑 |
| 05 | 容器文字的垂直对齐 | 绑定文字显示顶部 / 中间 / 底部；独立文字只显示水平对齐 | 只有左 / 中 / 右。模型没有垂直对齐字段，格式读取强制绑定文字为 `middle`，独立文字为 `top` | 实测面板；[properties.rs:29](../crates/drawing_ui/src/properties.rs#L29)、[excalidraw.rs:228](../crates/drawing/src/excalidraw.rs#L228) | 模型、读写、布局、属性面板一起支持，不能只加按钮 |
| 06 | 箭头的路径类型 | 明确有“直箭头 / 曲线箭头 / 拐角箭头”，当前界面还提示 A 切换类型 | 只有两点直箭头，端点有无箭头不等于路径类型；普通形状的“边角”也不是箭头路由 | 界面＋代码；[element.rs:171](../crates/drawing/src/element.rs#L171)、[excalidraw.rs:251](../crates/drawing/src/excalidraw.rs#L251) | 将路径点、曲线、正交路由与端点装饰区分建模 |

### 内部命中验收矩阵

| 形状状态 | 官网 | Note |
| --- | --- | --- |
| 透明、无文字、未选中，点击远离边框的内部 | 不选中 | 不选中 |
| 非透明填充、未选中，点击内部 | 选中 | 选中 |
| 透明、带绑定文字、未选中，点击远离文字和边框的内部 | 选中 | 不选中 |
| 透明、已选中，从内部空白开始拖动 | 移动形状 | 不移动形状，进入框选路径 |

最后一行也是独立的交互缺陷，不应只修第一次点击。

## 二、新增发现：基础交互与文字

| 编号 | 差异 | 官网 / Note 对比 | 证据 / Note 位置 | 建议 |
| --- | --- | --- | --- | --- |
| 07 | Esc 退出文字编辑的含义相反 | 官网提交当前内容；Note 直接丢弃草稿，新文字消失，已有文字恢复编辑前内容 | 实测；[text_input.rs:339](../crates/drawing_ui/src/text_input.rs#L339) | 优先对齐退出编辑语义，避免用户以为文本已保留 |
| 08 | 编辑中长文字不换行 | 官网随输入按容器宽度换行并保持居中；Note 编辑中越过右边框，提交后才折行、重新定位 | 实测；[text_input.rs:263](../crates/drawing_ui/src/text_input.rs#L263)、[render.rs:106](../crates/drawing_ui/src/render.rs#L106) | 与 03 同一类问题，应共用实时布局而非两处单独补偏移 |
| 09 | 空白处双击建立独立文字 | 官网可以；Note 选择工具双击空白没有进入文字编辑，必须先切文字工具 | 实测；[interaction.rs:183](../crates/drawing_ui/src/interaction.rs#L183) | 双击入口覆盖无目标时的新建文字 |
| 10 | 已选中空心形状内部拖动 | 官网可拖；Note 仍只命中边框/文字，不复用选中区域 | 实测；[interaction.rs:198](../crates/drawing_ui/src/interaction.rs#L198) | 与 02 一起定义选择态命中策略 |
| 11 | Shift 绘制线条的角度约束 | 同样从 `(450,650)` 拖至 `(750,680)`：官网终点差为 `[300,0]`；Note 约为 `[300,30]`，没有吸附方向 | 实测；[interaction.rs:322](../crates/drawing_ui/src/interaction.rs#L322) | 区分形状等比例约束与线条/箭头角度约束 |
| 12 | Alt 拖动复制 | 官网实测新增一个矩形；Note 移动分支只做平移，不检查 Alt，也不复制 | 官网实测＋Note 代码；[interaction.rs:377](../crates/drawing_ui/src/interaction.rs#L377) | 复制关系闭包后再移动，保持文字与绑定关系 |
| 13 | 画布右键菜单 | 官网提供剪切、复制、图层、锁定、翻转、链接等上下文操作；Note 画布没有右键处理入口 | 界面＋代码；[lib.rs:456](../crates/drawing_ui/src/lib.rs#L456) | 共用已有动作，补上下文菜单，不与顶部文件菜单混淆 |
| 14 | 多选对象对齐与等距分布 | 官网实际显示水平/垂直对齐与等距分布；Note 只有分组、图层、旋转等动作。“文字对齐”不是对象对齐 | 界面＋代码；[interaction.rs:711](../crates/drawing_ui/src/interaction.rs#L711) | 新增对象级排列动作；Ctrl+Shift+方向键目前会落入移动分支而非对齐 |
| 15 | 水平、垂直翻转 | 官网右键菜单有 Shift+H / Shift+V；Note 没有翻转动作 | 界面＋代码；[interaction.rs:711](../crates/drawing_ui/src/interaction.rs#L711) | 明确文字、箭头和绑定对象的翻转语义 |
| 16 | 锁定元素 | 官网有 Ctrl+Shift+L；Note 没有元素锁定模型，读取 `locked: true` 会拒绝 | 界面＋代码；[excalidraw.rs:197](../crates/drawing/src/excalidraw.rs#L197) | 不要把“保持绘图工具”的 Q 锁与元素锁混为一谈 |
| 17 | 复制 / 粘贴样式 | 官网有 Ctrl+Alt+C / Ctrl+Alt+V；Note 没有样式剪贴板，而且当前快捷键只检查 command，可能落入普通元素复制 / 粘贴 | 界面＋代码；[interaction.rs:586](../crates/drawing_ui/src/interaction.rs#L586) | 精确匹配修饰键，再定义样式适用性 |
| 18 | 文字与形状取消绑定 | 官网右键提供“取消文本绑定”；Note 的 `unbind` 只清理箭头端点绑定，不支持将标签释放为独立文字 | 界面＋代码；[interaction.rs:732](../crates/drawing_ui/src/interaction.rs#L732) | 区分文字绑定与箭头绑定动作 |
| 19 | 文本编辑器常用词级操作 | Note 的 Ctrl+左右仍走单字素移动，Ctrl+Backspace/Delete 仍走单字素删除；编辑态双击也没有选词分支。官网使用浏览器 textarea | 代码边界，未逐项进行两端键盘验收；[text_input.rs:394](../crates/drawing_ui/src/text_input.rs#L394)、[interaction.rs:156](../crates/drawing_ui/src/interaction.rs#L156) | 单独建立原生文字编辑行为矩阵，不将系统输入框能力视为已具备 |

## 三、箭头、线条与视觉属性

| 编号 | 差异 | 官网 / Note 对比 | 证据 / Note 位置 | 建议 |
| --- | --- | --- | --- | --- |
| 20 | 多点折线与节点编辑 | 官网提示“点击创建多个点，拖动创建直线”；Note 只有起点和终点，导入超过两点直接拒绝 | 界面＋代码；[excalidraw.rs:252](../crates/drawing/src/excalidraw.rs#L252) | 和 06 一起设计路径点，不将曲线做成不可编辑外观 |
| 21 | 箭头端点装饰 | 官网至少直接提供无、开放箭头、实心三角、空心三角，以及更多选项；Note 两端各只有“无 / 开放箭头” | 界面＋代码；[element.rs:190](../crates/drawing/src/element.rs#L190)、[excalidraw.rs:269](../crates/drawing/src/excalidraw.rs#L269) | 路径类型与箭头端点分别处理 |
| 22 | 箭头上的文字标签 | 官网具有箭头标签能力；Note 文档明确列为未实现，文字绑定目标仅基础形状 | 代码与既有支持边界，未现场创建官网箭头标签；[relations.rs:186](../crates/drawing/src/relations.rs#L186)、[excalidraw.md:95](excalidraw.md#L95) | 增加连线路径上的标签布局、移动与编辑规则 |
| 23 | 绑定锚点 / 路由能力 | Note 只表示 `elementId/focus/gap`，且支持中心焦点；当前官网保存可能使用 `mode/fixedPoint`。自连接也不在 Note 支持范围 | 代码与既有支持边界，未完整重测官网锚点组合；[element.rs:161](../crates/drawing/src/element.rs#L161)、[excalidraw.md:85](excalidraw.md#L85) | 与曲线、正交路由一起明确绑定契约 |
| 24 | 字体选择、默认字体与文本宽度 | 官网显示 Hand-drawn / Normal / Code 及字体选择器，本轮新建文字保存为 `fontFamily: 5`；Note 无字体选择器，仅接受 2/3，默认 2，Linux 映射 Liberation Sans/Mono | 界面、官网保存数据＋代码；[element.rs:109](../crates/drawing/src/element.rs#L109)、[render.rs:6](../crates/drawing_ui/src/render.rs#L6) | 字体影响测量、换行和文件互操作，不只是更换图标 |
| 25 | 手绘风格与默认边角 | 官网默认矩形为手绘笔触、圆角，面板有三档线条风格；Note 默认规整笔触、直角，无粗糙度选项，仅接受 `roughness: 0` | 实测默认创建、官网保存数据＋代码；[element.rs:62](../crates/drawing/src/element.rs#L62)、[excalidraw.rs:194](../crates/drawing/src/excalidraw.rs#L194) | 区分默认值不一致与渲染能力缺失；Note 已有普通圆角功能 |
| 26 | 纹理填充 | 已支持斜线、交叉线、实心三种选择及导入导出；纹理随形状旋转，内部仍可命中；锯齿和手绘抖动未实现 | [geometry.rs](../crates/drawing/src/geometry.rs)、[excalidraw.md](excalidraw.md) | 手绘抖动仍与官网有差异 |

## 四、官网入口存在、Note 未提供的能力

这部分主要是“功能缺口”，不是已经支持的功能发生回归。
官网以下入口均在本轮实际页面中查看过；未执行 AI、远程协作或分享等会产生外部副作用的操作。

| 编号 | 功能差异 | 官网入口 / Note 现状 | Note 位置 | 建议 |
| --- | --- | --- | --- | --- |
| 27 | 自由绘制 | 官网 P/7；Note 无工具或自由线模型 | [工具枚举](../crates/drawing_ui/src/interaction.rs#L6)、[元素类型](../crates/drawing/src/element.rs#L171) | 按需扩展模型和笔迹输入 |
| 28 | 图片元素 | 官网“插入图像”/9；Note 绘图场景不支持图片，非空资源表拒绝读取。Markdown 支持图片不代表画布支持 | [excalidraw.rs:48](../crates/drawing/src/excalidraw.rs#L48) | 纳入图片资源保存、缩放与导出 |
| 29 | 橡皮 | 官网 E/0；Note 没有擦除工具，而且数字 0 执行适应画布 | [interaction.rs:685](../crates/drawing_ui/src/interaction.rs#L685) | 若追求快捷键一致，需要迁移现有 0 行为 |
| 30 | 画框 | 官网 F / 从选区创建画框；Note 无框架模型，要求 `frameId` 为空 | [excalidraw.rs:199](../crates/drawing/src/excalidraw.rs#L199) | 不要将普通矩形当成画框替代 |
| 31 | 便签 | 当前官网有 Sticky note / N；Note 无对应工具 | [interaction.rs:6](../crates/drawing_ui/src/interaction.rs#L6) | 作为独立功能评估，不套用旧版工具清单 |
| 32 | 元素链接、网页嵌入 | 官网有添加链接 / Ctrl+K 及嵌入网页；Note 元素 `link` 必须为空，也无嵌入元素 | [excalidraw.rs:199](../crates/drawing/src/excalidraw.rs#L199) | 链接与可执行网页嵌入分开评估安全边界 |
| 33 | 素材库 | 官网有素材库入口、添加选区到库；Note 无库界面 | [工具栏](../crates/drawing_ui/src/toolbar.rs#L1)、[工具枚举](../crates/drawing_ui/src/interaction.rs#L6) | 独立评估可复用元素集合 |
| 34 | 扩展绘图工具 | 官网更多工具列有激光笔、套索、Bucket fill、Draw to shape；Note 均无对应工具 | [interaction.rs:6](../crates/drawing_ui/src/interaction.rs#L6) | 与基础交互修复分开排期；本轮仅确认入口 |
| 35 | 网格、对象吸附及小地图 | 官网右键有网格、吸附至对象、吸附到中点和 Minimap；Note 没有对应画布操作。格式保留部分 grid 字段不等于实现网格绘制与吸附 | [移动/创建手势](../crates/drawing_ui/src/interaction.rs#L320)、[视口操作](../crates/drawing_ui/src/interaction.rs#L667) | 分开定义显示、对齐、路由吸附，避免一处开关多重语义 |
| 36 | 画布文字搜索、命令面板、操作帮助 | 官网菜单有 Ctrl+F、Ctrl+/、帮助及动态操作提示；Note 绘图界面没有对应入口。Markdown 的查找不是画布查找 | [键盘路由](../crates/drawing_ui/src/interaction.rs#L496)、[文件菜单](../crates/drawing_ui/src/property_panel.rs#L895) | 补画布作用域的搜索和可发现性 |
| 37 | Mermaid / AI 转换 | 官网列有 Mermaid 至 Excalidraw、文字至图表、线框图至代码；Note 的 Markdown Mermaid 渲染不是“转换为可编辑 Excalidraw 元素” | [绘图工具](../crates/drawing_ui/src/interaction.rs#L6)、[现有模块边界](excalidraw.md#L170) | 作为独立转换功能评估；未调用官网 AI |

## 五、文件、剪贴板与产品工作流

| 编号 | 差异 | 结果与影响 | 证据 / Note 位置 | 建议 |
| --- | --- | --- | --- | --- |
| 38 | 官网默认文件不能直接打开 | 官网正常创建矩形和文字，调用官网“保存为文件”序列化后，Note 原生窗口报 `unsupported elements[0].roughness: outside the supported element subset`。同一文件文字还有 `fontFamily: 5`，也是不支持的字段值 | 实测；[excalidraw.rs:194](../crates/drawing/src/excalidraw.rs#L194)、[excalidraw.rs:217](../crates/drawing/src/excalidraw.rs#L217) | 明确兼容目标；不要静默丢字段后覆盖原文件，也不要宣传任意官网图可双向编辑 |
| 39 | 官网元素剪贴板协议不同 | 捕获官网实际“拷贝”的文本载荷，`type` 是 `excalidraw/clipboard`；Note 直接用文件解码器处理粘贴，仅接受 `excalidraw`，解析失败直接返回 | 官网序列化实测＋Note 代码，未完成系统跨应用粘贴端到端；[interaction.rs:600](../crates/drawing_ui/src/interaction.rs#L600)、[excalidraw.rs:32](../crates/drawing/src/excalidraw.rs#L32) | 独立处理剪贴板信封；即使解决信封，仍需检查字体、笔触等内容兼容 |
| 40 | 普通文本/图片粘贴及粘贴位置 | Note 非文字编辑态的 Ctrl+V 只接受场景 JSON，不能把普通文字新建为文本元素，也不支持图片；场景粘贴固定将源坐标偏移 `[20,20]`，不以当前鼠标/视口定位 | 代码边界，未逐项做官网粘贴位置对比；[interaction.rs:600](../crates/drawing_ui/src/interaction.rs#L600)、[relations.rs:264](../crates/drawing/src/relations.rs#L264) | 区分元素复制、鼠标处粘贴、普通文字和资源粘贴 |
| 41 | PNG/SVG 导出、复制图片 | 官网文件菜单有导出图片，右键有复制 PNG/SVG；Note 文件菜单只有保存/另存为，没有用户可操作的画布图片导出 | 界面＋代码；[property_panel.rs:909](../crates/drawing_ui/src/property_panel.rs#L909) | 复用场景渲染，但单独定义背景、裁剪、倍率和字体策略 |
| 42 | 保存、共享与协作模式 | 官网提示浏览器本地保存，并提供分享链接、实时协作、云工作区入口；Note 是本地文件保存与会话恢复，未实现这些网页服务 | 界面＋既有文档；[excalidraw.md:140](excalidraw.md#L140) | 属于产品边界，不必为了绘图交互一致而照搬云服务 |

官网保存验证保留的是官网应用实际生成的 JSON。由于 headless 环境没有可交互的系统保存对话框，
将 `showSaveFilePicker` 替换为内存文件句柄以接收官网写出的字节，再交给 Note 打开；
没有手工修改其元素字段。剪贴板验证同样截获官网写入文本载荷，不等于已完成系统剪贴板端到端测试。

## 六、根因归纳与建议顺序

| 优先级 | 工作 | 理由 |
| --- | --- | --- |
| 第一批 | 01–04、07–11：光标、场景化命中、Enter、双击、Esc、实时文字排版、Shift 线条约束 | 高频、直接影响“画一个框写一段字”；其中 03/08、02/10 应分别按同一规则修复 |
| 第二批 | 05/06/20–24：垂直对齐、路径、箭头端点/标签/绑定、字体 | 涉及模型、渲染、交互和读写，不能只补 UI |
| 并行定义验收目标 | 38–40：官网文件与剪贴板兼容 | “文件能打开”“不会丢内容”“两端都可继续编辑”是三个不同承诺 |
| 后续功能 | 12–18、27–37、41 | 按常用工作流补齐对象编辑、工具与导出 |
| 单独产品决策 | 42 | 云协作和本地笔记整合的目标不同，不直接归类为 Bug |

建议回归测试按工具、形状类型、是否填充、是否含文字、是否已选中、是否分组、是否旋转组成状态矩阵。
目前测试通过只能证明现有子集及其既定语义一致；例如 Note 的 Esc 取消草稿本来就是已有测试认可的行为，
因此对齐官网必须同时更新行为契约和相应测试，而不是只修一个截图。

## 七、没有列为缺失、以及仍需补测的内容

| 类别 | 说明 |
| --- | --- |
| 已有能力，不能误报缺失 | 基础矩形/菱形/椭圆、两点线和箭头、水平文字对齐、普通圆角、实/虚/点线、透明度、分组/解组、层级、旋转/缩放、撤销/重做、工具保持、基础箭头绑定 |
| 独立产品能力 | Note 的多文档标签、Markdown 引用、`.excalidraw.md` 容器、文件冲突提示不需要与单页官网一模一样 |
| 尚未完成像素级对比 | 相同字体、笔触、缩放、场景与画布偏移下的全量像素差；本轮截图用于证明行为，不将默认风格差异当成渲染精度误差 |
| 尚未完成复杂关系交互 | 嵌套组内选择、重叠元素穿透、框选包含/相交规则、旋转文本编辑与输入法定位、复杂锚点、自连接、超长文本撑高 |
| 尚未完成端到端 | 系统剪贴板跨应用往返、图片资源、所有官网导出组合、浏览器文件拖放、协作与分享 |
| 未执行的构建检查 | 未做 release 构建、全工作区测试、clippy；本轮没有修改 Rust 实现 |
