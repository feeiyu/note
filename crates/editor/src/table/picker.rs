//! Size selection is a draft. Only confirmation edits the Markdown buffer.
use super::*;
use gpui::prelude::*;
use std::ops::RangeInclusive;

const GRID_ROWS: usize = 8;
const GRID_COLUMNS: usize = 10;
const CELL: f32 = 24.;
const CONTROLS_HEIGHT: f32 = 26.;
const GAP: f32 = 6.;

pub(crate) struct Picker {
    rows: Entity<TextInput>,
    columns: Entity<TextInput>,
    group: FocusHandle,
    focus_out: Option<Subscription>,
    _changes: [Subscription; 2],
}

fn dimension(input: &TextInput, allowed: RangeInclusive<usize>) -> Option<usize> {
    let text = input.text.to_string();
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|n| allowed.contains(n))
}

impl Picker {
    fn dimensions(&self, cx: &App) -> (Option<usize>, Option<usize>) {
        (
            dimension(self.rows.read(cx), INSERT_ROWS),
            dimension(self.columns.read(cx), INSERT_COLUMNS),
        )
    }

    fn preview(&self, rows: usize, columns: usize, cx: &mut App) {
        if self.dimensions(cx) == (Some(rows), Some(columns)) {
            return;
        }
        for (field, value) in [(&self.rows, rows), (&self.columns, columns)] {
            field.update(cx, |input, cx| input.set(&value.to_string(), cx));
        }
    }
}

impl Editor {
    pub(crate) fn open_table_picker(&mut self, cx: &mut Context<Self>) {
        if !self.can_edit_document() || self.code_language.is_some() {
            return;
        }
        self.cancel_table_pointer();
        let field = |initial: &str, cx: &mut Context<Self>| {
            let field = cx.new(|cx| TextInput::standalone("", cx).centered(13.));
            field.update(cx, |input, cx| input.set(initial, cx));
            field
        };
        let rows = field("3", cx);
        let columns = field("4", cx);
        let changes = [&rows, &columns].map(|field| {
            let mut revision = field.read(cx).revision();
            cx.observe(field, move |_, field, cx| {
                let current = field.read(cx).revision();
                if current != revision {
                    revision = current;
                    cx.notify();
                }
            })
        });
        self.table_picker = Some(Picker {
            rows,
            columns,
            group: cx.focus_handle(),
            focus_out: None,
            _changes: changes,
        });
        self.reveal_cursor();
    }

