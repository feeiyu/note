//! Tab commands share one target selection and one unsaved-change confirmation.
use super::*;
use crate::project_actions::{PathCopy, path_clipboard_item};
use gpui::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(super) enum CloseScope {
    Current,
    Others,
    Left,
    Right,
    Clean,
    All,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub(super) struct CloseTabs {
    pub(super) scope: CloseScope,
}

pub(super) const CLOSE_ITEMS: [(CloseScope, &str, &[&str]); 6] = [
    (CloseScope::Current, "tabs.close", &[]),
    (CloseScope::Others, "tabs.others", &["ctrl-alt-t"]),
    (CloseScope::Left, "tabs.left", &["ctrl-k e"]),
    (CloseScope::Right, "tabs.right", &["ctrl-k t"]),
    (CloseScope::Clean, "tabs.clean", &["ctrl-k u"]),
    (CloseScope::All, "tabs.all", &["ctrl-w a"]),
];

actions!(workspace, [TogglePinTab]);

pub(super) fn init(cx: &mut App) {
    settings::shortcuts::register(
        cx,
        CLOSE_ITEMS
            .iter()
            .filter(|(_, _, keys)| !keys.is_empty())
            .map(|(scope, label, keys)| {
                // Keep Ctrl+W immediate in the editor; only the menu uses it
                // as a chord prefix. Ctrl+K is available throughout the workspace.
                let context = if *scope == CloseScope::All {
                    "TabMenu"
                } else {
                    "Workspace"
                };
                settings::shortcuts::Shortcut::new(
                    label,
                    CloseTabs { scope: *scope },
                    Some(context),
                    keys,
                )
            })
            .chain([settings::shortcuts::Shortcut::new(
                "tabs.pin",
                TogglePinTab,
                Some("Workspace"),
                if cfg!(target_os = "macos") {
                    &["cmd-k shift-enter"]
                } else {
                    &["ctrl-k shift-enter"]
                },
            )]),
    );
}

#[derive(Clone, Copy)]
enum TabCommand {
    Close(CloseScope),
    TogglePin,
    Pane(panes::PaneAction),
    OpenInFileManager,
    Copy(PathCopy),
}

pub(super) struct TabMenu {
    target: usize,
    position: Point<Pixels>,
    focus: FocusHandle,
    selected: Option<usize>,
    items: Vec<(TabCommand, &'static str)>,
}

impl Workspace {
    pub(super) fn toggle_pin(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(from) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let pane = self.tabs[from].pane;
        let was_pinned = self.tabs[from].pinned;
        let to = self.pane_indices(pane)[self.pinned_count(pane) - usize::from(was_pinned)];
        self.reposition_tab(from, to, !was_pinned, cx);
    }

    pub(super) fn pin_label(&self, target: usize) -> &'static str {
        if self.is_tab_pinned(target) {
            "tabs.unpin"
        } else {
            "tabs.pin"
        }
    }

    pub(super) fn toggle_pin_action(
        &mut self,
        _: &TogglePinTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.tab_menu.take().map_or(self.active, |menu| menu.target);
        self.toggle_pin(target, cx);
        self.focus_workspace(window, cx);
    }

    fn tab_path<'a>(&'a self, target: usize, cx: &'a App) -> Option<&'a std::path::Path> {
        self.tabs.iter().find(|tab| tab.id == target)?.path(cx)
    }

    pub(super) fn open_tab_menu(
        &mut self,
        target: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.iter().find(|tab| tab.id == self.active) {
            tab.editor.dismiss_popups(window, cx);
        }
        self.folders.menu = None;
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut items: Vec<_> = CLOSE_ITEMS
            .iter()
            .map(|&(scope, label, _)| (TabCommand::Close(scope), label))
            .chain(panes::ACTIONS.iter().filter_map(|&(action, label, _)| {
                matches!(action, panes::PaneAction::Split(_))
                    .then_some((TabCommand::Pane(action), label))
            }))
            .chain([(TabCommand::TogglePin, "tabs.pin")])
            .collect();
        if let Some(path) = self.tab_path(target, cx) {
            items.push((TabCommand::OpenInFileManager, "files.open_in_file_manager"));
            items.extend(
                PathCopy::ALL
                    .into_iter()
                    .filter(|kind| kind.resolve(path, &self.folders.roots).is_some())
                    .map(|kind| (TabCommand::Copy(kind), kind.label())),
            );
        }

        self.tab_menu = Some(TabMenu {
            target,
            position,
            focus,
            selected: None,
            items,
        });
        cx.notify();
    }

    pub(super) fn tab_targets(&self, target: usize, scope: CloseScope, cx: &App) -> Vec<usize> {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == target) else {
            return Vec::new();
        };
        self.tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| {
                tab.pane == self.tabs[index].pane && (scope == CloseScope::Current || !tab.pinned)
            })
            .filter(|(i, tab)| match scope {
                CloseScope::Current => *i == index,
                CloseScope::Others => *i != index,
                CloseScope::Left => *i < index,
                CloseScope::Right => *i > index,
                CloseScope::Clean => {
                    !tab.editor.read(cx).is_dirty() && !tab.editor.has_comment_draft(cx)
                }
                CloseScope::All => true,
            })
            .map(|(_, tab)| tab.id)
            .collect()
    }

    pub(super) fn close_tabs_action(
        &mut self,
        action: &CloseTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self
            .tab_menu
            .as_ref()
            .map_or(self.active, |menu| menu.target);
        let ids = self.tab_targets(target, action.scope, cx);
        self.tab_menu = None;
        self.focus_workspace(window, cx);
        self.confirm_close(Some(ids), window, cx);
        cx.notify();
    }

    pub(super) fn tab_menu_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.tab_menu.as_ref()?;
        let count = menu.items.len();
        let theme = theme::theme(cx);
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(ui::scaled(8., cx))
                    .child(
                        div()
                            .id("tab-context-menu")
                            .debug_selector(|| "tab-context-menu".into())
                            .key_context("TabMenu")
                            .track_focus(&menu.focus)
                            .occlude()
                            .w(ui::u(240.))
                            .p(ui::u(4.))
                            .rounded(ui::u(6.))
                            .shadow_md()
                            .bg(rgb(theme.menu))
                            .border_1()
                            .border_color(rgb(theme.border))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .on_mouse_down_out(cx.listener(|workspace, _, window, cx| {
                                workspace.tab_menu = None;
                                workspace.focus_workspace(window, cx);
                                cx.notify();
                            }))
                            .on_key_down(cx.listener(
                                move |workspace, event: &KeyDownEvent, window, cx| {
                                    let Some(menu) = workspace.tab_menu.as_mut() else {
                                        return;
                                    };
                                    match event.keystroke.key.as_str() {
                                        "escape" => {
                                            workspace.tab_menu = None;
                                            workspace.focus_workspace(window, cx);
                                        }
                                        "up" => {
                                            menu.selected =
                                                Some(menu.selected.map_or(count - 1, |index| {
                                                    (index + count - 1) % count
                                                }));
                                        }
                                        "down" => {
                                            menu.selected = Some(
                                                menu.selected
                                                    .map_or(0, |index| (index + 1) % count),
                                            );
                                        }
                                        "enter" => {
                                            let Some(selected) = menu.selected else {
                                                cx.stop_propagation();
                                                return;
                                            };
                                            workspace.run_tab_menu_item(selected, window, cx);
                                        }
                                        _ => return,
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                },
                            ))
                            .children(menu.items.iter().enumerate().map(
                                |(index, &(command, binding))| {
                                    let label = match command {
                                        TabCommand::TogglePin => self.pin_label(menu.target),
                                        _ => binding,
                                    };
                                    div()
                                        .when(
                                            [
                                                2,
                                                4,
                                                CLOSE_ITEMS.len(),
                                                CLOSE_ITEMS.len() + 4,
                                                CLOSE_ITEMS.len() + 5,
                                            ]
                                            .contains(&index),
                                            |group| {
                                                group.child(
                                                    div()
                                                        .h(px(1.))
                                                        .my(ui::u(4.))
                                                        .bg(rgb(theme.border_variant)),
                                                )
                                            },
                                        )
                                        .child(
                                            div()
                                                .id(("tab-command", index))
                                                .debug_selector(move || {
                                                    format!("tab-command-{index}")
                                                })
                                                .h(ui::u(26.))
                                                .px(ui::u(8.))
                                                .rounded(ui::u(3.))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .map(ui::menu_item(
                                                    &theme,
                                                    menu.selected == Some(index),
                                                ))
                                                .child(ui::menu_label(i18n::t!(label)))
                                                .child(
                                                    div()
                                                        .text_color(rgb(theme.muted))
                                                        .text_size(ui::u(12.))
                                                        .child(ui::menu_label(
                                                            settings::shortcuts::hint(binding, cx)
                                                                .unwrap_or_default(),
                                                        )),
                                                )
                                                .on_click(cx.listener(
                                                    move |workspace, _, window, cx| {
                                                        cx.stop_propagation();
                                                        workspace
                                                            .run_tab_menu_item(index, window, cx);
                                                    },
                                                )),
                                        )
                                },
                            )),
                    ),
            )
            .into_any_element(),
        )
    }

    fn run_tab_menu_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.tab_menu.as_ref() else {
            return;
        };
        match menu.items[index].0 {
            TabCommand::Close(scope) => {
                return self.close_tabs_action(&CloseTabs { scope }, window, cx);
            }
            TabCommand::TogglePin => return self.toggle_pin_action(&TogglePinTab, window, cx),
            TabCommand::Pane(action) => {
                let id = menu.target;
                self.tab_menu = None;
                self.activate(id, window, cx);
                self.pane_action(&action, window, cx);
                return;
            }
            TabCommand::OpenInFileManager => {
                if let Some(path) = self.tab_path(menu.target, cx) {
                    Self::open_path_in_file_manager(path.to_owned(), cx);
                }
            }
            TabCommand::Copy(kind) => {
                if let Some(path) = self.tab_path(menu.target, cx)
                    && let Some(path) = kind.resolve(path, &self.folders.roots)
                {
                    let item = path_clipboard_item(path);
                    cx.write_to_clipboard(item);
                }
            }
        }
        self.tab_menu = None;
        self.focus_workspace(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{CloseScope, TabCommand, Workspace};
    use gpui::{MouseButton, MouseDownEvent, TestAppContext, point, px};

    #[gpui::test]
    fn menu_starts_without_keyboard_highlight(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.open_tab_menu(0, point(px(20.), px(60.)), window, cx);
        });
        assert!(visual.debug_bounds("tab-command-10").is_some());
        for (keys, expected) in [
            ("", None),
            ("enter", None),
            ("down", Some(0)),
            ("up", Some(10)),
            ("down", Some(0)),
        ] {
            visual.simulate_keystrokes(keys);
            workspace.read_with(visual, |workspace, _| {
                assert_eq!(workspace.tab_menu.as_ref().unwrap().selected, expected);
                assert_eq!(workspace.tabs.len(), 1);
            });
        }
        visual.simulate_keystrokes("escape");
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.open_tab_menu(0, point(px(20.), px(60.)), window, cx);
        });
        visual.simulate_keystrokes("up");
        workspace.read_with(visual, |workspace, _| {
            assert_eq!(workspace.tab_menu.as_ref().unwrap().selected, Some(10));
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn tab_menu_targets_clicked_tab_and_preserves_active_tab(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_keystrokes("ctrl-n ctrl-n");
        visual.simulate_input("unsaved");
        visual.run_until_parked();
        let position = visual.debug_bounds("file-tab-1").unwrap().center();
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Right,
            position,
            click_count: 1,
            modifiers: Default::default(),
            first_mouse: false,
        });
        visual.run_until_parked();
        assert!(visual.debug_bounds("tab-context-menu").is_some());
        workspace.read_with(visual, |workspace, cx| {
            assert_eq!(workspace.active, 2);
            for (scope, expected) in [
                (CloseScope::Current, vec![1]),
                (CloseScope::Others, vec![0, 2]),
                (CloseScope::Left, vec![0]),
                (CloseScope::Right, vec![2]),
                (CloseScope::Clean, vec![0, 1]),
                (CloseScope::All, vec![0, 1, 2]),
            ] {
                assert_eq!(workspace.tab_targets(1, scope, cx), expected);
            }
        });
        let close = visual.debug_bounds("tab-command-0").unwrap().center();
        visual.simulate_click(close, Default::default());
        workspace.read_with(visual, |workspace, _| {
            assert_eq!(workspace.active, 2);
            assert_eq!(
                workspace.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(),
                vec![0, 2]
            );
            assert!(workspace.tab_menu.is_none());
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn path_commands_target_the_clicked_tab(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let root = dir.join("project");
        let relative = std::path::Path::new("nested").join("note.md");
        let file = root.join(&relative);
        let outside = dir.join("other.md");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "").unwrap();
        std::fs::write(&outside, "").unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::new(vec![root, file.clone(), outside.clone()], window, cx)
        });
        workspace.update_in(visual, |w, _, cx| w.toggle_pin(0, cx));
        visual.run_until_parked();
        for (tab, target, expected, use_keyboard) in [
            ("file-tab-0", &file, &relative, false),
            ("file-tab-0", &file, &file, true),
            ("file-tab-1", &outside, &outside, true),
        ] {
            let position = visual.debug_bounds(tab).unwrap().center();
            visual.simulate_mouse_down(position, MouseButton::Right, Default::default());
            visual.simulate_mouse_up(position, MouseButton::Right, Default::default());
            workspace.read_with(visual, |workspace, cx| {
                let menu = workspace.tab_menu.as_ref().unwrap();
                assert!(matches!(
                    menu.items[11],
                    (TabCommand::OpenInFileManager, "files.open_in_file_manager")
                ));
                assert_eq!(workspace.tab_path(menu.target, cx), Some(target.as_path()));
            });
            if use_keyboard {
                visual.simulate_keystrokes("up enter");
            } else {
                let row = visual.debug_bounds("tab-command-12").unwrap().center();
                visual.simulate_click(row, Default::default());
            }
            workspace.read_with(visual, |workspace, cx| {
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().unwrap(),
                    i18n::display_path(expected)
                );
                assert_eq!(workspace.active, 1);
                assert!(workspace.is_tab_pinned(0));
                assert!(workspace.tab_menu.is_none());
            });
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn pinned_tabs_keep_their_editor_and_survive_close_shortcuts(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_keystrokes("ctrl-n ctrl-n ctrl-n");
        let pin_keys = if cfg!(target_os = "macos") {
            "cmd-k shift-enter"
        } else {
            "ctrl-k shift-enter"
        };
        visual.simulate_keystrokes(pin_keys);
        visual.simulate_input("keep this draft");
        workspace.update_in(visual, |w, window, cx| {
            w.open_tab_menu(1, point(px(20.), px(60.)), window, cx);
        });
        // Pin an inactive tab using the keyboard in its context menu.
        visual.simulate_keystrokes("up enter");
        workspace.read_with(visual, |w, cx| {
            assert_eq!(w.active, 3);
            assert_eq!(w.pinned_count(w.panes.active), 2);
            assert_eq!(
                w.tabs.iter().map(|t| t.id).collect::<Vec<_>>(),
                [3, 1, 0, 2]
            );
            for (scope, expected) in [
                (CloseScope::All, vec![0, 2]),
                (CloseScope::Others, vec![2]),
                (CloseScope::Left, vec![]),
                (CloseScope::Right, vec![2]),
                (CloseScope::Clean, vec![0, 2]),
            ] {
                assert_eq!(w.tab_targets(0, scope, cx), expected);
            }
        });
        visual.simulate_keystrokes("ctrl-w");
        workspace.read_with(visual, |w, _| assert_eq!(w.active, 0));
        let pin = visual.debug_bounds("unpin-tab-1").unwrap().center();
        visual.simulate_click(pin, Default::default());
        workspace.read_with(visual, |w, _| {
            assert_eq!(w.active, 0);
            assert_eq!(w.pinned_count(w.panes.active), 1);
            assert_eq!(w.tabs[1].id, 1);
        });
        visual.simulate_keystrokes("ctrl-k u ctrl-w");
        workspace.read_with(visual, |w, cx| {
            assert_eq!(w.tabs.len(), 1);
            assert!(w.tabs[0].editor.read(cx).is_dirty());
            assert_eq!(w.active, 3);
        });
        // Explicit Close in the tab menu still offers the normal unsaved-change prompt.
        workspace.update_in(visual, |w, window, cx| {
            w.open_tab_menu(3, point(px(20.), px(60.)), window, cx);
        });
        visual.simulate_keystrokes("down enter");
        visual.simulate_prompt_answer(i18n::t!("files.discard"));
        visual.run_until_parked();
        workspace.read_with(visual, |w, _| {
            assert!(w.tabs.is_empty());
            assert_eq!(w.pinned_count(w.panes.active), 0);
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn tab_shortcuts_close_each_scope(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (keys, expected) in [
            ("ctrl-alt-t", vec![1]),
            ("ctrl-k e", vec![1, 2]),
            ("ctrl-k t", vec![0, 1]),
            ("ctrl-k u", vec![]),
            ("ctrl-w a", vec![]),
        ] {
            let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
            visual.simulate_keystrokes("ctrl-n ctrl-n");
            workspace.update_in(visual, |workspace, window, cx| {
                workspace.activate(1, window, cx);
                if keys == "ctrl-w a" {
                    workspace.open_tab_menu(1, point(px(20.), px(60.)), window, cx);
                }
            });
            visual.simulate_keystrokes(keys);
            visual.run_until_parked();
            workspace.read_with(visual, |workspace, _| {
                assert_eq!(
                    workspace.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(),
                    expected,
                    "{keys}"
                );
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn bulk_discard_closes_documents_not_window(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_input("first edit");
        visual.simulate_keystrokes("ctrl-n");
        visual.simulate_input("second edit");
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.open_tab_menu(1, point(px(20.), px(60.)), window, cx);
        });
        visual.simulate_keystrokes("ctrl-w a");
        visual.simulate_prompt_answer(i18n::t!("files.discard"));
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| assert!(workspace.tabs.is_empty()));
        assert!(visual.debug_bounds("welcome-page").is_some());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn bulk_close_cancel_is_atomic_and_clean_keeps_edits(cx: &mut TestAppContext) {
        cx.update(|cx| {
            theme::init(cx);
            crate::install_prompt_renderer(cx);
        });
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_keystrokes("ctrl-n");
        visual.simulate_input("unsaved");
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.open_tab_menu(1, point(px(20.), px(60.)), window, cx);
        });
        visual.simulate_keystrokes("ctrl-w a");
        visual.run_until_parked();
        assert!(visual.debug_bounds("prompt-content").is_some());
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| assert_eq!(workspace.tabs.len(), 2));
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.open_tab_menu(1, point(px(20.), px(60.)), window, cx);
        });
        visual.simulate_keystrokes("ctrl-k u");
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, cx| {
            assert_eq!(workspace.tabs.len(), 1);
            assert_eq!(workspace.tabs[0].id, 1);
            assert!(workspace.is_dirty(cx));
        });
        visual.update(|window, _| window.remove_window());
    }
}
