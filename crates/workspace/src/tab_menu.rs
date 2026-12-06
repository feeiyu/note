//! Tab commands share one target selection and one unsaved-change confirmation.
use super::*;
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

pub(super) const ITEMS: [(CloseScope, &str, &[&str]); 6] = [
    (CloseScope::Current, "tabs.close", &[]),
    (CloseScope::Others, "tabs.others", &["ctrl-alt-t"]),
    (CloseScope::Left, "tabs.left", &["ctrl-k e"]),
    (CloseScope::Right, "tabs.right", &["ctrl-k t"]),
    (CloseScope::Clean, "tabs.clean", &["ctrl-k u"]),
    (CloseScope::All, "tabs.all", &["ctrl-w a"]),
];

pub(super) fn init(cx: &mut App) {
    settings::shortcuts::register(
        cx,
        ITEMS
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
            }),
    );
}

pub(super) struct TabMenu {
    target: usize,
    position: Point<Pixels>,
    focus: FocusHandle,
    selected: Option<usize>,
}

impl Workspace {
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
        self.tab_menu = Some(TabMenu {
            target,
            position,
            focus,
            selected: None,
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
                            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                            .on_mouse_down_out(cx.listener(|workspace, _, window, cx| {
                                workspace.tab_menu = None;
                                workspace.focus_workspace(window, cx);
                                cx.notify();
                            }))
                            .on_key_down(cx.listener(
                                |workspace, event: &KeyDownEvent, window, cx| {
                                    let Some(menu) = workspace.tab_menu.as_mut() else {
                                        return;
                                    };
                                    match event.keystroke.key.as_str() {
                                        "escape" => {
                                            workspace.tab_menu = None;
                                            workspace.focus_workspace(window, cx);
                                        }
                                        "up" => {
                                            menu.selected = Some(
                                                menu.selected.map_or(ITEMS.len() - 1, |index| {
                                                    (index + ITEMS.len() - 1) % ITEMS.len()
                                                }),
                                            );
                                        }
                                        "down" => {
                                            menu.selected = Some(
                                                menu.selected
                                                    .map_or(0, |index| (index + 1) % ITEMS.len()),
                                            );
                                        }
                                        "enter" => {
                                            let Some(selected) = menu.selected else {
                                                cx.stop_propagation();
                                                return;
                                            };
                                            let scope = ITEMS[selected].0;
                                            workspace.close_tabs_action(
                                                &CloseTabs { scope },
                                                window,
                                                cx,
                                            );
                                        }
                                        _ => return,
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                },
                            ))
                            .children(ITEMS.iter().enumerate().map(
                                |(index, &(scope, label, _))| {
                                    div()
                                        .when(index == 2 || index == 4, |group| {
                                            group.child(
                                                div()
                                                    .h(px(1.))
                                                    .my(ui::u(4.))
                                                    .bg(rgb(theme.border_variant)),
                                            )
                                        })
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
                                                .cursor_pointer()
                                                .when(menu.selected == Some(index), |row| {
                                                    row.bg(rgb(theme.menu_selected))
                                                })
                                                .hover(move |style| {
                                                    style.bg(rgb(theme.menu_selected))
                                                })
                                                .child(i18n::t!(label))
                                                .child(
                                                    div()
                                                        .text_color(rgb(theme.muted))
                                                        .text_size(ui::u(12.))
                                                        .child(
                                                            settings::shortcuts::hint(label, cx)
                                                                .unwrap_or_default(),
                                                        ),
                                                )
                                                .on_click(cx.listener(
                                                    move |workspace, _, window, cx| {
                                                        cx.stop_propagation();
                                                        workspace.close_tabs_action(
                                                            &CloseTabs { scope },
                                                            window,
                                                            cx,
                                                        );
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
}

#[cfg(test)]
mod tests {
    use super::{CloseScope, Workspace};
    use gpui::{MouseButton, MouseDownEvent, TestAppContext, point, px};

    #[gpui::test]
    fn menu_starts_without_keyboard_highlight(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.open_tab_menu(0, point(px(20.), px(60.)), window, cx);
        });
        for (keys, expected) in [
            ("", None),
            ("enter", None),
            ("down", Some(0)),
            ("up", Some(5)),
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
            assert_eq!(workspace.tab_menu.as_ref().unwrap().selected, Some(5));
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
