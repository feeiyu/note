# 代码块高亮与缩进

围栏语言取信息串的第一个单词，不区分 ASCII 大小写。语言选择器优先保留 Note 的常用名称和别名，
还支持 Syntect 语法包提供的其他语言，例如 `scala`、`nginx`、`ini`、`graphql` 和 `scss`。
补全通过名称或扩展名匹配，写入单个语言标识符。语法定义还包括内部语法和变体，不等于独立语言数量。

## 有专用换行规则的语言

以下语言和别名同时用于高亮与换行。其他语法可以高亮，Enter 保留现有行首缩进。

| 语言或格式 | 围栏标记 |
| --- | --- |
| Rust、Python、JavaScript | `rust`, `rs`；`python`, `py`；`javascript`, `js` |
| C、C++、Protobuf | `c`；`cpp`, `c++`, `cc`, `cxx`；`protobuf`, `proto` |
| Bash | `bash`, `sh`, `shell`（使用 Bash 语法） |
| JSON、YAML、TOML、XML | `json`；`yaml`, `yml`；`toml`；`xml` |
| TypeScript、TSX | `typescript`, `ts`；`tsx` |
| HTML、CSS、Vue | `html`, `htm`；`css`；`vue` |
| Go、Java、C# | `go`, `golang`；`java`；`csharp`, `cs`, `c#` |
| SQL | `sql` |
| Dockerfile、CMake、Makefile | `dockerfile`, `docker`；`cmake`；`makefile`, `make` |
| PHP、Kotlin、Swift、Dart | `php`；`kotlin`, `kt`, `kts`；`swift`；`dart` |
| Ruby、Lua | `ruby`, `rb`；`lua` |
| PowerShell、Windows Batch、Fish | `powershell`, `ps1`, `pwsh`；`batch`, `bat`, `cmd`, `dos`；`fish` |
| MATLAB | `matlab` |
| Markdown 源码、LaTeX、Diff | `markdown`, `md`；`latex`, `tex`；`diff`, `patch` |

## 实现与限制

[`language` 的代码块实现](../crates/language/src/code.rs)使用 Syntect 和 Oniguruma。
编辑器与 PDF 导出依赖的 Typst 沿用 Two-face 的 `syntect-fancy` 语法资源和无换行符模式。
Cargo 合并特性后，Syntect 5.3 优先使用 `regex-onig` 执行正则匹配。这个资源包不包含
PowerShell，因此编辑器另附[轻量语法定义](../crates/language/src/powershell.sublime-syntax)。
Markdown 正文结构和 YAML 文档属性仍由 Tree-sitter 解析。

后台工作线程共享语法库，按需编译的正则保留到进程退出，不随文档关闭而淘汰。
每个代码块独立维护逐行解析状态，跨行注释和字符串保留上下文。
编辑器将语法类别映射为 Note 的主题样式，按源码 UTF-8 字节范围缓存、裁剪到显示行。
切换主题不需要改写文档；PDF 仍由 Typst 独立着色，颜色和别名不保证完全相同。

HTML 的 script/style、Vue 的 script/style/插值（包括 `ts`、`tsx`）及 Markdown 围栏内
支持的嵌套语言可以高亮。Markdown 代码块显示的是**源码**而不是再次渲染的富文本。
Note 最多递归处理四层[嵌入区域](../crates/language/src/embedded.rs)。未知语言、超过 256 KiB
的围栏、包含超过 16 KiB 的单行或解析失败的代码块显示为普通代码。

按 Enter 时不等待后台高亮。[缩进规则](../crates/language/src/indent.rs)对最多 64 KiB 的代码块
扫描光标之前的文本，屏蔽常见注释和字符串，再判断是否处于括号、语句头、标签或环境的开头。
例如 Python 字典内的冒号不增加缩进，`if` 条件末尾的冒号会增加缩进。
HTML/XML/JSX/Vue 标签和 LaTeX 环境可以在光标处展开，Makefile recipe 使用真实 Tab。
YAML 列表内的键使用自己的基准列；TOML 表头、普通 Markdown 源码和 Diff 保留原缩进。
内嵌代码使用对应语言的规则。超过上限或不能确认围栏范围时只延续缩进。
这是词法和结构规则，不构建完整的编程语言语法树，也不自动格式化或反缩进。
