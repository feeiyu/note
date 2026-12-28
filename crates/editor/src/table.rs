use super::*;
use editor_layout::TextLayout;
use language::{
    Projection, TableAction, TableCell, TableInfo, TableSpans, escape_cell_input, table_cells,
    table_line,
};

mod picker;
mod resize;
mod scroll;
mod selection;

pub(super) use picker::Picker;
pub(super) use resize::Resize;
pub(super) use scroll::Scroll;
pub(super) use selection::CellSelection;

fn adjacent_row(table: &TableInfo, row: usize, forward: bool) -> Option<usize> {
    let mut row = if forward {
        row + 1
    } else {
        row.checked_sub(1)?
    };
    if row == table.delimiter_row() {
        row = if forward { row + 1 } else { row - 1 };
    }
    table.lines.contains(&row).then_some(row)
}

// The header counts toward the requested rows. The Markdown delimiter only
// counts toward the language layer's physical line limit.
const INSERT_ROWS: std::ops::RangeInclusive<usize> = 2..=language::MAX_TABLE_EDIT_ROWS - 1;
const INSERT_COLUMNS: std::ops::RangeInclusive<usize> = 1..=language::MAX_TABLE_COLUMNS;

const MIN_COLUMN_WIDTH: f32 = 80.;
// Leave room for a short phrase in descriptive columns, without stretching IDs.
const BODY_MIN_WIDTH_CAP: f32 = 160.;
pub const CELL_PADDING_X: f32 = 10.;
pub(crate) const CELL_PADDING_Y: f32 = 4.;
// Keep ordinary headers on one line in narrow panes, but don't force
// horizontal scrolling for the entire length of an unusually long header.
const MAX_HEADER_MIN_WIDTH: f32 = 600. + 2. * CELL_PADDING_X;
const MAX_WIDTH_SAMPLE_CELLS: usize = 512;

/// Per-tab layout preferences, keyed by the table's header row, not by revision.
#[derive(Default, Debug, Clone, PartialEq)]
pub(super) struct TableView {
    widths: Vec<Option<Pixels>>,
    pub(super) offset: Pixels,
}

impl TableView {
    fn width(&self, column: usize) -> Option<Pixels> {
        self.widths.get(column).copied().flatten()
    }

    fn remap_columns(&mut self, columns: usize, column: usize, action: TableAction) {
        if self.widths.is_empty() {
            return;
        }
        // Source edits may have changed the number of columns since the drag.
        self.widths.resize(columns, None);
        match action {
            TableAction::InsertColumnBefore => self.widths.insert(column, None),
            TableAction::InsertColumn => self.widths.insert(column + 1, None),
            TableAction::DuplicateColumn => self.widths.insert(column + 1, self.widths[column]),
            TableAction::DeleteColumn => {
                self.widths.remove(column);
            }
            TableAction::MoveColumn(target) => {
                let moved = self.widths.remove(column);
                self.widths.insert(target, moved);
            }
            _ => {}
        }
    }
}

#[derive(Hash, PartialEq, Eq)]
struct CellKey {
    text: String,
    reveal: Option<usize>,
    width: u32,
    alignment: language::Alignment,
    header: bool,
}

struct CellShape {
    projection: Arc<Projection>,
    layout: Arc<TextLayout>,
    used: u64,
}

/// Column measurement and visible cells share content-addressed shapes and one
/// style/definition invalidation rule. Shapes never contain absolute positions.
#[derive(Default)]
pub(crate) struct WidthCache {
    spans: std::cell::RefCell<Option<(u64, TableInfo, Arc<TableSpans>)>>,
    revision: u64,
    entries: std::collections::VecDeque<(Range<usize>, Vec<f32>, Vec<f32>)>,
    cells: std::collections::HashMap<CellKey, CellShape>,
    frame: u64,
    bytes: usize,
    typography: Option<settings::Typography>,
    theme: Option<theme::Theme>,
    definitions: Option<Arc<language::Definitions>>,
}

impl WidthCache {
    pub(crate) fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        if self.cells.len() == 2048 || self.bytes >= 1024 * 1024 {
            self.cells
                .retain(|_, value| value.used.wrapping_add(1) >= self.frame);
            self.bytes = self.cells.keys().map(|key| key.text.len()).sum();
        }
    }
}

fn same_definitions(a: &Arc<language::Definitions>, b: &Arc<language::Definitions>) -> bool {
    Arc::ptr_eq(a, b) || (a.is_empty() && b.is_empty())
}

fn project_cell_source(
    text: &str,
    reveal: Option<usize>,
    editing: Option<Range<usize>>,
    definitions: &language::Definitions,
) -> Projection {
    let projection = Projection::inline_with_definitions(text, definitions);
    if let Some(range) = editing {
        projection.reveal_source_range(text, range)
    } else if let Some(cursor) = reveal {
        projection.reveal_inline(text, cursor)
    } else {
        projection
    }
}

/// Measure the same bounded sample in editors and read-only views.
pub fn measure_columns(
    table: &TableInfo,
    snapshot: &text::Snapshot,
    mut measure: impl FnMut(&TableCell, bool) -> Pixels,
) -> (Vec<f32>, Vec<f32>) {
    let mut widths = vec![MIN_COLUMN_WIDTH; table.alignments.len()];
    let mut minimums = widths.clone();
    // Stable, bounded sampling across the whole table (including both ends)
    // prevents scrolling from changing widths or scanning huge documents.
    let rows = table.lines.len();
    let samples = rows
        .min(128)
        .min((MAX_WIDTH_SAMPLE_CELLS / table.alignments.len().max(1)).max(2));
    for sample in 0..samples {
        let row =
            table.lines.start + sample * rows.saturating_sub(1) / samples.saturating_sub(1).max(1);
        let Some(cells) = table.cells(snapshot, row) else {
            continue;
        };
        for cell in &cells {
            let measured =
                f32::from(measure(cell, row == table.lines.start)).ceil() + 2. * CELL_PADDING_X;
            widths[cell.column] = widths[cell.column].max(measured);
            if row == table.lines.start {
                minimums[cell.column] = widths[cell.column].min(MAX_HEADER_MIN_WIDTH);
            } else {
                minimums[cell.column] = minimums[cell.column].max(measured.min(BODY_MIN_WIDTH_CAP));
            }
        }
    }
    (widths, minimums)
}

/// Shrink to the document width without stretching beyond content size.
/// Preserve the header minimum and a usable column width. Only tables whose
/// minimum widths exceed the viewport need horizontal scrolling.
pub fn fit_columns(natural: &[f32], minimums: &[f32], available: f32) -> Vec<f32> {
    let preferred: f32 = natural.iter().sum();
    if preferred <= available {
        return natural.to_vec();
    }
    let minimum: f32 = minimums.iter().sum();
    if available <= minimum {
        return minimums.to_vec();
    }
    let fraction = (available - minimum) / (preferred - minimum);
    natural
        .iter()
        .zip(minimums)
        .map(|(width, minimum)| minimum + (width - minimum) * fraction)
        .collect()
}

impl Editor {
    pub(super) fn table_spans(&self, table: &TableInfo) -> Arc<TableSpans> {
        let snapshot = self.buffer.snapshot();
        let mut cache = self.table_widths.spans.borrow_mut();
        if let Some((revision, info, spans)) = &*cache
            && *revision == snapshot.revision
            && info == table
        {
            return spans.clone();
        }
        let spans = Arc::new(table.spans(&snapshot));
        *cache = Some((snapshot.revision, table.clone(), spans.clone()));
        spans
    }

    /// A table follows its header through edits and history navigation. Only
    /// inspect the two identifying lines, never scan the body of a large table.
    pub(super) fn rebase_table_views(
        &mut self,
        before: &text::Snapshot,
        spans: impl Clone + Iterator<Item = text::EditSpan>,
    ) {
        if self.table_views.is_empty() {
            return;
        }
        let after = self.buffer.snapshot();
        self.table_views = std::mem::take(&mut self.table_views)
            .into_iter()
            .filter_map(|(row, view)| {
                let mut start = before.rope.try_line_to_byte(row).ok()?;
                let mut end = before.rope.try_line_to_byte(row + 2).ok()?;
                let mut changed = false;
                for edit in spans.clone() {
                    if edit.start_byte >= end {
                        continue;
                    }
                    if edit.old_end_byte <= start {
                        start = edit.new_end_byte + (start - edit.old_end_byte);
                    } else if edit.start_byte < start
                        || edit.old_end_byte > end
                        || (edit.start_byte == start && edit.old_end_byte == end)
                    {
                        // The block was removed or replaced. Explicit table
                        // actions remap their own columns across a rewrite.
                        return None;
                    } else {
                        changed = true;
                    }
                    end = edit.new_end_byte + (end - edit.old_end_byte);
                }
                let row = after.rope.byte_to_line(start);
                if row + 2 > after.rope.len_lines() {
                    return None;
                }
                // GFM headers need not start with a pipe. Typing at byte zero
                // can move the original first character inside the same cell.
                if changed || after.rope.line_to_byte(row) != start {
                    let header = TableInfo::from_lines(&after, row..row + 2)?;
                    if !view.widths.is_empty() && header.alignments.len() != view.widths.len() {
                        return None;
                    }
                }
                Some((row, view))
            })
            .collect();
    }

