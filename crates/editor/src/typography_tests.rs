//! Layout changes must not mutate source, selection, history or document modes.
use crate::Editor;
use gpui::{EntityInputHandler, IntoElement, TestAppContext, point, px, size};

#[gpui::test]
fn switching_built_in_themes_keeps_rendered_and_source_line_heights(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
    });
    let text = "Body\n# Heading\n- [ ] Item\n> Quote\n\n| A | B |\n| --- | --- |\n| c | d |\n\n```text\ncode\n```\n";
    let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, text, cx));
    visual.simulate_resize(size(px(1000.), px(800.)));
    let draw = |visual: &mut gpui::VisualTestContext| {
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
            editor.clone().into_any_element()
        });
    };
    let heights = |e: &Editor| {
        e.painted
            .iter()
            .filter(|row| row.language.is_none())
            .map(|row| (row.row, row.layout.line_height()))
            .collect::<Vec<_>>()
    };

    for source_mode in [false, true] {
        visual.update(|_, cx| settings::update(cx, |s| s.theme = settings::Appearance::Light));
        editor.update(visual, |e, cx| {
            if source_mode {
                e.toggle_mode(cx);
            }
        });
        draw(visual);
        let light = editor.read_with(visual, |e, _| {
            assert_eq!(e.source_mode, source_mode);
            let actual = heights(e);
            if source_mode {
                assert_eq!(actual.len(), text.lines().count() + 1);
                assert!(actual.iter().all(|&(_, h)| h == 21.));
            } else {
                for row in [0, 2, 3, 5, 7] {
                    assert!(actual.contains(&(row, 24.)), "source row {row}");
                }
                let heading = e.painted.iter().find(|row| row.row == 1).unwrap();
                assert_eq!(heading.projection.heading, 1);
                assert!(heading.layout.line_height() >= 24.);
                assert!(actual.contains(&(10, 21.)));
            }
            actual
        });
        visual.update(|_, cx| settings::update(cx, |s| s.theme = settings::Appearance::Dark));
        draw(visual);
        editor.read_with(visual, |e, _| {
            assert_eq!(heights(e), light);
            assert_eq!(e.buffer.rope().to_string(), text);
            assert!(!e.is_dirty());
        });
    }
}

#[gpui::test]
fn rules_keep_their_caret_row_but_use_a_compact_outer_gap(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (prefix, first_rule) in [("", None), ("Before\n\n", Some(2))] {
        let source = format!("{prefix}---\n---\n\nhello\n\n---");
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
        visual.draw(point(px(0.), px(0.)), size(px(800.), px(500.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.read_with(visual, |e, _| {
            let row = |n| e.painted.iter().find(|r| r.row == n).unwrap();
            let gap = |a, b| row(b).bounds.top() - row(a).bounds.bottom();
            let hello = prefix.lines().count() + 3;
            if let Some(first) = first_rule {
                assert!(row(first).projection.rule && row(first + 1).projection.rule);
                assert_eq!(gap(first, first + 1), px(4.));
                assert_eq!(gap(first + 1, hello), px(4.));
            } else {
                // At the very start of a document the pair is empty YAML front matter.
                assert!(row(0).properties.is_some());
                assert_eq!(gap(0, hello), px(12.), "use the paragraph margin");
            }
            assert_eq!(gap(hello, hello + 2), px(4.));
            assert_eq!(
                row(hello + 2).bounds.size.height,
                row(hello).bounds.size.height
            );
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }
}

#[gpui::test]
fn block_spacing_reflows_by_theme_and_keeps_full_height_blank_rows(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
    });
    let text = format!(
        "\n# Heading\n{}\ncontinuation\n\n\nParagraph two\n## Next\nBody",
        "wrapping words ".repeat(16)
    );
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, &text, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    let draw = |visual: &mut gpui::VisualTestContext| {
        visual.draw(point(px(0.), px(0.)), size(px(640.), px(800.)), |_, _| {
            editor.clone().into_any_element()
        });
    };
    draw(visual);

    let check = |e: &Editor, paragraph, heading, body| {
        let row = |n| e.painted.iter().find(|item| item.row == n).unwrap();
        let gap = |a, b| row(b).bounds.top() - row(a).bounds.bottom();
        assert_eq!(row(0).bounds.size.height, px(body));
        assert!(row(2).layout.height() > px(body), "first paragraph wraps");
        assert_eq!(gap(1, 2), px(heading));
        assert_eq!(gap(2, 3), px(0.), "same paragraph");
        assert!(!e.painted.iter().any(|item| item.row == 5));
        assert_eq!(e.scroll_heights.height(5), 0.);
        assert_eq!(gap(3, 4), px(0.));
        assert_eq!(row(4).bounds.size.height, px(body), "explicit extra blank");
        assert_eq!(gap(4, 6), px(paragraph));
        assert_eq!(gap(6, 7), px(heading));
        assert_eq!(gap(7, 8), px(heading));
        assert_eq!(e.buffer.rope().to_string(), text);
        assert!(!e.is_dirty());
    };
    visual.update(|_, cx| {
        let e = editor.read(cx);
        check(e, 12., 16., 24.);
        let row = e.painted.iter().find(|item| item.row == 4).unwrap();
        assert_eq!(
            e.hit_test(row.bounds.center()),
            Some(e.buffer.rope().line_to_char(4))
        );
    });
    visual.update(|_, cx| {
        settings::update(cx, |s| {
            let style = s.theme_style_override(theme::LIGHT_NAME);
            style.paragraph_margin = Some(0);
            style.heading_margin = Some(9);
        });
    });
    draw(visual);
    editor.update(visual, |e, _| {
        check(e, 0., 9., 24.);
        e.cursor = e.buffer.rope().line_to_char(3);
        e.anchor = e.cursor;
    });
    for (key, row) in [("down", 4), ("down", 6), ("up", 4), ("up", 3)] {
        visual.simulate_keystrokes(key);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().char_to_line(e.cursor), row)
        });
    }

    visual.update(|_, cx| settings::update(cx, |s| s.theme = settings::Appearance::Dark));
    draw(visual);
    editor.read_with(visual, |e, _| check(e, 12., 16., 24.));
    editor.update(visual, |e, _| e.source_mode = true);
    draw(visual);
    editor.read_with(visual, |e, _| {
        assert!(e.painted.iter().all(|row| row.leading_gap == px(0.)));
        assert_eq!(
            e.painted
                .iter()
                .find(|row| row.row == 4)
                .unwrap()
                .bounds
                .size
                .height,
            px(21.)
        );
        assert_eq!(e.buffer.rope().to_string(), text);
    });
}

