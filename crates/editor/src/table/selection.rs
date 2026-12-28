//! Mouse rectangles and Vim Visual Block share the same cell coordinates.
//! Keep the two directional corners separate from the expanded paint/edit
//! rectangle so reversing a motion can shrink a selection across merged cells.
use super::*;
use ::vim::{BlockPoint, Motion};
use language::TableRect;

pub(crate) struct CellSelection {
    pub table: TableInfo,
    pub rect: TableRect,
    anchor: BlockPoint,
    head: BlockPoint,
}

impl CellSelection {
    fn new(table: &TableInfo, spans: &TableSpans, anchor: BlockPoint, head: BlockPoint) -> Self {
        let first = spans.get(anchor.row, anchor.column);
        let last = spans.get(head.row, head.column);
        Self {
            table: table.clone(),
            rect: spans.expand(first.rect.union(last.rect)),
            anchor,
            head,
        }
    }

    pub fn active(&self, cell: TableRect) -> bool {
        cell.contains(self.head.row, self.head.column)
    }

    // Move from the far edge of a span, retaining the lane where we entered
    // it on the other axis. Horizontal motions never wrap to another row.
    fn destination(&self, spans: &TableSpans, motion: Motion, count: usize) -> BlockPoint {
        let table = &self.table;
        let mut point = self.head;
        for _ in 0..count {
            let rect = spans.get(point.row, point.column).rect;
            match motion {
                Motion::Left if rect.left > 0 => point.column = rect.left - 1,
                Motion::Right if rect.right + 1 < table.alignments.len() => {
                    point.column = rect.right + 1;
                }
                Motion::Up | Motion::Down => {
                    let down = motion == Motion::Down;
                    let edge = if down { rect.bottom } else { rect.top };
                    let Some(row) = adjacent_row(table, edge, down) else {
                        break;
                    };
                    point.row = row;
                }
                Motion::Start | Motion::First => {
                    point.column = 0;
                    break;
                }
                Motion::End => {
                    point.column = table.alignments.len() - 1;
                    break;
                }
                Motion::Line(index) => {
                    let bounds = table.rect();
                    point.row = if index == 0 {
                        bounds.top
                    } else {
                        table
                            .delimiter_row()
                            .saturating_add(index)
                            .min(bounds.bottom)
                    };
                    break;
                }
                _ => break,
            }
        }
        point
    }
}

impl Editor {
    pub(crate) fn selected_table_cells(&self) -> Option<&CellSelection> {
        self.cell_block().or(self.table_interaction.cells.as_ref())
    }

    /// A single merged cell can be split, not merged with itself. Text
    /// selections (including Vim Visual and character blocks) are not cells.
    pub(crate) fn cell_span_action(&self) -> Option<TableAction> {
        if !self.can_edit_document() || self.embedded_read_only() || self.has_multi_cursor() {
            return None;
        }
        let (table, cell) = self.cell_at(self.cursor)?;
        let span = self.table_spans(&table).get(cell.row, cell.column);
        if let Some(cells) = self.selected_table_cells() {
            if cells.table != table || !cells.rect.contains(cell.row, cell.column) {
                return None;
            }
            if cells.rect != span.rect {
                return Some(TableAction::Merge(cells.rect));
            }
        } else if self.vim.is_visual() {
            return None;
        }
        span.rect.merged().then_some(TableAction::Split)
    }

    pub(crate) fn table_selection_from(
        &self,
        anchor: usize,
        table: &TableInfo,
        row: usize,
        column: usize,
    ) -> Option<CellSelection> {
        let (start_table, start) = self.cell_at(anchor)?;
        if &start_table != table {
            return None;
        }
        Some(CellSelection::new(
            table,
            &self.table_spans(table),
            BlockPoint {
                row: start.row,
                column: start.column,
            },
            BlockPoint { row, column },
        ))
    }

