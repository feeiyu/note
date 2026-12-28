//! Per-document view state. Neither the buffer nor saved preferences change.
use super::*;
use crate::surface::PaintedRow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WritingMode {
    Focus,
    Typewriter,
    Immersive,
}

#[derive(Clone, Copy, Default)]
struct Modes {
    focus: bool,
    typewriter: bool,
}

#[derive(Default)]
pub(super) struct WritingState {
    current: Modes,
    before_immersive: Option<Modes>,
}

impl Editor {
    pub fn writing_enabled(&self, mode: WritingMode) -> bool {
        match mode {
            WritingMode::Focus => self.writing.current.focus,
            WritingMode::Typewriter => self.writing.current.typewriter,
            WritingMode::Immersive => self.writing.before_immersive.is_some(),
        }
    }

    pub(super) fn toggle_writing(&mut self, mode: WritingMode) {
        let current = &mut self.writing.current;
        match mode {
            WritingMode::Focus => current.focus = !current.focus,
            WritingMode::Typewriter => current.typewriter = !current.typewriter,
            WritingMode::Immersive => {
                if let Some(previous) = self.writing.before_immersive.take() {
                    *current = previous;
                } else {
                    self.writing.before_immersive = Some(*current);
                    *current = Modes {
                        focus: true,
                        typewriter: true,
                    };
                }
            }
        }
        // Disabling a mode while reading away from the caret must not
        // jump back to the insertion point.
        if mode != WritingMode::Focus && current.typewriter {
            self.pending_scroll = None;
            self.caret_reveal = Some(CaretReveal::KeepVisible {
                wrap_end: self.caret_reveal.is_some_and(CaretReveal::wrap_end),
            });
        }
    }

    // Group wrapped chunks and table cells by logical line. A collapsed
    // preview can also represent the caret on a hidden source line.
    fn focused_bands(&self, rows: &[PaintedRow]) -> Vec<Range<Pixels>> {
        let rope = self.buffer.rope();
        let selections: Vec<_> = if let Some(rows) = self.caret_rows() {
            std::iter::once(rows.start..=rows.end - 1).collect()
        } else {
            self.cursor_ranges()
                .map(|range| rope.char_to_line(range.start)..=rope.char_to_line(range.end))
                .collect()
        };
        let mut bands = Vec::new();
        for group in rows.chunk_by(|a, b| a.row == b.row) {
            let first = &group[0];
            if first.language.is_some() {
                continue;
            }
            let last = group.last().unwrap();
            let end = if first.is_preview() {
                rope.byte_to_line(first.source_end)
            } else {
                first.row
            };
            if selections
                .iter()
                .any(|lines| *lines.start() <= end && *lines.end() >= first.row)
            {
                bands.push(first.flow_top()..last.bounds.bottom());
            }
        }
        bands
    }

