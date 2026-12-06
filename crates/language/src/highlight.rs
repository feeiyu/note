//! Extend the inline parser's text events, not the raw Markdown. This keeps
//! code, link destinations, escapes and source offsets intact.
use pulldown_cmark::{Event, LinkType, Tag};
use std::{collections::BTreeMap, ops::Range};

pub(super) enum Inline<'a> {
    Markdown(Event<'a>),
    MarkStart,
    MarkEnd,
}

impl<'a> Inline<'a> {
    /// Both preview and source-mapped projection paint the same overlay.
    /// Nested pairs still have their own source ranges, but one background
    /// covers them; painting the nested part twice would darken it.
    pub(super) fn into_markdown(
        self,
        line: &mut crate::RichLine,
        marks: &mut Vec<usize>,
    ) -> Option<Event<'a>> {
        match self {
            Self::Markdown(e) => return Some(e),
            Self::MarkStart => marks.push(line.text.len()),
            Self::MarkEnd => {
                if let Some(start) = marks.pop()
                    && marks.is_empty()
                    && start < line.text.len()
                {
                    line.spans.push(crate::Span {
                        bytes: start..line.text.len(),
                        style: crate::Style::Highlight,
                    });
                }
            }
        }
        None
    }
}

type Located<T> = (T, Range<usize>);

pub(super) fn events<'a>(
    source: &'a str,
    mut events: Vec<Located<Event<'a>>>,
) -> impl Iterator<Item = Located<Inline<'a>>> {
    let mut expanded = Vec::new();
    if source.contains("==") {
        let mut pairs = BTreeMap::new();
        // Pair only within one Markdown container, allowing well-nested
        // emphasis inside a highlight but never across siblings/paragraphs.
        let mut scopes = vec![(None, false)];
        for (event, range) in &events {
            let (pending, literal) = scopes.last_mut().unwrap();
            match event {
                Event::Start(tag) => {
                    let literal = *literal
                        || matches!(
                            tag,
                            Tag::CodeBlock(_)
                                | Tag::Image { .. }
                                | Tag::Link {
                                    link_type: LinkType::Autolink | LinkType::Email,
                                    ..
                                }
                        );
                    scopes.push((None, literal));
                }
                Event::End(_) => {
                    scopes.pop();
                }
                Event::Text(text) if !*literal && source[range.clone()] == **text => {
                    let mut urls = crate::projection::bare_urls(text).peekable();
                    for (offset, _) in text.match_indices("==") {
                        while urls.next_if(|r| r.end <= offset).is_some() {}
                        if urls.peek().is_some_and(|r| r.contains(&offset)) {
                            continue;
                        }
                        let start = range.start + offset;
                        let before = &source[..start];
                        let after = &source[start + 2..];
                        if before.ends_with('=')
                            || after.starts_with('=')
                            || before.bytes().rev().take_while(|&b| b == b'\\').count() % 2 != 0
                        {
                            continue;
                        }
                        if !before.ends_with(char::is_whitespace)
                            && let Some(open) = pending.take()
                        {
                            pairs.insert(open, (true, open..start + 2));
                            pairs.insert(start, (false, open..start + 2));
                        } else if !after.is_empty() && !after.starts_with(char::is_whitespace) {
                            *pending = Some(start);
                        }
                    }
                }
                Event::SoftBreak | Event::HardBreak => *pending = None,
                _ => {}
            }
        }
        if !pairs.is_empty() {
            for (event, range) in std::mem::take(&mut events) {
                if !matches!(event, Event::Text(_)) || pairs.range(range.clone()).next().is_none() {
                    expanded.push((Inline::Markdown(event), range));
                    continue;
                }
                let mut from = range.start;
                for (&at, (opening, full)) in pairs.range(range.clone()) {
                    if from < at {
                        expanded.push((
                            Inline::Markdown(Event::Text(source[from..at].into())),
                            from..at,
                        ));
                    }
                    expanded.push((
                        if *opening {
                            Inline::MarkStart
                        } else {
                            Inline::MarkEnd
                        },
                        full.clone(),
                    ));
                    from = at + 2;
                }
                if from < range.end {
                    expanded.push((
                        Inline::Markdown(Event::Text(source[from..range.end].into())),
                        from..range.end,
                    ));
                }
            }
        }
    }
    events
        .into_iter()
        .map(|(e, r)| (Inline::Markdown(e), r))
        .chain(expanded)
}

#[cfg(test)]
mod tests {
    use crate::{Projection, Style, inline_preview};

    #[test]
    fn highlight_composes_and_preserves_mappings_in_prose_and_cells() {
        let source = "a ==中文 &amp; **bold**== and ==🦀==.";
        assert_eq!(inline_preview(source).text, "a 中文 & bold and 🦀.");
        for p in [
            Projection::markdown(source, false),
            Projection::inline(source),
        ] {
            assert_eq!(p.rich.text, "a 中文 & bold and 🦀.");
            let styled = |style| {
                p.rich
                    .spans
                    .iter()
                    .filter(|s| s.style == style)
                    .map(|s| &p.rich.text[s.bytes.clone()])
                    .collect::<Vec<_>>()
            };
            assert_eq!(styled(Style::Highlight), ["中文 & bold", "🦀"]);
            assert_eq!(styled(Style::Bold), ["bold"]);
            assert_eq!(
                p.deletion("a ==".len(), false),
                Some("a ==".len().."a ==中".len())
            );
            let revealed = p.reveal_inline(source, source.find("bold").unwrap());
            assert_eq!(revealed.rich.text, "a ==中文 &amp; **bold**== and 🦀.");
        }
        assert_eq!(
            Projection::clear_formats("==中文== and `==x==`", 2..8),
            "中文 and `==x==`"
        );
    }

    #[test]
    fn nested_highlights_paint_once_in_both_preview_paths() {
        let source = "==outer **==inner==** end==";
        for rich in [
            inline_preview(source),
            Projection::markdown(source, false).rich,
        ] {
            assert_eq!(rich.text, "outer inner end");
            let marked: Vec<_> = rich
                .spans
                .iter()
                .filter(|s| s.style == Style::Highlight)
                .map(|s| &rich.text[s.bytes.clone()])
                .collect();
            assert_eq!(marked, ["outer inner end"]);
        }
    }

    #[test]
    fn literal_syntax_does_not_become_highlight() {
        for source in [
            r"\==escaped==",
            "==open",
            "====",
            "a == b == c",
            "`==code==`",
            "[label](https://host/==destination==)",
            "<https://host/==literal==>",
            "https://host/==literal==",
            "**==one** *two==*",
        ] {
            let p = Projection::markdown(source, false);
            assert!(
                !p.rich.spans.iter().any(|s| s.style == Style::Highlight),
                "{source}"
            );
        }
    }
}
