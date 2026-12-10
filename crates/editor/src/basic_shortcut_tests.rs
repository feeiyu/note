//! Native editing shortcuts must agree across text modes and keep undo local.
use super::Editor;
use gpui::{AppContext, Entity, TestAppContext, VisualTestContext};

fn word_key(key: &str) -> String {
    format!(
        "{}-{key}",
        if cfg!(target_os = "macos") {
            "alt"
        } else {
            "ctrl"
        }
    )
}

fn text(editor: &Entity<Editor>, visual: &mut VisualTestContext) -> String {
    editor.read_with(visual, |e, _| e.buffer.rope().to_string())
}

pub(super) fn focused_editor<'a>(
    cx: &'a mut TestAppContext,
    contents: &str,
    configure: impl FnOnce(&mut Editor),
) -> (Entity<Editor>, &'a mut VisualTestContext) {
    cx.add_window_view(|window, cx| {
        let mut editor = Editor::with_contents(None, contents, cx);
        configure(&mut editor);
        window.focus(&editor.focus, cx);
        editor
    })
}

#[gpui::test]
fn thematic_break_is_one_character_with_two_insertion_edges(cx: &mut TestAppContext) {
    use gpui::{EntityInputHandler, IntoElement, point, px, size};
    cx.update(theme::init);
    let source = "前文\r\n\r\n---\r\n\r\n后文";
    let first = 6;
    let last = 9;
    for (keys, expected) in [
        ("left right", first),
        ("right", last),
        ("right left", first),
        ("right right left", last),
        ("up down", first),
    ] {
        let (editor, visual) =
            focused_editor(cx, source, |e| (e.anchor, e.cursor) = (first, first));
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(500.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.read_with(visual, |e, _| {
            let row = e.painted.iter().find(|r| r.projection.rule).unwrap();
            let rope = e.buffer.rope();
            for at in [first, last] {
                let pt = row.position(rope.char_to_byte(at));
                let hit = e.mouse_hit(pt).unwrap();
                assert_eq!((hit.insertion, hit.caret), (at, at));
            }
            assert!(
                row.selection_background(&(row.source_byte..row.source_byte))
                    .is_empty()
            );
            assert!(
                row.selection_background(&(row.source_byte..row.source_end))[0]
                    .size
                    .width
                    > px(100.)
            );
        });
        visual.simulate_keystrokes(keys);
        editor.read_with(visual, |e, _| assert_eq!(e.cursor, expected, "{keys}"));
    }
    for (keys, expected) in [
        ("delete", "前文\r\n\r\n\r\n\r\n后文"),
        ("right backspace", "前文\r\n\r\n\r\n\r\n后文"),
        ("shift-right delete", "前文\r\n\r\n\r\n\r\n后文"),
    ] {
        let (editor, visual) =
            focused_editor(cx, source, |e| (e.anchor, e.cursor) = (first, first));
        visual.simulate_keystrokes(keys);
        assert_eq!(text(&editor, visual), expected, "{keys}");
        visual.simulate_keystrokes("ctrl-z");
        assert_eq!(text(&editor, visual), source, "{keys}");
    }
    for (at, body) in [(first, "中文---"), (last, "---中文")] {
        let (editor, visual) = focused_editor(cx, source, |e| (e.anchor, e.cursor) = (at, at));
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                e.replace_and_mark_text_in_range(None, "中", None, window, cx);
                e.replace_text_in_range(None, "中文", window, cx);
            })
        });
        assert_eq!(text(&editor, visual), source.replace("---", body));
    }
}

