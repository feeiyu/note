use crate::Editor;
use gpui::TestAppContext;

#[gpui::test]
fn vim_zero_targets_list_body_at_every_depth(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, multi_cursor::Endpoints, vim::Mode};
    cx.update(theme::init);
    for eol in ["\n", "\r\n"] {
        for source_mode in [false, true] {
            for item in [
                "- item",
                "  - subitem",
                "    - 中文",
                "> - quoted",
                "  - [x] task",
                "- - nested",
            ] {
                let source = format!("- parent{eol}{item}");
                let row_start = "- parent".chars().count() + eol.len();
                let body = item.rfind(' ').unwrap() + 1;
                let expected = if source_mode {
                    row_start
                } else {
                    row_start + body
                };
                for visual_mode in [false, true] {
                    let (editor, visual) = focused_editor(cx, &source, |e| {
                        e.source_mode = source_mode;
                        e.vim.set_mode(Some(Mode::Normal));
                        e.cursor = source.chars().count() - 1;
                        e.anchor = e.cursor;
                    });
                    visual.simulate_keystrokes(if visual_mode { "v 0" } else { "0" });
                    editor.read_with(visual, |e, _| {
                        assert_eq!(e.cursor, expected, "{source:?}, source={source_mode}");
                        assert_eq!(e.buffer.rope().to_string(), source);
                        assert_eq!(
                            e.anchor,
                            if visual_mode {
                                source.chars().count() - 1
                            } else {
                                expected
                            }
                        );
                    });
                    visual.update(|window, _| window.remove_window());
                }
            }
        }
    }
    let (editor, visual) = focused_editor(cx, "- item\n  - subitem", |e| {
        e.vim.set_mode(Some(Mode::Normal));
        e.install_cursor_endpoints(vec![Endpoints::caret(5), Endpoints::caret(16)]);
    });
    visual.simulate_keystrokes("0");
    editor.read_with(visual, |e, _| {
        assert_eq!(
            e.cursor_endpoints().map(|p| p.head).collect::<Vec<_>>(),
            vec![2, 11]
        );
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn vim_first_insert_preserves_rendered_list_prefix(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};
    cx.update(theme::init);
    for (source, source_mode, keys, expected) in [
        ("- item", false, "shift-i w", "- witem"),
        ("  12. 中文", false, "shift-i w", "  12. w中文"),
        ("> - [x] todo", false, "shift-i w", "> - [x] wtodo"),
        ("- - item", false, "shift-i w", "- - witem"),
        ("- ", false, "shift-i w", "- w"),
        ("- item", true, "shift-i w", "w- item"),
        (
            "- one\n- two",
            false,
            "shift-v k g shift-i w",
            "- wone\n- wtwo",
        ),
    ] {
        let (editor, visual) = focused_editor(cx, source, |e| {
            e.source_mode = source_mode;
            e.vim.set_mode(Some(Mode::Normal));
            e.cursor = source.chars().count() - 1;
            e.anchor = e.cursor;
        });
        visual.simulate_keystrokes(keys);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), expected, "{source:?}");
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn vim_append_after_rendered_list_marker(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};
    cx.update(theme::init);
    for (source, marker, source_mode, expected) in [
        ("- item", 0, false, "- bitem"),
        ("> *   item", 2, false, "> * b  item"),
        ("12. 中文", 0, false, "12. b中文"),
        ("- [ ] todo", 0, false, "- [ ] btodo"),
        ("- ", 0, false, "- b"),
        ("- item", 0, true, "-b item"),
    ] {
        let (editor, visual) = focused_editor(cx, source, |e| {
            e.source_mode = source_mode;
            e.vim.set_mode(Some(Mode::Normal));
            e.cursor = marker;
            e.anchor = marker;
        });
        visual.simulate_keystrokes("a b");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), expected, "{source:?}");
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn list_soft_break_aligns_and_joins_the_item_body(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};
    cx.update(theme::init);
    for (before, item, after, indent, body) in [
        ("", "- item", "", "  ", "item"),
        ("", "* item", "\n* next", "  ", "item"),
        ("", "+ item", "", "  ", "item"),
        // Alignment uses the shared (wider) number column, not three space glyphs.
        ("", "9. item", "\n10. next", "   ", "item"),
        ("", "-     item", "", "      ", "item"),
        (
            "1. parent\r\n",
            "   12) 中文",
            "\r\n2. next",
            "       ",
            "中文",
        ),
        ("1. parent\n", "   - [x] child", "", "     ", "child"),
        ("", "> > - [ ] todo", "\n> > - next", "> >   ", "todo"),
        ("", "- - - item", "", "      ", "item"),
        ("", "- ", "", "  ", ""),
    ] {
        let source = format!("{before}{item}{after}");
        let eol = if before.contains('\r') { "\r\n" } else { "\n" };
        let at = format!("{before}{item}").chars().count();
        for (vim, key) in [(false, "shift-enter"), (true, "a shift-enter")] {
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.vim.set_mode(vim.then_some(Mode::Normal));
                e.cursor = at - usize::from(vim && !body.is_empty());
                e.anchor = e.cursor;
            });
            visual.simulate_keystrokes(key);
            for text in ["", "续行"] {
                if !text.is_empty() {
                    visual.simulate_input(text);
                }
                editor.read_with(visual, |e, _| {
                    let expected = format!("{before}{item}{eol}{indent}{text}{after}");
                    assert_eq!(e.buffer.rope().to_string(), expected, "{source:?}, {key}");
                    let row = before.lines().count();
                    let parent = e.painted.iter().find(|r| r.row == row).unwrap();
                    let next = e
                        .painted
                        .iter()
                        .find(|r| r.row == row + 1)
                        .expect("visible continuation");
                    assert_eq!(e.cursor, e.line_end(row + 1));
                    assert_eq!(next.marker_width(), gpui::px(0.));
                    assert_eq!(next.origin.y, parent.origin.y + parent.layout.height());
                    if !after.is_empty() {
                        let sibling = e.painted.iter().find(|r| r.row == row + 2).unwrap();
                        assert!(sibling.origin.y > next.origin.y + next.layout.height());
                    }
                    let parent_x = parent
                        .position(parent.source_byte + item.len() - body.len())
                        .x;
                    assert!(
                        f32::from(next.origin.x - parent_x).abs() < 0.01,
                        "{expected:?}"
                    );
                });
            }
            visual.simulate_keystrokes("home backspace");
            editor.read_with(visual, |e, _| {
                assert_eq!(
                    e.buffer.rope().to_string(),
                    format!("{before}{item}续行{after}")
                );
                assert_eq!(e.cursor, at);
            });
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn list_continuation_splits_repeats_joins_and_starts_a_sibling(cx: &mut TestAppContext) {
    use crate::basic_shortcut_tests::focused_editor;
    cx.update(theme::init);
    for (source, keys, expected) in [
        ("+ hello", "end left left shift-enter", "+ hel\n  lo"),
        ("+ hello", "end left left shift-enter backspace", "+ hello"),
        ("- hello", "end shift-enter backspace", "- hello"),
        (
            "* hello",
            "end shift-left shift-left shift-enter",
            "* hel\n  ",
        ),
        ("- item", "end shift-enter ctrl-z ctrl-y", "- item\n  "),
        ("- hello\n  there", "end delete", "- hellothere"),
        ("- hello\n  there", "end delete ctrl-z", "- hello\n  there"),
        (
            "- [x] todo\n  more",
            "ctrl-end enter",
            "- [x] todo\n  more\n- [ ] ",
        ),
        ("- item", "end shift-enter enter", "- item\n- "),
        (
            "- item\n\tmore",
            "ctrl-end shift-enter",
            "- item\n\tmore\n  ",
        ),
        (
            "- parent\n  + child\n    more",
            "ctrl-end enter",
            "- parent\n  + child\n    more\n  + ",
        ),
        (
            "- [x] done\n  * child\n  parent again",
            "ctrl-end enter",
            "- [x] done\n  * child\n  parent again\n- [ ] ",
        ),
        ("9) item", "end shift-enter shift-enter", "9) item\n\n   "),
        (
            "9) item",
            "end shift-enter shift-enter backspace",
            "9) item",
        ),
        (
            "- item\n  more",
            "ctrl-end shift-enter",
            "- item\n  more\n  ",
        ),
    ] {
        let (editor, visual) = focused_editor(cx, source, |_| {});
        visual.simulate_keystrokes(keys);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), expected, "{source:?}: {keys}")
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn list_break_does_not_reinterpret_code_or_source_mode(cx: &mut TestAppContext) {
    use crate::basic_shortcut_tests::focused_editor;
    cx.update(theme::init);
    for (source, row, source_mode, expected) in [
        ("- item", 0, true, "- item\n"),
        (
            "```text\n- literal\n```",
            1,
            false,
            "```text\n- literal\n\n```",
        ),
        (
            "- item\n  ```text\n  - code\n  ```",
            2,
            false,
            "- item\n  ```text\n  - code\n\n  ```",
        ),
    ] {
        let (editor, visual) = focused_editor(cx, source, |e| {
            e.source_mode = source_mode;
            e.cursor = e.line_end(row);
            e.anchor = e.cursor;
        });
        visual.simulate_keystrokes("shift-enter");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), expected)
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn vim_repeated_list_open_uses_the_target_items_indent(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, vim::Mode};
    cx.update(theme::init);
    let (editor, visual) = focused_editor(cx, "- parent\n  - [x] child", |e| {
        e.vim.set_mode(Some(Mode::Normal));
    });
    visual.simulate_keystrokes("o t escape j .");
    editor.read_with(visual, |e, _| {
        assert_eq!(
            e.buffer.rope().to_string(),
            "- parent\n- t\n  - [x] child\n  - [ ] t"
        );
    });
    visual.simulate_keystrokes("u");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.buffer.rope().to_string(), "- parent\n- t\n  - [x] child");
    });
}

