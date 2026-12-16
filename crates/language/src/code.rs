//! Fenced code: share the syntax definitions, not the per-block parser state.
use crate::{Span, Style};
use std::{collections::HashMap, sync::LazyLock};
use syntect::{
    easy::ScopeRangeIterator,
    parsing::{ParseState, Scope, ScopeStack, SyntaxDefinition, SyntaxReference, SyntaxSet},
};

#[derive(serde::Deserialize)]
pub(crate) struct LanguageConfig {
    pub name: String,
    pub aliases: Vec<String>,
}

pub(crate) fn configs() -> &'static [LanguageConfig] {
    static CONFIGS: LazyLock<Vec<LanguageConfig>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../languages.json"))
            .expect("valid bundled language configuration")
    });
    &CONFIGS
}

/// The input thread must not initialize Syntect when indenting a new line.
pub(super) fn indent_language(info: &str) -> Option<&'static str> {
    let alias = info.split_whitespace().next()?;
    configs()
        .iter()
        .find(|c| c.aliases.iter().any(|a| a.eq_ignore_ascii_case(alias)))
        .map(|c| c.name.as_str())
}

/// Prefer Note's stable aliases (including `sh`, `cs`, `ps1`, etc.). For the
/// remaining syntaxes offer a single insertable name, never a multi-word label.
pub(super) fn extra_languages() -> &'static [LanguageConfig] {
    static EXTRA: LazyLock<Vec<LanguageConfig>> = LazyLock::new(|| {
        let set = syntaxes();
        let mut result = Vec::new();
        for syntax in set.syntaxes() {
            if syntax.hidden || syntax.name == "Plain Text" {
                continue;
            }
            let mut aliases = Vec::new();
            for token in std::iter::once(&syntax.name).chain(&syntax.file_extensions) {
                if token.is_empty()
                    || token.contains(char::is_whitespace)
                    || !set
                        .find_syntax_by_token(token)
                        .is_some_and(|s| std::ptr::eq(s, syntax))
                {
                    continue;
                }
                let token = token.to_ascii_lowercase();
                if !aliases.contains(&token) {
                    aliases.push(token);
                }
            }
            if let Some(name) = aliases.first()
                && !aliases.iter().any(|alias| indent_language(alias).is_some())
            {
                result.push(LanguageConfig {
                    name: name.clone(),
                    aliases,
                });
            }
        }
        result
    });
    &EXTRA
}

pub fn code_language(info: &str) -> Option<&'static str> {
    let token = info.split_whitespace().next()?;
    indent_language(token).or_else(|| {
        extra_languages()
            .iter()
            .find(|c| c.aliases.iter().any(|a| a.eq_ignore_ascii_case(token)))
            .map(|c| c.name.as_str())
    })
}

pub fn code_language_choices(query: &str) -> Vec<&'static str> {
    if query.is_empty() {
        return Vec::new();
    }
    let query = query.to_ascii_lowercase();
    configs()
        .iter()
        .chain(extra_languages())
        .filter(|c| c.aliases.iter().any(|a| a.contains(&query)))
        .map(|c| c.name.as_str())
        .collect()
}

pub(super) fn syntaxes() -> &'static SyntaxSet {
    static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_no_newlines);
    &SYNTAXES
}

fn syntax(info: &str, source: &str) -> Option<(&'static SyntaxSet, &'static SyntaxReference)> {
    // Two-face excludes PowerShell from its pure-Rust regex bundle. Keep its
    // small standalone definition separate to avoid relinking the whole set.
    static POWERSHELL: LazyLock<SyntaxSet> = LazyLock::new(|| {
        let mut builder = syntect::parsing::SyntaxSetBuilder::new();
        builder.add(
            SyntaxDefinition::load_from_str(include_str!("powershell.sublime-syntax"), false, None)
                .expect("valid bundled PowerShell syntax"),
        );
        builder.build()
    });
    let token = match indent_language(info).unwrap_or(info) {
        "powershell" => return Some((&POWERSHELL, &POWERSHELL.syntaxes()[0])),
        "batch" => "bat",
        "csharp" => "cs",
        "php" if !source.contains("<?") => "PHP Source",
        other => other,
    };
    let set = syntaxes();
    Some((set, set.find_syntax_by_token(token)?))
}

#[derive(Default)]
pub(super) struct SyntaxHighlighter {
    // Scope::build_string locks Syntect's global atom repository. Do this
    // once per distinct scope, not once per token.
    names: HashMap<Scope, String>,
}

impl SyntaxHighlighter {
    pub fn highlight(&mut self, info: &str, source: &str, offset: usize) -> Vec<Span> {
        let mut spans = Vec::new();
        if self.paint(info, source, offset, 0, &mut spans).is_none() {
            spans.clear();
        }
        spans
    }

