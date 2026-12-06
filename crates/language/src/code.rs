//! Fence identifiers and lazily compiled Tree-sitter highlighting queries.
use crate::Style;
use std::sync::OnceLock;
use tree_sitter::{Language, Parser, Query};

#[derive(serde::Deserialize)]
pub(crate) struct LanguageConfig {
    pub name: String,
    pub aliases: Vec<String>,
}

pub(crate) fn configs() -> &'static [LanguageConfig] {
    static CONFIGS: OnceLock<Vec<LanguageConfig>> = OnceLock::new();
    CONFIGS.get_or_init(|| {
        serde_json::from_str(include_str!("../languages.json"))
            .expect("valid bundled language configuration")
    })
}

/// Canonical name for the first word in a fence's info string.
pub fn code_language(info: &str) -> Option<&'static str> {
    let alias = info.split_whitespace().next()?;
    configs()
        .iter()
        .find(|c| c.aliases.iter().any(|a| a.eq_ignore_ascii_case(alias)))
        .map(|c| c.name.as_str())
}

/// Completion and highlighting share the same registry, including aliases.
pub fn code_language_choices(query: &str) -> Vec<&'static str> {
    let query = query.to_ascii_lowercase();
    configs()
        .iter()
        .filter(|c| !query.is_empty() && c.aliases.iter().any(|a| a.contains(&query)))
        .map(|c| c.name.as_str())
        .collect()
}

pub(crate) struct Grammar {
    pub parser: Parser,
    pub query: &'static Query,
    pub injections: Option<&'static Query>,
}

struct Rules {
    language: Language,
    highlights: Query,
    injections: Option<Query>,
}

