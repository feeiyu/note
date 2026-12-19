//! Workspace history owns the points. An editor only tracks their source
//! offsets while they are alive, without retaining buffers or undo snapshots.
use super::*;
use std::{
    cell::Cell,
    rc::{Rc, Weak},
};

const MIN_NAVIGATION_ROWS: usize = 10;

#[derive(Clone)]
pub struct NavigationPoint(Rc<Anchors>);

struct Anchors {
    cursor: Cell<usize>,
    top: Cell<usize>,
    offset: f32,
    row: Cell<usize>,
}

impl NavigationPoint {
    pub fn row(&self) -> usize {
        self.0.row.get()
    }

    fn cursor(&self, rope: &Rope) -> usize {
        rope.byte_to_char(self.0.cursor.get().min(rope.len_bytes()))
    }
}

// Loading a file and resolving its outline are asynchronous. Only the
// latest requested destination should win, regardless of its origin.
pub(super) enum Pending {
    History(NavigationPoint),
    Search { line: usize, columns: Range<usize> },
    Heading { heading: String, record: bool },
}

#[derive(Default)]
pub(super) struct Navigation {
    points: Vec<Weak<Anchors>>,
    pub(super) pending: Option<Pending>,
}

impl Editor {
    pub(super) fn apply_pending_navigation(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        match self.navigation.pending.take() {
            Some(Pending::History(point)) => self.navigate_to(point, cx),
            Some(Pending::Search { line, columns }) => {
                self.reveal_search_result(line, columns, false, cx)
            }
            Some(Pending::Heading { heading, record }) => {
                self.reveal_link_heading(heading, record, cx)
            }
            None => {}
        }
    }

    pub fn navigation_point(&mut self) -> Option<NavigationPoint> {
        // Until the target resolves, revisiting the tab should let it finish
        // navigating instead of restoring the temporary cursor at the top.
        if self.loading || self.navigation.pending.is_some() {
            return match &self.navigation.pending {
                Some(Pending::History(point)) => Some(point.clone()),
                _ => None,
            };
        }
        Some(self.point_at(self.cursor, self.recovery_scroll()))
    }

    /// Reattach a saved location when a closed document is reopened.
    pub fn track_navigation_point(&mut self, point: &NavigationPoint) {
        self.navigation.points.push(Rc::downgrade(&point.0));
    }

    fn point_at(&mut self, cursor: usize, scroll: ScrollPosition) -> NavigationPoint {
        let rope = self.buffer.rope();
        let top = rope.line_to_char(scroll.row.min(rope.len_lines() - 1));
        let point = Rc::new(Anchors {
            cursor: Cell::new(rope.char_to_byte(cursor)),
            top: Cell::new(rope.char_to_byte((top + scroll.column).min(rope.len_chars()))),
            offset: scroll.offset,
            row: Cell::new(rope.char_to_line(cursor)),
        });
        self.navigation.points.retain(|p| p.strong_count() != 0);
        self.navigation.points.push(Rc::downgrade(&point));
        NavigationPoint(point)
    }

    pub(super) fn record_navigation(
        &mut self,
        old: usize,
        scroll: ScrollPosition,
        explicit: bool,
        cx: &mut Context<Self>,
    ) {
        if old == self.cursor || self.loading || self.embedded.is_some() {
            return;
        }
        let rope = self.buffer.rope();
        let delta = rope
            .char_to_line(old)
            .abs_diff(rope.char_to_line(self.cursor));
        if delta != 0 && (explicit || delta >= MIN_NAVIGATION_ROWS) {
            cx.emit(EditorEvent::Navigation(self.point_at(old, scroll)));
        }
    }

    pub(super) fn rebase_navigation(
        &mut self,
        edits: impl Clone + Iterator<Item = text::EditSpan>,
    ) {
        let rope = self.buffer.rope();
        self.navigation.points.retain(|weak| {
            let Some(point) = weak.upgrade() else {
                return false;
            };
            let mut update_row = false;
            for edit in edits.clone() {
                update_row |= edit.start_byte <= point.cursor.get();
                for anchor in [&point.cursor, &point.top] {
                    let byte = anchor.get();
                    if byte >= edit.old_end_byte {
                        anchor.set(edit.new_end_byte + (byte - edit.old_end_byte));
                    } else if byte > edit.start_byte {
                        anchor.set(edit.start_byte);
                    }
                }
            }
            if update_row {
                point
                    .row
                    .set(rope.byte_to_line(point.cursor.get().min(rope.len_bytes())));
            }
            true
        });
    }

    pub fn at_navigation_point(&self, point: &NavigationPoint) -> bool {
        !self.loading && point.cursor(self.buffer.rope()) == self.cursor
    }

    pub(super) fn begin_navigation(&mut self, cx: &mut Context<Self>) {
        self.finish_lines(cx);
        self.navigation.pending = None;
    }

    pub fn navigate_to(&mut self, point: NavigationPoint, cx: &mut Context<Self>) {
        self.begin_navigation(cx);
        if self.loading {
            self.navigation.pending = Some(Pending::History(point));
            return;
        }
        self.finish_vim_change();
        self.code_language = None;
        let rope = self.buffer.rope();
        let cursor = point.cursor(rope);
        let top = point.0.top.get().min(rope.len_bytes());
        let row = rope.byte_to_line(top);
        let scroll = ScrollPosition {
            row,
            column: rope.byte_to_char(top) - rope.line_to_char(row),
            offset: point.0.offset,
        };
        let cursor = self.cursor_destination(self.cursor, cursor, false);
        let cursor = if self.vim.accepts_text() {
            cursor
        } else {
            self.vim_normal_at(cursor)
        };
        self.reveal_document_selection(cursor..cursor, cx);
        // In typewriter mode the layout centers the destination caret.
        // Restoring a saved viewport would cancel that reveal.
        if !self.writing_enabled(WritingMode::Typewriter) {
            self.restore_scroll(scroll, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, ScrollPosition, WritingMode};
    use gpui::AppContext;

    #[gpui::test]
    fn immersive_history_recenters_the_first_line(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) =
            crate::basic_shortcut_tests::focused_editor(cx, &"line\n".repeat(80), |e| {
                e.toggle_writing(WritingMode::Immersive);
            });
        visual.simulate_resize(gpui::size(gpui::px(600.), gpui::px(420.)));
        let origin = editor.update(visual, |e, _| e.navigation_point().unwrap());
        visual.simulate_keystrokes("ctrl-end");
        editor.update(visual, |e, cx| e.navigate_to(origin, cx));
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            assert_eq!(e.cursor, 0);
            assert!(e.top_offset < 0.);
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn navigation_anchors_survive_unicode_edits_undo_and_redo(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let editor = cx.new(|cx| Editor::with_contents(None, "αβ\nline\n位置", cx));
        editor.update(cx, |e, cx| {
            e.restore_view(9, 9, true, cx);
            e.restore_scroll(
                ScrollPosition {
                    row: 1,
                    column: 0,
                    offset: 3.,
                },
                cx,
            );
            let point = e.navigation_point().unwrap();
            e.replace(0..0, "前\n", cx);
            assert_eq!(point.row(), 3);
            assert!(e.history_step(false, false, cx));
            assert_eq!(point.row(), 2);
            assert!(e.history_step(true, false, cx));
            e.navigate_to(point, cx);
            assert_eq!((e.cursor, e.anchor), (11, 11));
            assert_eq!((e.top, e.column, e.top_offset), (2, 0, 3.));
        });
    }
}
