use super::*;
use text::{Buffer, Rope};

struct Case {
    language: &'static str,
    source: &'static str,
    expected: &'static [(&'static str, Style)],
}

const CASES: &[Case] = &[
    Case {
        language: "json",
        source: "{\"name\": \"你好\", \"count\": 42, \"ok\": true}\n",
        expected: &[
            ("name", Style::Property),
            ("你好", Style::String),
            ("42", Style::Number),
        ],
    },
    Case {
        language: "yaml",
        source: "# comment\nname: \"你好\"\ncount: 42\n",
        expected: &[
            ("comment", Style::Comment),
            ("你好", Style::String),
            ("42", Style::Number),
        ],
    },
    Case {
        language: "toml",
        source: "# comment\nname = \"你好\"\ncount = 42\n",
        expected: &[
            ("comment", Style::Comment),
            ("你好", Style::String),
            ("42", Style::Number),
        ],
    },
    Case {
        language: "xml",
        source: "<!-- comment -->\n<item name=\"你好\">text</item>\n",
        expected: &[
            ("comment", Style::Comment),
            ("item", Style::Type),
            ("你好", Style::String),
        ],
    },
    Case {
        language: "typescript",
        source: "// comment\nconst count: number = 42;\nconst message = \"你好\";\n",
        expected: &[
            ("comment", Style::Comment),
            ("const", Style::Keyword),
            ("number", Style::Type),
            ("42", Style::Number),
            ("你好", Style::String),
        ],
    },
    Case {
        language: "tsx",
        source: "// comment\nconst count: number = 42;\nconst view = <div title=\"你好\">{count}</div>;\n",
        expected: &[
            ("const", Style::Keyword),
            ("42", Style::Number),
            ("div", Style::Type),
            ("你好", Style::String),
        ],
    },
    Case {
        language: "html",
        source: "<!-- comment -->\n<div title=\"你好\">text</div>\n<script>const count = 42;</script>\n<style>div { color: red; }</style>\n",
        expected: &[
            ("comment", Style::Comment),
            ("div", Style::Type),
            ("你好", Style::String),
            ("const", Style::Keyword),
            ("42", Style::Number),
            ("color", Style::Property),
        ],
    },
    Case {
        language: "css",
        source: "/* comment */\n.box { color: red; width: 42px; content: \"你好\"; }\n",
        expected: &[
            ("comment", Style::Comment),
            ("color", Style::Property),
            ("42", Style::Number),
            ("你好", Style::String),
        ],
    },
    Case {
        language: "vue",
        source: "<template><div title=\"你好\">{{ 42 }}</div></template>\n<script lang=\"ts\">\nconst count: number = 42;\n</script>\n<style>\ndiv { color: red; }\n</style>\n",
        expected: &[
            ("div", Style::Type),
            ("你好", Style::String),
            ("const", Style::Keyword),
            ("number", Style::Type),
            ("color", Style::Property),
            ("42", Style::Number),
        ],
    },
    Case {
        language: "go",
        source: "package main\n// comment\nfunc main() { println(\"你好\", 42) }\n",
        expected: &[
            ("package", Style::Keyword),
            ("comment", Style::Comment),
            ("main()", Style::Function),
            ("你好", Style::String),
            ("42", Style::Number),
        ],
    },
    Case {
        language: "java",
        source: "// comment\nclass Example { String message = \"你好\"; int count = 42; }\n",
        expected: &[
            ("class", Style::Keyword),
            ("comment", Style::Comment),
            ("你好", Style::String),
            ("42", Style::Number),
        ],
    },
    Case {
        language: "csharp",
        source: "// comment\nclass Example { string message = \"你好\"; int count = 42; }\n",
        expected: &[
            ("class", Style::Keyword),
            ("comment", Style::Comment),
            ("你好", Style::String),
            ("42", Style::Number),
        ],
    },
    Case {
        language: "sql",
        source: "-- comment\nSELECT '你好', 42 FROM users;\n",
        expected: &[
            ("comment", Style::Comment),
            ("SELECT", Style::Keyword),
            ("你好", Style::String),
            ("42", Style::Number),
        ],
    },
    Case {
        language: "dockerfile",
        source: "# comment\nFROM alpine:3\nENV MESSAGE=\"你好\"\nEXPOSE 42\n",
        expected: &[
            ("comment", Style::Comment),
            ("FROM", Style::Keyword),
            ("你好", Style::String),
            ("42", Style::Number),
        ],
    },
    Case {
        language: "cmake",
        source: "# comment\nset(MESSAGE \"你好\")\nif(TRUE)\n  message(STATUS \"hello\")\nendif()\n",
        expected: &[
            ("comment", Style::Comment),
            ("你好", Style::String),
            ("if", Style::Keyword),
        ],
    },
    Case {
        language: "makefile",
        source: "# comment\nMESSAGE := \"你好\"\nall:\n\techo $(MESSAGE)\n",
        expected: &[
            ("comment", Style::Comment),
            (":=", Style::Operator),
            ("MESSAGE)", Style::Constant),
        ],
    },
    Case {
        language: "php",
        source: "<?php\n// comment\nfunction greet() { return \"你好\"; }\n$count = 42;\n",
        expected: &[
            ("comment", Style::Comment),
            ("function", Style::Keyword),
            ("greet", Style::Function),
            ("你好", Style::String),
            ("42", Style::Number),
        ],
    },
    Case {
        language: "kotlin",
        source: "// comment\nfun greet(): String { val count = 42; return \"你好\" }\n",
        expected: &[
            ("comment", Style::Comment),
            ("fun", Style::Keyword),
            ("greet", Style::Function),
            ("String", Style::Type),
            ("42", Style::Number),
            ("你好", Style::String),
        ],
    },
    Case {
        language: "swift",
        source: "// comment\nfunc greet() -> String { let count = 42; return \"你好\" }\n",
        expected: &[
            ("comment", Style::Comment),
            ("func", Style::Keyword),
            ("greet", Style::Function),
            ("42", Style::Number),
            ("你好", Style::String),
        ],
    },
    Case {
        language: "dart",
        source: "// comment\nString greet() { var count = 42; return \"你好\"; }\n",
        expected: &[
            ("comment", Style::Comment),
            ("return", Style::Keyword),
            ("greet", Style::Function),
            ("42", Style::Number),
            ("你好", Style::String),
        ],
    },
    Case {
        language: "ruby",
        source: "# comment\ndef greet\n  count = 42\n  \"你好\"\nend\n",
        expected: &[
            ("comment", Style::Comment),
            ("def", Style::Keyword),
            ("greet", Style::Function),
            ("42", Style::Number),
            ("你好", Style::String),
        ],
    },
    Case {
        language: "lua",
        source: "-- comment\nlocal count = 42\nreturn \"你好\"\n",
        expected: &[
            ("comment", Style::Comment),
            ("local", Style::Keyword),
            ("42", Style::Number),
            ("你好", Style::String),
        ],
    },
    Case {
        language: "powershell",
        source: "# comment\n$count = 42\nif ($count) { Write-Host \"你好\" }\n",
        expected: &[
            ("comment", Style::Comment),
            ("if", Style::Keyword),
            ("42", Style::Number),
            ("你好", Style::String),
        ],
    },
    Case {
        language: "batch",
        source: "@echo off\r\nREM comment\r\nset message=\"你好\"\r\nif exist file.txt echo done\r\n",
        expected: &[
            ("comment", Style::Comment),
            ("echo", Style::Keyword),
            ("你好", Style::String),
            ("if", Style::Keyword),
        ],
    },
    Case {
        language: "fish",
        source: "# comment\nif test -e file\n  echo \"你好\"\nend\n",
        expected: &[
            ("comment", Style::Comment),
            ("if", Style::Keyword),
            ("你好", Style::String),
        ],
    },
    Case {
        language: "matlab",
        source: "% comment\nfunction result = greet()\nresult = \"你好\";\nvalue = 42;\nend\n",
        expected: &[
            ("comment", Style::Comment),
            ("function", Style::Keyword),
            ("greet", Style::Function),
            ("你好", Style::String),
            ("42", Style::Number),
        ],
    },
    Case {
        language: "markdown",
        source: "# Heading\n**strong** and *emphasis* and `literal`\n[link](https://example.com)\n",
        expected: &[
            ("Heading", Style::Heading),
            ("strong", Style::Bold),
            ("emphasis", Style::Italic),
            ("literal", Style::Code),
            ("https://example.com", Style::Link),
        ],
    },
    Case {
        language: "latex",
        source: "% comment\n\\documentclass{article}\n\\begin{document}\n\\section{你好}\n$x^2$\n\\end{document}\n",
        expected: &[
            ("comment", Style::Comment),
            ("\\documentclass", Style::Keyword),
            ("\\section", Style::Keyword),
            ("^", Style::Operator),
        ],
    },
    Case {
        language: "diff",
        source: "--- a/file\n+++ b/file\n@@ -1 +1 @@\n-old\n+你好\n",
        expected: &[
            ("-old", Style::Keyword),
            ("+你好", Style::String),
            ("@@", Style::Property),
        ],
    },
];