/// Share immutable queries across documents, but allocate parsers only for
/// languages actually encountered by this worker.
pub(crate) fn grammar(name: &str) -> Option<Grammar> {
    macro_rules! rules {
        ($language:expr, $highlights:expr) => {
            rules!($language, $highlights, None::<&str>)
        };
        ($language:expr, $highlights:expr, $injections:expr) => {{
            static RULES: OnceLock<Rules> = OnceLock::new();
            RULES.get_or_init(|| {
                let language: Language = $language.into();
                let highlights = Query::new(&language, &$highlights)
                    .unwrap_or_else(|error| panic!("invalid {name} highlights: {error}"));
                let injections = $injections.map(|source| {
                    Query::new(&language, source)
                        .unwrap_or_else(|error| panic!("invalid {name} injections: {error}"))
                });
                Rules {
                    language,
                    highlights,
                    injections,
                }
            })
        }};
    }
    let rules = match name {
        "rust" => rules!(
            tree_sitter_rust::LANGUAGE,
            tree_sitter_rust::HIGHLIGHTS_QUERY
        ),
        "python" => rules!(
            tree_sitter_python::LANGUAGE,
            tree_sitter_python::HIGHLIGHTS_QUERY
        ),
        "javascript" => rules!(
            tree_sitter_javascript::LANGUAGE,
            tree_sitter_javascript::HIGHLIGHT_QUERY
        ),
        "c" => rules!(tree_sitter_c::LANGUAGE, tree_sitter_c::HIGHLIGHT_QUERY),
        "cpp" => rules!(
            tree_sitter_cpp::LANGUAGE,
            format!(
                "{}\n{}",
                tree_sitter_c::HIGHLIGHT_QUERY,
                tree_sitter_cpp::HIGHLIGHT_QUERY
            )
        ),
        "protobuf" => rules!(
            tree_sitter_proto::LANGUAGE,
            include_str!("../queries/protobuf/highlights.scm")
        ),
        "bash" => rules!(
            tree_sitter_bash::LANGUAGE,
            tree_sitter_bash::HIGHLIGHT_QUERY
        ),
        "json" => rules!(
            tree_sitter_json::LANGUAGE,
            format!(
                "{}\n(pair key: (string (string_content) @property))",
                tree_sitter_json::HIGHLIGHTS_QUERY
            )
        ),
        "yaml" => rules!(
            tree_sitter_yaml::LANGUAGE,
            tree_sitter_yaml::HIGHLIGHTS_QUERY
        ),
        "toml" => rules!(
            tree_sitter_toml_ng::LANGUAGE,
            tree_sitter_toml_ng::HIGHLIGHTS_QUERY
        ),
        "xml" => rules!(
            tree_sitter_xml::LANGUAGE_XML,
            tree_sitter_xml::XML_HIGHLIGHT_QUERY
        ),
        "typescript" => rules!(
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
            format!(
                "{}\n{}",
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_typescript::HIGHLIGHTS_QUERY
            )
        ),
        "tsx" => rules!(
            tree_sitter_typescript::LANGUAGE_TSX,
            format!(
                "{}\n{}\n{}",
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
                tree_sitter_typescript::HIGHLIGHTS_QUERY
            )
        ),
        "html" => rules!(
            tree_sitter_html::LANGUAGE,
            tree_sitter_html::HIGHLIGHTS_QUERY,
            Some(tree_sitter_html::INJECTIONS_QUERY)
        ),
        "css" => rules!(tree_sitter_css::LANGUAGE, tree_sitter_css::HIGHLIGHTS_QUERY),
        "vue" => rules!(
            tree_sitter_vue_next::LANGUAGE,
            include_str!("../queries/vue/highlights.scm"),
            Some(include_str!("../queries/vue/injections.scm"))
        ),
        "go" => rules!(tree_sitter_go::LANGUAGE, tree_sitter_go::HIGHLIGHTS_QUERY),
        "java" => rules!(
            tree_sitter_java::LANGUAGE,
            tree_sitter_java::HIGHLIGHTS_QUERY
        ),
        "csharp" => rules!(
            tree_sitter_c_sharp::LANGUAGE,
            tree_sitter_c_sharp::HIGHLIGHTS_QUERY
        ),
        "sql" => rules!(
            tree_sitter_sequel::LANGUAGE,
            tree_sitter_sequel::HIGHLIGHTS_QUERY
        ),
        "dockerfile" => rules!(
            tree_sitter_containerfile::LANGUAGE,
            tree_sitter_containerfile::HIGHLIGHTS_QUERY
        ),
        "cmake" => rules!(
            tree_sitter_cmake::LANGUAGE,
            // Upstream targets Neovim's Lua predicates. Express both patterns
            // with the regex predicates supported by Tree-sitter's Rust API.
            tree_sitter_cmake::HIGHLIGHTS_QUERY
                .replace("#lua-match?", "#match?")
                .replace("^[%u@][%u%d_]+$", "^[A-Z@][A-Z0-9_]+$")
        ),
        "makefile" => rules!(
            tree_sitter_make::LANGUAGE,
            tree_sitter_make::HIGHLIGHTS_QUERY
        ),
        "php" => rules!(
            tree_sitter_php::LANGUAGE_PHP_ONLY,
            tree_sitter_php::HIGHLIGHTS_QUERY
        ),
        "kotlin" => rules!(
            tree_sitter_kotlin_ng::LANGUAGE,
            include_str!("../queries/kotlin/highlights.scm")
        ),
        "swift" => rules!(
            tree_sitter_swift::LANGUAGE,
            tree_sitter_swift::HIGHLIGHTS_QUERY
        ),
        "dart" => rules!(
            tree_sitter_dart::LANGUAGE,
            tree_sitter_dart::HIGHLIGHTS_QUERY
        ),
        "ruby" => rules!(
            tree_sitter_ruby::LANGUAGE,
            tree_sitter_ruby::HIGHLIGHTS_QUERY
        ),
        "lua" => rules!(tree_sitter_lua::LANGUAGE, tree_sitter_lua::HIGHLIGHTS_QUERY),
        "powershell" => rules!(
            tree_sitter_powershell::LANGUAGE,
            tree_sitter_powershell::HIGHLIGHTS_QUERY
        ),
        "batch" => rules!(
            tree_sitter_batch::LANGUAGE,
            tree_sitter_batch::HIGHLIGHTS_QUERY
        ),
        "fish" => rules!(
            tree_sitter_fish::language(),
            tree_sitter_fish::HIGHLIGHTS_QUERY
        ),
        "matlab" => rules!(
            tree_sitter_matlab::LANGUAGE,
            include_str!("../queries/matlab/highlights.scm")
        ),
        "markdown" => rules!(
            tree_sitter_md::LANGUAGE,
            tree_sitter_md::HIGHLIGHT_QUERY_BLOCK,
            Some(include_str!("../queries/markdown/injections.scm"))
        ),
        "markdown_inline" => rules!(
            tree_sitter_md::INLINE_LANGUAGE,
            tree_sitter_md::HIGHLIGHT_QUERY_INLINE
        ),
        "latex" => rules!(
            tree_sitter_latex::LANGUAGE,
            include_str!("../queries/latex/highlights.scm")
        ),
        "diff" => rules!(
            tree_sitter_diff::LANGUAGE,
            tree_sitter_diff::HIGHLIGHTS_QUERY
        ),
        _ => return None,
    };
    let mut parser = Parser::new();
    parser
        .set_language(&rules.language)
        .expect("compatible bundled grammar");
    Some(Grammar {
        parser,
        query: &rules.highlights,
        injections: rules.injections.as_ref(),
    })
}

