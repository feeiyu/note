//! Bounded, query-driven indentation for fenced code.
use crate::code::code_language;
use std::{ops::Range, sync::OnceLock};
use tree_sitter::{
    Language, ParseOptions, Parser, Query, QueryCursor, QueryCursorOptions, StreamingIterator,
};

struct IndentLanguage {
    grammar: Language,
    query: Query,
}

fn indent_language(name: &str) -> Option<&'static IndentLanguage> {
    macro_rules! language {
        ($name:literal, $grammar:expr) => {{
            static LANGUAGE: OnceLock<IndentLanguage> = OnceLock::new();
            LANGUAGE.get_or_init(|| {
                let grammar: Language = $grammar.into();
                let query = Query::new(
                    &grammar,
                    include_str!(concat!("../queries/", $name, "/indents.scm")),
                )
                .expect(concat!("valid indent query: ", $name));
                IndentLanguage { grammar, query }
            })
        }};
    }
    Some(match name {
        "rust" => language!("rust", tree_sitter_rust::LANGUAGE),
        "python" => language!("python", tree_sitter_python::LANGUAGE),
        "javascript" => language!("javascript", tree_sitter_javascript::LANGUAGE),
        "c" => language!("c", tree_sitter_c::LANGUAGE),
        "cpp" => language!("cpp", tree_sitter_cpp::LANGUAGE),
        "protobuf" => language!("protobuf", tree_sitter_proto::LANGUAGE),
        "bash" => language!("bash", tree_sitter_bash::LANGUAGE),
        "json" => language!("json", tree_sitter_json::LANGUAGE),
        "yaml" => language!("yaml", tree_sitter_yaml::LANGUAGE),
        "toml" => language!("toml", tree_sitter_toml_ng::LANGUAGE),
        "xml" => language!("xml", tree_sitter_xml::LANGUAGE_XML),
        "typescript" => language!("typescript", tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
        "tsx" => language!("tsx", tree_sitter_typescript::LANGUAGE_TSX),
        "html" => language!("html", tree_sitter_html::LANGUAGE),
        "css" => language!("css", tree_sitter_css::LANGUAGE),
        "vue" => language!("vue", tree_sitter_vue_next::LANGUAGE),
        "go" => language!("go", tree_sitter_go::LANGUAGE),
        "java" => language!("java", tree_sitter_java::LANGUAGE),
        "csharp" => language!("csharp", tree_sitter_c_sharp::LANGUAGE),
        "sql" => language!("sql", tree_sitter_sequel::LANGUAGE),
        "dockerfile" => language!("dockerfile", tree_sitter_containerfile::LANGUAGE),
        "cmake" => language!("cmake", tree_sitter_cmake::LANGUAGE),
        "makefile" => language!("makefile", tree_sitter_make::LANGUAGE),
        "php" => language!("php", tree_sitter_php::LANGUAGE_PHP_ONLY),
        "kotlin" => language!("kotlin", tree_sitter_kotlin_ng::LANGUAGE),
        "swift" => language!("swift", tree_sitter_swift::LANGUAGE),
        "dart" => language!("dart", tree_sitter_dart::LANGUAGE),
        "ruby" => language!("ruby", tree_sitter_ruby::LANGUAGE),
        "lua" => language!("lua", tree_sitter_lua::LANGUAGE),
        "powershell" => language!("powershell", tree_sitter_powershell::LANGUAGE),
        "batch" => language!("batch", tree_sitter_batch::LANGUAGE),
        "fish" => language!("fish", tree_sitter_fish::language()),
        "matlab" => language!("matlab", tree_sitter_matlab::LANGUAGE),
        "markdown" => language!("markdown", tree_sitter_md::LANGUAGE),
        "latex" => language!("latex", tree_sitter_latex::LANGUAGE),
        "diff" => language!("diff", tree_sitter_diff::LANGUAGE),
        _ => return None,
    })
}

