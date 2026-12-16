//! Enter runs on the input thread. Scan a bounded prefix for lexical context;
//! never wait for a highlight worker or compile a Syntect grammar here.
mod lexical;
use crate::{closing_pair, code::indent_language, embedded};

pub const MAX_INDENT_BYTES: usize = 64 * 1024;

#[derive(Default)]
pub(crate) struct IndentTrigger {
    pub recipe_tab: bool,
    pub anchor: Option<usize>,
    pub split_pair: bool,
}

pub(crate) fn indent_trigger(source: &str, cursor: usize, info: &str) -> Option<IndentTrigger> {
    if source.len() > MAX_INDENT_BYTES || !source.is_char_boundary(cursor) {
        return None;
    }
    trigger(source, cursor, indent_language(info)?, 0)
}

fn trigger(source: &str, cursor: usize, lang: &str, depth: usize) -> Option<IndentTrigger> {
    if depth >= 4 {
        return None;
    }
    for region in embedded::regions(source, lang) {
        if region.body.start < cursor && cursor <= region.body.end {
            let start = region.body.start;
            let mut rule = trigger(
                &source[region.body],
                cursor - start,
                indent_language(region.info)?,
                depth + 1,
            )?;
            rule.anchor = rule.anchor.map(|a| a + start);
            return Some(rule);
        }
    }
    if matches!(lang, "markdown" | "diff") {
        return None;
    }
    let prefix = &source[..cursor];
    let masked = lexical::mask(prefix, lang);
    let (previous, current) = masked.rsplit_once('\n').unwrap_or(("", &masked));
    let line = current.trim();
    let suffix = source[cursor..].trim_start_matches([' ', '\t']);
    let mut rule = IndentTrigger::default();
    let last = line.chars().next_back()?;
    let openers = match lang {
        "html" | "xml" | "vue" | "makefile" => "",
        "json" | "toml" | "yaml" | "latex" => "[{",
        "bash" => "({",
        "batch" | "cmake" | "fish" => "(",
        "dockerfile" => "[",
        "sql" => "([",
        _ => "([{",
    };
    if lang == "yaml" && in_yaml_scalar(previous, current) {
        return None;
    }
    if openers.contains(last) {
        rule.split_pair = suffix.starts_with(closing_pair(last)?);
        return Some(rule);
    }
    let first = line
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()?;
    let word = line.split_whitespace().next_back()?;
    let block = match lang {
        "python" if last == ':' => {
            // A suite may span several lines. Colons inside dictionary
            // literals, argument annotations and slices are not suites.
            let header = statement_tail(&masked, b"\n")?.trim();
            let header = header.strip_prefix("async ").unwrap_or(header);
            let keyword = header.split([' ', '\t', ':', '(', '*']).next()?;
            matches!(
                keyword,
                "if" | "elif"
                    | "else"
                    | "for"
                    | "while"
                    | "def"
                    | "class"
                    | "try"
                    | "except"
                    | "finally"
                    | "with"
                    | "match"
                    | "case"
            ) && !header.ends_with("::")
        }
        "yaml" => {
            if last == ':' {
                let key = line.trim_start_matches("- ").trim_start();
                rule.anchor = Some(masked.trim_end().len() - key.len());
            }
            last == ':' || line == "-" || matches!(word, "|" | ">" | "|-" | ">-" | "|+" | ">+")
        }
        "html" | "xml" | "vue" | "tsx" if last == '>' => {
            let tag = masked.trim_end().strip_suffix('>')?.rsplit_once('<')?.1;
            let name = tag.split_whitespace().next()?;
            if tag.ends_with('/')
                || tag.contains('>')
                || !name.starts_with(char::is_alphabetic)
                || (matches!(lang, "html" | "vue")
                    && matches!(
                        name.to_ascii_lowercase().as_str(),
                        "area"
                            | "base"
                            | "br"
                            | "col"
                            | "embed"
                            | "hr"
                            | "img"
                            | "input"
                            | "link"
                            | "meta"
                            | "param"
                            | "source"
                            | "track"
                            | "wbr"
                    ))
            {
                return None;
            }
            let close = suffix.strip_prefix("</").and_then(|s| s.split_once('>'));
            rule.split_pair = close.is_some_and(|(end, _)| end.trim_end() == name);
            true
        }
        "latex" => {
            let (_, env) = line.strip_suffix('}')?.rsplit_once("\\begin{")?;
            if env.contains(['{', '}']) {
                return None;
            }
            rule.split_pair = suffix.starts_with(&format!("\\end{{{env}}}"));
            true
        }
        "dockerfile" => last == '\\' && !current.starts_with([' ', '\t']),
        "makefile" => {
            let (target, deps) = line.split_once(':')?;
            rule.recipe_tab = !current.starts_with('\t')
                && !target.is_empty()
                && !target.contains('=')
                && !deps.starts_with(['=', ':'])
                && !deps.contains(';');
            rule.recipe_tab
        }
        "cmake" if last == ')' => {
            let mut nesting = 0;
            let (open, _) = masked.rmatch_indices(['(', ')']).find(|(_, c)| {
                if *c == ")" {
                    nesting += 1;
                } else {
                    nesting -= 1;
                }
                nesting == 0
            })?;
            let command = masked[..open].trim_end().rsplit('\n').next()?.trim();
            matches!(
                command.to_ascii_lowercase().as_str(),
                "if" | "elseif" | "else" | "foreach" | "while" | "function" | "macro" | "block"
            )
        }
        "bash" => matches!(word, "then" | "do" | "else"),
        "sql" => {
            matches!(
                word.to_ascii_uppercase().as_str(),
                "BEGIN" | "THEN" | "ELSE"
            ) || line
                .split_whitespace()
                .rev()
                .find(|w| w.eq_ignore_ascii_case("case") || w.eq_ignore_ascii_case("end"))
                .is_some_and(|w| w.eq_ignore_ascii_case("case"))
        }
        "lua" => {
            matches!(word, "then" | "do" | "else" | "repeat")
                || (last == ')'
                    && line
                        .split_whitespace()
                        .any(|w| w == "function" || w.starts_with("function(")))
        }
        "ruby" => {
            matches!(word, "do" | "then" | "else" | "begin" | "ensure")
                || (last == '|' && (line.contains("do |") || line.contains("{ |")))
                || (matches!(
                    first,
                    "if" | "unless"
                        | "elsif"
                        | "while"
                        | "until"
                        | "for"
                        | "def"
                        | "class"
                        | "module"
                        | "case"
                        | "when"
                ) && !line.contains(';')
                    && !line.contains(" then ")
                    && word != "end")
        }
        "fish" => {
            matches!(
                first,
                "if" | "else" | "while" | "for" | "function" | "switch" | "case" | "begin"
            ) && !line.contains(';')
        }
        "matlab" => {
            matches!(
                first,
                "if" | "elseif"
                    | "while"
                    | "for"
                    | "parfor"
                    | "function"
                    | "classdef"
                    | "switch"
                    | "case"
                    | "else"
                    | "otherwise"
                    | "try"
                    | "catch"
                    | "methods"
                    | "properties"
                    | "events"
                    | "enumeration"
                    | "arguments"
                    | "spmd"
            ) && statement_tail(line, b",;")? == line
        }
        _ => false,
    };
    block.then_some(rule)
}

// MATLAB inline statements and Python logical lines end only at nesting
// depth zero. An unfinished expression cannot be a completed block header.
fn statement_tail<'a>(source: &'a str, separators: &[u8]) -> Option<&'a str> {
    let mut depth = 0usize;
    let mut start = 0;
    for (i, ch) in source.bytes().enumerate() {
        match ch {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ if depth == 0 && separators.contains(&ch) => start = i + 1,
            _ => {}
        }
    }
    (depth == 0).then_some(&source[start..])
}

fn in_yaml_scalar(previous: &str, current: &str) -> bool {
    let mut indent = current.len() - current.trim_start().len();
    for line in previous.lines().rev().filter(|l| !l.trim().is_empty()) {
        let columns = line.len() - line.trim_start().len();
        if columns < indent {
            if matches!(
                line.split_whitespace().next_back(),
                Some("|" | ">" | "|-" | ">-" | "|+" | ">+")
            ) {
                return true;
            }
            indent = columns;
        }
    }
    false
}

#[cfg(test)]
mod regression_tests;
