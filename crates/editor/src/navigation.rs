use super::*;
use language::ROW_CHARS;

#[derive(Clone, Copy)]
pub(super) enum CaretReveal {
    Navigate,
    // Distinguish a newly pasted table from a paste inside a cell.
    Paste { start: usize },
    // A click or a previously revealed insertion point. Reflow may move it
    // out of view, but must not keep applying keyboard navigation margins.
    KeepVisible { wrap_end: bool },
}

impl CaretReveal {
    pub(super) fn wrap_end(self) -> bool {
        matches!(self, Self::KeepVisible { wrap_end: true })
    }

    pub(super) fn vertical_delta(
        self,
        y: Pixels,
        bounds: Bounds<Pixels>,
        height: f32,
        sought: bool,
    ) -> f32 {
        let top = bounds.top();
        if matches!(self, Self::Navigate) {
            return reveal_delta(
                f32::from(y),
                f32::from(top),
                f32::from(bounds.size.height),
                height,
            );
        }
        let bottom = (bounds.bottom() - px(height)).max(top);
        // A paste or late parse can push the target beyond overscan.
        // Keep some context instead of leaving the sought row alone at the top.
        let min = if sought || (matches!(self, Self::Paste { .. }) && y < top) {
            (top + bounds.size.height / 2.).min(bottom)
        } else {
            top
        };
        f32::from(y - y.clamp(min, bottom))
    }
}

impl Editor {
    pub(super) fn caret_position(&self, row: &surface::PaintedRow, byte: usize) -> Point<Pixels> {
        let wrap_end = self.caret_reveal.is_some_and(CaretReveal::wrap_end)
            && byte == self.buffer.rope().char_to_byte(self.cursor);
        row.position_at_wrap(byte, wrap_end)
    }

    /// Seek near an offscreen target, falling back to its exact source
    /// chunk if earlier rows wrapped more than estimated.
    pub(super) fn seek_caret(&mut self, cursor: usize, context: usize) -> bool {
        let rope = self.buffer.rope();
        let row = rope.char_to_line(cursor);
        let start = rope.line_to_char(row);
        let length = self.line_end(row) - start;
        let page = if self.cell_at(cursor).is_some() {
            0
        } else {
            (cursor - start).min(length.saturating_sub(1)) / ROW_CHARS * ROW_CHARS
        };
        let mut top = if page == 0 {
            row.saturating_sub(context)
        } else {
            row
        };
        if self.top == top {
            top = row;
        }
        if self.top == top && self.column == page && self.top_offset == 0. {
            return false;
        }
        self.top = top;
        self.column = page;
        self.top_offset = 0.;
        self.pending_scroll = None;
        true
    }

    /// Reveal a workspace hit without changing the document's editing mode.
    /// Positions are zero-based UTF-8 bytes within a source line.
    pub fn reveal_search_result(
        &mut self,
        line: usize,
        columns: Range<usize>,
        record: bool,
        cx: &mut Context<Self>,
    ) {
        self.begin_navigation(cx);
        if self.loading {
            self.navigation.pending = Some(history::Pending::Search { line, columns });
            return;
        }
        self.code_language = None;
        let rope = self.buffer.rope();
        let row = line.min(rope.len_lines() - 1);
        let start = rope.line_to_byte(row);
        let end = rope.char_to_byte(self.line_end(row));
        let selection = if self.is_dirty() {
            // The disk result may no longer describe this unsaved buffer.
            let caret = self.cursor_destination(self.cursor, rope.line_to_char(row), false);
            caret..caret
        } else {
            rope.byte_to_char(start + columns.start.min(end - start))
                ..rope.byte_to_char(start + columns.end.min(end - start))
        };
        let old = self.cursor;
        self.reveal_document_selection(selection, cx);
        if record {
            self.record_navigation(old, self.recovery_scroll(), true, cx);
        }
    }

