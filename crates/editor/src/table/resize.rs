use super::*;

const EDGE_TOLERANCE: f32 = 4.;

#[derive(Clone, Copy, PartialEq)]
struct Edge {
    header: usize,
    end: usize,
    column: usize,
    columns: usize,
    width: Pixels,
}

#[derive(Clone, Copy)]
struct Drag {
    edge: Edge,
    start_x: Pixels,
    original: Option<Pixels>,
}

#[derive(Default)]
pub(crate) struct Resize {
    hover: Option<Edge>,
    delay: Option<Task<()>>,
    drag: Option<Drag>,
}

impl Resize {
    pub(crate) fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(crate) fn cancel_pointer(&mut self) {
        self.hover = None;
        self.delay = None;
        self.drag = None;
    }
}

impl Editor {
    pub(crate) fn cancel_table_pointer(&mut self) {
        self.table_interaction.cancel_pointer();
        self.table_resize.cancel_pointer();
        self.table_scroll.cancel_drag();
    }

    fn table_edge_at(&self, pointer: Point<Pixels>) -> Option<Edge> {
        let bounds = self.bounds?;
        if !bounds.contains(&pointer)
            || self.source_mode
            || !self.can_edit_document()
            || self.embedded_read_only()
            || self.context_menu.is_some()
            || self.table_picker.is_some()
            || self.scrollbar_drag.is_some()
            || self.table_scroll.cursor(pointer).is_some()
            || self.selection_drag.is_some()
            || self.table_interaction.is_dragging()
        {
            return None;
        }
        let viewport = self.table_viewport(bounds);
        self.painted.iter().find_map(|item| {
            let (table, column) = item.table.as_ref()?;
            let right = item.bounds.right();
            // The measured rows include clipped columns. Only an actual,
            // visible edge is draggable, never the clipping boundary itself.
            if pointer.y < item.bounds.top()
                || pointer.y >= item.bounds.bottom()
                || right <= viewport.left()
                || right > viewport.right() + px(0.01)
                || pointer.x < right - px(EDGE_TOLERANCE)
                || pointer.x > right + px(EDGE_TOLERANCE)
            {
                return None;
            }
            Some(Edge {
                header: table.lines.start,
                end: table.lines.end,
                column: item.merged.map_or(*column, |(rect, _)| rect.right),
                columns: table.alignments.len(),
                width: item
                    .merged
                    .map_or(item.bounds.size.width, |(_, width)| width),
            })
        })
    }

    pub(crate) fn table_resize_cursor(&self, pointer: Point<Pixels>) -> bool {
        self.table_resize.is_dragging() || self.table_edge_at(pointer).is_some()
    }

