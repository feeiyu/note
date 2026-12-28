//! Spreadsheet interchange uses a real HTML grid. Never infer spans from
//! empty TSV fields: an intentionally blank cell looks exactly the same.
use super::*;
use html5ever::tokenizer::{BufferQueue, StartTag, Token, TokenSink, TokenSinkResult, Tokenizer};
use std::{cell::RefCell, fmt::Write};

pub(super) fn spreadsheet_value(text: &str) -> String {
    match text.trim() {
        marker @ ("<" | ">" | "^") => format!("\\{marker}"),
        _ => escape_cell_input(text),
    }
}

#[derive(Default)]
struct Grid {
    inside: bool,
    complete: bool,
    skip_until: Option<&'static str>,
    row: Option<Vec<String>>,
    cell: Option<(usize, String)>,
    remaining: Vec<usize>,
    rows: Vec<Vec<String>>,
}

impl Grid {
    fn token(&mut self, token: Token) -> Option<()> {
        if let Some(end) = self.skip_until {
            if let Token::TagToken(tag) = token
                && tag.kind != StartTag
                && &*tag.name == end
            {
                self.skip_until = None;
            }
            return Some(());
        }
        let tag = match token {
            Token::CharacterTokens(text) => {
                if let Some((_, cell)) = &mut self.cell {
                    cell.push_str(&text);
                } else if !text.trim().is_empty() {
                    // Don't replace a mixed selection of prose and a table
                    // with only the table.
                    return None;
                }
                return Some(());
            }
            Token::TagToken(tag) => tag,
            _ => return Some(()),
        };
        let start = tag.kind == StartTag;
        match (&*tag.name, start) {
            ("table", true) if !self.inside && !self.complete => self.inside = true,
            ("table", false) if self.inside && self.row.is_none() => {
                self.inside = false;
                self.complete = true;
            }
            ("table", _) => return None,
            ("head", true) if !self.inside => self.skip_until = Some("head"),
            ("style", true) if !self.inside => self.skip_until = Some("style"),
            _ if !self.inside => {}
            ("tr", true) if self.row.is_none() && self.rows.len() < MAX_TABLE_EDIT_ROWS - 1 => {
                // Excel may append a hidden zero-height row just to specify
                // widths for columns covered by a colspan.
                if tag.attrs.iter().any(|a| {
                    &*a.name.local == "style"
                        && a.value.split(';').any(|rule| {
                            rule.split_once(':').is_some_and(|(name, value)| {
                                name.trim().eq_ignore_ascii_case("display")
                                    && value.trim().eq_ignore_ascii_case("none")
                            })
                        })
                }) {
                    self.skip_until = Some("tr");
                } else {
                    self.row = Some(Vec::new());
                }
            }
            ("tr", false) if self.cell.is_none() => {
                let mut row = self.row.take()?;
                while self.remaining.get(row.len()).is_some_and(|n| *n > 0) {
                    row.push("^".into());
                }
                if row.is_empty()
                    || row.len() != self.remaining.len()
                    || self
                        .rows
                        .first()
                        .is_some_and(|first| first.len() != row.len())
                {
                    return None;
                }
                for count in &mut self.remaining {
                    *count -= 1;
                }
                self.rows.push(row);
            }
            ("td" | "th", true) if self.cell.is_none() => {
                let span = |name: &str, limit| {
                    let n = tag
                        .attrs
                        .iter()
                        .find(|a| &*a.name.local == name)
                        .map_or(Some(1), |a| a.value.trim().parse::<usize>().ok())?;
                    (1..=limit).contains(&n).then_some(n)
                };
                let width = span("colspan", MAX_TABLE_COLUMNS)?;
                let height = span("rowspan", MAX_TABLE_EDIT_ROWS - 1)?;
                let row = self.row.as_mut()?;
                while self.remaining.get(row.len()).is_some_and(|n| *n > 0) {
                    row.push("^".into());
                }
                let end = row.len() + width;
                if end > MAX_TABLE_COLUMNS {
                    return None;
                }
                self.remaining.resize(self.remaining.len().max(end), 0);
                let slots = &mut self.remaining[row.len()..end];
                if slots.iter().any(|n| *n > 0) {
                    return None;
                }
                slots.fill(height);
                self.cell = Some((row.len(), String::new()));
                row.resize(end, "<".into());
            }
            ("td" | "th", false) => {
                let (first, value) = self.cell.take()?;
                let row = self.row.as_mut()?;
                row[first] = spreadsheet_value(value.trim());
            }
            ("tr" | "td" | "th", _) => return None,
            ("br", true) => self.cell.as_mut()?.1.push('\n'),
            ("script" | "style" | "img", _) => return None,
            _ => {}
        }
        Some(())
    }
}

