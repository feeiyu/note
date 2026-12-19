//! A mouse rectangle follows screen x coordinates, even across a mix of
//! proportional text, wrapped lines, and separately laid-out table cells.
use super::*;
use crate::multi_cursor::{Endpoints, grapheme_start};
use crate::surface::PaintedRow;
use editor_layout::TextLayout;
use std::collections::BTreeMap;

// Source row, long-line chunk, soft wrap. Unlike screen y this survives scrolling.
type Line = (usize, usize, usize);

fn line_at(row: &PaintedRow, y: Pixels) -> Line {
    (
        row.row,
        row.column,
        row.layout.visual_line_at(y - row.origin.y),
    )
}

pub(crate) struct ColumnDrag {
    // A click extends from the existing anchor. Only a drag starts a new
    // rectangle at the press position.
    press: Option<Point<Pixels>>,
    anchor: Line,
    x: Pixels,
    revision: u64,
    initial_caret: usize,
    // Keep the geometry of lines scrolled out of view so a horizontal
    // adjustment still changes the entire rectangle. Last key is the cell.
    lines: BTreeMap<(Line, usize), HitLine>,
}

struct HitLine {
    layout: Arc<TextLayout>,
    projection: Arc<Projection>,
    source_byte: usize,
    origin_x: Pixels,
    cell: Option<Range<Pixels>>,
}

impl HitLine {
    fn selection(
        &self,
        rope: &Rope,
        line: usize,
        left: Pixels,
        right: Pixels,
    ) -> Option<Range<usize>> {
        if let Some(cell) = &self.cell
            && (right < cell.start || left >= cell.end)
        {
            return None;
        }
        let y = px((line as f32 + 0.5) * self.layout.line_height());
        let hit = |x| self.layout.index_at(point(x - self.origin_x, y));
        let start = hit(left);
        let end = hit(right);
        // At a style boundary a caret belongs to the preceding run, but a
        // selection must cover only the glyphs inside the rectangle.
        let bytes = self
            .projection
            .source_range_for_display(start..end)
            .unwrap_or_else(|| {
                let caret = self.projection.display_to_source(start);
                caret..caret
            });
        let at = |byte| grapheme_start(rope, rope.byte_to_char(self.source_byte + byte));
        Some(at(bytes.start)..at(bytes.end))
    }
}

impl ColumnDrag {
    fn click(&mut self, editor: &Editor, position: Point<Pixels>) -> (Vec<Range<usize>>, bool) {
        let anchor = if editor.vim.is_visual() && editor.anchor > editor.cursor {
            editor.selection().end
        } else {
            editor.anchor
        };
        let rope = editor.buffer.rope();
        let byte = rope.char_to_byte(anchor);
        if let Some(row) = editor.painted.iter().rev().find(|r| {
            r.contains(byte) && r.language.is_none() && !r.is_preview() && !r.projection.rule
        }) {
            let caret = editor.caret_position(row, byte);
            self.anchor = line_at(row, caret.y + px(row.layout.line_height() / 2.));
            self.x = caret.x;
            return (self.update(editor, position), position.x < self.x);
        }

        // A scroll can leave the anchor outside the virtualized layout.
        // Reuse the editor's grapheme columns without scrolling back to it.
        let Some(hit) = editor.mouse_hit(position) else {
            return (Vec::new(), false);
        };
        let mut block = crate::vim_block::BlockSelection::new(editor, anchor, hit.insertion);
        let reversed = block.rect.head.column < block.rect.anchor.column;
        let down = block.rect.head.row > block.rect.anchor.row;
        let carets = block.rect.head.column == block.rect.anchor.column;
        // Vim block endpoints are inclusive. Mouse endpoints are insertion stops.
        if reversed {
            block.rect.anchor.column -= 1;
        } else if !carets {
            block.rect.head.column -= 1;
        }
        let mut ranges: Vec<_> = block
            .rect
            .rows()
            .filter_map(|row| {
                let range = block.cursor(editor, row)?.range;
                Some(if carets {
                    range.start..range.start
                } else {
                    range
                })
            })
            .filter(|range| editor.editable_cursor_range(range))
            .collect();
        if down {
            ranges.reverse();
        }
        (ranges, reversed)
    }