#[gpui::test]
fn code_indentation_cache_keeps_paint_and_edit_fallbacks_separate(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) =
        crate::basic_shortcut_tests::focused_editor(cx, "```rust\nx\n```\n", |_| {});
    editor.update(visual, |e, _| {
        let snapshot = e.buffer.snapshot();
        e.analysis = Some(language::Analysis {
            revision: snapshot.revision,
            display_revision: snapshot.revision,
            viewport: language::Viewport::new(1..2, 0),
            provisional: true,
            outline: Default::default(),
            formulae: Default::default(),
            rows: vec![language::RichLine {
                text: "x".into(),
                code: true,
                block: language::local_block_context(&snapshot, 1),
                ..Default::default()
            }],
            elapsed: std::time::Duration::ZERO,
        });
        let cached = e.display_analysis(&snapshot).unwrap();
        assert!(cached.row(0).is_none());
        assert!(cached.row(1).is_some());
        assert!(cached.row(2).is_none());
        assert_eq!(e.code_indent_start(1), Some(0));

        e.analysis.as_mut().unwrap().display_revision += 1;
        assert!(e.display_analysis(&snapshot).is_none());
        assert!(!e.project_display_row(1, 0).1.rich.code);
        assert!(e.project_row(1, 0).1.rich.code);
        assert_eq!(e.code_indent_start(1), Some(0));

        // Rebased display data remains usable even before a fresh parse arrives.
        let cached = e.analysis.as_mut().unwrap();
        cached.display_revision = snapshot.revision;
        cached.revision += 1;
        assert!(e.display_analysis(&snapshot).is_some());
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn code_tab_indentation_has_visible_width_and_caret_mapping(cx: &mut TestAppContext) {
    use gpui::{IntoElement, point, px, size};
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| s.code_indent_style = settings::CodeIndentStyle::Tab);
    });
    for source_mode in [false, true] {
        let (editor, visual) =
            crate::basic_shortcut_tests::focused_editor(cx, "```rust\nx\n```\n", |e| {
                e.source_mode = source_mode;
                e.cursor = 8;
                e.anchor = 8;
            });
        visual.simulate_keystrokes("tab");
        for width in [4, 2, 8] {
            visual.update(|_, cx| settings::update(cx, |s| s.tab_size = width));
            visual.draw(point(px(0.), px(0.)), size(px(800.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            editor.read_with(visual, |e, _| {
                let row = e.painted.iter().find(|row| row.row == 1).unwrap();
                assert_eq!(
                    row.projection.rich.text,
                    format!("{}x", " ".repeat(width.into()))
                );
                let before = row.position(row.source_byte);
                let after = row.position(row.source_byte + 1);
                assert!(
                    after.x > before.x,
                    "a literal Tab must advance the code caret"
                );
                // Avoid floating-point roundoff exactly on a glyph boundary
                // after adding and subtracting the row's screen origin.
                assert_eq!(
                    row.index_at(after - point(px(0.01), px(0.))),
                    row.source_byte + 1
                );
                assert_eq!(e.buffer.rope().to_string(), "```rust\n\tx\n```\n");
                assert_eq!(e.cursor, 9);
            });
        }
        visual.simulate_keystrokes("left");
        editor.read_with(visual, |e, _| assert_eq!(e.cursor, 8));
        visual.simulate_keystrokes("right");
        editor.read_with(visual, |e, _| assert_eq!(e.cursor, 9));
        visual.simulate_keystrokes("backspace");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), "```rust\nx\n```\n");
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn code_indent_style_controls_tab_and_enter_live(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
    });
    for source_mode in [false, true] {
        for vim in [false, true] {
            for (style, width, unit) in [
                (settings::CodeIndentStyle::Space, 2, "  "),
                (settings::CodeIndentStyle::Space, 8, "        "),
                (settings::CodeIndentStyle::Tab, 2, "\t"),
            ] {
                cx.update(|cx| {
                    settings::update(cx, |s| {
                        s.code_indent_style = style;
                        s.tab_size = width;
                    })
                });
                let source = "```rust\nfn main() {}\n```\n";
                let cursor = source.find('{').unwrap() + 1;
                let (editor, visual) =
                    crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
                        e.source_mode = source_mode;
                        e.cursor = cursor;
                        e.anchor = cursor;
                        if vim {
                            e.vim.set_mode(Some(crate::vim::Mode::Insert));
                        }
                    });
                visual.simulate_keystrokes("enter tab");
                editor.read_with(visual, |e, _| {
                    assert_eq!(
                        e.buffer.rope().to_string(),
                        format!("```rust\nfn main() {{\n{unit}{unit}\n}}\n```\n")
                    );
                });
                visual.update(|_, cx| {
                    settings::update(cx, |s| {
                        s.code_indent_style = settings::CodeIndentStyle::Tab;
                    })
                });
                visual.simulate_keystrokes("tab");
                editor.read_with(visual, |e, _| {
                    assert_eq!(
                        e.buffer.rope().to_string(),
                        format!("```rust\nfn main() {{\n{unit}{unit}\t\n}}\n```\n")
                    );
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }
}

#[gpui::test]
fn code_tab_style_preserves_non_code_and_empty_block_containers(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| {
            s.code_indent_style = settings::CodeIndentStyle::Tab;
            s.tab_size = 3;
        });
    });
    for (source, cursor, expected) in [
        ("text", 0, "   text"),
        ("- one\n- two", 8, "- one\n  - two"),
        ("```rust\n```\n", 0, "```rust\n\t\n```\n"),
        ("> ```rust\n> ```\n", 0, "> ```rust\n> \t\n> ```\n"),
        ("```rust\n- code\n```\n", 8, "```rust\n\t- code\n```\n"),
    ] {
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
            e.cursor = cursor;
            e.anchor = cursor;
        });
        visual.simulate_keystrokes("tab");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), expected)
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn code_multiline_indent_preserves_containers_selection_and_undo(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| s.code_indent_style = settings::CodeIndentStyle::Tab);
    });
    for source_mode in [false, true] {
        for (opening, prefix, closing) in [
            ("```rust", "", "```"),
            ("> ```rust", "> ", "> ```"),
            ("- item\r\n  ```rust", "  ", "  ```"),
        ] {
            let source = format!("{opening}\r\n{prefix}α\r\n{prefix}β\r\n{closing}\r\n");
            let expected = format!("{opening}\r\n{prefix}\tα\r\n{prefix}\tβ\r\n{closing}\r\n");
            let start = source[..source.find('α').unwrap()].chars().count();
            let end = source[..source.find('β').unwrap()].chars().count() + 1;
            for backward in [false, true] {
                let (editor, visual) =
                    crate::basic_shortcut_tests::focused_editor(cx, &source, |e| {
                        e.source_mode = source_mode;
                        (e.anchor, e.cursor) = if backward { (end, start) } else { (start, end) };
                    });
                visual.simulate_keystrokes("tab");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), expected);
                    assert_eq!(e.cursor < e.anchor, backward);
                });
                visual.simulate_keystrokes("ctrl-z");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), source);
                    assert_eq!(e.selection(), start..end);
                });
                visual.simulate_keystrokes("ctrl-shift-z shift-tab");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), source);
                });
                // Outdenting again must not consume list/quote container spaces.
                visual.simulate_keystrokes("shift-tab");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), source)
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }
}

