//! End-to-end event routing regressions, rather than screenshot-probe mechanics.
use super::Editor;
use super::basic_shortcut_tests::focused_editor;
use gpui::{Entity, TestAppContext, VisualTestContext};

// Source offsets and even measured rows can be valid while the caret is
// clipped. Check the target actually published to the focused overlay.
fn visible_caret(
    editor: &Entity<Editor>,
    visual: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    visual.update(|window, cx| {
        let e = editor.read(cx);
        let target = e.cursor_targets.focused(window).unwrap();
        assert_eq!(target.activity.cursor, e.cursor);
        let origin = target.position.expect("missing document caret");
        let rect = gpui::Bounds::new(origin, target.viewport.caret_size);
        assert!(rect.intersects(&target.viewport.clip));
        origin
    })
}

#[gpui::test]
fn arrows_cross_adjacent_inline_formats_in_both_directions(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for source in [
        "`a`**b**",
        "**a**[b](url)",
        "[a](url)[b](url)",
        "一个`词`**加粗**文本",
    ] {
        let (editor, visual) = focused_editor(cx, source, |_| {});
        for (key, end) in [("right", source.chars().count()), ("left", 0)] {
            let mut at = editor.read_with(visual, |e, _| e.cursor);
            while at != end {
                visual.simulate_keystrokes(key);
                let next = editor.read_with(visual, |e, _| e.cursor);
                assert!(
                    next.abs_diff(end) < at.abs_diff(end),
                    "{source} {key}: {at} -> {next}"
                );
                visible_caret(&editor, visual);
                at = next;
            }
        }
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn neighboring_markup_has_no_navigation_cycles_before_previews_load(cx: &mut TestAppContext) {
    use gpui::AppContext;
    cx.update(theme::init);
    let runs = [
        "`a`",
        "**粗体**",
        "[b](dest)",
        "_c_",
        "$x$",
        "&amp;",
        "~~d~~",
    ];
    for left in runs {
        for right in runs {
            let source = format!("start {left}{right} end");
            let editor = cx.new(|cx| Editor::with_contents(None, &source, cx));
            editor.update(cx, |e, cx| {
                for forward in [true, false] {
                    let end = if forward { source.chars().count() } else { 0 };
                    while e.cursor != end {
                        let from = e.cursor;
                        e.move_cursor(e.visual_step(forward), false, cx);
                        assert!(
                            e.cursor.abs_diff(end) < from.abs_diff(end),
                            "{source} forward={forward}: {from} -> {}",
                            e.cursor
                        );
                    }
                }
            });
        }
    }
}

#[gpui::test]
fn click_at_soft_wrap_keeps_the_clicked_edge_and_insertion_offset(cx: &mut TestAppContext) {
    use gpui::{point, px, size};
    cx.update(theme::init);
    for source_mode in [false, true] {
        let source = "word ".repeat(300);
        let (editor, visual) = focused_editor(cx, &source, |e| e.source_mode = source_mode);
        visual.simulate_resize(size(px(640.), px(320.)));
        let (point, byte, before) = editor.read_with(visual, |e, _| {
            let row = &e.painted[0];
            let click = point(
                row.bounds.right() - px(1.),
                e.bounds.unwrap().bottom() - px(2.),
            );
            let byte = row.index_at(click);
            assert!(row.position(byte).y >= e.bounds.unwrap().bottom());
            (click, byte, e.recovery_scroll())
        });
        visual.simulate_click(point, Default::default());
        let caret = visible_caret(&editor, visual);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.cursor, byte);
            assert_eq!(e.painted[0].index_at(caret), byte);
            assert!(e.recovery_scroll().offset - before.offset < e.painted[0].layout.line_height());
        });
        visual.simulate_input("!");
        editor.read_with(visual, |e, _| assert_eq!(e.buffer.rope().char(byte), '!'));
        visible_caret(&editor, visual);
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn collapsing_link_does_not_scroll_past_clicked_paragraph(cx: &mut TestAppContext) {
    use gpui::{point, px, size};
    cx.update(theme::init);
    let source = format!("[foo]({})\n{}", "a".repeat(1200), "line\n".repeat(30));
    let (editor, visual) = focused_editor(cx, &source, |_| {});
    visual.simulate_resize(size(px(800.), px(400.)));
    visual.simulate_keystrokes("ctrl-home end");
    let click = editor.read_with(visual, |e, _| {
        assert!(e.top_offset > 0.);
        e.painted.iter().find(|p| p.row == 1).unwrap().origin + point(px(2.), px(8.))
    });
    visual.simulate_click(click, Default::default());
    visible_caret(&editor, visual);
    let before = editor.read_with(visual, |e, _| {
        assert_eq!(e.cursor, e.buffer.rope().line_to_char(1));
        assert_eq!(e.top, 0);
        e.recovery_scroll()
    });
    visual.simulate_keystrokes("right");
    assert_eq!(editor.read_with(visual, |e, _| e.recovery_scroll()), before);
}

#[gpui::test]
fn oversized_table_cells_follow_text_not_cell_edges(cx: &mut TestAppContext) {
    use gpui::{point, px, size};
    cx.update(theme::init);
    let source = format!(
        "| {} | beta |\n| --- | --- |\n| {}z | x |\n\nafter",
        "a".repeat(55),
        "long<br/>".repeat(40)
    );
    let (editor, visual) = focused_editor(cx, &source, |_| {});
    visual.simulate_resize(size(px(640.), px(320.)));
    for key in ["ctrl-home", "end", "left", "right", "home"] {
        visual.simulate_keystrokes(key);
        visible_caret(&editor, visual);
    }
    visual.simulate_resize(size(px(1050.), px(400.)));
    visual.simulate_keystrokes("ctrl-end");
    let click = editor.read_with(visual, |e, _| {
        let short = e
            .painted
            .iter()
            .find(|p| p.row == 2 && p.table.as_ref().unwrap().1 == 1)
            .unwrap();
        let bounds = e.bounds.unwrap();
        assert!(short.origin.y < bounds.top());
        let click = point(short.origin.x + px(2.), bounds.top() + px(22.));
        assert!(short.bounds.contains(&click) && bounds.contains(&click));
        click
    });
    visual.simulate_click(click, Default::default());
    visible_caret(&editor, visual);
    editor.read_with(visual, |e, _| {
        assert_eq!(e.cursor, source.find("x |").unwrap())
    });
    visual.simulate_keystrokes("right");
    visible_caret(&editor, visual);
}

#[gpui::test]
fn pasted_table_without_body_does_not_leave_caret_in_delimiter(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = focused_editor(cx, "", |_| {});
    let table = "| a | b |\n| --- | --- |";
    editor.update(visual, |e, cx| e.paste_text(table, cx));
    visible_caret(&editor, visual);
    editor.read_with(visual, |e, _| {
        assert_eq!(e.buffer.rope().to_string(), table);
        assert_eq!(e.cursor, table.find('b').unwrap() + 1);
    });
    visual.simulate_keystrokes("left");
    assert_eq!(
        editor.read_with(visual, |e, _| e.cursor),
        table.find('b').unwrap()
    );
}

#[gpui::test]
fn spreadsheet_caret_survives_delayed_table_layout_and_redo(cx: &mut TestAppContext) {
    use gpui::{ClipboardItem, px, size};
    use std::time::Duration;
    cx.update(theme::init);
    let prefix = "before\n".repeat(60);
    let (editor, visual) = focused_editor(cx, &prefix, |e| {
        e.cursor = prefix.len();
        e.anchor = e.cursor;
    });
    visual.simulate_resize(size(px(650.), px(320.)));
    let data = format!("a\tb\tc\n{}", "12345678901234567890123\ty\tz\n".repeat(130));
    for redo in [false, true] {
        editor.update(visual, |e, cx| {
            if redo {
                e.execute(crate::Command::Redo, cx);
            } else {
                e.paste_clipboard(ClipboardItem::new_string(data.clone()), cx);
            }
            // Force the first frame to measure ordinary rows, independent
            // of how quickly the background parser completes on this host.
            let snapshot = e.buffer.snapshot();
            let lines = snapshot.rope.len_lines();
            e.analysis = Some(language::Analysis {
                revision: snapshot.revision,
                display_revision: snapshot.revision,
                viewport: language::Viewport::new(0..lines, 0),
                provisional: false,
                rows: vec![language::RichLine::default(); lines],
                outline: Default::default(),
                formulae: Default::default(),
                elapsed: Duration::ZERO,
            });
        });
        visible_caret(&editor, visual);
        editor.update(visual, |e, cx| {
            assert!(e.painted.iter().all(|p| p.table.is_none()));
            let snapshot = e.buffer.snapshot();
            let mut analysis = e.analysis.take().unwrap();
            let blocks =
                language::local_block_contexts(&snapshot, 0..snapshot.rope.len_lines(), 256);
            for (row, block) in analysis.rows.iter_mut().zip(blocks) {
                row.block = block;
            }
            assert!(e.accept_display_analysis(analysis));
            cx.notify();
        });
        visible_caret(&editor, visual);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.cursor, e.buffer.rope().len_chars());
            assert!(e.painted.iter().any(|p| p.table.is_some()));
        });
        if !redo {
            visual.simulate_keystrokes("ctrl-z");
            assert_eq!(
                editor.read_with(visual, |e, _| e.buffer.rope().to_string()),
                prefix
            );
        }
    }
}