    /// Reveal a whole cell for keyboard navigation when it fits, otherwise
    /// track the actual insertion point, even within a single oversized column.
    pub(super) fn table_caret_scroll(
        &mut self,
        item: &surface::PaintedRow,
        bounds: Bounds<Pixels>,
        x: Pixels,
        policy: CaretReveal,
    ) -> bool {
        let Some((table, _)) = &item.table else {
            return false;
        };
        let viewport = self.table_viewport(bounds);
        let (left, right) = if matches!(policy, CaretReveal::Navigate)
            && item.bounds.size.width <= viewport.size.width
        {
            (item.bounds.left(), item.bounds.right())
        } else {
            (x, x + px(2.))
        };
        let dx = (left - viewport.left()).min(px(0.)) + (right - viewport.right()).max(px(0.));
        if dx.abs() <= px(0.01) {
            return false;
        }
        let row = table.lines.start;
        self.set_table_offset(row, (self.table_offset(row) + dx).max(px(0.)));
        true
    }

    /// A Markdown paste without a trailing newline can end on a hidden pipe
    /// or delimiter row. Keep the last editable cell when it fits. For a wide
    /// new table, start in the first cell of that same row instead of placing
    /// the insertion point offscreen or adding a newline to the user's text.
    pub(super) fn place_pasted_table_caret(
        &mut self,
        start: usize,
        width: Pixels,
        window: &mut Window,
        cx: &App,
    ) {
        let snapshot = self.buffer.snapshot();
        let rope = &snapshot.rope;
        let row = rope.char_to_line(self.cursor);
        let Some(table) = self.table_at(row) else {
            return;
        };
        if start > rope.line_to_char(table.lines.start) || row < table.delimiter_row() {
            return;
        }
        let header_only = row == table.delimiter_row();
        let row = if header_only { table.lines.start } else { row };
        let Some(cells) = table.cells(&snapshot, row) else {
            return;
        };
        let Some(last) = cells.last() else { return };
        if !header_only && rope.char_to_byte(self.cursor) < last.bytes.end {
            return;
        }
        self.set_table_offset(table.lines.start, px(0.));
        let widths = self.table_column_widths(&table, width, window, &self.document_theme(cx));
        let end: Pixels = widths[..=last.column].iter().copied().sum();
        let byte = if end > width {
            cells[0].bytes.start
        } else {
            last.bytes.end
        };
        self.cursor = self.rendered_caret(rope.byte_to_char(byte));
        self.anchor = self.cursor;
    }

    pub(crate) fn markdown_definitions(&self) -> Arc<language::Definitions> {
        self.analysis
            .as_ref()
            .filter(|analysis| analysis.display_revision == self.buffer.snapshot().revision)
            .and_then(|analysis| analysis.rows.first())
            .map(|rich| rich.block.definitions.clone())
            .unwrap_or_default()
    }

    pub(crate) fn table_column_widths(
        &mut self,
        table: &TableInfo,
        available: Pixels,
        window: &mut Window,
        theme: &theme::Theme,
    ) -> Vec<Pixels> {
        // Fit all columns first. A manual width never changes the share of
        // available space used to lay out its automatic neighbors.
        let automatic = self.auto_table_column_widths(table, available, window, theme);
        let view = self.table_views.get(&table.lines.start);
        automatic
            .into_iter()
            .enumerate()
            .map(|(column, width)| {
                view.and_then(|view| view.width(column))
                    .unwrap_or(px(width))
            })
            .collect()
    }

    fn auto_table_column_widths(
        &mut self,
        table: &TableInfo,
        available: Pixels,
        window: &mut Window,
        theme: &theme::Theme,
    ) -> Vec<f32> {
        let snapshot = self.buffer.snapshot();
        self.prepare_table_cache(theme);
        if self.table_widths.revision != snapshot.revision {
            self.table_widths.entries.clear();
            self.table_widths.revision = snapshot.revision;
        }
        if let Some((_, widths, minimums)) = self
            .table_widths
            .entries
            .iter()
            .find(|(lines, _, _)| *lines == table.lines)
        {
            return fit_columns(widths, minimums, f32::from(available));
        }
        let spans = self.table_spans(table);
        let (widths, minimums) = measure_columns(table, &snapshot, |cell, header| {
            let span = spans.get(cell.row, cell.column);
            if span.owner() != (cell.row, cell.column) {
                return px(0.);
            }
            let (_, layout) = self.cached_cell_shape(
                CellKey {
                    text: snapshot.rope.byte_slice(cell.bytes.clone()).to_string(),
                    reveal: None,
                    width: f32::MAX.to_bits(),
                    alignment: language::Alignment::Left,
                    header,
                },
                None,
                None,
                window,
                theme,
            );
            layout.unwrapped_width() / (span.rect.right - span.rect.left + 1) as f32
        });
        if self.table_widths.entries.len() == 16 {
            self.table_widths.entries.pop_front();
        }
        self.table_widths.entries.push_back((
            table.lines.clone(),
            widths.clone(),
            minimums.clone(),
        ));
        fit_columns(&widths, &minimums, f32::from(available))
    }

    /// Arrow keys never create rows or materialize GFM's missing cells.
    /// Horizontal movement follows reading order; vertical movement keeps the column.
    pub(crate) fn table_arrow_cell(
        &self,
        table: &TableInfo,
        cell: &TableCell,
        forward: bool,
        vertical: bool,
    ) -> Option<TableCell> {
        let (row, column) = self.next_table_cell(table, cell, forward, vertical, false)?;
        table
            .cells(&self.buffer.snapshot(), row)?
            .get(column)
            .cloned()
    }

    fn next_table_cell(
        &self,
        table: &TableInfo,
        cell: &TableCell,
        forward: bool,
        vertical: bool,
        pad: bool,
    ) -> Option<(usize, usize)> {
        let snapshot = self.buffer.snapshot();
        let spans = self.table_spans(table);
        let current = spans.get(cell.row, cell.column).rect;
        let count = |row| {
            if pad {
                Some(table.alignments.len())
            } else {
                Some(table.cells(&snapshot, row)?.len())
            }
        };
        if vertical {
            let row = adjacent_row(
                table,
                if forward { current.bottom } else { current.top },
                forward,
            )?;
            let column = current.left.min(count(row)?.checked_sub(1)?);
            return Some(spans.get(row, column).owner());
        }
        let mut row = current.top;
        loop {
            let count = count(row)?;
            for i in 0..count {
                let column = if forward { i } else { count - 1 - i };
                if row == current.top
                    && if forward {
                        column <= current.right
                    } else {
                        column >= current.left
                    }
                {
                    continue;
                }
                let span = spans.get(row, column);
                if span.rect.top == row {
                    return Some(span.owner());
                }
            }
            row = adjacent_row(table, row, forward)?;
        }
    }

    /// Leaving a table is navigation, not an edit. Use the adjacent visible
    /// line (including an existing trailing empty line), and stop only at EOF/BOF.
    pub(crate) fn table_exit_position(
        &self,
        position: usize,
        table: &TableInfo,
        forward: bool,
        vertical: bool,
    ) -> usize {
        let edge = if forward {
            table.lines.end - 1
        } else {
            table.lines.start
        };
        let Some(row) = self.adjacent_rendered_row(edge, forward) else {
            return position;
        };
        if vertical {
            let rope = self.buffer.rope();
            let byte = rope.char_to_byte(position);
            let current = self.painted.iter().find(|p| p.contains(byte));
            let target = if forward {
                self.painted.iter().find(|p| p.row == row)
            } else {
                self.painted.iter().rev().find(|p| p.row == row)
            };
            if let (Some(current), Some(target)) = (current, target)
                && target.diagram.is_none()
            {
                let y = target.origin.y
                    + if forward {
                        px(0.)
                    } else {
                        target.layout.height() - px(target.layout.line_height())
                    };
                return self.vertical_hit(target, point(self.caret_position(current, byte).x, y));
            }
            return self
                .vertical_source_target(self.visual_edge_from(position, row, !forward), false);
        }
        self.visual_edge_from(position, row, !forward)
    }

