//! One jump history per window. Entries never keep document views alive.
use super::*;
use editor::NavigationPoint;
use settings::shortcuts::Shortcut;
use std::{collections::VecDeque, path::Path, rc::Rc};

const LIMIT: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub(super) enum Navigate {
    Back,
    Forward,
}

pub(super) fn init(cx: &mut App) {
    use Navigate::*;
    let workspace = Some("Workspace");
    let vim = Some("Editor && VimControl");
    let (back, forward) = if cfg!(target_os = "macos") {
        (&["cmd-["], &["cmd-]"])
    } else {
        (&["alt-left"], &["alt-right"])
    };
    settings::shortcuts::register(
        cx,
        [
            Shortcut::new("app_menu.go_back", Back, workspace, back),
            Shortcut::new("app_menu.go_forward", Forward, workspace, forward),
            Shortcut::new("shortcuts.vim_go_back", Back, vim, &["ctrl-o"]),
            Shortcut::new("shortcuts.vim_go_forward", Forward, vim, &["ctrl-i"]),
        ],
    );
}

#[derive(PartialEq)]
enum Target {
    Tab(usize),
    Closed(Rc<Path>),
}

struct Entry {
    target: Target,
    point: Option<NavigationPoint>,
}

#[derive(Default)]
pub(super) struct History {
    back: VecDeque<Entry>,
    forward: VecDeque<Entry>,
    replaying: bool,
}

impl History {
    fn push(stack: &mut VecDeque<Entry>, entry: Entry) {
        let row = entry.point.as_ref().map(NavigationPoint::row);
        stack.retain(|old| {
            old.target != entry.target || old.point.as_ref().map(NavigationPoint::row) != row
        });
        if stack.len() == LIMIT {
            stack.pop_front();
        }
        stack.push_back(entry);
    }

    fn record(&mut self, entry: Entry) {
        Self::push(&mut self.back, entry);
        self.forward.clear();
    }

    pub(super) fn close(&mut self, id: usize, path: Option<&Path>) {
        let path = path.map(Rc::<Path>::from);
        for stack in [&mut self.back, &mut self.forward] {
            stack.retain_mut(|entry| {
                if entry.target == Target::Tab(id) {
                    let Some(path) = &path else { return false };
                    entry.target = Target::Closed(path.clone());
                }
                true
            });
        }
    }

    pub(super) fn reopen(&mut self, tab: &workspace::Tab, cx: &mut App) {
        let Some(path) = &tab.requested_path else {
            return;
        };
        for entry in self.back.iter_mut().chain(&mut self.forward) {
            if matches!(&entry.target, Target::Closed(old) if old.as_ref() == path) {
                entry.target = Target::Tab(tab.id);
                if let (Some(point), Some(editor)) = (&entry.point, tab.editor.text()) {
                    editor.update(cx, |editor, _| editor.track_navigation_point(point));
                }
            }
        }
    }
}

impl Workspace {
    /// Tab switches don't reorder the persisted "Open Recent" menu. Prefer actual
    /// visits in this window when offering a quick switch back to another file.
    pub(super) fn visited_files(&self) -> impl Iterator<Item = &PathBuf> {
        self.history.back.iter().rev().filter_map(|entry| {
            let Target::Tab(id) = entry.target else {
                return None;
            };
            self.tabs
                .iter()
                .find(|tab| tab.id == id)?
                .requested_path
                .as_ref()
        })
    }

    fn current_location(&self, cx: &mut App) -> Option<Entry> {
        let document = self.active_menu_document()?;
        let point = document
            .text()
            .and_then(|editor| editor.update(cx, |editor, _| editor.navigation_point()));
        Some(Entry {
            target: Target::Tab(self.active),
            point,
        })
    }

    pub(super) fn record_tab_switch(&mut self, id: usize, cx: &mut App) {
        if id != self.active
            && !self.history.replaying
            && let Some(entry) = self.current_location(cx)
        {
            self.history.record(entry);
        }
    }