    // Tint the gaps between active lines after all text, gutters and media
    // have painted. Leave a manually scrolled viewport readable.
    pub(super) fn paint_focus(
        &self,
        rows: &[PaintedRow],
        bounds: Bounds<Pixels>,
        background: u32,
        window: &mut Window,
    ) {
        if !self.writing_enabled(WritingMode::Focus)
            || self.table_interaction.has_selection()
            || self.cell_block().is_some()
        {
            return;
        }
        let tint = Hsla::from(rgb(background)).opacity(0.62);
        let mut dim = |top: Pixels, bottom: Pixels| {
            if top < bottom {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.left(), top),
                        size(bounds.size.width, bottom - top),
                    ),
                    tint,
                ));
            }
        };
        let mut top = bounds.top();
        for band in self.focused_bands(rows) {
            if band.end <= bounds.top() || band.start >= bounds.bottom() {
                continue;
            }
            dim(top, band.start);
            top = top.max(band.end);
        }
        if top > bounds.top() {
            dim(top, bounds.bottom());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Command, Editor, WritingMode};
    use crate::basic_shortcut_tests::focused_editor;
    use gpui::{
        Bounds, Entity, MouseButton, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
        point, px, size,
    };

    fn assert_centered(editor: &Entity<Editor>, visual: &mut VisualTestContext) {
        visual.update(|window, cx| {
            let e = editor.read(cx);
            let target = e.cursor_targets.focused(window).unwrap();
            let caret = Bounds::new(target.position.unwrap(), target.viewport.caret_size);
            let delta = caret.center().y - e.bounds.unwrap().center().y;
            assert!(delta.abs() < px(1.), "cursor {} off by {delta:?}", e.cursor);
        });
    }

    #[gpui::test]
    fn typewriter_tracks_wrapped_caret_and_respects_manual_scroll(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = format!(
            "# 标题\n{}\n{}末行",
            "word ".repeat(100),
            "一行\n".repeat(80)
        );
        for source_mode in [false, true] {
            let (editor, visual) = focused_editor(cx, &source, |e| e.source_mode = source_mode);
            visual.simulate_resize(size(px(600.), px(420.)));
            editor.update(visual, |e, cx| {
                e.execute(Command::Writing(WritingMode::Typewriter), cx)
            });
            visual.run_until_parked();
            assert_centered(&editor, visual);
            let click = editor.read_with(visual, |e, _| {
                assert_eq!(e.recovery_scroll().offset, 0.);
                e.painted.iter().find(|r| r.row == 1).unwrap().origin + point(px(30.), px(60.))
            });
            visual.simulate_mouse_down(click, MouseButton::Left, Default::default());
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().char_to_line(e.cursor), 1);
                assert!(e.top_offset < 0.);
            });
            visual.simulate_mouse_up(click, MouseButton::Left, Default::default());
            assert_centered(&editor, visual);
            visual.simulate_input("写作");
            assert_centered(&editor, visual);
            visual.simulate_keystrokes("ctrl-end enter");
            assert_centered(&editor, visual);
            visual.simulate_resize(size(px(850.), px(560.)));
            assert_centered(&editor, visual);
            let position = visual.debug_bounds("document-surface").unwrap().center();
            visual.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(800.))),
                ..Default::default()
            });
            visual.run_until_parked();
            editor.read_with(visual, |e, _| {
                assert!(e.caret_reveal.is_none());
                assert!(e.painted.last().unwrap().row + 1 < e.buffer.rope().len_lines());
            });
            let reading = editor.read_with(visual, |e, _| e.recovery_scroll());
            editor.update(visual, |e, cx| {
                e.execute(Command::Writing(WritingMode::Typewriter), cx)
            });
            visual.run_until_parked();
            assert_eq!(
                editor.read_with(visual, |e, _| e.recovery_scroll()),
                reading
            );
            editor.update(visual, |e, cx| {
                e.execute(Command::Writing(WritingMode::Typewriter), cx)
            });
            visual.run_until_parked();
            assert_centered(&editor, visual);
            visual.simulate_input("继续");
            assert_centered(&editor, visual);
            visual.simulate_keystrokes("ctrl-home");
            editor.update(visual, |e, cx| {
                e.execute(Command::Writing(WritingMode::Typewriter), cx)
            });
            visual.run_until_parked();
            editor.read_with(visual, |e, _| {
                assert_eq!(e.top_offset, 0.);
                assert!(!e.writing_enabled(WritingMode::Typewriter));
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn focus_follows_multiline_selection_without_changing_text(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "开头\n正文\n末尾", |_| {});
        editor.update(visual, |e, cx| {
            e.execute(Command::Writing(WritingMode::Focus), cx)
        });
        visual.simulate_keystrokes("down");
        editor.read_with(visual, |e, _| {
            assert!(e.writing_enabled(WritingMode::Focus));
            assert!(!e.writing_enabled(WritingMode::Typewriter));
            let row = &e.painted[1];
            assert_eq!(
                e.focused_bands(&e.painted),
                vec![row.flow_top()..row.bounds.bottom()]
            );
        });
        visual.simulate_keystrokes("shift-down");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.focused_bands(&e.painted).len(), 2);
            assert!(!e.is_dirty());
        });
        visual.simulate_keystrokes("ctrl-home");
        editor.update(visual, |e, cx| {
            e.add_cursor(e.buffer.rope().line_to_char(2), cx)
        });
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            let bands = e.focused_bands(&e.painted);
            assert_eq!(bands.len(), 2);
            assert!(bands[0].end < bands[1].start);
        });
    }
}
