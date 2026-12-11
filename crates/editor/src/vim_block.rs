//! The rectangle uses logical rows and grapheme columns. Each visited row
//! keeps its own source mapping; crossing into prose or a different table
//! must not reinterpret selections already in the rectangle.
use super::*;
use crate::multi_cursor::{Cursor, Endpoints};
use ::vim::{BlockPoint, Motion, VisualBlock, line_bounds};
use language::{Projection, TableInfo};
use std::collections::BTreeMap;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone)]
struct BlockRow {
    span: Range<usize>,
    // Only needed when visible text is not a single literal source span.
    display: Option<Arc<DisplayRow>>,
}

struct DisplayRow {
    text: Rope,
    glyphs: Vec<Range<usize>>,
}

impl BlockRow {
    fn literal(span: Range<usize>) -> Self {
        Self {
            span,
            display: None,
        }
    }

    fn projected(rope: &Rope, base: usize, projection: &Projection) -> Self {
        let text = &projection.rich.text;
        // Nested list markers and task boxes can themselves be projected
        // glyphs. Like a separately painted bullet, they aren't body text.
        let start = if projection.bullet.is_some() {
            projection.source_to_display(projection.prefix_end)
        } else {
            0
        };
        let bytes = projection
            .source_range_for_display(start..text.len())
            .unwrap_or(projection.prefix_end..projection.prefix_end);
        let span = rope.byte_to_char(base + bytes.start)..rope.byte_to_char(base + bytes.end);
        let text_body = &text[start..];
        if rope.slice(span.clone()) == text_body {
            return Self::literal(span);
        }
        let mut glyphs = Vec::new();
        let mut body = String::new();
        for (byte, cluster) in text_body.grapheme_indices(true) {
            let byte = start + byte;
            if let Some(source) = projection.source_range_for_display(byte..byte + cluster.len()) {
                let range =
                    rope.byte_to_char(base + source.start)..rope.byte_to_char(base + source.end);
                if glyphs.last() != Some(&range) {
                    glyphs.push(range);
                    body.push_str(cluster);
                }
            }
        }
        Self {
            span,
            display: Some(Arc::new(DisplayRow {
                text: Rope::from_str(&body),
                glyphs,
            })),
        }
    }

    fn point(&self, rope: &Rope, row: usize, at: usize) -> BlockPoint {
        match &self.display {
            Some(d) => BlockPoint {
                row,
                column: d.glyphs.partition_point(|g| g.end <= at),
            },
            None => BlockPoint::in_span(rope, row, self.span.clone(), at),
        }
    }

    fn offset(&self, rope: &Rope, point: BlockPoint) -> usize {
        match &self.display {
            Some(d) => d
                .glyphs
                .get(point.column)
                .map_or(self.span.end, |g| g.start),
            None => point.offset_in(rope, self.span.clone()),
        }
    }

    fn cursor(&self, rope: &Rope, rect: VisualBlock, id: u64) -> Cursor {
        let left = rect.anchor.column.min(rect.head.column);
        let right = rect.anchor.column.max(rect.head.column);
        // A single displayed cluster can cover several source characters
        // (e.g. &amp;). Paint the caret on its start, but edit its full range.
        let (range, last) = match &self.display {
            Some(d) if left < d.glyphs.len() => {
                let last = &d.glyphs[right.min(d.glyphs.len() - 1)];
                (d.glyphs[left].start..last.end, last.start)
            }
            Some(_) => (self.span.end..self.span.end, self.span.end),
            None => {
                let range = rect.slice_in(rope, self.span.clone());
                let last = if range.is_empty() {
                    range.start
                } else {
                    text::grapheme_boundary(rope, range.end, false)
                };
                (range, last)
            }
        };
        let (anchor, head) = if rect.head.column < rect.anchor.column {
            (last, range.start)
        } else {
            (range.start, last)
        };
        Cursor {
            range,
            endpoints: Endpoints {
                id,
                anchor,
                head,
                goal: None,
            },
        }
    }
}

#[derive(Clone)]
pub(super) struct BlockSelection {
    pub rect: VisualBlock,
    rows: BTreeMap<usize, Option<BlockRow>>,
    // Keyed by table header, not by the current head. Reversing direction
    // or swapping ends never chooses a different column for an old table.
    tables: BTreeMap<usize, (TableInfo, Option<usize>)>,
}

impl BlockSelection {
    pub fn new(editor: &Editor, anchor: usize, head: usize) -> Self {
        let rope = editor.buffer.rope();
        let initial = BlockPoint {
            row: rope.char_to_line(anchor),
            column: 0,
        };
        let mut block = Self {
            rect: VisualBlock {
                anchor: initial,
                head: initial,
            },
            rows: BTreeMap::new(),
            tables: BTreeMap::new(),
        };
        // An explicitly focused empty line is a valid starting caret even
        // though vertical navigation skips blank separators.
        let row = block
            .resolve(editor, initial.row, Some(anchor))
            .unwrap_or_else(|| BlockRow::literal(anchor..anchor));
        block.rect.anchor = row.point(rope, initial.row, anchor);
        block.rect.head = block.rect.anchor;
        block.rows.insert(initial.row, Some(row));
        block.move_to(editor, head);
        block
    }