#[gpui::test]
fn pasted_code_blocks_stay_stable_when_typing_at_document_end(cx: &mut TestAppContext) {
    use gpui::{IntoElement, point, px, size};
    use language::LanguageWorker;
    use std::time::{Duration, Instant};

    cx.update(theme::init);
    let source = format!("```\n{}```\n\n\n\n", "let answer = 42\n".repeat(31)).repeat(4);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::empty(cx);
        window.focus(&editor.focus, cx);
        editor
    });
    let draw = |visual: &mut gpui::VisualTestContext| {
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
    };
    let settle = |visual: &mut gpui::VisualTestContext| {
        let (snapshot, viewport) = visual.update(|_, cx| {
            let editor = editor.read(cx);
            (editor.buffer.snapshot(), editor.analysis_viewport())
        });
        let worker = LanguageWorker::new();
        worker.request(snapshot, viewport, None, true);
        let start = Instant::now();
        let analysis = loop {
            if let Some(result) = worker.take_result() {
                break result;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        };
        visual.update(|_, cx| {
            editor.update(cx, |editor, _| {
                assert!(editor.accept_display_analysis(analysis));
            })
        });
        draw(visual);
    };
    let frame = |visual: &mut gpui::VisualTestContext| {
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            (
                editor.top,
                editor.top_offset,
                editor
                    .painted
                    .iter()
                    .map(|row| {
                        (
                            row.row,
                            row.projection.rich.text.clone(),
                            row.projection.rich.code,
                            row.origin,
                            row.bounds,
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        })
    };
    draw(visual);
    visual.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(source.clone())));
    visual.simulate_keystrokes("ctrl-v");
    visual.update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), source));
    draw(visual);
    settle(visual);
    settle(visual);
    for input in ["-", " ", "x", "\n", "-"] {
        let before = frame(visual);
        if input == "\n" {
            visual.simulate_keystrokes("enter");
        } else {
            visual.simulate_input(input);
        }
        draw(visual);
        let immediate = frame(visual);
        settle(visual);
        let settled = frame(visual);
        println!(
            "input={input:?} before_top={:?} immediate_top={:?} settled_top={:?}",
            (before.0, before.1),
            (immediate.0, immediate.1),
            (settled.0, settled.1)
        );
        assert_eq!(immediate, settled, "input={input:?}");
    }
    visual.update(|window, _| window.remove_window());
}

