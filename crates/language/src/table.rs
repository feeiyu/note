//! GFM table coordinates and bounded structural edits. Cell typing edits the
//! original byte range; only explicit row/column operations serialize rows.
use crate::Snapshot;
use std::ops::Range;

mod clipboard;
mod spans;
pub use clipboard::table_from_html;
pub use spans::{TableRect, TableSpan, TableSpans};

pub const MAX_TABLE_COLUMNS: usize = 64;
pub const MAX_TABLE_EDIT_ROWS: usize = 4096;
pub const MAX_TABLE_LINE_BYTES: usize = 64 * 1024;
const MAX_TABLE_EDIT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Alignment {
    #[default]
    Left,
    Center,
    Right,
}

impl Alignment {
    fn marker(self) -> &'static str {
        match self {
            Self::Left => ":---",
            Self::Center => ":---:",
            Self::Right => "---:",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableInfo {
    pub lines: Range<usize>,
    pub alignments: Vec<Alignment>,
}

#[derive(Clone, Debug)]
pub struct TableCell {
    pub row: usize,
    pub column: usize,
    pub bytes: Range<usize>,
    pub slot: Range<usize>,
}

#[derive(Clone, Copy)]
pub enum TableAction {
    Merge(TableRect),
    Split,
    InsertRowBefore,
    InsertRow,
    DeleteRow,
    InsertColumnBefore,
    InsertColumn,
    DeleteColumn,
    Align(Alignment),
    DuplicateRow,
    DuplicateColumn,
    SortColumn { descending: bool },
    MoveRow(usize),
    MoveColumn(usize),
}

pub struct TableEdit {
    pub bytes: Range<usize>,
    pub text: String,
    pub caret: usize,
}

pub fn table_line(snapshot: &Snapshot, row: usize) -> Option<String> {
    let line = snapshot.rope.get_line(row)?;
    (line.len_bytes() <= MAX_TABLE_LINE_BYTES)
        .then(|| line.to_string().trim_end_matches(['\r', '\n']).to_owned())
}

/// Content byte ranges, excluding optional outer pipes and cell padding.
/// An escaped pipe does not split a cell (including inside a code span).
fn table_slots(source: &str) -> Option<Vec<Range<usize>>> {
    let start = source.len() - source.trim_start().len();
    let end = source.trim_end().len();
    if start >= end {
        return None;
    }
    let mut pipes = Vec::new();
    let mut escaped = false;
    for (index, byte) in source.bytes().enumerate().take(end).skip(start) {
        if byte == b'|' && !escaped {
            pipes.push(index);
        }
        escaped = byte == b'\\' && !escaped;
    }
    if pipes.is_empty() {
        return None;
    }
    let first = if pipes.first() == Some(&start) {
        start + 1
    } else {
        start
    };
    let last = if pipes.last() == Some(&(end - 1)) {
        end - 1
    } else {
        end
    };
    if first > last {
        return None;
    }
    let mut ranges = Vec::new();
    let mut previous = first;
    for next in pipes
        .into_iter()
        .filter(|p| *p >= first && *p < last)
        .chain([last])
    {
        ranges.push(previous..next);
        previous = next + 1;
    }
    (ranges.len() <= MAX_TABLE_COLUMNS).then_some(ranges)
}

pub fn table_cells(source: &str) -> Option<Vec<Range<usize>>> {
    Some(
        table_slots(source)?
            .into_iter()
            .map(|range| {
                let raw = &source[range.clone()];
                let lo = range.start + raw.len() - raw.trim_start().len();
                let hi = (range.start + raw.trim_end().len()).max(lo);
                lo..hi
            })
            .collect(),
    )
}

pub fn table_alignments(source: &str) -> Option<Vec<Alignment>> {
    table_cells(source)?
        .into_iter()
        .map(|range| {
            let text = &source[range];
            let hyphens = text.trim_matches(':');
            if hyphens.len() < 3 || !hyphens.bytes().all(|b| b == b'-') {
                return None;
            }
            Some(if text.starts_with(':') && text.ends_with(':') {
                Alignment::Center
            } else if text.ends_with(':') {
                Alignment::Right
            } else {
                Alignment::Left
            })
        })
        .collect()
}

pub fn escape_cell_input(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace("\r\n", "<br/>")
        .replace(['\r', '\n'], "<br/>")
}

pub fn table_from_header(source: &str, eol: &str) -> Option<crate::LineEdit> {
    if !source.trim().starts_with('|') || !source.trim().ends_with('|') {
        return None;
    }
    let columns = table_cells(source)?.len();
    if table_alignments(source).is_some() {
        return None;
    }
    let delimiter = serialize(&vec!["---".to_owned(); columns], eol);
    let body = serialize(&vec![String::new(); columns], eol);
    let caret = eol.len() + delimiter.len() + table_cells(&body)?[0].start;
    Some(crate::LineEdit {
        range: source.len()..source.len(),
        text: format!("{eol}{delimiter}{body}"),
        caret,
    })
}

fn serialize(cells: &[String], eol: &str) -> String {
    format!("| {} |{eol}", cells.join(" | "))
}

/// Excel quotes cells containing tabs or line breaks and doubles embedded quotes.
/// Leave the separator for the caller so a final tab still creates an empty cell.
fn tsv_cell(input: &mut &str) -> Option<String> {
    let Some(mut rest) = input.strip_prefix('"') else {
        let end = input.find(['\t', '\r', '\n']).unwrap_or(input.len());
        let cell = &input[..end];
        *input = &input[end..];
        return Some(clipboard::spreadsheet_value(cell));
    };
    let mut cell = String::new();
    loop {
        let (part, after) = rest.split_once('"')?;
        cell.push_str(part);
        if let Some(next) = after.strip_prefix('"') {
            cell.push('"');
            rest = next;
        } else {
            *input = after;
            return Some(clipboard::spreadsheet_value(&cell));
        }
    }
}

/// Only convert a complete rectangular selection. A single column cannot be
/// distinguished from ordinary multiline text on the plain-text clipboard.
pub fn table_from_tsv(mut input: &str, eol: &str) -> Option<String> {
    // Leading tabs alone are usually indentation, not column separators.
    if input.len() > MAX_TABLE_EDIT_BYTES
        || !input
            .split(['\r', '\n'])
            .any(|line| line.trim_start().contains('\t'))
    {
        return None;
    }
    let mut table = String::new();
    let mut columns = 0;
    let mut rows = 0;
    while !input.is_empty() {
        let mut cells = Vec::new();
        loop {
            if cells.len() == MAX_TABLE_COLUMNS {
                return None;
            }
            cells.push(tsv_cell(&mut input)?);
            let Some(next) = input.strip_prefix('\t') else {
                break;
            };
            input = next;
        }
        if !input.is_empty() {
            input = input
                .strip_prefix("\r\n")
                .or_else(|| input.strip_prefix(['\r', '\n']))?;
        }
        if cells.len() < 2 || (rows > 0 && cells.len() != columns) {
            return None;
        }
        let line = serialize(&cells, eol);
        if line.len() > MAX_TABLE_LINE_BYTES {
            return None;
        }
        table.push_str(&line);
        if rows == 0 {
            columns = cells.len();
            table.push_str(&serialize(&vec!["---".to_owned(); columns], eol));
        }
        rows += 1;
        if rows + 1 > MAX_TABLE_EDIT_ROWS || table.len() > MAX_TABLE_EDIT_BYTES {
            return None;
        }
    }
    Some(table)
}

impl TableInfo {
    /// Recover a table from a contiguous pipe-row group, including empty rows
    /// that tree-sitter-md may currently place under ERROR nodes.
    pub fn discover(snapshot: &Snapshot, row: usize) -> Option<Self> {
        let mut budget = MAX_TABLE_EDIT_BYTES;
        let mut read = |row| -> Result<Option<String>, ()> {
            let source = table_line(snapshot, row).ok_or(())?;
            if table_cells(&source).is_none() {
                return Ok(None);
            }
            budget = budget.checked_sub(source.len()).ok_or(())?;
            Ok(Some(source))
        };
        let mut rows = vec![(row, read(row).ok()??)];
        let mut first = row;
        while first > 0 {
            let Some(source) = read(first - 1).ok()? else {
                break;
            };
            if rows.len() >= MAX_TABLE_EDIT_ROWS {
                return None;
            }
            first -= 1;
            rows.push((first, source));
        }
        rows.reverse();
        let mut last = row;
        while last + 1 < snapshot.rope.len_lines() {
            let Some(source) = read(last + 1).ok()? else {
                break;
            };
            if rows.len() >= MAX_TABLE_EDIT_ROWS {
                return None;
            }
            last += 1;
            rows.push((last, source));
        }
        for pair in rows.windows(2) {
            if let Some(alignments) = table_alignments(&pair[1].1)
                && table_cells(&pair[0].1)?.len() == alignments.len()
            {
                return Some(Self {
                    lines: pair[0].0..last + 1,
                    alignments,
                });
            }
        }
        None
    }

    pub fn from_lines(snapshot: &Snapshot, lines: Range<usize>) -> Option<Self> {
        if lines.len() < 2 {
            return None;
        }
        let header = table_cells(&table_line(snapshot, lines.start)?)?;
        let alignments = table_alignments(&table_line(snapshot, lines.start + 1)?)?;
        (header.len() == alignments.len()).then_some(Self { lines, alignments })
    }

    pub fn delimiter_row(&self) -> usize {
        self.lines.start + 1
    }

    /// Never apply a structural edit to a prefix truncated by parser recovery
    /// or a bounded scan: trailing source rows would otherwise be left behind.
    pub fn is_complete(&self, snapshot: &Snapshot) -> bool {
        if self.lines.end >= snapshot.rope.len_lines() {
            return true;
        }
        table_line(snapshot, self.lines.end).is_some_and(|line| table_cells(&line).is_none())
    }

    pub fn cells(&self, snapshot: &Snapshot, row: usize) -> Option<Vec<TableCell>> {
        if !self.lines.contains(&row) || row == self.delimiter_row() {
            return None;
        }
        let source = table_line(snapshot, row)?;
        let start = snapshot.rope.line_to_byte(row);
        Some(
            table_cells(&source)?
                .into_iter()
                .zip(table_slots(&source)?)
                .take(self.alignments.len())
                .enumerate()
                .map(|(column, (range, slot))| TableCell {
                    row,
                    column,
                    bytes: start + range.start..start + range.end,
                    slot: start + slot.start..start + slot.end,
                })
                .collect(),
        )
    }

    pub fn cell_at(&self, snapshot: &Snapshot, byte: usize) -> Option<TableCell> {
        let row = snapshot.rope.byte_to_line(byte);
        let cells = self.cells(snapshot, row)?;
        cells
            .iter()
            .find(|c| byte >= c.slot.start && byte <= c.slot.end)
            .or_else(|| cells.iter().find(|c| byte < c.bytes.start))
            .or_else(|| cells.last())
            .cloned()
    }

    pub fn eol(&self, snapshot: &Snapshot) -> &'static str {
        let line = snapshot.rope.line(self.lines.start);
        if line.len_chars() >= 2 && line.char(line.len_chars() - 2) == '\r' {
            "\r\n"
        } else {
            "\n"
        }
    }

    pub fn edit(
        &self,
        snapshot: &Snapshot,
        row: usize,
        column: usize,
        action: TableAction,
    ) -> Result<TableEdit, &'static str> {
        if !self.is_complete(snapshot) {
            return Err("表格索引不完整，请等待解析完成或切换源码模式");
        }
        if !self.lines.contains(&row)
            || row == self.delimiter_row()
            || column >= self.alignments.len()
        {
            return Err("表格位置无效");
        }
        let spans = self.spans(snapshot);
        match action {
            TableAction::Merge(rect) => return self.edit_span(snapshot, &spans, rect, true),
            TableAction::Split => {
                let span = spans.get(row, column);
                return self.edit_span(snapshot, &spans, span.rect, false);
            }
            _ if spans.would_break(row, column, action) => {
                return Err("此操作会破坏合并单元格，请先拆分");
            }
            _ => {}
        }
        let eol = self.eol(snapshot);
        let columns = self.alignments.len();
        if matches!(
            action,
            TableAction::InsertRow | TableAction::InsertRowBefore | TableAction::DuplicateRow
        ) {
            let next = if row == self.lines.start {
                row + 2
            } else if matches!(action, TableAction::InsertRowBefore) {
                row
            } else {
                row + 1
            };
            let byte = if next >= snapshot.rope.len_lines() {
                snapshot.rope.len_bytes()
            } else {
                snapshot.rope.line_to_byte(next)
            };
            let prefix = if byte > 0 && snapshot.rope.byte(byte - 1) != b'\n' {
                eol
            } else {
                ""
            };
            let content = if matches!(action, TableAction::DuplicateRow) {
                let source = table_line(snapshot, row).ok_or("表格行过长")?;
                let cells = table_cells(&source).ok_or("无效表格行")?;
                cells.into_iter().map(|r| source[r].to_owned()).collect()
            } else {
                vec![String::new(); columns]
            };
            let text = format!("{prefix}{}", serialize(&content, eol));
            let cell = table_cells(text.trim_start_matches(['\r', '\n'])).unwrap()[column].start;
            return Ok(TableEdit {
                bytes: byte..byte,
                caret: prefix.len() + cell,
                text,
            });
        }
        if matches!(action, TableAction::DeleteRow) {
            if row <= self.delimiter_row() {
                return Err("表头不能删除；可在源码模式删除整个表格");
            }
            let start = snapshot.rope.line_to_byte(row);
            let end = start + snapshot.rope.line(row).len_bytes();
            let text = if self.lines.len() == 3 {
                serialize(&vec![String::new(); columns], eol)
            } else {
                String::new()
            };
            return Ok(TableEdit {
                bytes: start..end,
                caret: 0,
                text,
            });
        }
        if matches!(action, TableAction::DeleteColumn) && columns == 1 {
            return Err("至少保留一列");
        }
        if matches!(
            action,
            TableAction::InsertColumn
                | TableAction::InsertColumnBefore
                | TableAction::DuplicateColumn
        ) && columns >= MAX_TABLE_COLUMNS
        {
            return Err("表格最多支持 64 列");
        }
        if let TableAction::Align(alignment) = action {
            let mut alignments = self.alignments.clone();
            alignments[column] = alignment;
            let row = self.delimiter_row();
            let start = snapshot.rope.line_to_byte(row);
            return Ok(TableEdit {
                bytes: start..start + snapshot.rope.line(row).len_bytes(),
                text: serialize(
                    &alignments
                        .iter()
                        .map(|a| a.marker().to_owned())
                        .collect::<Vec<_>>(),
                    eol,
                ),
                caret: 0,
            });
        }
        if self.lines.len() > MAX_TABLE_EDIT_ROWS {
            return Err("表格过大，请在源码模式调整列");
        }
        let start = snapshot.rope.line_to_byte(self.lines.start);
        let end = if self.lines.end >= snapshot.rope.len_lines() {
            snapshot.rope.len_bytes()
        } else {
            snapshot.rope.line_to_byte(self.lines.end)
        };
        if end - start > MAX_TABLE_EDIT_BYTES {
            return Err("表格过大，请在源码模式调整列");
        }
        if matches!(
            action,
            TableAction::SortColumn { .. } | TableAction::MoveRow(_)
        ) {
            let first = self.delimiter_row() + 1;
            let mut rows = (first..self.lines.end)
                .map(|r| table_line(snapshot, r).ok_or("表格行过长"))
                .collect::<Result<Vec<_>, _>>()?;
            match action {
                TableAction::MoveRow(target) => {
                    if row < first || !(first..self.lines.end).contains(&target) {
                        return Err("只能在数据行之间拖动");
                    }
                    let moved = rows.remove(row - first);
                    rows.insert(target - first, moved);
                }
                TableAction::SortColumn { descending } => {
                    let key = |s: &String| {
                        table_cells(s)
                            .and_then(|cells| cells.get(column).cloned())
                            .map(|r| s[r].trim().to_owned())
                            .unwrap_or_default()
                    };
                    let numeric = rows
                        .iter()
                        .all(|s| key(s).parse::<f64>().is_ok_and(f64::is_finite));
                    rows.sort_by(|a, b| {
                        let (a, b) = (key(a), key(b));
                        let order = if numeric {
                            a.parse::<f64>()
                                .unwrap()
                                .total_cmp(&b.parse::<f64>().unwrap())
                        } else {
                            a.cmp(&b)
                        };
                        if descending { order.reverse() } else { order }
                    });
                }
                _ => unreachable!(),
            }
            let mut text = String::new();
            for r in self.lines.start..first {
                text.push_str(&table_line(snapshot, r).ok_or("表格行过长")?);
                text.push_str(eol);
            }
            for source in rows {
                text.push_str(&source);
                text.push_str(eol);
            }
            return Ok(TableEdit {
                bytes: start..end,
                text,
                caret: 0,
            });
        }
        if let TableAction::MoveColumn(target) = action
            && target >= columns
        {
            return Err("目标列无效");
        }
        let mut text = String::new();
        let mut caret = 0;
        for current in self.lines.clone() {
            let source = table_line(snapshot, current).ok_or("表格行过长")?;
            let ranges = table_cells(&source).ok_or("无效表格行")?;
            // Preserve extra source cells even if GFM does not display them.
            let mut cells: Vec<_> = ranges.into_iter().map(|r| source[r].to_owned()).collect();
            cells.resize(cells.len().max(columns), String::new());
            let target = if matches!(
                action,
                TableAction::InsertColumn | TableAction::InsertColumnBefore
            ) {
                let target = column + usize::from(matches!(action, TableAction::InsertColumn));
                cells.insert(
                    target,
                    if current == self.delimiter_row() {
                        "---".into()
                    } else {
                        String::new()
                    },
                );
                target
            } else if matches!(action, TableAction::DuplicateColumn) {
                cells.insert(column + 1, cells[column].clone());
                column + 1
            } else if let TableAction::MoveColumn(target) = action {
                let moved = cells.remove(column);
                cells.insert(target, moved);
                target
            } else {
                cells.remove(column);
                column.min(columns - 2)
            };
            let serialized = serialize(&cells, eol);
            if current == row {
                caret = text.len() + table_cells(&serialized).unwrap()[target].start;
            }
            text.push_str(&serialized);
        }
        Ok(TableEdit {
            bytes: start..end,
            text,
            caret,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use text::Rope;
    fn snapshot(text: &str) -> Snapshot {
        Snapshot {
            rope: Rope::from_str(text),
            revision: 0,
        }
    }

    #[test]
    fn cells_keep_utf8_coordinates_empty_cells_and_escaped_pipes() {
        let source = r"| 中文 | a\|b | `c\|d` |  |";
        let ranges = table_cells(source).unwrap();
        assert_eq!(
            ranges
                .iter()
                .map(|r| &source[r.clone()])
                .collect::<Vec<_>>(),
            ["中文", r"a\|b", r"`c\|d`", ""]
        );
        assert_eq!(table_cells("a | b").unwrap(), [0..1, 4..5]);
        assert_eq!(escape_cell_input("a|b\nc\\d"), r"a\|b<br/>c\\d");
        assert_eq!(escape_cell_input("a\r\nb\rc"), "a<br/>b<br/>c");
    }

    #[test]
    fn spans_resolve_directions_rectangles_and_literals() {
        let s = snapshot(
            "| > | 标题 | < | D |\n| --- | --- | --- | --- |\n| ^ | ^ | ^ | d |\n| a | < | b | < |\n| ^ | c | ^ | < |\n| \\> | \\< | \\^ | `^` |",
        );
        let table = TableInfo::discover(&s, 2).unwrap();
        let spans = table.spans(&s);
        assert_eq!(spans.get(2, 0).owner(), (0, 1));
        assert_eq!(
            spans.get(0, 2).rect,
            TableRect {
                top: 0,
                bottom: 2,
                left: 0,
                right: 2
            }
        );
        assert_eq!(spans.get(4, 3).owner(), (3, 2));
        assert_eq!(spans.get(4, 0).owner(), (4, 0)); // not an L
        for col in 0..4 {
            assert!(!spans.get(5, col).rect.merged());
        }
        assert!(table.edit(&s, 2, 0, TableAction::DeleteRow).is_err());
        assert!(table.edit(&s, 0, 0, TableAction::InsertColumn).is_err());
        assert!(table.edit(&s, 5, 0, TableAction::InsertRow).is_ok());
    }

    #[test]
    fn merging_preserves_source_content_crlf_and_trailing_cells() {
        let s = snapshot(
            "before\r\n| A | B | C |\r\n| --- | --- | --- |\r\n| **甲** |  | 1 |\r\n| c\\|d | e | 2 | extra |",
        );
        let table = TableInfo::discover(&s, 3).unwrap();
        let rect = TableRect {
            top: 3,
            bottom: 4,
            left: 0,
            right: 1,
        };
        let merged = table.edit(&s, 3, 0, TableAction::Merge(rect)).unwrap();
        assert_eq!(
            merged.text,
            "| **甲**<br/>c\\|d<br/>e | < | 1 |\r\n| ^ | ^ | 2 | extra |"
        );
        let after = snapshot(&format!(
            "{}{}",
            s.rope.byte_slice(..merged.bytes.start),
            merged.text
        ));
        let split = table.edit(&after, 4, 1, TableAction::Split).unwrap();
        assert_eq!(
            split.text,
            "| **甲**<br/>c\\|d<br/>e |  | 1 |\r\n|  |  | 2 | extra |"
        );
    }

    #[test]
    fn excel_html_round_trip_preserves_grid_and_quotes_plain_text() {
        let input = r#"Version:1.0
            <html><body><!--StartFragment--><TABLE>
            <tr><th colspan=2 rowspan='2'>甲 &amp; 乙</th><th>C</th></tr>
            <tr><td><span>1|2</span><br>3</td></tr>
            <tr><td colspan="2">合并</td><td>&lt;</td></tr>
            <tr height=0 style="display: none"><td></td><td></td><td></td></tr>
            </TABLE><!--EndFragment--></body></html>"#;
        let md = table_from_html(input, "\n").unwrap();
        assert_eq!(
            md,
            "| 甲 & 乙 | < | C |\n| --- | --- | --- |\n| ^ | ^ | 1\\|2<br/>3 |\n| 合并 | < | \\< |\n"
        );
        let s = snapshot(&md);
        let table = TableInfo::discover(&s, 0).unwrap();
        let (html, text) = table.clipboard(&s, table.rect()).unwrap();
        assert_eq!(text, "甲 & 乙\t\tC\r\n\t\t\"1|2\n3\"\r\n合并\t\t<");
        assert!(html.contains("colspan=\"2\" rowspan=\"2\">甲 &amp; 乙"));
        assert_eq!(table_from_html(&html, "\n"), Some(md));
        assert_eq!(
            table_from_tsv("a\t<\n^\t>", "\n").unwrap(),
            "| a | \\< |\n| --- | --- |\n| \\^ | \\> |\n"
        );
        for bad in [
            "<table><tr><td rowspan=3>X</td><td>Y</td></tr></table>",
            "<table><tr><td colspan=99999>X</td></tr></table>",
            "<table><tr><td>A</td><td>B</td></tr><tr><td>C</td></tr></table>",
            "<table><tr><td>A</td><td>B</td></tr>",
            "<p>before</p><table><tr><td>A</td><td>B</td></tr></table>",
        ] {
            assert!(table_from_html(bad, "\n").is_none());
        }
    }

    #[test]
    fn spreadsheet_cells_round_trip_as_markdown_rows() {
        let input = "名称\t说明\t数量\r\n甲|乙\t\"a\t\"\"b\"\"\r\nc\\d\"\t\r\n\t\t0\r\n";
        let table = table_from_tsv(input, "\n").unwrap();
        assert_eq!(
            table,
            "| 名称 | 说明 | 数量 |\n| --- | --- | --- |\n| 甲\\|乙 | a\t\"b\"<br/>c\\\\d |  |\n|  |  | 0 |\n"
        );
        let snapshot = snapshot(&table);
        let info = TableInfo::discover(&snapshot, 0).unwrap();
        assert_eq!(info.lines, 0..4);
        assert_eq!(info.cells(&snapshot, 2).unwrap().len(), 3);
        assert_eq!(
            table_from_tsv("a\tb", "\r\n").unwrap(),
            "| a | b |\r\n| --- | --- |\r\n"
        );
    }

    #[test]
    fn spreadsheet_conversion_rejects_non_tables_and_incomplete_data() {
        for input in [
            "first\nsecond",
            "\tlet x = 1;\n\tlet y = 2;\n",
            "\"one\tcell\"",
            "one\ttwo\nthree",
            "a\tb\n\nc\td",
            "a\t\"unclosed",
            "a\t\"closed\"extra",
            &"a\t".repeat(MAX_TABLE_COLUMNS),
            &"a\tb\n".repeat(MAX_TABLE_EDIT_ROWS),
            &format!("a\t{}", "|".repeat(MAX_TABLE_LINE_BYTES / 2)),
        ] {
            assert!(table_from_tsv(input, "\n").is_none());
        }
    }

    #[test]
    fn duplicate_sort_and_move_preserve_table_structure() {
        let s = snapshot(
            "| Name | Value |\r\n| :--- | ---: |\r\n| 中文 | 10 |\r\n| a\\|b | 2 |\r\n| same | 2 |\r\n",
        );
        let table = TableInfo::from_lines(&s, 0..5).unwrap();
        let sorted = table
            .edit(&s, 0, 1, TableAction::SortColumn { descending: false })
            .unwrap();
        assert_eq!(
            sorted.text,
            "| Name | Value |\r\n| :--- | ---: |\r\n| a\\|b | 2 |\r\n| same | 2 |\r\n| 中文 | 10 |\r\n"
        );
        let descending = table
            .edit(&s, 0, 1, TableAction::SortColumn { descending: true })
            .unwrap();
        assert_eq!(descending.text, s.rope.to_string());
        let moved = table.edit(&s, 0, 0, TableAction::MoveColumn(1)).unwrap();
        assert!(
            moved
                .text
                .starts_with("| Value | Name |\r\n| ---: | :--- |\r\n")
        );
        assert!(moved.text.contains("| 2 | a\\|b |"));
        let moved = table.edit(&s, 2, 0, TableAction::MoveRow(4)).unwrap();
        assert_eq!(moved.text, sorted.text);
        assert!(table.edit(&s, 0, 0, TableAction::MoveRow(2)).is_err());
        assert!(table.edit(&s, 2, 0, TableAction::MoveRow(0)).is_err());
        assert!(table.edit(&s, 2, 0, TableAction::MoveColumn(2)).is_err());
        let copied = table.edit(&s, 3, 0, TableAction::DuplicateRow).unwrap();
        assert_eq!(copied.text, "| a\\|b | 2 |\r\n");
        let copied = table.edit(&s, 3, 1, TableAction::DuplicateColumn).unwrap();
        assert!(
            copied
                .text
                .starts_with("| Name | Value | Value |\r\n| :--- | ---: | ---: |\r\n")
        );
    }

    #[test]
    fn row_column_and_alignment_transactions_preserve_other_data() {
        let s = snapshot("| Name | Value |\r\n| :--- | ---: |\r\n| 中文 | 42 |\r\n");
        let table = TableInfo::from_lines(&s, 0..3).unwrap();
        assert_eq!(table.alignments, [Alignment::Left, Alignment::Right]);
        let edit = table.edit(&s, 2, 1, TableAction::InsertRow).unwrap();
        assert!(edit.text.ends_with("\r\n"));
        assert_eq!(edit.bytes, s.rope.len_bytes()..s.rope.len_bytes());
        let edit = table.edit(&s, 2, 0, TableAction::InsertColumn).unwrap();
        assert!(edit.text.contains("| 中文 |  | 42 |"));
        let edit = table
            .edit(&s, 2, 0, TableAction::InsertColumnBefore)
            .unwrap();
        assert!(edit.text.contains("|  | 中文 | 42 |"));
        assert!(edit.text.starts_with("|  | Name | Value |\r\n"));
        let edit = table.edit(&s, 2, 0, TableAction::InsertRowBefore).unwrap();
        assert_eq!(edit.bytes, s.rope.line_to_byte(2)..s.rope.line_to_byte(2));
        assert_eq!(edit.text, "|  |  |\r\n");
        let edit = table
            .edit(&s, 2, 1, TableAction::Align(Alignment::Center))
            .unwrap();
        assert_eq!(edit.text, "| :--- | :---: |\r\n");
        assert!(table.edit(&s, 0, 0, TableAction::DeleteRow).is_err());
    }

    #[test]
    fn row_at_eof_gets_a_separator_without_corrupting_previous_row() {
        let s = snapshot("| A |\n| --- |\n| last |");
        let table = TableInfo::from_lines(&s, 0..3).unwrap();
        let edit = table.edit(&s, 2, 0, TableAction::InsertRow).unwrap();
        assert_eq!(edit.text, "\n|  |\n");
        assert!(table.edit(&s, 2, 0, TableAction::DeleteColumn).is_err());
        assert!(table_alignments("| --- | not separator |").is_none());
    }

    #[test]
    fn typed_header_becomes_a_table_and_limits_never_return_a_partial_table() {
        let edit = table_from_header("| 名称 | 数量 |", "\n").unwrap();
        assert_eq!(edit.text, "\n| --- | --- |\n|  |  |\n");
        assert_eq!(&edit.text[edit.caret..edit.caret + 1], "|");
        assert!(table_from_header("prose | with pipe", "\n").is_none());
        let s = snapshot(&format!(
            "| a |\n| --- |\n{}",
            "| x |\n".repeat(MAX_TABLE_EDIT_ROWS)
        ));
        assert!(TableInfo::discover(&s, 0).is_none());
        let partial = TableInfo {
            lines: 0..3,
            alignments: vec![Alignment::Left],
        };
        assert!(partial.edit(&s, 2, 0, TableAction::InsertColumn).is_err());
        let large = format!("| {} |\n", "x".repeat(60_000));
        assert!(
            TableInfo::discover(
                &snapshot(&format!("| a |\n| --- |\n{}", large.repeat(36))),
                0
            )
            .is_none()
        );
    }

    #[test]
    fn syntax_context_includes_empty_body_cells_not_the_following_eof_line() {
        let s = snapshot("| A | B |\n| --- | --- |\n| one | 1 |\n|  |  |\n");
        let tree = crate::parse(&mut crate::markdown_parser(), &s, None);
        let context = crate::local_block_context(&s, 3);
        assert_eq!(
            context.table.map(|t| t.lines),
            Some(0..4),
            "{}",
            tree.root_node().to_sexp()
        );
        assert!(crate::local_block_context(&s, 4).table.is_none());
    }
}