    /// Select exact source characters for a search hit or comment. The active
    /// view projects that range onto glyphs, table cells or a collapsed preview.
    pub(super) fn reveal_document_selection(
        &mut self,
        chars: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        self.clear_multi_cursor();
        self.reset_cursor_goal();
        self.anchor = chars.start;
        self.cursor = chars.end;
        self.adopt_host_selection();
        self.reconcile_preview_edit();
        self.marked = None;
        self.pending_select_all = None;
        self.pending_scroll = None;
        self.unfold_position(chars.start);
        self.reveal_cursor();
        self.request_analysis(false);
        cx.notify();
    }

    /// Embedded notes have a finite paper viewport, unlike documents where the
    /// final line can scroll to the top. Share this limit with scrollbar input.
    pub(crate) fn max_scroll_offset(&self, viewport_height: Pixels) -> f64 {
        if self.embedded.is_some() {
            (self.scroll_heights.prefix(self.buffer.rope().len_lines())
                - f64::from(f32::from(viewport_height)))
            .max(0.)
        } else {
            self.scroll_heights.max_offset()
        }
    }

    pub(crate) fn scroll_vertical(&mut self, delta: f32) {
        if !delta.is_finite() {
            return;
        }
        // Keep one content anchor until layout consumes the input. Multiple
        // wheel events before a frame must not lose unmeasured rows or distance.
        let mut target = self.pending_scroll.unwrap_or(self.scroll_position());
        target.offset += delta;
        self.pending_scroll = Some(target);
        self.resolve_scroll(target);
    }

    pub(super) fn scroll_offset_at(&self, target: ScrollPosition) -> f64 {
        self.scroll_heights.prefix(target.row)
            + self
                .scroll_heights
                .chunk_prefix(target.row, target.column / ROW_CHARS)
            + f64::from(target.offset)
    }

    pub(crate) fn resolve_scroll(&mut self, target: ScrollPosition) {
        self.set_scroll_offset(self.scroll_offset_at(target));
    }

    pub(super) fn leading_space(&self, height: Pixels) -> f64 {
        if self.writing_enabled(WritingMode::Typewriter) {
            f64::from(f32::from(height)) / 2.
        } else {
            0.
        }
    }

    pub(super) fn set_scroll_offset(&mut self, offset: f64) {
        let offset = self.bounds.map_or(offset.max(0.), |bounds| {
            let height = bounds.size.height;
            offset.clamp(-self.leading_space(height), self.max_scroll_offset(height))
        });
        // The height index only contains document rows. Represent the space
        // above the document as a negative offset on the first chunk.
        if offset < 0. {
            self.top = 0;
            self.column = 0;
            self.top_offset = offset as f32;
            return;
        }
        let (row, within) = self.scroll_heights.locate(offset);
        let (chunk, within) = self.scroll_heights.locate_chunk(row, within);
        self.top = row;
        self.column = chunk * ROW_CHARS;
        self.top_offset = within as f32;
    }

