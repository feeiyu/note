//! Multi-click selection uses the same projected glyphs as painting and hit
//! testing. Word scans are bounded by the displayed text window, not file size.
mod column;

use super::*;
use language::Projection;
use text::selection_endpoints;

pub(super) enum SelectionDrag {
    Text {
        clicks: usize,
        seed: Range<usize>,
        // Only syntax already visible at mouse-down may affect table layout.
        table_reveal: Option<usize>,
    },
    Column(column::ColumnDrag),
}

pub(super) struct PendingSelectAll {
    target: (u64, usize, usize),
    clipboard: Vec<DeferredClipboard>,
}

enum DeferredClipboard {
    Paste(ClipboardItem, Option<String>),
    PastePlainText(String),
    // A copy/cut changes the clipboard. Commands following it must observe
    // that write in order, rather than capturing the previous clipboard.
    Command(Command),
}

impl PendingSelectAll {
    fn new(revision: u64, anchor: usize, cursor: usize) -> Self {
        Self {
            target: (revision, anchor, cursor),
            clipboard: Vec::new(),
        }
    }

    fn push(&mut self, command: Command, cx: &App) {
        let action = match (self.clipboard.last(), command) {
            (Some(DeferredClipboard::Command(_)), _) | (_, Command::Copy | Command::Cut) => {
                DeferredClipboard::Command(command)
            }
            (_, Command::Paste) => {
                let Some((item, html)) = image_paste::read_clipboard(cx) else {
                    return;
                };
                DeferredClipboard::Paste(item, html)
            }
            (_, Command::PastePlainText) => {
                let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
                    return;
                };
                DeferredClipboard::PastePlainText(text)
            }
            _ => unreachable!("only clipboard commands can be deferred"),
        };
        self.clipboard.push(action);
    }
}

/// The selection boundary and the resting caret differ at a Vim line end.
pub(super) struct MouseHit {
    pub insertion: usize,
    pub caret: usize,
    wrap_end: bool,
}

fn projected_word(projection: &Projection, byte: usize) -> Range<usize> {
    let word = text::word_range(&projection.rich.text, byte);
    projection
        .source_range_for_display(word)
        .unwrap_or_else(|| {
            let caret = projection.display_to_source(byte);
            caret..caret
        })
}

fn logical_line(rope: &Rope, row: usize) -> Range<usize> {
    rope.line_to_char(row)..rope.line_to_char(row + 1)
}

/// Snap a half-open selection out to whole rendered objects. If both ends
/// touch the same object, its first lookup already gives the complete range.
pub(super) fn expand_atomic_range(
    mut range: Range<usize>,
    object_at: impl Fn(usize) -> Option<Range<usize>>,
) -> Range<usize> {
    if range.is_empty() {
        return range;
    }
    if let Some(object) = object_at(range.start) {
        if range.end <= object.end {
            return object;
        }
        range.start = object.start;
    }
    if range.len() > 1
        && let Some(object) = object_at(range.end - 1)
    {
        range.end = object.end;
    }
    range
}

impl Editor {
    /// Host selections are half-open; Vim Visual endpoints are inclusive.
    /// Keep text-entry modes unchanged so selecting there still replaces text.
    pub(super) fn adopt_host_selection(&mut self) {
        if !self.vim.accepts_text() {
            if self.anchor == self.cursor {
                self.vim.set_mode(Some(vim::Mode::Normal));
            } else {
                if self.cursor > self.anchor {
                    self.cursor = text::grapheme_boundary(self.buffer.rope(), self.cursor, false);
                } else {
                    self.anchor = text::grapheme_boundary(self.buffer.rope(), self.anchor, false);
                }
                self.vim.set_mode(Some(vim::Mode::Visual));
            }
        }
    }

    pub(super) fn restore_host_endpoints(&mut self) {
        if self.vim.is_visual() {
            let range = self.selection();
            (self.anchor, self.cursor) = if self.anchor <= self.cursor {
                (range.start, range.end)
            } else {
                (range.end, range.start)
            };
            self.vim.set_mode(Some(vim::Mode::Normal));
        }
    }

    pub(super) fn move_host_cursor(
        &mut self,
        position: usize,
        select: bool,
        cx: &mut Context<Self>,
    ) {
        self.restore_host_endpoints();
        if position == 0 {
            for view in self.table_views.values_mut() {
                view.offset = px(0.);
            }
        }
        self.move_cursor(position, select, cx);
        self.adopt_host_selection();
    }

    pub(super) fn mouse_hit(&self, point: Point<Pixels>) -> Option<MouseHit> {
        let row = self.hit_row(point)?;
        let rope = self.buffer.rope();
        let byte = row.index_at(point);
        let insertion = rope.byte_to_char(byte);
        let wrap_end =
            self.vim.accepts_text() && point.y >= row.origin.y && point.y < row.position(byte).y;
        let caret = if self.vim.accepts_text() {
            insertion
        } else {
            rope.byte_to_char(row.cursor_index_at(point, true))
        };
        Some(MouseHit {
            insertion,
            caret,
            wrap_end,
        })
    }