#[gpui::test]
fn heading_gap_and_empty_caret_do_not_move_when_body_text_is_typed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| {
            s.theme_style_override(theme::LIGHT_NAME).rule_margin = Some(32);
        });
    });
    for (source, key, body_row) in [
        ("# Heading", "enter", 2),
        ("# Heading\n\n", "down", 2),
        ("# Heading\nFollowing", "enter", 2),
        ("# Heading\n\nFollowing", "enter", 2),
        ("# Heading\n\n\nFollowing", "down", 2),
        ("# Heading\n\n\n***\nFollowing", "down", 2),
    ] {
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.cursor = editor.line_end(0);
            editor.anchor = editor.cursor;
            window.focus(&editor.focus, cx);
            editor
        });
        let draw = |visual: &mut gpui::VisualTestContext| {
            visual.draw(point(px(0.), px(0.)), size(px(900.), px(650.)), |_, _| {
                editor.clone().into_any_element()
            });
        };
        draw(visual);
        visual.simulate_keystrokes(key);
        draw(visual);
        let geometry = |e: &Editor| {
            assert_eq!(e.buffer.rope().char_to_line(e.cursor), body_row);
            let heading = e.painted.iter().find(|row| row.row == 0).unwrap();
            let body = e.painted.iter().find(|row| row.row == body_row).unwrap();
            assert_eq!(body.bounds.top() - heading.bounds.bottom(), px(16.));
            assert_eq!(body.bounds.size.height, px(24.));
            (body.origin.y, body.layout.line_height())
        };
        let before = editor.read_with(visual, |e, _| geometry(e));
        visual.simulate_input("Body");
        draw(visual);
        editor.read_with(visual, |e, _| assert_eq!(geometry(e), before));
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn repeated_enter_after_heading_keeps_opening_visible_paragraphs(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
    });
    for source in ["# Heading", "# Heading\n", "# Heading\n\nFollowing"] {
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.cursor = editor.line_end(0);
            editor.anchor = editor.cursor;
            window.focus(&editor.focus, cx);
            editor
        });
        let draw = |visual: &mut gpui::VisualTestContext| {
            visual.draw(point(px(0.), px(0.)), size(px(900.), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
        };
        draw(visual);
        let mut previous_bottom = editor.read_with(visual, |e, _| e.painted[0].bounds.bottom());
        for press in 0..4 {
            visual.simulate_keystrokes("enter");
            draw(visual);
            previous_bottom = editor.read_with(visual, |e, _| {
                let row_num = e.buffer.rope().char_to_line(e.cursor);
                assert_eq!(row_num, (press + 1) * 2, "{source:?}");
                let row = e.painted.iter().find(|row| row.row == row_num).unwrap();
                assert_eq!(
                    row.bounds.top() - previous_bottom,
                    px(if press == 0 { 16. } else { 12. }),
                    "{source:?}, Enter {}",
                    press + 1,
                );
                row.bounds.bottom()
            });
        }
        visual.simulate_input("Body");
        draw(visual);
        editor.read_with(visual, |e, _| {
            let row_num = e.buffer.rope().char_to_line(e.cursor);
            let row = e.painted.iter().find(|row| row.row == row_num).unwrap();
            assert_eq!(row.bounds.bottom(), previous_bottom, "{source:?}");
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn language_picker_exit_opens_a_paragraph_that_can_keep_growing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
    });
    for eol in ["\n", "\r\n"] {
        for suffix in ["", eol, &eol.repeat(2)] {
            let source = format!("```rust{eol}code{eol}```{suffix}");
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.cursor = editor.buffer.rope().line_to_char(1);
                editor.anchor = editor.cursor;
                window.focus(&editor.focus, cx);
                editor
            });
            let draw = |visual: &mut gpui::VisualTestContext| {
                visual.draw(point(px(0.), px(0.)), size(px(900.), px(800.)), |_, _| {
                    editor.clone().into_any_element()
                });
            };
            draw(visual);
            visual.simulate_keystrokes("ctrl-shift-l enter");
            draw(visual);
            let bottom = |e: &Editor| {
                let row_num = e.buffer.rope().char_to_line(e.cursor);
                let row = e.painted.iter().find(|row| row.row == row_num).unwrap();
                row.bounds.bottom()
            };
            let mut previous = editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().char_to_line(e.cursor), 4);
                bottom(e)
            });
            for _ in 0..3 {
                visual.simulate_keystrokes("enter");
                draw(visual);
                previous = editor.read_with(visual, |e, _| {
                    assert_eq!(bottom(e) - previous, px(36.), "{source:?}");
                    bottom(e)
                });
            }
            visual.simulate_input("Body");
            draw(visual);
            editor.read_with(visual, |e, _| assert_eq!(bottom(e), previous, "{source:?}"));
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn empty_caret_after_blocks_keeps_its_geometry_when_prose_is_typed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
    });
    for block in [
        "# Heading",
        "Heading\n===",
        "Paragraph",
        "- Item",
        "> Quote",
        "```text\ncode\n```",
        "***",
        "| A | B |\n| --- | --- |\n| c | d |",
        "$$\nx+y\n$$",
        "![alt](missing.png)",
    ] {
        for (newlines, suffix) in (2..=6)
            .map(|n| (n, ""))
            .chain([(2, "\n\nFollowing"), (4, "\n\nFollowing")])
        {
            let before_caret = format!("{block}{}", "\n".repeat(newlines));
            let source = format!("{before_caret}{suffix}");
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.cursor = before_caret.chars().count();
                editor.anchor = editor.cursor;
                window.focus(&editor.focus, cx);
                editor
            });
            let draw = |visual: &mut gpui::VisualTestContext| {
                visual.draw(point(px(0.), px(0.)), size(px(900.), px(800.)), |_, _| {
                    editor.clone().into_any_element()
                });
            };
            let geometry = |e: &Editor| {
                let row_num = e.buffer.rope().char_to_line(e.cursor);
                let row = e.painted.iter().find(|row| row.row == row_num).unwrap();
                (row.origin.y, row.layout.line_height())
            };
            draw(visual);
            let before = editor.read_with(visual, |e, _| geometry(e));
            visual.simulate_input("Body");
            draw(visual);
            editor.read_with(visual, |e, _| {
                assert_eq!(geometry(e), before, "{source:?}");
            });
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn a_single_source_blank_before_or_after_a_heading_only_creates_the_theme_gap(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |settings| {
            settings
                .theme_style_override(theme::LIGHT_NAME)
                .heading_margin = Some(23);
        });
    });
    for eol in ["\n", "\r\n"] {
        for blank in ["", eol] {
            let source = format!("Previous{eol}{blank}## Next{eol}{blank}Following");
            let heading_row = if blank.is_empty() { 1 } else { 2 };
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let editor = Editor::with_contents(None, &source, cx);
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(900.), px(650.)));
            editor.read_with(visual, |e, _| {
                assert_eq!(e.painted.len(), 3);
                for pair in e.painted.windows(2) {
                    let before = &pair[0];
                    let after = &pair[1];
                    assert_eq!(after.bounds.top() - before.bounds.bottom(), px(23.));
                    let point = point(after.origin.x, before.bounds.bottom() + px(11.));
                    let caret = e.hit_test(point).unwrap();
                    assert_eq!(e.buffer.rope().char_to_line(caret), after.row);
                }
                assert_eq!(e.buffer.rope().to_string(), source);
            });
            for (key, row) in [
                ("down", heading_row),
                ("down", heading_row * 2),
                ("up", heading_row),
            ] {
                visual.simulate_keystrokes(key);
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().char_to_line(e.cursor), row);
                });
            }
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn enter_starts_a_paragraph_but_shift_enter_preserves_an_inner_line_break(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for eol in ["\n", "\r\n"] {
        let source = format!("One{eol}Paragraph");
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, &source, cx);
            editor.cursor = editor.line_end(1);
            editor.anchor = editor.cursor;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(900.), px(650.)));
        visual.simulate_keystrokes("shift-enter");
        visual.simulate_input("Same paragraph");
        editor.read_with(visual, |editor, _| {
            assert_eq!(
                editor.buffer.rope().to_string(),
                format!("{source}{eol}Same paragraph")
            );
            assert_eq!(
                editor.painted[1].bounds.bottom(),
                editor.painted[2].bounds.top()
            );
        });
        visual.simulate_keystrokes("enter");
        let check = |editor: &Editor| {
            let rope = editor.buffer.rope();
            assert_eq!(rope.char_to_line(editor.cursor), 4);
            let row = |n| editor.painted.iter().find(|row| row.row == n).unwrap();
            assert!(!editor.painted.iter().any(|row| row.row == 3));
            assert_eq!(row(4).bounds.size.height, px(24.));
            assert_eq!(row(4).bounds.top() - row(2).bounds.bottom(), px(12.));
            row(4).origin.y
        };
        let draft_y = editor.read_with(visual, |editor, _| {
            assert_eq!(
                editor.buffer.rope().to_string(),
                format!("{source}{eol}Same paragraph{eol}{eol}")
            );
            check(editor)
        });
        visual.simulate_input("Next paragraph");
        editor.read_with(visual, |editor, _| assert_eq!(check(editor), draft_y));
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn prose_enter_also_splits_in_vim_insert_and_preserves_literal_modes(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (source_mode, vim_mode, eol) in [
        (false, None, "\n"),
        (false, Some(crate::vim::Mode::Insert), "\r\n"),
        (true, None, "\r\n"),
    ] {
        let source = format!("First{eol}Second");
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, &source, cx);
            editor.source_mode = source_mode;
            editor.vim.set_mode(vim_mode);
            editor.cursor = editor.buffer.rope().len_chars();
            editor.anchor = editor.cursor;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(900.), px(650.)));
        visual.simulate_keystrokes("enter");
        editor.read_with(visual, |e, _| {
            let endings = eol.repeat(if source_mode { 1 } else { 2 });
            assert_eq!(e.buffer.rope().to_string(), format!("{source}{endings}"));
            assert_eq!(e.cursor, e.buffer.rope().len_chars());
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn vim_navigation_keeps_prose_spacing_consistent_with_source(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};

    cx.update(theme::init);
    for (source, keys, expected, margin) in [
        ("", "enter", "line1\n\nline2", 12.),
        ("line1\r\n", "down i enter", "line1\r\n\r\nline2", 12.),
        ("line1", "a shift-enter", "line1\nline2", 0.),
        ("line1", "o", "line1\n\nline2", 12.),
        ("line1\n", "down i", "line1\nline2", 0.),
    ] {
        let (editor, visual) = focused_editor(cx, source, |e| {
            e.vim.set_mode(Some(Mode::Normal));
            e.cursor = e.line_end(0).saturating_sub(1);
            e.anchor = e.cursor;
        });
        visual.simulate_resize(size(px(900.), px(650.)));
        if source.is_empty() {
            visual.simulate_keystrokes("i");
            visual.simulate_input("line1");
        }

        let last = expected.lines().count() - 1;
        let gap = |e: &Editor| {
            assert_eq!(e.painted.len(), 2, "{keys}");
            e.painted[1].bounds.top() - e.painted[0].bounds.bottom()
        };
        visual.simulate_keystrokes(keys);
        let draft_gap = editor.read_with(visual, |e, _| gap(e));
        visual.simulate_input("line2");
        let before = editor.read_with(visual, |e, _| gap(e));
        for (key, caret_row) in [("escape", last), ("up", 0), ("down", last)] {
            visual.simulate_keystrokes(key);
            editor.read_with(visual, |e, _| {
                let rope = e.buffer.rope();
                assert_eq!(rope.to_string(), expected, "{keys} then {key}");
                assert_eq!(e.vim.mode(), Some(Mode::Normal), "{keys} then {key}");
                assert_eq!(rope.char_to_line(e.cursor), caret_row, "{keys} then {key}");
                assert_eq!(gap(e), before, "{keys} then {key}");
            });
        }
        assert_eq!(before, px(margin), "{keys}");
        assert_eq!(draft_gap, before, "{keys} before typing");
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn prose_continuation_keeps_the_gap_before_the_next_paragraph(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};

    cx.update(theme::init);
    for eol in ["\n", "\r\n"] {
        for (vim, keys) in [(false, "shift-enter"), (true, "a shift-enter")] {
            let source = format!("line1{eol}{eol}line2");
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.vim.set_mode(vim.then_some(Mode::Normal));
                e.cursor = e.line_end(0) - usize::from(vim);
                e.anchor = e.cursor;
            });
            visual.simulate_resize(size(px(900.), px(650.)));

            let geometry = |e: &Editor| {
                assert_eq!(
                    e.painted.iter().map(|row| row.row).collect::<Vec<_>>(),
                    [0, 1, 3],
                    "{eol:?}, {keys}"
                );
                let [first, continuation, next] = e.painted.as_slice() else {
                    unreachable!()
                };
                assert_eq!(continuation.bounds.top(), first.bounds.bottom());
                assert_eq!(next.bounds.top() - continuation.bounds.bottom(), px(12.));
                (continuation.origin.y, next.origin.y)
            };
            visual.simulate_keystrokes(keys);
            let before = editor.read_with(visual, |e, _| {
                let rope = e.buffer.rope();
                assert_eq!(rope.to_string(), format!("line1{}line2", eol.repeat(3)));
                assert_eq!(e.cursor, rope.line_to_char(1));
                assert_eq!(e.vim.mode(), vim.then_some(Mode::Insert));
                geometry(e)
            });

            for (key, row) in [("down", 3), ("up", 1)] {
                visual.simulate_keystrokes(key);
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().char_to_line(e.cursor), row);
                    assert_eq!(geometry(e), before);
                });
            }
            for _ in 0..2 {
                editor.update(visual, |e, cx| e.toggle_mode(cx));
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.cursor, e.buffer.rope().line_to_char(1));
                    if !e.source_mode {
                        assert_eq!(geometry(e), before);
                    }
                });
            }
            visual.simulate_input("added");
            editor.read_with(visual, |e, _| {
                assert_eq!(
                    e.buffer.rope().to_string(),
                    format!("line1{eol}added{eol}{eol}line2")
                );
                assert_eq!(geometry(e), before);
            });
            visual.update(|window, _| window.remove_window());
        }
    }
}

