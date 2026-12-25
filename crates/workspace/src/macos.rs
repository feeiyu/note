//! macOS owns the menu bar and traffic lights. The workspace still owns the
//! commands, their availability and the close/recovery lifecycle.
use super::*;
use crate::commands::{Category, Command, MenuAction};
use settings::shortcuts;
use text_input::Edit;
use ui::window_frame::WindowCommand;

actions!(mac_menu, [Hide, HideOthers, ShowAll, Quit, Unavailable]);

struct Installed;
impl Global for Installed {}

pub fn init_macos(cx: &mut App) {
    if cx.has_global::<Installed>() {
        return;
    }
    cx.set_global(Installed);
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", WindowCommand::Minimize, None),
    ]);
    cx.on_action(|_: &Hide, cx| cx.hide())
        .on_action(|_: &HideOthers, cx| cx.hide_other_apps())
        .on_action(|_: &ShowAll, cx| cx.unhide_other_apps())
        .on_action(|_: &Quit, cx| {
            // The active window may be Settings. Wait for action dispatch to
            // release its window borrow before entering the workspace.
            cx.defer(|cx| {
                if let Some(main) = cx.windows().iter().find_map(|w| w.downcast::<Workspace>()) {
                    let _ = main.update(cx, |workspace, window, cx| {
                        window.activate_window();
                        if !window.has_active_prompt() {
                            workspace.request_close(window, cx);
                        }
                    });
                }
            });
        });
}

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = mac_menu, no_json)]
pub(super) struct Run {
    category: Category,
    id: SharedString,
}

// Use the same GPUI actions as text fields so that native Cut, Paste, Undo, etc.
// reach a focused field before falling back to the active document.
const EDIT_ACTIONS: [(Edit, Category, &str); 6] = [
    (Edit::Undo, Category::Edit, "app_menu.undo"),
    (Edit::Redo, Category::Edit, "app_menu.redo"),
    (Edit::Cut, Category::Edit, "editor.cut"),
    (Edit::Copy, Category::Edit, "editor.copy"),
    (Edit::Paste, Category::Edit, "editor.paste"),
    (Edit::SelectAll, Category::Selection, "editor.select_all"),
];

impl Run {
    fn action(&self) -> Box<dyn Action> {
        if let Some((edit, _, _)) = EDIT_ACTIONS
            .iter()
            .find(|(_, _, id)| *id == self.id.as_ref())
        {
            return Box::new(*edit);
        }
        match self.id.as_ref() {
            "app_menu.minimize" => Box::new(WindowCommand::Minimize),
            "app_menu.zoom_window" => Box::new(WindowCommand::Zoom),
            "app_menu.close_window" => Box::new(WindowCommand::Close),
            _ => Box::new(self.clone()),
        }
    }

    fn new(category: Category, id: impl Into<SharedString>) -> Self {
        Self {
            category,
            id: id.into(),
        }
    }
}

#[derive(Default)]
pub(super) struct Chrome {
    pub title: String,
    path: Option<PathBuf>,
    edited: bool,
    menus: Vec<Section>,
    keys: Vec<(Run, String)>,
    settings_key: Option<String>,
}

impl Chrome {
    pub fn new(cx: &App) -> Option<Self> {
        cx.has_global::<Installed>().then(Self::default)
    }
}

#[derive(PartialEq)]
struct Section {
    name: &'static str,
    rows: Vec<Row>,
}

#[derive(PartialEq)]
struct Row {
    action: Run,
    label: String,
    separator: bool,
    enabled: bool,
    checked: bool,
    submenu: Option<Section>,
}

impl Section {
    fn collect(
        category: Category,
        workspace: &Workspace,
        cx: &App,
        keys: &mut Vec<(Run, String)>,
    ) -> Self {
        let locale = settings::locale(cx);
        let mut rows = Vec::new();
        for item in category.items(workspace, cx) {
            // Application-wide commands live under Note in the system menu.
            if matches!(
                item.id.as_str(),
                "app_menu.quit" | "settings.title" | "app_menu.about" | "update.check"
            ) {
                continue;
            }
            let enabled = item.action.enabled(workspace, cx);
            let checked = matches!(&item.action, MenuAction::Run(c) if c.checked(workspace, cx));
            let submenu = item
                .action
                .submenu()
                .map(|child| Self::collect(child, workspace, cx, keys));
            let key = item.mac_key(cx);
            let action = Run::new(category, item.id);
            if let Some(key) = key {
                keys.push((action.clone(), key));
            }
            rows.push(Row {
                action,
                label: item.label.render(locale),
                separator: item.separator && !rows.is_empty(),
                enabled,
                checked,
                submenu,
            });
        }
        Self {
            name: locale.text(category.label()),
            rows,
        }
    }