    pub(super) fn move_page(
        &mut self,
        down: bool,
        select: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = self.bounds else {
            return;
        };
        // The language label is a single-line field, not the document viewport.
        if self.code_language.is_some() {
            return;
        }
        // Navigation can arrive between an edit/scroll and the next paint.
        self.painted = self.layout_surface(bounds, window, cx);
        let byte = self.buffer.rope().char_to_byte(self.cursor);
        let item = self.painted.iter().rev().find(|item| item.contains(byte));
        let line_height = item.map_or(self.line_height(), |item| item.layout.line_height());
        let mut target = item.map_or_else(
            || bounds.origin + point(self.content_inset(bounds.size.width), px(0.)),
            |item| self.caret_position(item, byte),
        );
        target.y = target.y.clamp(
            bounds.top(),
            (bounds.bottom() - px(line_height)).max(bounds.top()),
        );
        let origin = self.recovery_scroll();
        let distance = (f32::from(bounds.size.height) - line_height).max(line_height);
        self.scroll_vertical(if down { distance } else { -distance });
        let scroll = self.pending_scroll.unwrap();
        self.painted = self.layout_surface(bounds, window, cx);

        // At BOF/EOF the viewport cannot consume the entire page distance.
        // Apply that remainder to the hit point so the caret reaches the edge
        // instead of staying at the same screen position forever.
        target.y += px(
            (self.scroll_offset_at(scroll) - self.scroll_offset_at(self.scroll_position())) as f32
        );
        let position = self
            .painted
            .iter()
            .filter(|item| item.language.is_none())
            .min_by(|a, b| {
                let distance = |item: &surface::PaintedRow| {
                    let dy = (item.bounds.top() - target.y)
                        .max(target.y - item.bounds.bottom())
                        .max(px(0.));
                    let dx = (item.bounds.left() - target.x)
                        .max(target.x - item.bounds.right())
                        .max(px(0.));
                    (f32::from(dy), f32::from(dx))
                };
                let (ay, ax) = distance(a);
                let (by, bx) = distance(b);
                ay.total_cmp(&by)
                    // Bounds are half-open: a shared edge belongs to the next row.
                    .then_with(|| {
                        (target.y >= a.bounds.bottom()).cmp(&(target.y >= b.bounds.bottom()))
                    })
                    .then_with(|| ax.total_cmp(&bx))
            })
            .map(|item| {
                let byte = if target.y < item.bounds.top() {
                    item.source_byte
                } else if target.y >= item.bounds.bottom() {
                    item.source_end
                } else if item.is_preview() {
                    item.source_byte
                } else {
                    item.index_at(target)
                };
                self.buffer.rope().byte_to_char(byte)
            });
        if let Some(position) = position {
            self.reset_cursor_goal();
            let old = self.cursor;
            self.place_cursor(
                position,
                select || self.vim.is_visual(),
                Some(CaretReveal::Navigate),
                cx,
            );
            self.record_navigation(old, origin, false, cx);
            if select && self.vim.mode() == Some(vim::Mode::Normal) {
                self.adopt_host_selection();
            }
            // Keep the page position without applying arrow-key margins or
            // scrolling a tall preview back to its first source row.
            self.caret_reveal = Some(CaretReveal::KeepVisible { wrap_end: false });
        }
    }

    pub(crate) fn vertical_position(&self, down: bool) -> usize {
        self.vertical_position_from(self.cursor, down, &mut None, &mut None)
            .unwrap_or(self.cursor)
    }

    /// The same screen coordinate can be an insertion stop or a Vim block
    /// stop. Use the visual line's hit test, including for wrapped table cells.
    pub(super) fn vertical_hit(&self, row: &surface::PaintedRow, target: Point<Pixels>) -> usize {
        self.buffer
            .rope()
            .byte_to_char(row.cursor_index_at(target, !self.vim.accepts_text()))
    }

    pub(super) fn vertical_source_target(&self, at: usize, plain: bool) -> usize {
        if self.vim.accepts_text() {
            at
        } else if plain {
            ::vim::normal_position(self.buffer.rope(), at)
        } else if self.block_preview_range(at).is_some() {
            at
        } else {
            self.vim_normal_at(at)
        }
    }

    pub(super) fn vertical_position_from(
        &self,
        head: usize,
        down: bool,
        goal: &mut Option<usize>,
        goal_x: &mut Option<Pixels>,
    ) -> Option<usize> {
        if let Some(position) = self.table_vertical_from(head, down, goal_x) {
            return (position != head).then_some(position);
        }
        if let Some(range) = self.block_preview_range(head) {
            return Some(self.step_past_preview(head, range, down));
        }
        self.text_vertical_from(head, down, goal, goal_x, |_| false)
    }

