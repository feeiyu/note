//! Markdown source transformations and rendered heading anchors.
use crate::{BlockPrefix, Heading, LineEdit};
use std::{collections::HashMap, ops::Range};

#[derive(Clone, Copy)]
pub enum Paragraph {
    Unordered,
    Ordered,
    Task,
    Heading(usize),
    Body,
    Quote,
}

impl Paragraph {
    pub fn is_active(self, source: &str) -> bool {
        let prefix = BlockPrefix::parse(source);
        match self {
            Self::Heading(level) => prefix.heading.is_some_and(|range| {
                source[range]
                    .bytes()
                    .take_while(|byte| *byte == b'#')
                    .count()
                    == level
            }),
            Self::Unordered => {
                prefix.list.is_some_and(|list| list.number.is_none()) && prefix.task.is_none()
            }
            Self::Ordered => prefix.list.is_some_and(|list| list.number.is_some()),
            Self::Task => prefix.task.is_some(),
            Self::Quote => !prefix.quote_markers.is_empty(),
            Self::Body => {
                prefix.heading.is_none() && prefix.list.is_none() && prefix.quote_markers.is_empty()
            }
        }
    }

    /// Convert a single source line without its line ending.
    pub fn format_line(self, source: &str, number: usize) -> String {
        let prefix = BlockPrefix::parse(source);
        let start = prefix
            .list
            .as_ref()
            .map(|list| list.range.start)
            .or_else(|| prefix.heading.as_ref().map(|range| range.start))
            .unwrap_or(prefix.content_start);
        let marker = match self {
            Self::Unordered => "- ".to_owned(),
            Self::Ordered => format!("{number}. "),
            Self::Task if prefix.task.is_some_and(|(_, checked)| checked) => "- [x] ".to_owned(),
            Self::Task => "- [ ] ".to_owned(),
            Self::Heading(level) => format!("{} ", "#".repeat(level.clamp(1, 6))),
            Self::Body => return source[prefix.content_start..].to_owned(),
            Self::Quote if prefix.quote_markers.is_empty() => return format!("> {source}"),
            Self::Quote => return source.to_owned(),
        };
        format!(
            "{}{marker}{}",
            &source[..start],
            &source[prefix.content_start..]
        )
    }
}

/// Toggle a pair around a selection in document bytes. The caret marks the
/// start of the content, so the host can restore either selection direction.
pub fn inline_marker_edit(rope: &text::Rope, range: Range<usize>, marker: &str) -> LineEdit {
    let text = rope.byte_slice(range.clone()).to_string();
    let len = marker.len();
    if range.start >= len
        && range.end + len <= rope.len_bytes()
        && rope
            .get_byte_slice(range.start - len..range.start)
            .is_some_and(|s| s == marker)
        && rope
            .get_byte_slice(range.end..range.end + len)
            .is_some_and(|s| s == marker)
    {
        LineEdit {
            range: range.start - len..range.end + len,
            text,
            caret: 0,
        }
    } else {
        LineEdit {
            range,
            text: format!("{marker}{text}{marker}"),
            caret: len,
        }
    }
}

/// Resolve a decoded, lowercased fragment in outline order. A generated
/// suffix also occupies its own name, even if it later occurs as a title.
pub fn heading_line(headings: &[Heading], anchor: &str) -> Option<usize> {
    let mut used = HashMap::<String, usize>::new();
    for heading in headings {
        let base: String = heading
            .title
            .trim()
            .to_lowercase()
            .chars()
            .filter_map(|c| {
                if c.is_whitespace() {
                    Some('-')
                } else {
                    (c.is_alphanumeric() || matches!(c, '-' | '_')).then_some(c)
                }
            })
            .collect();
        let id = if let Some(mut n) = used.get(&base).copied() {
            loop {
                n += 1;
                let candidate = format!("{base}-{n}");
                if !used.contains_key(&candidate) {
                    used.insert(base, n);
                    break candidate;
                }
            }
        } else {
            base
        };
        if id == anchor {
            return Some(heading.line);
        }
        used.insert(id, 0);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraph_conversions_preserve_content_and_container() {
        for (style, source, expected) in [
            (Paragraph::Heading(6), "> - [x] 中文", "> ###### 中文"),
            (Paragraph::Ordered, "## 中文", "2. 中文"),
            (Paragraph::Task, "- [x] 中文", "- [x] 中文"),
            (Paragraph::Body, "> - [x] ## 中文", "中文"),
            (Paragraph::Quote, "- 中文", "> - 中文"),
            (Paragraph::Quote, "> 中文", "> 中文"),
            (Paragraph::Unordered, "> 2. 中文", "> - 中文"),
        ] {
            assert_eq!(style.format_line(source, 2), expected);
            assert!(style.is_active(expected));
        }
        assert!(!Paragraph::Unordered.is_active("- [ ] 中文"));
    }

    #[test]
    fn inline_toggle_uses_byte_boundaries_even_next_to_multibyte_text() {
        for (source, expected, caret) in [("中🦀文", "**🦀**", 2), ("中**🦀**文", "🦀", 0)]
        {
            let start = source.find('🦀').unwrap();
            let edit = inline_marker_edit(&text::Rope::from_str(source), start..start + 4, "**");
            assert_eq!(edit.range, 3..source.len() - 3);
            assert_eq!(edit.text, expected);
            assert_eq!(edit.caret, caret);
        }
    }

    #[test]
    fn anchors_remain_unique_when_titles_already_have_suffixes() {
        let headings: Vec<_> = ["A!", "A-1", "A", "A-1", "安装 Guide", "A", "A-2"]
            .into_iter()
            .enumerate()
            .map(|(line, title)| Heading {
                line,
                title: title.into(),
                ..Default::default()
            })
            .collect();
        for (line, anchor) in ["a", "a-1", "a-2", "a-1-1", "安装-guide", "a-3", "a-2-1"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(heading_line(&headings, anchor), Some(line));
        }
        assert_eq!(heading_line(&headings, "none"), None);
    }
}