    pub(super) fn record_jump(&mut self, id: usize, point: NavigationPoint) {
        if self.active == id {
            self.history.record(Entry {
                target: Target::Tab(id),
                point: Some(point),
            });
        }
    }

    fn at_location(&self, entry: &Entry, cx: &App) -> bool {
        entry.target == Target::Tab(self.active)
            && entry.point.as_ref().is_none_or(|point| {
                self.active_menu_document()
                    .and_then(DocumentView::text)
                    .is_some_and(|editor| editor.read(cx).at_navigation_point(point))
            })
    }

    pub(super) fn can_navigate(&self, direction: Navigate, cx: &App) -> bool {
        let stack = match direction {
            Navigate::Back => &self.history.back,
            Navigate::Forward => &self.history.forward,
        };
        self.active_menu_document().is_some()
            && stack.iter().rev().any(|entry| !self.at_location(entry, cx))
    }

    pub(super) fn navigate(
        &mut self,
        direction: &Navigate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_menu_document().is_none() {
            return;
        }
        loop {
            let stack = match direction {
                Navigate::Back => &mut self.history.back,
                Navigate::Forward => &mut self.history.forward,
            };
            let Some(entry) = stack.pop_back() else {
                return;
            };
            if self.at_location(&entry, cx)
                || matches!(&entry.target, Target::Closed(path) if !path.is_file())
            {
                continue;
            }
            let current = self.current_location(cx).unwrap();
            let opposite = match direction {
                Navigate::Back => &mut self.history.forward,
                Navigate::Forward => &mut self.history.back,
            };
            History::push(opposite, current);
            self.history.replaying = true;
            match entry.target {
                Target::Tab(id) => self.activate(id, window, cx),
                Target::Closed(path) => self.open_file_tab(path.to_path_buf(), true, window, cx),
            }
            self.history.replaying = false;
            if let Some(point) = entry.point
                && let Some(editor) = self.active_menu_document().and_then(DocumentView::text)
            {
                editor.update(cx, |editor, cx| editor.navigate_to(point, cx));
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Navigate, Workspace};
    use gpui::{MouseButton, NavigationDirection, TestAppContext, VisualTestContext};
    use std::path::Path;

    #[gpui::test]
    fn vim_mouse_and_palette_share_tab_history(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        let active = |visual: &mut VisualTestContext| workspace.read_with(visual, |w, _| w.active);
        let first = active(visual);
        visual.simulate_keystrokes("f6 ctrl-n f6");
        let second = active(visual);
        assert_ne!(first, second);
        visual.simulate_keystrokes("ctrl-o");
        assert_eq!(active(visual), first);
        let position = visual.debug_bounds("document-surface").unwrap().center();
        let button = MouseButton::Navigate(NavigationDirection::Forward);
        visual.simulate_mouse_down(position, button, Default::default());
        visual.simulate_mouse_up(position, button, Default::default());
        assert_eq!(active(visual), second);
        visual.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-shift-p"
        } else {
            "ctrl-shift-p"
        });
        visual.simulate_input("Go back");
        visual.simulate_keystrokes("enter");
        assert_eq!(active(visual), first);
        visual.simulate_keystrokes("ctrl-i");
        assert_eq!(active(visual), second);
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn vim_history_branches_and_respects_modes(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_input("one\ntwo\nthree\nfour");
        let editor = workspace.read_with(visual, |w, _| w.tabs[0].editor.text().unwrap().clone());
        let cursor =
            |visual: &mut VisualTestContext| editor.read_with(visual, |e, _| e.recovery_view().0);
        visual.simulate_keystrokes("ctrl-home f6 j");
        assert!(!workspace.read_with(visual, |w, cx| w.can_navigate(Navigate::Back, cx)));
        visual.simulate_keystrokes("shift-g");
        assert_eq!(cursor(visual), 14);
        visual.simulate_keystrokes("ctrl-o");
        assert_eq!(cursor(visual), 4);
        visual.simulate_keystrokes("v ctrl-i");
        assert_eq!(cursor(visual), 14);
        visual.simulate_keystrokes("ctrl-o g g ctrl-i");
        assert_eq!(cursor(visual), 0);
        assert!(!workspace.read_with(visual, |w, cx| w.can_navigate(Navigate::Forward, cx)));
        assert_eq!(
            editor.read_with(visual, |e, _| e
                .markdown_snapshot()
                .unwrap()
                .rope
                .to_string()),
            "one\ntwo\nthree\nfour"
        );
        visual.simulate_keystrokes("i ctrl-o");
        visual.simulate_path_prompt_response(|_| None);
        visual.simulate_keystrokes("ctrl-i");
        assert_ne!(
            editor.read_with(visual, |e, _| e
                .markdown_snapshot()
                .unwrap()
                .rope
                .to_string()),
            "one\ntwo\nthree\nfour"
        );
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn vim_history_ignores_search_previews_and_small_steps(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_input(&("a\n".repeat(12) + "end"));
        visual.simulate_keystrokes("f6 g g 9 j");
        let editor = workspace.read_with(visual, |w, _| w.tabs[0].editor.text().unwrap().clone());
        let cursor =
            |visual: &mut VisualTestContext| editor.read_with(visual, |e, _| e.recovery_view().0);
        assert_eq!(cursor(visual), 18);
        visual.simulate_keystrokes("ctrl-o");
        assert_eq!(cursor(visual), 26);
        visual.simulate_keystrokes("1 0 k");
        assert_eq!(cursor(visual), 4);
        visual.simulate_keystrokes("/");
        visual.simulate_input("end");
        visual.run_until_parked();
        assert_eq!(cursor(visual), 24);
        visual.simulate_keystrokes("escape ctrl-o");
        assert_eq!(cursor(visual), 26);
        visual.simulate_keystrokes("ctrl-i /");
        visual.simulate_input("end");
        visual.run_until_parked();
        visual.simulate_keystrokes("enter ctrl-o");
        assert_eq!(cursor(visual), 4);
        visual.simulate_keystrokes("ctrl-i");
        assert_eq!(cursor(visual), 24);
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn history_reopens_files_and_skips_missing_paths(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("one.md");
        std::fs::write(&path, "αβ\nsecond\nlast").unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![path.clone()], window, cx));
        visual.run_until_parked();
        let active = |visual: &mut VisualTestContext| {
            workspace.read_with(visual, |w, cx| {
                let e = w.active_menu_document().unwrap().text().unwrap().read(cx);
                (e.path().map(Path::to_owned), e.recovery_view().0)
            })
        };
        let (back, forward) = if cfg!(target_os = "macos") {
            ("cmd-[", "cmd-]")
        } else {
            ("alt-left", "alt-right")
        };
        visual.simulate_keystrokes("down ctrl-n");
        workspace.update_in(visual, |w, window, cx| {
            w.close_tab(w.tabs[0].id, window, cx)
        });
        visual.run_until_parked();
        assert_eq!(workspace.read_with(visual, |w, _| w.tabs.len()), 1);
        visual.simulate_keystrokes(back);
        visual.run_until_parked();
        assert_eq!(active(visual), (Some(path.canonicalize().unwrap()), 3));
        visual.simulate_keystrokes(forward);
        assert_eq!(active(visual), (None, 0));
        workspace.update_in(visual, |w, window, cx| {
            w.close_tab(w.tabs[1].id, window, cx)
        });
        visual.run_until_parked();
        std::fs::remove_file(path).unwrap();
        visual.simulate_keystrokes(back);
        assert_eq!(active(visual), (None, 0));
        assert!(!workspace.read_with(visual, |w, cx| w.can_navigate(Navigate::Back, cx)));
        visual.update(|window, _| window.remove_window());
    }
}
