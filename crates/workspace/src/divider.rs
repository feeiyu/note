//! Shared resize handle for docks and split panes.
use super::*;
use gpui::prelude::*;
use std::time::Duration;

pub(super) const HIT_WIDTH: f32 = 6.;

pub(super) fn width(cx: &App) -> f32 {
    let gap = ui::panel_padding(cx);
    if gap > 0. { gap } else { HIT_WIDTH }
}

#[derive(Default)]
pub(super) struct Hover {
    current: Option<SharedString>,
    visible: bool,
    timer: Option<Task<()>>,
}

impl Hover {
    pub(super) fn visible(&self, id: &str) -> bool {
        self.visible && self.current.as_deref() == Some(id)
    }

    pub(super) fn handle(
        &self,
        id: impl Into<SharedString>,
        horizontal: bool,
        dragging: bool,
        state: fn(&mut Workspace) -> &mut Hover,
        cx: &mut Context<Workspace>,
    ) -> Stateful<Div> {
        let id = id.into();
        let selector = id.clone();
        let line = id.clone();
        let show = dragging || self.visible(&id);
        let gap = ui::u(ui::panel_padding(cx));
        div()
            .id(id.clone())
            .debug_selector(move || selector.to_string())
            .flex_none()
            .flex()
            .justify_center()
            .when(horizontal, |d| {
                d.w(ui::u(width(cx)))
                    .h_full()
                    .py(gap)
                    .cursor(CursorStyle::ResizeLeftRight)
            })
            .when(!horizontal, |d| {
                d.flex_col()
                    .h(ui::u(width(cx)))
                    .w_full()
                    .px(gap)
                    .cursor(CursorStyle::ResizeUpDown)
            })
            .on_hover(cx.listener(move |workspace, hovered: &bool, _, cx| {
                let hover = state(workspace);
                if *hovered == (hover.current.as_ref() == Some(&id)) {
                    return;
                }
                *hover = Hover::default();
                if *hovered {
                    hover.current = Some(id.clone());
                    let id = id.clone();
                    hover.timer = Some(cx.spawn(async move |workspace, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(250))
                            .await;
                        workspace
                            .update(cx, |workspace, cx| {
                                let hover = state(workspace);
                                if hover.current.as_ref() == Some(&id) {
                                    hover.visible = true;
                                    cx.notify();
                                }
                            })
                            .ok();
                    }));
                }
                cx.notify();
            }))
            .child(
                div()
                    .debug_selector(move || format!("{line}-line"))
                    .when(horizontal, |d| d.w(px(1.)).h_full())
                    .when(!horizontal, |d| d.h(px(1.)).w_full())
                    .bg(rgb(theme::theme(cx).accent))
                    .opacity(if show { 1. } else { 0. }),
            )
    }
}
