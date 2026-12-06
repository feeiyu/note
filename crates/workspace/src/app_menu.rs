//! Zed-style title-bar menus: one trigger when closed, a row of categories
//! and one keyboard-navigable dropdown when open.
use super::*;
use commands::{Category, Command, Item};
use gpui::prelude::*;

pub(super) struct AppMenu {
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    category: Category,
    selected: Option<usize>,
    scroll: ScrollHandle,
    _blur: Subscription,
    _activation: Subscription,
}

impl Workspace {
    pub(super) fn title_bar_app_menu(
        &self,
        icon_size: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .relative()
            .size(ui::u(icon_size))
            .child(if let Some(menu) = &self.app_menu {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .child(self.app_menu_view(menu, icon_size, window, cx))
                    .into_any_element()
            } else {
                self.app_menu_trigger(cx).into_any_element()
            })
    }

    fn app_menu_trigger(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        div()
            .id("title-app-icon")
            .debug_selector(|| "title-app-icon".into())
            .aria_label(i18n::t!("app_menu.title"))
            .track_focus(&self.app_menu_trigger_focus)
            .occlude()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(ui::u(6.))
            .cursor_pointer()
            .hover(move |style| style.bg(rgb(theme.hover)))
            .focus_visible(move |style| style.bg(rgb(theme.hover)))
            .on_click(cx.listener(|workspace, event, window, cx| {
                cx.stop_propagation();
                let return_focus = matches!(event, ClickEvent::Keyboard(_))
                    .then(|| window.focused(cx))
                    .flatten();
                if let Some(document) = workspace.active_menu_document() {
                    document.dismiss_popups(window, cx);
                }
                workspace.tab_menu = None;
                workspace.folders.menu = None;
                workspace.docks.dismiss();
                let focus = cx.focus_handle();
                let blur = cx.on_focus_out(&focus, window, |workspace, _, _, cx| {
                    workspace.app_menu = None;
                    cx.notify();
                });
                let activation = cx.observe_window_activation(window, |workspace, window, cx| {
                    if !window.is_window_active() {
                        workspace.dismiss_app_menu(window, cx);
                    }
                });
                window.focus(&focus, cx);
                workspace.app_menu = Some(AppMenu {
                    focus,
                    return_focus,
                    category: Category::File,
                    selected: None,
                    scroll: ScrollHandle::new(),
                    _blur: blur,
                    _activation: activation,
                });
                cx.notify();
            }))
            .child(ui::Icon::Note.element(rgb(theme.text).into()))
    }

    pub(super) fn app_menu_backdrop(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.app_menu.as_ref()?;
        Some(
            deferred(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_any_mouse_down(cx.listener(|workspace, _, window, cx| {
                        workspace.dismiss_app_menu(window, cx);
                        cx.stop_propagation();
                    }))
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation()),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    pub(super) fn dismiss_app_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.app_menu.take() {
            if let Some(focus) = menu.return_focus {
                window.focus(&focus, cx);
            } else {
                self.focus_workspace(window, cx);
            }
            cx.notify();
        }
    }

    fn select_app_menu_category(&mut self, category: Category, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.app_menu
            && menu.category != category
        {
            menu.category = category;
            menu.selected = None;
            menu.scroll = ScrollHandle::new();
            cx.notify();
        }
    }

    fn activate_app_menu_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if command.enabled(self, cx) {
            self.dismiss_app_menu(window, cx);
            self.run_app_menu_command(command, window, cx);
        }
    }