    /// Text-only origin. Keep wrapped-line navigation for painted rows, but
    /// let callers skip projecting destination rows already known to be plain.
    pub(super) fn text_vertical_from(
        &self,
        head: usize,
        down: bool,
        goal: &mut Option<usize>,
        goal_x: &mut Option<Pixels>,
        mut plain_row: impl FnMut(usize) -> bool,
    ) -> Option<usize> {
        let rope = self.buffer.rope();
        if let Some(position) = self.painted_vertical_from(head, down, goal_x) {
            return Some(position);
        }
        let snapshot = self.buffer.snapshot();
        let row = rope.char_to_line(head);
        let mut next = row;
        loop {
            next = if down {
                if next + 1 >= rope.len_lines() {
                    return None;
                }
                next + 1
            } else {
                next.checked_sub(1)?
            };
            if let Some(hidden) = self.hidden_section(next) {
                if down {
                    if hidden.end >= rope.len_lines() {
                        return None;
                    }
                    next = hidden.end;
                } else {
                    next = hidden.start - 1;
                }
            }
            if self.hidden_block_separator(&snapshot, next) {
                continue;
            }
            if self.source_mode
                || plain_row(next)
                || !crate::code_block::hidden_fence(&self.project_row(next, 0).1.rich.block)
            {
                break;
            }
        }
        let column = *goal.get_or_insert(head - rope.line_to_char(row));
        let at = (rope.line_to_char(next) + column).min(self.line_end(next));
        Some(self.vertical_source_target(at, plain_row(next)))
    }

    pub(super) fn painted_vertical_from(
        &self,
        position: usize,
        down: bool,
        goal_x: &mut Option<Pixels>,
    ) -> Option<usize> {
        let rope = self.buffer.rope();
        let byte = rope.char_to_byte(position);
        if let Some(item) = self.painted.iter().rev().find(|item| item.contains(byte)) {
            let line_height = px(item.layout.line_height());
            // Hit the middle of the adjacent wrapped line. At a line's top
            // edge, fractional heights can round the hit back to this line.
            let mut target = self.caret_position(item, byte)
                + point(px(0.), line_height * if down { 1.5 } else { -0.5 });
            target.x = *goal_x.get_or_insert(target.x);
            if down && target.y >= item.origin.y + item.layout.height() {
                // A raster preview below its last source line is not text.
                if item.image.is_some()
                    || item
                        .formula
                        .as_ref()
                        .is_some_and(|formula| !formula.collapsed())
                {
                    return Some(if item.row + 1 < rope.len_lines() {
                        rope.line_to_char(item.row + 1)
                    } else {
                        self.line_end(item.row)
                    });
                }
                // Skip bottom padding without assuming the next row has the
                // same text height.
                target.y = item.bounds.bottom();
            } else if !down && target.y < item.origin.y {
                // Skip the row's margin and padding to reach the previous row.
                target.y = item.flow_top() - px(1.);
            }
            if let Some(next) = self.painted.iter().find(|p| {
                p.language.is_none()
                    && target.y >= p.flow_top()
                    && target.y < p.bounds.bottom()
                    && (p.table.is_none()
                        || (target.x >= p.bounds.left() && target.x < p.bounds.right()))
            }) {
                if next.is_preview() {
                    return Some(rope.byte_to_char(next.source_byte));
                }
                return Some(self.vertical_hit(next, target));
            }
            if down
                && item.source_end < rope.char_to_byte(self.line_end(item.row))
                && item.table.is_none()
            {
                return Some(rope.byte_to_char(item.source_end));
            }
            if !down && item.column > 0 {
                return Some(rope.byte_to_char(item.source_byte).saturating_sub(1));
            }
        }
        None
    }
}

pub(crate) fn map_view_anchor(
    before: &Rope,
    after: &Rope,
    edit: &text::InputEdit,
    row: usize,
    column: usize,
) -> (usize, usize) {
    let row = row.min(before.len_lines() - 1);
    let position = before.line_to_char(row) + column.min(before.line(row).len_chars());
    let byte = before.char_to_byte(position);
    let mapped = if byte <= edit.start_byte {
        byte
    } else if byte >= edit.old_end_byte {
        edit.new_end_byte + byte - edit.old_end_byte
    } else {
        edit.start_byte
    };
    let mapped = mapped.min(after.len_bytes());
    let row = after.byte_to_line(mapped);
    (row, after.byte_to_char(mapped) - after.line_to_char(row))
}

