//! GPUI's fallback prompt has mouse buttons but no keyboard dismissal.
//! Keep close confirmation usable on Linux as well as native-dialog platforms.
use gpui::{prelude::*, *};

pub fn install_prompt_renderer(cx: &mut App) {
    cx.set_prompt_builder(|_, message, detail, buttons, handle, window, cx| {
        let view = cx.new(|cx| NotePrompt {
            message: message.to_owned(),
            detail: detail.unwrap_or_default().to_owned(),
            buttons: buttons.to_vec(),
            focus: cx.focus_handle(),
        });
        handle.with_view(view, window, cx)
    });
}

struct NotePrompt {
    message: String,
    detail: String,
    buttons: Vec<PromptButton>,
    focus: FocusHandle,
}

impl EventEmitter<PromptResponse> for NotePrompt {}
impl Focusable for NotePrompt {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NotePrompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::configure(window, cx);
        let theme = theme::theme(cx);
        div()
            .size_full()
            .font(ui::font(cx))
            .text_size(ui::u(13.))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme.scrim))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                // The caller places the non-destructive cancellation first.
                if matches!(event.keystroke.key.as_str(), "escape" | "enter") {
                    cx.emit(PromptResponse(0));
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .w(ui::u(440.))
                    .max_w_full()
                    .max_h_full()
                    .id("prompt-content")
                    .debug_selector(|| "prompt-content".into())
                    .overflow_y_scroll()
                    .p_6()
                    .rounded_lg()
                    .bg(rgb(theme.modal))
                    .text_color(rgb(theme.text))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(div().text_lg().child(self.message.clone()))
                    .child(div().text_sm().child(self.detail.clone()))
                    .child(div().flex().justify_end().gap_3().children(
                        self.buttons.iter().enumerate().map(|(index, button)| {
                            div()
                                .id(("prompt-answer", index))
                                .debug_selector(move || format!("prompt-answer-{index}"))
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(rgb(if index == 0 {
                                    theme.button
                                } else {
                                    theme.danger
                                }))
                                .text_color(rgb(if index == 0 {
                                    theme.text
                                } else {
                                    theme.on_danger
                                }))
                                .hover(move |style| {
                                    style.bg(rgb(if index == 0 {
                                        theme.button_hover
                                    } else {
                                        theme.danger_hover
                                    }))
                                })
                                .child(button.label().clone())
                                .on_click(
                                    cx.listener(move |_, _, _, cx| cx.emit(PromptResponse(index))),
                                )
                        }),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    #[gpui::test]
    fn scaled_close_prompt_is_bounded_and_escape_preserves_edits(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |value| value.interface.ui_scale = 150);
            super::install_prompt_renderer(cx);
        });
        let (workspace, visual) = cx.add_window_view(crate::Workspace::with_empty_document);
        visual.simulate_keystrokes("ctrl-n");
        visual.simulate_input("unsaved");
        visual.simulate_keystrokes("ctrl-w");
        let prompt = visual.debug_bounds("prompt-content").unwrap();
        assert_eq!(prompt.size.width, gpui::px(660.));
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert_eq!(workspace.read(cx).tabs.len(), 2);
            assert!(workspace.read(cx).is_dirty(cx));
            window.remove_window();
        });
    }
}