    fn app_menu_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.app_menu.as_ref() else {
            return;
        };
        cx.stop_propagation();
        if event.keystroke.modifiers.control
            || event.keystroke.modifiers.platform
            || event.keystroke.modifiers.alt
        {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" | "tab" => self.dismiss_app_menu(window, cx),
            "left" | "right" => {
                let category = menu.category.adjacent(event.keystroke.key == "left");
                self.select_app_menu_category(category, cx);
            }
            "up" | "down" => {
                let items = menu.category.items(self);
                let len = items.len();
                let up = event.keystroke.key == "up";
                let step = if up { len - 1 } else { 1 };
                let first = menu
                    .selected
                    .map_or(if up { len - 1 } else { 0 }, |index| (index + step) % len);
                let selected = (0..len)
                    .map(|offset| (first + offset * step) % len)
                    .find(|&index| items[index].command.enabled(self, cx));
                let menu = self.app_menu.as_mut().unwrap();
                menu.selected = selected;
                if let Some(index) = selected {
                    menu.scroll.scroll_to_item(index);
                }
                cx.notify();
            }
            "enter" | "space" => {
                if let Some(item) = menu
                    .selected
                    .and_then(|index| menu.category.items(self).into_iter().nth(index))
                {
                    self.activate_app_menu_command(item.command, window, cx);
                }
            }
            _ => {}
        }
    }

    fn app_menu_view(
        &self,
        menu: &AppMenu,
        icon_size: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = theme::theme(cx);
        let viewport = window.viewport_size();
        let max_width = (viewport.width
            - if cfg!(target_os = "macos") {
                px(84.)
            } else {
                px(0.)
            }
            - ui::scaled(12., cx))
        .max(px(1.));
        deferred(
            anchored().snap_to_window().child(
                div()
                    .id("app-menu")
                    .debug_selector(|| "app-menu".into())
                    .track_focus(&menu.focus)
                    .on_key_down(cx.listener(Self::app_menu_key_down))
                    .flex()
                    .flex_col()
                    .items_start()
                    .max_w(max_width)
                    .text_color(rgb(theme.text))
                    .text_size(ui::u(13.))
                    .child(
                        div()
                            .debug_selector(|| "app-menu-bar".into())
                            .occlude()
                            .flex()
                            .flex_wrap()
                            .rounded(ui::u(4.))
                            .bg(rgb(theme.title_bar))
                            .children(Category::ALL.into_iter().map(|category| {
                                let key = category.label();
                                div()
                                    .id(key)
                                    .debug_selector(move || key.into())
                                    .relative()
                                    .h(ui::u(icon_size))
                                    .px(ui::u(6.))
                                    .flex()
                                    .items_center()
                                    .rounded(ui::u(4.))
                                    .cursor_pointer()
                                    .hover(move |style| style.bg(rgb(theme.hover)))
                                    .when(menu.category == category, |tab| {
                                        tab.bg(rgb(theme.menu_selected))
                                    })
                                    .child(i18n::t!(key))
                                    .on_hover(cx.listener(move |workspace, hovered, _, cx| {
                                        if *hovered {
                                            workspace.select_app_menu_category(category, cx);
                                        }
                                    }))
                                    .on_click(cx.listener(move |workspace, _, _, cx| {
                                        cx.stop_propagation();
                                        workspace.select_app_menu_category(category, cx);
                                    }))
                                    .when(menu.category == category, |tab| {
                                        tab.child(
                                            div()
                                                .absolute()
                                                .left_0()
                                                .top(ui::u(icon_size + 6.))
                                                .child(
                                                    deferred(anchored().snap_to_window().child(
                                                        self.app_menu_dropdown(
                                                            menu,
                                                            max_width,
                                                            viewport.height,
                                                            cx,
                                                        ),
                                                    ))
                                                    .with_priority(3),
                                                ),
                                        )
                                    })
                            })),
                    ),
            ),
        )
        .with_priority(2)
    }

    fn app_menu_dropdown(
        &self,
        menu: &AppMenu,
        max_width: Pixels,
        viewport_height: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = theme::theme(cx);
        div()
            .id("app-menu-dropdown")
            .debug_selector(|| "app-menu-dropdown".into())
            .occlude()
            .w(ui::u(300.))
            .max_w(max_width)
            .max_h(viewport_height * 0.64)
            .overflow_y_scroll()
            .track_scroll(&menu.scroll)
            .p(ui::u(4.))
            .rounded(ui::u(6.))
            .shadow_md()
            .bg(rgb(theme.menu))
            .border_1()
            .border_color(rgb(theme.border))
            .children(
                menu.category
                    .items(self)
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| self.app_menu_row(menu, index, item, cx)),
            )
    }

    fn app_menu_row(
        &self,
        menu: &AppMenu,
        index: usize,
        item: Item,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = theme::theme(cx);
        let enabled = item.command.enabled(self, cx);
        let checked = item.command.checked(self, cx);
        let icon = item.command.menu_icon();
        let selector = format!("app-menu-item-{}", item.id);
        let shortcut = item.shortcut(cx);
        let command = item.command;
        div()
            .when(item.separator, |group| {
                group.child(div().h(px(1.)).my(ui::u(3.)).bg(rgb(theme.border_variant)))
            })
            .child(
                div()
                    .id(("app-menu-row", index))
                    .debug_selector(move || selector.clone())
                    .h(ui::u(25.))
                    .px(ui::u(5.))
                    .rounded(ui::u(3.))
                    .flex()
                    .items_center()
                    .gap(ui::u(5.))
                    .when(!enabled, |row| row.text_color(rgb(theme.muted)))
                    .when(enabled, |row| {
                        row.cursor_pointer()
                            .hover(move |style| style.bg(rgb(theme.menu_selected)))
                            .when(menu.selected == Some(index), |row| {
                                row.bg(rgb(theme.menu_selected))
                            })
                            .on_click(cx.listener(move |workspace, _, window, cx| {
                                cx.stop_propagation();
                                workspace.activate_app_menu_command(command.clone(), window, cx);
                            }))
                    })
                    .child(
                        div()
                            .w(ui::u(13.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(icon, |slot, icon| {
                                slot.child(icon.element(rgb(theme.muted).into()).size(ui::u(13.)))
                            })
                            .when(icon.is_none() && checked, |slot| slot.child("✓")),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(item.label.to_string()),
                    )
                    .when(icon.is_some() && checked, |row| row.child("✓"))
                    .when_some(shortcut, |row, shortcut| {
                        row.child(
                            div()
                                .flex_none()
                                .text_size(ui::u(11.))
                                .text_color(rgb(theme.muted))
                                .child(shortcut),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Category, Workspace};
    use crate::BuildInfo;
    use gpui::{KeyUpEvent, Keystroke, MouseButton, TestAppContext, VisualTestContext};

    fn click(visual: &mut VisualTestContext, selector: &'static str) {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        visual.simulate_click(bounds.center(), Default::default());
    }

    #[gpui::test]
    fn file_menu_exports_the_unsaved_snapshot_without_saving_the_tab(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("note.md");
        std::fs::write(&source, "On disk").unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![source.clone()], window, cx));
        visual.run_until_parked();
        visual.simulate_keystrokes("ctrl-end");
        visual.simulate_input(" unsaved");
        let snapshot = workspace.read_with(visual, |w, cx| {
            w.active_menu_document()
                .unwrap()
                .text()
                .unwrap()
                .read(cx)
                .markdown_snapshot()
                .unwrap()
        });
        assert!(snapshot.rope.to_string().contains("unsaved"));
        let choose_export = |visual: &mut VisualTestContext| {
            click(visual, "title-app-icon");
            click(visual, "app-menu-item-app_menu.export_pdf");
        };
        choose_export(visual);
        visual.simulate_new_path_selection(|parent| {
            assert_eq!(parent, dir.path());
            None
        });
        visual.run_until_parked();
        assert!(!workspace.read_with(visual, |w, _| w.exporting_pdf));
        choose_export(visual);
        let pdf = dir.path().join("export.pdf");
        visual.simulate_new_path_selection(|_| Some(pdf.clone()));
        visual.run_until_parked();
        assert_eq!(
            std::fs::read(&pdf).unwrap(),
            pdf_export::render(&snapshot, Some(&source)).unwrap()
        );
        assert_eq!(std::fs::read_to_string(&source).unwrap(), "On disk");
        workspace.read_with(visual, |w, cx| {
            let tab = w.active_menu_document().unwrap().read(cx);
            assert_eq!(tab.path(), Some(source.as_path()));
            assert!(tab.is_dirty());
        });
    }

    #[gpui::test]
    fn export_command_is_available_only_for_markdown(cx: &mut TestAppContext) {
        use crate::commands::Command::ExportPdf;
        cx.update(theme::init);
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));
        assert!(!workspace.read_with(visual, |w, cx| ExportPdf.enabled(w, cx)));
        workspace.update_in(visual, |w, window, cx| w.add_tab(None, window, cx));
        assert!(workspace.read_with(visual, |w, cx| ExportPdf.enabled(w, cx)));
        workspace.update_in(visual, |w, window, cx| w.add_drawing(None, window, cx));
        assert!(!workspace.read_with(visual, |w, cx| ExportPdf.enabled(w, cx)));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain.txt");
        std::fs::write(&path, "# still a text file").unwrap();
        workspace.update_in(visual, |w, window, cx| w.open_path(path, window, cx));
        visual.run_until_parked();
        assert!(!workspace.read_with(visual, |w, cx| ExportPdf.enabled(w, cx)));
    }

    #[gpui::test]
    fn expands_categories_and_invokes_file_and_edit_commands(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));
        let icon = visual.debug_bounds("title-app-icon").unwrap();
        visual.simulate_mouse_down(icon.center(), MouseButton::Left, Default::default());
        assert!(!workspace.read_with(visual, |workspace, _| workspace.window_drag_pending));
        visual.simulate_mouse_up(icon.center(), MouseButton::Left, Default::default());
        assert!(visual.debug_bounds("title-app-icon").is_none());
        assert!(visual.debug_bounds("app_menu.note").is_none());
        let title = visual.debug_bounds("title-bar").unwrap();
        let bar = visual.debug_bounds("app-menu-bar").unwrap();
        let file = visual.debug_bounds("app_menu.file").unwrap();
        let dropdown = visual.debug_bounds("app-menu-dropdown").unwrap();
        assert_eq!(bar.left(), icon.left());
        assert_eq!(file.left(), bar.left());
        assert_eq!(dropdown.left(), file.left());
        assert!(dropdown.top() >= title.bottom());
        for category in Category::ALL {
            assert!(visual.debug_bounds(category.label()).is_some());
        }
        for selector in [
            "app-menu-item-common.system",
            "app-menu-item-common.light",
            "app-menu-item-common.dark",
        ] {
            assert!(visual.debug_bounds(selector).is_none());
        }
        click(visual, "app-menu-item-welcome.new_file");
        assert!(visual.debug_bounds("app-menu").is_none());
        assert_eq!(visual.debug_bounds("title-app-icon"), Some(icon));
        assert_eq!(
            workspace.read_with(visual, |workspace, _| workspace.tabs.len()),
            1
        );

        click(visual, "title-app-icon");
        let edit = visual.debug_bounds("app_menu.edit").unwrap();
        visual.simulate_mouse_move(edit.center(), None, Default::default());
        assert_eq!(
            visual.debug_bounds("app-menu-dropdown").unwrap().left(),
            edit.left()
        );
        click(visual, "app-menu-item-app_menu.replace");
        assert!(visual.debug_bounds("app-menu").is_none());
        assert!(
            visual
                .debug_bounds("search-replacement-container")
                .is_some()
        );
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn file_menu_opens_settings_and_quits(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let main = cx.add_window(Workspace::with_empty_document);
        let visual = &mut VisualTestContext::from_window(main.into(), cx);
        click(visual, "title-app-icon");
        assert!(
            visual
                .debug_bounds("app-menu-item-settings.title")
                .is_some()
        );
        assert!(visual.debug_bounds("app-menu-item-app_menu.quit").is_some());
        visual.simulate_keystrokes("up up enter");
        assert!(visual.debug_bounds("app-menu").is_none());
        let settings = cx.read(|cx| {
            cx.windows()
                .into_iter()
                .find_map(|window| window.downcast::<settings_ui::SettingsWindow>())
                .expect("Settings window should be open")
        });
        VisualTestContext::from_window(settings.into(), cx).simulate_keystrokes("escape");

        click(visual, "title-app-icon");
        visual.simulate_keystrokes("up enter");
        cx.read(|cx| assert!(cx.windows().is_empty()));
    }

    #[gpui::test]
    fn keyboard_navigation_switches_categories_and_skips_disabled_items(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));
        let press_enter = |visual: &mut VisualTestContext| {
            visual.simulate_keystrokes("enter");
            visual.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
            });
        };
        visual.simulate_keystrokes("shift-tab");
        press_enter(visual);
        assert!(visual.debug_bounds("app-menu").is_some());
        visual.simulate_keystrokes("escape");
        assert!(visual.debug_bounds("app-menu").is_none());
        assert!(visual.debug_bounds("title-app-icon").is_some());
        press_enter(visual); // Escape returns keyboard focus to the trigger.
        assert!(visual.debug_bounds("app-menu").is_some());
        visual.simulate_keystrokes("right");
        assert_eq!(
            visual.debug_bounds("app-menu-dropdown").unwrap().left(),
            visual.debug_bounds("app_menu.edit").unwrap().left()
        );
        visual.simulate_keystrokes("left up up up");
        assert_eq!(
            visual.debug_bounds("app-menu-dropdown").unwrap().left(),
            visual.debug_bounds("app_menu.file").unwrap().left()
        );
        workspace.read_with(visual, |workspace, _| {
            let menu = workspace.app_menu.as_ref().unwrap();
            assert!(menu.category == Category::File);
            let items = menu.category.items(workspace);
            // After Quit and Settings, skip disabled save/close items to Open Folder.
            assert_eq!(items[menu.selected.unwrap()].id, "workspace.open_folder");
        });
        visual.simulate_keystrokes("down down down enter");
        assert!(visual.debug_bounds("app-menu").is_none());
        assert_eq!(
            workspace.read_with(visual, |workspace, _| workspace.tabs.len()),
            1
        );
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn dismissing_menu_does_not_change_document_and_restores_focus(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        let icon = visual.debug_bounds("title-app-icon").unwrap().center();
        let outside = visual.debug_bounds("document-group").unwrap().center();
        visual.simulate_click(icon, Default::default());
        assert!(visual.debug_bounds("app-menu").is_some());
        visual.simulate_click(outside, Default::default());
        assert!(visual.debug_bounds("app-menu").is_none());
        visual.simulate_click(icon, Default::default());
        visual.simulate_keystrokes("escape");
        assert!(visual.debug_bounds("app-menu").is_none());
        visual.update(|window, cx| {
            let workspace = workspace.read(cx);
            assert_eq!(workspace.tabs.len(), 1);
            assert!(
                workspace.tabs[0]
                    .editor
                    .read(cx)
                    .focus_handle()
                    .is_focused(window)
            );
            window.remove_window();
        });
    }

    #[gpui::test]
    fn help_about_displays_binary_build_information(cx: &mut TestAppContext) {
        const COMMIT: &str = "1234567890abcdef1234567890abcdef12345678";
        cx.update(|cx| {
            theme::init(cx);
            cx.set_global(BuildInfo {
                version: "9.8.7",
                commit: Some(COMMIT),
            });
        });
        let (_, visual) = cx.add_window_view(Workspace::with_empty_document);
        click(visual, "title-app-icon");
        visual.simulate_keystrokes("left down enter");
        assert!(visual.debug_bounds("app-menu").is_none());
        let (title, details) = cx.pending_prompt().unwrap();
        assert!(title.contains(ui::APP_NAME));
        assert!(details.contains("9.8.7") && details.contains(COMMIT));
        assert!(details.contains(std::env::consts::OS) && details.contains(std::env::consts::ARCH));
        cx.simulate_prompt_answer(i18n::t!("common.ok"));
    }
}