/// Map capture vocabularies to note's existing, theme-independent styles.
/// Ignore metadata captures (e.g. @spell) rather than erasing a real highlight.
pub(crate) fn capture_style(name: &str) -> Option<Style> {
    Some(match name {
        "none" => Style::Text,
        "constant.builtin" => Style::Number,
        "comment.doc" | "comment.documentation" | "comment.block.documentation" => {
            Style::CommentDoc
        }
        "text.title" | "markup.heading" => Style::Heading,
        "text.strong" | "markup.bold" => Style::Bold,
        "text.emphasis" | "markup.italic" => Style::Italic,
        "text.literal" | "markup.raw" => Style::Code,
        "text.uri" | "text.reference" | "markup.link" => Style::Link,
        "variable.member" => Style::Property,
        "variable" | "variable.parameter" | "variable.builtin" => Style::Text,
        _ => match name.split('.').next().unwrap_or("") {
            "keyword" | "conditional" | "repeat" | "exception" | "include" => Style::Keyword,
            "type" | "tag" => Style::Type,
            "function" | "constructor" | "method" => Style::Function,
            "operator" => Style::Operator,
            "property" | "attribute" => Style::Property,
            "constant" | "label" => Style::Constant,
            "string" | "character" => Style::String,
            "number" | "float" | "boolean" => Style::Number,
            "comment" => Style::Comment,
            "delimiter" | "punctuation" => Style::Punctuation,
            _ => return None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_unique_aliases_and_valid_grammars() {
        let mut aliases = std::collections::HashSet::new();
        for config in configs() {
            let grammar = grammar(&config.name).expect(&config.name);
            for pattern in 0..grammar.query.pattern_count() {
                assert!(
                    grammar.query.general_predicates(pattern).is_empty(),
                    "{} has unsupported predicates: {:?}",
                    config.name,
                    grammar.query.general_predicates(pattern)
                );
            }
            assert!(config.aliases.contains(&config.name));
            for alias in &config.aliases {
                assert!(aliases.insert(alias.to_ascii_lowercase()), "{alias}");
                assert_eq!(
                    code_language(&format!("{} extra", alias.to_uppercase())),
                    Some(config.name.as_str())
                );
                assert!(code_language_choices(alias).contains(&config.name.as_str()));
            }
        }
        assert!(grammar("markdown_inline").is_some());
        assert_eq!(code_language("unknown"), None);
        assert!(code_language_choices("").is_empty());
    }
}