    fn remember_lines(&mut self, editor: &Editor, first: Line, last: Line) {
        let viewport = editor.bounds.map(|b| editor.table_viewport(b));
        for row in &editor.painted {
            if row.is_preview() || row.language.is_some() || row.projection.rule {
                continue;
            }
            let cell = row.table.as_ref().map(|(_, index)| *index);
            let clip = cell
                .and(viewport)
                .map(|v| row.bounds.left().max(v.left())..row.bounds.right().min(v.right()));
            if clip.as_ref().is_some_and(Range::is_empty) {
                continue;
            }
            let start = first.max((row.row, row.column, 0));
            let end = last.min(line_at(row, row.origin.y + row.layout.height()));
            if start > end {
                continue;
            }
            for wrap in start.2..=end.2 {
                self.lines.insert(
                    ((row.row, row.column, wrap), cell.unwrap_or(0)),
                    HitLine {
                        layout: row.layout.clone(),
                        projection: row.projection.clone(),
                        source_byte: row.source_byte,
                        origin_x: row.origin.x,
                        cell: clip.clone(),
                    },
                );
            }
        }
    }

    fn update(&mut self, editor: &Editor, position: Point<Pixels>) -> Vec<Range<usize>> {
        let Some(target) = editor.hit_row(position) else {
            return Vec::new();
        };
        let head = line_at(target, position.y);
        let (first, last) = (self.anchor.min(head), self.anchor.max(head));
        self.lines
            .retain(|(line, _), _| (first..=last).contains(line));
        self.remember_lines(editor, first, last);

        let rope = editor.buffer.rope();
        let (left, right) = (self.x.min(position.x), self.x.max(position.x));
        let mut ranges: Vec<_> = self
            .lines
            .iter()
            .filter_map(|((key, _), line)| line.selection(rope, key.2, left, right))
            .filter(|range| editor.editable_cursor_range(range))
            .collect();
        if head > self.anchor || head == self.anchor && position.x >= self.x {
            ranges.reverse();
        }
        ranges
    }
}

impl Editor {
    /// Revealing hidden Markdown at the moving head would change the very
    /// glyphs being hit-tested. Keep the initial presentation until release.
    pub(crate) fn display_caret(&self) -> usize {
        if let Some(SelectionDrag::Column(drag)) = self.selection_drag.as_ref()
            && self.dragging
            && self.buffer.snapshot().revision == drag.revision
        {
            return drag.initial_caret;
        }
        self.cursor
    }

    pub(crate) fn begin_column_selection(&mut self, position: Point<Pixels>) {
        let Some(row) = self.hit_row(position) else {
            return;
        };
        if !self.can_add_cursors()
            || row.is_preview()
            || row.language.is_some()
            || row.projection.rule
        {
            return;
        }
        let mut drag = ColumnDrag {
            press: Some(position),
            anchor: line_at(row, position.y),
            x: position.x,
            revision: self.buffer.snapshot().revision,
            initial_caret: self.cursor,
            lines: BTreeMap::new(),
        };
        // The first move may scroll the press line out of the viewport before
        // we know whether this gesture is a click or a drag.
        drag.remember_lines(self, drag.anchor, drag.anchor);
        self.selection_drag = Some(SelectionDrag::Column(drag));
        self.dragging = true;
    }

