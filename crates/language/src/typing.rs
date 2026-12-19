//! Bounded, synchronous typing rules. Unknown languages preserve indentation.
//! Inspired by Zed's input.rs: context-gated pairs and an extra line between brackets.
use crate::{BlockPrefix, LineEdit};

pub fn closing_pair(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' | '\'' => Some(ch),
        _ => None,
    }
}

/// A literal `[` at a list body's start may become a task checkbox.
/// Auto-inserting `]` would immediately hide the brackets in rich text.
pub fn starts_task_marker(before: &str, ch: char) -> bool {
    if ch != '[' {
        return false;
    }
    let prefix = BlockPrefix::parse(before);
    prefix.list.is_some() && prefix.content_start == before.len()
}

pub fn should_autoclose(before: &str, next: Option<char>, ch: char) -> bool {
    if before.chars().rev().take_while(|&c| c == '\\').count() % 2 == 1 {
        return false;
    }
    if next.is_some_and(|c| !c.is_whitespace() && !")]},;:".contains(c)) {
        return false;
    }
    if matches!(ch, '"' | '\'') {
        if before
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            return false;
        }
        let mut escaped = false;
        let mut count = 0;
        for c in before.chars() {
            if !escaped && c == ch {
                count += 1;
            }
            escaped = !escaped && c == '\\';
        }
        if count % 2 != 0 {
            return false;
        }
    }
    true
}