    pub(crate) fn hover_table_resize(
        &mut self,
        position: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) -> bool {
        let edge = position.and_then(|p| self.table_edge_at(p));
        if self.table_resize.hover != edge {
            self.table_resize.hover = edge;
            self.table_resize.delay = None;
            if edge.is_some() {
                self.table_interaction.clear_hover();
                self.table_resize.delay = Some(cx.spawn(async move |editor, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    editor
                        .update(cx, |editor, cx| {
                            editor.table_resize.delay = None;
                            cx.notify();
                        })
                        .ok();
                }));
            }
            cx.notify();
        }
        edge.is_some()
    }

    pub(crate) fn begin_table_resize(
        &mut self,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edge) = self.table_edge_at(event.position) else {
            return false;
        };
        self.table_interaction.cancel_pointer();
        self.caret_reveal = None;
        if event.click_count >= 2 {
            self.set_table_width(edge, None);
        } else {
            self.table_resize.drag = Some(Drag {
                edge,
                start_x: event.position.x,
                original: self
                    .table_views
                    .get(&edge.header)
                    .and_then(|view| view.width(edge.column)),
            });
        }
        cx.notify();
        true
    }

    pub(crate) fn update_table_resize(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(drag) = self.table_resize.drag else {
            return;
        };
        let width = (drag.edge.width + (x - drag.start_x)).max(px(MIN_COLUMN_WIDTH));
        // A click or dragging back to the starting point leaves auto sizing intact.
        let value = if width == drag.edge.width {
            drag.original
        } else {
            Some(width)
        };
        if self.set_table_width(drag.edge, value) {
            cx.notify();
        }
    }

    pub(crate) fn finish_table_resize(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.update_table_resize(position.x, cx);
        self.table_resize.cancel_pointer();
        self.table_scroll.hover(Some(position), cx);
        self.hover_table_resize(Some(position), cx);
        cx.notify();
    }

    fn set_table_width(&mut self, edge: Edge, value: Option<Pixels>) -> bool {
        let current = self
            .table_views
            .get(&edge.header)
            .and_then(|view| view.width(edge.column));
        if value == current {
            return false;
        }
        let view = self.table_views.entry(edge.header).or_default();
        view.widths.resize(edge.columns, None);
        view.widths[edge.column] = value;
        if view.widths.iter().all(Option::is_none) {
            view.widths.clear();
            if view.offset == px(0.) {
                self.table_views.remove(&edge.header);
            }
        }
        // Offscreen rows can also have cached wrap heights at the old width.
        self.scroll_heights.invalidate_range(edge.header..edge.end);
        self.scroll_heights.record(edge.header + 1, 0, 0., 1);
        self.painted.clear();
        true
    }

    pub(crate) fn paint_table_resize(
        &self,
        rows: &[surface::PaintedRow],
        viewport: Bounds<Pixels>,
        window: &mut Window,
        theme: &theme::Theme,
    ) {
        let edge = if let Some(drag) = self.table_resize.drag {
            window.set_window_cursor_style(CursorStyle::ResizeLeftRight);
            drag.edge
        } else if let Some(hover) = self
            .table_resize
            .hover
            .filter(|_| self.table_resize.delay.is_none())
        {
            hover
        } else {
            return;
        };
        for item in rows {
            if let Some((table, column)) = &item.table
                && table.lines.start == edge.header
                && item.merged.map_or(*column, |(rect, _)| rect.right) == edge.column
            {
                let line = Bounds::new(
                    point(item.bounds.right() - px(1.), item.bounds.top()),
                    size(px(2.), item.bounds.size.height),
                )
                .intersect(&viewport);
                if !line.is_empty() {
                    window.paint_quad(fill(line, rgb(theme.accent)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{EDGE_TOLERANCE, Editor};
    use gpui::{
        AppContext, Bounds, CursorStyle, IntoElement, MouseButton, MouseDownEvent, Pixels, Point,
        TestAppContext, point, px, size,
    };
    use language::TableAction;

    fn cell(editor: &Editor, row: usize, column: usize) -> Bounds<Pixels> {
        editor
            .painted
            .iter()
            .find(|item| item.row == row && item.table.as_ref().is_some_and(|(_, c)| *c == column))
            .unwrap()
            .bounds
    }

    fn edge(bounds: Bounds<Pixels>) -> Point<Pixels> {
        point(bounds.right(), bounds.center().y)
    }

    #[gpui::test]
    fn guide_waits_for_a_continuous_hover_but_drag_is_immediate(cx: &mut TestAppContext) {
        use std::time::Duration;
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            Editor::with_contents(None, "| A | B |\n| --- | --- |\n| X | Y |\n", cx)
        });
        visual.simulate_resize(size(px(900.), px(600.)));
        let first = editor.read_with(visual, |e, _| cell(e, 0, 0));
        visual.simulate_mouse_move(edge(first), None, Default::default());
        visual.executor().run_until_parked();
        visual.executor().advance_clock(Duration::from_millis(150));
        visual.simulate_mouse_move(first.center(), None, Default::default());
        visual.simulate_mouse_move(edge(first), None, Default::default());
        visual.executor().run_until_parked();
        visual.executor().advance_clock(Duration::from_millis(100));
        editor.read_with(visual, |e, _| assert!(e.table_resize.delay.is_some()));
        visual.executor().advance_clock(Duration::from_millis(100));
        editor.read_with(visual, |e, _| {
            assert!(e.table_resize.hover.is_some());
            assert!(e.table_resize.delay.is_none());
        });
        visual.simulate_mouse_move(first.center(), None, Default::default());
        visual.simulate_mouse_down(edge(first), MouseButton::Left, Default::default());
        editor.read_with(visual, |e, _| assert!(e.table_resize.is_dragging()));
    }

    #[gpui::test]
    fn table_resize_reflows_one_column_without_editing(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| s.table_vertical_borders = false);
            assert!(!settings::get(cx).table_vertical_borders);
        });
        let source = "| Name | Notes |\n| --- | --- |\n| A long description with many words that wrap when narrowed | A second long description that also shares the available width |\n";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.anchor = 2;
            editor.cursor = 5;
            editor.caret_reveal = None;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(700.)));
        let (first, second, outside) = editor.read_with(visual, |e, _| {
            let bounds = e.bounds.unwrap();
            (
                cell(e, 2, 0),
                cell(e, 2, 1),
                point(bounds.left() - px(10.), bounds.bottom() + px(10.)),
            )
        });
        for delta in [-5., -4., 4., 5.] {
            let p = edge(first) + point(px(delta), px(0.));
            visual.simulate_mouse_move(p, None, Default::default());
            editor.read_with(visual, |e, _| {
                let hit = delta.abs() <= EDGE_TOLERANCE;
                assert_eq!(e.surface_cursor(p) == CursorStyle::ResizeLeftRight, hit);
                assert_eq!(e.table_resize.hover.is_some(), hit);
            });
        }
        let start = edge(first) + point(px(4.), px(0.));
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(outside, MouseButton::Left, Default::default());
        let reset = editor.read_with(visual, |e, _| {
            assert!(e.table_resize.is_dragging());
            assert!(e.selection_drag.is_none() && !e.table_interaction.is_dragging());
            assert_eq!(e.surface_cursor(outside), CursorStyle::ResizeLeftRight);
            let narrow = cell(e, 2, 0);
            assert_eq!(narrow.size.width, px(80.));
            assert_eq!(cell(e, 0, 0).size.width, narrow.size.width);
            assert_eq!(cell(e, 2, 1).size.width, second.size.width);
            assert!(narrow.size.height > first.size.height);
            assert_eq!(e.scroll_heights.height(1), 0.);
            assert_eq!(
                e.scroll_heights.height(2),
                f64::from(f32::from(narrow.size.height))
            );
            edge(narrow)
        });
        visual.simulate_mouse_up(outside, MouseButton::Left, Default::default());
        editor.read_with(visual, |e, _| {
            assert!(!e.table_resize.is_dragging());
            assert_eq!((e.anchor, e.cursor), (2, 5));
        });
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: reset,
            click_count: 2,
            ..Default::default()
        });
        visual.simulate_mouse_up(reset, MouseButton::Left, Default::default());
        editor.update(visual, |e, cx| {
            assert_eq!(cell(e, 2, 0), first);
            assert_eq!(cell(e, 2, 1), second);
            assert_eq!((e.anchor, e.cursor), (2, 5));
            assert_eq!(e.buffer.rope().to_string(), source);
            assert!(!e.is_dirty());
            assert!(!e.history_step(false, false, cx));
        });
    }

    #[gpui::test]
    fn table_resize_last_edge_is_local_and_dismissal_cancels_capture(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "| A | B |\n| --- | --- |\n| a | b |\n\n| A | B |\n| --- | --- |\n| a | b |\n";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.simulate_resize(size(px(1000.), px(700.)));
        let last = editor.read_with(visual, |e, _| cell(e, 0, 1));
        let start = edge(last) + point(px(4.), px(0.));
        visual.simulate_click(start, Default::default());
        editor.read_with(visual, |e, _| {
            assert!(e.table_views.get(&0).is_none_or(|v| v.widths.is_empty()))
        });
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        let end = start + point(px(60.), px(0.));
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        editor.update(visual, |e, cx| {
            assert_eq!(cell(e, 0, 1).size.width, last.size.width + px(60.));
            assert_eq!(cell(e, 4, 1).size.width, last.size.width);
            assert!(e.table_resize.is_dragging());
            e.dismiss_popups(cx);
            assert!(!e.table_resize.is_dragging());
        });
        visual.simulate_mouse_move(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(start, MouseButton::Left, Default::default());
        editor.update(visual, |e, cx| {
            let width = last.size.width + px(60.);
            assert_eq!(cell(e, 0, 1).size.width, width);
            let index = source.find("b |").unwrap();
            e.replace(index..index + 1, "an ordinary edit", cx);
            assert_eq!(e.table_views[&0].widths, vec![None, Some(width)]);
        });
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(700.)), |_, _| {
            editor.clone().into_any_element()
        });
        let (start, clipped) = editor.read_with(visual, |e, _| {
            let start = edge(cell(e, 0, 1));
            assert_eq!(cell(e, 0, 1).size.width, last.size.width + px(60.));
            let viewport = e.table_viewport(e.bounds.unwrap());
            (start, point(viewport.right() + px(2.), start.y))
        });
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(clipped, MouseButton::Left, Default::default());
        editor.read_with(visual, |e, _| {
            assert_eq!(cell(e, 0, 1).right(), clipped.x);
            assert!(e.table_edge_at(clipped).is_none());
        });
        let other = visual.new(|cx| Editor::with_contents(None, source, cx));
        other.read_with(visual, |e, _| assert!(e.table_views.is_empty()));
    }

    #[gpui::test]
    fn table_actions_remap_manual_widths_and_keep_the_view(cx: &mut TestAppContext) {
        use TableAction::*;
        cx.update(theme::init);
        let source = "before\n\n| A | B | C |\n| --- | --- | --- |\n| a | b | c |\n| x | y | z |\n";
        let (a, b) = (Some(px(120.)), Some(px(180.)));
        for (action, expected) in [
            (InsertColumnBefore, vec![a, None, b, None]),
            (InsertColumn, vec![a, b, None, None]),
            (DuplicateColumn, vec![a, b, b, None]),
            (DeleteColumn, vec![a, None]),
            (MoveColumn(2), vec![a, None, b]),
            (MoveColumn(0), vec![b, a, None]),
            (MoveRow(5), vec![a, b, None]),
            (SortColumn { descending: true }, vec![a, b, None]),
        ] {
            for scroll_only in [false, true] {
                let editor = cx.new(|cx| Editor::with_contents(None, source, cx));
                editor.update(cx, |e, cx| {
                    let table = e.table_at(2).unwrap();
                    e.select_cell(&table, 4, 1, false, cx);
                    let view = e.table_views.entry(2).or_default();
                    view.offset = px(30.);
                    if !scroll_only {
                        view.widths = vec![a, b, None];
                    }
                    e.table_action(action, cx);
                    assert_ne!(e.buffer.rope().to_string(), source);
                    let view = &e.table_views[&2];
                    assert_eq!(view.offset, px(30.));
                    if scroll_only {
                        assert!(view.widths.is_empty());
                    } else {
                        assert_eq!(view.widths, expected);
                    }
                });
            }
        }
    }
}