    fn menu(&self) -> Menu {
        let mut items = Vec::new();
        for row in &self.rows {
            if row.separator {
                items.push(MenuItem::separator());
            }
            items.push(if let Some(submenu) = &row.submenu {
                MenuItem::submenu(submenu.menu()).disabled(!row.enabled)
            } else {
                // AppKit revalidates selectors against the focus chain. An
                // unhandled action stays disabled even if Run is available.
                MenuItem::Action {
                    name: row.label.clone().into(),
                    action: if row.enabled {
                        row.action.action()
                    } else {
                        Box::new(Unavailable)
                    },
                    os_action: None,
                    checked: row.checked,
                    disabled: !row.enabled,
                }
            });
        }
        Menu::new(self.name).items(items)
    }
}

fn application_menu() -> Menu {
    Menu::new(ui::APP_NAME).items([
        MenuItem::action(
            i18n::t!("app_menu.about_title", app = ui::APP_NAME),
            Run::new(Category::Help, "app_menu.about"),
        ),
        MenuItem::action(
            i18n::t!("update.check"),
            Run::new(Category::Help, "update.check"),
        ),
        MenuItem::separator(),
        MenuItem::action(
            format!("{}…", i18n::t!("settings.title")),
            settings_ui::OpenSettings,
        ),
        MenuItem::separator(),
        MenuItem::os_submenu(i18n::t!("app_menu.services"), SystemMenuType::Services),
        MenuItem::separator(),
        MenuItem::action(i18n::t!("app_menu.hide", app = ui::APP_NAME), Hide),
        MenuItem::action(i18n::t!("app_menu.hide_others"), HideOthers),
        MenuItem::action(i18n::t!("app_menu.show_all"), ShowAll),
        MenuItem::separator(),
        MenuItem::action(i18n::t!("app_menu.quit_app", app = ui::APP_NAME), Quit),
    ])
}

impl Workspace {
    pub(super) fn sync_macos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self
            .tabs
            .iter()
            .find(|t| t.id == self.active)
            .filter(|_| self.entry_page().is_none());
        let path = tab.and_then(|t| t.path(cx));
        let title = path
            .and_then(|p| p.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .or_else(|| tab.map(|t| t.editor.read(cx).display_name()))
            .or_else(|| {
                self.folders
                    .roots
                    .first()
                    .and_then(|p| p.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| ui::APP_NAME.to_owned());
        let edited = self.is_dirty(cx);
        let mac = self.macos.as_mut().unwrap();
        if mac.path.as_deref() != path {
            window.set_document_path(path);
            mac.path = path.map(PathBuf::from);
        }
        if mac.title != title {
            window.set_window_title(&title);
            mac.title = title;
        }
        if mac.edited != edited {
            window.set_window_edited(edited);
            mac.edited = edited;
        }

        let mut keys = Vec::new();
        let menus: Vec<_> = Category::TOP_LEVEL
            .into_iter()
            .map(|category| Section::collect(category, self, cx, &mut keys))
            .collect();
        let mac = self.macos.as_mut().unwrap();
        // Settings is in the application menu and uses its own GPUI action.
        let settings_key = shortcuts::primary("settings.title", cx).map(str::to_owned);
        if mac.menus == menus && mac.keys == keys && mac.settings_key == settings_key {
            return;
        }
        mac.settings_key = settings_key;
        if mac.keys != keys {
            // GPUI looks up native key equivalents by action. A menu-only
            // context leaves actual key handling to the focused editor/input.
            let bindings: Vec<_> = keys
                .iter()
                .map(|(action, key)| {
                    shortcuts::load_binding(key, action.action(), Some("MacMenuEquivalent"), cx)
                        .with_meta(MENU_KEY)
                })
                .collect();
            shortcuts::replace_bindings(
                cx,
                |b| b.meta() == Some(MENU_KEY),
                bindings,
                shortcuts::BindingPlacement::AfterExisting,
            );
            mac.keys = keys;
        }
        cx.set_menus(std::iter::once(application_menu()).chain(menus.iter().map(Section::menu)));
        mac.menus = menus;
    }

    pub(super) fn macos_edit(&mut self, edit: &Edit, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, category, id)) = EDIT_ACTIONS.iter().find(|(action, _, _)| action == edit) {
            self.macos_command(&Run::new(*category, *id), window, cx);
        }
    }

