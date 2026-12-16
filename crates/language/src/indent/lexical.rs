//! Keep byte offsets and line breaks intact. Comments count as whitespace
//! after an opener; a literal, even an empty one, counts as a real operand.
pub(super) fn mask(source: &str, lang: &str) -> String {
    let mut bytes = source.as_bytes().to_vec();
    let mut pos = 0;
    let hash = matches!(
        lang,
        "python"
            | "bash"
            | "fish"
            | "powershell"
            | "yaml"
            | "toml"
            | "php"
            | "makefile"
            | "dockerfile"
            | "cmake"
            | "ruby"
    );
    let slash = matches!(
        lang,
        "rust"
            | "c"
            | "cpp"
            | "csharp"
            | "java"
            | "go"
            | "javascript"
            | "typescript"
            | "tsx"
            | "php"
            | "kotlin"
            | "swift"
            | "dart"
            | "protobuf"
            | "json"
    );
    while pos < source.len() {
        let rest = &source[pos..];
        let first = rest.as_bytes()[0];
        let line_end = || rest.find('\n').unwrap_or(rest.len());
        let until = |from: usize, end: &str| {
            rest[from..]
                .find(end)
                .map_or(rest.len(), |n| from + n + end.len())
        };
        let (length, fill) = match first {
            b'/' if (slash || matches!(lang, "sql" | "css")) && rest.starts_with("/*") => {
                (until(2, "*/"), b' ')
            }
            b'/' if slash && rest.starts_with("//") => (line_end(), b' '),
            b'<' if matches!(lang, "html" | "vue" | "xml") && rest.starts_with("<!--") => {
                (until(4, "-->"), b' ')
            }
            b'<' if lang == "xml" && rest.starts_with("<![CDATA[") => (until(9, "]]>"), b'x'),
            b'<' if lang == "powershell" && rest.starts_with("<#") => (until(2, "#>"), b' '),
            b'#' if lang == "cmake" && rest.starts_with("#[[") => (until(3, "]]"), b' '),
            b'#' if hash => (line_end(), b' '),
            b'%' if matches!(lang, "latex" | "matlab") => (line_end(), b' '),
            b'-' if lang == "lua" && rest.starts_with("--[[") => (until(4, "]]"), b' '),
            b'-' if matches!(lang, "sql" | "lua") && rest.starts_with("--") => (line_end(), b' '),
            b'r' | b'R'
                if lang == "batch"
                    && rest.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("rem"))
                    && rest.as_bytes().get(3).is_some_and(u8::is_ascii_whitespace) =>
            {
                (line_end(), b' ')
            }
            b'[' if matches!(lang, "lua" | "cmake") && rest.starts_with("[[") => {
                (until(2, "]]"), b'x')
            }
            b'<' if matches!(lang, "bash" | "dockerfile") && rest.starts_with("<<") => {
                let label = rest[2..line_end()]
                    .trim_start_matches(['-', ' ', '\t'])
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches(['\'', '"']);
                if label.is_empty() || !label.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    pos += 2;
                    continue;
                }
                let mut end = line_end();
                for line in rest[end..].split_inclusive('\n') {
                    end += line.len();
                    if line.trim() == label {
                        break;
                    }
                }
                (end, b'x')
            }
            b'\\' if lang == "latex" && rest.starts_with("\\begin{") => {
                let env = rest[7..].split('}').next().unwrap_or("");
                if !matches!(env, "verbatim" | "minted" | "lstlisting" | "comment") {
                    pos += 7;
                    continue;
                }
                (until(7, &format!("\\end{{{env}}}")), b'x')
            }
            b'r' if lang == "rust" && rest.starts_with("r#") => {
                let hashes = rest[1..].bytes().take_while(|c| *c == b'#').count();
                if rest.as_bytes().get(1 + hashes) != Some(&b'"') {
                    pos += 1 + hashes;
                    continue;
                }
                (
                    until(2 + hashes, &format!("\"{}", &rest[1..1 + hashes])),
                    b'x',
                )
            }
            b'\''
                if lang == "rust"
                    && rest[1..].starts_with(char::is_alphabetic)
                    && rest[1..].chars().nth(1) != Some('\'') =>
            {
                pos += 1;
                continue;
            }
            b'"' | b'\'' | b'`' if lang != "latex" => {
                let triple = matches!(
                    lang,
                    "toml" | "python" | "kotlin" | "swift" | "dart" | "java" | "csharp"
                ) && rest.as_bytes().starts_with(&[first; 3]);
                let width = if triple { 3 } else { 1 };
                let mut end = width;
                while end < rest.len() {
                    let ch = rest.as_bytes()[end];
                    if ch == first && rest.as_bytes()[end..].starts_with(&rest.as_bytes()[..width])
                    {
                        end += width;
                        break;
                    }
                    end += if ch == b'\\' && first != b'`' && end + 1 < rest.len() {
                        2
                    } else {
                        1
                    };
                }
                (end, b'x')
            }
            _ => {
                pos += rest.chars().next().unwrap().len_utf8();
                continue;
            }
        };
        for b in &mut bytes[pos..pos + length] {
            if *b != b'\n' {
                *b = fill;
            }
        }
        pos += length;
    }
    String::from_utf8(bytes).expect("mask only replaces complete literals and comments")
}
