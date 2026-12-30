//! Zed-style title-bar menus: one trigger when closed, a row of categories
//! and one keyboard-navigable dropdown when open.
use super::*;
use commands::{Category, Command, Item, MenuAction};
use gpui::prelude::*;
use ui::menu::{Command as MenuCommand, Submenu};

pub(super) struct AppMenu {
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    panels: Vec<MenuPanel>,
    _blur: Subscription,
    _activation: Subscription,
}

struct MenuPanel {
    category: Category,
    selected: Option<usize>,
    scroll: ScrollHandle,
}

impl MenuPanel {
    fn new(category: Category) -> Self {
        Self {
            category,
            selected: None,
            scroll: ScrollHandle::new(),
        }
    }

    fn selected_action(&self, workspace: &Workspace, cx: &App) -> Option<(usize, MenuAction)> {
        let index = self.selected?;
        let item = self.category.items(workspace, cx).into_iter().nth(index)?;
        Some((index, item.action))
    }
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
                    panels: vec![MenuPanel::new(Category::File)],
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
                    .on_scroll(|_, _, cx| cx.stop_propagation()),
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
        if let Some(menu) = &mut self.app_menu {
            menu.panels = vec![MenuPanel::new(category)];
            cx.notify();
        }
    }

    fn select_menu_row(
        &mut self,
        depth: usize,
        index: usize,
        child: Option<Category>,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.app_menu else {
            return;
        };
        let Some(panel) = menu.panels.get(depth) else {
            return;
        };
        if panel.selected == Some(index) && menu.panels.get(depth + 1).map(|p| p.category) == child
        {
            return;
        }
        menu.panels.truncate(depth + 1);
        menu.panels[depth].selected = Some(index);
        if let Some(child) = child {
            menu.panels.push(MenuPanel::new(child));
        }
        cx.notify();
    }

    fn activate_menu_row(
        &mut self,
        depth: usize,
        index: usize,
        action: MenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.enabled(self, cx) {
            match action {
                MenuAction::Submenu(child) => self.select_menu_row(depth, index, Some(child), cx),
                MenuAction::Run(command) => {
                    self.dismiss_app_menu(window, cx);
                    self.run_app_menu_command(command, window, cx);
                }
            }
        }
    }

    fn app_menu_command(
        &mut self,
        command: &MenuCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.app_menu.as_ref() else {
            return;
        };
        let depth = menu.panels.len() - 1;
        let panel = &menu.panels[depth];
        match *command {
            MenuCommand::Cancel if depth > 0 => {
                self.app_menu.as_mut().unwrap().panels.pop();
                cx.notify();
            }
            MenuCommand::Cancel => self.dismiss_app_menu(window, cx),
            MenuCommand::Select(selection) => {
                let items = panel.category.items(self, cx);
                let selected = selection
                    .indices(panel.selected, items.len())
                    .find(|&index| items[index].action.enabled(self, cx));
                let panel = &mut self.app_menu.as_mut().unwrap().panels[depth];
                panel.selected = selected;
                if let Some(index) = selected {
                    panel.scroll.scroll_to_item(index);
                }
                cx.notify();
            }
            MenuCommand::Confirm => {
                if let Some((index, action)) = panel.selected_action(self, cx) {
                    self.activate_menu_row(depth, index, action, window, cx);
                }
            }
        }
    }

    fn app_menu_submenu(&mut self, command: &Submenu, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.app_menu else {
            return;
        };
        let depth = menu.panels.len() - 1;
        let panel = &menu.panels[depth];
        match command {
            Submenu::Parent if depth > 0 => self.app_menu_command(&MenuCommand::Cancel, window, cx),
            Submenu::Parent => self.select_app_menu_category(panel.category.adjacent(true), cx),
            Submenu::Child => {
                if let Some((index, action)) = panel.selected_action(self, cx)
                    && action.submenu().is_some()
                {
                    self.activate_menu_row(depth, index, action, window, cx);
                } else if depth == 0 {
                    self.select_app_menu_category(panel.category.adjacent(false), cx);
                }
            }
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
        let max_width = (viewport.width - ui::scaled(12., cx)).max(px(1.));
        deferred(
            anchored().snap_to_window().child(
                div()
                    .id("app-menu")
                    .debug_selector(|| "app-menu".into())
                    .key_context("Menu Submenu")
                    .track_focus(&menu.focus)
                    .on_action(cx.listener(Self::app_menu_command))
                    .on_action(cx.listener(Self::app_menu_submenu))
                    .on_key_down(cx.listener(|workspace, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "space" && !event.keystroke.modifiers.modified() {
                            workspace.app_menu_command(&MenuCommand::Confirm, window, cx);
                        }
                        cx.stop_propagation();
                    }))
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
                            .gap(ui::u(2.))
                            .rounded(ui::u(4.))
                            .bg(rgb(theme.title_bar))
                            .children(Category::TOP_LEVEL.into_iter().map(|category| {
                                let key = category.label();
                                let active = menu.panels[0].category == category;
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
                                    .when_else(
                                        active,
                                        |tab| tab.bg(rgb(theme.menu_selected)),
                                        |tab| tab.hover(move |style| style.bg(rgb(theme.hover))),
                                    )
                                    .child(ui::menu_label(i18n::t!(key)))
                                    .on_hover(cx.listener(move |workspace, hovered, _, cx| {
                                        if *hovered && !active {
                                            workspace.select_app_menu_category(category, cx);
                                        }
                                    }))
                                    .on_click(cx.listener(move |workspace, _, _, cx| {
                                        cx.stop_propagation();
                                        workspace.select_app_menu_category(category, cx);
                                    }))
                                    .when(active, |tab| {
                                        tab.child(
                                            div()
                                                .absolute()
                                                .left_0()
                                                .top(ui::u(icon_size + 6.))
                                                .child(
                                                    deferred(anchored().snap_to_window().child(
                                                        self.app_menu_dropdown(
                                                            menu,
                                                            0,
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
        depth: usize,
        max_width: Pixels,
        viewport_height: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = theme::theme(cx);
        let panel = &menu.panels[depth];
        let id = if depth > 0 {
            "app-menu-submenu"
        } else {
            "app-menu-dropdown"
        };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .occlude()
            .w(ui::u(300.))
            .max_w(max_width)
            .max_h(viewport_height * 0.64)
            .overflow_y_scroll()
            .track_scroll(&panel.scroll)
            .p(ui::u(4.))
            .rounded(ui::u(6.))
            .shadow_md()
            .bg(rgb(theme.menu))
            .border_1()
            .border_color(rgb(theme.border))
            .children(panel.category.items(self, cx).into_iter().enumerate().map(
                |(index, item)| {
                    let expanded = panel.selected == Some(index) && depth + 1 < menu.panels.len();
                    self.app_menu_row(panel, depth, index, item, cx)
                        .when(expanded, |row| {
                            row.relative().child(
                                div().absolute().left(relative(1.)).top_0().child(
                                    deferred(anchored().snap_to_window().child(
                                        self.app_menu_dropdown(
                                            menu,
                                            depth + 1,
                                            max_width,
                                            viewport_height,
                                            cx,
                                        ),
                                    ))
                                    .with_priority(4),
                                ),
                            )
                        })
                },
            ))
    }

    fn app_menu_row(
        &self,
        panel: &MenuPanel,
        depth: usize,
        index: usize,
        item: Item,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = theme::theme(cx);
        let enabled = item.action.enabled(self, cx);
        let icon_color = rgb(if enabled { theme.text } else { theme.muted }).into();
        let checked = matches!(&item.action, MenuAction::Run(c) if c.checked(self, cx));
        let selector = format!("app-menu-item-{}", item.id);
        let shortcut = item.shortcut(cx);
        let submenu = item.action.submenu();
        let label = item.label.to_string();
        let path_tip =
            matches!(item.action, MenuAction::Run(Command::OpenRecent(..))).then(|| label.clone());
        let action = item.action;
        div()
            .when(item.separator, |group| {
                group.child(div().h(px(1.)).my(ui::u(3.)).bg(rgb(theme.border_variant)))
            })
            .child(
                div()
                    .id(("app-menu-row", index))
                    .debug_selector(move || selector.clone())
                    .when_some(path_tip, |row, path| {
                        row.tooltip(move |_, cx| ui::text_tooltip(path.clone(), cx))
                    })
                    .h(ui::u(25.))
                    .px(ui::u(5.))
                    .rounded(ui::u(3.))
                    .flex()
                    .items_center()
                    .gap(ui::u(5.))
                    .when(!enabled, |row| row.text_color(rgb(theme.muted)))
                    .when(enabled, |row| {
                        row.when(panel.selected == Some(index), |row| {
                            row.bg(rgb(theme.hover))
                        })
                        .map(ui::menu_item(&theme, checked))
                        .on_mouse_move(cx.listener(move |workspace, _, _, cx| {
                            workspace.select_menu_row(depth, index, submenu, cx);
                        }))
                        .on_click(cx.listener(
                            move |workspace, _, window, cx| {
                                cx.stop_propagation();
                                workspace.activate_menu_row(
                                    depth,
                                    index,
                                    action.clone(),
                                    window,
                                    cx,
                                );
                            },
                        ))
                    })
                    .child(
                        div()
                            .w(ui::u(13.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(checked, |slot| {
                                slot.child(ui::Icon::Check.element(icon_color).size(ui::u(13.)))
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(ui::menu_label(label)),
                    )
                    .when(submenu.is_some(), |row| {
                        row.child(ui::Icon::ChevronRight.element(icon_color).size(ui::u(13.)))
                    })
                    .when_some(shortcut, |row, shortcut| {
                        row.child(
                            div()
                                .flex_none()
                                .text_size(ui::u(11.))
                                .text_color(rgb(theme.muted))
                                .child(ui::menu_label(shortcut)),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Category, Workspace};
    use crate::BuildInfo;
    use gpui::{KeyUpEvent, Keystroke, MouseButton, TestAppContext, VisualTestContext, px, size};

    fn click(visual: &mut VisualTestContext, selector: &'static str) {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        visual.simulate_click(bounds.center(), Default::default());
    }

    #[gpui::test]
    fn review_menu_routes_comments_commands_and_agent_installations(cx: &mut TestAppContext) {
        use crate::InstallReviewSkill;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Maya's notes.md");
        std::fs::write(&path, "A passage").unwrap();
        cx.update(theme::init);
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![path.clone()], window, cx));
        visual.simulate_resize(size(px(1200.), px(850.)));
        visual.run_until_parked();
        let requested = std::rc::Rc::new(std::cell::Cell::new(None));
        visual.update(|_, cx| {
            let requested = requested.clone();
            cx.subscribe(&workspace, move |_, agent: &InstallReviewSkill, _| {
                requested.set(Some(*agent))
            })
            .detach();
        });
        for (item, agent) in [
            ("app-menu-item-app_menu.codex", InstallReviewSkill::Codex),
            ("app-menu-item-app_menu.claude", InstallReviewSkill::Claude),
            (
                "app-menu-item-app_menu.generic",
                InstallReviewSkill::Generic,
            ),
        ] {
            click(visual, "title-app-icon");
            click(visual, "app_menu.review");
            click(visual, "app-menu-item-app_menu.install_skills");
            click(visual, item);
            assert_eq!(requested.take(), Some(agent));
        }
        click(visual, "title-app-icon");
        click(visual, "app_menu.review");
        click(visual, "app-menu-item-app_menu.copy_review");
        let copied = visual.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
        assert_eq!(
            copied,
            format!(
                "{} review start {}",
                ui::cli_hint(),
                release_channel::shell_argument(path.to_str().unwrap())
            )
        );
        visual.simulate_keystrokes("ctrl-home shift-right");
        click(visual, "title-app-icon");
        click(visual, "app_menu.edit");
        assert!(visual.debug_bounds("app-menu-item-comments.new").is_none());
        click(visual, "app_menu.review");
        click(visual, "app-menu-item-comments.new");
        visual.run_until_parked();
        assert!(visual.debug_bounds("comment-input").is_some());
    }

    #[gpui::test]
    fn immersive_writing_restores_modes_and_panels(cx: &mut TestAppContext) {
        use editor::WritingMode;
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_resize(size(px(1200.), px(850.)));
        visual.simulate_keystrokes("ctrl-shift-o f8");
        let chrome = ["outline-card", "file-tabs", "status-bar"];
        let before = chrome.map(|id| visual.debug_bounds(id).unwrap());
        click(visual, "title-app-icon");
        click(visual, "app_menu.view");
        click(visual, "app-menu-item-app_menu.immersive");
        for id in chrome {
            assert!(visual.debug_bounds(id).is_none(), "{id}");
        }
        workspace.read_with(visual, |w, cx| {
            assert!(w.immersive(cx));
            let e = w.active_menu_document().unwrap().text().unwrap().read(cx);
            assert!(e.writing_enabled(WritingMode::Focus));
            assert!(e.writing_enabled(WritingMode::Typewriter));
            assert!(!e.is_dirty());
        });
        visual.simulate_keystrokes("ctrl-f escape");
        assert!(workspace.read_with(visual, |w, cx| w.immersive(cx)));
        visual.simulate_keystrokes("escape");
        assert_eq!(chrome.map(|id| visual.debug_bounds(id).unwrap()), before);
        workspace.read_with(visual, |w, cx| {
            assert!(!w.immersive(cx));
            let e = w.active_menu_document().unwrap().text().unwrap().read(cx);
            assert!(e.writing_enabled(WritingMode::Focus));
            assert!(!e.writing_enabled(WritingMode::Typewriter));
        });
        visual.simulate_keystrokes("f9");
        workspace.read_with(visual, |w, cx| {
            let e = w.active_menu_document().unwrap().text().unwrap().read(cx);
            assert!(e.writing_enabled(WritingMode::Typewriter));
        });
        visual.simulate_keystrokes("f10 ctrl-n");
        assert!(visual.debug_bounds("file-tabs").is_some());
        visual.simulate_keystrokes("ctrl-tab");
        assert!(workspace.read_with(visual, |w, cx| w.immersive(cx)));
        visual.simulate_keystrokes("ctrl-shift-c");
        assert!(visual.debug_bounds("comments-card").is_some());
        let fullscreen = if cfg!(target_os = "macos") {
            "cmd-alt-f"
        } else {
            "f11"
        };
        for expected in [true, false] {
            visual.simulate_keystrokes(fullscreen);
            visual.update(|window, _| assert_eq!(window.is_fullscreen(), expected));
        }
    }

    #[gpui::test]
    fn disabled_hosting_hides_upload_and_publish_but_keeps_download(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(Workspace::with_empty_document);
        click(visual, "title-app-icon");
        click(visual, "app-menu-item-settings.images");
        assert!(
            visual
                .debug_bounds("app-menu-item-hosting.download_all")
                .is_some()
        );
        assert!(
            visual
                .debug_bounds("app-menu-item-hosting.upload_all")
                .is_none()
        );
        assert!(visual.debug_bounds("app-menu-item-hosting.copy").is_none());
        assert!(
            visual
                .debug_bounds("app-menu-item-hosting.export")
                .is_none()
        );
        visual.simulate_keystrokes("escape escape");
        visual.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-shift-p"
        } else {
            "ctrl-shift-p"
        });
        visual.simulate_input("Upload all local images");
        assert!(
            visual
                .debug_bounds("command-palette-item-hosting.upload_all")
                .is_none()
        );
    }

    #[gpui::test]
    fn image_download_returns_to_writing_without_confirmation(cx: &mut TestAppContext) {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/sample.png", server.local_addr().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("note.md");
        std::fs::write(&source, format!("![sample]({url})\n")).unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| s.source_mode = true);
        });
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![source], window, cx));
        visual.run_until_parked();
        let thread = std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            let mut request = [0; 1024];
            assert!(client.read(&mut request).unwrap() > 0);
            let bytes = image_hosting::test_image();
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            client.write_all(&bytes).unwrap();
        });
        let editor = workspace.read_with(visual, |w, _| {
            w.active_menu_document().unwrap().text().unwrap().clone()
        });
        editor.update(visual, |e, cx| {
            e.execute(
                editor::Command::Images(editor::ImageAction::Download(0)),
                cx,
            )
        });
        visual.run_until_parked();
        assert!(!visual.has_pending_prompt());
        let message = i18n::t!("hosting.downloaded", count = 1);
        assert!(visual.debug_bounds("workspace-notice").is_some());
        workspace.read_with(visual, |w, cx| {
            assert_eq!(w.transient_notice.as_ref().unwrap().0.to_string(), message);
            assert_ne!(editor.read(cx).status_summary(), message);
        });
        thread.join().unwrap();
        visual.simulate_keystrokes("ctrl-end");
        visual.simulate_input("more");
        editor.read_with(visual, |e, _| {
            let text = e.markdown_snapshot().unwrap().rope.to_string();
            assert!(text.contains("./assets/") && text.ends_with("more"));
        });
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(4));
        visual.run_until_parked();
        assert!(visual.debug_bounds("workspace-notice").is_none());
    }

    #[gpui::test]
    #[cfg(unix)]
    fn image_publishing_and_upload_share_menu_commands_but_not_mutations(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("note.md");
        let image = dir.path().join("photo.png");
        let original = "![first](photo.png)\n\n![second](./photo.png)\n";
        std::fs::write(&source, original).unwrap();
        std::fs::write(&image, image_hosting::test_image()).unwrap();
        let tool = dir.path().join("mock.sh");
        std::fs::write(&tool, "echo https://example.invalid/hosted.png\n").unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |value| {
                value.image_uploader = settings::ImageUploader::Custom;
                value.image_upload_command = format!("sh '{}'", tool.display());
                value.source_mode = true;
            });
        });
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![source.clone()], window, cx));
        visual.run_until_parked();
        let content = |visual: &mut VisualTestContext| {
            workspace.read_with(visual, |w, cx| {
                w.active_menu_document()
                    .unwrap()
                    .text()
                    .unwrap()
                    .read(cx)
                    .markdown_snapshot()
                    .unwrap()
                    .rope
                    .to_string()
            })
        };
        let menu = |visual: &mut VisualTestContext, key| {
            click(visual, "title-app-icon");
            click(visual, "app-menu-item-settings.images");
            click(visual, key);
            visual.run_until_parked();
        };
        menu(visual, "app-menu-item-hosting.upload_all");
        visual.simulate_prompt_answer(i18n::t!("common.cancel"));
        visual.run_until_parked();
        assert_eq!(content(visual), original);
        visual.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-shift-p"
        } else {
            "ctrl-shift-p"
        });
        visual.simulate_input("Copy Markdown for publishing");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        visual.simulate_prompt_answer(i18n::t!("hosting.continue"));
        visual.run_until_parked();
        assert!(!visual.has_pending_prompt());
        let published = visual.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
        assert_eq!(
            published
                .matches("https://example.invalid/hosted.png")
                .count(),
            2
        );
        assert_eq!(content(visual), original);
        menu(visual, "app-menu-item-hosting.export");
        visual.simulate_new_path_selection(|_| Some(source.clone()));
        visual.run_until_parked();
        assert!(!visual.has_pending_prompt());
        assert!(visual.debug_bounds("project-error-notification").is_some());
        click(visual, "dismiss-project-error");
        assert_eq!(std::fs::read_to_string(&source).unwrap(), original);
        let target = dir.path().join("published.md");
        menu(visual, "app-menu-item-hosting.export");
        visual.simulate_new_path_selection(|_| Some(target.clone()));
        visual.run_until_parked();
        visual.simulate_prompt_answer(i18n::t!("hosting.continue"));
        visual.run_until_parked();
        assert!(!visual.has_pending_prompt());
        assert_eq!(std::fs::read_to_string(target).unwrap(), published);
        assert_eq!(content(visual), original);
        menu(visual, "app-menu-item-hosting.upload_all");
        visual.simulate_prompt_answer(i18n::t!("hosting.continue"));
        visual.run_until_parked();
        assert!(!visual.has_pending_prompt());
        assert!(visual.debug_bounds("workspace-notice").is_some());
        workspace.read_with(visual, |w, cx| {
            let editor = w.active_menu_document().unwrap().text().unwrap().read(cx);
            let message = i18n::t!("hosting.uploaded", count = 1);
            assert_eq!(w.transient_notice.as_ref().unwrap().0.to_string(), message);
            assert_ne!(editor.status_summary(), message);
        });
        click(visual, "dismiss-workspace-notice");
        assert!(visual.debug_bounds("workspace-notice").is_none());
        assert_eq!(content(visual), published);
        visual.simulate_keystrokes("ctrl-z");
        assert_eq!(content(visual), original);
        assert!(image.is_file());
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
            pdf_export::render(&snapshot, Some(&source), &Default::default()).unwrap()
        );
        assert_eq!(std::fs::read_to_string(&source).unwrap(), "On disk");
        workspace.read_with(visual, |w, cx| {
            let tab = w.active_menu_document().unwrap().read(cx);
            assert_eq!(tab.path(), Some(source.as_path()));
            assert!(tab.is_dirty());
        });
    }

    #[gpui::test]
    fn recent_submenu_groups_reopen_and_clear_without_closing_tabs(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recent.md");
        std::fs::write(&path, "note").unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![], window, cx));
        let groups = |w: &Workspace, cx: &gpui::App| {
            Category::Recent
                .items(w, cx)
                .into_iter()
                .map(|item| item.separator)
                .collect::<Vec<_>>()
        };
        workspace.update_in(visual, |w, window, cx| {
            assert_eq!(groups(w, cx), [false, true]);
            w.open_path(path.clone(), window, cx);
            assert_eq!(groups(w, cx), [false, true, true]);
            w.open_path(dir.path().into(), window, cx);
            assert_eq!(groups(w, cx), [false, true, true, true]);
        });
        visual.run_until_parked();
        workspace.update_in(visual, |w, window, cx| w.close_tab(w.active, window, cx));
        click(visual, "title-app-icon");
        let trigger = visual
            .debug_bounds("app-menu-item-app_menu.open_recent")
            .unwrap();
        visual.simulate_mouse_move(trigger.center(), None, Default::default());
        assert!(visual.debug_bounds("app-menu-submenu").is_some());
        visual.simulate_keystrokes("left");
        assert!(visual.debug_bounds("app-menu-submenu").is_none());
        visual.simulate_keystrokes("right down enter");
        visual.run_until_parked();
        workspace.read_with(visual, |w, cx| {
            assert_eq!(w.tabs.len(), 1);
            assert_eq!(
                w.tabs[0].path(cx),
                Some(path.canonicalize().unwrap().as_path())
            );
            assert!(w.closed_files.is_empty());
            assert_eq!(w.recent_files.len(), 1);
        });
        click(visual, "title-app-icon");
        click(visual, "app-menu-item-app_menu.open_recent");
        click(visual, "app-menu-item-app_menu.clear_recent");
        workspace.read_with(visual, |w, cx| {
            assert_eq!(groups(w, cx), [false, true]);
            assert_eq!(w.tabs.len(), 1);
            assert_eq!(w.folders.roots.len(), 1);
        });
    }

    #[gpui::test]
    fn save_as_changes_the_active_file_only_after_success(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("first.txt");
        let copy = dir.path().join("copy.txt");
        std::fs::write(&source, "original").unwrap();
        std::fs::write(&copy, "previous destination").unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![source.clone()], window, cx));
        visual.run_until_parked();
        visual.simulate_keystrokes("ctrl-end");
        visual.simulate_input(" edited");
        for dest in [None, Some(copy.clone())] {
            click(visual, "title-app-icon");
            click(visual, "app-menu-item-app_menu.save_as");
            visual.simulate_new_path_selection(|_| dest.clone());
            visual.run_until_parked();
            workspace.read_with(visual, |w, cx| {
                let doc = w.active_menu_document().unwrap().read(cx);
                assert_eq!(
                    doc.path().unwrap().canonicalize().unwrap(),
                    dest.as_ref().unwrap_or(&source).canonicalize().unwrap()
                );
                assert_eq!(doc.is_dirty(), dest.is_none());
            });
        }
        assert_eq!(std::fs::read_to_string(&source).unwrap(), "original");
        assert_eq!(std::fs::read_to_string(copy).unwrap(), "original edited");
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
        for category in Category::TOP_LEVEL {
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
        visual.simulate_keystrokes("left end ctrl-p up");
        assert_eq!(
            visual.debug_bounds("app-menu-dropdown").unwrap().left(),
            visual.debug_bounds("app_menu.file").unwrap().left()
        );
        workspace.read_with(visual, |workspace, cx| {
            let menu = &workspace.app_menu.as_ref().unwrap().panels[0];
            assert!(menu.category == Category::File);
            let items = menu.category.items(workspace, cx);
            // After Quit and Settings, skip disabled document commands.
            assert_eq!(items[menu.selected.unwrap()].id, "app_menu.open_recent");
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