    fn place_mouse_selection(
        &mut self,
        hit: MouseHit,
        anchor: usize,
        reveal: Option<CaretReveal>,
        cx: &mut Context<Self>,
    ) {
        if anchor == hit.insertion {
            let old = self.cursor;
            self.place_cursor(hit.caret, false, reveal, cx);
            self.record_navigation(old, self.recovery_scroll(), false, cx);
        } else {
            self.anchor = anchor;
            self.place_cursor(hit.insertion, true, None, cx);
        }
        self.adopt_host_selection();
    }

    pub(super) fn begin_mouse_selection(
        &mut self,
        hit: MouseHit,
        shift: bool,
        table_reveal: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.restore_host_endpoints();
        let anchor = if shift { self.anchor } else { hit.insertion };
        let reveal = CaretReveal::KeepVisible {
            wrap_end: hit.wrap_end,
        };
        self.place_mouse_selection(hit, anchor, Some(reveal), cx);
        self.selection_drag = Some(SelectionDrag::Text {
            clicks: 1,
            seed: anchor..anchor,
            table_reveal,
        });
    }

    pub(super) fn select_all(&mut self) {
        let snapshot = self.buffer.snapshot();
        let selection = self.selection();
        // A second press must reach the document even while indexing.
        let range = if let Some(worker) = &self.worker
            && self.pending_select_all.as_ref().is_none_or(|pending| {
                pending.target != (snapshot.revision, self.anchor, self.cursor)
            }) {
            worker.expand_selection(&snapshot, selection)
        } else {
            Some(0..snapshot.rope.len_chars())
        };
        let Some(range) = range else {
            // Wait for authoritative syntax, never parse a large file on the UI
            // thread or select using stale heading coordinates after an edit.
            self.pending_select_all = Some(PendingSelectAll::new(
                snapshot.revision,
                self.anchor,
                self.cursor,
            ));
            self.request_analysis(false);
            return;
        };
        self.apply_select_all(range);
    }

    fn apply_select_all(&mut self, range: Range<usize>) {
        self.pending_select_all = None;
        self.anchor = range.start;
        self.cursor = range.end;
        self.adopt_host_selection();
        self.marked = None;
        self.selection_drag = None;
        // Selecting is not navigation: keep the reading position even when
        // the selected block or document extends far beyond the viewport.
        self.caret_reveal = None;
        self.request_analysis(false);
    }

    pub(super) fn defer_clipboard(&mut self, command: Command, cx: &mut Context<Self>) -> bool {
        // Use an index that arrived since the last frame immediately.
        self.poll_select_all(cx);
        let Some(pending) = &mut self.pending_select_all else {
            return false;
        };
        pending.push(command, cx);
        true
    }

    pub(super) fn poll_select_all(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = &self.pending_select_all else {
            return;
        };
        let snapshot = self.buffer.snapshot();
        if pending.target != (snapshot.revision, self.anchor, self.cursor) {
            self.pending_select_all = None;
            return;
        }
        let Some(range) = self
            .worker
            .as_ref()
            .and_then(|worker| worker.expand_selection(&snapshot, self.selection()))
        else {
            return;
        };
        let pending = self.pending_select_all.take().unwrap();
        self.apply_select_all(range);
        for action in pending.clipboard {
            match action {
                DeferredClipboard::Command(command) => self.execute(command, cx),
                DeferredClipboard::Paste(item, html) => self.paste_with_html(item, html, cx),
                DeferredClipboard::PastePlainText(text) => self.paste_text(&text, cx),
            }
        }
        cx.notify();
    }

    fn multi_range(&self, point: Point<Pixels>, clicks: usize) -> Option<Range<usize>> {
        let item = self.hit_row(point)?;
        if item.language.is_some() && clicks >= 3 {
            return self.code_language_range();
        }
        let rope = self.buffer.rope();
        if clicks >= 3 {
            if let Some((table, column)) = &item.table {
                let cells = table.cells(&self.buffer.snapshot(), item.row)?;
                let cell = cells.get(*column)?;
                return Some(
                    rope.byte_to_char(cell.bytes.start)..rope.byte_to_char(cell.bytes.end),
                );
            }
            // A logical line, including LF/CRLF. Soft wrapping does not split
            // the selection; a trailing empty line yields an empty range.
            return Some(logical_line(rope, item.row));
        }
        let local = point - item.origin;
        let byte = item.layout.glyph_byte_at(local);
        let range = projected_word(&item.projection, byte);
        Some(
            rope.byte_to_char(item.source_byte + range.start)
                ..rope.byte_to_char(item.source_byte + range.end),
        )
    }

    pub(super) fn multi_click(
        &mut self,
        point: Point<Pixels>,
        clicks: usize,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(range) = self.multi_range(point, clicks) else {
            return false;
        };
        self.clear_multi_cursor();
        self.restore_host_endpoints();
        let seed = if shift {
            let anchor = self.anchor;
            anchor.min(range.start)..anchor.max(range.end)
        } else {
            range
        };
        self.anchor = seed.start;
        self.cursor = seed.end;
        self.adopt_host_selection();
        self.marked = None;
        self.selection_drag = Some(SelectionDrag::Text {
            clicks,
            seed,
            table_reveal: None,
        });
        self.caret_reveal = None;
        self.request_analysis(false);
        cx.notify();
        true
    }

