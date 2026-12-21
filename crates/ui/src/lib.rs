//! Shared presentation primitives. No editor or workspace state belongs here.
mod app_icon;
mod assets;
mod clipboard;
pub mod content_zoom;
mod icon;
mod icon_button;
mod interface;
pub mod platform_window;
pub mod window_frame;
pub mod window_icon;

pub use app_icon::{APP_ID, app_window_options};
pub use assets::UiAssets;
pub use clipboard::copy_image;
pub use icon::Icon;
pub use icon_button::{
    ICON_BUTTON_SIZE, compact_icon_button, icon_button, panel_button, subtle_icon_button,
    text_tooltip, tooltip_container, tooltip_label,
};
pub use interface::{
    PANEL_HEADER_HEIGHT, card_layout, configure, font, menu_item, menu_label, panel, panel_padding,
    scale, scaled, u, workspace_background,
};
pub use release_channel::APP_NAME;