/// `source` is the complete fenced body, without Markdown quote prefixes on
/// preceding lines. Returned ranges are relative to this body.
/// `indent_unit` is the configured spaces or one literal Tab. Existing indentation
/// and alignment padding are preserved; Make recipes still require a Tab.
pub fn code_newline_edit(
    source: &str,
    cursor: usize,
    info: &str,
    quote_depth: usize,
    tab_size: usize,
    indent_unit: &str,
    eol: &str,
) -> LineEdit {
    let line_start = source[..cursor].rfind('\n').map_or(0, |p| p + 1);
    let line = &source[line_start..];
    let prefix = BlockPrefix::parse(line);
    let container_end = prefix
        .quote_markers
        .get(quote_depth.saturating_sub(1))
        .filter(|_| quote_depth > 0)
        .map_or(0, |r| r.end)
        .min(cursor - line_start);
    let container = &line[..container_end];
    let before = &source[line_start + container_end..cursor];
    let mut indent: String = before
        .chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .collect();
    // Remove only the current Markdown container; preceding lines are already
    // stripped by the fenced-body adapter.
    let mut code = source.to_string();
    code.replace_range(line_start..line_start + container_end, "");
    let trigger = crate::indent::indent_trigger(&code, cursor - container_end, info);
    if let Some(anchor) = trigger
        .as_ref()
        .and_then(|t| t.anchor)
        .filter(|&a| a >= line_start)
    {
        let columns = |s: &str| {
            s.chars().fold(0, |col, ch| {
                if ch == '\t' {
                    col + tab_size.max(1) - col % tab_size.max(1)
                } else {
                    col + 1
                }
            })
        };
        let extra = columns(&code[line_start..anchor]).saturating_sub(columns(&indent));
        indent.push_str(&" ".repeat(extra));
    }
    let increase = trigger.is_some();
    let extra = if trigger.as_ref().is_some_and(|t| t.recipe_tab) {
        // A Make recipe must start with a literal Tab, not the configured spaces.
        indent.clear();
        "\t".to_owned()
    } else if increase {
        indent_unit.to_owned()
    } else {
        String::new()
    };
    let mut text = format!("{eol}{container}{indent}{extra}");
    let caret = text.len();
    let suffix = &source[cursor..];
    let whitespace = suffix.len() - suffix.trim_start_matches([' ', '\t']).len();
    let split_pair = trigger.is_some_and(|t| t.split_pair);
    if split_pair {
        text.push_str(&format!("{eol}{container}{indent}"));
    }
    LineEdit {
        range: cursor..cursor + if split_pair { whitespace } else { 0 },
        text,
        caret,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_newlines_preserve_existing_indentation_containers_and_eol() {
        for (source, lang, depth, expected) in [
            ("fn main() {|}", "rust", 0, "\r\n\t\r\n"),
            ("\tif ok:|", "python", 0, "\r\n\t\t"),
            ("  if ok:|", "python", 0, "\r\n  \t"),
            ("\tvalue|", "unknown", 0, "\r\n\t"),
            ("> \t{|}", "cpp", 1, "\r\n> \t\t\r\n> \t"),
            ("all:|", "make", 0, "\r\n\t"),
        ] {
            let cursor = source.find('|').unwrap();
            let source = source.replacen('|', "", 1);
            let edit = code_newline_edit(&source, cursor, lang, depth, 4, "\t", "\r\n");
            assert_eq!(edit.text, expected, "{lang}: {source}");
            assert!(edit.text.is_char_boundary(edit.caret));
        }
    }

    #[test]
    fn indentation_uses_multiline_context_and_language_syntax() {
        for (source, lang, expected) in [
            ("/* comment\n {|\n */", "c", "\n "),
            ("let s = r#\"\n {| \n\"#;", "rust", "\n "),
            ("s = \"\"\"\n if ok:|\n\"\"\"", "python", "\n "),
            ("const s = `\n {|\n`;", "js", "\n "),
            ("cat <<EOF\n {|\nEOF", "bash", "\n "),
            ("if ok:\n    run(|)", "python", "\n        \n    "),
            ("x = {'key':| 1}", "python", "\n"),
            ("fn main() { /* explanation */|}", "rust", "\n    \n"),
            ("message X {|}", "proto", "\n    \n"),
        ] {
            let cursor = source.find('|').unwrap();
            let source = source.replacen('|', "", 1);
            let edit = code_newline_edit(&source, cursor, lang, 0, 4, "    ", "\n");
            assert_eq!(edit.text, expected, "{lang}: {source}");
        }
        let source = format!("{}\n  {{", " ".repeat(crate::MAX_INDENT_BYTES));
        assert_eq!(
            code_newline_edit(&source, source.len(), "rust", 0, 4, "    ", "\n").text,
            "\n  "
        );
    }

    #[test]
    fn pairs_respect_words_escapes_and_existing_quotes() {
        assert!(starts_task_marker("> - ", '['));
        assert!(!starts_task_marker("> - task ", '['));
        assert!(!starts_task_marker("> - ", '('));
        assert!(should_autoclose("", None, '"'));
        assert!(should_autoclose("call", Some(')'), '('));
        for (before, next, ch) in [
            ("don", None, '\''),
            ("\\", None, '"'),
            ("\"hello ", None, '"'),
            ("", Some('中'), '['),
        ] {
            assert!(!should_autoclose(before, next, ch));
        }
    }

    #[test]
    fn language_indentation_and_pair_splitting() {
        for (source, cursor, lang, expected) in [
            ("    value", 9, "unknown", "\n    "),
            ("if ok:", 6, "py", "\n    "),
            ("if ok: # comment", 16, "python", "\n    "),
            ("x = ':'", 7, "python", "\n"),
            ("// {", 4, "rust", "\n"),
            ("fn main() {}", 11, "rs", "\n    \n"),
            ("const x = [ ]", 11, "js", "\n    \n"),
            ("if true; then", 13, "sh", "\n    "),
            ("text:", 5, "", "\n"),
        ] {
            let edit = code_newline_edit(source, cursor, lang, 0, 4, "    ", "\n");
            assert_eq!(edit.text, expected, "{source}");
            assert!(edit.text.is_char_boundary(edit.caret));
        }
        let edit = code_newline_edit(">   {}", 5, "cpp", 1, 2, "  ", "\r\n");
        assert_eq!(edit.text, "\r\n>     \r\n>   ");
        assert_eq!(edit.caret, 8);
        assert_eq!(
            code_newline_edit("    x", 2, "rust", 0, 4, "    ", "\n").text,
            "\n  "
        );
    }
}