    pub(super) fn macos_window_command(
        &mut self,
        action: &WindowCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = match action {
            WindowCommand::Minimize => Command::Minimize,
            WindowCommand::Zoom => Command::Zoom,
            WindowCommand::Close if window.has_active_prompt() => return,
            WindowCommand::Close => Command::CloseWindow,
        };
        self.run_app_menu_command(command, window, cx);
    }

    pub(super) fn macos_command(
        &mut self,
        action: &Run,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.command_palette.is_some() || window.has_active_prompt() {
            return;
        }
        // Recheck context at selection time, including dynamic Recent entries.
        if let Some(item) = action
            .category
            .items(self, cx)
            .into_iter()
            .find(|i| i.id == action.id.as_ref())
            && let MenuAction::Run(command) = item.action
            && command.enabled(self, cx)
        {
            self.run_app_menu_command(command, window, cx);
        }
    }
}

const MENU_KEY: KeyBindingMetaIndex = KeyBindingMetaIndex(u32::MAX - 1);

#[cfg(test)]
mod tests {
    use super::{Category, Run, WindowCommand, Workspace, init_macos};
    use gpui::{App, OwnedMenuItem, TestAppContext, VisualTestContext, px, size};

    fn init(cx: &mut App) {
        theme::init(cx);
        crate::install_prompt_renderer(cx);
        init_macos(cx);
    }