pub const MAX_INDENT_BYTES: usize = 64 * 1024;
// Tree-sitter 0.25 checks progress in batches of roughly 100 operations.
// Budget the actual work, not time that the UI thread may spend descheduled.
const MAX_PROGRESS_CHECKS: usize = 1024;

struct WorkBudget(usize);

impl WorkBudget {
    fn cancel(&mut self) -> bool {
        if self.0 == 0 {
            return true;
        }
        self.0 -= 1;
        false
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct IndentTrigger {
    pub range: Range<usize>,
    pub recipe_tab: bool,
    pub anchor: Option<usize>,
    pub closing: Option<Range<usize>>,
}

/// Parse the complete fenced body so multiline literals/comments retain context.
pub(crate) fn indent_trigger(source: &str, cursor: usize, info: &str) -> Option<IndentTrigger> {
    if source.len() > MAX_INDENT_BYTES || !source.is_char_boundary(cursor) {
        return None;
    }
    let name = code_language(info)?;
    // Compile only this language's query, outside the per-edit parse budget.
    let language = indent_language(name)?;
    trigger(
        source,
        cursor,
        language,
        &mut WorkBudget(MAX_PROGRESS_CHECKS),
        0,
    )
}

fn trigger(
    source: &str,
    cursor: usize,
    language: &IndentLanguage,
    budget: &mut WorkBudget,
    depth: usize,
) -> Option<IndentTrigger> {
    if depth >= 4 || budget.cancel() {
        return None;
    }
    let mut parser = Parser::new();
    parser.set_language(&language.grammar).ok()?;
    let mut cancel_parse = |_: &tree_sitter::ParseState| budget.cancel();
    let mut input = |offset, _| &source.as_bytes()[offset..];
    let tree = parser.parse_with_options(
        &mut input,
        None,
        Some(ParseOptions::new().progress_callback(&mut cancel_parse)),
    )?;
    let line_start = source[..cursor].rfind('\n').map_or(0, |p| p + 1);
    let mut query_cursor = QueryCursor::new();
    query_cursor.set_byte_range(line_start..cursor.saturating_add(1));
    let mut query_cancelled = false;
    let mut cancel_query = |_: &tree_sitter::QueryCursorState| {
        query_cancelled = budget.cancel();
        query_cancelled
    };
    let mut matches = query_cursor.matches_with_options(
        &language.query,
        tree.root_node(),
        source.as_bytes(),
        QueryCursorOptions::new().progress_callback(&mut cancel_query),
    );
    let mut starts = Vec::new();
    let mut ignored = Vec::new();
    let mut comments = Vec::new();
    let mut ends = Vec::new();
    let mut injections = std::collections::BTreeMap::new();
    while let Some(m) = matches.next() {
        let mut candidates = Vec::new();
        let mut anchor = None;
        let mut closing = None;
        let mut body = None;
        let mut content = None;
        let mut embedded = language
            .query
            .property_settings(m.pattern_index)
            .iter()
            .find(|p| p.key.as_ref() == "indent.language")
            .and_then(|p| p.value.as_deref());
        for capture in m.captures {
            // Recovery inserts zero-width closers for unfinished headers. They
            // are not an "end" the user has actually typed.
            if capture.node.is_missing() {
                continue;
            }
            let range = capture.node.byte_range();
            let name = language.query.capture_names()[capture.index as usize];
            match name {
                "indent.start" | "indent.header" | "indent.header.tab" | "indent.continue"
                    if range.start < cursor =>
                {
                    let header = name.starts_with("indent.header");
                    // Completed tags/command headers may span several lines;
                    // keyword headers apply only to their own opening line.
                    if (header && range.start < line_start) || (!header && range.end <= line_start)
                    {
                        continue;
                    }
                    let continuation = name == "indent.continue"
                        && source[cursor..range.end.max(cursor)]
                            .chars()
                            .all(char::is_whitespace);
                    if header || continuation || range.end <= cursor {
                        candidates.push((range.start..range.end.min(cursor), header, name));
                    }
                }
                "indent.ignore" => ignored.push(range),
                "indent.comment" => {
                    comments.push(range.clone());
                    ignored.push(range);
                }
                "indent.anchor" => anchor = Some(range.start),
                "indent.end" => {
                    ends.push(range.clone());
                    closing = Some(range);
                }
                "indent.body" => body = Some(range),
                "indent.content" if range.start < cursor && cursor <= range.end => {
                    content = Some(range)
                }
                "indent.language" => embedded = source.get(range),
                _ => {}
            }
        }
        for (range, header, name) in candidates {
            if body.as_ref().is_some_and(|body| body.start < cursor) {
                continue;
            }
            // Continued shell/build lines retain an already established indent.
            if name == "indent.continue" && source[line_start..].starts_with([' ', '\t']) {
                continue;
            }
            starts.push((
                IndentTrigger {
                    range,
                    recipe_tab: name == "indent.header.tab",
                    anchor,
                    closing: closing.clone(),
                },
                header,
            ));
        }
        if let Some(content) = content {
            let entry = injections
                .entry((content.start, content.end))
                .or_insert((m.pattern_index, embedded.and_then(code_language)));
            if m.pattern_index >= entry.0 {
                *entry = (m.pattern_index, embedded.and_then(code_language));
            }
        }
    }
    drop(matches);
    // An interrupted query can have emitted only part of the captures.
    if query_cancelled {
        return None;
    }
    if let Some(((start, end), (_, name))) = injections
        .into_iter()
        .min_by_key(|((start, end), _)| end - start)
    {
        let embedded = indent_language(name?)?;
        let mut result = trigger(
            &source[start..end],
            cursor - start,
            embedded,
            budget,
            depth + 1,
        )?;
        result.range = result.range.start + start..result.range.end + start;
        result.anchor = result.anchor.map(|anchor| anchor + start);
        result.closing = result.closing.map(|r| r.start + start..r.end + start);
        return Some(result);
    }
    starts
        .into_iter()
        .filter(|(start, header)| {
            !ignored.iter().any(|r| r.contains(&start.range.start))
                && if *header {
                    !ends
                        .iter()
                        .any(|end| end.start >= start.range.start && end.end <= cursor)
                } else {
                    source[start.range.end..cursor]
                        .char_indices()
                        .all(|(offset, ch)| {
                            ch.is_whitespace()
                                || comments
                                    .iter()
                                    .any(|r| r.contains(&(start.range.end + offset)))
                        })
                }
        })
        .max_by_key(|(start, _)| (start.range.start, start.closing.is_some()))
        .map(|(start, _)| start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_yaml_header_gets_structural_indent_with_a_small_work_budget() {
        let yaml = indent_language("yaml").unwrap();
        let source = "- key:\n";
        let cursor = "- key:".len();
        let result = trigger(source, cursor, yaml, &mut WorkBudget(8), 0).unwrap();
        assert_eq!(result.anchor, Some(2));
        assert!(trigger(source, cursor, yaml, &mut WorkBudget(0), 0).is_none());
    }

    #[test]
    fn expensive_input_falls_back_when_work_budget_is_exhausted() {
        let language = indent_language("rust").unwrap();
        let source = "const X: u32 = 1;\n".repeat(1000) + "fn main() {";
        let mut budget = WorkBudget(32);
        assert!(indent_trigger(&source, source.len(), "rust").is_some());
        assert!(trigger(&source, source.len(), language, &mut budget, 0).is_none());
        assert_eq!(budget.0, 0);
    }

    #[test]
    fn all_configurations_have_valid_queries() {
        let mut failed = Vec::new();
        for config in crate::code::configs() {
            let Ok(Some(language)) = std::panic::catch_unwind(|| indent_language(&config.name))
            else {
                failed.push(config.name.as_str());
                continue;
            };
            for pattern in 0..language.query.pattern_count() {
                assert!(language.query.general_predicates(pattern).is_empty());
            }
        }
        assert!(failed.is_empty(), "invalid indent queries: {failed:?}");
        assert!(indent_trigger("class A {", 9, "java").is_some());
    }
}

#[cfg(test)]
mod regression_tests;
