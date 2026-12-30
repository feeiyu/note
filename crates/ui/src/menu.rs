//! Shared by focused pickers and menus, never by the surrounding workspace.
use gpui::{Action, App};
use settings::shortcuts::{self, Shortcut};

pub const CONTEXT: &str = "Menu";
pub const SUBMENU_CONTEXT: &str = "Submenu";

#[derive(Clone, Copy, Debug, PartialEq, Action)]
#[action(namespace = menu, no_json)]
pub enum Command {
    Select(Selection),
    Confirm,
    Cancel,
}

/// Only hierarchical menus claim horizontal arrows. A picker's query field
/// must still be able to move its caret.
#[derive(Clone, Copy, Debug, PartialEq, Action)]
#[action(namespace = menu, no_json)]
pub enum Submenu {
    Parent,
    Child,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Selection {
    Next,
    Previous,
    First,
    Last,
}

impl Selection {
    pub fn index(self, selected: Option<usize>, count: usize) -> Option<usize> {
        self.indices(selected, count).next()
    }

    /// Visit each row at most once, in navigation order, so menus can skip
    /// disabled items. An empty list yields no indices.
    pub fn indices(self, selected: Option<usize>, count: usize) -> impl Iterator<Item = usize> {
        let reverse = matches!(self, Self::Previous | Self::Last);
        let start = match (self, selected.filter(|&i| i < count)) {
            (Self::Next, Some(i)) => i + 1,
            (Self::Previous, Some(i)) => count - i,
            _ => 0,
        };
        (0..count).map(move |offset| {
            let i = (start + offset) % count;
            if reverse { count - 1 - i } else { i }
        })
    }
}

pub fn init_shortcuts(cx: &mut App) {
    let menu = Some(CONTEXT);
    shortcuts::register(
        cx,
        [
            Shortcut::new(
                "menu.select_next",
                Command::Select(Selection::Next),
                menu,
                &["down", "ctrl-n"],
            ),
            Shortcut::new(
                "menu.select_previous",
                Command::Select(Selection::Previous),
                menu,
                &["up", "ctrl-p"],
            ),
            Shortcut::new(
                "menu.select_first",
                Command::Select(Selection::First),
                menu,
                &[
                    "home",
                    "pageup",
                    "shift-pageup",
                    #[cfg(target_os = "macos")]
                    "cmd-up",
                ],
            ),
            Shortcut::new(
                "menu.select_last",
                Command::Select(Selection::Last),
                menu,
                &[
                    "end",
                    "pagedown",
                    "shift-pagedown",
                    #[cfg(target_os = "macos")]
                    "cmd-down",
                ],
            ),
            Shortcut::new("menu.confirm", Command::Confirm, menu, &["enter"]),
            Shortcut::new(
                "menu.select_parent",
                Submenu::Parent,
                Some(SUBMENU_CONTEXT),
                &["left"],
            ),
            Shortcut::new(
                "menu.select_child",
                Submenu::Child,
                Some(SUBMENU_CONTEXT),
                &["right"],
            ),
            Shortcut::new(
                "menu.cancel",
                Command::Cancel,
                menu,
                &[
                    "escape",
                    #[cfg(not(target_os = "windows"))]
                    "ctrl-escape",
                    #[cfg(target_os = "macos")]
                    "cmd-escape",
                ],
            ),
        ],
    );
}