    fn paint(
        &mut self,
        info: &str,
        source: &str,
        offset: usize,
        depth: usize,
        spans: &mut Vec<Span>,
    ) -> Option<()> {
        if depth >= 4 {
            return Some(());
        }
        let Some((set, syntax)) = syntax(info, source) else {
            return Some(());
        };
        let mut parser = ParseState::new(syntax);
        let mut scopes = ScopeStack::new();
        let mut start = 0;
        // Explicit lang attributes (notably unquoted Vue TSX) and aliases
        // in nested fences take precedence over the bundle's defaults.
        for region in crate::embedded::regions(source, info) {
            self.lines(
                &mut parser,
                &mut scopes,
                set,
                &source[start..region.body.start],
                offset + start,
                spans,
            )?;
            start = region.body.end;
            self.paint(
                region.info,
                &source[region.body.clone()],
                offset + region.body.start,
                depth + 1,
                spans,
            )?;
        }
        self.lines(
            &mut parser,
            &mut scopes,
            set,
            &source[start..],
            offset + start,
            spans,
        )
    }

    fn lines(
        &mut self,
        parser: &mut ParseState,
        scopes: &mut ScopeStack,
        set: &SyntaxSet,
        source: &str,
        mut offset: usize,
        spans: &mut Vec<Span>,
    ) -> Option<()> {
        for raw in source.split_inclusive('\n') {
            let line = raw.trim_end_matches(['\n', '\r']);
            // Never feed an arbitrarily long minified line to the regex engine.
            if line.len() > 16 * 1024 {
                return None;
            }
            let ops = parser.parse_line(line, set).ok()?;
            for (range, op) in ScopeRangeIterator::new(&ops, line) {
                scopes.apply(op).ok()?;
                if range.is_empty() {
                    continue;
                }
                let token = &line[range.clone()];
                let Some(mut style) = scopes.as_slice().iter().rev().find_map(|&scope| {
                    let name = self
                        .names
                        .entry(scope)
                        .or_insert_with(|| scope.build_string());
                    scope_style(name, token)
                }) else {
                    continue;
                };
                static JSON_KEY: LazyLock<Scope> =
                    LazyLock::new(|| Scope::new("meta.mapping.key.json").unwrap());
                if style == Style::String && scopes.as_slice().contains(&JSON_KEY) {
                    style = Style::Property;
                }
                let bytes = offset + range.start..offset + range.end;
                if let Some(last) = spans.last_mut()
                    && last.style == style
                    && last.bytes.end == bytes.start
                {
                    last.bytes.end = bytes.end;
                } else {
                    spans.push(Span { bytes, style });
                }
            }
            offset += raw.len();
        }
        Some(())
    }
}

// Walk inside-out. Delimiters inherit the enclosing comment/string/diff color.
fn scope_style(name: &str, token: &str) -> Option<Style> {
    use Style::*;
    Some(match name {
        "variable.parameter.makefile" => Constant,
        "support.function.section.latex" => Keyword,
        "source.dockerfile" if token.trim().parse::<u16>().is_ok() => Number,
        _ if name.starts_with("punctuation.definition.")
            || name.starts_with("storage.type.string.") =>
        {
            return None;
        }
        _ if name.starts_with("comment.") && name.contains("documentation") => CommentDoc,
        _ if name.starts_with("keyword.operator.") => Operator,
        _ if name.starts_with("meta.diff.range.") => Property,
        _ if name.starts_with("support.type.property-name.") => Property,
        _ if name.starts_with("storage.type.") => match token {
            "fn" | "func" | "fun" | "function" | "def" | "class" | "struct" | "enum" | "trait"
            | "interface" | "template" | "let" | "const" | "var" | "type" | "message"
            | "service" | "rpc" | "impl" | "mod" | "namespace" => Keyword,
            _ => Type,
        },
        _ => {
            let mut parts = name.split('.');
            match (
                parts.next()?,
                parts.next().unwrap_or(""),
                parts.next().unwrap_or(""),
            ) {
                ("comment", ..) => Comment,
                ("keyword" | "storage", ..) => Keyword,
                ("string", ..) => String,
                ("constant", "numeric" | "language", _) => Number,
                ("constant", ..)
                | ("support", "constant", _)
                | ("variable", "other", "constant") => Constant,
                ("entity", "name" | "type", "function")
                | ("support" | "variable", "function", _) => Function,
                ("entity", "name", "type" | "tag" | "class" | "struct" | "enum" | "interface")
                | ("support", "type" | "class", _)
                | ("variable", "type", _) => Type,
                ("entity", "other", "attribute-name") | ("variable", "other", _) => Property,
                ("punctuation", ..) => Punctuation,
                ("markup", "heading", _) => Heading,
                ("markup", "bold", _) => Bold,
                ("markup", "italic", _) => Italic,
                ("markup", "raw", _) => Code,
                ("markup", "underline", "link") => Link,
                ("markup", "deleted", _) => Keyword,
                ("markup", "inserted", _) => String,
                _ => return None,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_unique_aliases_and_valid_syntaxes() {
        let mut aliases = std::collections::HashSet::new();
        for config in configs() {
            assert!(syntax(&config.name, "").is_some(), "{}", config.name);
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
        assert_eq!(code_language("unknown"), None);
        assert!(code_language_choices("").is_empty());
    }
}