    pub(super) fn table_vertical_from(
        &self,
        position: usize,
        down: bool,
        goal_x: &mut Option<Pixels>,
    ) -> Option<usize> {
        let (table, cell) = self.cell_at(position)?;
        let rope = self.buffer.rope();
        let byte = rope.char_to_byte(position);
        let painted = self.painted.iter().find(|p| {
            p.row == cell.row
                && p.table.as_ref().is_some_and(|(_, c)| *c == cell.column)
                && p.contains(byte)
        });
        if let Some(item) = painted {
            let mut target = self.caret_position(item, byte)
                + point(
                    px(0.),
                    px(if down {
                        item.layout.line_height()
                    } else {
                        -item.layout.line_height()
                    }),
                );
            target.x = *goal_x.get_or_insert(target.x);
            // The text layout, not the row's padded (possibly taller) rectangle,
            // determines whether another visual line exists in this cell.
            if target.y >= item.origin.y && target.y < item.origin.y + item.layout.height() {
                return Some(self.vertical_hit(item, target));
            }
        }
        let next = self.table_arrow_cell(&table, &cell, down, true);
        let Some(next) = next else {
            return Some(self.table_exit_position(position, &table, down, true));
        };
        if let (Some(x), Some(target)) = (
            *goal_x,
            self.painted.iter().find(|p| {
                p.row == next.row && p.table.as_ref().is_some_and(|(_, c)| *c == next.column)
            }),
        ) {
            let y = if down {
                target.origin.y
            } else {
                target.origin.y + target.layout.height() - px(target.layout.line_height())
            };
            return Some(self.vertical_hit(target, point(x, y)));
        }
        // Offscreen targets have no layout: retain a visible character offset,
        // never a raw source column (which may land in a delimiter or another cell).
        let (base, _, projection) = self.project_cell_at(&cell, position);
        let display = projection.source_to_display(byte.saturating_sub(base));
        let column = projection.rich.text[..display].chars().count();
        let projection = Projection::inline(&rope.byte_slice(next.bytes.clone()).to_string());
        let display = projection
            .rich
            .text
            .char_indices()
            .nth(column)
            .map(|(byte, _)| byte)
            .unwrap_or(projection.rich.text.len());
        let display =
            TextLayout::cursor_byte(&projection.rich.text, display, !self.vim.accepts_text());
        Some(rope.byte_to_char(next.bytes.start + projection.display_to_source(display)))
    }

    pub(super) fn display_table_at(
        &self,
        snapshot: &text::Snapshot,
        row: usize,
    ) -> Option<&TableInfo> {
        let rich = self.display_markdown_row(snapshot, row)?;
        if rich.code {
            return None;
        }
        rich.block.table.as_ref().filter(|table| {
            table.lines.contains(&row)
                && !self.formula_edit_overlaps(&table.lines)
                && table.is_complete(snapshot)
        })
    }

    pub(crate) fn table_at(&self, row: usize) -> Option<TableInfo> {
        if self.source_mode {
            return None;
        }
        self.markdown_table_at(row)
    }

    pub(super) fn markdown_table_at(&self, row: usize) -> Option<TableInfo> {
        let snapshot = self.buffer.snapshot();
        if self.editing_properties_at(row)
            || self.collapsed_properties_at(&snapshot, row).is_some()
            || self.display_math_at(&snapshot, row).is_some()
        {
            return None;
        }
        if let Some(table) = self.display_table_at(&snapshot, row) {
            return Some(table.clone());
        }
        if self
            .display_markdown_row(&snapshot, row)
            .is_some_and(|rich| rich.code)
            || !language::line_window(&snapshot, row, 0).contains('|')
        {
            return None;
        }
        self.edit_block_context(&snapshot, row)
            .table
            .filter(|table| {
                !self.formula_edit_overlaps(&table.lines) && table.is_complete(&snapshot)
            })
    }

    pub(crate) fn cell_at(&self, position: usize) -> Option<(TableInfo, TableCell)> {
        let rope = self.buffer.rope();
        let byte = rope.char_to_byte(position);
        let table = self.table_at(rope.char_to_line(position))?;
        let snapshot = self.buffer.snapshot();
        let mut cell = table.cell_at(&snapshot, byte)?;
        let (row, column) = self.table_spans(&table).get(cell.row, cell.column).owner();
        if (row, column) != (cell.row, cell.column) {
            cell = table.cells(&snapshot, row)?.get(column)?.clone();
        }
        Some((table, cell))
    }

    pub(crate) fn project_cell(&self, cell: &TableCell) -> (usize, usize, Projection) {
        self.project_cell_at(cell, self.cursor)
    }

    pub(super) fn project_cell_at(
        &self,
        cell: &TableCell,
        caret: usize,
    ) -> (usize, usize, Projection) {
        let (range, text, reveal) = self.cell_source(cell, caret);
        let editing = self.cell_edit_range(range.start, text.len());
        let projection = project_cell_source(&text, reveal, editing, &self.markdown_definitions());
        (range.start, range.end, projection)
    }

    fn cell_edit_range(&self, start: usize, len: usize) -> Option<Range<usize>> {
        let edit = self.inline_edit()?;
        (start <= edit.start && edit.end <= start + len)
            .then(|| edit.start - start..edit.end - start)
    }

    pub(super) fn table_reveal_byte(&self, caret: usize) -> Option<usize> {
        (!self.source_mode
            && !self.embedded_read_only()
            && self.vim.mode() != Some(vim::Mode::Normal)
            && self.selected_table_cells().is_none())
        .then(|| self.buffer.rope().char_to_byte(caret))
    }

    fn cell_source(&self, cell: &TableCell, caret: usize) -> (Range<usize>, String, Option<usize>) {
        // Moving a selection must not change the geometry being hit-tested.
        // Keep the pre-press presentation while dragging, then render whole
        // selected cells without edit-only delimiters or source padding.
        let (range, reveal) = match &self.selection_drag {
            Some(crate::selection::SelectionDrag::Text {
                clicks: 1,
                table_reveal,
                ..
            }) => (cell.bytes.clone(), *table_reveal),
            _ if self.selected_table_cells().is_some() => (cell.bytes.clone(), None),
            _ => (
                self.cell_range_with_carets(cell, caret),
                self.table_reveal_byte(caret),
            ),
        };
        let reveal = reveal
            .filter(|byte| (range.start..=range.end).contains(byte))
            .map(|byte| byte - range.start);
        let text = self.buffer.rope().byte_slice(range.clone()).to_string();
        (range, text, reveal)
    }

    fn cell_range_with_carets(&self, cell: &TableCell, caret: usize) -> Range<usize> {
        let rope = self.buffer.rope();
        let mut range = cell.bytes.clone();
        let slot = rope.byte_to_char(cell.slot.start)..=rope.byte_to_char(cell.slot.end);
        // Keep secondary carets visible when their cells are all padding
        // (e.g. between `gl c` and the first character of replacement text).
        for position in [caret, self.anchor].into_iter().chain(
            self.secondary_on_row(rope.char_to_line(*slot.start()), *slot.start(), *slot.end())
                .map(|c| c.head),
        ) {
            if slot.contains(&position) {
                let byte = rope.char_to_byte(position);
                range.start = range.start.min(byte);
                range.end = range.end.max(byte);
            }
        }
        range
    }

    pub(crate) fn layout_table_cell(
        &mut self,
        cell: Option<&TableCell>,
        (row, column): (usize, usize),
        table: &TableInfo,
        width: Pixels,
        window: &mut Window,
        theme: &theme::Theme,
    ) -> (Range<usize>, Arc<Projection>, Arc<TextLayout>) {
        let (range, text, reveal) = cell.map_or_else(
            || {
                let end = self.buffer.rope().char_to_byte(self.line_end(row));
                (end..end, String::new(), None)
            },
            |cell| self.cell_source(cell, self.display_caret()),
        );
        let cursor = self.buffer.rope().char_to_byte(self.cursor);
        let pending = (range.start <= cursor && cursor <= range.end)
            .then(|| self.vim_pending_input(window))
            .flatten();
        let (projection, layout) = self.cached_cell_shape(
            CellKey {
                text,
                reveal,
                width: f32::from(width).to_bits(),
                alignment: table.alignments[column],
                header: row == table.lines.start,
            },
            pending.as_deref().map(|text| (cursor - range.start, text)),
            Some(range.start),
            window,
            theme,
        );
        (range, projection, layout)
    }