#[gpui::test]
fn page_keys_move_repeatedly_and_extend_selection(cx: &mut TestAppContext) {
    use crate::vim::Mode;
    use gpui::{px, size};

    cx.update(theme::init);
    let contents = "abcdefghij\n".repeat(200);
    for source_mode in [false, true] {
        for mode in [
            None,
            Some(Mode::Normal),
            Some(Mode::Insert),
            Some(Mode::Replace),
        ] {
            let (editor, visual) = focused_editor(cx, &contents, |editor| {
                editor.source_mode = source_mode;
                editor.vim.set_mode(mode);
                editor.cursor = 3;
                editor.anchor = 3;
            });
            visual.simulate_resize(size(px(800.), px(500.)));
            for key in ["pagedown", "pagedown", "pagedown", "pageup", "pageup"] {
                let (before, page_lines) = editor.read_with(visual, |e, _| {
                    (
                        e.buffer.rope().char_to_line(e.cursor),
                        (f32::from(e.bounds.unwrap().size.height) / e.line_height()) as usize,
                    )
                });
                visual.simulate_keystrokes(key);
                editor.read_with(visual, |e, _| {
                    let row = e.buffer.rope().char_to_line(e.cursor);
                    assert!(
                        row.abs_diff(before) >= page_lines.saturating_sub(2),
                        "{key}: {before} -> {row}"
                    );
                    assert_eq!(row > before, key == "pagedown");
                    assert_eq!(e.cursor - e.buffer.rope().line_to_char(row), 3);
                    assert_eq!(e.anchor, e.cursor);
                    assert_eq!(e.vim.mode(), mode);
                    let byte = e.buffer.rope().char_to_byte(e.cursor);
                    let item = e.painted.iter().find(|item| item.contains(byte)).unwrap();
                    assert!(e.bounds.unwrap().contains(&item.position(byte)));
                });
            }
            let anchor = editor.read_with(visual, |e, _| e.cursor);
            visual.simulate_keystrokes("shift-pagedown");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.selection().start, anchor);
                assert!(e.selection().end > anchor + 11);
            });
            visual.simulate_keystrokes("shift-pageup");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), contents);
                assert!(!e.is_dirty());
            });
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn page_keys_reach_document_edges_without_stalling(cx: &mut TestAppContext) {
    use gpui::{px, size};

    cx.update(theme::init);
    for contents in ["".to_owned(), "short".to_owned(), "abcdefghij\n".repeat(40)] {
        for source_mode in [false, true] {
            let (editor, visual) =
                focused_editor(cx, &contents, |editor| editor.source_mode = source_mode);
            visual.simulate_resize(size(px(800.), px(400.)));
            for _ in 0..10 {
                visual.simulate_keystrokes("shift-pagedown");
            }
            editor.read_with(visual, |e, _| {
                assert_eq!(e.cursor, contents.chars().count());
                assert_eq!(e.anchor, 0);
            });
            for _ in 0..10 {
                visual.simulate_keystrokes("pageup");
            }
            editor.read_with(visual, |e, _| {
                assert_eq!(e.cursor, 0);
                assert_eq!(e.anchor, 0);
                assert_eq!(e.buffer.rope().to_string(), contents);
            });
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn page_keys_cross_wrapped_chunks_and_follow_viewport_height(cx: &mut TestAppContext) {
    use gpui::{px, size};

    cx.update(theme::init);
    // One logical line spans many viewports and several bounded layout chunks.
    let contents = "中文😀 abcdefghij ".repeat(1500);
    for source_mode in [false, true] {
        let (editor, visual) = focused_editor(cx, &contents, |editor| {
            editor.source_mode = source_mode;
        });
        visual.simulate_resize(size(px(600.), px(400.)));
        visual.simulate_keystrokes("pagedown");
        let small_page = editor.read_with(visual, |e, _| e.cursor);
        visual.simulate_keystrokes("ctrl-home");
        visual.simulate_resize(size(px(600.), px(700.)));
        visual.simulate_keystrokes("pagedown");
        editor.read_with(visual, |e, _| assert!(e.cursor > small_page));
        for key in [
            "pagedown", "pagedown", "pagedown", "pageup", "pageup", "pageup",
        ] {
            let before = editor.read_with(visual, |e, _| e.cursor);
            visual.simulate_keystrokes(key);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.cursor > before, key == "pagedown");
                assert!(
                    e.cursor.abs_diff(before) > 100,
                    "{key}: {before} -> {}",
                    e.cursor
                );
                assert_eq!(e.buffer.rope().char_to_line(e.cursor), 0);
            });
        }
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn page_keys_preserve_vim_visual_modes_and_cancel_pending_operators(cx: &mut TestAppContext) {
    use crate::vim::Mode;
    use gpui::{px, size};

    cx.update(theme::init);
    let contents = "abcdefghij\n".repeat(100);
    for mode in [Mode::Visual, Mode::VisualLine] {
        let (editor, visual) = focused_editor(cx, &contents, |editor| {
            editor.vim.set_mode(Some(mode));
            editor.cursor = 3;
            editor.anchor = 3;
        });
        visual.simulate_resize(size(px(800.), px(500.)));
        visual.simulate_keystrokes("pagedown");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.vim.mode(), Some(mode));
            assert_eq!(e.anchor, 3);
            assert!(e.cursor > 100);
        });
        visual.simulate_keystrokes("pageup");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.vim.mode(), Some(mode));
            assert_eq!(e.anchor, 3);
            assert_eq!(e.buffer.rope().char_to_line(e.cursor), 0);
        });
        visual.simulate_keystrokes("escape d pagedown w");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.vim.mode(), Some(Mode::Normal));
            assert_eq!(e.buffer.rope().to_string(), contents);
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn page_keys_use_rendered_table_and_code_geometry(cx: &mut TestAppContext) {
    use gpui::{px, size};

    cx.update(theme::init);
    let table = format!(
        "| left | right |\n| --- | --- |\n{}",
        "| left | right |\n".repeat(100)
    );
    let code = format!("```rust\n{}```\n", "let value = 123;\n".repeat(100));
    for (contents, cursor, is_table) in [(table, 10, true), (code, 12, false)] {
        let (editor, visual) = focused_editor(cx, &contents, |editor| {
            editor.cursor = cursor;
            editor.anchor = cursor;
        });
        visual.simulate_resize(size(px(800.), px(500.)));
        visual.simulate_keystrokes("pagedown pagedown");
        editor.read_with(visual, |e, _| {
            let row = e.buffer.rope().char_to_line(e.cursor);
            assert!(row > 10);
            if is_table {
                assert_eq!(e.cell_at(e.cursor).unwrap().1.column, 1);
            } else {
                assert!(e.project_row(row, 0).1.rich.code);
            }
        });
        // Several repeats can arrive before the next rendered frame.
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                for _ in 0..3 {
                    let before = e.cursor;
                    e.move_page(true, false, window, cx);
                    assert!(e.cursor > before + 100);
                }
            });
        });
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), contents)
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn page_keys_cross_tall_previews_without_revealing_their_start(cx: &mut TestAppContext) {
    use gpui::{IntoElement, point, px, size};

    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    image::RgbImage::new(200, 1800)
        .save(directory.path().join("image.png"))
        .unwrap();
    let contents = "Before\n![[image.png|200x1800]]\nAfter\n";
    let (editor, visual) = focused_editor(cx, contents, |editor| {
        editor.path = Some(directory.path().join("note.md"));
    });
    visual.simulate_resize(size(px(800.), px(400.)));
    editor.update(visual, |editor, cx| editor.poll_media(cx));
    visual.run_until_parked();
    visual.draw(point(px(0.), px(0.)), size(px(800.), px(400.)), |_, _| {
        editor.clone().into_any_element()
    });
    editor.read_with(visual, |e, _| {
        let preview = e.painted.iter().find(|item| item.image.is_some()).unwrap();
        assert!(
            preview.bounds.size.height > e.bounds.unwrap().size.height,
            "preview={:?}, viewport={:?}",
            preview.bounds,
            e.bounds
        );
    });
    for _ in 0..10 {
        visual.simulate_keystrokes("pagedown");
    }
    editor.read_with(visual, |e, _| {
        assert_eq!(e.cursor, contents.chars().count());
        assert_eq!(e.buffer.rope().to_string(), contents);
    });
    for _ in 0..10 {
        visual.simulate_keystrokes("pageup");
    }
    editor.read_with(visual, |e, _| assert_eq!(e.cursor, 0));
}