    pub(super) fn finish_mouse_selection(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = &self.selection_drag else {
            return;
        };
        if matches!(drag, SelectionDrag::Column(_)) {
            self.update_column_selection(position, true, cx);
            cx.notify();
        } else if self.table_interaction.cells.is_some() {
            // Only the rectangle, not a text range across pipes, stays selected.
            self.anchor = self.cursor;
            self.adopt_host_selection();
            if self.vim_enabled()
                && let Some(cells) = self.table_interaction.cells.take()
            {
                self.install_cell_block(cells, self.cursor);
            }
            cx.notify();
        } else if matches!(drag, SelectionDrag::Text { clicks: 1, .. }) {
            // An ordinary click can now reveal the syntax under the caret.
            cx.notify();
        }
        self.selection_drag = None;
        if self.writing_enabled(WritingMode::Typewriter) {
            // Defer centering until the pointer stops anchoring a selection.
            self.caret_reveal
                .get_or_insert(CaretReveal::KeepVisible { wrap_end: false });
            cx.notify();
        }
    }

    pub(super) fn drag_mouse_selection(
        &mut self,
        mut point: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = self.bounds else {
            return;
        };
        // Scroll by the pointer's distance beyond the viewport, not by the
        // selection head (which can map beyond the pointer on projected text).
        let overshoot = if point.y < bounds.top() {
            point.y - bounds.top()
        } else {
            (point.y - bounds.bottom()).max(px(0.))
        };
        let scrolling = overshoot != px(0.) && self.code_language.is_none();
        if scrolling {
            let distance = f32::from(overshoot);
            let lines = (distance.abs().powf(1.2) / 100.).min(3.);
            self.scroll_vertical(distance.signum() * lines * self.line_height());
        }
        if scrolling || self.painted.is_empty() {
            self.painted = self.layout_surface(bounds, window, cx);
        }
        // The layout includes overscan; an outside pointer should select up to
        // the visible edge, not to the end of the last overscan row.
        if point.y < bounds.top() {
            point.y = bounds.top();
        } else if point.y >= bounds.bottom() {
            point.y = (bounds.bottom() - px(1.)).max(bounds.top());
        }
        let (clicks, seed) = match self.selection_drag.as_ref() {
            Some(SelectionDrag::Text { clicks, seed, .. }) => (*clicks, seed.clone()),
            Some(SelectionDrag::Column(_)) => {
                self.update_column_selection(point, false, cx);
                return;
            }
            None => return,
        };
        if clicks == 1 {
            self.table_interaction.cells = None;
            if let Some(hit) = self.mouse_hit(point) {
                self.restore_host_endpoints();
                if let Some(item) = self.hit_row(point)
                    && let Some((table, column)) = &item.table
                    && let Some(cells) =
                        self.table_selection_from(seed.start, table, item.row, *column)
                    && cells.rect != self.table_spans(table).get(item.row, *column).rect
                {
                    self.table_interaction.cells = Some(cells);
                    // A rectangle ends in the hit cell, not one grapheme
                    // before an exclusive text boundary. In Vim that extra
                    // step can land in the padding or even on a pipe.
                    self.anchor = seed.start;
                    self.place_cursor(hit.caret, true, None, cx);
                } else {
                    self.place_mouse_selection(hit, seed.start, None, cx);
                }
                return;
            }
        } else if let Some(target) = self.multi_range(point, clicks) {
            (self.anchor, self.cursor) = selection_endpoints(&seed, &target);
            self.adopt_host_selection();
            self.marked = None;
            self.request_analysis(false);
            cx.notify();
            return;
        }
        if scrolling {
            self.request_analysis(false);
            cx.notify();
        }
    }
}