    #[gpui::test]
    fn native_chrome_follows_tabs_fullscreen_and_dirty_exit(cx: &mut TestAppContext) {
        cx.update(init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("文档.md");
        std::fs::write(&path, "# test").unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![path.clone()], window, cx));
        visual.simulate_resize(size(px(680.), px(480.)));
        visual.run_until_parked();
        assert!(visual.debug_bounds("title-app-icon").is_none());
        assert_eq!(visual.window_title().as_deref(), Some("文档.md"));
        assert_eq!(visual.document_path(), Some(path.canonicalize().unwrap()));
        let title = "workspace-window-title";
        let normal = visual.debug_bounds(title).unwrap();
        assert!(normal.left() >= px(78.));
        assert_eq!(
            normal.center().x,
            visual.debug_bounds("title-bar").unwrap().center().x
        );
        let indicator = workspace.read_with(visual, |w, _| w.update_indicator());
        indicator.update(visual, |indicator, cx| {
            indicator.downloading("1.0".into(), "", cx)
        });
        visual.run_until_parked();
        let update = visual.debug_bounds("download-update").unwrap();
        let shrunk = visual.debug_bounds(title).unwrap();
        assert!(shrunk.left() >= px(78.) && shrunk.right() <= update.left());
        assert_eq!(normal.center().y, update.center().y);
        indicator.update(visual, |indicator, cx| indicator.end_download(cx));
        visual.dispatch_action(Run::new(Category::View, "app_menu.fullscreen"));
        visual.run_until_parked();
        assert!(visual.debug_bounds(title).unwrap().left() < normal.left());
        visual.simulate_input("changed");
        visual.dispatch_action(Run::new(Category::File, "welcome.new_file"));
        visual.run_until_parked();
        assert_eq!(visual.document_path(), None);
        assert_eq!(visual.window_title().as_deref(), Some("Untitled-1"));
        workspace.read_with(visual, |w, _| {
            assert_eq!(w.tabs.len(), 2);
            assert!(w.macos.as_ref().unwrap().edited);
        });
        visual.simulate_keystrokes("cmd-q");
        visual.run_until_parked();
        assert!(visual.debug_bounds("prompt-content").is_some());
        visual.simulate_keystrokes("escape");
        assert!(workspace.read_with(visual, |w, cx| w.is_dirty(cx)));
    }

    #[gpui::test]
    fn fullscreen_keeps_native_zoom_and_minimize_menu_actions(cx: &mut TestAppContext) {
        cx.update(init);
        let (_, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.dispatch_action(Run::new(Category::View, "app_menu.fullscreen"));
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert!(window.is_fullscreen());
            let menus = cx.get_menus().unwrap();
            let menu = menus
                .iter()
                .find(|m| m.name.as_ref() == i18n::t!("app_menu.window"))
                .unwrap();
            for (label, expected) in [
                (i18n::t!("app_menu.zoom_window"), WindowCommand::Zoom),
                (i18n::t!("app_menu.minimize"), WindowCommand::Minimize),
            ] {
                assert!(menu.items.iter().any(|item| matches!(
                    item,
                    OwnedMenuItem::Action { name, action, disabled: false, .. }
                        if name == label && action.as_any().downcast_ref::<WindowCommand>() == Some(&expected)
                )));
            }
        });
    }

    #[gpui::test]
    fn cmd_q_closes_a_clean_workspace(cx: &mut TestAppContext) {
        cx.update(init);
        let (_, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_keystrokes("cmd-q");
        visual.run_until_parked();
        assert!(cx.read(|cx| cx.windows().is_empty()));
    }

    #[gpui::test]
    fn native_edits_and_window_commands_follow_focus(cx: &mut TestAppContext) {
        use super::Edit;
        cx.update(init);
        let main = cx.add_window(Workspace::with_empty_document);
        let workspace = main.root(cx).unwrap();
        let visual = &mut VisualTestContext::from_window(main.into(), cx);
        visual.simulate_input("keep this");
        visual.dispatch_action(Run::new(Category::Edit, "app_menu.find"));
        visual.simulate_input("query");
        visual.dispatch_action(Edit::SelectAll);
        visual.dispatch_action(Edit::Cut);
        visual.run_until_parked();
        visual.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("query")
            );
            assert!(workspace.read(cx).is_dirty(cx));
        });
        visual.simulate_keystrokes("escape");
        visual.dispatch_action(settings_ui::OpenSettings);
        visual.run_until_parked();
        let settings = cx.read(|cx| {
            cx.windows()
                .into_iter()
                .find_map(|w| w.downcast::<settings_ui::SettingsWindow>())
                .unwrap()
        });
        let auxiliary = &mut VisualTestContext::from_window(settings.into(), cx);
        auxiliary.dispatch_action(WindowCommand::Close);
        auxiliary.run_until_parked();
        visual.update(|window, cx| {
            assert_eq!(cx.windows().len(), 1);
            assert!(!window.has_active_prompt());
            assert!(workspace.read(cx).is_dirty(cx));
        });
    }

    fn disabled(items: &[OwnedMenuItem], label: &str) -> Option<bool> {
        items.iter().find_map(|item| match item {
            OwnedMenuItem::Action { name, disabled, .. } if name == label => Some(*disabled),
            _ => None,
        })
    }

    #[gpui::test]
    fn native_menu_tracks_commands_locale_and_custom_keys(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| s.language = i18n::Language::English);
        });
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![], window, cx));
        visual.run_until_parked();
        let new_file = visual.update(|_, cx| {
            let menus = cx.get_menus().unwrap();
            assert_eq!(menus[0].name.as_ref(), ui::APP_NAME);
            assert_eq!(menus[1].name.as_ref(), "File");
            assert!(
                menus[0]
                    .items
                    .iter()
                    .any(|i| matches!(i, OwnedMenuItem::SystemMenu(_)))
            );
            let file = &menus[1].items;
            let recent = i18n::t!("app_menu.open_recent");
            assert!(file.iter().any(
                |i| matches!(i, OwnedMenuItem::Submenu(menu) if menu.name.as_ref() == recent)
            ));
            assert_eq!(disabled(file, i18n::t!("app_menu.save")), Some(true));
            assert_eq!(disabled(file, i18n::t!("app_menu.quit")), None);
            let OwnedMenuItem::Action { action, .. } = &file[0] else {
                panic!()
            };
            action.as_any().downcast_ref::<Run>().unwrap().clone()
        });
        visual.dispatch_action(new_file);
        visual.run_until_parked();
        visual.update(|_, cx| {
            let menus = cx.get_menus().unwrap();
            assert_eq!(
                disabled(&menus[1].items, i18n::t!("app_menu.save")),
                Some(false)
            );
            settings::update(cx, |s| {
                s.language = i18n::Language::SimplifiedChinese;
                s.key_bindings
                    .insert("editor.bold".into(), Some("cmd-shift-b".into()));
            });
        });
        visual.run_until_parked();
        workspace.read_with(visual, |w, cx| {
            assert_eq!(cx.get_menus().unwrap()[1].name.as_ref(), "文件");
            let bold = Run::new(Category::Format, "editor.bold");
            assert!(
                w.macos
                    .as_ref()
                    .unwrap()
                    .keys
                    .contains(&(bold.clone(), "cmd-shift-b".to_owned()))
            );
            assert_eq!(
                cx.key_bindings()
                    .borrow()
                    .bindings_for_action(&bold)
                    .count(),
                1
            );
        });
    }
}