    // Commands (including palette actions) have no Window. Take focus once,
    // before the editor builds its document shortcut context for this frame.
    pub(crate) fn focus_table_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.table_picker
            && picker.focus_out.is_none()
        {
            picker.focus_out = Some(cx.on_focus_out(&picker.group, window, |editor, _, _, cx| {
                editor.table_picker = None;
                cx.notify();
            }));
            window.focus(&picker.rows.read(cx).focus.clone(), cx);
        }
    }

    fn close_table_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.table_picker = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn confirm_table_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &self.table_picker else {
            return;
        };
        let (rows, columns) = picker.dimensions(cx);
        if let (Some(rows), Some(columns)) = (rows, columns) {
            self.close_table_picker(window, cx);
            self.insert_table(rows, columns, cx);
        } else {
            let invalid = if rows.is_none() {
                &picker.rows
            } else {
                &picker.columns
            };
            window.focus(&invalid.read(cx).focus.clone(), cx);
            invalid.update(cx, TextInput::select_all);
        }
    }

    pub(crate) fn table_picker_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if key.modifiers.control || key.modifiers.platform || key.modifiers.alt {
            return;
        }
        match key.key.as_str() {
            "tab" => {
                let Some(picker) = &self.table_picker else {
                    return;
                };
                let next = if picker.rows.read(cx).focus.is_focused(window) {
                    &picker.columns
                } else {
                    &picker.rows
                };
                window.focus(&next.read(cx).focus.clone(), cx);
                next.update(cx, TextInput::select_all);
            }
            "enter" => self.confirm_table_picker(window, cx),
            "escape" => self.close_table_picker(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    // Use the current visual line, even on the first frame after a resize.
    // The deferred draw stays in the editor's key dispatch tree and, for
    // embedded Markdown, can extend beyond the paper but not the canvas pane.
    pub(crate) fn prepaint_table_picker(
        &self,
        painted: &[surface::PaintedRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &self.table_picker else {
            return;
        };
        let Some(pane) = self.popup_bounds() else {
            return;
        };
        let byte = self.buffer.rope().char_to_byte(self.cursor);
        let (caret, height) = painted
            .iter()
            .rev()
            .find(|row| row.contains(byte))
            .map(|row| (self.caret_position(row, byte), px(row.layout.line_height())))
            .unwrap_or((pane.origin, px(0.)));
        let content = size(
            ui::scaled(CELL * GRID_COLUMNS as f32, cx),
            ui::scaled(CONTROLS_HEIGHT + GAP + CELL * GRID_ROWS as f32, cx),
        );
        let bounds = interaction::toolbar_placement(pane, caret, height, ui::scale(cx), content)
            .unwrap_or_else(|| {
                Bounds::new(
                    pane.origin,
                    size(
                        content.width.min(pane.size.width),
                        content.height.min(pane.size.height),
                    ),
                )
            });
        let (rows, columns) = picker.dimensions(cx);
        let theme = theme::theme(cx);
        let mut panel = div()
            .id("table-picker")
            .debug_selector(|| "table-picker".into())
            .track_focus(&picker.group)
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .gap(ui::u(GAP))
            .p(ui::u(6.))
            .bg(rgb(theme.menu))
            .border_1()
            .border_color(rgb(theme.border))
            .rounded_md()
            .shadow_md()
            .occlude()
            .cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                w.prevent_default();
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|editor, _, window, cx| {
                editor.close_table_picker(window, cx);
            }))
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(picker.controls(rows.is_some(), columns.is_some(), &theme, window, cx))
            .child(Picker::grid(rows.zip(columns), &theme, cx))
            .into_any_element();
        panel.layout_as_root(bounds.size.into(), window, cx);
        window.defer_draw(panel, bounds.origin, 0, Some(ContentMask { bounds: pane }));
    }
}

impl Picker {
    fn controls(
        &self,
        rows_valid: bool,
        columns_valid: bool,
        theme: &theme::Theme,
        window: &Window,
        cx: &Context<Editor>,
    ) -> Div {
        let field = |id: &'static str, input: &Entity<TextInput>, valid: bool| {
            let focus = input.read(cx).focus.clone();
            let border = if !valid {
                theme.caution
            } else if focus.is_focused(window) {
                theme.accent
            } else {
                theme.border
            };
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .px(ui::u(3.))
                .bg(rgb(theme.background))
                .rounded(ui::u(4.))
                .border_1()
                .border_color(rgb(border))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| focus.focus(w, cx))
                .child(input.clone())
        };
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .h_full()
                .line_height(ui::u(CONTROLS_HEIGHT))
                .rounded(ui::u(4.))
                .child(ui::menu_label(label))
        };
        let valid = rows_valid && columns_valid;
        div()
            .flex()
            .flex_none()
            .h(ui::u(CONTROLS_HEIGHT))
            .items_center()
            .gap(ui::u(4.))
            .text_size(ui::u(12.))
            .child(field("table-rows", &self.rows, rows_valid))
            .child(div().text_color(rgb(theme.muted)).child("×"))
            .child(field("table-columns", &self.columns, columns_valid))
            .child(
                button("table-cancel", i18n::t!("common.cancel"))
                    .px(ui::u(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(theme.hover)))
                    .on_click(cx.listener(|editor, _, window, cx| {
                        editor.close_table_picker(window, cx);
                        cx.stop_propagation();
                    })),
            )
            .child(
                button("table-insert", i18n::t!("editor.insert"))
                    .px(ui::u(8.))
                    .bg(rgb(theme.menu_selected))
                    .when(!valid, |button| button.opacity(0.45))
                    .when(valid, |button| {
                        button
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(theme.hover)))
                            .on_click(cx.listener(|editor, _, window, cx| {
                                editor.confirm_table_picker(window, cx);
                                cx.stop_propagation();
                            }))
                    }),
            )
    }

    fn grid(selected: Option<(usize, usize)>, theme: &theme::Theme, cx: &Context<Editor>) -> Div {
        let (rows, columns) = selected.unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .children((1..=GRID_ROWS).map(|row| {
                div()
                    .flex()
                    .h(ui::u(CELL))
                    .children((1..=GRID_COLUMNS).map(|column| {
                        let selected = row <= rows && column <= columns;
                        // Even a click on the header must include one body row.
                        let count = row.max(*INSERT_ROWS.start());
                        div()
                            .id(("table-cell", (row - 1) * GRID_COLUMNS + column))
                            .debug_selector(move || format!("table-cell-{row}-{column}"))
                            .flex_1()
                            .h_full()
                            .p(ui::u(1.5))
                            .cursor_pointer()
                            .child(
                                div()
                                    .size_full()
                                    .border_1()
                                    .rounded(ui::u(2.))
                                    .border_color(rgb(if selected {
                                        theme.accent
                                    } else {
                                        theme.border
                                    }))
                                    .bg(rgb(if selected {
                                        theme.menu_selected
                                    } else {
                                        theme.background
                                    })),
                            )
                            .on_mouse_move(cx.listener(move |editor, _, _, cx| {
                                if let Some(picker) = &editor.table_picker {
                                    picker.preview(count, column, cx);
                                }
                            }))
                            .on_click(cx.listener(move |editor, _, window, cx| {
                                if let Some(picker) = &editor.table_picker {
                                    picker.preview(count, column, cx);
                                    editor.confirm_table_picker(window, cx);
                                }
                                cx.stop_propagation();
                            }))
                    }))
            }))
    }
}

