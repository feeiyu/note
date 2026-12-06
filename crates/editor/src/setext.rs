//! Setext presentation follows the caret, not edit history or worker timing.

#[cfg(test)]
mod tests {
    use crate::{Editor, basic_shortcut_tests::focused_editor};
    use gpui::TestAppContext;
    use language::Analysis;
    use std::time::Duration;

    #[gpui::test]
    fn a_list_marker_does_not_move_the_active_line_or_preceding_paragraph(cx: &mut TestAppContext) {
        use gpui::px;

        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            let source = ["H1", "=", "正文1", "- 列表", "", "正文2", ""].join(eol);
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.cursor = e.line_end(5);
                e.anchor = e.cursor;
            });
            visual.simulate_resize(gpui::size(px(940.), px(750.)));
            visual.simulate_keystrokes("enter");
            let draft = format!("{source}{eol}");
            let state = |e: &Editor| {
                let paragraph = e.painted.iter().find(|row| row.row == 5).unwrap();
                let active = e.painted.iter().find(|row| row.row == 7).unwrap();
                assert_eq!(paragraph.projection.heading, 0);
                assert_eq!(active.origin.y - paragraph.bounds.bottom(), px(12.));
                assert_eq!(e.buffer.rope().char_to_line(e.cursor), 7);
                let caret = active.position(e.buffer.rope().char_to_byte(e.cursor));
                (paragraph.origin.y, active.origin.y, caret.y)
            };
            let initial = editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), draft);
                state(e)
            });
            for (step, tail, list) in [
                ("-", "-", false),
                (" ", "- ", true),
                ("条目", "- 条目", true),
            ] {
                visual.simulate_input(step);
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), format!("{draft}{tail}"));
                    assert_eq!(state(e), initial, "after {tail:?}");
                    let row = e.painted.iter().find(|row| row.row == 7).unwrap();
                    assert_eq!(row.projection.bullet.is_some(), list);
                });
            }
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn fill_saved_trailing_line_without_adding_a_source_separator(cx: &mut TestAppContext) {
        use gpui::px;

        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "Previous\n", |e| {
            e.cursor = e.buffer.rope().len_chars();
            e.anchor = e.cursor;
        });
        visual.simulate_resize(gpui::size(px(940.), px(750.)));
        let gap = |e: &Editor| e.painted[1].bounds.top() - e.painted[0].bounds.bottom();
        editor.read_with(visual, |e, _| assert_eq!(gap(e), px(0.)));
        visual.simulate_input("p");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), "Previous\np");
            assert_eq!(gap(e), px(0.));
        });
        visual.simulate_keystrokes("up");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), "Previous\np");
            assert_eq!(gap(e), px(0.));
        });
    }

    #[gpui::test]
    fn a_soft_break_stays_in_the_same_paragraph_when_revisiting_it(cx: &mut TestAppContext) {
        use gpui::{px, size};

        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "Previous", |_| {});
        visual.simulate_resize(size(px(940.), px(750.)));
        for keys in ["end shift-enter", "up down"] {
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), "Previous\n");
                assert_eq!(e.cursor, e.buffer.rope().len_chars());
                assert_eq!(e.painted[1].bounds.top(), e.painted[0].bounds.bottom());
            });
        }
    }

    #[gpui::test]
    fn setext_spacing_changes_with_the_visible_heading_not_the_parser_alone(
        cx: &mut TestAppContext,
    ) {
        use gpui::px;

        cx.update(theme::init);
        let source = "Before\n\nTitle\n---\nAfter";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.cursor = editor.line_end(3);
            editor.anchor = editor.cursor;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(gpui::size(px(940.), px(750.)));
        let check = |e: &Editor, heading, margin: f32| {
            let row = |n| e.painted.iter().find(|item| item.row == n).unwrap();
            assert_eq!(row(2).projection.heading, heading);
            assert_eq!(row(2).bounds.top() - row(0).bounds.bottom(), px(margin));
            let last = if heading == 0 { 3 } else { 2 };
            assert_eq!(row(4).bounds.top() - row(last).bounds.bottom(), px(margin));
            assert_eq!(e.buffer.rope().to_string(), source);
        };
        editor.read_with(visual, |e, _| check(e, 0, 12.));
        visual.simulate_keystrokes("ctrl-home");
        editor.read_with(visual, |e, _| check(e, 2, 16.));
    }

    #[gpui::test]
    fn real_worker_keeps_outline_display_and_caret_consistent(cx: &mut TestAppContext) {
        use language::{LanguageWorker, Viewport};
        use std::time::Instant;
        cx.update(theme::init);
        for source in ["hello\n=", "- hello\n  - \n", "hello\n=\nafter"] {
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
            let snapshot = visual.update(|_, cx| editor.read(cx).buffer.snapshot());
            let worker = LanguageWorker::new();
            worker.request(
                snapshot.clone(),
                Viewport {
                    lines: 0..snapshot.rope.len_lines(),
                    column: 0,
                },
                None,
                true,
            );
            let start = Instant::now();
            let analysis = loop {
                if let Some(analysis) = worker.take_result() {
                    break analysis;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "real language worker timed out"
                );
                std::thread::sleep(Duration::from_millis(1));
            };
            visual.update(|window, cx| {
                editor.update(cx, |editor, _| {
                    assert!(!analysis.provisional);
                    assert_eq!(
                        analysis.outline.len(),
                        usize::from(source.starts_with("hello"))
                    );
                    editor.analysis = Some(analysis);
                    for (row, expected) in [
                        (1, 0),
                        (0, if source.starts_with("hello") { 1 } else { 0 }),
                        (1, 0),
                    ] {
                        editor.cursor = snapshot.rope.line_to_char(row);
                        editor.anchor = editor.cursor;
                        assert_eq!(editor.project_row(0, 0).1.heading, expected);
                        assert_eq!(editor.cursor, snapshot.rope.line_to_char(row));
                        assert_eq!(editor.buffer.rope().to_string(), source);
                    }
                });
                window.remove_window();
            });
        }
    }

    #[gpui::test]
    fn setext_follows_the_caret_independent_of_analysis_order(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (eol, suffix) in [
            ("\n", ""),
            ("\n", "\nafter"),
            ("\r\n", ""),
            ("\r\n", "\r\nafter"),
        ] {
            for marker in ["=", "==", "---"] {
                // A lone blank between paragraphs is a separator, not a
                // rendered caret stop. Use an editable row before the suffix.
                let placeholder = if suffix.is_empty() { "" } else { "x" };
                let source = format!("hello{eol}{placeholder}{suffix}");
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.cursor = 5 + eol.len();
                    editor.anchor = editor.cursor + placeholder.len();
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_input(marker);
                for (keys, expected) in [
                    ("", 0),
                    ("ctrl-home", if marker == "---" { 2 } else { 1 }),
                    ("return-to-underline", 0),
                    ("enter", if marker == "---" { 2 } else { 1 }),
                    ("ctrl-z", 0),
                    ("ctrl-shift-z", if marker == "---" { 2 } else { 1 }),
                ] {
                    if keys == "return-to-underline" {
                        visual.update(|_, cx| {
                            editor.update(cx, |editor, cx| {
                                editor.cursor = 5 + eol.len() + marker.len();
                                editor.anchor = editor.cursor;
                                cx.notify();
                            });
                        });
                    } else if !keys.is_empty() {
                        visual.simulate_keystrokes(keys);
                    }
                    // Exercise both local recovery and cached worker-style
                    // contexts. Neither may bypass the input confirmation.
                    for cached in [None, Some(true), Some(false), Some(true)] {
                        visual.update(|_, cx| {
                            editor.update(cx, |editor, _| {
                                let snapshot = editor.buffer.snapshot();
                                if let Some(provisional) = cached {
                                    let viewport = editor.viewport();
                                    let contexts = language::local_block_contexts(
                                        &snapshot,
                                        viewport.lines.clone(),
                                        16,
                                    );
                                    editor.accept_display_analysis(Analysis {
                                        revision: snapshot.revision,
                                        display_revision: snapshot.revision,
                                        viewport,
                                        provisional,
                                        outline: Default::default(),
                                        formulae: Default::default(),
                                        rows: contexts
                                            .into_iter()
                                            .map(|block| language::RichLine {
                                                block,
                                                ..Default::default()
                                            })
                                            .collect(),
                                        elapsed: Duration::ZERO,
                                    });
                                } else {
                                    editor.analysis = None;
                                }
                                assert_eq!(
                                    editor.project_row(0, 0).1.heading,
                                    expected,
                                    "{suffix:?} {marker} {keys} cached={cached:?}"
                                );
                                assert_eq!(
                                    editor.project_row(1, 0).1.rich.block.heading_underline,
                                    expected > 0
                                );
                                let projected = editor.project_row(1, 0).1;
                                if expected == 0 {
                                    assert_eq!(projected.rich.text, marker);
                                }
                                let expected_source = format!(
                                    "hello{eol}{marker}{}{suffix}",
                                    if matches!(keys, "enter" | "ctrl-shift-z") {
                                        eol
                                    } else {
                                        ""
                                    }
                                );
                                assert_eq!(editor.buffer.rope().to_string(), expected_source);
                            });
                        });
                    }
                }
            }
        }
    }

    #[gpui::test]
    fn existing_setext_is_rendered_without_reconfirmation(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            let source = format!("hello{eol}={eol}");
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
            visual.update(|window, cx| {
                let editor = editor.read(cx);
                assert_eq!(editor.project_row(0, 0).1.heading, 1);
                assert_eq!(editor.buffer.rope().to_string(), source);
                window.remove_window();
            });
        }
    }
}