    pub(crate) fn toggle_cell_block(&mut self, cx: &mut Context<Self>) -> bool {
        if self.cell_block().is_some() {
            self.install_visual_block(crate::vim_block::BlockSelection::new(
                self,
                self.cursor,
                self.cursor,
            ));
        } else {
            let Some(block) = self.visual_block() else {
                return false;
            };
            let snapshot = self.buffer.snapshot();
            let anchor = block.offset(&snapshot, block.rect.anchor);
            let Some((table, head)) = self.cell_at(self.cursor) else {
                return false;
            };
            let Some(cells) = self.table_selection_from(anchor, &table, head.row, head.column)
            else {
                return false;
            };
            self.install_cell_block(cells, self.cursor);
        }
        self.cursor_set_changed(true, cx);
        true
    }

    pub(crate) fn move_cell_block(&mut self, command: ::vim::Command, cx: &mut Context<Self>) {
        let Some(cells) = self.cell_block() else {
            return;
        };
        let spans = self.table_spans(&cells.table);
        let (anchor, mut head) = match command {
            ::vim::Command::Move { motion, count } => {
                (cells.anchor, cells.destination(&spans, motion, count))
            }
            ::vim::Command::SwapEnds => (cells.head, cells.anchor),
            _ => return,
        };
        let snapshot = self.buffer.snapshot();
        // Do not materialize missing cells on short Markdown rows.
        let Some(row) = cells.table.cells(&snapshot, head.row) else {
            return;
        };
        head.column = head.column.min(row.len().saturating_sub(1));
        if head == cells.head && anchor == cells.anchor {
            return;
        }
        let (owner_row, owner_col) = spans.get(head.row, head.column).owner();
        let owner = if owner_row == head.row {
            Some(row)
        } else {
            cells.table.cells(&snapshot, owner_row)
        };
        let Some(cell) = owner.as_ref().and_then(|row| row.get(owner_col)) else {
            return;
        };
        let caret = self.vim_normal_at(snapshot.rope.byte_to_char(cell.bytes.start));
        let next = CellSelection::new(&cells.table, &spans, anchor, head);
        self.install_cell_block(next, caret);
        self.cursor_set_changed(true, cx);
    }
}