// Block source, first rendered row relative to its source start, theme margin.
const BLOCKS_AFTER_PROSE: &[(&str, usize, f32)] = &[
    ("## Heading", 0, 16.),
    ("- First\n- Second", 0, 12.),
    ("![Sample](sample.png)", 0, 12.),
    ("```text\nExample\n```", 1, 16.),
    ("|  name|  age|\n| --- | --- |\n|  liu|  12|", 0, 20.),
    ("> Quoted", 0, 12.),
    ("***", 0, 4.),
];

#[gpui::test]
fn prose_continuation_before_a_block_keeps_the_gap_on_the_blocks_side(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};

    cx.update(theme::init);
    for &(block, offset, margin) in BLOCKS_AFTER_PROSE {
        for (eol, blanks, mode, keys) in [
            ("\n", 0, None, "end shift-enter"),
            ("\n", 0, Some(Mode::Normal), "$ a shift-enter"),
            ("\n", 1, None, "end shift-enter"),
            ("\r\n", 1, Some(Mode::Normal), "$ a shift-enter"),
            ("\n", 1, Some(Mode::Normal), "$ a shift-enter"),
        ] {
            let block = block.replace('\n', eol);
            let source = format!("test{}{block}{eol}", eol.repeat(blanks + 1));
            let (editor, visual) = focused_editor(cx, &source, |e| e.vim.set_mode(mode));
            visual.simulate_resize(size(px(900.), px(650.)));
            let geometry = |e: &Editor| {
                let rows = &e.painted;
                assert_eq!(
                    (rows[0].row, rows[1].row, rows[2].row),
                    (0, 1, 3 + offset),
                    "{block:?}"
                );
                assert_eq!(rows[1].bounds.top(), rows[0].bounds.bottom());
                assert_eq!(rows[2].leading_gap, px(margin));
                (rows[1].bounds.top(), rows[2].bounds.top())
            };
            visual.simulate_keystrokes(keys);
            let draft = format!("test{eol}{eol}{eol}{block}{eol}");
            let positions = editor.read_with(visual, |e, _| {
                let rope = e.buffer.rope();
                assert_eq!(rope.to_string(), draft, "{block:?}, {blanks}, {keys}");
                assert_eq!(
                    e.cursor,
                    rope.line_to_char(1),
                    "{block:?}, {blanks}, {keys}"
                );
                geometry(e)
            });
            editor.update(visual, |e, cx| e.toggle_mode(cx));
            editor.read_with(visual, |e, _| {
                assert_eq!(e.cursor, e.buffer.rope().line_to_char(1));
            });
            editor.update(visual, |e, cx| e.toggle_mode(cx));
            editor.read_with(visual, |e, _| assert_eq!(geometry(e), positions));
            visual.simulate_input("next");
            editor.read_with(visual, |e, _| {
                assert_eq!(
                    e.buffer.rope().to_string(),
                    format!("test{eol}next{eol}{eol}{block}{eol}")
                );
                assert_eq!(geometry(e), positions);
            });
            visual.update(|window, _| window.remove_window());

            let (reopened, visual) = focused_editor(cx, &draft, |_| {});
            visual.simulate_resize(size(px(900.), px(650.)));
            reopened.read_with(visual, |e, _| assert_eq!(geometry(e), positions));
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn enter_opens_a_separate_paragraph_before_the_next_block(cx: &mut TestAppContext) {
    use crate::basic_shortcut_tests::focused_editor;

    cx.update(theme::init);
    for &(block, offset, margin) in BLOCKS_AFTER_PROSE {
        for blank in ["", "\n"] {
            let source = format!("test\n{blank}{block}\n");
            let (editor, visual) = focused_editor(cx, &source, |e| e.vim.set_mode(None));
            visual.simulate_resize(size(px(900.), px(650.)));
            visual.simulate_keystrokes("end enter");
            editor.read_with(visual, |e, _| {
                let rope = e.buffer.rope();
                assert_eq!(rope.to_string(), format!("test\n\n\n\n{block}\n"));
                assert_eq!(e.cursor, rope.line_to_char(2), "{block:?}, {blank:?}");
                let rows = &e.painted;
                assert_eq!((rows[0].row, rows[1].row, rows[2].row), (0, 2, 4 + offset));
                assert_eq!(rows[1].leading_gap, px(12.));
                assert_eq!(rows[2].leading_gap, px(margin));
            });
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn vim_delete_line_leaves_the_same_paragraph_gap_as_opening_the_source(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};

    cx.update(theme::init);
    for eol in ["\n", "\r\n"] {
        let original = format!("line1{eol}ttt{eol}{eol}line2");
        let separated = format!("line1{eol}{eol}line2");
        for (create, delete_in_source) in
            [(None, false), (Some("a shift-enter"), false), (None, true)]
        {
            let (editor, visual) = focused_editor(
                cx,
                if create.is_some() {
                    &separated
                } else {
                    &original
                },
                |e| e.vim.set_mode(Some(Mode::Normal)),
            );
            visual.simulate_resize(size(px(900.), px(650.)));
            if let Some(keys) = create {
                visual.simulate_keystrokes(&format!("$ {keys}"));
                visual.simulate_input("ttt");
                visual.simulate_keystrokes("escape");
            } else {
                visual.simulate_keystrokes("j $");
            }
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), original, "{create:?}");
                assert_eq!(e.buffer.rope().char_to_line(e.cursor), 1, "{create:?}");
            });

            let check_deleted = |e: &Editor| {
                let rope = e.buffer.rope();
                assert_eq!(rope.to_string(), separated, "{create:?}");
                assert_eq!(e.cursor, rope.line_to_char(2), "{create:?}");
                let [left, right] = e.painted.as_slice() else {
                    panic!("a single delimiter must not paint an empty line: {create:?}")
                };
                assert_eq!((left.row, right.row), (0, 2));
                assert_eq!(right.bounds.top() - left.bounds.bottom(), px(12.));
            };
            if delete_in_source {
                editor.update(visual, |e, cx| e.toggle_mode(cx));
            }
            visual.simulate_keystrokes("d d");
            if delete_in_source {
                editor.update(visual, |e, cx| e.toggle_mode(cx));
            }
            editor.read_with(visual, |e, _| check_deleted(e));
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), original, "{create:?}");
                assert_eq!(e.buffer.rope().char_to_line(e.cursor), 1, "{create:?}");
            });
            visual.simulate_keystrokes("ctrl-r");
            editor.read_with(visual, |e, _| check_deleted(e));
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn shift_enter_at_a_prose_line_end_starts_the_next_paragraph(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};

    cx.update(theme::init);
    for eol in ["\n", "\r\n"] {
        for mode in [None, Some(Mode::Insert)] {
            let source = format!("line1{eol}line2");
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.vim.set_mode(mode);
                e.cursor = e.line_end(0);
                e.anchor = e.cursor;
            });
            visual.simulate_resize(size(px(900.), px(650.)));
            let check = |e: &Editor, tail: &str| {
                let rope = e.buffer.rope();
                assert_eq!(rope.to_string(), format!("line1{eol}{eol}{tail}line2"));
                assert_eq!(e.cursor, rope.line_to_char(2) + tail.chars().count());
                assert_eq!(e.vim.mode(), mode);
                let [left, right] = e.painted.as_slice() else {
                    panic!("the separator should add a gap, not an editable row")
                };
                assert_eq!((left.row, right.row), (0, 2));
                assert_eq!(right.bounds.top() - left.bounds.bottom(), px(12.));
            };

            visual.simulate_keystrokes("shift-enter");
            editor.read_with(visual, |e, _| check(e, ""));
            visual.simulate_keystrokes("ctrl-z");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source);
                assert_eq!(e.cursor, e.line_end(0));
            });
            visual.simulate_keystrokes("ctrl-shift-z");
            editor.read_with(visual, |e, _| check(e, ""));
            for _ in 0..2 {
                editor.update(visual, |e, cx| e.toggle_mode(cx));
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.cursor, e.buffer.rope().line_to_char(2));
                });
            }
            visual.simulate_input("X");
            editor.read_with(visual, |e, _| check(e, "X"));
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn shift_enter_can_split_before_a_previously_typed_continuation(cx: &mut TestAppContext) {
    use crate::basic_shortcut_tests::focused_editor;

    cx.update(theme::init);
    let (editor, visual) = focused_editor(cx, "line1", |e| e.vim.set_mode(None));
    visual.simulate_resize(size(px(900.), px(650.)));
    visual.simulate_keystrokes("end shift-enter");
    visual.simulate_input("line2");
    visual.simulate_keystrokes("up end shift-enter");
    editor.read_with(visual, |e, _| {
        let rope = e.buffer.rope();
        assert_eq!(rope.to_string(), "line1\n\nline2");
        assert_eq!(e.cursor, rope.line_to_char(2));
        assert_eq!(e.painted.len(), 2);
        assert_eq!(
            e.painted[1].bounds.top() - e.painted[0].bounds.bottom(),
            px(12.)
        );
    });
}

