//! Local, paint-only edit predictions. Nothing enters the buffer until acceptance.
use super::*;

impl Editor {
    pub(crate) fn math_prediction(&self, window: &Window, cx: &App) -> Option<String> {
        if !self.is_markdown()
            || !settings::get(cx).math_prediction.enabled
            || !window.is_window_active()
            || !self.focus.is_focused(window)
            || !self.vim.accepts_text()
            || !self.selection().is_empty()
            || self.marked.is_some()
            || self.loading
            || self.selection_drag.is_some()
            || self.toolbar_visible
            || self.context_menu.is_some()
            || self.code_language.is_some()
            || self.mermaid_inspector.is_some()
            || self.dismissed_math_prediction
                == Some((self.buffer.snapshot().revision, self.cursor))
        {
            return None;
        }
        let rope = self.buffer.rope();
        let row = rope.char_to_line(self.cursor);
        let rules = &settings::get(cx).unit_rules;
        // Whitespace does not end an expression: inspect the next token as
        // well as the immediate boundary, without crossing a source newline.
        let suffix = rope.slice(self.cursor..self.line_end(row));
        if !allows_prediction_after(suffix.chars())
            || crate::math_expression::starts_with_unit(suffix.chars(), rules)
        {
            return None;
        }
        // Read one extra character to detect truncated tokens at the boundary.
        let start = rope.line_to_char(row).max(self.cursor.saturating_sub(257));
        let source = rope.slice(start..self.cursor).to_string();
        // An arithmetic expression needs a numeric operand. Most caret lines
        // (including an empty line after paste) must not synchronously parse a
        // Markdown window on every scroll/paint just to return no prediction.
        if !source.bytes().any(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let snapshot = self.buffer.snapshot();
        if self.input_formula_at(&snapshot, row).is_some() {
            return None;
        }
        let block = self.edit_block_context(&snapshot, row);
        if block.unverified || block.fence.is_some() || block.table.is_some() {
            return None;
        }
        // Strip document structure only at the real start of a prose line.
        // Inside code, a leading minus is arithmetic, not a list marker.
        let content_start = if !block.in_fence && start == rope.line_to_char(row) {
            let prefix = language::BlockPrefix::parse(&source);
            if prefix.list.is_some() {
                prefix.content_start
            } else {
                0
            }
        } else {
            0
        };
        crate::math_expression::prediction(&source[content_start..], rules)
    }

    pub(crate) fn math_prediction_key(
        &mut self,
        key: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(key, "tab" | "escape") {
            return false;
        }
        let Some(text) = self.math_prediction(window, cx) else {
            return false;
        };
        if key == "escape" {
            self.dismissed_math_prediction = Some((self.buffer.snapshot().revision, self.cursor));
            cx.notify();
        } else {
            self.replace(self.cursor..self.cursor, &text, cx);
        }
        true
    }
}

fn allows_prediction_after(mut suffix: impl Iterator<Item = char>) -> bool {
    let Some(first) = suffix.next() else {
        return true;
    };
    if !first.is_whitespace() {
        return false;
    }
    // A following operand, operator, parenthesis or equals sign belongs to
    // the calculation, not trailing prose. Include common Unicode operators
    // even though the evaluator itself currently accepts ASCII arithmetic.
    !suffix
        .find(|ch| !ch.is_whitespace())
        .is_some_and(|ch| ch.is_numeric() || "+-*/().=^%×÷−＝".contains(ch))
}

#[cfg(test)]
fn prediction(line: &str) -> Option<String> {
    crate::math_expression::prediction(line, &settings::default_unit_rules())
}

#[cfg(test)]
mod tests {
    use super::{Editor, allows_prediction_after, prediction};
    use gpui::TestAppContext;

    #[test]
    fn trailing_expression_tokens_prevent_predictions() {
        for suffix in [
            " + 20",
            " - 20",
            " * 20",
            " / 20",
            " )",
            " (2)",
            " 20",
            " .5",
            " = ",
            " = 120",
            "\t  = 120",
            " × 20",
            " ÷ 20",
            " ＝120",
            "0",
            "+20",
            "=120",
        ] {
            assert!(!allows_prediction_after(suffix.chars()), "{suffix:?}");
        }
        for suffix in ["", " ", "\t ", " aa", " 中文"] {
            assert!(allows_prediction_after(suffix.chars()), "{suffix:?}");
        }
    }