#[cfg(test)]
mod tests {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};
    use gpui::{MouseButton, TestAppContext, point, px, size};

    const TABLE: &str = "| A | B | C |\n| --- | --- | --- |\n| 甲<br/>乙 | x | 1 |\n| 丙 | y | 2 |\n| 丁 | z | 3 |\n";

    #[gpui::test]
    fn cell_drag_does_not_rewrap_text_under_the_pointer(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "| A | B | C |\n| --- | --- | --- |\n| 甲 | 北京上海广州深圳 | 1 |\n| 乙 | [上海](https://example.org/data/area/shanghai) | 2 |\n| 丙 | **杭州** | 3 |\n";
        for mode in [None, Some(Mode::Normal), Some(Mode::Insert)] {
            let (editor, visual) = focused_editor(cx, source, |e| e.vim.set_mode(mode));
            visual.simulate_resize(size(px(900.), px(600.)));
            let geometry = |e: &crate::Editor| {
                e.painted
                    .iter()
                    .filter(|p| p.table.is_some())
                    .map(|p| (p.bounds, p.projection.rich.text.clone()))
                    .collect::<Vec<_>>()
            };
            let before = editor.read_with(visual, |e, _| geometry(e));
            let at = |text: &str, dx| {
                let bounds = before.iter().find(|(_, s)| s == text).unwrap().0;
                point(bounds.left() + px(dx), bounds.center().y)
            };
            let start = at("A", 20.);
            let link = at("上海", 16.);
            visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
            for (target, row) in [
                (at("北京上海广州深圳", 3.), 2),
                (at("北京上海广州深圳", 24.), 2),
                (link, 3),
                (at("杭州", 18.), 4),
                (link, 3),
            ] {
                visual.simulate_mouse_move(target, MouseButton::Left, Default::default());
                editor.read_with(visual, |e, _| {
                    assert_eq!(geometry(e), before, "drag {mode:?} row {row}");
                    let rect = e.selected_table_cells().unwrap().rect;
                    assert_eq!((rect.bottom, rect.right), (row, 1));
                    let cell = e.cell_at(e.cursor).unwrap().1;
                    assert_eq!((cell.row, cell.column), (row, 1));
                    assert!(e.buffer.rope().char_to_byte(e.cursor) >= cell.bytes.start);
                });
            }
            visual.simulate_mouse_up(link, MouseButton::Left, Default::default());
            editor.read_with(visual, |e, _| {
                assert_eq!(geometry(e), before, "release {mode:?}");
                assert_eq!(e.buffer.rope().to_string(), source);
            });
            // Starting another selection must not expand the old head's link.
            let restart = at("杭州", 18.);
            visual.simulate_mouse_down(restart, MouseButton::Left, Default::default());
            editor.read_with(visual, |e, _| {
                assert_eq!(geometry(e), before, "restart {mode:?}")
            });
            visual.simulate_mouse_up(restart, MouseButton::Left, Default::default());
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn starting_a_drag_on_a_link_defers_reveal_until_a_click(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "| A | B |\n| --- | --- |\n| [link](https://example.org/very/long/link) | x |\n| y | z |\n";
        let (editor, visual) = focused_editor(cx, source, |_| {});
        visual.simulate_resize(size(px(900.), px(600.)));
        let [start, end] = editor.read_with(visual, |e, _| {
            ["link", "z"].map(|s| {
                e.painted
                    .iter()
                    .find(|p| p.projection.rich.text == s)
                    .unwrap()
                    .bounds
                    .center()
            })
        });
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        editor.read_with(visual, |e, _| {
            assert_eq!(e.hit_row(end).unwrap().projection.rich.text, "z")
        });
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        editor.read_with(visual, |e, _| {
            assert_eq!(e.selected_table_cells().unwrap().rect.bottom, 3)
        });
        visual.simulate_click(start, Default::default());
        editor.read_with(visual, |e, _| {
            assert!(e.selected_table_cells().is_none());
            assert!(
                e.hit_row(start)
                    .unwrap()
                    .projection
                    .rich
                    .text
                    .contains("https://")
            );
        });
    }

    #[gpui::test]
    fn cell_block_merges_only_the_selected_column_then_splits_and_undoes(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, TABLE, |e| e.vim.set_mode(Some(Mode::Normal)));
        visual.simulate_resize(size(px(900.), px(600.)));
        visual.simulate_keystrokes("ctrl-home j ctrl-q tab");
        visual.update(|window, cx| {
            let e = editor.read(cx);
            assert!(e.status_summary().contains("VISUAL BLOCK · CELL · 1×1"));
            assert!(e.cursor_targets.focused(window).unwrap().position.is_none());
        });
        visual.simulate_keystrokes("j");
        editor.read_with(visual, |e, _| {
            let table = e.table_at(0).unwrap();
            assert!(e.status_summary().contains("CELL · 2×1"));
            assert!(e.table_cell_selected(&table, 2, 0));
            assert!(e.table_cell_selected(&table, 3, 0));
            assert!(!e.table_cell_selected(&table, 2, 1));
            assert!(e.selection().is_empty());
            assert!(!e.has_multi_cursor());
        });
        visual.simulate_keystrokes("m");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.vim.mode(), Some(Mode::Normal));
            assert!(
                e.buffer
                    .rope()
                    .to_string()
                    .contains("| 甲<br/>乙<br/>丙 | x | 1 |\n| ^ | y | 2 |")
            );
        });
        visual.simulate_keystrokes("ctrl-q tab s");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.vim.mode(), Some(Mode::Normal));
            assert!(
                e.buffer
                    .rope()
                    .to_string()
                    .contains("| 甲<br/>乙<br/>丙 | x | 1 |\n|  | y | 2 |")
            );
        });
        visual.simulate_keystrokes("u u");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), TABLE)
        });
    }

    #[gpui::test]
    fn counted_cell_motions_stay_inside_the_table_and_yank_a_grid(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = format!("{TABLE}\nAfter");
        let (editor, visual) = focused_editor(cx, &source, |e| e.vim.set_mode(Some(Mode::Normal)));
        visual.simulate_resize(size(px(900.), px(600.)));
        for (keys, dimensions, head) in [
            ("ctrl-home ctrl-q tab 2 j 2 l", "3×3", (3, 2)),
            ("o", "3×3", (0, 0)),
            ("up left", "3×3", (0, 0)),
            ("shift-g $", "2×1", (4, 2)),
            ("9 j 9 l", "2×1", (4, 2)),
            ("g g 0", "3×3", (0, 0)),
            ("down right", "2×2", (2, 1)),
        ] {
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |e, _| {
                assert!(
                    e.status_summary().contains(dimensions),
                    "{keys}: {}",
                    e.status_summary()
                );
                let cell = e.cell_at(e.cursor).unwrap().1;
                assert_eq!((cell.row, cell.column), head, "{keys}");
            });
        }
        visual.simulate_keystrokes("d x p y");
        editor.read_with(visual, |e, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "x\t1\r\ny\t2"
            );
            assert_eq!(e.vim.mode(), Some(Mode::Normal));
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }

    #[gpui::test]
    fn tab_toggles_granularity_only_in_rendered_tables(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (source, source_mode) in [(TABLE, false), (TABLE, true), ("hello", false)] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.vim.set_mode(Some(Mode::Normal));
                e.source_mode = source_mode;
                e.cursor = source.find('A').unwrap_or(0);
                e.anchor = e.cursor;
            });
            visual.simulate_resize(size(px(900.), px(600.)));
            visual.simulate_keystrokes("ctrl-q tab");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.cell_block().is_some(), source == TABLE && !source_mode);
            });
            visual.simulate_keystrokes("tab");
            editor.read_with(visual, |e, _| {
                assert!(e.visual_block().is_some());
                assert!(e.cell_block().is_none());
                assert_eq!(e.buffer.rope().to_string(), source);
            });
            visual.simulate_keystrokes("tab ctrl-q");
            editor.read_with(visual, |e, _| assert_eq!(e.vim.mode(), Some(Mode::Normal)));
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn cell_movement_skips_spans_and_shrinks_on_reversal(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "| A | B | C |\n| --- | --- | --- |\n| > | merged | x |\n| ^ | ^ | y |\n| d | e | f |\n";
        let (editor, visual) = focused_editor(cx, source, |e| e.vim.set_mode(Some(Mode::Normal)));
        visual.simulate_resize(size(px(900.), px(600.)));
        for (keys, dimensions) in [
            ("ctrl-home tab ctrl-q tab j", "3×2"),
            ("j", "4×2"),
            ("2 k", "1×1"),
            // The path from B1 to C2 touches the merged A2:B3.
            ("j l", "3×3"),
        ] {
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |e, _| {
                assert!(
                    e.status_summary().contains(dimensions),
                    "{keys}: {}",
                    e.status_summary()
                )
            });
        }
        visual.simulate_keystrokes("escape");
        editor.read_with(visual, |e, _| {
            let head = e.cell_at(e.cursor).unwrap().1;
            assert_eq!((head.row, head.column), (2, 2));
            assert_eq!(e.vim.mode(), Some(Mode::Normal));
            assert!(e.selected_table_cells().is_none());
        });
    }

    #[gpui::test]
    fn mouse_rectangle_can_be_extended_with_vim_keys(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, TABLE, |e| e.vim.set_mode(Some(Mode::Normal)));
        visual.simulate_resize(size(px(900.), px(600.)));
        let [start, end] = editor.read_with(visual, |e, _| {
            ["x", "1"].map(|s| {
                e.painted
                    .iter()
                    .find(|p| p.projection.rich.text == s)
                    .unwrap()
                    .bounds
                    .center()
            })
        });
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        editor.read_with(visual, |e, _| {
            assert!(e.status_summary().contains("CELL · 1×2"))
        });
        visual.simulate_keystrokes("j y");
        editor.read_with(visual, |e, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "x\t1\r\ny\t2"
            );
            assert_eq!(e.vim.mode(), Some(Mode::Normal));
        });
    }
}
