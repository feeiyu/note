# 主题与覆盖配置

在 **设置 → 外观** 中，先选 **主题**，再选 **主题模式**（浅色、深色或跟随系统）。
两项独立保存，切换主题不会改变模式。所有窗口立即使用新配色，不改写 Markdown、不清空撤销历史。
跟随系统使用 GPUI 报告的深浅色外观，实时变化通知取决于桌面环境和平台后端。

| 内置主题 | 浅色 / 深色编辑背景 | 配置文件 |
| --- | --- | --- |
| One（默认） | `#ffffff` / `#282c33` | [one.json](../assets/themes/one.json) |
| Ayu | `#fcfcfc` / `#0d1016` | [ayu.json](../assets/themes/ayu.json) |
| Gruvbox | `#fbf1c7` / `#282828` | [gruvbox.json](../assets/themes/gruvbox.json) |

首次启动引导提供上述三套主题。Ayu 和 Gruvbox 参考 [Zed 的标准浅色和深色配色](https://github.com/zed-industries/zed/tree/aed37547d8543000494fb69101c05daec5891068/assets/themes)，
按 Note 的面板、Markdown 组件和文字对比度调整。每套主题一个 JSON 文件，随应用编译打包。

例如，在 `settings.json` 中选择 Gruvbox 并跟随系统：

```json
{
  "theme_family": "Gruvbox",
  "theme": "system"
}
```

## 添加自定义主题

1. 进入 **设置 → 外观 → 主题**，点击 **打开主题文件夹**。Note 会自动创建并打开当前版本的目录，悬停可查看完整路径。
2. 将自定义主题保存为该目录下的 `.json` 文件，每个文件包含一套浅色和深色配置。
3. 重启 Note，在 **设置 → 外观 → 主题** 中按文件里的 `name` 选择。修改主题文件后也需重启。

| 版本 | Linux / macOS 默认目录 | Windows 目录 |
| --- | --- | --- |
| 正式版 | `~/.config/note/themes/` | `%APPDATA%\note\themes\` |
| Preview | `~/.config/note-preview/themes/` | `%APPDATA%\note-preview\themes\` |
| Dev（默认源码构建） | `~/.config/note-dev/themes/` | `%APPDATA%\note-dev\themes\` |

Linux / macOS 如果设置了绝对路径 `XDG_CONFIG_HOME`，用它代替 `~/.config`。
可以复制内置文件再改名，也可以只写希望修改的字段。例如 `themes/forest.json`：

```json
{
  "name": "Forest",
  "light": {
    "background": "#f5faf6",
    "accent": "#21734a"
  },
  "dark": {
    "background": "#192d20",
    "accent": "#8ed2ad",
    "syntax": { "keyword": { "color": "#eba8cc" } },
    "markdown": { "quote_padding": 12 }
  }
}
```

`name`、`light`、`dark` 都必填，后两项可以是 `{}`，字段与下文的 `theme_overrides` 相同。
未填写的字段继承 One 对应模式的原始值，不继承对 One 的个人修改。
最后应用 `settings.json` 里的 `theme_overrides["Forest Light"]` 或 `theme_overrides["Forest Dark"]`。
主题排版页的重置操作恢复到主题文件指定的排版，不修改主题文件。

只读取 `themes` 目录第一层的 JSON 文件。名称区分大小写，内置主题优先，同名用户主题按文件名排序取首个有效文件。
解析或校验失败的文件会跳过并输出诊断，不影响其他设置。所选主题不可用时暂用 One 的相应模式，
保留原来的 `theme_family`，修复文件并重启即可恢复。

## One Light

默认主题为 **One Light**（原 GitHub Markdown）。旧设置没有 `theme_family` 时使用 One。
Note Light 已移除；旧 `"light"` 和 `"github_markdown"` 设置均解析为 One Light。
旧 `GitHub Markdown` 命名覆盖迁移到 `One Light`，已有新名称覆盖优先；
旧 `Note Light` 覆盖保留在文件中但不应用于 One Light。迁移在下次正常保存设置时写入。

配色与间距参考 [github-markdown-css 的浅色样式](https://github.com/sindresorhus/github-markdown-css/blob/main/github-markdown-light.css)：

| 参数 | One Light |
| --- | --- |
| 背景 / 正文 | `#ffffff` / `#1f2328` |
| 标签栏 / 标题栏 | `#eaeef2` / `#f6f8fa` |
| 链接与强调色 | `#0969da` |
| 代码块背景 / 边框 | `#f6f8fa` / `#d1d9e0` |
| 关键字 / 函数 / 字符串 | `#cf222e` / `#6639ba` / `#0a3069` |
| 正文 / 代码最小行高 | 24 / 21px；标题继承正文下限，按标题字号自动撑高 |
| 引用文本间距 / 边框宽度 | 16 / 4px |
| 代码块左右内边距 / 上下内边距 / 上下外边距 | 16 / 16 / 16px |

通过 `theme_overrides["One Light"]` 覆盖，不影响其他主题。例如：

```json
{
  "theme": "light",
  "theme_overrides": {
    "One Light": {
      "markdown": { "quote_padding": 8, "code_line_height": 22 }
    }
  }
}
```

这是 GitHub 风格的原生主题，不是网页 CSS 的完整复刻：字体、字号仍沿用用户设置；
标题 H1–H6 的字号依次为正文的 2、1.8、1.6、1.4、1.2、1 倍，
H1/H2 下方有分隔线，H6 使用弱化文字色。块间距见下节。
引用文字仍使用正文色。表格正文的第 2、4、6… 行使用主题的 `table_alternate` 底色，
不计表头和 Markdown 分隔行；共享边框只绘制一次，宽度为 1 逻辑像素。
在 **设置 → 编辑器 → 表格竖线** 中关闭竖线时，表头和正文均不填充背景，
不显示顶部、底部外框线；表头与正文之间使用 2px 分隔线，正文行间保留 1px 横线。
没有正文行的表格不显示底部外框线。
对应全局设置为 `"table_vertical_borders": false`，默认开启，修改立即生效并持久化。
表格列宽根据渲染后的文本宽度自动分配，包含表头、中文、行内样式和显式换行；
短列保持紧凑，长列使用更多空间；整张表按内容总宽度收缩，左对齐而不强行撑满编辑区。
只有内容总宽度超出可用空间时才压缩列宽并自动换行，窗口缩放时重新计算。
每列至少 80 逻辑像素，列数过多时保留横向滚动。为保持大文件响应和滚动稳定，
超过 128 行的表格按固定位置采样（包含首尾），不随滚动改变列宽；
测量结果使用有界缓存，在文档或字体排版设置变化后失效。
代码块的复制按钮和语言入口使用浮层，不改变正文布局。语言入口位于块外右下方，
不为它预留布局空间；显示、隐藏和编辑语言都不会推动前后正文。语言入口的尺寸
不限制上下外边距 Y，也不随 Y 改变。

## 主题参数与 override

行高、引用边框、内边距和块间距属于主题，不属于全局字体偏好。设置窗口的 **主题排版**
页显示当前生效的主题名，修改控件会保存到对应主题的 `markdown` override；
恢复默认只重置当前主题的 Markdown 覆盖，不改变字体、颜色及另一主题。

采用 [Zed theme_overrides](https://zed.dev/docs/themes#theme-overrides) 的命名主题局部覆盖规则：
先选择基础主题，再只覆盖指定字段，未指定或 `null` 的字段沿用基础主题。
深浅主题独立，`theme: "system"` 时应用系统当前对应主题的 override。
每次从基础主题重新合并，删除覆盖后不会残留旧值。
参考实现为项目锁定的 Zed `aed37547d8543000494fb69101c05daec5891068`
中 `crates/theme_settings/src/settings.rs` 的 `apply_theme_overrides` / `modify_theme`。

```json
{
  "theme": "dark",
  "theme_overrides": {
    "One Dark": {
      "quote": "#2f343e",
      "quote_border": "#74ade8",
      "code_block": "#1e2229",
      "syntax": {
        "comment": { "color": "#878e98" }
      },
      "markdown": {
        "line_height": 34,
        "code_line_height": 22,
        "heading_line_height": 36,
        "list_line_height": 28,
        "quote_line_height": 28,
        "table_line_height": 28,
        "quote_padding": 8,
        "quote_border_width": 3,
        "code_padding": 12,
        "code_vertical_padding": 12,
        "code_margin": 16,
        "paragraph_margin": 8,
        "heading_margin": 20
      }
    },
    "One Light": {
      "markdown": { "quote_padding": 6 }
    }
  }
}
```

### Markdown 主题参数

One Light 和 One Dark 共用行高默认值。下表的引用边框和内边距默认值适用于 One Dark；
One Light 的对应值见上节。单位均为逻辑像素。

| `markdown` 字段 | 默认值 | 范围和效果 |
| --- | --- | --- |
| `line_height` | 24 | 正文最小行高，16–96 |
| `code_line_height` | 21 | 代码块、源码最小行高，16–96 |
| `heading_line_height` | 继承正文 | 标题最小行高，16–96 |
| `list_line_height` | 继承正文 | 列表及任务列表最小行高，16–96 |
| `quote_line_height` | 继承正文 | 引用及提示块最小行高，16–96；内部标题、列表、代码用各自规则 |
| `table_line_height` | 继承正文 | 单元格最小行高，16–96；表格行另有上下各 4px 内边距 |
| `quote_padding` | 8 | 引用左边框内侧至文本的距离，0–64 |
| `quote_border_width` | 3 | 引用左边框宽度，1–8 |
| `code_padding` | 12 | 代码块左右内边距，0–64；左右相等 |
| `code_vertical_padding` | 12 | 代码块上下内边距 X，0–64；上下相等，按文本行框计算，与左右内边距独立 |

引用背景和第一层边框均从正文内容区左边界开始，不再向外扩展。
每层引用缩进为 `quote_border_width + quote_padding`；代码块留白在其边界内部。
`code_padding` 只控制左右；未配置 `code_vertical_padding` 时，上下内边距使用当前主题默认值，不跟随左右覆盖值。
实际行高取主题设置的最小行高与字体排版所需高度中较大的值，不额外乘字号倍率。
行内代码、链接、粗斜体跟随所在行，软换行使用同一行高；图片和 Mermaid 预览按内容尺寸确定高度。

### 所见即所得的块间距

以下是 100% 缩放的默认值，单位为逻辑像素。One Light 和 One Dark 共用同一套块间距默认值。
每项都可在 **设置 → 主题排版** 按主题覆盖，范围为 0–64。改动立即重新排版，不修改 Markdown。
Markdown 便签的预览和编辑也使用同一套块间距，并按便签字号、画布缩放换算；源码模式和纯文本便签不应用。

| `markdown` 字段 | One Light | One Dark | 作用 |
| --- | ---: | ---: | --- |
| `paragraph_margin` | 12 | 12 | 段落之间、列表项之间、段落与列表之间共用 |
| `heading_margin` | 16 | 16 | 标题与相邻块之间 |
| `quote_margin` | 12 | 12 | 整个引用或提示块与相邻块之间 |
| `quote_paragraph_margin` | 12 | 12 | 同一层引用内段落之间、列表项之间、段落与列表之间共用 |
| `table_margin` | 20 | 20 | 整张表格与相邻块之间；表头上方至少能容纳列操作手柄 |
| `code_margin` | 16 | 16 | 代码块外侧，不改变代码行高、内边距和语言控件布局 |
| `mermaid_margin` | 15 | 15 | Mermaid 整块外侧 |
| `rule_margin` | 4 | 4 | 分隔线块外侧的额外留白；横线本身占一个可停靠光标的文本行 |
| `formula_margin` | 16 | 16 | 块公式外侧 |
| `image_margin` | 12 | 12 | 独立图片或嵌入画图外侧，不改变预览内部留白 |

标题和正文相邻时即使没有源码空行也有间距。段落或列表与其它块相邻时使用该块的间距；
其它块相邻时取较大的值，不相加。已识别的顶层块之间以及列表项之间，Markdown 分隔空行
只显示为间距，不占一整行，也不接受光标。例如，正文与标题之间留不留一条源码空行，
均只显示标题块间距。单独的空段仍有正常行高，可以编辑；段内、项内和代码块内的换行不受此规则影响。
文档开头的 YAML 属性卡片与后续正文之间也只保留段落间距，不再额外显示分隔用的空行。
空行的排版只取决于源码，不取决于编辑过程。正文后接另一个已识别的块时，一条空行只显示为块间距；
有两条空行时，第一条接在正文末尾，可以编辑，第二条只显示为块间距。后面是正文、列表、标题、表格、
独立图片或代码块时都遵循这一规则。
紧接列表项的顶格正文也按段落显示间距，不需要靠空行撑开。列表后的未缩进输入行即使还没输入文字，
也预留同样的间距；缩进的项内续行则不加间距。这只影响排版，不改写源码。
引用内也遵循同一规则：只带 `> ` 的分隔行不占一整行，引用边框在间距里保持连续。
紧跟在引用正文后、无空行的无标记文本仍是引用的续行；要另起引用外的正文，中间要有不带 `>` 的空行。

所见即所得用单光标编辑普通正文时，`Enter` 新起一段，在源码中以两个换行分隔。
`Shift+Enter` 在光标处换行，Vim Normal 的 `o` 在当前源码行下方开一行并进入 Insert。
同一段已有相邻两行时，在第一行的行末按 `Shift+Enter`，会在两行之间形成段落分隔，光标落在下一行行首。
如果正文与下一块之间原有一条分隔空行，`Shift+Enter` 或 `o` 开出的续行紧跟当前段，块间距留在下一块上方。
`o` 在同一段的两行之间开行时，会在续行之后留一条分隔空行，不把分隔空行当作可编辑行。
普通正文末尾只有一个换行时不预留段距。
用了 `Enter` 新起一段后，段距已经排好，不会在输入 `-` 或空格时跳动，也不会因为光标离开就消失。
输入还未闭合的代码围栏时也保留原有行高和段距；闭合后才使用代码块的排版。
例如在 `A\n\nB` 的 A 末尾按 `Enter`，会得到 `A\n\n\n\nB`：中间是可编辑空段，两侧各有段距。
填入文字不会使后文跳动。
引用正文的 `Enter` 同样新起一段，分隔行和新输入行都带引用前缀；`Shift+Enter` 只在引用内换行。
在新建的空引用段上再按 `Enter` 或空格退出一层引用。源码模式显示每个源码空行；
列表、代码块和表格仍按各自的编辑规则处理。

### 颜色与兼容范围

#### Vim 复制高亮

Vim 的 `y` 操作（例如 `yy`、`yw`、`yiw`、可视模式选中后 `y`）
会在复制范围显示 200 毫秒的高亮，参考 Zed 的复制反馈和默认时长。
复制立即写入剪贴板，不等待高亮结束；连续复制重新计时，编辑文档后清除旧高亮。
高亮不改变选区、文档内容或撤销历史，默认保留原有文字及语法颜色。

| 主题字段 | One Dark 默认 | One Light 默认 | 格式 |
| --- | --- | --- | --- |
| `vim_yank_background` | `#74ade866` | `#0969da4d` | `#RRGGBB` 或 `#RRGGBBAA` |
| `vim_yank_foreground` | `null`，不改文字色 | `null`，不改文字色 | `#RRGGBB`；省略或 `null` 保留原色 |

例如在 `settings.json` 中配置（深浅主题独立）：

```json
{
  "theme_overrides": {
    "One Dark": {
      "vim_yank_background": "#74ade866",
      "vim_yank_foreground": "#ffffff"
    },
    "One Light": {
      "vim_yank_background": "#0969da4d",
      "vim_yank_foreground": null
    }
  }
}
```

实现参考：Zed `crates/vim/src/normal/yank.rs` 的 `copy_ranges`。
本项目还将反馈用于字符可视模式，并提供可选文字色；删除和修改操作写入寄存器时不触发复制高亮。

#### 文件列表

文件列表区分三种状态：

| 状态 | 样式 / 主题字段 |
| --- | --- |
| A：选中，列表未获得焦点 | `outline_selected` 底色，无边框 |
| B：选中且列表（含行内输入）获得焦点，或右键菜单打开 | 选中底色 + `panel_focused_border` 边框 |
| C：未选中项 hover | `outline_hover` 底色，无边框 |

边框在行内覆盖绘制，不改变行高、缩进或文字位置。可独立配置每个主题，例如：

```json
{
  "theme_overrides": {
    "One Light": { "panel_focused_border": "#0088ff" },
    "One Dark": { "panel_focused_border": "#74ade8" }
  }
}
```

Note 采用自身语义字段名，不直接导入完整 Zed 主题 JSON。
支持覆盖 `Theme` 中全部界面 RGB 角色（如 `background`、`editor_text`、`accent`、
`quote`、`quote_border`、`code_block`、`table_header`、`border`），格式为 `#RRGGBB`。
`scrim`、`selection`、`scrollbar` 支持 `#RRGGBBAA`，六位颜色视为完全不透明。
`diagram_accents` 为 8 个 RGB 颜色的数组。

`syntax.<类别>.color` 支持 `heading`、`bold`、`italic`、`string`、`keyword`、
`function`、`type`、`operator`、`property`、`constant`、`punctuation`、
`comment.doc`、`number`、`comment`、`inline_code_background`。
此处仅覆盖语法颜色，不实现 Zed 的语法字体样式覆盖。
未知字段保留但不生效；已知字段的非法值会阻止加载/保存。
持久化成功后才发布新主题，颜色与布局使用同一份已解析主题。

## One Dark 颜色映射

深色主题的正文与语法配色对齐 Zed 官方 `assets/themes/one/one.json` 中的 **One Dark**，
固定参考版本：[`a3f6ef252b6de19d22a1223952fc335253163642`](https://github.com/zed-industries/zed/blob/a3f6ef252b6de19d22a1223952fc335253163642/assets/themes/one/one.json)。
不是采用网上常见的 Atom One Dark 近似值。
标题栏和卡片外围采用 Note 的分层配色，具体见下表。

## 界面

| Note 角色 | Zed One Dark 字段 | 值 |
| --- | --- | --- |
| 正文 / 源码编辑背景 | `editor.background` | `#282c33` |
| Markdown 代码块背景 | Note 富文本背景适配 | `#1e2229` |
| 正文默认文字 | `editor.foreground` | `#acb2be` |
| 界面文字 / 次要文字 | `text` / `text.muted` | `#dce0e5` / `#a9afbc` |
| 标题栏 / 非活动标签 | 沿用调整前的标题栏颜色 | `#3b414d` |
| 卡片外围 / 底部间隔 / 状态栏 / 活动标签 | 沿用调整前的卡片间隔底色，共用同一颜色 | `#1e2229` |
| 大纲卡片 | Note 大纲卡片角色 | `#2b3038` |
| 大纲悬停 | `outline_hover` | `#363c46` |
| 大纲选中 | `outline_selected` | `#304056` |
| 边框 | `border` | `#464b57` |
| 菜单 / 弹窗 | `elevated_surface.background` | `#2f343e` |
| 悬停 / 选中菜单项 | `element.hover` / Note 选中底色 | `#363c46` / `#354e69` |
| 强调色 / 光标 | `text.accent` / `players[0].cursor` | `#74ade8` |
| 选区 | `players[0].selection` | `#74ade83d`（RGBA） |
| 滚动条 | `scrollbar.thumb.background` | `#c8ccd44c`（RGBA） |
| 源码行号 | `editor.line_number` | `#4e5a5f` |

表格、引用等 Note 富文本组件复用这些语义色：表头与引用背景用
`surface.background`，表格正文用 `editor.background`，边框用 `border`。
提示块分别使用 `info`、`warning`、`error`、`success` 等状态颜色；
IMPORTANT 使用主题的紫色。选区保持透明叠加，不预先合成为只适用于某一种背景的实色。

Markdown 代码块使用更深的独立背景 `#1e2229`，与正文 `#282c33` 和引用背景
`#2f343e` 区分。此处是为富文本块边界增加的背景适配，块内语法颜色仍沿用
One Dark；源码模式继续使用统一编辑背景。浅色代码块背景保持不变。

## 语法

| 捕获类别 | 颜色 |
| --- | --- |
| keyword | `#b477cf` |
| function / constructor | `#73ade9` |
| type / operator | `#6eb4bf` |
| string | `#a1c181` |
| number / boolean literal | `#bf956a` |
| constant | `#dfc184` |
| property | `#d07277` |
| punctuation.bracket / punctuation.delimiter | `#b2b9c6` |
| comment / comment.doc | `#5d636f` / `#878e98` |
| title / emphasis.strong / emphasis | `#d07277` / `#bf956a` / `#74ade8` |

语言层保留不同捕获类别，不能把函数、类型和关键字合并为一种颜色。
Rust/Python 官方查询使用 `constant.builtin` 标注数字及布尔字面量，
在 Note 中将其归到数字颜色，而命名常量保留独立颜色。

普通注释按上游原色显示，不再为了达到 4.5:1 对比度而单独提亮；
正文和界面常规文字仍有对比度测试。颜色常量、语法类别以及真实窗口的
背景、字体和选区合成结果都有回归检查。

## 范围

浅色主题对应配色为：标题栏/非活动标签 `#e8ecf2`，卡片外围/状态栏/活动标签
`#edf0f5`，大纲卡片 `#f5f7fa`，编辑卡片 `#ffffff`。
代码块仍使用独立语义色，不再用代码块颜色充当工作区底色。
卡片以细边线分层，不在外侧间隔投影，避免把共用底色压暗。
标签之间用竖线分隔，没有选中下划线。非活动标签和关闭按钮在悬停时各自高亮背景。
未保存的实心圆点与关闭图标共用同一个位置，切换时标签文字不会移动。
标题栏底线与标签竖线使用同一边框色；每个标签底边保持与自身背景同色。
跟随系统模式复用相应的深色或浅色配色及相同的颜色关联规则。

大纲普通章节不绘制高亮背景，透出大纲卡片底色。悬停和选中使用独立主题色；
浅色主题分别为 `#e8ecf2` 和 `#dce8fa`。选中章节在鼠标悬停时仍保留选中背景。
选中项跟随编辑光标所在行之前最近的标题（含标题行），子章节只选中子标题；
首个标题之前或无标题时不选中任何章节，文本选区以活动光标端为准。

主题颜色不改变文档内容或编辑历史；Markdown 几何参数会触发重新排版。
不宣称整套界面与 Zed 像素级相同。Note 使用的语言查询也不是 Zed 的完整查询集合。
主题选择和命名覆盖持久化到设置文件；本地主题使用 Note 的 JSON 格式，不直接加载 Zed 主题扩展。