/// Editing must not expose fence source while the full worker result is pending.
#[gpui::test]
fn list_edit_frames_preserve_distant_code_blocks(cx: &mut TestAppContext) {
    use gpui::{IntoElement, point, px, size};
    use language::{LanguageWorker, Viewport};
    use std::time::{Duration, Instant};

    cx.update(theme::init);
    let long_code = format!("\n\n```rust\n{}```\n", "let answer = 42;\n".repeat(200));
    let dash_before_code = format!("hello\n|{long_code}");
    let enter_before_code = format!("- hello|{long_code}");
    for (marked, input) in [
        ("hello\n", "-"),
        ("hello\n\n", "-"),
        ("- hello", "\n"),
        ("- hello\n  - child", "\n"),
        ("- hello\n  - child\n  - ", "\n"),
        (dash_before_code.as_str(), "-"),
        (enter_before_code.as_str(), "\n"),
    ] {
        let cursor = marked.find('|').unwrap_or(marked.len());
        let source = marked.replace('|', "");
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, &source, cx);
            editor.cursor = source[..cursor].chars().count();
            editor.anchor = editor.cursor;
            window.focus(&editor.focus, cx);
            editor
        });
        let draw = |visual: &mut gpui::VisualTestContext| {
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
        };
        draw(visual);
        let code_rows = |cx: &gpui::App| {
            editor
                .read(cx)
                .painted
                .iter()
                .filter(|row| row.projection.rich.code)
                .count()
        };
        let initial_code = visual.update(|_, cx| code_rows(cx));
        if input == "\n" {
            visual.simulate_keystrokes("enter");
        } else {
            visual.simulate_input(input);
        }
        draw(visual);
        let immediate_code = visual.update(|_, cx| code_rows(cx));
        let frame = |cx: &gpui::App| {
            editor
                .read(cx)
                .painted
                .iter()
                .map(|row| {
                    format!(
                        "{}:{:?} bullet={:?} heading={} code={} origin={:?} bounds={:?}",
                        row.row,
                        row.projection.rich.text,
                        row.projection.bullet,
                        row.projection.heading,
                        row.projection.rich.code,
                        row.origin,
                        row.bounds
                    )
                })
                .collect::<Vec<_>>()
        };
        let immediate = visual.update(|_, cx| frame(cx));
        let snapshot = visual.update(|_, cx| editor.read(cx).buffer.snapshot());
        let worker = LanguageWorker::new();
        worker.request(
            snapshot.clone(),
            Viewport::new(0..snapshot.rope.len_lines(), 0),
            None,
            true,
        );
        let start = Instant::now();
        let analysis = loop {
            if let Some(result) = worker.take_result() {
                break result;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        };
        visual.update(|_, cx| {
            editor.update(cx, |editor, _| {
                assert!(editor.accept_display_analysis(analysis));
            })
        });
        draw(visual);
        let settled = visual.update(|_, cx| frame(cx));
        let settled_code = visual.update(|_, cx| code_rows(cx));
        let differences = immediate
            .iter()
            .zip(&settled)
            .filter(|(a, b)| a != b)
            .count();
        println!(
            "lines={} input={input:?} differing_rows={differences} immediate_rows={} settled_rows={} code_rows={initial_code}->{immediate_code}->{settled_code}",
            snapshot.rope.len_lines(),
            immediate.len(),
            settled.len()
        );
        if let Some((a, b)) = immediate.iter().zip(&settled).find(|(a, b)| a != b) {
            println!("first difference:\n  immediate={a}\n  settled={b}");
        }
        if marked.contains('|') {
            assert!(initial_code > 0);
            assert!(immediate_code > 0);
            assert!(settled_code > 0);
        }
        assert_eq!(immediate, settled, "edit frame must match settled geometry");
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn continuing_a_child_list_keeps_every_sibling_at_the_same_depth(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let mut editor = Editor::with_contents(None, "- fdf", cx);
        editor.cursor = 5;
        editor.anchor = 5;
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_keystrokes("enter tab");
    visual.simulate_input("fdf");
    visual.simulate_keystrokes("enter");
    for (keys, input) in [
        ("", ""),
        ("", "x"),
        ("backspace", ""),
        ("ctrl-z", ""),
        ("ctrl-shift-z", ""),
    ] {
        if !keys.is_empty() {
            visual.simulate_keystrokes(keys);
        }
        if !input.is_empty() {
            visual.simulate_input(input);
        }
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            for (row, bullet) in [(0, "•"), (1, "◦"), (2, "◦")] {
                assert_eq!(
                    editor.project_row(row, 0).1.bullet.as_deref(),
                    Some(bullet),
                    "row={row} keys={keys}"
                );
            }
        });
    }
}