#[gpui::test]
fn vim_repeat_of_shift_enter_does_not_replace_text_instead_of_a_line_ending(
    cx: &mut TestAppContext,
) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};

    cx.update(theme::init);
    let (editor, visual) = focused_editor(cx, "ab\ncd\nef", |e| {
        e.vim.set_mode(Some(Mode::Normal));
    });
    visual.simulate_resize(size(px(900.), px(650.)));
    visual.simulate_keystrokes("$ a shift-enter escape");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.buffer.rope().to_string(), "ab\n\ncd\nef");
        assert_eq!(e.cursor, e.buffer.rope().line_to_char(2));
    });
    visual.simulate_keystrokes(".");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.buffer.rope().to_string(), "ab\n\nc\nd\nef");
        assert_eq!(e.cursor, e.buffer.rope().line_to_char(3));
    });
}

#[gpui::test]
fn vim_open_commands_use_paragraph_spacing_and_preserve_literal_modes(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};
    cx.update(theme::init);
    for eol in ["\n", "\r\n"] {
        for (source, row, source_mode, key, expected) in [
            ("hello", 0, false, "o", "hello\n\nX"),
            ("hello", 0, false, "shift-o", "X\n\nhello"),
            ("first\nsecond", 1, false, "shift-o", "first\n\nX\n\nsecond"),
            (
                "first\n\nsecond",
                2,
                false,
                "shift-o",
                "first\n\nX\n\nsecond",
            ),
            ("> hello", 0, false, "o", "> hello\n> \n> X"),
            ("> hello", 0, false, "shift-o", "> X\n> \n> hello"),
            ("- item", 0, false, "o", "- item\n- X"),
            ("- item", 0, false, "shift-o", "- X\n- item"),
            ("# heading", 0, false, "shift-o", "X\n\n# heading"),
            ("hello", 0, true, "o", "hello\nX"),
            ("hello", 0, true, "shift-o", "X\nhello"),
            ("```\n  code\n```", 1, false, "o", "```\n  code\n  X\n```"),
            (
                "```\n  code\n```",
                1,
                false,
                "shift-o",
                "```\n  X\n  code\n```",
            ),
        ] {
            // An existing CRLF line establishes the document's line ending.
            let source = format!("{}{}", source.replace('\n', eol), eol);
            let expected = format!("{}{}", expected.replace('\n', eol), eol);
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.source_mode = source_mode;
                e.vim.set_mode(Some(Mode::Normal));
                e.cursor = e.buffer.rope().line_to_char(row);
                e.anchor = e.cursor;
            });
            visual.simulate_keystrokes(key);
            visual.simulate_input("X");
            visual.simulate_keystrokes("escape");
            editor.read_with(visual, |e, _| {
                // Enter reuses an empty final row rather than leaving another
                // newline after the new paragraph at EOF.
                let expected = if key == "o" && !source_mode && row == 0 && !source.starts_with('-')
                {
                    expected.strip_suffix(eol).unwrap()
                } else {
                    &expected
                };
                assert_eq!(e.buffer.rope().to_string(), expected, "{source:?}, {key}");
            });
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.simulate_keystrokes("ctrl-r");
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn vim_open_below_matches_enter_at_the_line_end(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};
    cx.update(theme::init);
    for source in [
        "中文",
        "# Heading",
        "first\nsecond",
        "first\n\nsecond",
        "first\n## Heading",
        "> quote",
        "- item",
        "- [x] task",
    ] {
        let mut results = Vec::new();
        for keys in ["o", "shift-a enter"] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.vim.set_mode(Some(Mode::Normal));
            });
            visual.simulate_keystrokes(keys);
            results.push(editor.read_with(visual, |e, _| {
                (e.buffer.rope().to_string(), e.cursor, e.vim.mode())
            }));
            visual.update(|window, _| window.remove_window());
        }
        assert_eq!(results[0], results[1], "{source:?}");
    }
}

#[gpui::test]
fn splitting_prose_keeps_vim_open_and_literal_line_breaks_distinct(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};

    cx.update(theme::init);
    for (source_mode, mode, keys, resulting_mode, row, eols) in [
        (true, None, "end shift-enter", None, 1, 2),
        (false, Some(Mode::Normal), "o", Some(Mode::Insert), 2, 2),
        (
            false,
            Some(Mode::Replace),
            "end shift-enter",
            Some(Mode::Replace),
            2,
            2,
        ),
    ] {
        let (editor, visual) = focused_editor(cx, "line1\nline2", |e| {
            e.source_mode = source_mode;
            e.vim.set_mode(mode);
        });
        visual.simulate_keystrokes(keys);
        editor.read_with(visual, |e, _| {
            let rope = e.buffer.rope();
            assert_eq!(rope.to_string(), format!("line1{}line2", "\n".repeat(eols)));
            assert_eq!(e.cursor, rope.line_to_char(row), "{mode:?}: {keys}");
            assert_eq!(e.vim.mode(), resulting_mode);
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn prose_continuation_spacing_handles_repeated_splits_and_neighboring_blocks(
    cx: &mut TestAppContext,
) {
    use crate::basic_shortcut_tests::focused_editor;

    cx.update(theme::init);
    for (source, keys, draft, filled, rows, gaps) in [
        (
            "line1\n\nline2",
            "end shift-enter shift-enter",
            "line1\n\n\n\nline2",
            "line1\n\nX\n\nline2",
            &[0, 2, 4][..],
            &[12., 12.][..],
        ),
        (
            "line1\n\nline2",
            "down home shift-enter",
            "line1\n\n\nline2",
            "line1\n\n\nXline2",
            &[0, 1, 3][..],
            &[0., 12.][..],
        ),
        (
            "line1\n\nline2",
            "right right shift-enter",
            "li\nne1\n\nline2",
            "li\nXne1\n\nline2",
            &[0, 1, 3][..],
            &[0., 12.][..],
        ),
        (
            "line1",
            "end shift-enter shift-enter",
            "line1\n\n",
            "line1\n\nX",
            &[0, 2][..],
            &[12.][..],
        ),
        (
            "line1\r\n\r\nline2",
            "end shift-enter enter",
            "line1\r\n\r\n\r\n\r\nline2",
            "line1\r\n\r\nX\r\n\r\nline2",
            &[0, 2, 4][..],
            &[12., 12.][..],
        ),
        (
            "line1",
            "end shift-enter enter",
            "line1\n\n",
            "line1\n\nX",
            &[0, 2][..],
            &[12.][..],
        ),
        (
            "line1",
            "end shift-enter shift-enter enter",
            "line1\n\n\n\n",
            "line1\n\n\n\nX",
            &[0, 2, 4][..],
            &[12., 12.][..],
        ),
        (
            "line1\n\nline2",
            "end shift-enter backspace",
            "line1\n\nline2",
            "line1X\n\nline2",
            &[0, 2][..],
            &[12.][..],
        ),
        (
            "> line1\n> \n> line2",
            "end shift-enter",
            "> line1\n> \n> \n> line2",
            "> line1\n> X\n> \n> line2",
            &[0, 1, 3][..],
            &[0., 12.][..],
        ),
        (
            "line1\n\n\nline2",
            "end shift-enter",
            "line1\n\n\n\n\nline2",
            "line1\nX\n\n\n\nline2",
            &[0, 1, 3, 5][..],
            &[0., 12., 12.][..],
        ),
    ] {
        let (editor, visual) = focused_editor(cx, source, |e| e.vim.set_mode(None));
        visual.simulate_resize(size(px(900.), px(650.)));
        let check = |e: &Editor, expected: &str| {
            assert_eq!(e.buffer.rope().to_string(), expected, "{source:?}, {keys}");
            assert_eq!(
                e.painted.iter().map(|row| row.row).collect::<Vec<_>>(),
                rows,
                "{source:?}, {keys}"
            );
            for (pair, gap) in e.painted.windows(2).zip(gaps) {
                assert_eq!(
                    pair[1].bounds.top() - pair[0].bounds.bottom(),
                    px(*gap),
                    "{source:?}, {keys}"
                );
            }
        };
        visual.simulate_keystrokes(keys);
        editor.read_with(visual, |e, _| check(e, draft));
        visual.simulate_input("X");
        editor.read_with(visual, |e, _| check(e, filled));
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn prose_continuation_history_and_vim_repeat_keep_the_gap_in_place(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};

    cx.update(theme::init);
    for keys in ["o", "a shift-enter"] {
        let source = "First\n\nSecond\n\nThird";
        let (editor, visual) = focused_editor(cx, source, |e| e.vim.set_mode(Some(Mode::Normal)));
        visual.simulate_resize(size(px(900.), px(650.)));
        let check = |e: &Editor, expected: &str, row: usize| {
            let rope = e.buffer.rope();
            assert_eq!(rope.to_string(), expected);
            assert_eq!(rope.char_to_line(e.cursor), row);
            let [left, draft, next] = e
                .painted
                .windows(3)
                .find(|rows| rows[1].row == row)
                .unwrap()
            else {
                unreachable!()
            };
            assert_eq!(
                draft.bounds.top() - left.bounds.bottom(),
                px(if keys == "o" { 12. } else { 0. })
            );
            assert_eq!(next.bounds.top() - draft.bounds.bottom(), px(12.));
        };
        visual.simulate_keystrokes(&format!("$ {keys} escape u"));
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), source)
        });
        visual.simulate_keystrokes("ctrl-r");
        editor.read_with(visual, |e, _| {
            if keys == "o" {
                check(e, "First\n\n\n\nSecond\n\nThird", 2);
            } else {
                check(e, "First\n\n\nSecond\n\nThird", 1);
            }
        });
        visual.simulate_keystrokes("j $ .");
        editor.read_with(visual, |e, _| {
            if keys == "o" {
                check(e, "First\n\n\n\nSecond\n\n\n\nThird", 6);
            } else {
                check(e, "First\n\n\nSecond\n\n\nThird", 4);
            }
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn inserting_a_paragraph_reserves_both_gaps_before_the_first_character(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for eol in ["\n", "\r\n"] {
        let source = format!("Alpha{eol}{eol}Beta");
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, &source, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(900.), px(650.)));
        editor.read_with(visual, |e, _| {
            assert_eq!(
                e.painted.iter().map(|item| item.row).collect::<Vec<_>>(),
                [0, 2]
            );
            let (a, b) = (&e.painted[0], &e.painted[1]);
            assert_eq!(b.bounds.top() - a.bounds.bottom(), px(12.));
            assert_eq!(
                e.hit_test(point(b.origin.x, a.bounds.bottom() + px(6.))),
                Some(e.buffer.rope().line_to_char(2))
            );
        });
        for (key, row) in [("down", 2), ("up", 0), ("end right", 2), ("left", 0)] {
            visual.simulate_keystrokes(key);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().char_to_line(e.cursor), row);
                assert_eq!(e.buffer.rope().to_string(), source);
            });
        }
        visual.simulate_keystrokes("end enter");
        let geometry = |e: &Editor| {
            assert_eq!(
                e.painted.iter().map(|item| item.row).collect::<Vec<_>>(),
                [0, 2, 4]
            );
            let (a, draft, b) = (&e.painted[0], &e.painted[1], &e.painted[2]);
            assert_eq!(draft.bounds.size.height, px(24.));
            assert_eq!(draft.bounds.top() - a.bounds.bottom(), px(12.));
            assert_eq!(b.bounds.top() - draft.bounds.bottom(), px(12.));
            (draft.origin.y, b.origin.y)
        };
        let before = editor.read_with(visual, |e, _| {
            assert_eq!(
                e.buffer.rope().to_string(),
                format!("Alpha{}Beta", eol.repeat(4))
            );
            assert_eq!(e.cursor, e.buffer.rope().line_to_char(2));
            geometry(e)
        });
        visual.simulate_input("X");
        editor.read_with(visual, |e, _| {
            assert_eq!(
                e.buffer.rope().to_string(),
                format!("Alpha{eol}{eol}X{eol}{eol}Beta")
            );
            assert_eq!(geometry(e), before);
        });
        editor.update(visual, |e, cx| {
            assert!(e.history_step(false, false, cx));
            assert_eq!(
                e.buffer.rope().to_string(),
                format!("Alpha{}Beta", eol.repeat(4))
            );
            assert!(e.history_step(false, false, cx));
            assert_eq!(e.buffer.rope().to_string(), source);
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn deleting_the_rendered_paragraph_break_joins_prose_in_one_edit(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (keys, eol) in [("end delete", "\n"), ("down home backspace", "\r\n")] {
        let source = format!("Alpha{eol}{eol}Beta");
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, &source, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_keystrokes(keys);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), "AlphaBeta");
            assert_eq!(e.cursor, 5);
        });
        editor.update(visual, |e, cx| {
            assert!(e.history_step(false, false, cx));
            assert_eq!(e.buffer.rope().to_string(), source);
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn paragraph_and_list_formatting_use_the_same_vertical_positions(cx: &mut TestAppContext) {
    use crate::Paragraph;

    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| {
            s.theme_style_override(theme::LIGHT_NAME).paragraph_margin = Some(19);
        });
    });
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, "Alpha\n\nBeta\n\nGamma", cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(900.), px(650.)));
    let geometry = |e: &Editor| {
        let rows = &e.painted;
        assert_eq!(
            rows.iter().map(|item| item.row).collect::<Vec<_>>(),
            [0, 2, 4]
        );
        let y = [rows[0].origin.y, rows[1].origin.y, rows[2].origin.y];
        assert_eq!(y[1] - y[0], px(24. + 19.));
        assert_eq!(y[2] - y[1], px(24. + 19.));
        y
    };
    let before = editor.read_with(visual, |e, _| geometry(e));
    for (style, all, source) in [
        (Paragraph::Unordered, false, "Alpha\n\n- Beta\n\nGamma"),
        (Paragraph::Ordered, true, "1. Alpha\n\n2. Beta\n\n3. Gamma"),
        (
            Paragraph::Task,
            true,
            "- [ ] Alpha\n\n- [ ] Beta\n\n- [ ] Gamma",
        ),
        (Paragraph::Body, true, "Alpha\n\nBeta\n\nGamma"),
    ] {
        editor.update(visual, |e, cx| {
            if all {
                e.anchor = 0;
                e.cursor = e.buffer.rope().len_chars();
            } else {
                e.cursor = e.line_end(2);
                e.anchor = e.cursor;
            }
            e.format_paragraph(style, cx);
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), source);
            assert_eq!(geometry(e), before);
        });
    }
}