#[gpui::test]
fn thematic_break_vim_edits_and_navigation(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let source = "a\n\n***\n\nb";
    for (keys, expected) in [
        ("j l h i z", "a\n\nz***\n\nb"),
        ("j a z", "a\n\n***z\n\nb"),
        ("j a escape x", "a\n\n\n\nb"),
        ("j v d", "a\n\n\n\nb"),
        ("j d f *", "a\n\n\n\nb"),
        ("j v c z", "a\n\nz\n\nb"),
        ("j r z", "a\n\nz\n\nb"),
        ("j shift-r z", "a\n\nz\n\nb"),
        ("j shift-r z backspace", source),
        ("j d d", "a\n\n\nb"),
        ("j j k x", "a\n\n\n\nb"),
    ] {
        let (editor, visual) = focused_editor(cx, source, |_| {});
        visual.simulate_keystrokes("f6");
        visual.simulate_keystrokes(keys);
        assert_eq!(text(&editor, visual), expected, "{keys}");
    }
}

#[gpui::test]
fn thematic_break_edges_insert_text_in_place_and_enter_opens_a_paragraph(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (at, expected) in [(1, "\na---"), (4, "\n---a")] {
        let (editor, visual) = focused_editor(cx, "\n---", |e| (e.anchor, e.cursor) = (at, at));
        visual.simulate_keystrokes("a");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), expected);
            assert_eq!(e.cursor, at + 1);
            assert!(!e.project_row(1, 0).1.rule);
        });
        visual.simulate_keystrokes("ctrl-z");
        assert_eq!(text(&editor, visual), "\n---");
    }
    let doc = "top\n***\nbottom";
    for (at, keys, expected) in [
        (4, "q", "top\nq***\nbottom"),
        (7, "q", "top\n***q\nbottom"),
        (4, "enter q", "top\n\nq\n\n***\nbottom"),
        (7, "enter q", "top\n***\n\nq\n\nbottom"),
    ] {
        let (editor, visual) = focused_editor(cx, doc, |e| (e.anchor, e.cursor) = (at, at));
        visual.simulate_keystrokes(keys);
        assert_eq!(text(&editor, visual), expected, "{at}: {keys}");
    }
    let (editor, visual) = focused_editor(cx, doc, |e| {
        e.source_mode = true;
        (e.anchor, e.cursor) = (4, 4);
    });
    visual.simulate_keystrokes("right delete");
    assert_eq!(text(&editor, visual), "top\n**\nbottom");
}

#[gpui::test]
fn only_markdown_schedules_analysis_and_media_polling(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let _plain = cx.new(|cx| Editor::plain_text(None, cx));
    cx.run_until_parked();
    assert!(!cx.dispatcher.advance_clock_to_next_timer());

    let _markdown = cx.new(Editor::empty);
    cx.run_until_parked();
    assert!(cx.dispatcher.advance_clock_to_next_timer());
}

