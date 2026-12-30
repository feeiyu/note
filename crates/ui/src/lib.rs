//! Shared presentation primitives. No editor or workspace state belongs here.
mod app_icon;
mod assets;
mod clipboard;
pub mod content_zoom;
mod icon;
mod icon_button;
mod interface;
pub mod menu;
pub mod platform_window;
pub mod window_frame;
pub mod window_icon;

pub use app_icon::{APP_ID, app_window_options};
pub use assets::UiAssets;
pub use clipboard::{clipboard_html, copy_html, copy_image};
pub use icon::Icon;
pub use icon_button::{
    ICON_BUTTON_SIZE, compact_icon_button, icon_button, panel_button, subtle_icon_button,
    text_tooltip, tooltip_container, tooltip_label,
};
pub use interface::{
    PANEL_HEADER_HEIGHT, card_layout, configure, font, icon_menu, icon_menu_item, menu_item,
    menu_label, panel, panel_padding, scale, scaled, u, workspace_background,
};
pub use release_channel::{APP_NAME, cli_hint};

/// Capture a divider or scrollbar drag even when the pointer leaves its bounds.
pub enum DragEvent {
    Move(gpui::Point<gpui::Pixels>),
    Release,
    Cancel,
}

/// Register during paint. Return true only while the host owns the drag.
pub fn observe_drag<T: 'static>(
    window: &mut gpui::Window,
    owner: gpui::WeakEntity<T>,
    handle: impl Fn(&mut T, DragEvent, &mut gpui::Window, &mut gpui::Context<T>) -> bool
    + Clone
    + 'static,
) {
    use gpui::{App, DispatchPhase, MouseButton, MouseMoveEvent, MouseUpEvent, Window};
    let dispatch = move |event, window: &mut Window, cx: &mut App| {
        owner
            .update(cx, |host, cx| {
                if handle(host, event, window, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            })
            .ok();
    };
    let moving = dispatch.clone();
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            moving(
                if e.dragging() {
                    DragEvent::Move(e.position)
                } else {
                    DragEvent::Cancel
                },
                window,
                cx,
            );
        }
    });
    window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
            dispatch(DragEvent::Release, window, cx);
        }
    });
}
