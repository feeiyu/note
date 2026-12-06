//! Transient copy feedback, separate from the selection and undo history.
use super::*;

// Zed's default vim.highlight_on_yank_duration.
const DURATION: Duration = Duration::from_millis(200);

pub(super) struct Highlight {
    pub bytes: Range<usize>,
    // Replacing/dropping the highlight cancels its timer. An older yank must
    // never clear a newer flash.
    _timer: Task<()>,
}

impl Editor {
    pub(super) fn highlight_vim_yank(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.vim_yank = None;
        if range.is_empty() {
            return;
        }
        let rope = self.buffer.rope();
        let bytes = rope.char_to_byte(range.start)..rope.char_to_byte(range.end);
        let timer = cx.background_executor().timer(DURATION);
        self.vim_yank = Some(Highlight {
            bytes,
            _timer: cx.spawn(async move |editor, cx| {
                timer.await;
                editor
                    .update(cx, |editor, cx| {
                        editor.vim_yank = None;
                        cx.notify();
                    })
                    .ok();
            }),
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Editor};
    use crate::vim::Mode;
    use gpui::TestAppContext;

    #[gpui::test]
    fn yank_commands_flash_only_copied_bytes_without_editing(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "one two\n\n中文🙂 end\nlast";
        for source_mode in [false, true] {
            for (keys, expected) in [
                ("y y", "one two\n"),
                ("y w", "one "),
                ("y i w", "one"),
                ("2 y y", "one two\n\n"),
                ("v l y", "on"),
                (
                    "shift-v j y",
                    if source_mode {
                        "one two\n\n"
                    } else {
                        "one two\n\n中文🙂 end\n"
                    },
                ),
            ] {
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, source, cx);
                    editor.source_mode = source_mode;
                    editor.vim.set_mode(Some(Mode::Normal));
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_keystrokes(keys);
                visual.update(|_, cx| {
                    let editor = editor.read(cx);
                    assert_eq!(
                        editor.vim_yank.as_ref().unwrap().bytes,
                        0..expected.len(),
                        "{keys}"
                    );
                    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), expected);
                    assert_eq!(editor.buffer.snapshot().revision, 0);
                    assert_eq!(editor.buffer.rope().to_string(), source);
                    assert!(editor.selection().is_empty());
                    assert_eq!(editor.vim.mode(), Some(Mode::Normal));
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn yank_timer_restarts_and_edits_cancel_feedback(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, "one two\n中文🙂 end\nlast", cx);
            editor.source_mode = true;
            editor.vim.set_mode(Some(Mode::Normal));
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_keystrokes("y y");
        visual.run_until_parked();
        visual.executor().advance_clock(Duration::from_millis(150));
        visual.simulate_keystrokes("j v l l y");
        visual.run_until_parked();
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            assert_eq!(editor.vim_yank.as_ref().unwrap().bytes, 8..18);
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "中文🙂");
        });
        // The old yank would have expired by now.
        visual.executor().advance_clock(Duration::from_millis(100));
        visual.run_until_parked();
        visual.update(|_, cx| assert!(editor.read(cx).vim_yank.is_some()));
        visual.executor().advance_clock(Duration::from_millis(100));
        visual.run_until_parked();
        visual.update(|_, cx| assert!(editor.read(cx).vim_yank.is_none()));

        visual.simulate_keystrokes("y y x");
        visual.update(|_, cx| assert!(editor.read(cx).vim_yank.is_none()));
        visual.simulate_keystrokes("y y u");
        visual.update(|_, cx| assert!(editor.read(cx).vim_yank.is_none()));
        visual.simulate_keystrokes("y y");
        editor.update(visual, |editor, cx| editor.vim_mode(None, cx));
        visual.update(|_, cx| assert!(editor.read(cx).vim_yank.is_none()));
    }

    #[gpui::test]
    fn non_yank_register_writes_and_empty_targets_do_not_flash(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (source, keys) in [
            ("one two", "d w"),
            ("one two", "c w"),
            ("one two", "y i shift-'"),
            ("", "y y"),
        ] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, source, cx);
                editor.source_mode = true;
                editor.vim.set_mode(Some(Mode::Normal));
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_keystrokes(keys);
            visual.update(|_, cx| assert!(editor.read(cx).vim_yank.is_none(), "{keys}"));
            visual.update(|window, _| window.remove_window());
        }
    }
}