fn rows(source: &str, viewport: Viewport, highlighter: &mut Highlighter) -> Vec<RichLine> {
    let snapshot = Buffer::new(Rope::from_str(source)).snapshot();
    let tree = parse(&mut markdown_parser(), &snapshot, None);
    render_rows(&tree, &snapshot, &viewport, highlighter)
}

#[test]
fn every_added_language_has_effective_highlights_in_fenced_rows() {
    let mut failures = Vec::new();
    assert_eq!(CASES.len(), code::configs().len() - 7);
    for case in CASES {
        let source = format!("````{}\n{}````\n", case.language, case.source);
        let snapshot = Buffer::new(Rope::from_str(&source)).snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let mut highlighter = Highlighter::new();
        let rendered = render_rows(
            &tree,
            &snapshot,
            &Viewport::new(1..case.source.lines().count() + 1, 0),
            &mut highlighter,
        );
        assert!(rendered.iter().all(|r| r.code));
        // Markdown source must retain its markers rather than render as prose.
        assert_eq!(
            rendered.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            case.source.lines().collect::<Vec<_>>(),
            "{}",
            case.language
        );
        for &(token, expected) in case.expected {
            let (row, byte) = rendered
                .iter()
                .find_map(|r| r.text.find(token).map(|byte| (r, byte)))
                .unwrap();
            let actual = row
                .spans
                .iter()
                .rev()
                .find(|s| s.bytes.contains(&byte))
                .map(|s| s.style);
            if actual != Some(expected) {
                failures.push(format!(
                    "{}: {token:?}: expected {expected:?}, got {actual:?}",
                    case.language
                ));
            }
        }
        for (index, row) in rendered.iter().enumerate() {
            for span in &row.spans {
                assert!(span.bytes.end <= row.text.len());
                assert!(row.text.is_char_boundary(span.bytes.start));
                assert!(row.text.is_char_boundary(span.bytes.end));
            }
            let scrolled = render_rows(
                &tree,
                &snapshot,
                &Viewport::new(index + 1..index + 2, 0),
                &mut highlighter,
            );
            let styles = |r: &RichLine| {
                r.spans
                    .iter()
                    .map(|s| (s.bytes.clone(), s.style))
                    .collect::<Vec<_>>()
            };
            assert_eq!(styles(row), styles(&scrolled[0]), "{}", case.language);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn multiline_strings_comments_and_embedded_languages_keep_context() {
    for (language, source, token, style) in [
        (
            "typescript",
            "/* first\n中文 comment\n*/\n",
            "中文",
            Style::Comment,
        ),
        (
            "java",
            "/* first\n中文 comment\n*/\n",
            "中文",
            Style::Comment,
        ),
        (
            "toml",
            "text = \"\"\"first\n中文 string\n\"\"\"\n",
            "中文",
            Style::String,
        ),
        (
            "yaml",
            "text: |\n  first\n  中文 string\n",
            "中文",
            Style::String,
        ),
        (
            "vue",
            "<script>\nconst value = \"中文\";\n</script>\n",
            "const",
            Style::Keyword,
        ),
        (
            "vue",
            "<script lang=\"tsx\">\nconst value = <div title=\"中文\" />;\n</script>\n",
            "div",
            Style::Type,
        ),
        (
            "markdown",
            "```json\n{\"count\": 42}\n```\n",
            "42",
            Style::Number,
        ),
        (
            "php",
            "function greet() { return \"中文\"; }\n",
            "return",
            Style::Keyword,
        ),
    ] {
        let source = format!("````{language}\n{source}````\n");
        let rendered = rows(
            &source,
            Viewport::new(0..source.lines().count(), 0),
            &mut Highlighter::new(),
        );
        let (row, byte) = rendered
            .iter()
            .find_map(|r| r.text.find(token).map(|b| (r, b)))
            .unwrap();
        assert_eq!(
            row.spans
                .iter()
                .rev()
                .find(|s| s.bytes.contains(&byte))
                .map(|s| s.style),
            Some(style),
            "{language}: {token}"
        );
    }
}

#[test]
fn large_and_unknown_blocks_stay_plain() {
    for (language, body) in [
        ("json", format!("\"{}\"", "x".repeat(MAX_INJECTION_BYTES))),
        (
            "rust",
            format!("fn example() {{}}\n// {}", "x".repeat(16 * 1024)),
        ),
        ("unknown", "const count = 42;".to_owned()),
    ] {
        let source = format!("```{language}\n{body}\n```\n");
        let mut highlighter = Highlighter::new();
        let rendered = rows(&source, Viewport::new(1..2, 0), &mut highlighter);
        assert!(rendered[0].code);
        assert!(rendered[0].spans.is_empty());
    }
}

#[test]
fn extra_syntaxes_use_note_styles_and_preserve_crlf_byte_offsets() {
    let mut highlighter = code::SyntaxHighlighter::default();
    for (info, source, expected) in [
        ("Scala", "val message = \"中文\"\r\nval n = 42", "42"),
        ("ini", "[server]\r\n# 中文", "中文"),
        ("json", "[\"中文\", {\"key\":\"text\"}]", "中文"),
        ("json", "\"中文\"", "中文"),
        ("powershell", "<# comment #>\r\nWrite-Host \"中文\"", "中文"),
    ] {
        let spans = highlighter.highlight(info, source, 17);
        let expected_byte = source.find(expected).unwrap() + 17;
        let span = spans
            .iter()
            .find(|s| s.bytes.contains(&expected_byte))
            .unwrap_or_else(|| panic!("{info}: {spans:?}"));
        assert_eq!(
            span.style,
            match info {
                "Scala" => Style::Number,
                "ini" => Style::Comment,
                _ => Style::String,
            },
            "{info}"
        );
        assert!(
            spans
                .windows(2)
                .all(|pair| pair[0].bytes.end <= pair[1].bytes.start)
        );
    }
}

#[test]
fn every_completion_round_trips_to_one_syntax() {
    let mut names = std::collections::HashSet::new();
    for config in code::configs().iter().chain(code::extra_languages()) {
        let name = config.name.as_str();
        assert!(names.insert(name), "{name}");
        assert_eq!(code_language(name), Some(name));
        assert!(code_language_choices(name).contains(&name), "{name}");
        assert!(!name.contains(char::is_whitespace));
    }
    assert!(names.len() > 100);
}

#[test]
fn vue_explicit_languages_override_defaults_including_unsupported_ones() {
    for (tag, lang, body, expected_language) in [
        (
            "script",
            "ts",
            "const count: number = 42;",
            Some("typescript"),
        ),
        ("script", "tsx", "const view = <div />;", Some("tsx")),
        ("style", "css", "div { color: red; }", Some("css")),
        ("script", "coffee", "square = (x) -> x * x", Some("coffee")),
        ("style", "scss", "$color: red;", Some("scss")),
        ("script", "not-a-script", "const count = 42;", None),
        ("style", "not-a-style", "div { color: red; }", None),
    ] {
        for attribute in [format!("\"{lang}\""), lang.to_owned()] {
            let source = format!("```vue\n<{tag} lang={attribute}>\n{body}\n</{tag}>\n```\n");
            let mut highlighter = Highlighter::new();
            let rendered = rows(&source, Viewport::new(2..3, 0), &mut highlighter);
            if let Some(language) = expected_language {
                let expected = highlighter.syntax.highlight(language, body, 0);
                let styles = |spans: &[Span]| {
                    spans
                        .iter()
                        .map(|s| (s.bytes.clone(), s.style))
                        .collect::<Vec<_>>()
                };
                assert_eq!(styles(&rendered[0].spans), styles(&expected), "{source}");
                assert!(rendered[0].spans.iter().any(|s| s.style != Style::Text));
            } else {
                assert!(rendered[0].spans.is_empty());
            }
        }
    }
}