    #[gpui::test]
    fn unit_predictions_follow_live_rules_and_accept_without_changing_prose(
        cx: &mut TestAppContext,
    ) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| settings::init_at(dir.path().join("settings.json"), cx));
        for source_mode in [false, true] {
            cx.update(|cx| settings::update(cx, |s| s.unit_rules = settings::default_unit_rules()));
            let source = "总计：10MB + 1GB + 1024B + 1024 aa";
            let cursor_byte = source.find(" aa").unwrap();
            let cursor = source[..cursor_byte].chars().count();
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, source, cx);
                editor.source_mode = source_mode;
                editor.cursor = cursor;
                editor.anchor = cursor;
                window.focus(&editor.focus, cx);
                editor
            });
            visual.update(|window, _| window.activate_window());
            visual.run_until_parked();
            visual.update(|window, cx| {
                assert_eq!(
                    editor.read(cx).math_prediction(window, cx).as_deref(),
                    Some(" = 1.01GB")
                );
                assert!(!editor.read(cx).is_dirty());
                settings::update(cx, |s| {
                    s.unit_rules[0].output_unit = settings::OutputUnit::Fixed { unit: "MB".into() };
                    s.unit_rules[0].max_decimal_places = 3;
                });
                assert_eq!(
                    editor.read(cx).math_prediction(window, cx).as_deref(),
                    Some(" = 1010.002MB")
                );
            });
            visual.simulate_keystrokes("tab");
            visual.update(|window, cx| {
                let mut expected = source.to_owned();
                expected.insert_str(cursor_byte, " = 1010.002MB");
                assert_eq!(editor.read(cx).buffer.rope().to_string(), expected);
                assert!(editor.read(cx).math_prediction(window, cx).is_none());
            });
            visual.simulate_keystrokes("ctrl-z");
            visual.update(|window, cx| {
                assert_eq!(editor.read(cx).buffer.rope().to_string(), source);
                window.remove_window();
            });
        }
    }

    #[gpui::test]
    fn best_fit_sequence_changes_apply_to_ghost_text_and_tab(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| {
                s.unit_rules[0].enabled = false;
                let mut custom = settings::default_unit_rules().remove(0);
                custom.builtin = None;
                custom.name = "custom capacity".into();
                s.unit_rules.push(custom);
            });
        });
        for source_mode in [false, true] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, "9MB * 10", cx);
                editor.source_mode = source_mode;
                editor.cursor = editor.buffer.rope().len_chars();
                editor.anchor = editor.cursor;
                window.focus(&editor.focus, cx);
                editor
            });
            visual.update(|window, _| window.activate_window());
            visual.run_until_parked();
            visual.update(|window, cx| {
                assert_eq!(
                    editor.read(cx).math_prediction(window, cx).as_deref(),
                    Some(" = 90MB")
                );
                settings::update(cx, |s| s.unit_rules[2].unit_sequences.clear());
                assert_eq!(
                    editor.read(cx).math_prediction(window, cx).as_deref(),
                    Some(" = 85.83MiB")
                );
                settings::update(cx, |s| {
                    s.unit_rules[2].unit_sequences =
                        settings::default_unit_rules().remove(0).unit_sequences
                });
                assert_eq!(
                    editor.read(cx).math_prediction(window, cx).as_deref(),
                    Some(" = 90MB")
                );
            });
            visual.simulate_keystrokes("tab");
            visual.update(|_, cx| {
                assert_eq!(editor.read(cx).buffer.rope().to_string(), "9MB * 10 = 90MB")
            });
            visual.simulate_keystrokes("ctrl-z");
            visual.update(|window, cx| {
                assert_eq!(editor.read(cx).buffer.rope().to_string(), "9MB * 10");
                window.remove_window();
            });
        }
    }

    #[gpui::test]
    fn units_do_not_enable_predictions_inside_expressions(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            for marked in [
                "10MB| + 1GB",
                "10MB + 1| GB",
                "10MB + 1G|B",
                "10MB + 1GB| = 1010MB",
                "10MB + 1GB |=",
                "10MB + 1GB = 1010MB|",
            ] {
                let cursor = marked.find('|').unwrap();
                let source = marked.replace('|', "");
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.source_mode = source_mode;
                    editor.cursor = cursor;
                    editor.anchor = cursor;
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.update(|window, _| window.activate_window());
                visual.run_until_parked();
                visual.update(|window, cx| {
                    assert!(
                        editor.read(cx).math_prediction(window, cx).is_none(),
                        "{marked}"
                    );
                    window.remove_window();
                });
            }
        }
    }

    #[gpui::test]
    fn expression_middle_and_existing_results_do_not_capture_tab(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            for marked in [
                "100 * 1I + 20",
                "100 * 1 + 20 I=",
                "100 * 1 + 20I = 120",
                "100 * 1 + 20I\t  = 120",
                "100 * 1I * 20",
                "100 * 1I / 20",
                "100 * 1I - 20",
                "100 * 1I0 + 20",
            ] {
                let cursor = marked.find('I').unwrap();
                let source = marked.replace('I', "");
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.source_mode = source_mode;
                    editor.cursor = cursor;
                    editor.anchor = cursor;
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.update(|window, _| window.activate_window());
                visual.run_until_parked();
                visual.update(|window, cx| {
                    assert!(
                        editor.read(cx).math_prediction(window, cx).is_none(),
                        "{marked}"
                    );
                });
                visual.simulate_keystrokes("tab");
                visual.update(|window, cx| {
                    let mut expected = source.clone();
                    expected
                        .insert_str(cursor, &" ".repeat(usize::from(settings::get(cx).tab_size)));
                    assert_eq!(
                        editor.read(cx).buffer.rope().to_string(),
                        expected,
                        "{marked}"
                    );
                    window.remove_window();
                });
            }
        }
    }

    #[test]
    fn arithmetic_predictions() {
        for (input, expected) in [
            ("12+4", " = 16"),
            ("12+4*2", " = 20"),
            ("(12+4)/2", " = 8"),
            ("总计： -2 * (3 + 4)", " = -14"),
            ("0.1+0.2", " = 0.3"),
            ("1-1", " = 0"),
            ("aa 1 + 10", " = 11"),
            ("aa 1+10", " = 11"),
            ("中文😀 1 + 10", " = 11"),
        ] {
            assert_eq!(prediction(input).as_deref(), Some(expected), "{input}");
        }
        for input in [
            "12",
            "-12",
            "12+",
            "(12+4",
            "1/0",
            "1/(2-2)",
            "12+4 = 16",
            "abc12+4",
            "https://12+4",
            "1.2.3+4",
            "2^3",
            "2(3+4)",
        ] {
            assert_eq!(prediction(input), None, "{input}");
        }
        assert_eq!(prediction(&"(".repeat(257)), None);
    }

    #[gpui::test]
    fn tab_accepts_and_escape_dismisses(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::empty(cx);
                editor.source_mode = source_mode;
                window.focus(&editor.focus, cx);
                editor
            });
            visual.update(|window, _| window.activate_window());
            visual.simulate_input("12+4");
            visual.update(|window, cx| {
                assert_eq!(
                    editor.read(cx).math_prediction(window, cx).as_deref(),
                    Some(" = 16")
                );
                assert_eq!(editor.read(cx).buffer.rope().to_string(), "12+4");
            });
            visual.simulate_keystrokes("escape");
            visual.update(|window, cx| {
                assert!(editor.read(cx).math_prediction(window, cx).is_none())
            });
            visual.simulate_input("0");
            visual.simulate_keystrokes("tab");
            visual.update(|_, cx| {
                assert_eq!(editor.read(cx).buffer.rope().to_string(), "12+40 = 52")
            });
            visual.simulate_keystrokes("ctrl-z");
            visual.update(|window, cx| {
                assert_eq!(editor.read(cx).buffer.rope().to_string(), "12+40");
                window.remove_window();
            });
        }
    }

    #[gpui::test]
    fn predictions_in_lists_and_fence_bodies(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            for (marked, expected) in [
                ("- 12+4I", " = 16"),
                ("* 12+4I", " = 16"),
                ("+ 12+4I", " = 16"),
                ("1. 12+4I", " = 16"),
                ("2) 12+4I", " = 16"),
                ("  - 12+4I", " = 16"),
                ("> - 12+4I", " = 16"),
                ("- [ ] 12+4I", " = 16"),
                ("- [x] -12+4I", " = -8"),
                ("```rust\n12+4I\n```", " = 16"),
                ("```\n- 12+4I\n```", " = -8"),
                ("~~~text\n12+4I\n~~~", " = 16"),
            ] {
                let byte = marked.find('I').unwrap();
                let source = marked.replace('I', "");
                let cursor = source[..byte].chars().count();
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.source_mode = source_mode;
                    editor.cursor = cursor;
                    editor.anchor = cursor;
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.update(|window, _| window.activate_window());
                visual.run_until_parked();
                visual.update(|window, cx| {
                    assert_eq!(
                        editor.read(cx).math_prediction(window, cx).as_deref(),
                        Some(expected),
                        "{marked}, source_mode={source_mode}"
                    );
                });
                visual.simulate_keystrokes("tab");
                visual.update(|_, cx| {
                    let mut accepted = source.clone();
                    accepted.insert_str(byte, expected);
                    assert_eq!(editor.read(cx).buffer.rope().to_string(), accepted);
                });
                visual.simulate_keystrokes("ctrl-z");
                visual.update(|window, cx| {
                    assert_eq!(editor.read(cx).buffer.rope().to_string(), source);
                    window.remove_window();
                });
            }
        }
    }

    #[gpui::test]
    fn language_editor_never_offers_math_predictions(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, "```12+4\n\n```", cx);
            window.focus(&editor.focus, cx);
            editor.open_code_language(0, window, cx);
            editor
        });
        visual.update(|window, _| window.activate_window());
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert!(editor.read(cx).code_language.is_some());
            assert!(editor.read(cx).math_prediction(window, cx).is_none());
            window.remove_window();
        });
    }

    #[gpui::test]
    fn predictions_respect_editor_context(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (text, cursor, anchor, composing) in [
            ("12+4", 4, 0, false),
            ("12+40", 4, 4, false),
            ("12+4", 4, 4, true),
            ("- 100 * 1 + 20", 9, 9, false),
            ("1. 100 * 1 + 20 =", 15, 15, false),
            ("```\n100 * 1 + 20\n```", 11, 11, false),
            ("```12+4\n\n```", 7, 7, false),
            ("| 12+4 |\n| --- |", 6, 6, false),
        ] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, text, cx);
                editor.cursor = cursor;
                editor.anchor = anchor;
                editor.marked = composing.then_some(0..cursor);
                window.focus(&editor.focus, cx);
                editor
            });
            visual.update(|window, _| window.activate_window());
            visual.run_until_parked();
            visual.update(|window, cx| {
                assert!(
                    editor.read(cx).math_prediction(window, cx).is_none(),
                    "{text}"
                );
                window.remove_window();
            });
        }
    }

    #[gpui::test]
    fn inline_acceptance_preserves_prose_and_live_switch(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| settings::init_at(dir.path().join("settings.json"), cx));
        for source_mode in [false, true] {
            for (source, cursor, expected) in [
                ("aa 1 + 10", 9, "aa 1 + 10 = 11"),
                ("aa 1+10 aa", 7, "aa 1+10 = 11 aa"),
                ("中文😀 1+10 aa", 8, "中文😀 1+10 = 11 aa"),
            ] {
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, source, cx);
                    editor.source_mode = source_mode;
                    editor.cursor = cursor;
                    editor.anchor = cursor;
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.update(|window, _| window.activate_window());
                visual.run_until_parked();
                visual.update(|window, cx| {
                    assert_eq!(
                        editor.read(cx).math_prediction(window, cx).as_deref(),
                        Some(" = 11"),
                        "source={source} cursor={} active={} focused={}",
                        editor.read(cx).cursor,
                        window.is_window_active(),
                        editor.read(cx).focus.is_focused(window)
                    );
                    assert!(!editor.read(cx).is_dirty());
                    settings::update(cx, |s| s.math_prediction.enabled = false);
                    assert!(editor.read(cx).math_prediction(window, cx).is_none());
                });
                visual.simulate_keystrokes("tab");
                visual.update(|_, cx| {
                    assert_eq!(
                        editor.read(cx).buffer.rope().to_string(),
                        format!(
                            "{}    {}",
                            &source[..source
                                .char_indices()
                                .nth(cursor)
                                .map_or(source.len(), |(b, _)| b)],
                            &source[source
                                .char_indices()
                                .nth(cursor)
                                .map_or(source.len(), |(b, _)| b)..]
                        )
                    );
                });
                visual.simulate_keystrokes("ctrl-z");
                visual.update(|_, cx| {
                    settings::update(cx, |s| s.math_prediction.enabled = true);
                    editor.update(cx, |editor, cx| editor.move_cursor(cursor, false, cx));
                });
                visual.simulate_keystrokes("tab");
                visual.update(|_, cx| {
                    assert_eq!(editor.read(cx).buffer.rope().to_string(), expected)
                });
                visual.simulate_keystrokes("ctrl-z");
                visual.update(|window, cx| {
                    assert_eq!(editor.read(cx).buffer.rope().to_string(), source);
                    window.remove_window();
                });
            }
        }
    }
}