#[gpui::test]
fn empty_child_bullet_stays_hollow_through_typing_and_backspace(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let mut editor = Editor::with_contents(None, "- hello", cx);
        editor.cursor = 7;
        editor.anchor = 7;
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_keystrokes("enter tab");
    for (action, body) in [("", ""), ("type", "d"), ("backspace", "")] {
        if action == "type" {
            visual.simulate_input("d");
        } else if !action.is_empty() {
            visual.simulate_keystrokes(action);
        }
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            assert_eq!(
                editor.buffer.rope().to_string(),
                format!("- hello\n  - {body}")
            );
            let projection = editor.project_row(1, 0).1;
            assert_eq!(projection.bullet.as_deref(), Some("◦"));
            assert_eq!(projection.rich.text, body);
            assert!(!projection.rich.block.heading_underline);
            assert_eq!(projection.source_to_display(4 + body.len()), body.len());
        });
    }
}

#[gpui::test]
fn selected_list_text_survives_tab_outdent_and_history(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (source, body) in [
        ("- hello\n- abc\n", "abc"),
        ("- hello\r\n- 中文\r\n", "中文"),
    ] {
        for reversed in [false, true] {
            let start = source[..source.find(body).unwrap()].chars().count();
            let end = start + body.chars().count();
            let (cursor, anchor) = if reversed { (start, end) } else { (end, start) };
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, source, cx);
                editor.cursor = cursor;
                editor.anchor = anchor;
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_keystrokes("tab");
            visual.update(|_, cx| {
                let editor = editor.read(cx);
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    source.replacen("\n- ", "\n  - ", 1)
                );
                assert_eq!((editor.cursor, editor.anchor), (cursor + 2, anchor + 2));
            });
            visual.simulate_keystrokes("shift-tab");
            visual.update(|_, cx| {
                let editor = editor.read(cx);
                assert_eq!(editor.buffer.rope().to_string(), source);
                assert_eq!((editor.cursor, editor.anchor), (cursor, anchor));
            });
            visual.simulate_keystrokes("ctrl-z");
            visual.update(|_, cx| {
                let editor = editor.read(cx);
                assert_eq!((editor.cursor, editor.anchor), (cursor + 2, anchor + 2));
            });
            visual.simulate_keystrokes("ctrl-z");
            visual.update(|window, cx| {
                let editor = editor.read(cx);
                assert_eq!(editor.buffer.rope().to_string(), source);
                assert_eq!((editor.cursor, editor.anchor), (cursor, anchor));
                window.remove_window();
            });
        }
    }
}

#[gpui::test]
fn list_input_sequences_preserve_structure_and_caret(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (source, before_caret, keys, typed, expected) in [
        (
            "- hello\n  - abc",
            "- hello\n  - ab",
            "shift-tab",
            "X",
            "- hello\n- abXc",
        ),
        (
            "- hello\n  - abc",
            "- hello\n  - ",
            "backspace",
            "",
            "- hello\n  abc",
        ),
        (
            "- hello\n- ",
            "- hello\n- ",
            "enter",
            "tail",
            "- hello\n\ntail",
        ),
        (
            "- hello\n  - abc\n  - ",
            "- hello\n  - abc\n  - ",
            "enter",
            "tail",
            "- hello\n  - abc\n  \n  tail",
        ),
        (
            "- - - abc",
            "- - - abc",
            "enter",
            "def",
            "- - - abc\n    - def",
        ),
        (
            "- hello\n- abc\n",
            "- hello\n- abc",
            "tab ctrl-z",
            "X",
            "- hello\n- abcX\n",
        ),
        (
            "- hello\n- abc\n",
            "- hello\n- abc",
            "tab ctrl-z ctrl-shift-z",
            "X",
            "- hello\n  - abcX\n",
        ),
        (
            "- one\n- two\nlazy\n  - child\n- end",
            "- one\n- two",
            "tab",
            "",
            "- one\n  - two\nlazy\n  - child\n- end",
        ),
        (
            "- one\n- two\n\nparagraph",
            "- one\n- two",
            "tab",
            "",
            "- one\n  - two\n\nparagraph",
        ),
        (
            "- one\n  - two\n    - child\n- end",
            "- one\n  - two",
            "shift-tab",
            "",
            "- one\n- two\n  - child\n- end",
        ),
        (
            "10. one\n    1. two",
            "10. one\n    1. tw",
            "shift-tab",
            "X",
            "10. one\n1. twXo",
        ),
        (
            "> - one\n>   - two",
            "> - one\n>   - tw",
            "shift-tab",
            "X",
            "> - one\n> - twXo",
        ),
        (
            "- hello\n- abc",
            "- hello\n- ab",
            "shift-tab",
            "X",
            "- hello\n- abXc",
        ),
        (
            "> - - 中文",
            "> - - 中文",
            "enter",
            "def",
            "> - - 中文\n>   - def",
        ),
        (
            "1. - [x] task",
            "1. - [x] task",
            "enter",
            "def",
            "1. - [x] task\n   - [ ] def",
        ),
    ] {
        for eol in ["\n", "\r\n"] {
            if eol == "\r\n" && !source.contains('\n') {
                continue;
            }
            let source = source.replace('\n', eol);
            let expected = expected.replace('\n', eol);
            let cursor = before_caret.replace('\n', eol).chars().count();
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.cursor = cursor;
                editor.anchor = cursor;
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_keystrokes(keys);
            if !typed.is_empty() {
                visual.simulate_input(typed);
            }
            visual.update(|window, cx| {
                assert_eq!(
                    editor.read(cx).buffer.rope().to_string(),
                    expected,
                    "{source:?}: {keys}"
                );
                window.remove_window();
            });
        }
    }
}

