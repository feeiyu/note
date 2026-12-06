use crate::{Mode, Vim, line_bounds};
use std::ops::Range;
use text::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Yank,
    Delete,
    Change,
}

/// A synchronous plan against the current source. Copy `selection` before
/// editing `range`: deleting an unterminated final line also consumes the
/// preceding newline, but that newline is not part of the clipboard text.
pub struct VisualOperation {
    pub selection: Range<usize>,
    pub range: Range<usize>,
    pub replacement: String,
    pub linewise: bool,
    pub next_mode: Mode,
}

/// Shift complete source lines, without interpreting Markdown or changing EOLs.
pub struct IndentOperation {
    pub range: Range<usize>,
    pub replacement: String,
}

impl IndentOperation {
    pub fn new(rope: &Rope, rows: Range<usize>, width: usize, count: usize, outdent: bool) -> Self {
        Self::with_line_indent(rope, rows, width, count, outdent, |_| None)
    }

    /// The editor can override the indentation unit and protect a container
    /// prefix per row. Rows without an override retain source-line semantics.
    pub fn with_line_indent<'a>(
        rope: &Rope,
        rows: Range<usize>,
        width: usize,
        count: usize,
        outdent: bool,
        line_indent: impl Fn(usize) -> Option<(usize, &'a str)>,
    ) -> Self {
        let width = width.max(1);
        let count = count.clamp(1, 100_000);
        let shift = width * count;
        let spaces = " ".repeat(width);
        let range = rope.line_to_char(rows.start)..rope.line_to_char(rows.end);
        let mut replacement = String::new();
        for row in rows {
            let line = rope.line(row).to_string();
            let (at, unit) = line_indent(row).unwrap_or((0, &spaces));
            replacement.push_str(&line[..at]);
            let line = &line[at..];
            if outdent {
                let removed = text::indent_prefix_bytes(line, shift, width);
                replacement.push_str(&line[removed..]);
            } else {
                if !line.trim().is_empty() {
                    replacement.push_str(&unit.repeat(count));
                }
                replacement.push_str(line);
            }
        }
        Self { range, replacement }
    }
}

impl Vim {
    pub fn visual_operation(
        &self,
        rope: &Rope,
        anchor: usize,
        cursor: usize,
        operator: Operator,
    ) -> Option<VisualOperation> {
        let selection = self.selection(rope, anchor, cursor)?;
        Some(VisualOperation::new(
            rope,
            selection,
            self.mode() == Some(Mode::VisualLine),
            operator,
        ))
    }
}

impl VisualOperation {
    /// Shared operation plan for Normal targets and Visual selections.
    pub fn new(rope: &Rope, selection: Range<usize>, linewise: bool, operator: Operator) -> Self {
        let mut range = selection.clone();
        let mut replacement = String::new();
        if linewise && operator == Operator::Change {
            replacement = rope
                .slice(line_bounds(rope, rope.char_to_line(range.start)))
                .chars()
                .take_while(|c| matches!(c, ' ' | '\t'))
                .collect();
            if range.end > range.start && rope.char(range.end - 1) == '\n' {
                replacement.push_str(
                    if range.end > range.start + 1 && rope.char(range.end - 2) == '\r' {
                        "\r\n"
                    } else {
                        "\n"
                    },
                );
            }
        }
        if linewise
            && operator == Operator::Delete
            && range.start > 0
            && range.end == rope.len_chars()
            && (range.is_empty() || rope.char(range.end - 1) != '\n')
        {
            let previous = rope.char_to_line(range.start) - 1;
            range.start = line_bounds(rope, previous).end;
        }
        Self {
            selection,
            range,
            replacement,
            linewise,
            next_mode: if operator == Operator::Change {
                Mode::Insert
            } else {
                Mode::Normal
            },
        }
    }
}