    pub(crate) fn update_column_selection(
        &mut self,
        position: Point<Pixels>,
        released: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(SelectionDrag::Column(mut drag)) = self.selection_drag.take() else {
            return;
        };
        if self.buffer.snapshot().revision != drag.revision || !self.can_add_cursors() {
            self.dragging = false;
            return;
        }
        let (mut ranges, reversed) = match drag.press {
            // Match GPUI's two-pixel drag threshold. A little jitter during a
            // click must not move the anchor to the opposite corner.
            Some(press) if (position - press).magnitude() <= 2. => {
                if !released {
                    self.selection_drag = Some(SelectionDrag::Column(drag));
                    return;
                }
                drag.click(self, press)
            }
            None if released => return,
            _ => {
                drag.press = None;
                let ranges = drag.update(self, position);
                let reversed = position.x < drag.x;
                self.selection_drag = Some(SelectionDrag::Column(drag));
                (ranges, reversed)
            }
        };
        // A vertical rectangle puts carets even on short lines. A text
        // rectangle must not insert replacement text on lines it missed.
        if ranges.iter().any(|range| !range.is_empty()) {
            ranges.retain(|range| !range.is_empty());
        }
        if ranges.is_empty() {
            cx.notify();
            return;
        }
        if !self.vim.accepts_text() {
            self.vim.set_mode(Some(if !ranges[0].is_empty() {
                vim::Mode::Visual
            } else {
                vim::Mode::Normal
            }));
        }
        let mode = self.vim.mode();
        let endpoints = ranges
            .into_iter()
            .map(|range| {
                if mode == Some(vim::Mode::Normal) {
                    Endpoints::caret(self.vim_normal_at(range.start))
                } else {
                    Endpoints::from_range(self.buffer.rope(), range, mode, reversed)
                }
            })
            .collect();
        self.install_cursor_endpoints(endpoints);
        self.cursor_set_changed(false, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::PaintedRow;
    use crate::basic_shortcut_tests::focused_editor;
    use gpui::{
        Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px, size,
    };

    fn modifiers() -> Modifiers {
        Modifiers {
            alt: true,
            shift: true,
            ..Default::default()
        }
    }

    fn at(row: &PaintedRow, offset: usize) -> Point<Pixels> {
        row.position(row.source_byte + offset) + point(px(0.), px(row.layout.line_height() / 2.))
    }

    fn drag(visual: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
        visual.simulate_mouse_down(from, MouseButton::Left, modifiers());
        visual.simulate_mouse_move(to, MouseButton::Left, modifiers());
        visual.simulate_mouse_up(to, MouseButton::Left, modifiers());
    }

    #[gpui::test]
    fn click_selects_from_existing_anchor_and_replaces_in_one_edit(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let source = "abcdef\nabcdef\nabcdef";
            let (editor, visual) = focused_editor(cx, source, |e| e.source_mode = source_mode);
            visual.simulate_resize(size(px(900.), px(500.)));
            let [anchor, target] =
                editor.read_with(visual, |e, _| [at(&e.painted[0], 1), at(&e.painted[2], 4)]);
            visual.simulate_click(anchor, Modifiers::default());
            visual.simulate_keystrokes("shift-right");
            visual.simulate_click(target, modifiers());
            editor.read_with(visual, |e, _| {
                assert_eq!(e.cursor_ranges().collect::<Vec<_>>(), [15..18, 1..4, 8..11]);
                assert!(!e.dragging && e.selection_drag.is_none());
            });
            visual.simulate_input("Z");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), "aZef\naZef\naZef")
            });
            visual.simulate_keystrokes("ctrl-z");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn reverse_click_tolerates_jitter_and_same_column_creates_carets(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "abcdef\nx\nabcdef", |_| {});
        visual.simulate_resize(size(px(900.), px(500.)));
        let [anchor, target, same_column] = editor.read_with(visual, |e, _| {
            [
                at(&e.painted[2], 4),
                at(&e.painted[0], 2),
                at(&e.painted[0], 4),
            ]
        });
        visual.simulate_click(anchor, Modifiers::default());
        let jitter = target + point(px(1.), px(1.));
        visual.simulate_mouse_down(target, MouseButton::Left, modifiers());
        visual.simulate_mouse_move(jitter, MouseButton::Left, modifiers());
        visual.simulate_mouse_up(jitter, MouseButton::Left, Modifiers::default());
        editor.read_with(visual, |e, _| {
            assert_eq!(
                e.cursor_endpoints()
                    .map(|c| (c.anchor, c.head))
                    .collect::<Vec<_>>(),
                [(4, 2), (13, 11)]
            );
        });
        visual.simulate_click(anchor, Modifiers::default());
        visual.simulate_click(same_column, modifiers());
        editor.read_with(visual, |e, _| {
            assert_eq!(e.cursor_ranges().collect::<Vec<_>>(), [4..4, 8..8, 13..13]);
        });
    }

    #[gpui::test]
    fn click_keeps_the_anchor_after_scrolling_offscreen(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, &"abcdef\n".repeat(60), |e| e.source_mode = true);
        visual.simulate_resize(size(px(700.), px(240.)));
        visual.simulate_keystrokes("right");
        editor.update(visual, |e, cx| {
            e.restore_scroll(
                crate::ScrollPosition {
                    row: 30,
                    column: 0,
                    offset: 0.,
                },
                cx,
            )
        });
        let target = editor.read_with(visual, |e, _| {
            at(e.painted.iter().find(|r| r.row == 32).unwrap(), 4)
        });
        visual.simulate_click(target, modifiers());
        editor.read_with(visual, |e, _| {
            assert!(e.top > 0);
            assert_eq!(e.selection(), 225..228);
            let mut ranges = e.cursor_ranges().collect::<Vec<_>>();
            ranges.sort_by_key(|r| r.start);
            assert_eq!(
                ranges,
                (0..=32).map(|i| 7 * i + 1..7 * i + 4).collect::<Vec<_>>()
            );
        });
    }

    #[gpui::test]
    fn rectangle_reverses_shrinks_and_edits_only_intersecting_text(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let source = "abcdef\r\nx\r\nabcdef\r\nabcdef";
            let (editor, visual) = focused_editor(cx, source, |e| e.source_mode = source_mode);
            visual.simulate_resize(size(px(900.), px(500.)));
            let [first, start, last] = editor.read_with(visual, |e, _| {
                [
                    at(&e.painted[0], 2),
                    at(&e.painted[2], 4),
                    at(&e.painted[3], 5),
                ]
            });
            visual.simulate_mouse_down(start, MouseButton::Left, modifiers());
            visual.simulate_mouse_move(last, MouseButton::Left, modifiers());
            editor.read_with(visual, |e, _| {
                assert_eq!(e.cursor_ranges().collect::<Vec<_>>(), [23..24, 15..16])
            });
            // Reversing and releasing modifiers during a drag preserves the original anchor.
            visual.simulate_mouse_move(first, MouseButton::Left, Modifiers::default());
            visual.simulate_mouse_up(first, MouseButton::Left, Modifiers::default());
            editor.read_with(visual, |e, _| {
                assert!(!e.dragging);
                assert_eq!(
                    e.cursor_endpoints()
                        .map(|c| (c.anchor, c.head))
                        .collect::<Vec<_>>(),
                    [(4, 2), (15, 13)]
                );
            });
            visual.simulate_keystrokes("shift-left");
            visual.simulate_input("中");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), "a中ef\r\nx\r\na中ef\r\nabcdef")
            });
            visual.simulate_keystrokes("ctrl-z");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.simulate_keystrokes("escape");
            editor.read_with(visual, |e, _| assert!(!e.has_multi_cursor()));
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vertical_drag_clamps_short_lines_and_keyboard_extends_each_caret(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "abcd\na\nabcd", |_| {});
        visual.simulate_resize(size(px(900.), px(500.)));
        let [start, end] =
            editor.read_with(visual, |e, _| [at(&e.painted[0], 2), at(&e.painted[2], 2)]);
        drag(visual, start, end);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.cursor_ranges().collect::<Vec<_>>(), [9..9, 2..2, 6..6])
        });
        visual.simulate_keystrokes("home shift-right");
        visual.simulate_input("X");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), "Xbcd\nX\nXbcd")
        });
    }

    #[gpui::test]
    fn rendered_rectangle_keeps_hidden_delimiters_and_table_structure(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (source, expected) in [
            ("a**bc**d\na**bc**d", "a**X**d\na**X**d"),
            (
                "| abc | def |\n| --- | --- |\n| abc | def |\n| abc | def |",
                "| abc | def |\n| --- | --- |\n| aX | def |\n| aX | def |",
            ),
        ] {
            let (editor, visual) = focused_editor(cx, source, |_| {});
            visual.simulate_resize(size(px(900.), px(500.)));
            let [start, end] = editor.read_with(visual, |e, _| {
                if source.starts_with('|') {
                    [at(&e.painted[2], 1), at(&e.painted[4], 3)]
                } else {
                    [at(&e.painted[0], 3), at(&e.painted[1], 5)]
                }
            });
            drag(visual, start, end);
            visual.simulate_input("X");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), expected)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn rectangle_resizes_across_scrolled_rows_and_releases_outside(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) =
            focused_editor(cx, &"abcdef\n".repeat(100), |e| e.source_mode = true);
        visual.simulate_resize(size(px(700.), px(240.)));
        let (start, outside, wider) = editor.read_with(visual, |e, _| {
            let row = &e.painted[1];
            let y = e.bounds.unwrap().bottom() + px(100.);
            (at(row, 1), point(at(row, 2).x, y), point(at(row, 4).x, y))
        });
        visual.simulate_mouse_down(start, MouseButton::Left, modifiers());
        for _ in 0..6 {
            visual.simulate_mouse_move(outside, MouseButton::Left, modifiers());
        }
        visual.simulate_mouse_move(wider, MouseButton::Left, modifiers());
        visual.simulate_mouse_up(wider, MouseButton::Left, modifiers());
        editor.read_with(visual, |e, _| {
            assert!(!e.dragging && e.selection_drag.is_none());
            assert!(e.top > 1);
            let last = e.buffer.rope().char_to_line(e.cursor);
            let mut ranges = e.cursor_ranges().collect::<Vec<_>>();
            ranges.sort_by_key(|r| r.start);
            assert_eq!(
                ranges,
                (1..=last).map(|i| 7 * i + 1..7 * i + 4).collect::<Vec<_>>()
            );
        });
    }

    #[gpui::test]
    fn rectangle_follows_wrapped_display_lines(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, &"a".repeat(400), |e| e.source_mode = true);
        visual.simulate_resize(size(px(480.), px(500.)));
        let (start, end) = editor.read_with(visual, |e, _| {
            let row = &e.painted[0];
            (
                at(row, 1),
                at(row, 4) + point(px(0.), px(row.layout.line_height() * 2.)),
            )
        });
        drag(visual, start, end);
        editor.read_with(visual, |e, _| {
            let ranges = e.cursor_ranges().collect::<Vec<_>>();
            assert_eq!(ranges.len(), 3, "{ranges:?}");
            assert!(ranges.iter().all(|r| r.len() == 3), "{ranges:?}");
        });
    }
}
