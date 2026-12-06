//! Document-wide inline context. Built once per worker parse, shared by visible rows.
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Definitions {
    links: HashMap<String, (String, String)>,
    pub footnotes: HashMap<String, Footnote>,
    pub(crate) footnote_rows: HashMap<usize, String>,
}

#[derive(Clone, Debug)]
pub struct Footnote {
    pub number: usize,
    pub definition_row: Option<usize>,
    pub reference_row: Option<usize>,
}

fn label(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl Definitions {
    pub fn is_empty(&self) -> bool {
        self.links.is_empty() && self.footnotes.is_empty()
    }

    /// Most documents have only inline links, not reference definitions or
    /// footnotes. Reject that case with a streaming byte scan, without
    /// flattening a large Rope or building a second Markdown parse.
    pub(crate) fn from_rope(rope: &text::Rope) -> Self {
        let mut previous = None;
        for chunk in rope.chunks() {
            let bytes = chunk.as_bytes();
            let crosses_boundary = matches!(
                (previous, bytes.first().copied()),
                (Some(b']'), Some(b':')) | (Some(b'['), Some(b'^'))
            );
            if crosses_boundary || chunk.contains("]:") || chunk.contains("[^") {
                return Self::parse(&rope.to_string());
            }
            previous = bytes.last().copied().or(previous);
        }
        Self::default()
    }

    pub fn footnote_definition_at(&self, row: usize) -> Option<&str> {
        self.footnote_rows.get(&row).map(String::as_str)
    }

    pub(crate) fn shift_rows(&mut self, offset: usize) {
        for note in self.footnotes.values_mut() {
            note.definition_row = note.definition_row.map(|row| row + offset);
            note.reference_row = note.reference_row.map(|row| row + offset);
        }
        self.footnote_rows = self
            .footnote_rows
            .drain()
            .map(|(row, name)| (row + offset, name))
            .collect();
    }

    pub fn parse(source: &str) -> Self {
        let parser = Parser::new_ext(source, Options::ENABLE_FOOTNOTES);
        let mut result = Self::default();
        for (name, definition) in parser.reference_definitions().iter() {
            result.links.insert(
                label(name),
                (
                    definition.dest.to_string(),
                    definition.title.as_deref().unwrap_or_default().to_owned(),
                ),
            );
        }
        let (mut scanned, mut row) = (0, 0);
        let mut next_number = 1;
        for (event, range) in parser.into_offset_iter() {
            let (name, definition) = match event {
                Event::FootnoteReference(name) => (name, false),
                Event::Start(Tag::FootnoteDefinition(name)) => (name, true),
                _ => continue,
            };
            // Relevant parser events are in source order. Do not allocate a
            // per-line index for documents that contain only a few definitions.
            row += source[scanned..range.start]
                .bytes()
                .filter(|&byte| byte == b'\n')
                .count();
            scanned = range.start;
            let note = result
                .footnotes
                .entry(name.to_string())
                .or_insert(Footnote {
                    number: 0,
                    definition_row: None,
                    reference_row: None,
                });
            if definition {
                note.definition_row = Some(row);
                result.footnote_rows.insert(row, name.to_string());
            } else {
                if note.number == 0 {
                    note.number = next_number;
                    next_number += 1;
                }
                note.reference_row.get_or_insert(row);
            }
        }
        let mut unreferenced: Vec<_> = result
            .footnotes
            .values_mut()
            .filter(|note| note.number == 0)
            .collect();
        unreferenced.sort_by_key(|note| note.definition_row);
        for note in unreferenced {
            note.number = next_number;
            next_number += 1;
        }
        result
    }

    pub(crate) fn link(
        &self,
        name: &str,
    ) -> Option<(
        pulldown_cmark::CowStr<'static>,
        pulldown_cmark::CowStr<'static>,
    )> {
        self.links
            .get(&label(name))
            .map(|(url, title)| (url.clone().into(), title.clone().into()))
    }

    /// Pulldown recognizes references only when a definition is in its input.
    /// Add context for names on this bounded line, not the whole document.
    pub(crate) fn inline_source(&self, source: &str) -> String {
        let mut result = source.to_owned();
        for (start, _) in source.match_indices("[^") {
            if let Some(end) = source[start + 2..].find(']') {
                let name = &source[start + 2..start + 2 + end];
                if self.footnotes.contains_key(name) {
                    result.push_str(&format!("\n\n[^{name}]: context\n"));
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::Definitions;

    #[test]
    fn streaming_negative_check_preserves_references_and_footnotes() {
        for padding in (0..2048).step_by(17) {
            for body in [
                "plain [inline](https://example.com) **bold**\n",
                "[label]: /target \"title\"\n\n[label]\n",
                "reference [^missing]\n",
                "[^note]: content\n\nreference [^note]\n",
            ] {
                let source = format!("{}\n{body}{}", "a".repeat(padding), "text\n".repeat(300));
                let expected = Definitions::parse(&source);
                let actual = Definitions::from_rope(&text::Rope::from_str(&source));
                assert_eq!(actual.links, expected.links);
                assert_eq!(actual.footnote_rows, expected.footnote_rows);
                assert_eq!(actual.footnotes.len(), expected.footnotes.len());
                for (name, note) in &expected.footnotes {
                    let actual = &actual.footnotes[name];
                    assert_eq!(actual.number, note.number);
                    assert_eq!(actual.definition_row, note.definition_row);
                    assert_eq!(actual.reference_row, note.reference_row);
                }
            }
        }
    }
}
