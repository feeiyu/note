# Markdown 渲染回归

手工对比使用[同一份 Markdown 回归测试文件](../tests/fixtures/markdown-basics.md)。
使用同一文件比较 Note 和 Typora；测试字体、缩放、主题和表格竖线设置需单独记录，
不能把已有用户配置和旧二进制的结果当作当前默认行为。

## 已覆盖的规则

| 项目 | 行为 | 自动化覆盖 |
| --- | --- | --- |
| Setext 标题 | `===` / `---` 识别标题级别；非活动下划线行隐藏，进入该行时仍可编辑源码 | language 文档解析/映射测试 |
| 嵌套强调 | 粗体、斜体、链接、删除线可叠加；临时展开源码时保留未编辑内容的属性 | language 投影测试、editor 传给 shaping 的字体测试 |
| 引用式链接 | 文档级定义供正文和表格共用；未解析引用保留原文，定义保持可编辑 | language 文档上下文测试 |
| 裸 URL | 正文和表格的 HTTP/HTTPS URL 可呈现为链接，代码不参与识别 | language 投影测试 |
| HTML 行内子集 | 无属性的 `b/strong`、`i/em`、`u`、`s/del` 和 `br`；不执行 HTML，其他标签保留原文 | language 投影/安全边界测试 |
| [独立图片](images.md#html-图片和-markdown-链接图片) | 指定尺寸的 HTML 图片、响应式 HTML 图片、Markdown 链接图片，见[示例](../tests/fixtures/html-images.md) | language 单行解析、editor 布局与链接点击测试 |
| 脚注 | 编号引用及定义；Ctrl/Cmd+单击编号跳到定义或返回首次引用 | language 文档上下文测试、editor 真实布局命中测试 |
| 缩进代码块 | 消耗四列语法缩进，保留代码本身的额外缩进；不改变围栏代码的空格 | language 投影/源码映射测试 |
| 多层无序列表 | 前三层采用实心圆、空心圆、方块；三层以后沿用方块 | language 文档解析测试 |
| 列表分隔空白和同一行嵌套 | 标记后的连续空格/Tab 不作为正文或代码缩进显示；`- - - abc` 显示三级符号，保留正文和标记的源码映射 | language 投影测试、editor 实际布局测试 |
| 列表 Tab | 渲染模式下有前一个同级项时，将当前项及其缩进子项移为该项的子级；无前一个同级项时不修改正文；源码、代码和表格保留原有 Tab 行为 | editor 键盘、光标和撤销测试 |
| 嵌套引用和空引用行 | `>> 正文` 和 `> > 正文` 都显示两层竖线；一组标记只需末尾有一个普通空格。未完成的标记不吞掉；Enter 在空引用行退出一层 | language 上下文/映射测试、editor 布局及 Enter/撤销测试 |
| 标题层次 | H1–H6 采用正文的 2、1.8、1.6、1.4、1.2、1 倍字号；H1/H2 分隔线、H6 弱化颜色 | settings 字号/行高测试，实机查看 |
| 独立公式块 | 顶层单行或多行 `$$...$$` 居中；可点击编辑，失败保留源码 | language 范围测试、media SVG 渲染测试、editor 交互测试 |
| SVG 预览 | 后台有界栅格化，保留自然尺寸与透明度；禁止加载 SVG 引用的文件、网络和 data 图片 | media 解码、尺寸、透明度和外部资源拒绝测试 |

## 验证边界

- Headless GPUI 可验证传给字体 shaping 的粗体/斜体属性、布局、命中和光标，
  不能证明真实平台字体回退后的字形像素正确。中文字体缺少斜体字面时，
  当前 GPUI 的回退仍可能显示直立字形；没有声称实现了浏览器式合成斜体。
- 表格继续遵循内容自适应宽度，不强制撑满。竖线和交替底色服从
  `table_vertical_borders` 设置；默认开启，不能覆盖用户显式关闭的选择。
- 正文字体继续使用用户设置，默认 `DejaVu Sans`；代码使用独立等宽字体。
  不迁移或重写已有用户配置，不要求不同系统达到像素级相同。
- HTML 支持不是浏览器引擎；SVG 不加载外部资源。脚注保持源码顺序，不重排到文末。

```sh
cargo test --locked --workspace
cargo fmt --all -- --check
cargo build --locked -p note
target/debug/note tests/fixtures/markdown-basics.md
```
