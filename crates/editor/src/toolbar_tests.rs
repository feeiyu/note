use super::{Editor, next_item, visible_rows};
use gpui::{AppContext, Modifiers, TestAppContext, point, px, size};

#[test]
fn toolbar_navigation_and_accelerators_are_unambiguous() {
    let rows = visible_rows(true);
    let highlight = rows
        .iter()
        .copied()
        .flatten()
        .find(|i| matches!(i.command, super::Command::Highlight))
        .unwrap();
    assert_eq!(
        (highlight.icon, highlight.key),
        (ui::Icon::Highlighter, "h")
    );
    assert!(
        !rows
            .iter()
            .copied()
            .flatten()
            .any(|i| matches!(i.command, super::Command::ClearFormat))
    );
    let mut keys = std::collections::HashSet::new();
    for item in rows.iter().copied().flatten() {
        assert!(keys.insert(item.key));
    }
    for item in [super::MERGE_CELLS, super::SPLIT_CELLS] {
        assert!(keys.insert(item.key));
    }
    assert!(!keys.contains("d"));
    assert_eq!(next_item(rows, (0, 0), "left", false), (0, 4));
    assert_eq!(next_item(rows, (0, 4), "right", false), (0, 0));
    assert_eq!(next_item(rows, (0, 4), "down", false), (1, 4));
    assert_eq!(next_item(rows, (2, 4), "down", false), (3, 0));
    assert_eq!(next_item(rows, (5, 0), "tab", false), (6, 0));
    assert_eq!(next_item(rows, (6, 0), "tab", false), (0, 0));
    assert_eq!(next_item(rows, (0, 0), "tab", true), (6, 0));
    assert_eq!(next_item(rows, (0, 0), "up", false), (6, 0));
    assert_eq!(next_item(visible_rows(false), (5, 0), "tab", false), (0, 0));
}

#[gpui::test]
fn only_a_cell_block_offers_merge_in_the_vim_toolbar(cx: &mut TestAppContext) {
    use crate::vim::Mode;
    cx.update(theme::init);
    let source = "| H | V | W |\n| --- | --- | --- |\n| 甲 | b | X |\n| c | d | Y |\n";
    let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
        e.vim.set_mode(Some(Mode::Normal));
    });
    visual.simulate_resize(size(px(900.), px(600.)));
    visual.simulate_keystrokes("ctrl-home j v tab j ctrl-m");
    assert!(
        visual
            .debug_bounds("format-toolbar-editor.merge_cells")
            .is_none()
    );
    editor.read_with(visual, |e, _| {
        assert_eq!(e.vim.mode(), Some(Mode::Visual));
        assert_eq!(
            e.buffer.rope().slice(e.selection()),
            "甲 | b | X |\n| c | d"
        );
        assert!(e.selected_table_cells().is_none());
    });
    visual.simulate_keystrokes("escape escape ctrl-home j ctrl-q tab l j ctrl-m");
    assert!(
        visual
            .debug_bounds("format-toolbar-editor.merge_cells")
            .is_some()
    );
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.vim.mode(), Some(Mode::VisualBlock));
        assert!(e.status_summary().contains("CELL · 2×2"));
        assert_eq!(e.buffer.rope().to_string(), source);
    });
    visual.simulate_keystrokes("ctrl-m g");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.vim.mode(), Some(Mode::Normal));
        assert!(
            e.buffer
                .rope()
                .to_string()
                .ends_with("| 甲<br/>b<br/>c<br/>d | < | X |\n| ^ | ^ | Y |\n")
        );
    });
    visual.simulate_keystrokes("ctrl-q tab ctrl-m u");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.vim.mode(), Some(Mode::Normal));
        assert!(
            e.buffer
                .rope()
                .to_string()
                .ends_with("| 甲<br/>b<br/>c<br/>d |  | X |\n|  |  | Y |\n")
        );
    });
    visual.simulate_keystrokes("u u");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.buffer.rope().to_string(), source)
    });
    visual.simulate_keystrokes("ctrl-home j tab ctrl-q tab h ctrl-m g");
    editor.read_with(visual, |e, _| {
        assert!(
            e.buffer
                .rope()
                .to_string()
                .ends_with("| 甲<br/>b | < | X |\n| c | d | Y |\n")
        );
    });
}