#[cfg(test)]
mod tests {
    use crate::basic_shortcut_tests::focused_editor;
    use gpui::{MouseButton, TestAppContext, point, px, size};

    #[gpui::test]
    fn table_picker_has_one_compact_row_and_inserts_three_by_four(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "", |_| {});
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.simulate_keystrokes("ctrl-t");
        let panel = visual.debug_bounds("table-picker").unwrap();
        let [rows, columns, cancel, insert] = [
            "table-rows",
            "table-columns",
            "table-cancel",
            "table-insert",
        ]
        .map(|id| visual.debug_bounds(id).unwrap());
        assert!((rows.size.width - columns.size.width).abs() <= px(1.));
        assert!((cancel.left() - columns.right() - px(4.)).abs() <= px(1.));
        for pair in [rows, columns, cancel, insert].windows(2) {
            assert_eq!(pair[0].center().y, pair[1].center().y);
            assert!(pair[0].right() <= pair[1].left());
        }
        assert!(insert.right() <= panel.right());
        assert!(visual.debug_bounds("table-cell-1-1").unwrap().top() >= rows.bottom());
        visual.simulate_keystrokes("enter");
        editor.read_with(visual, |e, _| {
            let table = e.table_at(0).unwrap();
            assert_eq!(table.lines.len() - 1, 3);
            assert_eq!(table.alignments.len(), 4);
        });
    }

    #[gpui::test]
    fn table_picker_validates_fields_before_one_undoable_edit(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let original = "文本\r\nnext";
            let (editor, visual) = focused_editor(cx, original, |e| e.source_mode = source_mode);
            visual.simulate_keystrokes("ctrl-home ctrl-t");
            visual.update(|window, cx| {
                let picker = editor.read(cx).table_picker.as_ref().unwrap();
                assert_eq!(picker.dimensions(cx), (Some(3), Some(4)));
                assert!(picker.rows.read(cx).focus.is_focused(window));
            });
            for input in ["1", "4096", "x", ""] {
                visual.simulate_keystrokes("ctrl-a backspace");
                visual.simulate_input(input);
                visual.simulate_keystrokes("enter");
                editor.read_with(visual, |e, cx| {
                    assert_eq!(e.table_picker.as_ref().unwrap().dimensions(cx).0, None);
                    assert_eq!(e.buffer.rope().to_string(), original);
                });
            }
            let insert = visual.debug_bounds("table-insert").unwrap();
            visual.simulate_click(insert.center(), Default::default());
            assert!(visual.debug_bounds("table-picker").is_some());
            visual.simulate_input("4095");
            visual.simulate_keystrokes("tab");
            visual.simulate_input("64");
            editor.read_with(visual, |e, cx| {
                assert_eq!(
                    e.table_picker.as_ref().unwrap().dimensions(cx),
                    (Some(4095), Some(64))
                );
            });
            visual.simulate_keystrokes("shift-tab");
            visual.simulate_input("3");
            visual.simulate_keystrokes("tab");
            for input in ["0", "65"] {
                visual.simulate_input(input);
                visual.simulate_keystrokes("enter");
                visual.update(|window, cx| {
                    let picker = editor.read(cx).table_picker.as_ref().unwrap();
                    assert!(picker.columns.read(cx).focus.is_focused(window));
                    assert_eq!(picker.dimensions(cx), (Some(3), None));
                });
            }
            visual.simulate_input("1");
            visual.simulate_keystrokes("enter");
            visual.update(|window, cx| {
                let e = editor.read(cx);
                assert!(e.table_picker.is_none());
                assert!(e.focus.is_focused(window));
                assert_eq!(
                    e.buffer.rope().to_string(),
                    "文本\r\n\r\n|  |\r\n| --- |\r\n|  |\r\n|  |\r\n\r\nnext"
                );
                assert!(e.selection().is_empty());
                if source_mode {
                    assert_eq!(e.cursor, 8);
                } else {
                    let (_, cell) = e.cell_at(e.cursor).unwrap();
                    assert_eq!((cell.row, cell.column), (2, 0));
                }
            });
            visual.simulate_keystrokes("ctrl-z");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), original)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn table_picker_toolbar_grid_previews_and_click_uses_its_own_size(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "", |_| {});
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.simulate_keystrokes("ctrl-m");
        let button = visual.debug_bounds("format-toolbar-editor.table").unwrap();
        visual.simulate_click(button.center(), Default::default());
        assert!(visual.debug_bounds("format-toolbar").is_none());
        for (selector, size) in [
            ("table-cell-1-1", (Some(2), Some(1))),
            ("table-cell-8-10", (Some(8), Some(10))),
        ] {
            let cell = visual.debug_bounds(selector).unwrap();
            visual.simulate_mouse_move(cell.center(), None, Default::default());
            editor.read_with(visual, |e, cx| {
                assert_eq!(e.table_picker.as_ref().unwrap().dimensions(cx), size);
                assert_eq!(e.buffer.rope().len_chars(), 0);
            });
        }
        let cell = visual.debug_bounds("table-cell-3-4").unwrap();
        visual.simulate_click(cell.center(), Default::default());
        assert!(visual.debug_bounds("table-picker").is_none());
        editor.read_with(visual, |e, _| {
            let row = "|  |  |  |  |\n";
            assert_eq!(
                e.buffer.rope().to_string(),
                format!("{row}| --- | --- | --- | --- |\n{row}{row}")
            );
        });
        visual.simulate_input("cell");
        editor.read_with(visual, |e, _| {
            let (_, first) = e.cell_at(e.cursor).unwrap();
            assert_eq!((first.row, first.column), (0, 0));
            assert_eq!(e.buffer.rope().byte_slice(first.bytes).to_string(), "cell");
        });
    }

    #[gpui::test]
    fn table_picker_context_menu_and_cancellation_stay_in_pane(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "content\n".repeat(60);
        let (editor, visual) = focused_editor(cx, &source, |_| {});
        visual.simulate_resize(size(px(800.), px(600.)));
        let origin = editor.read_with(visual, |e, _| e.painted[0].origin);
        let position = origin + point(px(4.), px(6.));
        visual.simulate_mouse_down(position, MouseButton::Right, Default::default());
        visual.simulate_mouse_up(position, MouseButton::Right, Default::default());
        visual.simulate_keystrokes("down down right enter");
        assert!(visual.debug_bounds("table-picker").unwrap().top() > position.y);
        visual.simulate_input("7");
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            let e = editor.read(cx);
            assert!(e.table_picker.is_none() && e.focus.is_focused(window));
            assert_eq!(e.buffer.rope().to_string(), source);
        });

        visual.simulate_keystrokes("ctrl-end cmd-t");
        visual.simulate_resize(size(px(320.), px(240.)));
        let pane = visual.debug_bounds("document-surface").unwrap();
        let panel = visual.debug_bounds("table-picker").unwrap();
        assert!(panel.left() >= pane.left() && panel.right() <= pane.right());
        assert!(panel.top() >= pane.top() && panel.bottom() <= pane.bottom());
        let outside = pane.origin + point(px(2.), px(2.));
        assert!(!panel.contains(&outside));
        visual.simulate_click(outside, Default::default());
        visual.update(|window, cx| {
            let e = editor.read(cx);
            assert!(e.table_picker.is_none() && e.focus.is_focused(window));
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }
}