#[gpui::test]
fn flush_left_prose_after_a_list_gets_the_shared_gap_with_or_without_a_blank(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| {
            s.theme_style_override(theme::LIGHT_NAME).paragraph_margin = Some(19);
        });
    });
    for separator in ["\n", "\n\n"] {
        let source = format!("test1\n- item1\n- item2{separator}test2\nmore");
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
        visual.simulate_resize(size(px(900.), px(650.)));
        editor.read_with(visual, |e, _| {
            let rows = &e.painted;
            let gap = |i: usize| rows[i + 1].origin.y - rows[i].origin.y - rows[i].layout.height();
            assert_eq!(rows.len(), 5, "{source:?}");
            for (i, expected) in [19., 19., 19., 0.].into_iter().enumerate() {
                assert_eq!(gap(i), px(expected), "{source:?}, visible boundary {i}");
            }
            assert!(rows[2].projection.bullet.is_some());
            assert!(rows[3].projection.bullet.is_none());
            assert_eq!(e.buffer.rope().to_string(), source);
            assert!(!e.is_dirty());
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn indented_lists_after_an_ordered_item_keep_their_gap(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| {
            let style = s.theme_style_override(theme::LIGHT_NAME);
            style.paragraph_margin = Some(19);
            style.quote_paragraph_margin = Some(23);
        });
    });
    for (source, gap) in [
        ("1. item\n  - subitem", 19.),
        ("1. item\n\n  - subitem", 19.),
        ("1. item\n   - subitem", 19.),
        ("> 1. item\n>   - subitem", 23.),
        ("1. item\n  continuation", 0.),
    ] {
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.simulate_resize(size(px(900.), px(650.)));
        editor.read_with(visual, |e, _| {
            let [item, next] = e.painted.as_slice() else {
                panic!("expected two visible rows for {source:?}");
            };
            assert_eq!(
                next.origin.y - item.origin.y - item.layout.height(),
                px(gap),
                "{source:?}"
            );
            assert_eq!(e.buffer.rope().to_string(), source);
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn the_empty_prose_line_after_a_list_has_its_gap_before_typing(cx: &mut TestAppContext) {
    use crate::basic_shortcut_tests::focused_editor;

    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| {
            let style = s.theme_style_override(theme::LIGHT_NAME);
            style.paragraph_margin = Some(19);
            style.quote_paragraph_margin = Some(23);
        });
    });
    for (source, keys, draft, input, expected_gap) in [
        ("- item", "end enter enter", "- item\n\n", "body", 19.),
        ("- item", "end shift-enter", "- item\n  ", "body", 0.),
        ("1. item\n", "ctrl-end", "1. item\n", "body", 19.),
        (
            "- [ ] item\r\n\r\n",
            "ctrl-end",
            "- [ ] item\r\n\r\n",
            "body",
            19.,
        ),
        ("> - item\n> ", "ctrl-end", "> - item\n> ", "body", 23.),
        ("- item\n  ", "ctrl-end", "- item\n  ", "body", 0.),
        ("- item\nbody\n", "ctrl-end", "- item\nbody\n", "more", 0.),
    ] {
        let (editor, visual) = focused_editor(cx, source, |e| e.vim.set_mode(None));
        visual.simulate_resize(size(px(900.), px(650.)));
        let positions = |e: &Editor| {
            let rows = &e.painted;
            let previous = &rows[rows.len() - 2];
            let current = rows.last().unwrap();
            assert_eq!(
                current.bounds.top() - previous.bounds.bottom(),
                px(expected_gap),
                "{draft:?}, {keys}"
            );
            assert_eq!(e.buffer.rope().char_to_line(e.cursor), current.row);
            (previous.origin.y, current.origin.y)
        };
        visual.simulate_keystrokes(keys);
        let before = editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), draft);
            positions(e)
        });
        let first = input.chars().next().unwrap().to_string();
        visual.simulate_keystrokes(&first);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), format!("{draft}{first}"));
            assert_eq!(positions(e), before);
        });
        visual.simulate_keystrokes("ctrl-z");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), draft);
            assert_eq!(positions(e), before);
        });
        visual.simulate_input(input);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), format!("{draft}{input}"));
            assert_eq!(positions(e), before);
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn compact_paragraphs_fill_the_viewport_at_a_large_font_size(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| {
            s.typography.buffer_font_size = 48;
            let style = s.theme_style_override(theme::LIGHT_NAME);
            style.line_height = Some(16);
            style.paragraph_margin = Some(0);
        });
    });
    let (editor, visual) = cx.add_window_view(|_, cx| {
        Editor::with_contents(None, &"Short paragraph\n\n".repeat(150), cx)
    });
    visual.simulate_resize(size(px(1200.), px(1800.)));
    visual.draw(point(px(0.), px(0.)), size(px(1200.), px(1800.)), |_, _| {
        editor.clone().into_any_element()
    });
    editor.read_with(visual, |e, _| {
        assert!(
            e.painted
                .iter()
                .all(|row| row.bounds.size.height >= px(16.))
        );
        assert!(e.painted.last().unwrap().bounds.bottom() >= e.bounds.unwrap().bottom());
    });
}

