//! The displayed analysis is an edit-rebased snapshot, not an arbitrary stale
//! parse. Ordinary edits retain block geometry and remap source-byte highlights
//! until a worker replaces them. Structural edits refresh bounded contexts.
use crate::{
    Analysis, BlockContext, BlockPrefix, DisplayMath, FenceMarker, FenceRole, RichLine, Span,
    Viewport, line_window, local_block_contexts_with_fences,
};
use text::Snapshot;
use tree_sitter::InputEdit;

impl Analysis {
    pub fn row(&self, row: usize) -> Option<&RichLine> {
        self.rows.get(self.viewport.index(row)?)
    }

    /// An editor-created or edited formula has just been verified against its
    /// own source span. Keep the transition to preview synchronous while the
    /// whole-document worker catches up.
    pub fn retain_formula(&mut self, math: DisplayMath) {
        if formula_fits_rows(&math, &self.viewport, &self.rows) {
            self.formulae.insert(math);
        }
    }

    /// Caller has checked that edits leave block topology unchanged and
    /// don't touch cached code or table rows.
    pub fn refresh_plain_text(&mut self, after: &Snapshot, edits: &[InputEdit]) {
        for edit in edits {
            let refreshed = self.refresh_plain_row(after, edit.start_position.row);
            debug_assert!(
                refreshed,
                "plain-text batch must not edit cached code or tables"
            );
        }
        self.display_revision = after.revision;
    }

    /// A row outside this cache also needs no structural rebase.
    fn refresh_plain_row(&mut self, after: &Snapshot, row: usize) -> bool {
        if let Some(index) = self.viewport.index(row)
            && let Some(rich) = self.rows.get_mut(index)
        {
            if rich.code || rich.block.table.is_some() {
                return false;
            }
            rich.text = line_window(after, row, self.viewport.column);
            rich.spans.clear();
        }
        true
    }

    /// Resolve fence input without treating a known preceding closer as an opener.
    pub fn fence_input_context(&self, snapshot: &Snapshot, row: usize) -> BlockContext {
        if !self.provisional
            && self.revision == snapshot.revision
            && let Some(rich) = self.row(row).filter(|rich| rich.block.in_fence)
        {
            return rich.block.clone();
        }
        // The local parse terminates its last row, so it can recognize an
        // opening delimiter typed at EOF even before Enter adds a newline.
        local_block_contexts_with_fences(
            snapshot,
            row..row + 1,
            256,
            self.rows.iter().map(|r| &r.block),
        )
        .remove(0)
    }