#[gpui::test]
fn toolbar_merges_the_drag_selection_and_splits_the_active_cell(cx: &mut TestAppContext) {
    use gpui::MouseButton;
    cx.update(theme::init);
    let source = "| H | V |\n| --- | --- |\n| one | two |\n";
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, source, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(800.), px(600.)));
    let [start, end] = editor.read_with(visual, |editor, _| {
        ["one", "two"].map(|text| {
            editor
                .painted
                .iter()
                .find(|row| row.projection.rich.text == text)
                .unwrap()
                .bounds
                .center()
        })
    });
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    let head = editor.read_with(visual, |e, _| e.cursor);
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!((e.cursor, e.anchor), (head, head))
    });
    visual.simulate_keystrokes("ctrl-m");
    let merge = visual
        .debug_bounds("format-toolbar-editor.merge_cells")
        .unwrap();
    assert!(
        visual
            .debug_bounds("format-toolbar-editor.split_cells")
            .is_none()
    );
    visual.simulate_click(merge.center(), Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.buffer.rope().to_string().contains("| one<br/>two | < |"));
    });
    visual.simulate_keystrokes("ctrl-m");
    assert!(
        visual
            .debug_bounds("format-toolbar-editor.merge_cells")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("format-toolbar-editor.split_cells")
            .is_some()
    );
    visual.simulate_keystrokes("u");
    editor.read_with(visual, |e, _| {
        assert!(e.buffer.rope().to_string().contains("| one<br/>two |  |"));
    });
    visual.simulate_keystrokes("ctrl-m");
    assert!(
        visual
            .debug_bounds("format-toolbar-editor.merge_cells")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("format-toolbar-editor.split_cells")
            .is_none()
    );
}

#[gpui::test]
fn toolbar_highlight_preserves_selection_and_survives_reopen(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("note.md");
    let source = "before 中文🙂 after\r\nsecond\r\n";
    std::fs::write(&path, source).unwrap();
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let e = Editor::new(Some(path.clone()), cx);
        window.focus(&e.focus, cx);
        e
    });
    visual.simulate_resize(size(px(800.), px(600.)));
    visual.run_until_parked();
    editor.update(visual, |e, cx| {
        e.cursor = 7;
        e.anchor = 10;
        cx.notify();
    });
    assert!(visual.debug_bounds("format-toolbar").is_none());
    visual.simulate_keystrokes("ctrl-m");
    let button = visual
        .debug_bounds("format-toolbar-editor.highlight")
        .unwrap();
    visual.simulate_click(button.center(), Default::default());
    let marked = "before ==中文🙂== after\r\nsecond\r\n";
    editor.read_with(visual, |e, _| {
        assert_eq!(e.buffer.rope().to_string(), marked);
        assert_eq!(e.buffer.rope().slice(e.selection()), "中文🙂");
        assert!(e.cursor < e.anchor);
    });
    visual.simulate_keystrokes("ctrl-m h");
    assert_eq!(
        editor.read_with(visual, |e, _| e.buffer.rope().to_string()),
        source
    );
    visual.simulate_keystrokes("ctrl-z ctrl-s");
    visual.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), marked);
    visual.update(|w, _| w.remove_window());
    let (reopened, visual) = cx.add_window_view(|_, cx| Editor::new(Some(path), cx));
    visual.run_until_parked();
    reopened.read_with(visual, |e, _| {
        let p = e.project_row(0, 0).1;
        assert!(
            p.rich
                .spans
                .iter()
                .any(|s| s.style == language::Style::Highlight
                    && &p.rich.text[s.bytes.clone()] == "中文🙂")
        );
    });
}