#[gpui::test]
fn new_editor_without_a_path_is_empty(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|_, cx| Editor::new(None, cx));
    editor.read_with(visual, |editor, _| {
        assert_eq!(editor.buffer.rope().len_chars(), 0);
        assert!(editor.path().is_none());
        assert!(!editor.is_dirty());
    });
}

#[gpui::test]
fn untitled_name_does_not_depend_on_initial_contents(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for contents in ["", "# Existing content"] {
        let (editor, visual) =
            cx.add_window_view(|_, cx| Editor::with_contents(None, contents, cx));
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.display_name(), "Untitled.md");
        });
        editor.update(visual, |editor, _| {
            editor.set_untitled_name("Untitled-1".into());
            assert_eq!(editor.display_name(), "Untitled-1");
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn format_toolbar_toggles_and_formats_selection(cx: &mut TestAppContext) {
    use gpui::{px, size};
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, "hello", cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(800.), px(600.)));
    let original_surface = visual.debug_bounds("document-surface").unwrap();
    assert!(visual.debug_bounds("format-toolbar").is_none());
    visual.simulate_keystrokes("ctrl-home ctrl-shift-end ctrl-m");
    assert!(visual.debug_bounds("format-toolbar").is_some());
    assert_eq!(
        visual.debug_bounds("document-surface").unwrap(),
        original_surface
    );
    let format = visual.debug_bounds("format-toolbar-editor.bold").unwrap();
    let paragraph = visual
        .debug_bounds("format-toolbar-editor.bullet_list")
        .unwrap();
    let insert = visual.debug_bounds("format-toolbar-editor.table").unwrap();
    let heading = visual
        .debug_bounds("format-toolbar-editor.heading1")
        .unwrap();
    assert!(heading.top() < paragraph.top());
    assert!(paragraph.top() < format.top());
    assert!(format.top() < insert.top());
    for selector in [
        "format-toolbar-editor.bold",
        "format-toolbar-editor.italic",
        "format-toolbar-editor.strike",
        "format-toolbar-editor.code",
        "format-toolbar-editor.highlight",
        "format-toolbar-editor.bullet_list",
        "format-toolbar-editor.numbered_list",
        "format-toolbar-editor.task_list",
        "format-toolbar-editor.heading1",
        "format-toolbar-editor.heading2",
        "format-toolbar-editor.heading3",
        "format-toolbar-editor.heading4",
        "format-toolbar-editor.heading5",
        "format-toolbar-editor.body",
        "format-toolbar-editor.quote",
        "format-toolbar-editor.table",
        "format-toolbar-editor.callout",
        "format-toolbar-editor.code_block",
    ] {
        assert!(visual.debug_bounds(selector).is_some());
    }
    let bold = visual.debug_bounds("format-toolbar-editor.bold").unwrap();
    visual.simulate_click(bold.center(), Default::default());
    assert_eq!(text(&editor, visual), "**hello**");
    assert!(visual.debug_bounds("format-toolbar").is_none());
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(text(&editor, visual), "hello");
    visual.simulate_keystrokes("ctrl-m ctrl-m");
    assert!(visual.debug_bounds("format-toolbar").is_none());
    assert_eq!(text(&editor, visual), "hello");
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn floating_toolbar_follows_caret_reflow_and_scroll(cx: &mut TestAppContext) {
    use gpui::{px, size};
    cx.update(theme::init);
    let contents = "A line of editable text.\n".repeat(80);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, &contents, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(800.), px(600.)));
    visual.simulate_keystrokes("ctrl-m");
    let first = visual.debug_bounds("format-toolbar").unwrap();
    visual.simulate_keystrokes("escape ctrl-end ctrl-m");
    visual.run_until_parked();
    visual.update(|window, _| window.refresh());
    let last = visual.debug_bounds("format-toolbar").unwrap();
    assert_ne!(first.origin, last.origin);
    editor.read_with(visual, |editor, _| {
        let byte = editor.buffer.rope().char_to_byte(editor.cursor);
        let row = editor
            .painted
            .iter()
            .rev()
            .find(|row| row.contains(byte))
            .unwrap();
        assert!(last.bottom() < row.position(byte).y);
    });
    visual.simulate_keystrokes("escape");
    visual.simulate_resize(size(px(350.), px(400.)));
    visual.simulate_keystrokes("ctrl-end ctrl-m");
    visual.run_until_parked();
    visual.update(|window, _| window.refresh());
    let toolbar = visual.debug_bounds("format-toolbar").unwrap();
    let surface = visual.debug_bounds("document-surface").unwrap();
    assert!(toolbar.left() >= surface.left());
    assert!(toolbar.right() <= surface.right());
    assert!(toolbar.bottom() <= surface.bottom());
    editor.update(visual, |editor, cx| {
        editor.caret_reveal = None;
        editor.scroll_vertical(-100_000.);
        cx.notify();
    });
    visual.run_until_parked();
    visual.update(|window, _| window.refresh());
    assert!(visual.debug_bounds("format-toolbar").is_none());
    visual.simulate_keystrokes("escape ctrl-home ctrl-m");
    visual.run_until_parked();
    visual.update(|window, _| window.refresh());
    assert!(visual.debug_bounds("format-toolbar").is_some());
    assert_eq!(text(&editor, visual), contents);
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn wrapped_input_and_resized_hit_testing_preserve_source_lines(cx: &mut TestAppContext) {
    use gpui::{point, px, size};
    cx.update(theme::init);
    for body in [
        "alpha beta gamma delta ".repeat(200),
        "中文自动换行测试".repeat(100),
        "a".repeat(1000),
    ] {
        let original = format!("{body}\n\nAfter\n");
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, &original, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(1000.), px(700.)));
        visual.simulate_keystrokes("ctrl-home down");
        editor.read_with(visual, |editor, _| {
            assert!(editor.cursor > 0);
            assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 0);
        });
        visual.simulate_input("X");
        assert_eq!(text(&editor, visual).replace('X', ""), original);
        visual.simulate_keystrokes("ctrl-z ctrl-home");
        visual.simulate_resize(size(px(800.), px(700.)));
        let target = editor.read_with(visual, |editor, _| {
            let row = editor.painted.iter().find(|row| row.row == 0).unwrap();
            row.origin + point(px(2.), px(row.layout.line_height() * 2.5))
        });
        visual.simulate_click(target, Default::default());
        editor.read_with(visual, |editor, _| {
            assert!(editor.cursor > 0);
            assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 0);
        });
        visual.simulate_input("X");
        assert_eq!(text(&editor, visual).replace('X', ""), original);
        visual.simulate_keystrokes("ctrl-z ctrl-home end");
        visual.simulate_input("X");
        assert_eq!(text(&editor, visual), format!("{body}X\n\nAfter\n"));
        visual.update(|window, _| window.remove_window());
    }
}

