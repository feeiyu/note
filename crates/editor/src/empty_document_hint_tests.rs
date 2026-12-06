use super::Editor;
use crate::basic_shortcut_tests::focused_editor;
use crate::vim::Mode;
use gpui::{Bounds, Entity, Pixels, Point, TestAppContext, VisualTestContext, point, px, size};
use std::time::Duration;

fn hint(
    editor: &Entity<Editor>,
    visual: &mut VisualTestContext,
) -> Option<(Bounds<Pixels>, Point<Pixels>)> {
    visual.run_until_parked();
    visual.update(|window, cx| {
        let editor = editor.read(cx);
        let target = editor.cursor_targets.focused(window)?;
        let caret = Bounds::new(target.position?, target.viewport.caret_size);
        let (origin, _) = editor.empty_document_hint(caret, window, cx)?;
        Some((caret, origin))
    })
}

#[gpui::test]
fn hint_only_appears_in_a_focused_empty_markdown_document(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for source_mode in [false, true] {
        let (editor, visual) = focused_editor(cx, "", |e| e.source_mode = source_mode);
        visual.update(|window, _| window.activate_window());
        visual.simulate_resize(size(px(800.), px(600.)));
        assert!(hint(&editor, visual).is_some());
        assert!(!editor.read_with(visual, |e, _| e.is_dirty()));

        visual.simulate_keystrokes("ctrl-m");
        assert!(visual.debug_bounds("format-toolbar").is_some());
        assert!(hint(&editor, visual).is_none());
        visual.simulate_keystrokes("escape");
        assert!(hint(&editor, visual).is_some());

        visual.simulate_input(" ");
        assert!(hint(&editor, visual).is_none());
        visual.simulate_keystrokes("backspace enter");
        assert!(hint(&editor, visual).is_none());
        visual.simulate_input("text");
        visual.simulate_keystrokes("enter");
        assert!(hint(&editor, visual).is_none()); // trailing empty line
        let contents = editor.read_with(visual, |e, _| e.buffer.rope().to_string());
        visual.simulate_keystrokes("ctrl-home");
        visual.executor().advance_clock(Duration::from_secs(2));
        assert!(hint(&editor, visual).is_none()); // empty first line, text below
        assert_eq!(
            editor.read_with(visual, |e, _| e.buffer.rope().to_string()),
            contents
        );

        visual.simulate_keystrokes("ctrl-shift-end backspace");
        assert!(hint(&editor, visual).is_some());
        visual.deactivate_window();
        assert!(hint(&editor, visual).is_none());
        visual.update(|window, _| window.remove_window());
    }

    let (plain, visual) = cx.add_window_view(|window, cx| {
        let editor = Editor::plain_text(None, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.update(|window, _| window.activate_window());
    visual.simulate_resize(size(px(800.), px(600.)));
    assert!(hint(&plain, visual).is_none());
}

#[gpui::test]
fn vim_shows_the_hint_only_after_the_normal_mode_cursor(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for source_mode in [false, true] {
        let (editor, visual) = focused_editor(cx, "", |e| e.source_mode = source_mode);
        visual.update(|window, _| window.activate_window());
        visual.simulate_resize(size(px(800.), px(600.)));
        let (bar, original) = hint(&editor, visual).unwrap();
        assert_eq!(original, bar.origin + point(px(4.), px(0.)));

        visual.simulate_keystrokes("f6");
        let (block, normal) = hint(&editor, visual).unwrap();
        assert_eq!(block.origin, bar.origin);
        assert!(block.size.width > bar.size.width);
        assert_eq!(normal, original + point(block.size.width, px(0.)));

        for (key, mode) in [
            ("i", Mode::Insert),
            ("shift-r", Mode::Replace),
            ("v", Mode::Visual),
            ("shift-v", Mode::VisualLine),
        ] {
            visual.simulate_keystrokes(key);
            assert_eq!(editor.read_with(visual, |e, _| e.vim.mode()), Some(mode));
            assert!(hint(&editor, visual).is_none(), "{mode:?}");
            visual.simulate_keystrokes("escape");
            assert_eq!(hint(&editor, visual), Some((block, normal)));
        }
        visual.simulate_keystrokes("f6");
        assert_eq!(hint(&editor, visual), Some((bar, original)));
        assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
        visual.update(|window, _| window.remove_window());
    }
}