#[gpui::test]
fn tab_nests_a_list_item_under_the_previous_sibling_and_undoes(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (source, cursor, expected, shift) in [
        ("- hello\n- abc", 13, "- hello\n  - abc", 2),
        ("- 中文\n- abc", 10, "- 中文\n  - abc", 2),
        (
            "- item1\n  - subitem1\n  - subitem2\n  - subitem3",
            25,
            "- item1\n  - subitem1\n    - subitem2\n  - subitem3",
            2,
        ),
        (
            "- hello\n- abc\n  - child\n- last",
            13,
            "- hello\n  - abc\n  - child\n- last",
            2,
        ),
        (
            "- hello\n  - child\n- abc",
            23,
            "- hello\n  - child\n  - abc",
            2,
        ),
        ("10. hello\n11. abc", 17, "10. hello\n    11. abc", 4),
        ("> - hello\r\n> - abc", 18, "> - hello\r\n>   - abc", 2),
    ] {
        assert!(cursor <= source.chars().count());
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.cursor = cursor;
            editor.anchor = cursor;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_keystrokes("tab");
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            assert_eq!(editor.buffer.rope().to_string(), expected, "{source:?}");
            assert_eq!(editor.cursor, cursor + shift);
            assert_eq!(editor.anchor, editor.cursor);
        });
        visual.simulate_keystrokes("ctrl-z");
        visual.update(|window, cx| {
            assert_eq!(editor.read(cx).buffer.rope().to_string(), source);
            assert_eq!(editor.read(cx).cursor, cursor);
            assert_eq!(editor.read(cx).anchor, cursor);
            window.remove_window();
        });
    }
}

#[gpui::test]
fn tab_only_indents_targeted_list_rows_not_unselected_children(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, multi_cursor::Endpoints};
    cx.update(theme::init);
    for eol in ["\n", "\r\n"] {
        for quote in ["", "> "] {
            let source = [
                "- item1",
                "- subitem1",
                "  - subitem2",
                "  - subitem3",
                "- item4",
            ]
            .map(|line| format!("{quote}{line}"))
            .join(eol);
            let parent = source.find("subitem1").unwrap();
            let child = source.find("subitem2").unwrap();
            let next_child_line = source[..source.find("subitem3").unwrap()]
                .rfind(eol)
                .unwrap()
                + eol.len();
            for mode in 0..4 {
                let mut endpoints = vec![Endpoints::caret(parent)];
                match mode {
                    // A selection ending at the next row start excludes that row.
                    1 => endpoints[0].head = source[..child].rfind(eol).unwrap() + eol.len(),
                    // Explicitly selected child rows move, subsequent children do not.
                    2 => endpoints[0].head = next_child_line,
                    3 => endpoints.push(Endpoints::caret(source.find("item4").unwrap())),
                    _ => {}
                }
                let before: Vec<_> = endpoints.iter().map(|p| (p.anchor, p.head)).collect();
                let mut expected = source.replacen("- subitem1", "  - subitem1", 1);
                if mode == 2 {
                    expected = expected.replacen("  - subitem2", "    - subitem2", 1);
                }
                if mode == 3 {
                    expected = expected.replacen("- item4", "  - item4", 1);
                }
                let (editor, visual) = focused_editor(cx, &source, |e| {
                    e.install_cursor_endpoints(endpoints);
                });
                visual.simulate_keystrokes("tab");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), expected, "mode {mode}");
                    assert_eq!(e.cursor_ranges().count(), before.len());
                });
                visual.simulate_keystrokes("ctrl-z");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), source);
                    assert_eq!(
                        e.cursor_endpoints()
                            .map(|p| (p.anchor, p.head))
                            .collect::<Vec<_>>(),
                        before,
                    );
                });
                visual.simulate_keystrokes("ctrl-shift-z");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), expected);
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }
}