    pub fn rebase_edit(
        &mut self,
        before: &Snapshot,
        after: &Snapshot,
        edit: &InputEdit,
        viewport: Viewport,
    ) {
        assert_eq!(self.display_revision, before.revision);
        if self.viewport == viewport
            && simple_text_edit(before, after, edit)
            && self.refresh_plain_row(after, edit.start_position.row)
        {
            self.display_revision = after.revision;
            return;
        }
        let structural = self.structural_edit(before, after, edit);
        let local_structure = structural && local_structure_edit(before, after, edit);
        let row_delta = edit.new_end_position.row as isize - edit.old_end_position.row as isize;
        let map_row = |row: usize| {
            if row <= edit.start_position.row {
                row
            } else if row > edit.old_end_position.row {
                row.saturating_add_signed(row_delta)
            } else {
                edit.start_position.row
            }
        };
        let map_byte = |byte: usize, end: bool| {
            if byte < edit.start_byte || (!end && byte == edit.start_byte) {
                byte
            } else if byte >= edit.old_end_byte {
                edit.new_end_byte + byte - edit.old_end_byte
            } else if end {
                edit.new_end_byte
            } else {
                edit.start_byte
            }
        };
        // All work below is proportional to cached/visible rows, not file size.
        let spans: Vec<_> = self
            .viewport
            .ranges()
            .flatten()
            .zip(&self.rows)
            .filter(|(_, row)| row.code)
            .flat_map(|(number, row)| {
                let offset = window_start(before, number, self.viewport.column);
                row.spans.iter().filter_map(move |span| {
                    let start = map_byte(offset + span.bytes.start, false);
                    let end = map_byte(offset + span.bytes.end, true);
                    (start < end).then_some(Span {
                        bytes: start..end,
                        style: span.style,
                    })
                })
            })
            .collect();
        let contexts: Vec<_> = self
            .rows
            .iter()
            .filter(|r| (r.code && r.block.closed_fence) || r.block.table.is_some())
            .filter(|r| !structural || unaffected_fence(&r.block, before, edit, local_structure))
            .map(|row| {
                let mut block = row.block.clone();
                if let Some(lines) = &mut block.fence_lines {
                    lines.start = map_row(lines.start);
                    lines.end = map_row(lines.end);
                }
                if let Some(table) = &mut block.table {
                    table.lines.start = map_row(table.lines.start);
                    table.lines.end = map_row(table.lines.end);
                }
                block
            })
            .collect();
        let mut fallback = None;
        let local_contexts = || {
            viewport
                .ranges()
                .flat_map(|range| {
                    local_block_contexts_with_fences(after, range, 16, contexts.iter())
                })
                .collect::<Vec<_>>()
        };
        let mut rows = Vec::with_capacity(viewport.offset_before(viewport.lines.end));
        for (index, row) in viewport.ranges().flatten().enumerate() {
            let old_row = if row < edit.start_position.row {
                row
            } else if row > edit.new_end_position.row {
                row.saturating_add_signed(-row_delta)
            } else {
                edit.start_position.row
            };
            let mut block = if structural {
                context_at(&contexts, row)
            } else {
                context_at(&contexts, row).or_else(|| {
                    self.row(old_row).map(|r| {
                        let mut block = r.block.clone();
                        block.setext_underline_row = block.setext_underline_row.map(map_row);
                        block.list_item = block.list_item.map(map_row);
                        if let Some(lines) = &mut block.fence_lines {
                            lines.start = map_row(lines.start);
                            lines.end = map_row(lines.end);
                        }
                        if let Some(table) = &mut block.table {
                            table.lines.start = map_row(table.lines.start);
                            table.lines.end = map_row(table.lines.end);
                        }
                        block
                    })
                })
            }
            .unwrap_or_else(|| {
                let fallback = fallback.get_or_insert_with(&local_contexts);
                let mut block = fallback[index].clone();
                discard_conflicting_fence(&mut block, &contexts);
                block
            });
            // A reused code/table context describes the container, not the
            // boundary of this particular row. Recompute moved block edges.
            block.flow = if structural || row_delta != 0 {
                fallback.get_or_insert_with(&local_contexts)[index].flow
            } else {
                self.row(old_row).map_or(block.flow, |rich| rich.block.flow)
            };
            let text = line_window(after, row, viewport.column);
            let start = window_start(after, row, viewport.column);
            let end = start + text.len();
            let code = block.in_fence && block.closed_fence;
            let highlights = if code {
                spans
                    .iter()
                    .filter_map(|span| {
                        let lo = span.bytes.start.max(start);
                        let hi = span.bytes.end.min(end);
                        (lo < hi).then_some(Span {
                            bytes: lo.saturating_sub(start)..hi.saturating_sub(start),
                            style: span.style,
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            rows.push(RichLine {
                text,
                spans: highlights,
                code,
                block,
            });
        }
        // If a preceding edit can reinterpret the entire document (for
        // example opening a code fence), wait for the new document index.
        self.formulae.rebase(edit, !structural || local_structure);
        self.formulae
            .retain(|math| formula_fits_rows(math, &viewport, &rows));
        self.rows = rows;
        self.viewport = viewport;
        self.display_revision = after.revision;
        // revision remains the worker's original revision: rebasing must not
        // falsely report that the current document has been fully indexed.
        self.provisional |= structural;
    }

    /// A bounded preview can omit a long block's delimiters. Do not downgrade a
    /// known, unchanged code block to prose (or clear its colors) in that case.
    pub fn preserve_context_from(&mut self, previous: &Analysis) {
        if !self.provisional || self.display_revision != previous.display_revision {
            return;
        }
        let contexts: Vec<_> = previous
            .rows
            .iter()
            .filter(|r| (r.code && r.block.closed_fence) || r.block.table.is_some())
            .map(|r| r.block.clone())
            .collect();
        for (number, row) in self.viewport.ranges().flatten().zip(&mut self.rows) {
            if !previous.provisional
                && let Some(old) = previous.row(number)
            {
                row.block.flow = old.block.flow;
            }
            if previous.revision == self.revision
                && !previous.provisional
                && let Some(context) = previous.rows.first().map(|row| &row.block)
            {
                row.block.definitions = context.definitions.clone();
                row.block.footnote_definition = context
                    .definitions
                    .footnote_definition_at(number)
                    .map(str::to_owned);
            }
            let Some(block) = context_at(&contexts, number) else {
                if discard_conflicting_fence(&mut row.block, &contexts) {
                    row.code = false;
                    row.spans.clear();
                }
                continue;
            };
            if block.table.is_some() {
                row.block.table = block.table;
                row.block.unverified = false;
                continue;
            }
            let complete_preview = row.code && row.block.fence_lines == block.fence_lines;
            if !complete_preview {
                row.spans = previous
                    .row(number)
                    .filter(|_| previous.viewport.column == self.viewport.column)
                    .map(|r| r.spans.clone())
                    .unwrap_or_default();
            }
            row.code = true;
            let flow = row.block.flow;
            row.block = block;
            row.block.flow = flow;
        }
        self.formulae = previous.formulae.in_viewport(&self.viewport);
        self.formulae
            .retain(|math| formula_fits_rows(math, &self.viewport, &self.rows));
    }

    fn structural_edit(&self, before: &Snapshot, after: &Snapshot, edit: &InputEdit) -> bool {
        if let Some(table) = self
            .row(edit.start_position.row)
            .and_then(|r| r.block.table.as_ref())
            .or_else(|| {
                edit.start_position
                    .row
                    .checked_sub(1)
                    .and_then(|row| self.row(row))
                    .and_then(|r| r.block.table.as_ref())
                    .filter(|table| table.lines.end == edit.start_position.row)
            })
        {
            if edit.start_position.row <= table.delimiter_row()
                || edit.old_end_position.row != edit.start_position.row
                || edit.new_end_position.row != edit.start_position.row
            {
                return true;
            }
            let count = |snapshot: &Snapshot| {
                crate::table_line(snapshot, edit.start_position.row)
                    .and_then(|s| crate::table_cells(&s))
                    .map(|cells| cells.len())
            };
            return count(before) != count(after);
        }
        let old_rows = edit.start_position.row..edit.old_end_position.row + 1;
        let new_rows = edit.start_position.row..edit.new_end_position.row + 1;
        // Large replacements use a bounded reparse instead of scanning a paste.
        if old_rows.len() > 64 || new_rows.len() > 64 {
            return true;
        }
        let signatures = |snapshot: &Snapshot, rows: std::ops::Range<usize>| {
            rows.filter_map(|row| {
                let source = line_window(snapshot, row, 0);
                let marker = FenceMarker::parse(&source)?;
                let prefix = BlockPrefix::parse(&source);
                Some((
                    marker.character,
                    marker.end - marker.start,
                    prefix.quote_markers.len(),
                    prefix.indent,
                ))
            })
            .collect::<Vec<_>>()
        };
        let old = signatures(before, old_rows.clone());
        let new = signatures(after, new_rows.clone());
        if old != new || (!old.is_empty() && old_rows.len() != new_rows.len()) {
            return true;
        }
        let body = self
            .row(edit.start_position.row)
            .filter(|r| r.code && r.block.fence.is_none() && r.block.fence_lines.is_some());
        // Indentation and Markdown-like operators inside ordinary fenced code
        // do not change its container. Explicit quote prefixes still do.
        if body.is_some_and(|r| r.block.quote_depth == 0) {
            return false;
        }
        let prefixes = |snapshot: &Snapshot, rows: std::ops::Range<usize>| {
            rows.map(|row| {
                let source = line_window(snapshot, row, 0);
                let mut p = BlockPrefix::parse(&source);
                let list = p
                    .list
                    .as_ref()
                    .map(|marker| (marker.range.start, marker.number, marker.delimiter));
                let indent = p.indent;
                let quote_depth = p.quote_markers.len();
                let alert = p.alert.as_ref().map(|(_, kind)| *kind);
                let heading = p.heading.is_some();
                let nested = p.nested_lists(&source).len();
                // Setext changes affect the preceding paragraph as well as
                // this row, including confirming/removing its final newline.
                let underline = source[p.quote_prefix(&source).len()..].trim();
                let setext = !underline.is_empty()
                    && (underline.bytes().all(|b| b == b'=')
                        || underline.bytes().all(|b| b == b'-'));
                let starts_rule = underline.as_bytes().first().is_some_and(|&first| {
                    matches!(first, b'-' | b'*' | b'_')
                        && underline
                            .bytes()
                            .all(|b| b == first || matches!(b, b' ' | b'\t'))
                        && underline.bytes().filter(|&b| b == first).count() >= 3
                });
                let image = self.row(row).is_some_and(|r| {
                    crate::ImageEmbed::with_definitions(&source, &r.block.definitions).is_some()
                });
                let block_start = (underline.is_empty(), heading, setext, starts_rule, image);
                (quote_depth, alert, indent, list, nested, block_start)
            })
            .collect::<Vec<_>>()
        };
        let old = prefixes(before, old_rows);
        let new = prefixes(after, new_rows);
        old.iter().any(|p| *p != old[0]) || new.iter().any(|p| *p != old[0])
    }
}

fn formula_fits_rows(math: &DisplayMath, viewport: &Viewport, rows: &[RichLine]) -> bool {
    let offset = |row: usize| viewport.offset_before(row).min(rows.len());
    let range = offset(math.lines.start)..offset(math.lines.end);
    !range.is_empty()
        && !rows[range]
            .iter()
            .any(|r| r.block.in_fence || r.block.table.is_some())
}

/// A nonblank, token-free line with an unchanged prefix cannot introduce or
/// remove block syntax. Code and tables in the cache still rebase their spans
/// through the normal path. Check the entire line, not a clipped display slice.
fn simple_text_edit(before: &Snapshot, after: &Snapshot, edit: &InputEdit) -> bool {
    let row = edit.start_position.row;
    if edit.old_end_position.row != row || edit.new_end_position.row != row {
        return false;
    }
    let prefix = |snapshot: &Snapshot| {
        let line = snapshot.rope.line(row);
        if line.len_chars() > crate::ROW_CHARS {
            return None;
        }
        let source = std::borrow::Cow::from(line);
        let start = crate::plain_text_body(&source)?.start;
        (edit.start_position.column >= start).then(|| source[..start].to_owned())
    };
    prefix(before).is_some_and(|old| prefix(after) == Some(old))
}

/// A new fence or raw HTML opener can reinterpret blocks far beyond the edit.
/// Retain downstream fences only for bounded edits without that syntax.
fn local_structure_edit(before: &Snapshot, after: &Snapshot, edit: &InputEdit) -> bool {
    [
        (
            before,
            edit.start_position.row..edit.old_end_position.row + 1,
        ),
        (
            after,
            edit.start_position.row..edit.new_end_position.row + 1,
        ),
    ]
    .into_iter()
    .all(|(snapshot, rows)| {
        rows.len() <= 64
            && rows.into_iter().all(|row| {
                let line = snapshot.rope.line(row);
                line.len_chars() <= crate::ROW_CHARS && !line.to_string().contains(['`', '~', '<'])
            })
    })
}

/// Structural prose edits do not invalidate independent, unchanged fences.
/// Containers remain conservative: changing a parent list/quote can change
/// the meaning of an untouched child fence. Test in old coordinates, before
/// mapping the retained block onto the edited document.
fn unaffected_fence(
    block: &BlockContext,
    before: &Snapshot,
    edit: &InputEdit,
    local_structure: bool,
) -> bool {
    if !block.closed_fence || block.table.is_some() {
        return false;
    }
    let Some(lines) = &block.fence_lines else {
        return false;
    };
    if edit.start_position.row >= lines.end {
        return true;
    }
    if !local_structure || edit.old_end_position.row >= lines.start {
        return false;
    }
    // A column-zero opener cannot inherit an enclosing list or quote.
    let opener = line_window(before, lines.start, 0);
    block.quote_depth == 0
        && block.list_depth == 0
        && (opener.starts_with("```") || opener.starts_with("~~~"))
}

/// A truncated parse can pair a real closing fence with the next opening
/// fence, inventing a code block in the gap. Retained blocks prove that such
/// overlapping pairs are impossible, including on rows outside those blocks.
fn discard_conflicting_fence(block: &mut BlockContext, contexts: &[BlockContext]) -> bool {
    let Some(candidate) = &block.fence_lines else {
        return false;
    };
    let conflicts = contexts
        .iter()
        .filter_map(|known| known.fence_lines.as_ref())
        .any(|known| {
            candidate != known && candidate.start < known.end && known.start < candidate.end
        });
    if !conflicts {
        return false;
    }
    block.fence = None;
    block.closed_fence = false;
    block.in_fence = false;
    block.fence_lines = None;
    block.fence_indent = 0;
    true
}

fn context_at(contexts: &[BlockContext], row: usize) -> Option<BlockContext> {
    let mut block = contexts
        .iter()
        .find(|b| {
            b.fence_lines
                .as_ref()
                .is_some_and(|lines| lines.contains(&row))
                || b.table.as_ref().is_some_and(|t| t.lines.contains(&row))
        })?
        .clone();
    let Some(lines) = block.fence_lines.as_ref() else {
        return Some(block);
    };
    block.fence = if row == lines.start {
        Some(FenceRole::Open)
    } else if row + 1 == lines.end {
        Some(FenceRole::Close)
    } else {
        None
    };
    Some(block)
}

fn window_start(snapshot: &Snapshot, row: usize, column: usize) -> usize {
    let line = snapshot.rope.line(row);
    snapshot.rope.line_to_byte(row) + line.char_to_byte(column.min(line.len_chars()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Highlighter, Scope, Style, local_preview, markdown_parser, parse, render_indexed_rows,
    };
    use std::{sync::Arc, time::Duration};
    use text::{Buffer, Rope};

    fn analyze(buffer: &Buffer, viewport: Viewport) -> Analysis {
        let snapshot = buffer.snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let mut highlighter = Highlighter::new();
        let structure = highlighter
            .structure(&snapshot, &tree, Scope::Document, &mut || false)
            .unwrap();
        Analysis {
            revision: snapshot.revision,
            display_revision: snapshot.revision,
            rows: render_indexed_rows(&tree, &snapshot, &viewport, &mut highlighter, &structure),
            formulae: structure.formulae().in_viewport(&viewport),
            viewport,
            provisional: false,
            outline: Arc::new(Vec::new()),
            elapsed: Duration::ZERO,
        }
    }

    fn viewport(buffer: &Buffer) -> Viewport {
        Viewport::new(0..buffer.rope().len_lines(), 0)
    }

    #[test]
    fn folded_rows_preserve_source_coordinates_through_edits_and_unfolding() {
        let mut buffer = Buffer::new(Rope::from_str(
            "# A\n$$hidden$$\nbody\n# B\n```rust\nlet x = 42;\n```\n\n$$shown$$\n",
        ));
        // Nested folds may be toggled in any order.
        let view = Viewport::with_folds(0..10, 0, &[7..8, 2..3, 1..3]);
        let mut cache = analyze(&buffer, view.clone());
        assert_eq!(cache.rows.len(), 7);
        assert!(cache.row(1).is_none());
        assert!(cache.row(7).is_none());
        assert!(cache.formulae.at(1).is_none());
        assert!(cache.formulae.at(8).is_some());
        let before = buffer.snapshot();
        let edit = buffer.replace(0..0, "intro\n");
        let shifted = Viewport::with_folds(0..11, 0, &[8..9, 3..4, 2..4]);
        cache.rebase_edit(&before, &buffer.snapshot(), &edit, shifted.clone());
        assert_eq!(cache.rows.len(), 8);
        assert!(cache.row(2).is_none());
        let code = cache.row(6).unwrap();
        assert_eq!(code.text, "let x = 42;");
        assert_eq!(code.block.fence_lines, Some(5..8));
        assert!(!code.spans.is_empty());
        assert!(cache.formulae.at(9).is_some());
        let unfolded = Viewport::new(0..11, 0);
        assert!(unfolded.covers(&shifted));
        assert!(!shifted.covers(&unfolded));
    }

    #[test]
    fn display_math_geometry_survives_rebase_and_provisional_refresh() {
        let mut buffer = Buffer::new(Rope::from_str("Before\n\n$$\nx\n$$\n\nAfter\n"));
        let before = buffer.snapshot();
        let mut display = analyze(&buffer, viewport(&buffer));
        let edit = buffer.replace(0..0, "New line\n");
        let after = buffer.snapshot();
        let view = viewport(&buffer);
        display.rebase_edit(&before, &after, &edit, view.clone());
        assert_eq!(display.formulae.at(4).unwrap().lines, 3..6);
        let mut preview = Analysis {
            revision: after.revision,
            display_revision: after.revision,
            rows: local_preview(
                &after,
                &view,
                &mut markdown_parser(),
                &mut Highlighter::new(),
            ),
            viewport: view,
            provisional: true,
            outline: Arc::new(Vec::new()),
            formulae: Default::default(),
            elapsed: Duration::ZERO,
        };
        preview.preserve_context_from(&display);
        assert_eq!(preview.formulae.at(4).unwrap().lines, 3..6);

        let closer = buffer.rope().line_to_char(5);
        let edit = buffer.replace(closer..closer + 2, "");
        preview.rebase_edit(&after, &buffer.snapshot(), &edit, viewport(&buffer));
        assert!(preview.formulae.at(4).is_none());
    }

    fn styles(line: &RichLine) -> Vec<(std::ops::Range<usize>, Style)> {
        line.spans
            .iter()
            .map(|s| (s.bytes.clone(), s.style))
            .collect()
    }

    fn assert_utf8_spans(analysis: &Analysis) {
        for row in &analysis.rows {
            for span in &row.spans {
                assert!(span.bytes.start < span.bytes.end && span.bytes.end <= row.text.len());
                assert!(row.text.is_char_boundary(span.bytes.start));
                assert!(row.text.is_char_boundary(span.bytes.end));
            }
        }
    }

    #[test]
    fn truncated_fences_cannot_turn_gaps_between_known_blocks_into_code() {
        for marker in ["```", "~~~"] {
            let source = format!(
                "{marker}\n{}{marker}\n\n\n\n",
                "let answer = 42\n".repeat(31)
            )
            .repeat(4);
            for top in [90, 100, 106, 110] {
                let mut buffer = Buffer::new(Rope::from_str(&source));
                let view = Viewport::new(top..buffer.rope().len_lines(), 0);
                let mut cache = analyze(&buffer, view.clone());
                let before = buffer.snapshot();
                let end = buffer.rope().len_chars();
                let edit = buffer.replace(end..end, "-");
                cache.rebase_edit(&before, &buffer.snapshot(), &edit, view.clone());
                let expected = analyze(&buffer, view.clone());
                let check = |actual: &Analysis| {
                    for (number, (actual, expected)) in view
                        .lines
                        .clone()
                        .zip(actual.rows.iter().zip(&expected.rows))
                    {
                        assert_eq!(
                            actual.code, expected.code,
                            "marker={marker} top={top} row={number}"
                        );
                        assert_eq!(actual.block.closed_fence, expected.block.closed_fence);
                        if expected.code {
                            assert_eq!(actual.block.fence_lines, expected.block.fence_lines);
                        }
                    }
                };
                check(&cache);
                let mut preview = Analysis {
                    formulae: Default::default(),
                    rows: local_preview(
                        &buffer.snapshot(),
                        &view,
                        &mut markdown_parser(),
                        &mut Highlighter::new(),
                    ),
                    revision: buffer.snapshot().revision,
                    display_revision: buffer.snapshot().revision,
                    viewport: view.clone(),
                    provisional: true,
                    outline: Arc::new(Vec::new()),
                    elapsed: Duration::ZERO,
                };
                preview.preserve_context_from(&cache);
                check(&preview);
            }
        }
    }

    #[test]
    fn rebasing_recognizes_a_new_fence_after_a_clipped_block() {
        for marker in ["```", "~~~"] {
            let source = format!("{marker}\n{}{marker}\n\n", "previous body\n".repeat(120));
            let mut buffer = Buffer::new(Rope::from_str(&source));
            let opening = buffer.rope().len_lines() - 1;
            let start = opening - 10;
            let view = |buffer: &Buffer| Viewport::new(start..buffer.rope().len_lines(), 0);
            let mut cache = analyze(&buffer, view(&buffer));
            let before = buffer.snapshot();
            let end = buffer.rope().len_chars();
            let edit = buffer.replace(end..end, marker);
            let draft = buffer.snapshot();
            cache.rebase_edit(&before, &draft, &edit, view(&buffer));
            let context = cache.fence_input_context(&draft, opening);
            assert_eq!(context.fence, Some(FenceRole::Open));
            assert!(!context.closed_fence);

            let end = buffer.rope().len_chars();
            let edit = buffer.replace(end..end, &format!("\nnew body\n{marker}"));
            cache.rebase_edit(&draft, &buffer.snapshot(), &edit, view(&buffer));
            for (row, role) in [
                (opening, Some(FenceRole::Open)),
                (opening + 1, None),
                (opening + 2, Some(FenceRole::Close)),
            ] {
                let rich = cache.row(row).unwrap();
                assert!(rich.code, "row={row}");
                assert_eq!(rich.block.fence, role);
                assert_eq!(rich.block.fence_lines, Some(opening..opening + 3));
            }
            assert_eq!(cache.row(opening - 1).unwrap().block.fence, None);
            assert_eq!(
                cache.row(opening - 2).unwrap().block.fence,
                Some(FenceRole::Close)
            );
        }
    }

    #[test]
    fn structural_prose_edits_keep_long_fences_through_preview_and_history() {
        for (prefix, insertion) in [("hello\n", "-"), ("- hello", "\n- ")] {
            let mut buffer = Buffer::new(Rope::from_str(&format!(
                "{prefix}\n\n```rust\n{}```\n",
                "let value = 42;\n".repeat(200)
            )));
            let view = Viewport::new(0..12, 0);
            let mut cache = analyze(&buffer, view.clone());
            let original_lines = buffer.rope().len_lines();
            let before = buffer.snapshot();
            let edit = buffer.replace(prefix.len()..prefix.len(), insertion);
            for phase in 0..3 {
                let (before, edit) = match phase {
                    0 => (before.clone(), edit),
                    1 => {
                        let before = buffer.snapshot();
                        (before, buffer.undo_edit().unwrap())
                    }
                    _ => {
                        let before = buffer.snapshot();
                        (before, buffer.redo_edit().unwrap())
                    }
                };
                // Keep the same source rows covered through insertion/history;
                // newly exposed rows have no cached highlights to preserve.
                let view = Viewport::new(0..12 + buffer.rope().len_lines() - original_lines, 0);
                cache.rebase_edit(&before, &buffer.snapshot(), &edit, view.clone());
                let expected = analyze(&buffer, view.clone());
                let check = |actual: &Analysis| {
                    for row in view.lines.clone() {
                        let expected = expected.row(row).unwrap();
                        if expected.code {
                            let actual = actual.row(row).unwrap();
                            assert!(actual.code, "{prefix:?} phase={phase} row={row}");
                            assert_eq!(actual.block.fence_lines, expected.block.fence_lines);
                            assert_eq!(actual.block.fence, expected.block.fence);
                            assert_eq!(styles(actual), styles(expected));
                        }
                    }
                };
                check(&cache);
                let mut preview = Analysis {
                    formulae: Default::default(),
                    rows: local_preview(
                        &buffer.snapshot(),
                        &view,
                        &mut markdown_parser(),
                        &mut Highlighter::new(),
                    ),
                    revision: buffer.snapshot().revision,
                    display_revision: buffer.snapshot().revision,
                    viewport: view.clone(),
                    provisional: true,
                    outline: Arc::new(Vec::new()),
                    elapsed: Duration::ZERO,
                };
                preview.preserve_context_from(&cache);
                check(&preview);
            }
        }
    }

    #[test]
    fn structural_edits_do_not_retain_reinterpreted_or_container_fences() {
        for (source, range, replacement) in [
            ("- item\n\n```rust\nlet x = 1;\n```\n", 0..0, "```\n"),
            ("- item\n\n```rust\nlet x = 1;\n```\n", 0..6, "<pre>"),
            ("- item\n\n  ```rust\n  let x = 1;\n  ```\n", 0..6, "plain"),
            (
                "> item\n>\n> ```rust\n> let x = 1;\n> ```\n",
                0..7,
                "plain\n",
            ),
            ("```rust\nlet x = 1;\n```\n", 0..3, ""),
        ] {
            let mut buffer = Buffer::new(Rope::from_str(source));
            let mut cache = analyze(&buffer, viewport(&buffer));
            let before = buffer.snapshot();
            let edit = buffer.replace(range, replacement);
            cache.rebase_edit(&before, &buffer.snapshot(), &edit, viewport(&buffer));
            let expected = analyze(&buffer, viewport(&buffer));
            for (actual, expected) in cache.rows.iter().zip(&expected.rows) {
                assert_eq!(actual.code, expected.code, "{source:?}");
                if expected.code {
                    assert_eq!(
                        actual.block.fence_lines, expected.block.fence_lines,
                        "{source:?}"
                    );
                } else {
                    assert!(!actual.block.closed_fence, "{source:?}");
                }
            }
        }
    }

    #[test]
    fn edits_retain_code_background_and_unaffected_highlights_before_any_worker_reply() {
        let mut buffer = Buffer::new(Rope::from_str(
            "prose\n\n```rust\nfn main() { let s = \"中文\"; }\n```\n",
        ));
        let mut cache = analyze(&buffer, viewport(&buffer));
        let unchanged = styles(cache.row(3).unwrap());
        for _ in 0..12 {
            let before = buffer.snapshot();
            let edit = buffer.replace(2..2, "x");
            cache.rebase_edit(&before, &buffer.snapshot(), &edit, viewport(&buffer));
            assert!(cache.row(3).unwrap().code);
            assert_eq!(styles(cache.row(3).unwrap()), unchanged);
            assert_eq!(cache.display_revision, buffer.snapshot().revision);
            assert_eq!(cache.revision, 0); // Not falsely marked fully indexed.
        }
        let before = buffer.snapshot();
        let position = buffer.rope().line_to_char(3) + 23;
        let edit = buffer.replace(position..position, "🦀");
        cache.rebase_edit(&before, &buffer.snapshot(), &edit, viewport(&buffer));
        assert!(cache.row(3).unwrap().code);
        assert!(!cache.row(3).unwrap().spans.is_empty());
        assert_utf8_spans(&cache);
    }

    #[test]
    fn line_splits_undo_and_redo_rebase_fences_without_resetting_display() {
        let mut buffer = Buffer::new(Rope::from_str("prose\n\n```rust\nfn main() {}\n```\n"));
        let original = buffer.snapshot();
        let mut cache = analyze(&buffer, viewport(&buffer));
        let before = buffer.snapshot();
        let edit = buffer.replace(2..2, "\n");
        cache.rebase_edit(&before, &buffer.snapshot(), &edit, viewport(&buffer));
        assert_eq!(cache.row(4).unwrap().block.fence_lines, Some(3..6));
        assert_eq!(cache.row(5).unwrap().block.fence, Some(FenceRole::Close));
        let before = buffer.snapshot();
        let inverse = buffer.undo_edit().unwrap();
        assert_eq!(inverse.old_end_byte, edit.new_end_byte);
        cache.rebase_edit(&before, &buffer.snapshot(), &inverse, viewport(&buffer));
        assert_eq!(buffer.rope(), &original.rope);
        assert!(cache.row(3).unwrap().code);
        assert_eq!(cache.row(4).unwrap().block.fence, Some(FenceRole::Close));
        let before = buffer.snapshot();
        let redo = buffer.redo_edit().unwrap();
        cache.rebase_edit(&before, &buffer.snapshot(), &redo, viewport(&buffer));
        assert!(cache.row(4).unwrap().code);

        let before = buffer.snapshot();
        let position = buffer.rope().line_to_char(4) + 3;
        let edit = buffer.replace(position..position, "\n");
        cache.rebase_edit(&before, &buffer.snapshot(), &edit, viewport(&buffer));
        assert!(cache.row(4).unwrap().code && cache.row(5).unwrap().code);
        assert_eq!(cache.row(6).unwrap().block.fence, Some(FenceRole::Close));
        assert_utf8_spans(&cache);
    }

    #[test]
    fn partial_preview_cannot_downgrade_a_long_known_block_or_clear_its_colors() {
        let mut buffer = Buffer::new(Rope::from_str(&format!(
            "```rust\n{}```\n",
            "let value = 42;\n".repeat(400)
        )));
        let view = Viewport::new(100..110, 0);
        let mut cache = analyze(&buffer, view.clone());
        assert_eq!(cache.row(100).unwrap().block.fence_lines, Some(0..402));
        let before = buffer.snapshot();
        let position = buffer.rope().line_to_char(104) + 4;
        let edit = buffer.replace(position..position, "x");
        cache.rebase_edit(&before, &buffer.snapshot(), &edit, view.clone());
        let mut preview = Analysis {
            formulae: Default::default(),
            rows: local_preview(
                &buffer.snapshot(),
                &view,
                &mut markdown_parser(),
                &mut Highlighter::new(),
            ),
            revision: buffer.snapshot().revision,
            display_revision: buffer.snapshot().revision,
            viewport: view,
            provisional: true,
            outline: Arc::new(Vec::new()),
            elapsed: Duration::ZERO,
        };
        assert!(
            preview.rows.iter().all(|r| !r.code),
            "fixture omits both delimiters"
        );
        preview.preserve_context_from(&cache);
        for row in 100..110 {
            assert!(preview.row(row).unwrap().code);
            assert_eq!(
                styles(preview.row(row).unwrap()),
                styles(cache.row(row).unwrap())
            );
        }
        assert_utf8_spans(&preview);
    }

    #[test]
    fn removing_a_delimiter_does_not_preserve_invalid_code_styling() {
        let mut buffer = Buffer::new(Rope::from_str("```rust\nfn main() {}\n```\n# After\n"));
        let mut cache = analyze(&buffer, viewport(&buffer));
        let before = buffer.snapshot();
        let start = buffer.rope().line_to_char(2);
        let edit = buffer.replace(start..start + 3, "");
        cache.rebase_edit(&before, &buffer.snapshot(), &edit, viewport(&buffer));
        assert!(cache.rows.iter().all(|r| !r.code));
        let mut result = analyze(&buffer, viewport(&buffer));
        result.provisional = true;
        result.preserve_context_from(&cache);
        assert!(result.rows.iter().all(|r| !r.code));
    }

    #[test]
    fn complete_previews_refresh_highlights_and_stale_previews_are_not_merged() {
        let mut buffer = Buffer::new(Rope::from_str("```rust\nlet value = 42;\n```\n"));
        let mut cache = analyze(&buffer, viewport(&buffer));
        let before = buffer.snapshot();
        let edit = buffer.replace(3..7, "python");
        cache.rebase_edit(&before, &buffer.snapshot(), &edit, viewport(&buffer));
        assert!(cache.row(1).unwrap().code);
        let mut fresh = analyze(&buffer, viewport(&buffer));
        let expected = styles(fresh.row(1).unwrap());
        fresh.provisional = true;
        fresh.preserve_context_from(&cache);
        assert_eq!(styles(fresh.row(1).unwrap()), expected);

        fresh.display_revision = before.revision;
        fresh.rows.iter_mut().for_each(|r| {
            r.code = false;
            r.block = BlockContext::default();
        });
        fresh.preserve_context_from(&cache);
        assert!(fresh.rows.iter().all(|r| !r.code));
    }
}