    fn prepare_table_cache(&mut self, theme: &theme::Theme) -> Arc<language::Definitions> {
        let definitions = self.markdown_definitions();
        let cache = &mut self.table_widths;
        if cache.typography.as_ref() != Some(&self.typography)
            || cache.theme.as_ref() != Some(theme)
            || cache
                .definitions
                .as_ref()
                .is_none_or(|old| !same_definitions(old, &definitions))
        {
            cache.entries.clear();
            cache.cells.clear();
            cache.bytes = 0;
            cache.typography = Some(self.typography.clone());
            cache.theme = Some(*theme);
            cache.definitions = Some(definitions.clone());
        }
        definitions
    }

    fn cached_cell_shape(
        &mut self,
        key: CellKey,
        pending: Option<(usize, &str)>,
        visible_start: Option<usize>,
        window: &mut Window,
        theme: &theme::Theme,
    ) -> (Arc<Projection>, Arc<TextLayout>) {
        let definitions = self.prepare_table_cache(theme);
        let editing = visible_start.and_then(|start| self.cell_edit_range(start, key.text.len()));
        let cache = &mut self.table_widths;
        if pending.is_none()
            && editing.is_none()
            && let Some(shape) = cache.cells.get_mut(&key)
            && (visible_start.is_none()
                || (shape.projection.inline_math.is_empty()
                    && shape.projection.cell_images.is_empty()))
        {
            shape.used = cache.frame;
            return (shape.projection.clone(), shape.layout.clone());
        }
        let projection = Arc::new(project_cell_source(
            &key.text,
            key.reveal,
            editing.clone(),
            &definitions,
        ));
        let mut layout = markdown_paint::MarkdownRenderer::new(theme, &self.typography)
            .table_layout(
                &projection,
                key.header,
                px(f32::from_bits(key.width)),
                key.alignment,
                window,
                pending,
            );
        // Measure columns from stable text, but request image jobs only for
        // visible cells. Never cache a transient pending/ready media layout.
        let preview = visible_start.is_some()
            && !(projection.inline_math.is_empty() && projection.cell_images.is_empty());
        if preview {
            layout.place_inline_media(
                &projection,
                &mut self.formulae,
                theme.editor_text,
                editing.as_ref().map(|r| r.start),
                |dest| {
                    self.images
                        .request(dest, self.path.as_deref(), &mut self.retired_images)
                        .ok()
                        .flatten()
                },
                window,
            );
        }
        let layout = Arc::new(layout);
        if pending.is_none()
            && editing.is_none()
            && !preview
            && cache.cells.len() < 2048
            && cache.bytes + key.text.len() <= 2 * 1024 * 1024
        {
            cache.bytes += key.text.len();
            cache.cells.insert(
                key,
                CellShape {
                    projection: projection.clone(),
                    layout: layout.clone(),
                    used: cache.frame,
                },
            );
        }
        (projection, layout)
    }

    pub(crate) fn select_cell(
        &mut self,
        table: &TableInfo,
        row: usize,
        column: usize,
        select: bool,
        cx: &mut Context<Self>,
    ) {
        self.clear_multi_cursor();
        let snapshot = self.buffer.snapshot();
        let (row, column) = self.table_spans(table).get(row, column).owner();
        let mut cells = table.cells(&snapshot, row).unwrap_or_default();
        if column >= cells.len() {
            // GFM pads short body rows; materialize a missing cell on editing.
            let Some(source) = table_line(&snapshot, row) else {
                return;
            };
            let mut values: Vec<_> = table_cells(&source)
                .unwrap_or_default()
                .into_iter()
                .map(|r| source[r].to_owned())
                .collect();
            values.resize(table.alignments.len(), String::new());
            let text = format!("| {} |", values.join(" | "));
            let start = snapshot.rope.line_to_char(row);
            self.replace(start..self.line_end(row), &text, cx);
            cells = table
                .cells(&self.buffer.snapshot(), row)
                .unwrap_or_default();
        }
        let Some(cell) = cells.get(column) else {
            return;
        };
        self.cursor = self.buffer.rope().byte_to_char(if select {
            cell.bytes.end
        } else {
            cell.bytes.start
        });
        self.anchor = self.buffer.rope().byte_to_char(cell.bytes.start);
        self.adopt_host_selection();
        self.marked = None;
        self.reveal_cursor();
        self.request_analysis(false);
        cx.notify();
    }

    /// Unlike structural Tab while typing, Vim Tab never materializes a cell
    /// or row. Characterwise Visual keeps the anchor while moving the head.
    pub(super) fn vim_table_tab(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let mode = self.vim.mode();
        let mut in_table = false;
        let endpoints = self
            .cursor_endpoints()
            .map(|mut e| {
                let Some((table, cell)) = self.cell_at(e.head) else {
                    return e;
                };
                in_table = true;
                let Some(next) = self.table_arrow_cell(&table, &cell, forward, false) else {
                    return e;
                };
                e.head = self.vim_normal_at(self.buffer.rope().byte_to_char(next.bytes.start));
                e.goal = None;
                if mode == Some(vim::Mode::Normal) {
                    e.anchor = e.head;
                }
                e
            })
            .collect();
        if !in_table {
            return false;
        }
        self.finish_vim_change();
        self.vim.set_mode(mode); // Cancel pending counts and operators.
        self.install_cursor_endpoints(endpoints);
        self.cursor_set_changed(true, cx);
        true
    }

    pub(crate) fn table_navigate(
        &mut self,
        backward: bool,
        next_row: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((table, cell)) = self.cell_at(self.cursor) else {
            return false;
        };
        if let Some((row, column)) = self.next_table_cell(&table, &cell, !backward, next_row, true)
        {
            self.select_cell(&table, row, column, true, cx);
        } else if backward {
            let position = self
                .buffer
                .rope()
                .line_to_char(table.lines.start)
                .saturating_sub(1);
            self.move_cursor(position, false, cx);
        } else {
            let column = if next_row {
                self.table_spans(&table)
                    .get(cell.row, cell.column)
                    .rect
                    .left
            } else {
                0
            };
            let row = table.lines.end;
            self.apply_table_action(
                &table,
                table.rect().bottom,
                column,
                TableAction::InsertRow,
                cx,
            );
            if let Some(table) = self.table_at(row) {
                self.select_cell(&table, row, column, true, cx);
            }
        }
        true
    }

    pub(crate) fn table_action(&mut self, action: TableAction, cx: &mut Context<Self>) {
        let Some((table, cell)) = self.cell_at(self.cursor) else {
            return;
        };
        self.apply_table_action(&table, cell.row, cell.column, action, cx);
    }

    fn apply_table_action(
        &mut self,
        table: &TableInfo,
        row: usize,
        column: usize,
        action: TableAction,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.buffer.snapshot();
        match table.edit(&snapshot, row, column, action) {
            Ok(edit) => {
                let start = snapshot.rope.byte_to_char(edit.bytes.start);
                let end = snapshot.rope.byte_to_char(edit.bytes.end);
                let mut caret = start + edit.text[..edit.caret].chars().count();
                if matches!(action, TableAction::DeleteRow) && table.lines.len() > 3 {
                    caret = snapshot.rope.line_to_char(row.min(table.lines.end - 2));
                }
                if matches!(action, TableAction::Align(_)) {
                    caret = if self.cursor >= end {
                        self.cursor - (end - start) + edit.text.chars().count()
                    } else {
                        self.cursor
                    };
                }
                // Column edits, row moves and sorts serialize the whole table.
                // Keep its view out of the generic deletion/rebase path.
                let header = table.lines.start;
                let view = if edit.bytes.start == snapshot.rope.line_to_byte(header) {
                    self.table_views.remove(&header)
                } else {
                    None
                };
                self.replace_at(start..end, &edit.text, caret, cx);
                if let Some(mut view) = view {
                    if self.buffer.snapshot().revision != snapshot.revision {
                        view.remap_columns(table.alignments.len(), column, action);
                    }
                    self.table_views.insert(header, view);
                }
                if matches!(action, TableAction::Align(_)) {
                    self.select_cell(table, row, column, false, cx);
                } else if matches!(action, TableAction::DeleteRow) {
                    let row = row.min(if table.lines.len() > 3 {
                        table.lines.end - 2
                    } else {
                        row
                    });
                    self.select_cell(table, row, column, false, cx);
                } else {
                    self.cursor = self.rendered_caret(self.cursor);
                    self.anchor = self.cursor;
                    self.reveal_cursor();
                }
            }
            Err(message) => {
                self.status = message.into();
                cx.notify();
            }
        }
    }