struct Sink(RefCell<Option<Grid>>);

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut grid = self.0.borrow_mut();
        if let Some(state) = grid.as_mut()
            && state.token(token).is_none()
        {
            *grid = None;
        }
        TokenSinkResult::Continue
    }
}

pub fn table_from_html(html: &str, eol: &str) -> Option<String> {
    if html.len() > MAX_TABLE_EDIT_BYTES {
        return None;
    }
    let html = html
        .split_once("<!--StartFragment-->")
        .and_then(|(_, rest)| rest.split_once("<!--EndFragment-->"))
        .map_or(html, |(fragment, _)| fragment);
    let input = BufferQueue::default();
    input.push_back(html.into());
    let tokenizer = Tokenizer::new(
        Sink(RefCell::new(Some(Grid::default()))),
        Default::default(),
    );
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let grid = tokenizer.sink.0.into_inner()?;
    let columns = grid.rows.first()?.len();
    if !grid.complete
        || grid.remaining.iter().any(|n| *n != 0)
        || (columns == 1 && grid.rows.len() == 1)
    {
        return None;
    }
    let mut table = String::new();
    for (i, cells) in grid.rows.iter().enumerate() {
        let line = serialize(cells, eol);
        if line.len() > MAX_TABLE_LINE_BYTES {
            return None;
        }
        table.push_str(&line);
        if i == 0 {
            table.push_str(&serialize(&vec!["---".into(); columns], eol));
        }
        if table.len() > MAX_TABLE_EDIT_BYTES {
            return None;
        }
    }
    Some(table)
}

impl TableInfo {
    /// Return HTML for spreadsheets and tab-separated text for plain clients.
    pub fn clipboard(&self, snapshot: &Snapshot, rect: TableRect) -> Option<(String, String)> {
        self.bounded_range(snapshot)?;
        if !self.contains_rect(rect) {
            return None;
        }
        let spans = self.spans(snapshot);
        let rect = spans.expand(rect);
        let mut html = String::from("<table>");
        let mut text = String::new();
        for row in (rect.top..=rect.bottom).filter(|r| *r != self.delimiter_row()) {
            let source = table_line(snapshot, row)?;
            let cells = table_cells(&source)?;
            html.push_str("<tr>");
            if row != rect.top {
                text.push_str("\r\n");
            }
            for col in rect.left..=rect.right {
                if col != rect.left {
                    text.push('\t');
                }
                let span = spans.get(row, col);
                let r = span.rect;
                if (row, col) != (r.top, r.left) {
                    continue;
                }
                let raw = cells
                    .get(span.column)
                    .map_or("", |range| &source[range.clone()]);
                let value = crate::Projection::inline(raw).rich.text;
                html.push_str("<td");
                if r.right > r.left {
                    write!(html, " colspan=\"{}\"", r.right - r.left + 1).unwrap();
                }
                if r.bottom > r.top {
                    let height = self.visible_rows(r);
                    write!(html, " rowspan=\"{height}\"").unwrap();
                }
                html.push('>');
                html.push_str(
                    &value
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;")
                        .replace('\n', "<br style=\"mso-data-placement:same-cell\">"),
                );
                html.push_str("</td>");
                if value.contains(['\t', '\n', '\r', '"']) {
                    write!(text, "\"{}\"", value.replace('"', "\"\"")).unwrap();
                } else {
                    text.push_str(&value);
                }
            }
            html.push_str("</tr>");
        }
        html.push_str("</table>");
        Some((html, text))
    }
}