#[gpui::test]
fn tab_indents_the_final_list_after_a_fence_crossing_the_lookback_boundary(
    cx: &mut TestAppContext,
) {
    cx.update(theme::init);
    let before = format!("```text\n{}```\n\n- first\n- parent\n", "body\n".repeat(70));
    let source = format!("{before}-   child  \n\n");
    let cursor = source.len() - 2;
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let mut editor = Editor::with_contents(None, &source, cx);
        editor.cursor = cursor;
        editor.anchor = cursor;
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_keystrokes("tab");
    visual.update(|_, cx| {
        let editor = editor.read(cx);
        assert_eq!(
            editor.buffer.rope().to_string(),
            format!("{before}  -   child  \n\n")
        );
        assert_eq!(editor.cursor, cursor + 2);
    });
    visual.simulate_keystrokes("ctrl-z");
    visual.update(|window, cx| {
        assert_eq!(editor.read(cx).buffer.rope().to_string(), source);
        window.remove_window();
    });
}

#[gpui::test]
fn list_rendering_preserves_extra_separators_and_inline_marker_geometry(cx: &mut TestAppContext) {
    use gpui::{IntoElement, point, px, size};
    cx.update(theme::init);
    let source = "- hello\n-     fdsf\n-\t\tfdsf\n- - - abc\n- - [ ] task\n- - - ";
    let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
    visual.draw(point(px(0.), px(0.)), size(px(1000.), px(700.)), |_, _| {
        editor.clone().into_any_element()
    });
    visual.update(|_, cx| {
        editor.update(cx, |editor, _| {
            let rows = &editor.painted;
            for number in [1, 2] {
                let row = rows.iter().find(|row| row.row == number).unwrap();
                assert_eq!(
                    row.projection.rich.text,
                    if number == 1 { "    fdsf" } else { "\tfdsf" }
                );
                assert!(!row.projection.rich.code);
                assert_eq!(row.origin.x, rows[0].origin.x);
                assert_eq!(row.index_at(row.position(row.source_end)), row.source_end);
            }
            let row = rows.iter().find(|row| row.row == 3).unwrap();
            assert_eq!(row.projection.bullet.as_deref(), Some("•"));
            assert_eq!(row.projection.rich.text, "◦ ▪ abc");
            for byte in [6, 7, 8, 9] {
                assert_eq!(
                    row.index_at(row.position(row.source_byte + byte)),
                    row.source_byte + byte
                );
            }
            let task = rows.iter().find(|row| row.row == 4).unwrap();
            let glyph = &task.projection.glyphs[0];
            let target = task.layout.selection(glyph.display.clone(), task.origin)[0].center();
            assert!(editor.task_at(target).is_some());
            for number in [3, 5] {
                let row = rows.iter().find(|row| row.row == number).unwrap();
                let first = row.origin.x - row.marker_width();
                let second = row.origin.x;
                let third = row.origin.x + row.layout.position("◦ ".len()).x;
                let body = row.origin.x + row.layout.position("◦ ▪ ".len()).x;
                let em = px(f32::from(editor.typography.buffer_font_size));
                for (offset, left, right) in
                    [(0, first, second), (2, second, third), (4, third, body)]
                {
                    let at = row.source_byte + offset;
                    let cell = row.selection_background(&(at..at + 2));
                    assert_eq!(cell.len(), 1);
                    assert_eq!(row.selection_background(&(at..at + 1)), cell);
                    assert!((cell[0].left() - left).abs() < px(0.01));
                    assert!((cell[0].size.width - em * 0.75).abs() < px(0.01));
                    assert!((right - cell[0].right() - em * 0.35).abs() < px(0.01));
                }
                assert_eq!(row.index_at(row.position(row.source_end)), row.source_end);
            }
            assert_eq!(editor.buffer.rope().to_string(), source);
        });
    });
}

#[gpui::test]
fn rendered_tasks_toggle_the_source_marker_in_the_gutter_and_inline(cx: &mut TestAppContext) {
    use gpui::{IntoElement, point, px, size};
    cx.update(theme::init);
    for (source, expected) in [
        ("- [x] done", "- [ ] done"),
        ("- - [ ] next", "- - [x] next"),
    ] {
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.draw(point(px(0.), px(0.)), size(px(600.), px(300.)), |_, _| {
            editor.clone().into_any_element()
        });
        let (target, gap, body_end) = visual.update(|_, cx| {
            let editor = editor.read(cx);
            let row = &editor.painted[0];
            let marker = if source.starts_with("- -") {
                row.origin
            } else {
                row.origin - point(row.marker_width(), px(0.))
            };
            let middle = marker + point(px(0.), px(row.layout.line_height() / 2.));
            let side = px((f32::from(editor.typography.buffer_font_size) * 0.8).round());
            (
                middle + point(px(5.), px(0.)),
                middle + point(side + px(1.), px(0.)),
                row.position(row.source_end),
            )
        });
        visual.simulate_click(gap, Default::default());
        visual.update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), source));
        visual.simulate_click(target, Default::default());
        visual.draw(point(px(0.), px(0.)), size(px(600.), px(300.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|window, cx| {
            let editor = editor.read(cx);
            assert_eq!(editor.buffer.rope().to_string(), expected);
            let row = &editor.painted[0];
            assert_eq!(row.position(row.source_end), body_end);
            assert!(editor.task_at(gap).is_none());
            window.remove_window();
        });
    }
}

#[gpui::test]
fn tab_without_a_previous_sibling_inserts_configured_spaces(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for source in [
        "- abc",
        "paragraph\n- abc",
        "- parent\n  - abc",
        "- one\n\nparagraph\n- abc",
    ] {
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.cursor = source.chars().count();
            editor.anchor = editor.cursor;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_keystrokes("tab");
        visual.update(|window, cx| {
            let spaces = " ".repeat(settings::get(cx).tab_size.into());
            assert_eq!(
                editor.read(cx).buffer.rope().to_string(),
                format!("{source}{spaces}")
            );
            assert!(editor.read(cx).is_dirty());
            window.remove_window();
        });
    }
}

