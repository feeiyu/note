//! Native selection motions. Each head moves against the same pre-move
//! document. Merging and primary cursor selection happen only at the end.
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Motion {
    Character,
    Word,
    Vertical,
    LineEdge,
    DocumentEdge,
}

impl Editor {
    pub(crate) fn multi_cursor_motion(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        use Motion::*;
        let modifiers = key.modifiers;
        let select = modifiers.shift;
        let command = modifiers.platform && !modifiers.control && !modifiers.alt;
        let plain = !modifiers.platform && !modifiers.control && !modifiers.alt;
        let motion = match key.key.as_str() {
            "left" | "right" if crate::input::word_modifier(key) => Word,
            "left" | "right" if command => LineEdge,
            "left" | "right" if plain => Character,
            "up" | "down" if command => DocumentEdge,
            "up" | "down" if plain => Vertical,
            "home" | "end" if plain => LineEdge,
            "home" | "end" if !modifiers.alt => DocumentEdge,
            _ => return false,
        };
        let forward = matches!(key.key.as_str(), "right" | "down" | "end");
        if motion == Character
            && !select
            && self.move_lines(
                if forward {
                    ::vim::Motion::Right
                } else {
                    ::vim::Motion::Left
                },
                1,
                cx,
            )
        {
            return true;
        }
        let rope = self.buffer.rope();
        let mut goals = std::mem::take(&mut self.multi_cursor.vertical_x);
        let endpoints = self
            .cursor_endpoints()
            .map(|mut e| {
                let row = rope.char_to_line(e.head);
                if motion != Vertical {
                    e.goal = None;
                }
                let position = match motion {
                    Character if !select && e.anchor != e.head => {
                        if forward {
                            e.head.max(e.anchor)
                        } else {
                            e.head.min(e.anchor)
                        }
                    }
                    Character => self
                        .media_preview_step_from(e.head, forward)
                        .unwrap_or_else(|| self.visual_step_from(e.head, forward)),
                    Word => self.word_position_from(e.head, forward),
                    Vertical => {
                        let mut x = goals.get(&e.id).copied();
                        e.goal.get_or_insert(e.head - rope.line_to_char(row));
                        let next =
                            self.vertical_position_from(e.head, forward, &mut e.goal, &mut x);
                        if let Some(x) = x {
                            goals.insert(e.id, x);
                        }
                        next.unwrap_or_else(|| {
                            if select {
                                self.visual_edge_from(e.head, row, forward)
                            } else {
                                e.head
                            }
                        })
                    }
                    LineEdge => self.visual_edge_from(e.head, row, forward),
                    DocumentEdge if forward => rope.len_chars(),
                    DocumentEdge => 0,
                };
                let at = grapheme_start(rope, self.cursor_destination(e.head, position, select));
                if self.editable_cursor_range(&(at..at)) {
                    e.head = at;
                }
                if !select {
                    e.anchor = e.head;
                }
                e
            })
            .collect();
        self.finish_vim_change();
        self.install_cursor_endpoints(endpoints);
        if motion == Vertical {
            self.multi_cursor.vertical_x = goals;
        }
        self.cursor_set_changed(true, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::Editor;
    use crate::basic_shortcut_tests::focused_editor;
    use gpui::{TestAppContext, px, size};

    fn endpoints(e: &Editor) -> Vec<(usize, usize)> {
        let mut cursors: Vec<_> = e.cursor_endpoints().map(|c| (c.anchor, c.head)).collect();
        cursors.sort_unstable();
        cursors
    }

    #[gpui::test]
    fn horizontal_extension_preserves_graphemes_and_reversed_anchors(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let (editor, visual) = focused_editor(cx, "ae\u{301}bc\r\nae\u{301}bc", |e| {
                e.source_mode = source_mode
            });
            visual.simulate_resize(size(px(900.), px(500.)));
            visual.simulate_keystrokes("alt-shift-down right");
            let ids = editor.read_with(visual, |e, _| {
                e.cursor_endpoints().map(|e| e.id).collect::<Vec<_>>()
            });
            for (keys, expected) in [
                ("shift-right", [(1, 3), (8, 10)]),
                ("shift-left shift-left", [(1, 0), (8, 7)]),
                ("shift-end", [(1, 5), (8, 12)]),
                ("left", [(1, 1), (8, 8)]),
                ("cmd-shift-right", [(1, 5), (8, 12)]),
                ("right", [(5, 5), (12, 12)]),
                ("shift-home", [(5, 0), (12, 7)]),
                ("cmd-left", [(0, 0), (7, 7)]),
            ] {
                visual.simulate_keystrokes(keys);
                editor.read_with(visual, |e, _| {
                    assert_eq!(endpoints(e), expected, "{keys}");
                    assert_eq!(e.cursor_endpoints().map(|e| e.id).collect::<Vec<_>>(), ids);
                });
            }
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn word_motions_and_replacement_undo_apply_to_all_ranges(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let modifier = if cfg!(target_os = "macos") {
            "alt"
        } else {
            "ctrl"
        };
        for source_mode in [false, true] {
            let source = "one two\none three";
            let (editor, visual) = focused_editor(cx, source, |e| e.source_mode = source_mode);
            visual.simulate_resize(size(px(900.), px(500.)));
            visual.simulate_keystrokes(&format!(
                "ctrl-d ctrl-d home {modifier}-right {modifier}-shift-right"
            ));
            editor.read_with(visual, |e, _| assert_eq!(endpoints(e), [(3, 7), (11, 17)]));
            visual.simulate_keystrokes(&format!("end {modifier}-shift-left"));
            editor.read_with(visual, |e, _| assert_eq!(endpoints(e), [(7, 4), (17, 12)]));
            visual.simulate_input("X");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), "one X\none X")
            });
            visual.simulate_keystrokes("ctrl-z");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source);
                assert_eq!(endpoints(e), [(7, 4), (17, 12)]);
            });
            visual.simulate_keystrokes("ctrl-shift-home");
            editor.read_with(visual, |e, _| assert_eq!(endpoints(e), [(17, 0)]));
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vertical_goals_survive_short_lines_and_shift_reversal(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [true, false] {
            let (editor, visual) = focused_editor(cx, "abcde\nx\nabcde\nabcde\nx\nabcde", |e| {
                e.source_mode = source_mode;
                e.install_cursor_endpoints(vec![
                    super::Endpoints::caret(3),
                    super::Endpoints::caret(18),
                ]);
            });
            visual.simulate_resize(size(px(900.), px(500.)));
            for (keys, expected) in [
                ("down", [(7, 7), (21, 21)]),
                ("down", [(11, 11), (26, 26)]),
                ("shift-up", [(11, 7), (26, 21)]),
                ("shift-up", [(11, 3), (26, 18)]),
                ("shift-down shift-down", [(11, 11), (26, 26)]),
                ("home up up", [(0, 0), (14, 14)]),
            ] {
                visual.simulate_keystrokes(keys);
                editor.read_with(visual, |e, _| assert_eq!(endpoints(e), expected, "{keys}"));
            }
            visual.update(|window, _| window.remove_window());
        }
    }
}