#[gpui::test]
fn word_movement_selection_deletion_and_history_agree(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for source_mode in [false, true] {
        for mode in [None, Some(crate::vim::Mode::Insert)] {
            let (editor, visual) = focused_editor(cx, "cafe\u{301} 中文，next", |e| {
                e.source_mode = source_mode;
                e.vim.set_mode(mode);
            });
            visual.simulate_keystrokes(&word_key("right"));
            editor.read_with(visual, |e, _| assert_eq!(e.cursor, 5));
            visual.simulate_keystrokes(&word_key("shift-right"));
            editor.read_with(visual, |e, _| assert_eq!(e.selection(), 5..8));
            visual.simulate_keystrokes(&word_key("backspace"));
            assert_eq!(text(&editor, visual), "cafe\u{301}，next");
            visual.simulate_keystrokes("ctrl-z");
            assert_eq!(text(&editor, visual), "cafe\u{301} 中文，next");
            editor.read_with(visual, |e, _| assert_eq!(e.selection(), 5..8));
            visual.simulate_keystrokes("right");
            visual.simulate_keystrokes(&word_key("backspace"));
            assert_eq!(text(&editor, visual), "cafe\u{301} ，next");
            visual.simulate_keystrokes("ctrl-z ctrl-home");
            visual.simulate_keystrokes(&word_key("delete"));
            assert_eq!(text(&editor, visual), " 中文，next");
            visual.simulate_keystrokes("ctrl-z ctrl-shift-z");
            assert_eq!(text(&editor, visual), " 中文，next");
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn rendered_word_deletion_preserves_inline_markup_and_table_separators(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (contents, cursor, expected) in [
        ("**hello world** after", 2, "** world** after"),
        // Active inline syntax stays visible/editable; hidden syntax is removed
        // with the complete formatted word, using the existing projection edit.
        ("hello **world** after", 8, "hello **** after"),
        ("hello **world** after", 5, "hello after"),
        (
            "| alpha beta | other |\n| --- | --- |\n",
            2,
            "|  beta | other |\n| --- | --- |\n",
        ),
    ] {
        let (editor, visual) = focused_editor(cx, contents, |e| {
            e.cursor = cursor;
            e.anchor = cursor;
        });
        visual.simulate_keystrokes(&word_key("delete"));
        assert_eq!(text(&editor, visual), expected);
        visual.simulate_keystrokes("ctrl-z");
        assert_eq!(text(&editor, visual), contents);
        visual.update(|window, _| window.remove_window());
    }
    let contents = "| alpha | beta |\n| --- | --- |\n";
    let (editor, visual) = focused_editor(cx, contents, |e| {
        e.cursor = 7;
        e.anchor = 7;
    });
    visual.simulate_keystrokes(&word_key("delete"));
    assert_eq!(text(&editor, visual), contents);
}

#[gpui::test]
fn word_shortcuts_cross_display_windows_without_splitting_graphemes(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let word = format!("{}e\u{301}{}", "a".repeat(2047), "中".repeat(3000));
    let contents = format!("{word} tail");
    for source_mode in [false, true] {
        let (editor, visual) = focused_editor(cx, &contents, |e| e.source_mode = source_mode);
        visual.simulate_keystrokes(&word_key("right"));
        editor.read_with(visual, |e, _| assert_eq!(e.cursor, word.chars().count()));
        visual.simulate_keystrokes(&word_key("backspace"));
        assert_eq!(text(&editor, visual), " tail");
        visual.simulate_keystrokes("ctrl-z ctrl-home");
        visual.simulate_keystrokes(&word_key("delete"));
        assert_eq!(text(&editor, visual), " tail");
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn repeated_native_word_selection_converts_vim_inclusive_endpoints(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = focused_editor(cx, "one two three", |e| {
        e.vim.set_mode(Some(crate::vim::Mode::Normal))
    });
    for (key, range) in [
        ("shift-right", 0..3),
        ("shift-right", 0..7),
        ("shift-left", 0..4),
    ] {
        visual.simulate_keystrokes(&word_key(key));
        editor.read_with(visual, |e, _| {
            assert_eq!(e.selection(), range);
            assert_eq!(e.vim.mode(), Some(crate::vim::Mode::Visual));
        });
    }
}

#[gpui::test]
fn multiline_indent_preserves_endpoints_line_endings_and_undo(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        settings::init_at(directory.path().join("settings.json"), cx);
        settings::update(cx, |s| s.tab_size = 2);
    });
    for source_mode in [false, true] {
        for reversed in [false, true] {
            for eol in ["\n", "\r\n"] {
                let contents = format!("alpha{eol}中文{eol}last");
                let end = contents.find("last").unwrap();
                let end = contents[..end].chars().count();
                let (editor, visual) = focused_editor(cx, &contents, |e| {
                    e.source_mode = source_mode;
                    (e.cursor, e.anchor) = if reversed { (0, end) } else { (end, 0) };
                });
                visual.simulate_keystrokes("tab");
                let indented = format!("  alpha{eol}  中文{eol}last");
                assert_eq!(text(&editor, visual), indented);
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.selection(), 0..end + 4);
                    assert_eq!(e.cursor < e.anchor, reversed);
                });
                visual.simulate_keystrokes("shift-tab");
                assert_eq!(text(&editor, visual), contents);
                visual.simulate_keystrokes("ctrl-z");
                assert_eq!(text(&editor, visual), indented);
                visual.simulate_keystrokes("ctrl-z");
                assert_eq!(text(&editor, visual), contents);
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.selection(), 0..end);
                    assert_eq!(e.cursor < e.anchor, reversed);
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }
}

#[gpui::test]
fn outdent_without_selection_never_inserts_or_replaces_text(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (contents, cursor, expected, after) in [
        ("    alpha", 7, "alpha", 3),
        ("\talpha", 4, "alpha", 3),
        ("alpha", 3, "alpha", 3),
        ("  alpha", 1, "alpha", 0),
        ("    ", 4, "", 0),
    ] {
        let (editor, visual) = focused_editor(cx, contents, |e| {
            e.source_mode = true;
            e.cursor = cursor;
            e.anchor = cursor;
        });
        visual.simulate_keystrokes("shift-tab");
        assert_eq!(text(&editor, visual), expected);
        editor.read_with(visual, |e, _| assert_eq!(e.cursor, after));
        visual.simulate_keystrokes("ctrl-z");
        assert_eq!(text(&editor, visual), contents);
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn selected_list_siblings_indent_and_outdent_as_one_transaction(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let contents = "- parent\n- first\n- second\n";
    let (editor, visual) = focused_editor(cx, contents, |e| {
        e.anchor = 9;
        e.cursor = contents.len();
    });
    visual.simulate_keystrokes("tab");
    assert_eq!(text(&editor, visual), "- parent\n  - first\n  - second\n");
    visual.simulate_keystrokes("shift-tab");
    assert_eq!(text(&editor, visual), contents);
    visual.simulate_keystrokes("ctrl-z ctrl-z");
    assert_eq!(text(&editor, visual), contents);
}

#[gpui::test]
fn selected_code_and_quote_lines_keep_their_containers(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (contents, range, expected) in [
        (
            "```rust\none\ntwo\n```\n",
            8..16,
            "```rust\n    one\n    two\n```\n",
        ),
        ("> one\n> two\n", 2..12, ">     one\n>     two\n"),
    ] {
        let (editor, visual) = focused_editor(cx, contents, |e| {
            e.anchor = range.start;
            e.cursor = range.end;
        });
        visual.simulate_keystrokes("tab");
        assert_eq!(text(&editor, visual), expected);
        visual.simulate_keystrokes("shift-tab");
        assert_eq!(text(&editor, visual), contents);
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn shift_vertical_selects_to_edges_without_moving_the_anchor(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for source_mode in [false, true] {
        let (editor, visual) = focused_editor(cx, "abcd\nabcd\nabcd", |e| {
            e.source_mode = source_mode;
            e.cursor = 7;
            e.anchor = 7;
        });
        for (key, cursor) in [
            ("shift-up", 2),
            ("shift-up", 0),
            ("shift-up", 0),
            ("shift-down", 5),
            ("shift-down", 10),
            ("shift-down", 14),
            ("shift-down", 14),
        ] {
            visual.simulate_keystrokes(key);
            editor.read_with(visual, |e, _| assert_eq!((e.anchor, e.cursor), (7, cursor)));
        }
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn shift_vertical_visits_wrapped_lines_before_selecting_the_edge(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let source = "long paragraph ".repeat(50);
    let (editor, visual) = focused_editor(cx, &source, |_| {});
    visual.simulate_resize(gpui::size(gpui::px(500.), gpui::px(600.)));
    visual.simulate_keystrokes("right shift-down");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.anchor, 1);
        assert!(e.cursor > 1 && e.cursor < source.len());
    });
    visual.simulate_keystrokes("shift-up shift-up");
    editor.read_with(visual, |e, _| assert_eq!((e.anchor, e.cursor), (1, 0)));
    visual.simulate_keystrokes("ctrl-end left shift-up");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.anchor, source.len() - 1);
        assert!(e.cursor > 0 && e.cursor < e.anchor);
    });
    visual.simulate_keystrokes("shift-down shift-down");
    editor.read_with(visual, |e, _| {
        assert_eq!((e.anchor, e.cursor), (source.len() - 1, source.len()))
    });
}

#[gpui::test]
fn command_arrows_navigate_and_select_without_editing(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for source_mode in [false, true] {
        let (editor, visual) = focused_editor(cx, "alpha\nbeta\ngamma", |e| {
            e.source_mode = source_mode;
            e.cursor = 8;
            e.anchor = 8;
        });
        visual.simulate_keystrokes("cmd-left");
        editor.read_with(visual, |e, _| assert_eq!(e.cursor, 6));
        visual.simulate_keystrokes("cmd-shift-right");
        editor.read_with(visual, |e, _| assert_eq!(e.selection(), 6..10));
        visual.simulate_keystrokes("cmd-up cmd-shift-down");
        editor.read_with(visual, |e, _| assert_eq!(e.selection(), 0..16));
        visual.simulate_keystrokes("cmd-down cmd-shift-up");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.selection(), 0..16);
            assert_eq!(e.cursor, 0);
            assert!(!e.is_dirty());
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn escape_dismisses_search_before_collapsing_the_document_selection(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = focused_editor(cx, "alpha beta", |e| {
        e.anchor = 0;
        e.cursor = 5;
    });
    visual.simulate_keystrokes("ctrl-f escape");
    editor.read_with(visual, |e, _| assert!(!e.selection().is_empty()));
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |e, _| {
        assert!(e.selection().is_empty());
        assert_eq!(e.cursor, 5);
        assert!(!e.is_dirty());
    });
    visual.simulate_keystrokes("f6 v escape");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.vim.mode(), Some(crate::vim::Mode::Normal))
    });
}