    pub(crate) fn insert_table(&mut self, rows: usize, columns: usize, cx: &mut Context<Self>) {
        if !INSERT_ROWS.contains(&rows) || !INSERT_COLUMNS.contains(&columns) {
            return;
        }
        self.finish_vim_change();
        let row = self.buffer.rope().char_to_line(self.cursor);
        let start = self.line_end(row);
        let eol = self.vim_eol();
        let mut text = String::new();
        if start > self.buffer.rope().line_to_char(row) {
            text.push_str(eol);
            text.push_str(eol);
        }
        let caret = start + text.len() + 2;
        let empty = format!("{}|{eol}", "|  ".repeat(columns));
        text.push_str(&empty);
        text.push_str(&"| --- ".repeat(columns));
        text.push('|');
        text.push_str(eol);
        for _ in 1..rows {
            text.push_str(&empty);
        }
        self.replace_at(start..start, &text, caret, cx);
        self.finish_vim_change();
        self.reveal_cursor();
        if !self.source_mode
            && let Some(table) = self.table_at(self.buffer.rope().char_to_line(self.cursor))
        {
            self.select_cell(&table, table.lines.start, 0, true, cx);
        }
    }

    pub(crate) fn replace_cell_text(
        &mut self,
        range: Range<usize>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((range, text)) = self.plan_cell_text(range, text) else {
            return false;
        };
        self.replace(range, &text, cx);
        true
    }

    pub(super) fn plan_cell_text(
        &self,
        range: Range<usize>,
        text: &str,
    ) -> Option<(Range<usize>, String)> {
        let (_, cell) = self.cell_at(range.start)?;
        let rope = self.buffer.rope();
        let bytes = rope.char_to_byte(range.start)..rope.char_to_byte(range.end);
        if bytes.start < cell.slot.start || bytes.end > cell.slot.end {
            return None;
        }
        let (base, _, projection) = self.project_cell(&cell);
        let source = rope.byte_slice(base..cell.slot.end).to_string();
        let local = bytes.start.saturating_sub(base)..bytes.end.saturating_sub(base);
        // A literal typed into an empty cell must not make the caret disappear
        // into a neighboring cell before the user can finish typing.
        let encoded = if matches!(text, "<" | ">" | "^")
            && bytes.start <= cell.bytes.start
            && bytes.end >= cell.bytes.end
        {
            format!("\\{text}")
        } else {
            escape_cell_input(text)
        };
        let (local, encoded) = projection.edit(&source, local, &encoded);
        let range = rope.byte_to_char(base + local.start)..rope.byte_to_char(base + local.end);
        Some((range, encoded))
    }

    pub(crate) fn table_break(&mut self, cx: &mut Context<Self>) -> bool {
        if self.cell_at(self.cursor).is_none() {
            return false;
        }
        self.replace_cell_text(self.selection(), "\n", cx)
    }
}

#[cfg(test)]
mod tests {
    use super::Editor;
    use gpui::{AppContext, IntoElement, TestAppContext, point, px, size};

    const TABLE: &str = "| **中**文 | b |\n| --- | ---: |\n| x<br>y<br>z |  |\n| last | end |";