fn text(editor: &Entity<Editor>, cx: &VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| editor.buffer.rope().to_string())
}

#[gpui::test]
fn save_shortcut_persists_edits_and_undo_without_polling(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("document.md");
    let original = "# 标题\n\n中文 🦀\n";
    std::fs::write(&path, original).unwrap();
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(Some(path.clone()), original, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_keystrokes("ctrl-end");
    visual.simulate_input("X");
    visual.simulate_keystrokes("ctrl-s");
    visual.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!("{original}X")
    );
    editor.read_with(visual, |editor, _| {
        assert!(!editor.saving);
        assert!(!editor.is_dirty());
    });
    visual.simulate_keystrokes("ctrl-z");
    assert!(editor.read_with(visual, |editor, _| editor.is_dirty()));
    visual.simulate_keystrokes("ctrl-s");
    visual.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    editor.read_with(visual, |editor, _| {
        assert!(!editor.saving);
        assert!(!editor.is_dirty());
    });
}

#[gpui::test]
fn list_and_quote_continuation_through_keyboard_input(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (prefix, continued) in [
        ("- ", "- "),
        ("* ", "* "),
        ("+ ", "+ "),
        ("1. ", "2. "),
        ("9. ", "10. "),
        ("2) ", "3) "),
        ("> ", "> "),
        ("> - ", "> - "),
        ("> * ", "> * "),
        (">   2. ", ">   3. "),
        ("> - [x] ", "> - [ ] "),
    ] {
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::empty(cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_input(prefix);
        assert_eq!(text(&editor, visual), prefix);
        visual.simulate_input("first");
        visual.simulate_keystrokes("enter");
        visual.simulate_input("second");
        let delimiter = if prefix == "> " { "> \n" } else { "" };
        assert_eq!(
            text(&editor, visual),
            format!("{prefix}first\n{delimiter}{continued}second")
        );
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn enter_creates_a_quoted_paragraph_and_space_or_enter_exits_it(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (source, prefix, outer, exit) in [
        ("> test", "> ", "", "space"),
        ("> test\n", "> ", "", "enter"),
        ("> test\nlazy continuation", "> ", "", "enter"),
        ("> > test", "> > ", "> ", "space"),
        ("> > test\n", "> > ", "> ", "enter"),
    ] {
        for eol in ["\n", "\r\n"] {
            if eol == "\r\n" && !source.contains('\n') {
                continue;
            }
            let source = source.replace('\n', eol);
            let base = source.trim_end_matches(['\r', '\n']);
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let editor = Editor::with_contents(None, &source, cx);
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(gpui::size(gpui::px(920.), gpui::px(680.)));
            if base.contains('\n') {
                visual.simulate_keystrokes("ctrl-home down end");
            } else {
                visual.simulate_keystrokes("ctrl-home end");
            }
            let draft_row = base.lines().count() + 1;
            let draft = format!("{base}{eol}{prefix}{eol}{prefix}");
            visual.simulate_keystrokes("enter");
            assert_eq!(text(&editor, visual), draft);
            let geometry = |e: &Editor| {
                let before = e.painted.iter().find(|p| p.row == draft_row - 2).unwrap();
                let row = e.painted.iter().find(|p| p.row == draft_row).unwrap();
                assert!(e.painted.iter().all(|p| p.row != draft_row - 1));
                assert_eq!(e.buffer.rope().char_to_line(e.cursor), draft_row);
                assert_eq!(row.origin.y - before.bounds.bottom(), gpui::px(12.));
                assert_eq!(
                    row.projection.quote_depth,
                    if outer.is_empty() { 1 } else { 2 }
                );
                (row.origin.y, row.layout.line_height())
            };
            let initial = editor.read_with(visual, |e, _| geometry(e));
            visual.simulate_input("X");
            assert_eq!(text(&editor, visual), format!("{draft}X"));
            editor.read_with(visual, |e, _| assert_eq!(geometry(e), initial));
            editor.update(visual, |e, cx| assert!(e.history_step(false, false, cx)));
            visual.simulate_keystrokes(exit);
            let outside = format!("{base}{eol}{outer}{eol}{outer}");
            assert_eq!(text(&editor, visual), outside);
            editor.update(visual, |e, cx| assert!(e.history_step(false, false, cx)));
            assert_eq!(text(&editor, visual), draft);
            editor.update(visual, |e, cx| assert!(e.history_step(true, false, cx)));
            visual.simulate_input("Outside");
            assert_eq!(text(&editor, visual), format!("{outside}Outside"));
            editor.read_with(visual, |e, _| {
                let row = e.painted.iter().find(|p| p.row == draft_row).unwrap();
                assert_eq!(row.projection.quote_depth, usize::from(!outer.is_empty()));
            });
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn enter_in_a_quote_preserves_the_next_list_item_or_heading(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (prefix, marker) in [
        ("> ", "- "),
        ("> ", "# "),
        ("> ", "# Heading"),
        ("> > ", "- [ ]"),
    ] {
        for eol in ["\n", "\r\n"] {
            let source = format!("{prefix}Text{eol}{prefix}{marker}");
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.cursor = e.line_end(0);
                e.anchor = e.cursor;
            });
            visual.simulate_keystrokes("enter");
            let newline = format!("{eol}{prefix}");
            assert_eq!(
                text(&editor, visual),
                format!("{prefix}Text{}{marker}", newline.repeat(4))
            );
            editor.read_with(visual, |e, _| {
                assert_eq!(e.cursor, e.line_end(2));
                assert!(e.painted.iter().all(|r| !matches!(r.row, 1 | 3)));
                assert!(e.painted.iter().any(|r| r.row == 4));
            });
            visual.simulate_input("Body");
            assert!(
                text(&editor, visual).ends_with(&format!("{prefix}Body{newline}{newline}{marker}"))
            );
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn a_quote_soft_break_keeps_the_gap_before_the_next_block(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for block in ["## Heading", "- Item", "> Nested"] {
        for blank in ["", "> \n"] {
            let source = format!("> Text\n{blank}> {block}\n");
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.cursor = e.line_end(0);
                e.anchor = e.cursor;
            });
            visual.simulate_keystrokes("shift-enter");
            editor.read_with(visual, |e, _| {
                assert_eq!(
                    e.buffer.rope().to_string(),
                    format!("> Text\n> \n> \n> {block}\n")
                );
                assert_eq!(e.cursor, e.line_end(1));
                let [text, continuation, next, ..] = &e.painted[..] else {
                    panic!("missing quoted rows");
                };
                assert_eq!((text.row, continuation.row, next.row), (0, 1, 3));
                assert_eq!(continuation.bounds.top(), text.bounds.bottom());
                assert!(next.bounds.top() > continuation.bounds.bottom());
            });
            visual.simulate_input("next");
            assert_eq!(
                text(&editor, visual),
                format!("> Text\n> next\n> \n> {block}\n")
            );
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn a_quote_soft_break_and_space_stay_in_the_same_paragraph(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, "> First\nlazy", cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(gpui::size(gpui::px(920.), gpui::px(680.)));
    visual.simulate_keystrokes("ctrl-end shift-enter");
    assert_eq!(text(&editor, visual), "> First\nlazy\n> ");
    visual.simulate_keystrokes("space");
    assert_eq!(text(&editor, visual), "> First\nlazy\n>  ");
    visual.simulate_input("Next line");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.painted.len(), 3);
        for pair in e.painted.windows(2) {
            assert_eq!(pair[1].bounds.top(), pair[0].bounds.bottom());
        }
        assert!(e.painted.iter().all(|r| r.projection.quote_depth == 1));
    });
}

#[gpui::test]
fn quote_breaks_track_unicode_carets_and_undo_one_command_at_a_time(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    cx.update(theme::init);
    let prefix = "前🦀\r\n\r\n> 甲e\u{301}👩‍💻";
    let source = format!("{prefix}乙");
    let (editor, visual) = focused_editor(cx, &source, |e| {
        e.cursor = prefix.chars().count();
        e.anchor = e.cursor;
    });
    let split = format!("{prefix}\r\n> \r\n> ");
    visual.simulate_keystrokes("enter");
    visual.update(|window, cx| {
        editor.update(cx, |e, cx| {
            assert_eq!(e.buffer.rope().to_string(), format!("{split}乙"));
            assert_eq!(e.cursor, split.chars().count());
            let utf16 = split.encode_utf16().count();
            assert_eq!(
                e.selected_text_range(false, window, cx).unwrap().range,
                utf16..utf16
            );
        });
    });
    visual.simulate_keystrokes("backspace");
    assert_eq!(text(&editor, visual), source);
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(text(&editor, visual), format!("{split}乙"));
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(text(&editor, visual), source);
    editor.read_with(visual, |e, _| assert_eq!(e.cursor, prefix.chars().count()));
}

#[gpui::test]
fn a_quote_paragraph_break_joins_without_putting_markers_in_the_text(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for (source, keys, joined) in [
        ("> One\n> \n> Two", "ctrl-home end delete", "> OneTwo"),
        ("> One\n> \n>   Two", "ctrl-end home backspace", "> OneTwo"),
        ("One\n\n  Two", "ctrl-end home backspace", "One\n\nTwo"),
    ] {
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, source, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(gpui::size(gpui::px(920.), gpui::px(680.)));
        visual.simulate_keystrokes(keys);
        assert_eq!(text(&editor, visual), joined, "{source:?}: {keys}");
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn custom_callout_title_enters_the_body_without_a_blank_line(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::empty(cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_input("> [!Note] info");
    visual.simulate_keystrokes("enter");
    visual.simulate_input("body");
    assert_eq!(text(&editor, visual), "> [!Note] info\n> body");
    editor.read_with(visual, |e, _| {
        let title = &e.painted[0];
        let body = &e.painted[1];
        assert_eq!(title.projection.rich.text, "info");
        assert!(title.projection.alert_title);
        assert!(!body.projection.alert_title);
        let icon = title.alert_icon_bounds(e.typography.buffer_font_size);
        assert_eq!(icon.left(), body.origin.x);
    });
}

#[gpui::test]
fn empty_nested_list_exits_to_quote_without_losing_callout(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::empty(cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_input("> [!warning]");
    visual.simulate_keystrokes("enter");
    visual.simulate_input("- first");
    visual.simulate_keystrokes("enter");
    visual.simulate_input("second");
    visual.simulate_keystrokes("enter enter");
    visual.simulate_input("still quoted");
    assert_eq!(
        text(&editor, visual),
        "> [!warning]\n> - first\n> - second\n> \n> still quoted"
    );
}

#[gpui::test]
fn table_shortcuts_escape_input_and_preserve_undo_transactions(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(
            None,
            "| Name | Value |\n| :--- | ---: |\n| alpha | 10 |\n| beta | 20 |\n",
            cx,
        );
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_keystrokes("ctrl-home ctrl-e");
    visual.simulate_input("Item");
    visual.simulate_keystrokes("tab");
    visual.simulate_input("Count");
    visual.simulate_keystrokes("tab");
    visual.simulate_input("A|B");
    visual.simulate_keystrokes("tab");
    visual.simulate_input("12");
    assert_eq!(
        text(&editor, visual),
        "| Item | Count |\n| :--- | ---: |\n| A\\|B | 12 |\n| beta | 20 |\n"
    );
    visual.simulate_keystrokes("shift-tab");
    visual.simulate_input("left right");
    visual.simulate_keystrokes("ctrl-enter");
    visual.simulate_input("new");
    visual.simulate_keystrokes("tab");
    visual.simulate_input("30");
    visual.simulate_keystrokes("tab end shift-enter");
    visual.simulate_input("tail");
    visual.simulate_keystrokes("tab");
    visual.simulate_input("40");
    visual.simulate_keystrokes("tab");
    visual.simulate_input("last");
    visual.simulate_keystrokes("tab");
    visual.simulate_input("50");
    let before = text(&editor, visual);
    assert_eq!(
        before,
        "| Item | Count |\n| :--- | ---: |\n| left right | 12 |\n|  new|  30|\n| beta<br/>tail | 40 |\n|  last|  50|\n"
    );
    visual.simulate_keystrokes("ctrl-shift-backspace");
    let removed = text(&editor, visual);
    assert_eq!(removed, before.replace("|  last|  50|\n", ""));
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(text(&editor, visual), before);
    visual.simulate_keystrokes("ctrl-y");
    assert_eq!(text(&editor, visual), removed);
    visual.simulate_keystrokes("ctrl-/");
    assert!(editor.read_with(visual, |editor, _| editor.is_source_mode()));
    visual.simulate_keystrokes("ctrl-/");
    assert!(!editor.read_with(visual, |editor, _| editor.is_source_mode()));
    assert_eq!(text(&editor, visual), removed);
}

#[gpui::test]
fn table_alt_enter_inserts_cell_break_in_text_input_modes(cx: &mut TestAppContext) {
    use crate::vim::Mode;

    cx.update(theme::init);
    let original = "| 中文 | Value |\n| --- | --- |\n| alpha | 10 |\n";
    for mode in [None, Some(Mode::Insert), Some(Mode::Normal)] {
        for content in ["中文", "alpha"] {
            let start = original[..original.find(content).unwrap()].chars().count();
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, original, cx);
                editor.vim.set_mode(mode);
                editor.cursor = start + 1;
                editor.anchor = editor.cursor;
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_keystrokes("alt-enter");
            if mode == Some(Mode::Normal) {
                assert_eq!(text(&editor, visual), original);
            } else {
                let mut expected = original.to_string();
                let byte = original.char_indices().nth(start + 1).unwrap().0;
                expected.insert_str(byte, "<br/>");
                assert_eq!(text(&editor, visual), expected);
                editor.read_with(visual, |editor, _| {
                    assert_eq!(editor.cursor, start + 6);
                    assert_eq!(editor.anchor, editor.cursor);
                    assert_eq!(editor.vim.mode(), mode);
                    let (_, cell) = editor.cell_at(editor.cursor).unwrap();
                    let mut rendered = content.to_string();
                    rendered.insert(content.chars().next().unwrap().len_utf8(), '\n');
                    assert_eq!(editor.project_cell(&cell).2.rich.text, rendered);
                });
                visual.simulate_keystrokes("ctrl-z");
                assert_eq!(text(&editor, visual), original);
                visual.simulate_keystrokes("ctrl-y");
                assert_eq!(text(&editor, visual), expected);
                visual.simulate_input("X");
                expected.insert(byte + "<br/>".len(), 'X');
                assert_eq!(text(&editor, visual), expected);
            }
            visual.update(|window, _| window.remove_window());
        }
    }
}

#[gpui::test]
fn table_creation_shortcuts_focus_an_editable_cell(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for typed_header in [false, true] {
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::empty(cx);
            window.focus(&editor.focus, cx);
            editor
        });
        if typed_header {
            visual.simulate_input("| H | V |");
            visual.simulate_keystrokes("enter");
        } else {
            visual.simulate_keystrokes("ctrl-t");
            visual.simulate_keystrokes("enter");
        }
        visual.simulate_input("cell");
        let source = text(&editor, visual);
        assert!(source.contains("---"));
        editor.read_with(visual, |editor, _| {
            let (_, cell) = editor.cell_at(editor.cursor).unwrap();
            assert_eq!(
                editor.buffer.rope().byte_slice(cell.bytes).to_string(),
                "cell"
            );
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn search_replace_keyboard_routing_and_focus_isolation(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let original = "# Search\n\nalpha beta alpha\n\n中文 🦀\n\nhello\n";
    let replaced = original.replace("alpha", "gamma");
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, original, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_keystrokes("ctrl-h");
    visual.simulate_input("alpha");
    visual.run_until_parked();
    visual.simulate_keystrokes("tab");
    visual.simulate_input("gamma");
    visual.run_until_parked();
    visual.simulate_keystrokes("ctrl-enter escape");
    assert_eq!(text(&editor, visual), replaced);
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(text(&editor, visual), original);
    visual.simulate_keystrokes("ctrl-shift-z ctrl-f");
    visual.simulate_input("beta");
    visual.run_until_parked();
    visual.simulate_keystrokes("enter shift-enter escape");
    assert_eq!(text(&editor, visual), replaced);
    visual.simulate_keystrokes("ctrl-h tab ctrl-a");
    visual.simulate_input("delta");
    visual.run_until_parked();
    visual.simulate_keystrokes("enter escape");
    assert_eq!(text(&editor, visual), replaced.replace("beta", "delta"));
    visual.simulate_keystrokes("ctrl-f ctrl-a");
    visual.simulate_input("ell");
    visual.run_until_parked();
    visual.simulate_keystrokes("home delete");
    visual.run_until_parked();
    visual.simulate_input("a");
    visual.run_until_parked();
    visual.simulate_keystrokes("escape");
    visual.simulate_input("X");
    assert_eq!(
        text(&editor, visual),
        replaced.replace("beta", "delta").replace("hello", "heXllo")
    );
    visual.update(|window, cx| {
        assert!(editor.read(cx).focus.is_focused(window));
    });
}