#[gpui::test]
fn remapped_editor_shortcut_dispatches_in_the_editor_only(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
    });
    let (editor, visual) = focused_editor(cx, "alpha", |_| {});
    visual.update(|_, cx| {
        settings::update(cx, |settings| {
            settings
                .key_bindings
                .insert("editor.bold".into(), Some("ctrl-k ctrl-b".into()));
        });
    });
    // Ctrl+A may wait for the Markdown index. This test is about shortcut
    // routing, so establish the selection independently of that worker.
    visual.simulate_keystrokes("ctrl-home ctrl-shift-end");
    assert_eq!(editor.read_with(visual, |e, _| e.selection()), 0..5);
    visual.simulate_keystrokes("ctrl-b");
    assert_eq!(text(&editor, visual), "alpha");
    visual.simulate_keystrokes("ctrl-k ctrl-b");
    assert_eq!(text(&editor, visual), "**alpha**");
    visual.simulate_keystrokes("ctrl-f ctrl-k ctrl-b");
    editor.read_with(visual, |e, _| assert!(e.search.open));
    assert_eq!(text(&editor, visual), "**alpha**");
    visual.update(|_, cx| {
        settings::update(cx, |settings| {
            settings.key_bindings.insert("editor.bold".into(), None);
        });
    });
    visual.simulate_keystrokes("escape ctrl-home ctrl-shift-end ctrl-k ctrl-b");
    assert_eq!(text(&editor, visual), "**alpha**");
}

#[gpui::test]
fn search_and_replacement_undo_never_reach_document_history(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = focused_editor(cx, "", |_| {});
    visual.simulate_input("document");
    visual.simulate_keystrokes("ctrl-h");
    visual.simulate_input("query");
    visual.simulate_keystrokes("ctrl-z ctrl-z ctrl-y tab");
    visual.simulate_input("replacement");
    visual.simulate_keystrokes("ctrl-z ctrl-z ctrl-shift-z");
    assert_eq!(text(&editor, visual), "document");
    visual.simulate_keystrokes("escape ctrl-z");
    // simulate_input delivers each character as a separate document transaction.
    assert_eq!(text(&editor, visual), "documen");
}