#[gpui::test]
fn top_level_containers_code_and_previews_share_one_boundary(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| {
            let style = s.theme_style_override(theme::LIGHT_NAME);
            style.paragraph_margin = Some(8);
            style.quote_margin = Some(13);
            style.table_margin = Some(29);
            style.code_margin = Some(19);
            style.mermaid_margin = Some(11);
            style.rule_margin = Some(9);
            style.image_margin = Some(7);
        });
    });
    let text = [
        "Before",
        "",
        "- one",
        "  - nested",
        "- two",
        "",
        "> quote",
        "> ",
        "> again",
        "",
        "| a | b |",
        "| --- | --- |",
        "| c | d |",
        "After table without a pipe",
        "```text",
        "first",
        "",
        "second",
        "```",
        "",
        "```rust",
        "third",
        "```",
        "After code",
        "***",
        "After rule",
        "![[test.png]]",
        "After image",
        "",
        "```mermaid",
        "flowchart LR",
        "A-->B",
        "```",
        "After diagram",
    ]
    .join("\n");
    let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, &text, cx));
    let draw = |visual: &mut gpui::VisualTestContext| {
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(1800.)), |_, _| {
            editor.clone().into_any_element()
        });
    };
    draw(visual);
    editor.read_with(visual, |e, _| {
        let row = |n| {
            e.painted
                .iter()
                .find(|item| item.row == n)
                .unwrap_or_else(|| panic!("missing row {n}"))
        };
        let gap = |a, b| row(b).bounds.top() - row(a).bounds.bottom();
        let code = |n| row(n).code_background_bounds(&e.typography.document);
        assert_eq!(gap(0, 2), px(8.));
        for (a, b) in [(2, 3), (3, 4)] {
            assert_eq!(row(b).origin.y - row(a).bounds.bottom(), px(8.));
        }
        assert_eq!(gap(4, 6), px(13.), "count the quote boundary once");
        assert!(!e.painted.iter().any(|row| row.row == 7));
        assert_eq!(gap(6, 8), px(12.), "only the inner paragraph gap");
        assert_eq!(gap(8, 10), px(29.), "column controls use the same gap");
        assert_eq!(gap(10, 12), px(0.));
        assert_eq!(gap(12, 13), px(29.));
        assert_eq!(code(15).top() - row(13).bounds.bottom(), px(19.));
        assert_eq!(row(16).bounds.size.height, px(21.), "blank inside code");
        assert_eq!(
            code(21).top() - code(17).bottom(),
            px(19.),
            "adjacent fences share one margin"
        );
        assert_eq!(row(23).bounds.top() - code(21).bottom(), px(19.));
        assert!(row(24).projection.rule);
        assert_eq!(gap(23, 24), px(9.));
        assert_eq!(gap(24, 25), px(9.));
        assert!(row(26).image.is_some());
        assert_eq!(gap(25, 26), px(7.));
        assert_eq!(gap(26, 27), px(7.));
        assert!(row(29).diagram.as_ref().is_some_and(|p| p.collapsed));
        assert_eq!(gap(27, 29), px(11.));
        assert_eq!(gap(29, 33), px(11.));
        assert_eq!(e.buffer.rope().to_string(), text);
    });
    visual.update(|_, cx| {
        settings::update(cx, |s| {
            s.theme_style_override(theme::LIGHT_NAME).table_margin = Some(0);
        });
    });
    draw(visual);
    editor.read_with(visual, |e, cx| {
        let row = |n| e.painted.iter().find(|item| item.row == n).unwrap();
        assert_eq!(
            row(10).bounds.top() - row(8).bounds.bottom(),
            ui::scaled(crate::interaction::TABLE_HANDLE_HEIGHT, cx)
        );
        assert_eq!(row(13).bounds.top(), row(12).bounds.bottom());
    });
}

#[gpui::test]
fn quote_theme_geometry_aligns_and_reflows_without_editing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |value| value.theme = settings::Appearance::Dark);
    });
    let text = "body\n> quoted\n> > nested\n> ```rust\n> code\n> ```\nlast";
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, text, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.draw(point(px(0.), px(0.)), size(px(1200.), px(900.)), |_, _| {
        editor.clone().into_any_element()
    });
    for (padding, border) in [(8, 3), (4, 2), (0, 1)] {
        visual.update(|_, cx| {
            settings::update(cx, |value| {
                let style = value.theme_style_override(theme::DARK_NAME);
                style.quote_padding = Some(padding);
                style.quote_border_width = Some(border);
            })
        });
        visual.run_until_parked();
        visual.update(|_, cx| {
            let e = editor.read(cx);
            let style = &e.typography.document;
            let body = e.painted.iter().find(|row| row.row == 0).unwrap();
            for (source_row, depth) in [(1, 1), (2, 2)] {
                let row = e.painted.iter().find(|row| row.row == source_row).unwrap();
                assert_eq!(row.bounds.left(), body.origin.x);
                assert_eq!(row.bounds.right(), body.bounds.right());
                assert_eq!(row.quote_border_bounds(0, style).left(), body.origin.x);
                assert_eq!(
                    row.origin.x - row.quote_border_bounds(depth - 1, style).right(),
                    px(f32::from(padding))
                );
                assert_eq!(
                    row.layout
                        .index_at(row.position(row.source_byte) - row.origin),
                    row.projection.source_to_display(0)
                );
            }
            let code = e.painted.iter().find(|row| row.row == 4).unwrap();
            assert_eq!(
                code.code_background_bounds(style).left(),
                body.origin.x + px(style.quote_indent())
            );
            assert_eq!(e.buffer.rope().to_string(), text);
            assert!(!e.is_dirty());
        });
    }
    visual.update(|_, cx| settings::update(cx, |value| value.theme = settings::Appearance::Light));
    visual.run_until_parked();
    visual.update(|_, cx| {
        assert_eq!(
            editor.read(cx).typography.document.quote_padding,
            theme::LIGHT.markdown.quote_padding
        )
    });
}

#[gpui::test]
fn quote_borders_follow_the_rendered_list_body_not_the_source_indent(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for source in [
        "- item \n    > [!NOTE]\n    > hello\n    \n- item \n  > [!NOTE]\n  > hello",
        "9.   item\n   > [!NOTE]\n   > hello\n\n10. item\n    > [!NOTE]\n    > hello",
        "- [x] item\n  > [!NOTE]\n  > hello\n\n- [ ] item\n    > [!NOTE]\n    > hello",
        "-   item\n    > [!NOTE]\n    > hello\n\n-    item\n    > [!NOTE]\n    > hello",
        "-  item\n  > [!NOTE]\n  > hello\n\n-     item\n  > [!NOTE]\n  > hello",
        "- [ ]   item\n  > [!NOTE]\n  > hello\n\n- [x] item\n  > [!NOTE]\n  > hello",
    ] {
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.simulate_resize(size(px(900.), px(700.)));
        editor.read_with(visual, |e, _| {
            let row = |n| e.painted.iter().find(|row| row.row == n).unwrap();
            let style = &e.typography.document;
            assert_eq!(row(0).origin.x, row(4).origin.x);
            for item in [0, 4] {
                let left = row(item).origin.x;
                for n in [item + 1, item + 2] {
                    let quote = row(n);
                    assert_eq!(quote.projection.alert, Some(language::AlertKind::Note));
                    assert_eq!(
                        quote.quote_border_bounds(0, style).left(),
                        left,
                        "{source:?}"
                    );
                    assert_eq!(quote.bounds.right(), row(item).bounds.right());
                    assert!(quote.marker.is_none());
                }
                assert_eq!(row(item + 2).origin.x, left + px(style.quote_indent()));
            }
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn list_indent_moves_the_whole_quote_but_not_its_inner_padding(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let source = "- item\n  - subitem\n    - list\n      > [!note]\n      > info\n      > > nested\n      >   - inside\n      >     continued";
    let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
    visual.simulate_resize(size(px(900.), px(700.)));
    editor.read_with(visual, |e, _| {
        let row = |n| e.painted.iter().find(|row| row.row == n).unwrap();
        let style = &e.typography.document;
        let left = row(2).origin.x;
        assert_eq!(row(3).projection.rich.text, "Note");
        assert_eq!(row(4).projection.rich.text, "info");
        for n in 3..=7 {
            let quote = row(n);
            assert_eq!(quote.bounds.left(), left, "background at row {n}");
            assert_eq!(quote.bounds.right(), row(0).bounds.right());
            assert_eq!(quote.quote_border_bounds(0, style).left(), left);
        }
        let icon = row(3).alert_icon_bounds(e.typography.buffer_font_size);
        assert_eq!(icon.left(), row(4).origin.x);
        assert!(row(3).origin.x > icon.right());
        for (n, depth) in [(4, 1), (5, 2)] {
            assert_eq!(
                row(n).origin.x - row(n).quote_border_bounds(depth - 1, style).right(),
                px(f32::from(style.quote_padding))
            );
        }
        assert_eq!(row(6).origin.x, row(7).origin.x);
    });
}

#[gpui::test]
fn warning_in_a_list_starts_after_the_quote_margin(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let source = "- item\n  > [!warning]\n  > hello\n  > \n  > note";
    let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
    visual.simulate_resize(size(px(900.), px(700.)));
    editor.read_with(visual, |e, _| {
        let row = |n| e.painted.iter().find(|row| row.row == n).unwrap();
        let warning = row(1);
        assert_eq!(
            warning.bounds.top() - row(0).bounds.bottom(),
            px(f32::from(e.typography.document.quote_margin))
        );
        assert_eq!(warning.quote_paint_bounds(0), warning.bounds);
        assert_eq!(row(2).bounds.top(), warning.bounds.bottom());
        assert_eq!(row(4).quote_paint_bounds(0).top(), row(2).bounds.bottom());
    });
}

#[gpui::test]
fn warning_background_fills_only_the_gap_inside_the_quote(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let source = "Outside\n\n> [!warning]\n> hello\n> \n> note";
    let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
    visual.simulate_resize(size(px(900.), px(700.)));
    editor.read_with(visual, |e, _| {
        let row = |n| e.painted.iter().find(|row| row.row == n).unwrap();
        let (warning, hello, note) = (row(2), row(3), row(5));
        assert!(warning.bounds.top() > row(0).bounds.bottom());
        assert_eq!(warning.quote_paint_bounds(0), warning.bounds);
        assert!(note.bounds.top() > hello.bounds.bottom());
        let background = note.quote_paint_bounds(0);
        assert_eq!(background.top(), hello.bounds.bottom());
        assert_eq!(background.bottom(), note.bounds.bottom());
        assert_eq!(background.left(), hello.bounds.left());
        assert_eq!(background.right(), hello.bounds.right());
    });
}

#[gpui::test]
fn quote_paragraph_spacing_is_independent_and_fills_the_border(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| {
            let style = s.theme_style_override(theme::LIGHT_NAME);
            style.paragraph_margin = Some(8);
            style.quote_margin = Some(13);
            style.quote_paragraph_margin = Some(19);
        });
    });
    let source = "Outside\n\nOther\n\n> One\n> \n> Two\n> - Alpha\n> \n> - Beta\n>   continued\n> Three\n> Same paragraph\n\nOutside again";
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, source, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(900.), px(740.)));
    let check = |e: &Editor, inner: f32| {
        let rows = &e.painted;
        let row = |n| rows.iter().find(|row| row.row == n).unwrap();
        for separator in [1, 3, 5, 8, 13] {
            assert!(rows.iter().all(|row| row.row != separator));
            assert_eq!(e.scroll_heights.height(separator), 0.);
        }
        for (a, b, gap) in [
            (0, 2, 8.),
            (2, 4, 13.),
            (4, 6, inner),
            (6, 7, inner),
            (7, 9, inner),
            (9, 10, 0.),
            (10, 11, inner),
            (11, 12, 0.),
            (12, 14, 13.),
        ] {
            assert_eq!(
                row(b).origin.y - row(a).bounds.bottom(),
                px(gap),
                "{a}->{b}"
            );
        }
        let border = |n| row(n).quote_border_bounds(0, &e.typography.document);
        assert_eq!(border(4).top(), row(4).bounds.top(), "exterior margin");
        for (a, b) in [(4, 6), (6, 7), (7, 9), (9, 10), (10, 11), (11, 12)] {
            assert_eq!(border(a).bottom(), border(b).top(), "{a}->{b}");
        }
        assert_eq!(e.buffer.rope().to_string(), source);
        assert!(!e.is_dirty());
    };
    editor.read_with(visual, |e, _| check(e, 19.));
    visual.update(|_, cx| {
        settings::update(cx, |s| {
            s.theme_style_override(theme::LIGHT_NAME)
                .quote_paragraph_margin = Some(0);
        });
    });
    visual.run_until_parked();
    editor.read_with(visual, |e, _| check(e, 0.));
    visual.simulate_keystrokes("down down down");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.buffer.rope().char_to_line(e.cursor), 6)
    });
}