    #[gpui::test]
    fn resizing_into_and_out_of_overflow_preserves_selection_and_undo(cx: &mut TestAppContext) {
        use gpui::MouseButton::Left;
        cx.update(theme::init);
        let source = "| A | B |\n| --- | --- |\n| x | y |\n";
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
            e.anchor = 2;
            e.cursor = 3;
        });
        visual.simulate_resize(size(px(800.), px(500.)));
        let (edge, viewport) = editor.read_with(visual, |e, _| {
            let header = e.painted.first().unwrap().bounds;
            (
                point(header.right(), header.center().y),
                e.table_viewport(e.bounds.unwrap()),
            )
        });
        let drag = |visual: &mut gpui::VisualTestContext, start, end| {
            visual.simulate_mouse_move(start, None, Default::default());
            visual.simulate_mouse_down(start, Left, Default::default());
            visual.simulate_mouse_move(end, Left, Default::default());
            visual.simulate_mouse_up(end, Left, Default::default());
        };
        // Leave only half the second column visible.
        drag(visual, edge, point(viewport.right() - px(40.), edge.y));
        let bottom = editor.read_with(visual, |e, _| {
            let last = e.painted[3].bounds;
            assert_eq!(last.right(), viewport.right() + px(40.));
            last.bottom()
        });
        let thumb = point(viewport.center().x, bottom - px(4.));
        drag(visual, thumb, point(viewport.right(), bottom + px(50.)));
        let shifted = editor.read_with(visual, |e, _| {
            assert_eq!(e.painted[3].bounds.right(), viewport.right());
            point(e.painted[0].bounds.right(), edge.y)
        });
        drag(visual, shifted, point(viewport.left(), edge.y));
        editor.update(visual, |e, cx| {
            assert_eq!(e.painted[0].bounds.left(), viewport.left());
            assert_eq!(e.painted[0].bounds.size.width, px(80.));
            assert_eq!(e.selection(), 2..3);
            assert_eq!(e.buffer.rope().to_string(), source);
            assert!(!e.history_step(false, false, cx));
        });
    }

    #[gpui::test]
    fn table_views_follow_header_edits_and_never_transfer_to_a_replacement(
        cx: &mut TestAppContext,
    ) {
        cx.update(theme::init);
        let source = format!("{TABLE}\n\n{TABLE}\n");
        let editor = cx.new(|cx| Editor::with_contents(None, &source, cx));
        editor.update(cx, |e, cx| {
            let view = super::TableView {
                widths: vec![Some(px(240.)), None],
                offset: px(37.),
            };
            e.table_views.insert(5, view.clone());
            e.replace(0..0, "标题\n\n", cx);
            assert_eq!(e.table_views.get(&7), Some(&view));
            let header = e.buffer.rope().line_to_char(7) + 2;
            e.replace(header..header, "新", cx);
            assert_eq!(e.table_views.get(&7), Some(&view));
            e.history_step(false, false, cx);
            e.history_step(false, false, cx);
            assert_eq!(e.table_views.get(&5), Some(&view));
            e.history_step(true, false, cx);
            assert_eq!(e.table_views.get(&7), Some(&view));

            // Deleting a different table moves the second table to its row.
            let second = e.buffer.rope().line_to_char(7);
            e.table_views.insert(2, Default::default());
            e.replace(0..second, "", cx);
            assert_eq!(e.table_views.len(), 1);
            assert_eq!(e.table_views.get(&0), Some(&view));
            e.replace(
                0..e.buffer.rope().len_chars(),
                "| A |\n| --- |\n| B |\n",
                cx,
            );
            assert!(e.table_views.is_empty());
        });
    }

    #[gpui::test]
    fn referenced_images_share_the_standalone_and_table_preview(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::new(40, 40)
            .save(dir.path().join("tiny.png"))
            .unwrap();
        cx.update(theme::init);
        let source = "text\n\n![full][pic]\n\n| Images |\n| --- |\n| before ![cat][pic] ![](tiny.png) after |\n\n[pic]: tiny.png\n";
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.path = Some(dir.path().join("note.md"));
            editor
        });
        let draw = |visual: &mut gpui::VisualTestContext| {
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
        };
        draw(visual);
        editor.update(visual, |e, cx| e.poll_media(cx));
        visual.run_until_parked();
        draw(visual);
        editor.read_with(visual, |e, _| {
            let block = e.painted.iter().find(|r| r.row == 2).unwrap();
            assert!(block.image.as_ref().unwrap().open_target().is_some());
            let cell = e.painted.iter().find(|r| r.row == 6).unwrap();
            assert_eq!(cell.layout.inline_preview_count(), 2);
            assert!(cell.layout.height() >= px(40.));
            assert!(cell.projection.rich.text.starts_with("before "));
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }

    #[gpui::test]
    fn cell_cache_tracks_content_reveal_geometry_and_style(cx: &mut TestAppContext) {
        use language::TableInfo;
        use std::sync::Arc;
        cx.update(theme::init);
        let source = "| a | b |\n|---|---|\n| **bold** | x |\n| **bold** | x |\n";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                let mut theme = theme::theme(cx);
                let table = TableInfo::from_lines(&e.buffer.snapshot(), 0..4).unwrap();
                let first = table.cells(&e.buffer.snapshot(), 2).unwrap()[0].clone();
                let second = table.cells(&e.buffer.snapshot(), 3).unwrap()[0].clone();
                let shape = |e: &mut Editor,
                             cell: &language::TableCell,
                             width,
                             theme: &theme::Theme,
                             window: &mut gpui::Window| {
                    e.layout_table_cell(
                        Some(cell),
                        (cell.row, cell.column),
                        &table,
                        width,
                        window,
                        theme,
                    )
                };
                let (a_range, a_projection, a) = shape(e, &first, px(200.), &theme, window);
                e.table_widths.begin_frame();
                let (b_range, _, b) = shape(e, &second, px(200.), &theme, window);
                assert_ne!(a_range, b_range);
                assert!(Arc::ptr_eq(&a, &b));
                assert_eq!(a_projection.rich.text, "bold");
                let cached = e.table_widths.cells.len();
                let (_, pending) = e.cached_cell_shape(
                    super::CellKey {
                        text: e.buffer.rope().byte_slice(a_range.clone()).to_string(),
                        reveal: None,
                        width: 200f32.to_bits(),
                        alignment: table.alignments[0],
                        header: false,
                    },
                    Some((2, "j")),
                    Some(a_range.start),
                    window,
                    &theme,
                );
                assert_eq!(pending.pending_input_text().as_deref(), Some("j"));
                assert_eq!(e.table_widths.cells.len(), cached);
                assert!(a.pending_input_text().is_none());
                let (_, _, unchanged) = shape(e, &first, px(200.), &theme, window);
                assert!(Arc::ptr_eq(&a, &unchanged));
                e.table_column_widths(&table, px(800.), window, &theme);
                let cached = e.table_widths.cells.len();
                shape(e, &first, px(f32::MAX), &theme, window);
                assert_eq!(
                    e.table_widths.cells.len(),
                    cached,
                    "the unwrapped sample is already in the cell cache"
                );
                e.cursor = e.buffer.rope().byte_to_char(first.bytes.start + 3);
                let (_, revealed, caret) = shape(e, &first, px(200.), &theme, window);
                assert!(revealed.rich.text.contains("**"));
                assert!(!Arc::ptr_eq(&a, &caret));
                e.cursor = 0;
                let (_, _, narrow) = shape(e, &first, px(30.), &theme, window);
                assert!(!Arc::ptr_eq(&a, &narrow));
                e.typography.buffer_font_size = 24;
                let (_, _, font) = shape(e, &first, px(200.), &theme, window);
                assert!(!Arc::ptr_eq(&a, &font));
                theme.editor_text ^= 0x00ff00;
                let (_, _, color) = shape(e, &first, px(200.), &theme, window);
                assert!(!Arc::ptr_eq(&font, &color));
                let start = e.buffer.rope().byte_to_char(first.bytes.start);
                let end = e.buffer.rope().byte_to_char(first.bytes.end);
                e.buffer.replace(start..end, "changed");
                let changed = table.cells(&e.buffer.snapshot(), 2).unwrap()[0].clone();
                let (_, projection, edited) = shape(e, &changed, px(200.), &theme, window);
                assert_eq!(projection.rich.text, "changed");
                assert!(!Arc::ptr_eq(&color, &edited));
                e.table_widths.begin_frame();
                e.table_widths.begin_frame();
                // Idle paints must not evict samples: cached column widths
                // need no measurement until the next edit.
                let (_, _, idle) = shape(e, &changed, px(200.), &theme, window);
                assert!(Arc::ptr_eq(&edited, &idle));
                e.table_widths.begin_frame();
                e.table_widths.begin_frame();
                e.table_widths.bytes = 1024 * 1024;
                e.table_widths.begin_frame();
                assert!(e.table_widths.cells.is_empty());
                assert_eq!(e.table_widths.bytes, 0);
            });
        });
    }

    #[gpui::test]
    fn numeric_table_header_stays_on_one_line(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "| 阶段 | node0 | node1 | node0 − node1 |\n| --- | ---: | ---: | ---: |\n| 前期前缀构建的 `store_kvc` | **720** | **480** | **+240** |\n| 后续命中加载请求的补充写入 | **192** | **208** | **-16** |\n| **合计** | **912** | **688** | **+224** |";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        for width in [1000., 650., 450.] {
            visual.draw(point(px(0.), px(0.)), size(px(width), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            editor.update(visual, |editor, _| {
                let headers: Vec<_> = editor
                    .painted
                    .iter()
                    .filter(|p| p.row == 0 && p.table.is_some())
                    .collect();
                assert_eq!(headers.len(), 4);
                assert!(
                    headers[3].bounds.size.width - px(20.) >= headers[3].layout.unwrapped_width(),
                    "viewport {width}"
                );
                assert_eq!(
                    headers[3].layout.height(),
                    headers[1].layout.height(),
                    "viewport {width}"
                );
            });
        }
        visual.update(|window, _| window.remove_window());
    }

    #[test]
    fn adaptive_widths_fit_and_preserve_minimums() {
        assert_eq!(
            super::fit_columns(&[80., 240., 80.], &[80.; 3], 600.),
            vec![80., 240., 80.]
        );
        assert_eq!(
            super::fit_columns(&[80., 240., 80.], &[80.; 3], 200.),
            vec![80.; 3]
        );
        assert_eq!(super::fit_columns(&[80.; 3], &[80.; 3], 600.), vec![80.; 3]);
        assert!(super::fit_columns(&[], &[], 600.).is_empty());
        let widths = super::fit_columns(&[120., 500., 200.], &[80.; 3], 700.);
        assert!(widths[1] > widths[2] && widths[2] > widths[0]);
        assert!((widths.iter().sum::<f32>() - 700.).abs() < 0.001);
        let minimums = [80., 80., 80., 150.];
        let widths = super::fit_columns(&[300., 80., 80., 150.], &minimums, 450.);
        assert_eq!(widths[3], 150.);
        assert_eq!(widths.iter().sum::<f32>(), 450.);
        assert_eq!(
            super::fit_columns(&[300., 80., 80., 150.], &minimums, 320.),
            minimums
        );
    }

    #[gpui::test]
    fn short_tables_do_not_stretch_when_the_window_grows(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            Editor::with_contents(None, "| a | b |\n| --- | --- |\n| x | y |", cx)
        });
        for width in [650., 1000., 1400.] {
            visual.draw(point(px(0.), px(0.)), size(px(width), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            editor.update(visual, |editor, _| {
                for row in [0, 2] {
                    let cells: Vec<_> = editor
                        .painted
                        .iter()
                        .filter(|p| p.row == row && p.table.is_some())
                        .collect();
                    assert_eq!(cells.len(), 2);
                    assert_eq!(cells[1].bounds.right() - cells[0].bounds.left(), px(160.));
                    let bounds = editor.bounds.unwrap();
                    assert_eq!(
                        cells[0].bounds.left(),
                        bounds.left() + editor.content_inset(bounds.size.width)
                    );
                }
            });
        }
    }

    #[gpui::test]
    fn adaptive_columns_share_geometry_and_hit_testing(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let text = "| ID | Description | Status |\n| --- | --- | --- |\n| 1 | A much longer description with 中文 and **bold** text | OK |\n| 2 | short | OK |\n";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, text, cx));
        for width in [1000., 650.] {
            visual.draw(point(px(0.), px(0.)), size(px(width), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            editor.update(visual, |editor, _| {
                let cells: Vec<_> = editor
                    .painted
                    .iter()
                    .filter(|p| p.row == 2 && p.table.is_some())
                    .collect();
                assert_eq!(cells.len(), 3);
                assert!(cells[1].bounds.size.width > cells[0].bounds.size.width * 2.);
                assert_eq!(cells[0].bounds.right(), cells[1].bounds.left());
                for cell in cells {
                    let column = cell.table.as_ref().unwrap().1;
                    let header = editor
                        .painted
                        .iter()
                        .find(|p| p.row == 0 && p.table.as_ref().is_some_and(|(_, c)| *c == column))
                        .unwrap();
                    assert_eq!(cell.bounds.size.width, header.bounds.size.width);
                    let position = editor
                        .buffer
                        .rope()
                        .byte_to_char(cell.index_at(cell.origin));
                    assert_eq!(location(editor, position), (2, column));
                }
                assert_eq!(editor.buffer.rope().to_string(), text);
            });
        }
    }

    #[gpui::test]
    fn adaptive_measurements_refresh_after_edits_and_font_changes(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            Editor::with_contents(None, "| a | b |\n| --- | --- |\n| x | y |", cx)
        });
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                let theme = theme::theme(cx);
                let table = editor.table_at(0).unwrap();
                let before = editor.table_column_widths(&table, px(600.), window, &theme);
                assert_eq!(before, vec![px(80.); 2]);
                let cell = table.cells(&editor.buffer.snapshot(), 2).unwrap()[1].clone();
                let start = editor.buffer.rope().byte_to_char(cell.bytes.start);
                let end = editor.buffer.rope().byte_to_char(cell.bytes.end);
                editor.replace(start..end, "a significantly longer description", cx);
                let after = editor.table_column_widths(&table, px(600.), window, &theme);
                assert!(after[1] > after[0]);
                let measured = editor.table_widths.entries[0].1[1];
                editor.typography.buffer_font_size = 24;
                editor.table_column_widths(&table, px(600.), window, &theme);
                assert!(editor.table_widths.entries[0].1[1] > measured);
                assert_eq!(editor.table_widths.entries.len(), 1);
            });
        });
    }

    fn place(editor: &mut Editor, row: usize, column: usize, end: bool) {
        let table = editor.table_at(row).unwrap();
        let cell = table.cells(&editor.buffer.snapshot(), row).unwrap()[column].clone();
        editor.cursor = editor.buffer.rope().byte_to_char(cell.bytes.start);
        editor.anchor = editor.cursor;
        let (_, _, projection) = editor.project_cell(&cell);
        let byte = cell.bytes.start
            + projection.display_to_source(if end { projection.rich.text.len() } else { 0 });
        editor.cursor = editor.buffer.rope().byte_to_char(byte);
        editor.anchor = editor.cursor;
    }

    fn location(editor: &Editor, position: usize) -> (usize, usize) {
        let (_, cell) = editor.cell_at(position).unwrap();
        (cell.row, cell.column)
    }

    #[gpui::test]
    fn arrow_events_leave_table_and_vertical_arrows_can_return(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let text = format!("before\n\n{TABLE}\n\nafter\n");
        let (editor, cx) = cx.add_window_view(|_, cx| Editor::with_contents(None, &text, cx));
        cx.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
        for (key, row, column, end, expected_row) in [
            ("left", 2, 0, false, 0),
            ("up", 2, 0, false, 0),
            ("up", 2, 1, false, 0),
            ("right", 5, 1, true, 7),
            ("down", 5, 0, true, 7),
            ("down", 5, 1, true, 7),
        ] {
            editor.update(cx, |editor, _| place(editor, row, column, end));
            cx.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            cx.simulate_keystrokes(key);
            editor.update(cx, |editor, _| {
                assert_eq!(
                    editor.buffer.rope().char_to_line(editor.cursor),
                    expected_row,
                    "{key}"
                );
                assert!(editor.cell_at(editor.cursor).is_none(), "{key}");
                assert_eq!(editor.cursor, editor.anchor);
                assert_eq!(editor.buffer.rope().to_string(), text);
            });
            if matches!(key, "up" | "down") {
                cx.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                cx.simulate_keystrokes(if key == "up" { "down" } else { "up" });
                editor.update(cx, |editor, _| {
                    assert_eq!(location(editor, editor.cursor).0, row);
                });
            }
        }
    }

    #[gpui::test]
    fn arrows_leave_table_for_adjacent_code_body(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = concat!(
            "```\nhi\n```\n\n",
            "|  id | name |\n| --- | --- |\n| 100 | liu |\n\n",
            "```\nfirst\nlast\n```",
        );
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, source, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        for (key, row, column, end, expected_row) in [
            ("up", 4, 0, false, 1),
            ("up", 4, 1, false, 1),
            ("left", 4, 0, false, 1),
            ("down", 6, 0, true, 9),
            ("down", 6, 1, true, 9),
            ("right", 6, 1, true, 9),
        ] {
            editor.update(visual, |editor, _| place(editor, row, column, end));
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.simulate_keystrokes(key);
            editor.read_with(visual, |editor, _| {
                assert_eq!(
                    editor.buffer.rope().char_to_line(editor.cursor),
                    expected_row,
                    "{key} from row {row}, column {column} should reach the code body"
                );
                assert_eq!(editor.cursor, editor.anchor);
                assert_eq!(editor.buffer.rope().to_string(), source);
            });
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn exits_reach_text_or_existing_eof_line_without_editing(cx: &mut TestAppContext) {
        for eol in ["\n", "\r\n"] {
            for (prefix, suffix) in [("before\n", "\nafter"), ("", "\n"), ("", "")] {
                let text = format!("{prefix}{TABLE}{suffix}").replace('\n', eol);
                let first = usize::from(!prefix.is_empty());
                let last = first + 3;
                let editor = cx.new(|cx| Editor::with_contents(None, &text, cx));
                editor.update(cx, |editor, _| {
                    // No painted layout: navigation must work offscreen as well.
                    for vertical in [false, true] {
                        for forward in [false, true] {
                            let row = if forward { last } else { first };
                            place(editor, row, usize::from(forward), forward);
                            let expected = if forward && !suffix.is_empty() {
                                editor.buffer.rope().line_to_char(last + 1)
                            } else if !forward && !prefix.is_empty() {
                                editor.line_end(0)
                            } else {
                                editor.cursor
                            };
                            let actual = if vertical {
                                editor.vertical_position(forward)
                            } else {
                                editor.visual_step(forward)
                            };
                            assert_eq!(
                                actual, expected,
                                "{eol:?} {prefix:?} {suffix:?} {vertical} {forward}"
                            );
                        }
                    }
                    assert_eq!(editor.buffer.rope().to_string(), text);
                });
            }
        }
    }

    #[gpui::test]
    fn tab_and_enter_skip_covered_slots_even_when_the_owner_is_on_the_right(
        cx: &mut TestAppContext,
    ) {
        cx.update(theme::init);
        let source = "| > | Title | C |\n| --- | --- | --- |\n| ^ | ^ | 1 |\n| a | b | 2 |\n";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, source, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(900.), px(600.)));
        for (key, target) in [
            ("ctrl-home", (0, 1)),
            ("tab", (0, 2)),
            ("tab", (2, 2)),
            ("shift-tab", (0, 2)),
            ("shift-tab", (0, 1)),
            ("enter", (3, 0)),
        ] {
            visual.simulate_keystrokes(key);
            editor.read_with(visual, |e, _| {
                assert_eq!(location(e, e.cursor), target, "{key}");
                assert_eq!(e.buffer.rope().to_string(), source);
            });
        }
        visual.simulate_input("^");
        editor.read_with(visual, |e, _| {
            assert!(e.buffer.rope().to_string().contains("| \\^ | b |"));
            assert_eq!(location(e, e.cursor), (3, 0));
        });
    }

    #[gpui::test]
    fn four_arrow_key_events_cross_cells(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, cx) = cx.add_window_view(|_, cx| Editor::with_contents(None, TABLE, cx));
        cx.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
        let mut actual = Vec::new();
        for (key, row, column, end) in [
            ("left", 0, 1, false),
            ("right", 0, 0, true),
            ("up", 2, 1, false),
            ("down", 0, 1, true),
        ] {
            editor.update(cx, |editor, _| place(editor, row, column, end));
            cx.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            if key == "up" {
                // A scrolled viewport may contain the first body row but not
                // its header. The fallback must still skip the separator.
                editor.update(cx, |editor, _| editor.painted.retain(|p| p.row != 0));
            }
            cx.simulate_keystrokes(key);
            actual.push(cx.update(|_, cx| {
                let editor = editor.read(cx);
                assert_eq!(editor.cursor, editor.anchor);
                location(editor, editor.cursor)
            }));
        }
        assert_eq!(actual, [(0, 0), (0, 1), (0, 1), (2, 1)]);
    }

    #[gpui::test]
    fn soft_wrap_stays_in_cell_and_short_rows_do_not_mutate(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let text = format!(
            "| a | b |\n| --- | --- |\n| {} | c |\n| short |\n",
            "word ".repeat(80)
        );
        let (editor, cx) = cx.add_window_view(|_, cx| Editor::with_contents(None, &text, cx));
        cx.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.update(cx, |editor, _| {
            place(editor, 2, 0, false);
            let start = editor.cursor;
            editor.cursor = editor.vertical_position(true);
            assert!(editor.cursor > start);
            assert_eq!(location(editor, editor.cursor), (2, 0));
            assert_eq!(editor.vertical_position(false), start);
            // The short neighbor must leave the tall row immediately, not get
            // trapped by whitespace added to match the wrapped cell's height.
            place(editor, 2, 1, false);
            assert_eq!(location(editor, editor.vertical_position(true)), (3, 0));
            place(editor, 3, 0, true);
            assert_eq!(editor.visual_step(true), editor.buffer.rope().len_chars());
            place(editor, 2, 1, true);
            assert_eq!(location(editor, editor.visual_step(true)), (3, 0));
            assert_eq!(editor.buffer.rope().to_string(), text);
        });
    }

    #[gpui::test]
    fn horizontal_arrows_cross_cells_and_preserve_edges(cx: &mut TestAppContext) {
        let editor = cx.new(|cx| Editor::with_contents(None, TABLE, cx));
        editor.update(cx, |editor, cx| {
            // Normal mode navigates rendered text rather than inline markers.
            editor.vim.set_mode(Some(crate::vim::Mode::Normal));
            // Each edge in reading order, including the empty cell and hidden separator.
            let cells = [(0, 0), (0, 1), (2, 0), (2, 1), (3, 0), (3, 1)];
            for pair in cells.windows(2) {
                place(editor, pair[0].0, pair[0].1, true);
                assert_eq!(location(editor, editor.visual_step(true)), pair[1]);
                place(editor, pair[1].0, pair[1].1, false);
                assert_eq!(location(editor, editor.visual_step(false)), pair[0]);
            }
            for (row, column, forward) in [(0, 0, false), (3, 1, true)] {
                place(editor, row, column, forward);
                assert_eq!(editor.visual_step(forward), editor.cursor);
            }
            place(editor, 0, 0, false);
            let start = editor.cursor;
            editor.cursor = editor.visual_step(true);
            assert_eq!(
                editor.buffer.rope().slice(start..editor.cursor).to_string(),
                "中"
            );
            assert_eq!(editor.visual_step(false), start);
            // Deletion still stops at cell boundaries after arrow behavior changes.
            for backward in [false, true] {
                place(editor, 2, 1, !backward);
                editor.visual_delete(backward, cx);
            }
            assert_eq!(editor.buffer.rope().to_string(), TABLE);
            editor.source_mode = true;
            assert_eq!(
                editor.visual_step(true),
                text::grapheme_boundary(editor.buffer.rope(), editor.cursor, true)
            );
        });
    }

    #[gpui::test]
    fn vim_normal_tab_moves_each_caret_without_editing(cx: &mut TestAppContext) {
        use crate::multi_cursor::Endpoints;
        cx.update(theme::init);
        let source = "| 姓名 | 城市 |\n| --- | --- |\n| Alice | 北京 |\n| Bob |";
        let at = |word: &str| source[..source.find(word).unwrap()].chars().count();
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
            e.vim.set_mode(Some(vim::Mode::Normal));
            e.install_cursor_endpoints(vec![
                Endpoints::caret(at("姓名") + 1),
                Endpoints::caret(at("Alice") + 2),
            ]);
            crate::selection::wait_for_selection_index(e);
        });
        for (keys, expected) in [
            ("tab", ["城市", "北京"]),
            ("tab", ["Alice", "Bob"]),
            ("tab", ["北京", "Bob"]),
            ("shift-tab", ["Alice", "北京"]),
            ("shift-tab", ["城市", "Alice"]),
        ] {
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.vim.mode(), Some(vim::Mode::Normal));
                let carets: Vec<_> = e.cursor_endpoints().map(|c| (c.head, c.anchor)).collect();
                assert_eq!(carets, expected.map(|word| (at(word), at(word))));
                assert_eq!(e.buffer.rope().to_string(), source);
            });
        }
    }

    #[gpui::test]
    fn counted_table_exits_use_each_cursor_as_the_origin(cx: &mut TestAppContext) {
        use crate::multi_cursor::Endpoints;
        cx.update(theme::init);
        let source =
            "| first | second |\n|---|---|\n| alpha | beta |\nabcdefghijklmnopqrstuvwxyz0123456789";
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
            e.vim.set_mode(Some(vim::Mode::Normal));
            crate::selection::wait_for_selection_index(e);
        });
        let heads = [
            source.find("first").unwrap(),
            source.find("second").unwrap(),
        ];
        editor.update(visual, |e, _| {
            e.install_cursor_endpoints(heads.map(Endpoints::caret).to_vec())
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        // At BOF neither the primary nor the secondary can leave the table.
        visual.simulate_keystrokes("k");
        editor.read_with(visual, |e, _| {
            assert_eq!(
                e.cursor_endpoints().map(|c| c.head).collect::<Vec<_>>(),
                heads
            );
        });
        // The second step of a count must hit the paragraph at each body's
        // x, not the primary cursor's still-uncommitted header position.
        visual.simulate_keystrokes("2 j");
        editor.read_with(visual, |e, _| {
            let positions: Vec<_> = e.cursor_endpoints().map(|c| c.head).collect();
            assert_eq!(positions.len(), 2);
            assert!(positions[0] < positions[1]);
            assert!(
                positions
                    .iter()
                    .all(|&at| e.buffer.rope().char_to_line(at) == 3)
            );
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }

    #[gpui::test]
    fn vertical_cell_end_is_a_grapheme_in_normal_mode_and_an_insertion_stop_in_insert(
        cx: &mut TestAppContext,
    ) {
        cx.update(theme::init);
        let source = "| e\u{301} |\n|---|\n| abcdefghijklmnop |\n";
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
            e.source_mode = false;
            crate::selection::wait_for_selection_index(e);
        });
        for painted in [true, false] {
            for (mode, expected) in [(vim::Mode::Normal, 2), (vim::Mode::Insert, 4)] {
                editor.update(visual, |e, cx| {
                    e.vim.set_mode(Some(mode));
                    e.move_cursor(
                        e.buffer.rope().byte_to_char(source.find('p').unwrap()),
                        false,
                        cx,
                    );
                });
                visual.update(|window, cx| window.draw(cx).clear(cx));
                editor.update(visual, |e, _| {
                    if !painted {
                        e.painted.clear();
                    }
                    assert_eq!(
                        e.vertical_position(false),
                        expected,
                        "{mode:?}, painted={painted}"
                    );
                });
            }
        }
    }

    #[gpui::test]
    fn vertical_arrows_use_text_height_and_same_column(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, cx) = cx.add_window_view(|_, cx| Editor::with_contents(None, TABLE, cx));
        cx.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.update(cx, |editor, _| {
            for column in 0..2 {
                for pair in [(0, 2), (2, 3)] {
                    place(editor, pair.0, column, true);
                    assert_eq!(
                        location(editor, editor.vertical_position(true)),
                        (pair.1, column)
                    );
                    place(editor, pair.1, column, false);
                    assert_eq!(
                        location(editor, editor.vertical_position(false)),
                        (pair.0, column)
                    );
                }
                for (row, down) in [(0, false), (3, true)] {
                    place(editor, row, column, down);
                    assert_eq!(editor.vertical_position(down), editor.cursor);
                }
            }
            place(editor, 2, 0, false);
            let start = editor.cursor;
            editor.cursor = editor.vertical_position(true);
            assert_eq!(location(editor, editor.cursor), (2, 0));
            assert!(editor.cursor > start);
            assert_eq!(editor.vertical_position(false), start);
            // Navigation also works when a target is not in the painted viewport.
            editor.painted.clear();
            for column in 0..2 {
                place(editor, 0, column, false);
                assert_eq!(
                    location(editor, editor.vertical_position(true)),
                    (2, column)
                );
                place(editor, 2, column, false);
                assert_eq!(
                    location(editor, editor.vertical_position(false)),
                    (0, column)
                );
            }
            assert_eq!(editor.buffer.rope().to_string(), TABLE);
        });
    }
}