    fn resolve(&mut self, editor: &Editor, row: usize, entry: Option<usize>) -> Option<BlockRow> {
        let snapshot = editor.buffer.snapshot();
        let rope = &snapshot.rope;
        if editor.hidden_section(row).is_some() {
            return None;
        }
        if let Some(field) = editor.code_language_range() {
            return (rope.char_to_line(field.start) == row).then(|| BlockRow::literal(field));
        }
        let existing = self
            .tables
            .range(..=row)
            .next_back()
            .filter(|(_, (t, _))| t.lines.contains(&row))
            .map(|(&id, _)| id);
        let table_id = existing.or_else(|| {
            let table = editor.markdown_table_at(row)?;
            let column = match entry {
                Some(at) => {
                    let byte = rope.char_to_byte(at);
                    table
                        .cell_at(&snapshot, byte)
                        .filter(|cell| !editor.source_mode || cell.bytes.contains(&byte))
                        .map(|cell| cell.column)
                }
                None => Some(0),
            };
            let id = table.lines.start;
            self.tables.insert(id, (table, column));
            Some(id)
        });
        if let Some(id) = table_id {
            let (table, column) = &self.tables[&id];
            if let Some(column) = column {
                let cells = table.cells(&snapshot, row)?;
                let cell = cells.get(*column)?;
                let bytes = &cell.bytes;
                return Some(if editor.source_mode {
                    BlockRow::literal(rope.byte_to_char(bytes.start)..rope.byte_to_char(bytes.end))
                } else {
                    let projection = Projection::inline_with_definitions(
                        &rope.byte_slice(bytes.clone()).to_string(),
                        &editor.markdown_definitions(),
                    );
                    BlockRow::projected(rope, bytes.start, &projection)
                });
            }
        }
        let line = line_bounds(rope, row);
        if !editor.source_mode {
            // editable_cursor_block uses the same separator rule as layout.
            // An empty body on a visible row is still a valid caret stop.
            if !editor.editable_cursor_block(&snapshot, row)
                || editor.is_toc_preview(row)
                || editor.input_formula_at(&snapshot, row).is_some()
                    && editor.editing_formula_at(row).is_none()
            {
                return None;
            }
            let (base, projection) = editor.project_block_row(row);
            if projection.rich.block.heading_underline {
                return None;
            }
            let mapped = BlockRow::projected(rope, base, &projection);
            // Long lines are painted in bounded source windows. Keep the
            // visible body origin without truncating the line to window one.
            return Some(if line.len() > language::ROW_CHARS {
                BlockRow::literal(mapped.span.start..line.end)
            } else {
                mapped
            });
        }
        Some(BlockRow::literal(line))
    }

    fn visit(&mut self, editor: &Editor, row: usize, entry: Option<usize>) -> Option<&BlockRow> {
        if !self.rows.contains_key(&row) {
            let mapping = self.resolve(editor, row, entry);
            self.rows.insert(row, mapping);
        }
        self.rows[&row].as_ref()
    }

    pub fn cursor(&mut self, editor: &Editor, row: usize) -> Option<Cursor> {
        let rect = self.rect;
        let id = if row == rect.head.row {
            editor.primary_cursor_id()
        } else {
            0
        };
        Some(
            self.visit(editor, row, None)?
                .cursor(editor.buffer.rope(), rect, id),
        )
    }

    pub fn offset(&self, snapshot: &text::Snapshot, point: BlockPoint) -> usize {
        self.rows[&point.row]
            .as_ref()
            .expect("block corner has a row")
            .offset(&snapshot.rope, point)
    }

    pub fn move_to(&mut self, editor: &Editor, at: usize) {
        let rope = editor.buffer.rope();
        let row = rope.char_to_line(at);
        if let Some(layout) = self.visit(editor, row, Some(at))
            && (layout.span.start..=layout.span.end).contains(&at)
        {
            self.rect.head = layout.point(rope, row, at);
        }
    }

    pub fn move_by(&mut self, editor: &Editor, motion: Motion, count: usize) {
        let snapshot = editor.buffer.snapshot();
        let rope = &snapshot.rope;
        let head = self.rect.head;
        match motion {
            Motion::Down | Motion::Up => {
                let step = if motion == Motion::Down { 1 } else { -1 };
                let mut row = head.row;
                let mut remaining = count;
                while remaining > 0 {
                    let Some(next) = row
                        .checked_add_signed(step)
                        .filter(|&r| r < rope.len_lines())
                    else {
                        break;
                    };
                    row = next;
                    if self.visit(editor, row, None).is_some() {
                        self.rect.head.row = row;
                        remaining -= 1;
                    }
                }
            }
            Motion::Left
            | Motion::Right
            | Motion::Start
            | Motion::First
            | Motion::End
            | Motion::Word { .. }
            | Motion::Find { .. }
            | Motion::Matching => {
                let layout = self.rows[&head.row].as_ref().unwrap();
                let body = layout.display.as_ref().map_or_else(
                    || Rope::from(rope.slice(layout.span.clone())),
                    |d| d.text.clone(),
                );
                let start = head.offset_in(&body, 0..body.len_chars());
                let at = motion.destination(&body, start, count, &mut None);
                self.rect.head.column = BlockPoint::at(&body, at).column;
            }
            _ => {
                let at = motion.destination(rope, self.offset(&snapshot, head), count, &mut None);
                self.move_to(editor, at);
            }
        }
    }
}