#[gpui::test]
fn toggling_list_markers_inside_a_quote_keeps_paragraph_geometry(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let source = "> Before\n> \n> Unchanged text\n> \n> After";
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, source, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(900.), px(700.)));
    visual.simulate_keystrokes("down home");
    let geometry = |e: &Editor| {
        assert_eq!(e.buffer.rope().char_to_line(e.cursor), 2);
        assert_eq!(
            e.painted.iter().map(|r| r.row).collect::<Vec<_>>(),
            [0, 2, 4]
        );
        e.painted.iter().map(|r| r.origin.y).collect::<Vec<_>>()
    };
    let initial = editor.read_with(visual, |e, _| geometry(e));
    for marker in ["-", "*"] {
        visual.simulate_input(marker);
        editor.read_with(visual, |e, _| {
            assert_eq!(geometry(e), initial);
            assert!(e.painted[1].projection.bullet.is_none());
        });
        visual.simulate_keystrokes("space");
        editor.read_with(visual, |e, _| {
            assert_eq!(geometry(e), initial);
            assert!(e.painted[1].projection.bullet.is_some());
        });
        visual.simulate_keystrokes("backspace");
        editor.read_with(visual, |e, _| {
            assert_eq!(geometry(e), initial);
            assert_eq!(e.buffer.rope().to_string(), source);
            assert!(e.painted[1].projection.bullet.is_none());
        });
    }
}

#[gpui::test]
fn block_line_heights_and_code_edges_reflow_independently(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |value| value.theme = settings::Appearance::Dark);
    });
    let text = "body\n# title\n- item\n> quote\n| A | B |\n| --- | --- |\n| c | d |\n```rust\nlet x = 1;\n```\n";
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, text, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.draw(point(px(0.), px(0.)), size(px(1200.), px(1200.)), |_, _| {
        editor.clone().into_any_element()
    });
    visual.run_until_parked();
    visual.update(|_, cx| {
        let e = editor.read(cx);
        let body = e.painted.iter().find(|row| row.row == 0).unwrap();
        let code = e.painted.iter().find(|row| row.row == 8).unwrap();
        assert_eq!(code.layout.line_height(), 21.);
        assert_eq!(
            code.code_background_bounds(&e.typography.document).left(),
            body.origin.x
        );
        assert_eq!(
            code.code_background_bounds(&e.typography.document).right(),
            body.bounds.right()
        );
        assert_eq!(code.origin.x, body.origin.x + px(12.));
        settings::update(cx, |value| {
            let style = value.theme_style_override(theme::DARK_NAME);
            style.code_line_height = Some(26);
            style.heading_line_height = Some(42);
            style.list_line_height = Some(28);
            style.quote_line_height = Some(30);
            style.table_line_height = Some(24);
        });
    });
    visual.run_until_parked();
    visual.update(|_, cx| {
        let e = editor.read(cx);
        for (source_row, expected) in [
            (0, 24.),
            (1, 42.),
            (2, 28.),
            (3, 30.),
            (4, 24.),
            (6, 24.),
            (8, 26.),
        ] {
            let row = e.painted.iter().find(|row| row.row == source_row).unwrap();
            assert_eq!(
                row.layout.line_height(),
                expected,
                "source row {source_row}"
            );
            if row.table.is_some() {
                assert_eq!(row.bounds.size.height, px(expected + 8.));
            }
            let byte = row.source_byte;
            assert_eq!(
                row.layout.index_at(row.position(byte) - row.origin),
                row.projection.source_to_display(0)
            );
        }
        assert_eq!(e.buffer.rope().to_string(), text);
        assert!(!e.is_dirty());
    });
}

#[gpui::test]
fn context_menu_keyboard_formats_and_keeps_undo_redo(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, "hello", cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.open_menu(point(px(0.), px(0.)), window, cx);
            editor.anchor = 0;
            editor.cursor = 5;
        });
    });
    visual.simulate_keystrokes("right ctrl-n ctrl-p enter");
    visual.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            assert!(editor.context_menu.is_none());
            assert_eq!(editor.buffer.rope().to_string(), "**hello**");
            // Removing Undo/Redo from the menu must not remove their commands.
            editor.execute(crate::interaction::Command::Undo, cx);
            assert_eq!(editor.buffer.rope().to_string(), "hello");
            editor.execute(crate::interaction::Command::Redo, cx);
            assert_eq!(editor.buffer.rope().to_string(), "**hello**");
            editor.open_menu(point(px(0.), px(0.)), window, cx);
        });
    });
    visual.simulate_keystrokes("right escape");
    editor.read_with(visual, |editor, _| assert!(editor.context_menu.is_some()));
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |editor, _| assert!(editor.context_menu.is_none()));
}

#[gpui::test]
fn context_menu_separators_leave_space_around_command_backgrounds(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, "hello", cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(800.), px(600.)));
    visual.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.open_menu(editor.bounds.unwrap().origin, window, cx);
        });
    });
    let before = visual.debug_bounds("menu-command-2").unwrap();
    let separator = visual.debug_bounds("menu-separator-3").unwrap();
    let after = visual.debug_bounds("menu-command-3").unwrap();
    assert_eq!(separator.top() - before.bottom(), px(4.));
    assert_eq!(after.top() - separator.bottom(), px(4.));
    visual.simulate_keystrokes("right");
    let before = visual.debug_bounds("submenu-command-4").unwrap(); // Highlight
    let separator = visual.debug_bounds("submenu-separator-5").unwrap();
    let after = visual.debug_bounds("submenu-command-5").unwrap(); // Clear formatting
    assert_eq!(separator.top() - before.bottom(), px(4.));
    assert_eq!(after.top() - separator.bottom(), px(4.));
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn context_menu_submenu_fits_bottom_right_and_dismisses(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, "hello", cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(800.), px(600.)));
    visual.draw(point(px(0.), px(0.)), size(px(800.), px(600.)), |_, _| {
        editor.clone().into_any_element()
    });
    visual.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.open_menu(point(px(790.), px(590.)), window, cx);
        });
    });
    visual.run_until_parked();
    let row = visual.debug_bounds("menu-command-0").unwrap();
    visual.simulate_click(row.center(), Default::default());
    visual.run_until_parked();
    let root = visual.debug_bounds("menu-command-0").unwrap();
    let child = visual.debug_bounds("submenu-command-0").unwrap();
    assert!(child.right() <= root.left());
    assert!(child.left() >= px(0.));
    assert!(child.bottom() <= px(600.));
    visual.simulate_click(point(px(20.), px(20.)), Default::default());
    visual.update(|_, cx| assert!(editor.read(cx).context_menu.is_none()));
}

#[gpui::test]
fn ui_zoom_scales_chrome_without_changing_document_font_or_content(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |value| value.theme = settings::Appearance::Dark);
    });
    let text = "alpha beta\nsecond line";
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, text, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(1400.), px(900.)));
    visual.draw(point(px(0.), px(0.)), size(px(1400.), px(900.)), |_, _| {
        editor.clone().into_any_element()
    });
    let old_status = visual.debug_bounds("status-bar").unwrap();
    let (old_glyph, dpi) = visual.update(|window, cx| {
        (
            editor.read(cx).painted[0].layout.position(5).x,
            window.scale_factor(),
        )
    });
    visual.update(|_, cx| {
        settings::update(cx, |value| {
            value.interface.ui_scale = 150;
            value.interface.ui_font_family = "DejaVu Sans Mono".into();
        })
    });
    visual.run_until_parked();
    let status = visual.debug_bounds("status-bar").unwrap();
    assert_eq!(status.size.height, old_status.size.height * 1.5);
    visual.update(|window, cx| {
        let editor = editor.read(cx);
        assert_eq!(window.scale_factor(), dpi);
        assert_eq!(editor.painted[0].layout.position(5).x, old_glyph);
        assert_eq!(editor.painted[0].layout.line_height(), 24.);
        assert_eq!(editor.buffer.rope().to_string(), text);
        assert!(!editor.is_dirty());
    });
    visual.simulate_keystrokes("ctrl-f");
    visual.simulate_input("alpha");
    let query = visual.debug_bounds("search-query-container").unwrap();
    assert_eq!(query.size.height, px(48.));
    let toggle = visual.debug_bounds("search-case").unwrap();
    assert_eq!(toggle.size, size(px(30.), px(30.)));
    visual.simulate_click(toggle.center(), Default::default());
    let close = visual.debug_bounds("search-close").unwrap();
    visual.simulate_click(close.center(), Default::default());
    assert!(visual.debug_bounds("search-query-container").is_none());
    visual.update(|window, cx| {
        assert_eq!(editor.read(cx).buffer.rope().to_string(), text);
        window.remove_window();
    });
}