#[cfg(test)]
pub(super) fn wait_for_selection_index(editor: &Editor) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while editor
        .worker
        .as_ref()
        .unwrap()
        .expand_selection(&editor.buffer.snapshot(), editor.selection())
        .is_none()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "selection index timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests {
    use super::{logical_line, projected_word, selection_endpoints};
    use language::Projection;
    use text::Rope;

    #[test]
    fn atomic_selection_expands_only_the_glyphs_it_overlaps() {
        for (selection, expected) in [
            (3..3, 3..3),
            (3..4, 2..5),
            (3..8, 2..8),
            (5..9, 5..11),
            (4..9, 2..11),
            (5..8, 5..8),
        ] {
            assert_eq!(
                super::expand_atomic_range(selection, |at| {
                    [2..5, 8..11].into_iter().find(|r| r.contains(&at))
                }),
                expected
            );
        }
    }

    #[gpui::test]
    fn vim_normal_click_at_line_end_matches_l_without_clipping_selections(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::vim::Mode;
        use gpui::{MouseButton, point, px, size};
        cx.update(theme::init);
        let source = "a界e\u{301}\r\n**bc**\r\n";
        for source_mode in [false, true] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = super::Editor::with_contents(None, source, cx);
                editor.source_mode = source_mode;
                editor.vim.set_mode(Some(Mode::Normal));
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(1000.), px(600.)));
            let points = editor.read_with(visual, |e, _| {
                [0, 1, 2].map(|line| {
                    let row = e.painted.iter().find(|r| r.row == line).unwrap();
                    (
                        row.origin + point(px(0.), px(8.)),
                        row.position(row.source_end) + point(px(32.), px(8.)),
                    )
                })
            });
            for ((start, past_end), expected) in points.into_iter().zip([
                2,
                if source_mode { 11 } else { 9 },
                source.chars().count(),
            ]) {
                visual.simulate_click(start, Default::default());
                visual.simulate_keystrokes("9 l");
                assert_eq!(editor.read_with(visual, |e, _| e.cursor), expected);
                visual.simulate_click(start, Default::default());
                visual.simulate_click(past_end, Default::default());
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.vim.mode(), Some(Mode::Normal));
                    assert_eq!((e.cursor, e.anchor), (expected, expected));
                });
            }

            let (start, past_end) = points[0];
            visual.simulate_mouse_down(past_end, MouseButton::Left, Default::default());
            visual.simulate_mouse_move(start, Some(MouseButton::Left), Default::default());
            visual.simulate_mouse_up(start, MouseButton::Left, Default::default());
            editor.read_with(visual, |e, _| {
                assert_eq!(e.vim.mode(), Some(Mode::Visual));
                assert_eq!(e.buffer.rope().slice(e.selection()), "a界e\u{301}");
            });
            visual.simulate_keystrokes("escape i");
            visual.simulate_click(past_end, Default::default());
            assert_eq!(editor.read_with(visual, |e, _| e.cursor), 4);
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vim_normal_click_past_a_soft_wrap_stays_on_the_clicked_screen_line(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::vim::Mode;
        use gpui::{point, px, size};
        cx.update(theme::init);
        let source = "word ".repeat(48);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = super::Editor::with_contents(None, &source, cx);
            editor.vim.set_mode(Some(Mode::Normal));
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(640.), px(600.)));
        let (past_end, wrap) = editor.read_with(visual, |e, _| {
            let row = &e.painted[0];
            let wrap = (1..source.len())
                .find(|&i| row.position(i).y > row.origin.y)
                .unwrap();
            (
                point(row.bounds.right() - px(1.), row.origin.y + px(8.)),
                wrap,
            )
        });
        visual.simulate_click(past_end, Default::default());
        assert_eq!(editor.read_with(visual, |e, _| e.cursor), wrap - 1);
        visual.simulate_keystrokes("l");
        assert_eq!(editor.read_with(visual, |e, _| e.cursor), wrap);
    }

    #[gpui::test]
    fn vim_cell_and_format_selections_keep_exclusive_boundaries(cx: &mut gpui::TestAppContext) {
        use super::vim::Mode;
        cx.update(theme::init);
        for (source, keys, selected, remaining) in [
            (
                "| alpha | beta |\n| --- | --- |\n| c | d |\n",
                "ctrl-e",
                "alpha",
                "|  | beta |\n| --- | --- |\n| c | d |\n",
            ),
            ("alpha", "ctrl-a ctrl-b", "alpha", ""),
        ] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = super::Editor::with_contents(None, source, cx);
                editor.vim.set_mode(Some(Mode::Normal));
                editor.cursor = 2;
                editor.anchor = 2;
                super::wait_for_selection_index(&editor);
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.vim.mode(), Some(Mode::Visual));
                assert_eq!(editor.buffer.rope().slice(editor.selection()), selected);
            });
            visual.simulate_keystrokes("x");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), remaining);
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vim_mouse_selections_delete_exactly_the_highlight(cx: &mut gpui::TestAppContext) {
        use super::vim::Mode;
        use gpui::{MouseButton, MouseDownEvent, point, px, size};
        cx.update(theme::init);
        let source = "alpha beta gamma\n";
        for clicks in 1..=3 {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = super::Editor::with_contents(None, source, cx);
                editor.source_mode = true;
                editor.vim.set_mode(Some(Mode::Normal));
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(1000.), px(600.)));
            let positions = editor.read_with(visual, |editor, _| {
                let line = editor.painted.iter().find(|line| line.row == 0).unwrap();
                [6, 7, 5, 0, 12].map(|byte| line.position(byte) + point(px(0.), px(10.)))
            });
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position: positions[0],
                click_count: clicks,
                modifiers: Default::default(),
                first_mouse: false,
            });
            if clicks == 1 {
                // Cross the anchor, including a one-character reversed selection.
                for (position, expected) in [(1, 6..7), (2, 5..6), (3, 0..6), (4, 6..12)] {
                    visual.simulate_mouse_move(
                        positions[position],
                        Some(MouseButton::Left),
                        Default::default(),
                    );
                    editor.read_with(visual, |editor, _| {
                        assert_eq!(editor.selection(), expected);
                        assert_eq!(editor.vim.mode(), Some(Mode::Visual));
                    });
                }
            }
            visual.simulate_mouse_up(positions[0], MouseButton::Left, Default::default());
            let expected = editor.read_with(visual, |editor, _| {
                assert_eq!(editor.vim.mode(), Some(Mode::Visual));
                let range = editor.selection();
                format!("{}{}", &source[..range.start], &source[range.end..])
            });
            visual.simulate_keystrokes("d");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), expected);
                assert_eq!(editor.vim.mode(), Some(Mode::Normal));
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn host_select_all_supports_vim_operators(cx: &mut gpui::TestAppContext) {
        use super::vim::Mode;
        use gpui::{px, size};
        cx.update(theme::init);
        for source in [
            "- abc\n  - dsafd\n    ```\n\n    ```",
            "中文 👩‍💻\nlast",
            "# Heading\nbody\n# Next\nend\n",
            "| a | b |\n| --- | --- |\n| c | d |\n",
        ] {
            for source_mode in [false, true] {
                for key in ["x", "d", "c", "y"] {
                    let (editor, visual) = cx.add_window_view(|window, cx| {
                        let mut editor = super::Editor::with_contents(None, source, cx);
                        editor.source_mode = source_mode;
                        editor.vim.set_mode(Some(Mode::Normal));
                        super::wait_for_selection_index(&editor);
                        window.focus(&editor.focus, cx);
                        editor
                    });
                    visual.simulate_resize(size(px(1000.), px(600.)));
                    visual.simulate_keystrokes("ctrl-a ctrl-a");
                    editor.read_with(visual, |editor, _| {
                        assert_eq!(editor.vim.mode(), Some(Mode::Visual));
                        assert_eq!(editor.selection(), 0..source.chars().count());
                    });
                    visual.simulate_keystrokes(key);
                    editor.read_with(visual, |editor, _| {
                        assert_eq!(
                            editor.buffer.rope().to_string(),
                            if key == "y" { source } else { "" }
                        );
                        assert_eq!(
                            editor.vim.mode(),
                            Some(if key == "c" {
                                Mode::Insert
                            } else {
                                Mode::Normal
                            })
                        );
                    });
                    if key != "y" {
                        visual.simulate_keystrokes(if key == "c" { "escape u" } else { "u" });
                        editor.read_with(visual, |editor, _| {
                            assert_eq!(editor.buffer.rope().to_string(), source);
                        });
                    }
                    visual.update(|window, _| window.remove_window());
                }
            }
        }
    }

    #[gpui::test]
    fn host_selection_preserves_ranges_and_text_entry_modes(cx: &mut gpui::TestAppContext) {
        use super::vim::Mode;
        use gpui::AppContext;
        let source = "a👩‍💻中文\nnext";
        let editor = cx.new(|cx| super::Editor::with_contents(None, source, cx));
        editor.update(cx, |editor, cx| {
            for mode in [
                None,
                Some(Mode::Normal),
                Some(Mode::VisualLine),
                Some(Mode::Insert),
                Some(Mode::Replace),
            ] {
                for (anchor, cursor) in [(1, 4), (4, 1), (0, 6), (6, 0), (1, 1)] {
                    editor.vim.set_mode(mode);
                    editor.anchor = anchor;
                    editor.cursor = cursor;
                    editor.adopt_host_selection();
                    assert_eq!(editor.selection(), anchor.min(cursor)..anchor.max(cursor));
                    if matches!(mode, None | Some(Mode::Insert | Mode::Replace)) {
                        assert_eq!(editor.vim.mode(), mode);
                    } else {
                        assert_eq!(
                            editor.vim.mode(),
                            Some(if anchor == cursor {
                                Mode::Normal
                            } else {
                                Mode::Visual
                            })
                        );
                        editor.restore_host_endpoints();
                        assert_eq!(editor.selection(), anchor.min(cursor)..anchor.max(cursor));
                    }
                }
            }
            editor.vim.set_mode(Some(Mode::Normal));
            editor.anchor = 0;
            editor.cursor = 0;
            super::wait_for_selection_index(editor);
            editor.pending_select_all = Some(super::PendingSelectAll::new(
                editor.buffer.snapshot().revision,
                0,
                0,
            ));
            editor.poll_select_all(cx);
            assert_eq!(editor.vim.mode(), Some(Mode::Visual));
            assert_eq!(editor.selection(), 0..source.chars().count());
        });
    }

    #[gpui::test]
    fn select_all_key_selects_code_body_then_document_in_both_modes(cx: &mut gpui::TestAppContext) {
        use gpui::{IntoElement, point, px, size};
        cx.update(theme::init);
        let text = "# A\n## B\n### C\n```rust\n中文\n```\n### D\nother\n## E\nend\n# F\n";
        for source_mode in [false, true] {
            let (editor, visual) = cx.add_window_view(|_, cx| {
                let mut editor = super::Editor::with_contents(None, text, cx);
                editor.source_mode = source_mode;
                editor.cursor = text[..text.find("中文").unwrap()].chars().count();
                editor.anchor = editor.cursor;
                super::wait_for_selection_index(&editor);
                editor
            });
            visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
            let offset = |s: &str| text[..text.find(s).unwrap()].chars().count();
            for expected in [
                offset("中文")..offset("中文") + 3,
                0..text.chars().count(),
                0..text.chars().count(),
            ] {
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                visual.simulate_keystrokes("ctrl-a");
                editor.update(visual, |editor, _| {
                    assert_eq!(editor.selection(), expected);
                    assert_eq!(editor.buffer.rope().to_string(), text);
                    // Expansion must depend on the range, not its direction.
                    std::mem::swap(&mut editor.anchor, &mut editor.cursor);
                });
            }
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn select_all_preserves_viewport_for_long_code_and_sections(cx: &mut gpui::TestAppContext) {
        use gpui::{IntoElement, point, px, size};
        cx.update(theme::init);
        for source_mode in [false, true] {
            for code in [false, true] {
                let body = "some content\n".repeat(120);
                let text = if code {
                    format!("# Parent\n## Current\n```rust\n{body}```\n## Peer\nend\n")
                } else {
                    format!("# Parent\n## Current\n{body}## Peer\nend\n")
                };
                let (editor, visual) = cx.add_window_view(|_, cx| {
                    let mut editor = super::Editor::with_contents(None, &text, cx);
                    editor.source_mode = source_mode;
                    editor.cursor = editor.buffer.rope().line_to_char(25);
                    editor.anchor = editor.cursor;
                    editor.top = 20;
                    editor.top_offset = 7.;
                    editor.caret_reveal = None;
                    super::wait_for_selection_index(&editor);
                    editor
                });
                visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                let before = visual.update(|_, cx| {
                    let editor = editor.read(cx);
                    (editor.top, editor.top_offset, editor.column)
                });
                let first = if code {
                    text.find("some content").unwrap()
                        ..text.find("some content").unwrap() + body.len()
                } else {
                    text.find("## Current").unwrap()..text.find("## Peer").unwrap()
                };
                for expected in [first, 0..text.len()] {
                    visual.simulate_keystrokes("ctrl-a");
                    visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                        editor.clone().into_any_element()
                    });
                    editor.update(visual, |editor, _| {
                        assert_eq!(editor.selection(), expected);
                        assert_eq!((editor.top, editor.top_offset, editor.column), before);
                        assert!(editor.caret_reveal.is_none());
                    });
                }
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn select_all_table_directly_after_list(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        let text = "## Made for your flow\n\n- 中文输入 · Unicode · 🦀\n|  name|  age|\n| --- | --- |\n|  li|  12|\n";
        for source_mode in [false, true] {
            let editor = cx.new(|cx| super::Editor::with_contents(None, text, cx));
            editor.update(cx, |editor, _| {
                super::wait_for_selection_index(editor);
                editor.source_mode = source_mode;
                editor.cursor = editor.buffer.rope().byte_to_char(text.find("li|").unwrap());
                editor.anchor = editor.cursor;
                editor.select_all();
                assert_eq!(
                    editor.buffer.rope().slice(editor.selection()),
                    "|  name|  age|\n| --- | --- |\n|  li|  12|\n"
                );
                editor.select_all();
                assert_eq!(editor.selection(), 0..text.chars().count());
            });
        }
    }

    // Leave the index unavailable until the test explicitly sends the request.
    fn hold_selection_index(editor: &mut super::Editor) {
        editor.worker = Some(language::LanguageWorker::new());
        editor.requested = Some((
            editor.buffer.snapshot().revision,
            editor.analysis_viewport(),
        ));
        editor.select_all();
        assert!(editor.pending_select_all.is_some());
    }

    #[gpui::test]
    fn clipboard_commands_finish_a_pending_select_all(cx: &mut gpui::TestAppContext) {
        use crate::interaction::Command;
        use gpui::{AppContext, ClipboardItem};

        for (source, selected) in [
            ("First\n\nSecond", "First\n\nSecond"),
            ("# Heading\n```rust\nbody\n```\nafter", "body\n"),
        ] {
            for command in [
                Command::Copy,
                Command::Cut,
                Command::Paste,
                Command::PastePlainText,
            ] {
                let editor = cx.new(|cx| super::Editor::with_contents(None, source, cx));
                editor.update(cx, |editor, cx| {
                    editor.cursor = source.find("body").unwrap_or(source.len());
                    editor.anchor = editor.cursor;
                    hold_selection_index(editor);
                    cx.write_to_clipboard(ClipboardItem::new_string("new".into()));
                    editor.execute(command, cx);
                    editor.poll_select_all(cx);
                    assert!(editor.pending_select_all.is_some());
                    assert_eq!(editor.buffer.rope().to_string(), source);
                    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "new");
                    cx.write_to_clipboard(ClipboardItem::new_string("changed".into()));
                    editor.request_analysis(true);
                    super::wait_for_selection_index(editor);
                    editor.poll_select_all(cx);
                    assert!(editor.pending_select_all.is_none());
                    if matches!(command, Command::Copy | Command::Cut) {
                        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), selected);
                    }
                    let expected = match command {
                        Command::Copy => source.to_owned(),
                        Command::Cut => source.replace(selected, ""),
                        // Replacing a code body must not join its closing fence.
                        Command::Paste | Command::PastePlainText => {
                            source.replace(selected.trim_end_matches('\n'), "new")
                        }
                        _ => unreachable!(),
                    };
                    editor.poll_select_all(cx);
                    assert_eq!(editor.buffer.rope().to_string(), expected);
                });
            }
        }
    }

    #[gpui::test]
    fn queued_clipboard_commands_keep_order_and_cancel_on_new_input(cx: &mut gpui::TestAppContext) {
        use crate::Command;
        use gpui::{AppContext, ClipboardItem};
        let source = "first\n\nsecond";
        let editor = cx.new(|cx| super::Editor::with_contents(None, source, cx));
        editor.update(cx, |editor, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("stale".into()));
            hold_selection_index(editor);
            editor.execute(Command::Cut, cx);
            editor.execute(Command::PastePlainText, cx);
            editor.request_analysis(true);
            super::wait_for_selection_index(editor);
            editor.poll_select_all(cx);
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), source);
            assert_eq!(editor.buffer.rope().to_string(), source);

            hold_selection_index(editor);
            editor.execute(Command::Cut, cx);
            editor.move_cursor(0, false, cx);
            editor.move_cursor(source.len(), false, cx);
            editor.request_analysis(true);
            super::wait_for_selection_index(editor);
            editor.poll_select_all(cx);
            assert_eq!(editor.buffer.rope().to_string(), source);
            assert!(editor.pending_select_all.is_none());

            hold_selection_index(editor);
            editor.execute(Command::Paste, cx);
            editor.insert_text("!", cx);
            super::wait_for_selection_index(editor);
            editor.poll_select_all(cx);
            assert_eq!(editor.buffer.rope().to_string(), "first\n\nsecond!");
            assert!(editor.pending_select_all.is_none());
        });
    }

    #[gpui::test]
    fn select_all_table_and_pending_request_cancellation(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        let text = "# Table\n| 中文 | b |\n| --- | --- |\n| c | d |\n# Next\n";
        let editor = cx.new(|cx| super::Editor::with_contents(None, text, cx));
        editor.update(cx, |editor, cx| {
            super::wait_for_selection_index(editor);
            editor.cursor = text.find("中文").unwrap();
            editor.anchor = editor.cursor;
            editor.select_all();
            assert_eq!(
                editor.buffer.rope().slice(editor.selection()),
                "| 中文 | b |\n| --- | --- |\n| c | d |\n"
            );
            editor.select_all();
            assert_eq!(editor.selection(), 0..text.chars().count());
            // Moving the caret invalidates a deferred selection.
            editor.pending_select_all = Some(super::PendingSelectAll::new(
                editor.buffer.snapshot().revision,
                0,
                0,
            ));
            editor.poll_select_all(cx);
            assert!(editor.pending_select_all.is_none());
            assert_eq!(editor.selection(), 0..text.chars().count());
            // A queued selection is applied once the index is available.
            editor.cursor = text.find("中文").unwrap();
            editor.anchor = editor.cursor;
            editor.pending_select_all = Some(super::PendingSelectAll::new(
                editor.buffer.snapshot().revision,
                editor.anchor,
                editor.cursor,
            ));
            editor.poll_select_all(cx);
            assert_eq!(
                editor.buffer.rope().slice(editor.selection()),
                "| 中文 | b |\n| --- | --- |\n| c | d |\n"
            );
            // A second key while the first is queued bypasses indexing.
            editor.anchor = 10;
            editor.cursor = 10;
            editor.pending_select_all = Some(super::PendingSelectAll::new(
                editor.buffer.snapshot().revision,
                10,
                10,
            ));
            editor.select_all();
            assert_eq!(editor.selection(), 0..text.chars().count());
            assert!(editor.pending_select_all.is_none());
        });
    }

    #[gpui::test]
    fn multi_click_events_use_painted_coordinates(cx: &mut gpui::TestAppContext) {
        use gpui::{
            IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, point, px, size,
        };
        cx.update(theme::init);
        let (editor, cx) = cx.add_window_view(|_, cx| {
            super::Editor::with_contents(None, "alpha beta gamma\nsecond line\n", cx)
        });
        cx.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        let position = cx.update(|_, cx| {
            let editor = editor.read(cx);
            let line = editor.painted.iter().find(|line| line.row == 0).unwrap();
            line.position(6) + point(px(3.), px(10.))
        });
        for (click_count, expected) in [(2, "beta"), (3, "alpha beta gamma\n")] {
            cx.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count,
                modifiers: Default::default(),
                first_mouse: false,
            });
            cx.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position,
                click_count,
                modifiers: Default::default(),
            });
            cx.update(|_, cx| {
                let editor = editor.read(cx);
                assert_eq!(editor.buffer.rope().slice(editor.selection()), expected);
            });
            cx.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
        }
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 2,
            modifiers: Default::default(),
            first_mouse: false,
        });
        for (byte, expected) in [(12, "beta gamma"), (0, "alpha beta")] {
            let target = cx.update(|_, cx| {
                let editor = editor.read(cx);
                editor
                    .painted
                    .iter()
                    .find(|line| line.row == 0)
                    .unwrap()
                    .position(byte)
                    + point(px(3.), px(10.))
            });
            cx.simulate_event(MouseMoveEvent {
                position: target,
                pressed_button: Some(MouseButton::Left),
                modifiers: Default::default(),
            });
            cx.update(|_, cx| {
                let editor = editor.read(cx);
                assert_eq!(editor.buffer.rope().slice(editor.selection()), expected);
            });
        }
        cx.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn formatted_source_wrapped_and_table_selections(cx: &mut gpui::TestAppContext) {
        use gpui::{IntoElement, MouseButton, MouseDownEvent, MouseUpEvent, point, px, size};
        let wrapped = format!("{}target end\n", "long paragraph ".repeat(20));
        for (source, row, target, count, source_mode, expected) in [
            (
                "hello **bold_word**\n",
                0,
                "bold_word",
                2,
                false,
                "bold_word",
            ),
            (
                "cafe\u{301} next\n",
                0,
                "cafe\u{301}",
                2,
                false,
                "cafe\u{301}",
            ),
            ("👩‍💻 next\n", 0, "👩‍💻", 2, false, "👩‍💻"),
            ("alpha snake_case\n", 0, "snake_case", 2, true, "snake_case"),
            ("alpha\r\nlast", 0, "alpha", 3, true, "alpha\r\n"),
            (wrapped.as_str(), 0, "target", 3, false, wrapped.as_str()),
            (
                "| Key | Value |\n| --- | --- |\n| hello | other |\n",
                0,
                "Key",
                3,
                false,
                "Key",
            ),
        ] {
            cx.update(theme::init);
            let (editor, visual) = cx.add_window_view(|_, cx| {
                let mut editor = super::Editor::with_contents(None, source, cx);
                editor.source_mode = source_mode;
                editor
            });
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            let position = visual.update(|_, cx| {
                let editor = editor.read(cx);
                let line = editor
                    .painted
                    .iter()
                    .find(|line| line.row == row && line.projection.rich.text.contains(target))
                    .unwrap();
                line.origin
                    + line
                        .layout
                        .position(line.projection.rich.text.find(target).unwrap())
                    + point(px(3.), px(10.))
            });
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count: count,
                modifiers: Default::default(),
                first_mouse: false,
            });
            visual.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position,
                click_count: count,
                modifiers: Default::default(),
            });
            visual.update(|_, cx| {
                let editor = editor.read(cx);
                assert_eq!(
                    editor.buffer.rope().slice(editor.selection()),
                    expected,
                    "{source}"
                );
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn table_mouse_selection_crosses_cells_and_rows(cx: &mut gpui::TestAppContext) {
        use gpui::{
            IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, point, px, size,
        };
        cx.update(theme::init);
        let source = "| 中文 | beta |\n| --- | --- |\n| gamma | delta |\nafter\n";
        for clicks in 1..=3 {
            let (editor, visual) =
                cx.add_window_view(|_, cx| super::Editor::with_contents(None, source, cx));
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            let targets = visual.update(|_, cx| {
                let editor = editor.read(cx);
                ["中文", "beta", "delta", "after"].map(|text| {
                    let item = editor
                        .painted
                        .iter()
                        .find(|item| item.projection.rich.text == text)
                        .unwrap();
                    item.origin + point(px(1.), px(10.))
                })
            });
            // Start in the second cell, extend across rows and outside the table,
            // then reverse across the starting cell.
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position: targets[1],
                click_count: clicks,
                modifiers: Default::default(),
                first_mouse: false,
            });
            for index in [2, 3, 0] {
                visual.simulate_event(MouseMoveEvent {
                    position: targets[index],
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Default::default(),
                });
                visual.update(|_, cx| {
                    let editor = editor.read(cx);
                    let rope = editor.buffer.rope();
                    let start = rope.byte_to_char(source.find("beta").unwrap());
                    let target = rope.byte_to_char(
                        source
                            .find(["中文", "beta", "delta", "after"][index])
                            .unwrap(),
                    );
                    if index == 0 {
                        assert!(editor.cursor <= target + 1, "clicks={clicks}");
                        assert!(editor.anchor >= start, "clicks={clicks}");
                    } else {
                        assert!(editor.cursor >= target, "clicks={clicks}");
                        assert_eq!(editor.anchor, start, "clicks={clicks}");
                    }
                    assert_eq!(rope.to_string(), source);
                });
            }
            visual.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position: targets[0],
                click_count: clicks,
                modifiers: Default::default(),
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[test]
    fn whole_lines_include_crlf_and_cover_empty_and_final_lines() {
        let rope = Rope::from_str("中文\r\n\nlast");
        assert_eq!(rope.slice(logical_line(&rope, 0)), "中文\r\n");
        assert_eq!(rope.slice(logical_line(&rope, 1)), "\n");
        assert_eq!(rope.slice(logical_line(&rope, 2)), "last");
        assert_eq!(logical_line(&Rope::new(), 0), 0..0);
        let long = Rope::from_str(&"x".repeat(100_000));
        assert_eq!(logical_line(&long, 0), 0..100_000);
    }

    #[test]
    fn rendered_words_exclude_delimiters_but_keep_entity_source() {
        for (source, displayed, expected) in [
            ("hello **world**", "world", "world"),
            ("[link](https://example.com)", "link", "link"),
            ("`snake_case`", "snake_case", "snake_case"),
            ("a &amp; b", "&", "&amp;"),
            ("**cafe\u{301}**", "cafe\u{301}", "cafe\u{301}"),
        ] {
            let projection = Projection::markdown(source, false);
            let byte = projection.rich.text.find(displayed).unwrap();
            assert_eq!(&source[projected_word(&projection, byte)], expected);
        }
    }

    #[test]
    fn dragging_preserves_the_seed_unit_and_supports_reversal() {
        assert_eq!(selection_endpoints(&(5..10), &(5..10)), (5, 10));
        assert_eq!(selection_endpoints(&(5..10), &(1..4)), (10, 1));
        assert_eq!(selection_endpoints(&(5..10), &(12..18)), (5, 18));
    }
}
