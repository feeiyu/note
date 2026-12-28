use super::*;
use std::collections::BTreeMap;

/// Inclusive source coordinates. The Markdown separator never counts as a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableRect {
    pub top: usize,
    pub bottom: usize,
    pub left: usize,
    pub right: usize,
}

impl TableRect {
    pub fn union(self, other: Self) -> Self {
        Self {
            top: self.top.min(other.top),
            bottom: self.bottom.max(other.bottom),
            left: self.left.min(other.left),
            right: self.right.max(other.right),
        }
    }

    pub fn contains(self, row: usize, column: usize) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&column)
    }

    pub fn merged(self) -> bool {
        self.top != self.bottom || self.left != self.right
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableSpan {
    pub rect: TableRect,
    /// `>` can put the source text to the right of the visual left edge.
    pub column: usize,
}

impl TableSpan {
    fn single(row: usize, column: usize) -> Self {
        Self {
            rect: TableRect {
                top: row,
                bottom: row,
                left: column,
                right: column,
            },
            column,
        }
    }

    pub fn owner(self) -> (usize, usize) {
        (self.rect.top, self.column)
    }
}

#[derive(Default)]
pub struct TableSpans {
    // Only store merged cells. No per-cell allocations for regular tables.
    rows: BTreeMap<usize, Vec<TableSpan>>,
}

impl TableSpans {
    pub fn get(&self, row: usize, column: usize) -> TableSpan {
        self.rows
            .get(&row)
            .and_then(|spans| spans.iter().find(|s| s.rect.contains(row, column)))
            .copied()
            .unwrap_or_else(|| TableSpan::single(row, column))
    }

    /// Include whole cells even when a drag crosses the middle of another span.
    pub fn expand(&self, mut rect: TableRect) -> TableRect {
        loop {
            let previous = rect;
            for (_, spans) in self.rows.range(rect.top..=rect.bottom) {
                for span in spans {
                    if span.rect.left <= rect.right && span.rect.right >= rect.left {
                        rect = rect.union(span.rect);
                    }
                }
            }
            if previous == rect {
                return rect;
            }
        }
    }

    pub(super) fn would_break(&self, row: usize, col: usize, action: TableAction) -> bool {
        self.rows.values().flatten().any(|span| {
            let r = span.rect;
            let vertical = r.top != r.bottom;
            let horizontal = r.left != r.right;
            match action {
                TableAction::InsertRowBefore => r.top < row && row <= r.bottom,
                TableAction::InsertRow => r.top <= row && row < r.bottom,
                TableAction::DeleteRow | TableAction::DuplicateRow => {
                    vertical && (r.top..=r.bottom).contains(&row)
                }
                TableAction::InsertColumnBefore => r.left < col && col <= r.right,
                TableAction::InsertColumn => r.left <= col && col < r.right,
                TableAction::DeleteColumn | TableAction::DuplicateColumn => {
                    horizontal && (r.left..=r.right).contains(&col)
                }
                TableAction::MoveRow(target) => {
                    vertical && (r.top..=r.bottom).contains(&row)
                        || vertical && (r.top..=r.bottom).contains(&target)
                }
                TableAction::MoveColumn(target) => {
                    horizontal && (r.left..=r.right).contains(&col)
                        || horizontal && (r.left..=r.right).contains(&target)
                }
                TableAction::SortColumn { .. } => vertical,
                _ => false,
            }
        })
    }
}

impl TableInfo {
    pub fn visible_rows(&self, rect: TableRect) -> usize {
        rect.bottom - rect.top + 1
            - usize::from((rect.top..=rect.bottom).contains(&self.delimiter_row()))
    }

    pub(super) fn contains_rect(&self, rect: TableRect) -> bool {
        rect.top <= rect.bottom
            && rect.left <= rect.right
            && rect.right < self.alignments.len()
            && self.lines.contains(&rect.top)
            && self.lines.contains(&rect.bottom)
            && ![rect.top, rect.bottom].contains(&self.delimiter_row())
    }

    pub fn rect(&self) -> TableRect {
        TableRect {
            top: self.lines.start,
            bottom: if self.lines.len() == 2 {
                self.lines.start
            } else {
                self.lines.end - 1
            },
            left: 0,
            right: self.alignments.len() - 1,
        }
    }

    pub(super) fn bounded_range(&self, snapshot: &Snapshot) -> Option<Range<usize>> {
        let rope = &snapshot.rope;
        let bytes = rope.try_line_to_byte(self.lines.start).ok()?
            ..rope.try_line_to_byte(self.lines.end).ok()?;
        (self.lines.len() <= MAX_TABLE_EDIT_ROWS && bytes.len() <= MAX_TABLE_EDIT_BYTES)
            .then_some(bytes)
    }

    pub fn spans(&self, snapshot: &Snapshot) -> TableSpans {
        let mut result = TableSpans::default();
        let Some(bytes) = self.bounded_range(snapshot) else {
            return result;
        };
        if !snapshot
            .rope
            .byte_slice(bytes)
            .chunks()
            .any(|s| s.contains(['<', '>', '^']))
        {
            return result;
        }
        let mut active: Vec<TableSpan> = Vec::new();
        let mut finish = |span: TableSpan| {
            if span.rect.merged() {
                for row in span.rect.top..=span.rect.bottom {
                    result.rows.entry(row).or_default().push(span);
                }
            }
        };
        for row in self.lines.clone().filter(|&r| r != self.delimiter_row()) {
            let Some(source) = table_line(snapshot, row) else {
                return TableSpans::default();
            };
            let cells: Vec<_> = table_cells(&source)
                .unwrap_or_default()
                .into_iter()
                .take(self.alignments.len())
                .map(|r| &source[r])
                .collect();
            // A vertical continuation must cover the full width above.
            // Resolve horizontal runs only in the gaps between continuations.
            let mut next = Vec::new();
            let mut col = 0;
            for mut span in active.drain(..) {
                let TableRect { left, right, .. } = span.rect;
                if let Some(slice) = cells.get(left..=right)
                    && continues_above(slice)
                {
                    horizontal(&cells, row, col, left, &mut next);
                    span.rect.bottom = row;
                    next.push(span);
                    col = right + 1;
                } else {
                    finish(span);
                }
            }
            horizontal(&cells, row, col, cells.len(), &mut next);
            active = next;
        }
        for span in active {
            finish(span);
        }
        result
    }

    pub(super) fn edit_span(
        &self,
        snapshot: &Snapshot,
        spans: &TableSpans,
        rect: TableRect,
        merge: bool,
    ) -> Result<TableEdit, &'static str> {
        let table_bytes = self
            .bounded_range(snapshot)
            .ok_or("表格过大，请在源码模式调整")?;
        if !self.contains_rect(rect) || !rect.merged() || spans.expand(rect) != rect {
            return Err("请选择完整的矩形单元格区域");
        }
        let rope = &snapshot.rope;
        let bytes = rope.line_to_byte(rect.top)..rope.line_to_byte(rect.bottom + 1);
        let mut values = Vec::new();
        let mut lines = Vec::new();
        for row in rect.top..=rect.bottom {
            let source = table_line(snapshot, row).ok_or("表格行过长")?;
            let mut cells: Vec<_> = table_cells(&source)
                .ok_or("无效表格行")?
                .into_iter()
                .map(|r| source[r].to_owned())
                .collect();
            if row != self.delimiter_row() {
                cells.resize(cells.len().max(rect.right + 1), String::new());
                for (col, cell) in cells
                    .iter_mut()
                    .enumerate()
                    .take(rect.right + 1)
                    .skip(rect.left)
                {
                    let value = std::mem::take(cell);
                    if spans.get(row, col).owner() == (row, col) && !value.is_empty() {
                        values.push(value);
                    }
                    if merge {
                        *cell = if row == rect.top { "<" } else { "^" }.into();
                    }
                }
            }
            let ending = rope.line(row).byte_slice(source.len()..).to_string();
            lines.push((cells, ending));
        }
        let value = values.join("<br/>");
        lines[0].0[rect.left] = if matches!(value.as_str(), "<" | ">" | "^") {
            format!("\\{value}")
        } else {
            value
        };
        let mut text = String::new();
        for (i, (cells, eol)) in lines.iter().enumerate() {
            let row = rect.top + i;
            let line = if row == self.delimiter_row() {
                rope.line(row).to_string()
            } else {
                serialize(cells, eol)
            };
            if line.len() > MAX_TABLE_LINE_BYTES
                || table_bytes.len() - bytes.len() + text.len() + line.len() > MAX_TABLE_EDIT_BYTES
            {
                return Err("合并后表格过大");
            }
            text.push_str(&line);
        }
        let caret = table_cells(text.lines().next().unwrap())
            .and_then(|cells| cells.get(rect.left).map(|r| r.start))
            .ok_or("无效表格行")?;
        Ok(TableEdit { bytes, text, caret })
    }
}

// `^ | ^`, `^ | <` and `> | ^` are equivalent. An arrow pointing
// outside the rectangle must not consume a neighboring cell.
fn continues_above(slice: &[&str]) -> bool {
    let mut previous = None;
    for &marker in slice {
        match marker {
            "^" | ">" => {}
            "<" if matches!(previous, Some("^" | "<")) => {}
            _ => return false,
        }
        previous = Some(marker);
    }
    previous != Some(">")
}

fn horizontal(cells: &[&str], row: usize, mut left: usize, end: usize, out: &mut Vec<TableSpan>) {
    while left < end {
        let mut owner = left;
        while owner < end && cells[owner] == ">" {
            owner += 1;
        }
        if owner == end || matches!(cells[owner], "<" | "^") {
            out.extend((left..=owner.min(end - 1)).map(|col| TableSpan::single(row, col)));
            left = owner + 1;
            continue;
        }
        let mut right = owner;
        while right + 1 < end && cells[right + 1] == "<" {
            right += 1;
        }
        out.push(TableSpan {
            rect: TableRect {
                top: row,
                bottom: row,
                left,
                right,
            },
            column: owner,
        });
        left = right + 1;
    }
}
