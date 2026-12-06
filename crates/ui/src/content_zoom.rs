//! Shared key bindings; each focused view applies zoom to its own content.
use gpui::{Action, App};
use settings::shortcuts::{self, Shortcut};

pub const CONTEXT: &str = "ContentZoom";

#[derive(Clone, Copy, Debug, PartialEq, Action)]
#[action(namespace = ui, no_json)]
pub enum Zoom {
    In,
    Out,
}

pub fn init_shortcuts(cx: &mut App) {
    shortcuts::register(
        cx,
        [
            Shortcut::new(
                "shortcuts.zoom_in",
                Zoom::In,
                Some(CONTEXT),
                // GPUI can report shifted punctuation as the symbol itself.
                &[
                    "ctrl-=",
                    "ctrl-+",
                    "ctrl-shift-=",
                    "cmd-=",
                    "cmd-+",
                    "cmd-shift-=",
                    // Linux reports the keypad + and - as add and subtract.
                    #[cfg(target_os = "linux")]
                    "ctrl-add",
                    #[cfg(target_os = "linux")]
                    "cmd-add",
                ],
            ),
            Shortcut::new(
                "shortcuts.zoom_out",
                Zoom::Out,
                Some(CONTEXT),
                &[
                    "ctrl--",
                    "cmd--",
                    #[cfg(target_os = "linux")]
                    "ctrl-subtract",
                    #[cfg(target_os = "linux")]
                    "cmd-subtract",
                ],
            ),
        ],
    );
}