pub(crate) fn reveal_delta(
    caret_y: f32,
    viewport_y: f32,
    viewport_height: f32,
    line_height: f32,
) -> f32 {
    let margin = scroll_margin(viewport_height, line_height);
    if caret_y < viewport_y + margin {
        caret_y - viewport_y - margin
    } else {
        (caret_y + line_height + margin - viewport_y - viewport_height).max(0.)
    }
}

pub(crate) fn scroll_margin(viewport_height: f32, line_height: f32) -> f32 {
    ((viewport_height - line_height).max(0.) / 2.).min(3. * line_height)
}

#[cfg(test)]
mod tests {
    use super::{map_view_anchor, reveal_delta};
    use text::{Buffer, Rope};

    #[gpui::test]
    fn cold_upward_scroll_consumes_coalesced_input_without_blank_frames(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::Editor;
        use gpui::{Bounds, point, px, size};
        use language::{Analysis, RichLine, Viewport};
        use std::{sync::Arc, time::Duration};

        cx.update(theme::init);
        let source = format!("```\n{}```\n\n", "fdsafdsafsd\n".repeat(100)).repeat(4);
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                let snapshot = e.buffer.snapshot();
                let lines = 0..snapshot.rope.len_lines();
                e.analysis = Some(Analysis {
                    revision: snapshot.revision,
                    display_revision: snapshot.revision,
                    viewport: Viewport::new(lines.clone(), 0),
                    provisional: false,
                    outline: Arc::new(Vec::new()),
                    formulae: Default::default(),
                    rows: language::local_block_contexts(&snapshot, lines, 256)
                        .into_iter()
                        .map(|block| RichLine {
                            code: block.in_fence && block.closed_fence,
                            block,
                            ..Default::default()
                        })
                        .collect(),
                    elapsed: Duration::ZERO,
                });
                e.caret_reveal = None;
                e.visible_rows = 64;
                let bounds = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
                for events in [1, 3] {
                    e.scroll_heights.reset(snapshot.rope.len_lines());
                    e.top = 380;
                    e.column = 0;
                    e.top_offset = 0.;
                    e.pending_scroll = None;
                    let mut painted = e.layout_surface(bounds, window, cx);
                    for _ in 0..60 {
                        let reference = painted
                            .iter()
                            .find(|p| p.bounds.bottom() > bounds.top())
                            .unwrap();
                        let row = reference.row;
                        let y = reference.bounds.top();
                        for _ in 0..events {
                            e.scroll_vertical(-102. / events as f32);
                        }
                        painted = e.layout_surface(bounds, window, cx);
                        assert!(e.top_offset >= 0. && e.top_offset.is_finite());
                        assert!(e.pending_scroll.is_none());
                        assert!(!painted.is_empty());
                        assert!(painted[0].bounds.top() <= bounds.top());
                        let reference = painted.iter().find(|p| p.row == row).unwrap();
                        assert!(
                            (f32::from(reference.bounds.top() - y) - 102.).abs() < 0.05,
                            "lost scroll distance at row={row}: {:?}",
                            reference.bounds.top() - y,
                        );
                    }
                    // A large jump must not walk or measure every skipped row.
                    e.scroll_vertical(1_000_000.);
                    let painted = e.layout_surface(bounds, window, cx);
                    assert!(!painted.is_empty());
                    e.scroll_vertical(-1_000_000.);
                    let painted = e.layout_surface(bounds, window, cx);
                    assert!(!painted.is_empty());
                    assert!(e.top <= 1); // Opening fence is hidden.
                    assert_eq!(e.top_offset, 0.);
                }
            });
        });
    }

    #[gpui::test]
    fn scrolling_near_code_end_keeps_prefetched_styles(cx: &mut gpui::TestAppContext) {
        use crate::Editor;
        use gpui::AppContext;
        use language::{Analysis, RichLine, Span, Style};
        use std::{sync::Arc, time::Duration};

        cx.update(theme::init);
        let source = format!(
            "{}```cpp\n{}```\n{}",
            "intro\n".repeat(80),
            "int value = 0;\n".repeat(64),
            "following\n".repeat(100),
        );
        let editor = cx.new(|cx| Editor::with_contents(None, &source, cx));
        editor.update(cx, |editor, _| {
            editor.visible_rows = 20;
            editor.top = 135;
            let snapshot = editor.buffer.snapshot();
            let requested = editor.analysis_viewport();
            assert_eq!(requested.lines, 100..180);
            let result = || Analysis {
                revision: snapshot.revision,
                display_revision: snapshot.revision,
                viewport: requested.clone(),
                provisional: false,
                outline: Arc::new(Vec::new()),
                formulae: Default::default(),
                rows: language::local_block_contexts(&snapshot, requested.lines.clone(), 256)
                    .into_iter()
                    .map(|block| RichLine {
                        code: block.in_fence && block.closed_fence,
                        spans: vec![Span {
                            bytes: 0..3,
                            style: Style::Keyword,
                        }],
                        block,
                        ..RichLine::default()
                    })
                    .collect(),
                elapsed: Duration::ZERO,
            };

            // The response remains useful even if scrolling moved while the
            // worker was busy. Exact viewport equality used to discard it.
            editor.top = 136;
            assert!(editor.accept_display_analysis(result()));
            assert_eq!(editor.analysis_viewport(), requested);
            for top in [140, 141, 142, 138, 130, 129] {
                editor.top = top;
                let projection = editor.project_display_row(top, 0).1;
                assert!(projection.rich.code, "top={top}");
                assert!(
                    projection
                        .rich
                        .spans
                        .iter()
                        .any(|s| s.style == Style::Keyword),
                    "top={top}",
                );
                // A newly requested local preview must not replace the
                // authoritative colors already covering the screen.
                let mut preview = result();
                preview.provisional = true;
                preview.viewport = editor.analysis_viewport();
                assert!(!editor.accept_display_analysis(preview));
            }
            assert!(editor.project_display_row(145, 0).1.rich.block.closed_fence);
            assert!(!editor.project_display_row(146, 0).1.rich.code);

            let mut stale = result();
            stale.revision += 1;
            assert!(!editor.accept_display_analysis(stale));
            editor.column = language::ROW_CHARS;
            assert!(!editor.accept_display_analysis(result()));
            editor.column = 0;
            editor.top = 181;
            assert!(!editor.accept_display_analysis(result()));
        });
    }

    #[test]
    fn enter_in_visible_content_does_not_move_the_view_anchor() {
        let mut buffer = Buffer::new(Rope::from_str("one\ntwo\nthree\nfour\n"));
        let before = buffer.snapshot();
        let edit = buffer.replace(13..13, "\n");
        assert_eq!(
            map_view_anchor(&before.rope, buffer.rope(), &edit, 0, 0),
            (0, 0)
        );
        assert_eq!(reveal_delta(170., 34., 800., 34.), 0.);
        assert_eq!(reveal_delta(820., 34., 800., 34.), 122.);
    }
    #[test]
    fn edits_before_a_scrolled_view_map_its_anchor_without_changing_pixel_offset() {
        let mut buffer = Buffer::new(Rope::from_str("中文\none\ntwo\n"));
        let before = buffer.snapshot();
        let edit = buffer.replace(0..0, "intro\n");
        assert_eq!(
            map_view_anchor(&before.rope, buffer.rope(), &edit, 2, 0),
            (3, 0)
        );
    }
}