#[gpui::test]
fn multiple_list_carets_indent_once_and_preserve_history(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, multi_cursor::Endpoints};
    cx.update(theme::init);
    for (source, positions, expected) in [
        (
            "- item1\n- item2\n- item3",
            vec![10, 18],
            "- item1\n  - item2\n  - item3",
        ),
        (
            "- item1\n- item2\n- item3",
            vec![11, 13, 18],
            "- item1\n  - item2\n  - item3",
        ),
        (
            "- item1\n- item2\n  - child\n- item3",
            vec![10, 20],
            "- item1\n  - item2\n    - child\n- item3",
        ),
        (
            "> - item1\n> - item2\n> - item3",
            vec![14, 24],
            "> - item1\n>   - item2\n>   - item3",
        ),
    ] {
        let (editor, visual) = focused_editor(cx, source, |e| {
            e.install_cursor_endpoints(positions.iter().copied().map(Endpoints::caret).collect());
        });
        visual.simulate_keystrokes("tab");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), expected);
            assert_eq!(e.cursor_ranges().count(), positions.len());
        });
        visual.simulate_keystrokes("ctrl-z");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), source);
            assert_eq!(
                e.cursor_endpoints().map(|p| p.head).collect::<Vec<_>>(),
                positions
            );
        });
        visual.simulate_keystrokes("ctrl-shift-z shift-tab");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), source);
            assert_eq!(e.cursor_ranges().count(), positions.len());
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn typing_parent_body_spaces_keeps_child_bullet_hollow(cx: &mut TestAppContext) {
    use crate::basic_shortcut_tests::focused_editor;
    cx.update(theme::init);
    let (editor, visual) = focused_editor(cx, "- item\n  - subitem", |e| {
        e.cursor = 2;
        e.anchor = 2;
    });
    for key in std::iter::repeat_n("space", 8).chain(std::iter::repeat_n("backspace", 8)) {
        visual.simulate_keystrokes(key);
        editor.read_with(visual, |e, _| {
            let child = e.painted.iter().find(|r| r.row == 1).unwrap();
            assert_eq!(child.projection.bullet.as_deref(), Some("◦"));
            assert_eq!(child.projection.rich.block.list_depth, 2);
        });
    }
    editor.read_with(visual, |e, _| {
        assert_eq!(e.buffer.rope().to_string(), "- item\n  - subitem");
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn editing_list_body_spaces_moves_only_the_text_not_the_quote(cx: &mut TestAppContext) {
    use crate::basic_shortcut_tests::focused_editor;
    cx.update(theme::init);
    for indent in ["  ", "    "] {
        let source = format!("- item\n{indent}> [!NOTE]\n{indent}> hello");
        let (editor, visual) = focused_editor(cx, &source, |e| (e.cursor, e.anchor) = (2, 2));
        let left = editor.read_with(visual, |e, _| e.painted[0].origin.x);
        for key in std::iter::repeat_n("space", 6).chain(std::iter::repeat_n("backspace", 6)) {
            visual.simulate_keystrokes(key);
            editor.read_with(visual, |e, _| {
                let item = &e.painted[0];
                assert_eq!(item.position(e.cursor).x > left, e.cursor > 2);
                for quote in &e.painted[1..=2] {
                    assert_eq!(quote.projection.alert, Some(language::AlertKind::Note));
                    assert_eq!(quote.bounds.left(), left);
                }
            });
        }
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), source);
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn first_list_item_spaces_remain_visible(cx: &mut TestAppContext) {
    use crate::basic_shortcut_tests::focused_editor;
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| s.tab_size = 3);
    });
    for key in ["space", "tab"] {
        let (editor, visual) = focused_editor(cx, "- item1\n- item2", |e| {
            e.cursor = 2;
            e.anchor = 2;
        });
        visual.simulate_keystrokes(key);
        editor.read_with(visual, |e, _| {
            let spaces = if key == "tab" { "   " } else { " " };
            assert_eq!(
                e.buffer.rope().to_string(),
                format!("- {spaces}item1\n- item2")
            );
            let row = e.painted.iter().find(|r| r.row == 0).unwrap();
            assert!(row.position(2 + spaces.len()).x > row.position(2).x);
            assert_eq!(e.cursor, 2 + spaces.len());
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn multiple_list_carets_mix_structural_indent_and_space_fallback(cx: &mut TestAppContext) {
    use crate::{basic_shortcut_tests::focused_editor, multi_cursor::Endpoints};
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| s.tab_size = 3);
    });
    let source = "- item1\n- item2\n- item3";
    let (editor, visual) = focused_editor(cx, source, |e| {
        e.install_cursor_endpoints(vec![Endpoints::caret(2), Endpoints::caret(10)]);
    });
    visual.simulate_keystrokes("tab");
    editor.read_with(visual, |e, _| {
        assert_eq!(
            e.buffer.rope().to_string(),
            "-    item1\n  - item2\n- item3"
        );
        assert_eq!(
            e.cursor_endpoints().map(|p| p.head).collect::<Vec<_>>(),
            vec![5, 15],
        );
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.buffer.rope().to_string(), source)
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn literal_tab_is_preserved_for_list_like_code_and_source_mode(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (source, source_mode) in [
        ("- hello\n- abc", true),
        ("```\n- hello\n- abc\n```\n", false),
    ] {
        let cursor = source.find("abc").unwrap() + 3;
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.source_mode = source_mode;
            editor.cursor = cursor;
            editor.anchor = cursor;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_keystrokes("tab");
        visual.update(|window, cx| {
            let mut expected = source.to_owned();
            expected.insert_str(cursor, &" ".repeat(settings::get(cx).tab_size.into()));
            assert_eq!(editor.read(cx).buffer.rope().to_string(), expected);
            window.remove_window();
        });
    }
}