#[gpui::test]
fn document_zoom_shortcuts_reflow_markdown_and_plain_text_without_edits(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let markdown = "alpha beta\n\n```rust\nlet value = 42;\n```\n";
    let code = "fn main() {\n    let value = 42;\n}\n";
    for (is_markdown, source_mode, text, code_row) in [
        (true, false, markdown, 3),
        (true, true, markdown, 3),
        (false, true, code, 1),
    ] {
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::create(None, text, is_markdown, cx);
            editor.source_mode = source_mode;
            (editor.anchor, editor.cursor) = (1, 3);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(1000.), px(600.)));
        visual.run_until_parked();
        let measure = |e: &Editor, _: &gpui::App| {
            [0, code_row].map(|row| {
                let layout = &e
                    .painted
                    .iter()
                    .find(|item| item.row == row)
                    .unwrap()
                    .layout;
                (layout.position(5).x, layout.line_height())
            })
        };
        let base = editor.read_with(visual, measure);
        let (revision, typography) = editor.read_with(visual, |e, cx| {
            (
                e.buffer.snapshot().revision,
                settings::get(cx).typography.clone(),
            )
        });
        let mut previous = base;
        for key in ["ctrl-=", "ctrl-+", "ctrl-shift-=", "cmd-+"] {
            visual.simulate_keystrokes(key);
            let current = editor.read_with(visual, measure);
            for ((width, height), (previous_width, previous_height)) in
                current.into_iter().zip(previous)
            {
                assert!(width > previous_width && height > previous_height, "{key}");
            }
            previous = current;
        }
        visual.simulate_keystrokes("ctrl-alt-= ctrl-shift--");
        assert_eq!(editor.read_with(visual, measure), previous);
        visual.simulate_keystrokes("ctrl-- ctrl-- ctrl-- cmd--");
        assert_eq!(editor.read_with(visual, measure), base);
        editor.read_with(visual, |e, cx| {
            assert_eq!(e.buffer.snapshot().revision, revision);
            assert_eq!(e.selection(), 1..3);
            assert_eq!(e.buffer.rope().to_string(), text);
            assert!(!e.is_dirty());
            assert_eq!(settings::get(cx).typography, typography);
        });
        // Bare punctuation is still text input, not a zoom shortcut.
        visual.simulate_keystrokes("end + - =");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), text.replacen('\n', "+-=\n", 1));
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn live_typography_reflows_prose_code_tables_and_ime_without_edits(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |value| value.theme = settings::Appearance::Dark);
    });
    let text = "# Heading 😀\nalpha beta gamma delta alpha beta gamma delta\n\n| A | B |\n| --- | --- |\n| 中文😀 | value |\n\n```rust\nlet x = 1;\n```\nend";
    for source in [false, true] {
        cx.update(|cx| {
            settings::update(cx, |value| {
                value.typography = Default::default();
                value.source_mode = source;
            })
        });
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, text, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(1200.)), |_, _| {
            editor.clone().into_any_element()
        });
        let old_width = visual.update(|_, cx| {
            let row = editor
                .read(cx)
                .painted
                .iter()
                .find(|row| row.row == 1)
                .unwrap();
            row.layout.position(5).x
        });
        visual.update(|_, cx| {
            editor.update(cx, |editor, cx| {
                editor.cursor = 6;
                editor.anchor = 2;
                editor.caret_reveal = None;
                settings::update(cx, |value| {
                    value.typography.buffer_font_family = "DejaVu Sans Mono".into();
                    value.typography.code_font_family = Some("DejaVu Sans".into());
                    value.typography.buffer_font_size = 28;
                    value.typography.code_font_size = 24;
                    value.theme_style_override(theme::DARK_NAME).line_height = Some(48);
                    value
                        .theme_style_override(theme::DARK_NAME)
                        .code_line_height = Some(48);
                });
            });
        });
        visual.run_until_parked();
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                assert_eq!(editor.buffer.rope().to_string(), text);
                assert!(!editor.is_dirty());
                assert_eq!(
                    (editor.anchor, editor.cursor, editor.source_mode),
                    (2, 6, source)
                );
                let row = editor.painted.iter().find(|row| row.row == 1).unwrap();
                assert!(row.layout.position(5).x > old_width);
                assert!(row.layout.line_height() >= 48.);
                let code = editor.painted.iter().find(|row| row.row == 8).unwrap();
                assert!(code.layout.line_height() >= 48.);
                if source {
                    assert!(editor.source_gutter > px(crate::GUTTER));
                    assert!(row.origin.x >= editor.bounds.unwrap().left() + editor.source_gutter);
                }
                if !source {
                    assert!(
                        editor
                            .painted
                            .iter()
                            .any(|row| row.table.is_some() && row.bounds.size.height >= px(56.))
                    );
                }
                // Source positions and the OS's UTF-16 coordinates share the new
                // measured line height and point mapping, including a surrogate pair.
                // Pick an ASCII glyph after the emoji: the test platform can give
                // unsupported emoji glyphs zero advance, making their edge ambiguous.
                let ch = text.lines().next().unwrap().chars().count() + 1 + 3;
                let utf16 = editor.buffer.rope().char_to_utf16_cu(ch);
                let bounds = editor
                    .bounds_for_range(utf16..utf16, editor.bounds.unwrap(), window, cx)
                    .unwrap();
                let index = editor
                    .character_index_for_point(bounds.origin + point(px(0.), px(1.)), window, cx)
                    .unwrap();
                assert_eq!(index, utf16);
                assert!(bounds.size.height >= px(48.));
                window.remove_window();
            })
        });
    }
}

#[gpui::test]
fn typography_preserves_scrolled_anchor_folds_and_undo(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |value| value.theme = settings::Appearance::Dark);
    });
    let text = "ordinary line\n".repeat(100);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, &text, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_input("edit");
    visual.update(|_, cx| {
        editor.update(cx, |editor, cx| {
            editor.top = 40;
            editor.top_offset = 8.5;
            editor.caret_reveal = None;
            editor.folded_sections = std::iter::once(2..5).collect();
            editor.scroll_heights.record(90, 0, 999., 1);
            let revision = editor.buffer.snapshot().revision;
            settings::update(cx, |value| {
                value.theme_style_override(theme::DARK_NAME).line_height = Some(48)
            });
            editor.sync_typography(cx);
            assert_eq!(editor.buffer.snapshot().revision, revision);
            assert_eq!(editor.top, 40);
            assert_eq!(editor.top_offset, 17.);
            assert_eq!(editor.folded_sections, vec![2..5]);
            assert_eq!(editor.scroll_heights.height(90), 48.);
            assert!(editor.is_dirty());
        })
    });
    visual.run_until_parked();
    visual.update(|_, cx| assert_eq!(editor.read(cx).top, 40));
    for _ in 0..4 {
        visual.simulate_keystrokes("ctrl-z");
    }
    visual.update(|window, cx| {
        assert_eq!(editor.read(cx).buffer.rope().to_string(), text);
        window.remove_window();
    });
}

#[gpui::test]
fn variable_heading_height_does_not_skip_the_previous_line(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |value| value.theme = settings::Appearance::Dark);
        settings::update(cx, |value| {
            value.typography.buffer_font_size = 32;
            value.theme_style_override(theme::DARK_NAME).line_height = Some(16);
        });
    });
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let mut editor = Editor::with_contents(None, "first\nsecond\n# heading", cx);
        editor.cursor = 15;
        editor.anchor = 15;
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_keystrokes("up");
    visual.update(|window, cx| {
        let editor = editor.read(cx);
        assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 1);
        let last = editor.painted.iter().find(|row| row.row == 2).unwrap();
        assert_eq!(
            editor.scroll_heights.last_line_height(),
            last.layout.line_height() as f64
        );
        window.remove_window();
    });
}

#[gpui::test]
fn unavailable_families_and_extreme_valid_sizes_still_layout(cx: &mut TestAppContext) {
    use gpui::AppContext;
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, "# 标题\nsome `inline code`\n", cx);
        window.focus(&editor.focus, cx);
        editor
    });
    let dir = tempfile::tempdir().unwrap();
    visual.update(|_, cx| {
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |value| {
            value.theme = settings::Appearance::Dark;
            value.typography.buffer_font_family = "Note Missing Font For Fallback Test".into();
            value.typography.code_font_family =
                Some("Note Missing Code Font For Fallback Test".into());
            value.typography.buffer_font_size = 48;
            value.typography.code_font_size = 10;
            value.theme_style_override(theme::DARK_NAME).line_height = Some(16);
        });
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        let editor = editor.read(cx);
        for row in &editor.painted {
            assert!(row.layout.height() > px(0.));
            assert!(row.bounds.size.height >= row.layout.height());
        }
        assert!(editor.painted[0].layout.line_height() > editor.painted[1].layout.line_height());
        // New entities receive the same typography immediately.
        let next = cx.new(Editor::empty);
        assert_eq!(
            next.read(cx).typography,
            settings::get(cx).resolved_typography(&theme::theme(cx))
        );
        window.remove_window();
    });
}
