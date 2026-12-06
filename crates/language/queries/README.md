# Fenced-language indentation

Language names and aliases live in `../languages.json`. Both highlighting and
indentation use that file; aliases are case-insensitive and only the first word
of the fence info string is used.

Each registered grammar has an `indents.scm` file in its query directory.
Changing indentation for an existing grammar requires editing this query, not
adding a language-specific branch to the editor. These are bundled resources:
rebuild the application after changing them; they are not runtime user settings.

## Capture contract

* `@indent.start`: an opening token or completed header that requests one extra
  level when Enter follows it. Only whitespace and `@indent.comment` nodes may
  follow it before the caret. Headers such as tags and CMake commands can span
  multiple lines and trigger when their last line is completed.
* `@indent.ignore`: literals or verbatim regions. Tokens inside them cannot
  trigger indentation. A literal after an opener is real code, not a comment.
* `@indent.comment`: suppresses triggers inside the comment, while allowing the
  comment to follow an opener. The entire fenced body is parsed, so multiline
  literals and comments retain context from earlier lines.
* `@indent.header`: an opening keyword that allows a condition, name or parameters
  to follow it on its opening line (Ruby, Fish, MATLAB and SQL).
* `@indent.body`: an optional body captured in the same match as a header.
  A body that already starts before the caret prevents further header indentation.
* `@indent.end`: a closing token. A real closer already typed on the header line
  suppresses header indentation. When captured in the same match as an opener,
  an immediately following closer is moved to its own line (HTML/XML/JSX tags,
  Vue blocks and LaTeX environments). Missing recovery tokens do not count.
* `@indent.header.tab`: a Make rule header. Starts the next recipe with a literal
  Tab, independent of the configured space width. `@indent.body` prevents a new
  recipe indent after commands have already begun.
* `@indent.anchor`: establishes the base column of an opener in the same match,
  e.g. the key in YAML's `- key:`. Adds padding to that column before the new level.
* `@indent.continue`: a continuation escape. Adds one level only when the current
  line is unindented, so repeated Dockerfile continuations do not form a staircase.
* `@indent.content`, `@indent.language`, `#set! indent.language`: delegate a
  containing region to its own language. Used for HTML/Vue scripts and styles and
  Markdown source fences. Explicit Vue `lang` attributes override defaults,
  including unknown languages (which preserve indentation).
* For a captured opening `(`, `[` or `{` immediately before its matching closing
  character (allowing spaces/tabs), Enter also moves the closing character onto
  a second line at the original indentation.

Example:

```scheme
["(" "[" "{"] @indent.start
(comment) @indent.comment
(string_literal) @indent.ignore
```

Use parent-constrained captures for syntax such as Python suite colons rather
than capturing every colon (dictionary and slice colons are not suites).
Queries must also accommodate the grammar's recovery nodes for unfinished code.
Run `cargo test -p language -p editor --lib` after changing a query. The tests
compile every bundled query, validate configured names, and exercise real Enter
input in both source and rich modes.

## Adding a parser

For a genuinely new grammar, add its dependency and register it in
`src/indent.rs` and the highlighting registry in `src/code.rs`, then add its
configuration entry and query files. The generic editing algorithm does not
need another language branch.

## Bounds and fallback

Indentation preserves existing leading whitespace and uses the editor's tab
width in spaces for a new level, except Make recipes, which require a Tab.
TOML table headers, self-closing/void HTML tags, ordinary Markdown source and Diff
payloads do not automatically add a level. Diff's query is intentionally empty.
Unknown languages, unproven fence bounds, bodies larger than 64 KiB, or
exhaustion of the shared Tree-sitter parse and query work budget fall back to
preserving indentation. The budget counts progress checks, so time spent
waiting for CPU does not change the indent. Embedded parsing is limited to four
levels and shares the same budget. Query compilation is lazy per language and
outside this per-edit budget; Enter does not compile highlighting queries or
unrelated languages.

This is a small query contract inspired by Zed's separation of language data
from editing behavior, not Zed's complete indent-query dialect. It does not
yet align continuation arguments or automatically dedent after statements.