#[gpui::test]
fn toolbar_keyboard_focus_hints_confirmation_and_dismissal(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
    });
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, "hello", cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.update(|window, _| window.activate_window());
    visual.simulate_resize(size(px(800.), px(600.)));
    visual.simulate_keystrokes("ctrl-m right down tab shift-tab up");
    let heading = visual
        .debug_bounds("format-toolbar-editor.heading1")
        .unwrap();
    let next_heading = visual
        .debug_bounds("format-toolbar-editor.heading2")
        .unwrap();
    let body = visual.debug_bounds("format-toolbar-editor.body").unwrap();
    let bold = visual.debug_bounds("format-toolbar-editor.bold").unwrap();
    let italic = visual.debug_bounds("format-toolbar-editor.italic").unwrap();
    let panel = visual.debug_bounds("format-toolbar").unwrap();
    for (first, last) in [
        (
            "format-toolbar-editor.heading1",
            "format-toolbar-editor.heading5",
        ),
        ("format-toolbar-editor.body", "format-toolbar-editor.quote"),
        (
            "format-toolbar-editor.bold",
            "format-toolbar-editor.highlight",
        ),
    ] {
        let first = visual.debug_bounds(first).unwrap();
        let last = visual.debug_bounds(last).unwrap();
        let left_margin = first.left() - panel.left();
        let right_margin = panel.right() - last.right();
        assert!((f32::from(left_margin - right_margin)).abs() <= 1.);
    }
    let expected_width = visual.update(|window, cx| {
        editor
            .read(cx)
            .format_toolbar_content_size(window, cx)
            .width
            + px(14.)
    });
    assert_eq!(panel.size.width, expected_width);
    assert!(panel.size.width < px(264.));
    assert_eq!(heading.size.width, px(32.));
    assert_eq!(bold.size.width, px(32.));
    assert_eq!(next_heading.left() - heading.right(), px(2.));
    assert_eq!(italic.left() - bold.right(), px(2.));
    assert_eq!(body.top() - heading.bottom(), px(2.));
    assert_eq!(bold.top() - body.bottom(), px(2.));
    visual.update(|window, cx| {
        let editor = editor.read(cx);
        assert!(editor.toolbar.focus.is_focused(window));
        assert!(!editor.focus.is_focused(window));
        assert_eq!(editor.toolbar.selected, (0, 1));
        assert_eq!(editor.buffer.rope().to_string(), "hello");
    });
    let hint = visual.debug_bounds("toolbar-key-1").unwrap();
    assert!(hint.left() > heading.center().x);
    assert!(hint.top() > heading.center().y);
    visual.update(|_, cx| settings::update(cx, |value| value.toolbar_shortcut_hints = false));
    assert!(visual.debug_bounds("toolbar-key-1").is_none());
    visual.simulate_modifiers_change(Modifiers {
        alt: true,
        ..Default::default()
    });
    assert!(editor.read_with(visual, |editor, _| editor.toolbar.hints));
    assert!(visual.debug_bounds("toolbar-key-1").is_some());
    visual.simulate_modifiers_change(Modifiers::default());
    assert!(visual.debug_bounds("toolbar-key-1").is_none());
    visual.update(|_, cx| settings::update(cx, |value| value.toolbar_shortcut_hints = true));
    assert!(visual.debug_bounds("toolbar-key-1").is_some());
    visual.simulate_keystrokes("enter");
    editor.read_with(visual, |editor, _| {
        assert!(!editor.toolbar_visible);
        assert_eq!(editor.buffer.rope().to_string(), "## hello");
    });
    visual.simulate_keystrokes("ctrl-z ctrl-m escape");
    assert_eq!(
        editor.read_with(visual, |editor, _| editor.buffer.rope().to_string()),
        "hello"
    );
    assert!(visual.debug_bounds("format-toolbar").is_none());
    visual.simulate_keystrokes("ctrl-m");
    visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
    visual.run_until_parked();
    visual.update(|window, _| window.refresh());
    assert!(visual.debug_bounds("format-toolbar").is_none());
    visual.simulate_keystrokes("ctrl-m");
    let surface = visual.debug_bounds("document-surface").unwrap();
    visual.simulate_click(
        surface.bottom_right() - point(px(20.), px(20.)),
        Modifiers::default(),
    );
    assert!(visual.debug_bounds("format-toolbar").is_none());
    visual.simulate_keystrokes("ctrl-home ctrl-shift-end ctrl-m alt-b");
    assert_eq!(
        editor.read_with(visual, |editor, _| editor.buffer.rope().to_string()),
        "**hello**"
    );
    visual.simulate_keystrokes("ctrl-z ctrl-m");
    visual.deactivate_window();
    assert!(visual.debug_bounds("format-toolbar").is_none());
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn toolbar_keyboard_reveals_rows_in_short_panel(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, "hello", cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(600.), px(250.)));
    visual.simulate_keystrokes("ctrl-m end");
    let panel = visual.debug_bounds("format-toolbar").unwrap();
    let selected = visual
        .debug_bounds("format-toolbar-editor.code_block")
        .unwrap();
    assert!(selected.top() >= panel.top());
    assert!(selected.bottom() <= panel.bottom());
    visual.simulate_keystrokes("enter");
    assert!(visual.debug_bounds("format-toolbar").is_none());
    assert!(editor.read_with(visual, |editor, _| {
        editor.buffer.rope().to_string().contains("```")
    }));
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn toolbar_shortcuts_execute_commands_without_inserting_keys(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for item in visible_rows(true).iter().copied().flatten() {
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, "hello", cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        if matches!(item.command, super::Command::AddComment) {
            visual.simulate_keystrokes("ctrl-home ctrl-shift-end");
        }
        let expected = visual.new(|cx| {
            let mut editor = Editor::with_contents(None, "hello", cx);
            editor.execute(item.command, cx);
            editor
        });
        visual.simulate_keystrokes(&format!("ctrl-m {}", item.key));
        if matches!(item.command, super::Command::InsertTable) {
            // The accelerator opens the size draft, not an immediate edit.
            let cancel = visual.debug_bounds("table-cancel").unwrap();
            visual.simulate_click(cancel.center(), Default::default());
            assert!(visual.debug_bounds("table-picker").is_none());
        }
        let expected = expected.read_with(visual, |editor, _| editor.buffer.rope().to_string());
        visual.update(|window, cx| {
            let editor = editor.read(cx);
            assert_eq!(editor.buffer.rope().to_string(), expected, "{}", item.key);
            assert!(!editor.toolbar_visible);
            assert!(editor.focus.is_focused(window));
        });
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn toolbar_code_wraps_selection_and_focuses_language_input(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::with_contents(None, "hello", cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(800.), px(600.)));
    visual.simulate_keystrokes("ctrl-home ctrl-shift-end ctrl-m k");
    editor.read_with(visual, |editor, _| {
        assert_eq!(editor.buffer.rope().to_string(), "```\nhello\n```\n");
        assert_eq!(editor.cursor, 4);
        assert_eq!(editor.anchor, 4);
        assert!(!editor.toolbar_visible);
    });
    visual.simulate_keystrokes("ctrl-shift-l");
    visual.simulate_input("python");
    visual.simulate_keystrokes("enter");
    assert_eq!(
        editor.read_with(visual, |editor, _| editor.buffer.rope().to_string()),
        "```python\nhello\n```\n\n"
    );
    visual.update(|window, _| window.remove_window());
}
