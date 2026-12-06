# 代码块高亮与缩进

围栏语言取信息串的第一个单词，不区分 ASCII 大小写。语言选择器、高亮、缩进共用语言注册表。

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

[`language` 的代码块实现](../crates/language/src/code.rs)使用 Tree-sitter 的语法和查询。
大部分查询随语法 crate 提供，部分语言使用项目内查询；查询按需编译并在工作线程间共享，
解析器和后台缓存仍由各工作线程持有。高亮映射到当前主题；缓存可跨视口复用，
但不按单个代码块维护独立的增量语法树。

HTML 的 script/style、Vue 的 script/style/插值（包括 `ts`、`tsx`）及 Markdown 围栏内
支持的嵌套语言可以高亮。Markdown 代码块显示的是**源码**而不是再次渲染的富文本。
内嵌解析最多四层，未知语言和超过 256 KiB 的块显示为普通代码。

每种已注册语言有内置 `indents.scm`：Enter 延续或增加结构缩进，忽略注释和字符串中的结构符号；
HTML/XML/JSX/Vue 标签和 LaTeX 环境可以在光标处展开，Makefile recipe 使用真实 Tab。
YAML 列表内的键使用自己的基准列；TOML 表头、普通 Markdown 源码和 Diff 保留原缩进。
内嵌代码使用对应语言的规则。这些是换行行为，不是格式化器或自动反缩进引擎。
新增语言的约定见 [Tree-sitter 查询说明](../crates/language/queries/README.md)。
