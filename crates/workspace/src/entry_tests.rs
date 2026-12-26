use super::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    visual.run_until_parked();
    let bounds = visual.debug_bounds(selector).unwrap();
    visual.simulate_click(bounds.center(), Default::default());
    visual.run_until_parked();
    if selector == "onboarding-finish" {
        assert!(visual.debug_bounds("onboarding-transition").is_some());
        assert!(visual.debug_bounds("title-app-icon").is_none());
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(450));
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-transition").is_none());
    }
}

fn assert_entry_chrome(visual: &mut VisualTestContext, page: &'static str) {
    visual.run_until_parked();
    assert!(visual.debug_bounds(page).is_some());
    assert!(visual.debug_bounds("title-bar").is_some());
    if page == "onboarding-page" {
        assert!(visual.debug_bounds("title-app-icon").is_none());
        assert!(visual.debug_bounds("workspace-window-title").is_none());
    }
    for selector in [
        "status-bar",
        "project-panel",
        "document-group",
        "outline-card",
        "file-tabs",
        "project-divider",
        "pane-divider",
    ] {
        assert!(visual.debug_bounds(selector).is_none(), "{selector}");
    }
}

#[test]
fn icon_pops_in_place_then_accelerates_to_the_title_bar() {
    use gpui::{Bounds, point};
    let source = Bounds::new(point(px(600.), px(250.)), size(px(44.), px(44.)));
    let target = Bounds::new(point(px(9.), px(9.)), size(px(16.), px(16.)));
    let at = |progress| super::onboarding_icon_bounds(source, target, progress);
    assert_eq!(at(0.), source);
    assert_eq!(at(0.27).center(), source.center());
    assert_eq!(at(0.27).size.width, px(88.));
    let halfway = at(0.27 * 0.5);
    assert_eq!(halfway.center(), source.center());
    assert!((f32::from(halfway.size.width) - (44. + 44. * 31. / 32.)).abs() < 0.001);
    let mut previous = source.size.width;
    for step in 0..=100 {
        let bounds = at(0.27 * step as f32 / 100.);
        assert!((f32::from(bounds.center().x - source.center().x)).abs() < 0.001);
        assert!((f32::from(bounds.center().y - source.center().y)).abs() < 0.001);
        assert!(bounds.size.width >= previous && bounds.size.width <= px(88.));
        previous = bounds.size.width;
    }
    assert_eq!(at(1.), target);
    let first = at(0.27).center().x - at(0.27 + 0.73 / 2.).center().x;
    let second = at(0.27 + 0.73 / 2.).center().x - at(1.).center().x;
    let total = source.center().x - target.center().x;
    assert!(
        (f32::from(first) / f32::from(total) - 1. / 32.).abs() < 0.0001,
        "easeInExpo should cover only 1/32 of the distance halfway through the flight"
    );
    assert!(
        second > first * 30.,
        "exponential flight should cover 31 times as much distance in its second half"
    );
}

fn close_session(workspace: Entity<Workspace>, visual: &mut VisualTestContext) {
    workspace.update_in(visual, |workspace, window, cx| {
        workspace.request_close(window, cx);
    });
    for _ in 0..3 {
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
    }
    drop(workspace);
    visual
        .executor()
        .advance_clock(std::time::Duration::from_secs(1));
    visual.run_until_parked();
}

#[gpui::test]
fn locked_session_notification_does_not_change_layout(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("session.sqlite");
    let _owner = crate::session::Store::open(database.clone()).unwrap();
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(Vec::new(), Ok(database), window, cx)
    });
    visual.simulate_resize(size(px(1100.), px(800.)));
    assert_entry_chrome(visual, "welcome-page");
    assert!(visual.debug_bounds("project-error-notification").is_some());
    workspace.read_with(visual, |workspace, _| {
        assert!(
            workspace
                .session_error
                .as_ref()
                .unwrap()
                .to_string()
                .contains(i18n::t!("session.locked"))
        );
        assert!(!workspace.session_enabled);
    });
    let page = visual.debug_bounds("welcome-page").unwrap();
    click(visual, "dismiss-project-error");
    assert!(visual.debug_bounds("project-error-notification").is_none());
    assert_eq!(visual.debug_bounds("welcome-page").unwrap(), page);

    // The same notification must leave the editor layout unchanged as well.
    workspace.update_in(visual, |workspace, window, cx| {
        workspace.add_tab(None, window, cx);
        workspace.session_error = Some("自动恢复备份失败".into());
        workspace.folders.error = Some("文件操作失败".into());
        cx.notify();
    });
    visual.run_until_parked();
    let document = visual.debug_bounds("document-group").unwrap();
    click(visual, "dismiss-project-error");
    workspace.read_with(visual, |workspace, _| {
        assert!(workspace.folders.error.is_none());
        assert!(workspace.session_error.is_some());
    });
    assert!(visual.debug_bounds("project-error-notification").is_some());
    click(visual, "dismiss-project-error");
    assert!(visual.debug_bounds("project-error-notification").is_none());
    assert_eq!(visual.debug_bounds("document-group").unwrap(), document);
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn setup_choices_and_both_pages_hide_workspace_chrome(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let settings_file = directory.path().join("settings.json");
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(settings_file.clone(), cx);
    });
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(
            Vec::new(),
            Ok(directory.path().join("session.sqlite")),
            window,
            cx,
        )
    });
    visual.simulate_resize(size(px(1100.), px(800.)));
    assert_entry_chrome(visual, "onboarding-page");
    for (selector, language, title) in [
        (
            "onboarding-language-zh",
            settings::Language::SimplifiedChinese,
            "欢迎使用 Note",
        ),
        (
            "onboarding-language-en",
            settings::Language::English,
            "Welcome to Note",
        ),
    ] {
        click(visual, selector);
        visual.update(|_, cx| {
            assert_eq!(settings::get(cx).language, language);
            assert_eq!(settings::locale(cx).text("onboarding.title"), title);
        });
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.tabs.is_empty());
            assert!(!workspace.onboarding_completed);
        });
        assert_entry_chrome(visual, "onboarding-page");
    }
    let page = visual.debug_bounds("onboarding-page").unwrap();
    let header = visual.debug_bounds("onboarding-header").unwrap();
    let last_row = visual
        .debug_bounds("onboarding-cursor-animation-row")
        .unwrap();
    let finish = visual.debug_bounds("onboarding-finish").unwrap();
    assert!(finish.top() > last_row.bottom());
    // GPUI measures text at fractional widths, then snaps edges to pixels.
    let heading = visual.debug_bounds("onboarding-heading").unwrap();
    for item in [finish, heading] {
        assert!((item.center().x - page.center().x).abs() <= px(0.5));
    }
    let content_center = (header.top() + finish.bottom()) / 2.;
    assert!((f32::from(content_center - page.center().y)).abs() < 1.);
    assert_eq!(
        visual
            .debug_bounds("onboarding-finish")
            .unwrap()
            .size
            .height,
        px(36.)
    );
    let light = visual.debug_bounds("onboarding-light").unwrap();
    let dark = visual.debug_bounds("onboarding-dark").unwrap();
    let system = visual.debug_bounds("onboarding-system").unwrap();
    assert_eq!(light.right(), dark.left());
    assert_eq!(dark.right(), system.left());
    assert_eq!(light.size.width, dark.size.width);
    assert_eq!(dark.size.width, system.size.width);
    let language_system = visual.debug_bounds("onboarding-language-system").unwrap();
    let chinese = visual.debug_bounds("onboarding-language-zh").unwrap();
    let english = visual.debug_bounds("onboarding-language-en").unwrap();
    assert_eq!(language_system.right(), chinese.left());
    assert_eq!(chinese.right(), english.left());
    for segment in [language_system, chinese, english] {
        assert_eq!(segment.size.height, light.size.height);
        assert_eq!(segment.top(), language_system.top());
        assert!(segment.size.width >= px(60.));
    }
    assert_eq!(
        visual
            .debug_bounds("onboarding-language-selector")
            .unwrap()
            .right(),
        visual
            .debug_bounds("onboarding-theme-selector")
            .unwrap()
            .right(),
    );
    click(visual, "onboarding-dark");
    assert_eq!(visual.debug_bounds("onboarding-dark"), Some(dark));
    click(visual, "onboarding-ayu");
    visual.update(|_, cx| {
        assert_eq!(settings::get(cx).theme, settings::Appearance::Dark);
        assert_eq!(theme::active_name(cx), "Ayu Dark");
        assert!(theme::theme(cx).is_dark);
        assert!(settings::error(cx).is_none());
    });
    assert!(
        std::fs::read_to_string(settings_file)
            .unwrap()
            .contains("\"dark\"")
    );
    click(visual, "onboarding-system");
    click(visual, "onboarding-gruvbox");
    visual.update(|_, cx| {
        assert_eq!(settings::get(cx).theme, settings::Appearance::System);
        assert_eq!(settings::get(cx).theme_family, "Gruvbox");
    });
    click(visual, "onboarding-finish");
    assert_entry_chrome(visual, "welcome-page");
    // Theme, scale and card layout never reintroduce workspace chrome.
    for cards in [false, true] {
        visual.update(|_, cx| {
            settings::update(cx, |settings| {
                settings.interface.card_layout = cards;
                settings.interface.ui_scale = 150;
            });
        });
        visual.simulate_resize(size(px(480.), px(320.)));
        assert_entry_chrome(visual, "welcome-page");
        let page = visual.debug_bounds("welcome-page").unwrap();
        for selector in [
            "welcome-open-folder",
            "welcome-open-file",
            "welcome-new-file",
        ] {
            let button = visual.debug_bounds(selector).unwrap();
            assert!(button.left() >= page.left());
            assert!(button.right() <= page.right());
        }
    }
    visual.simulate_resize(size(px(1100.), px(800.)));
    click(visual, "welcome-new-file");
    workspace.read_with(visual, |workspace, cx| {
        assert_eq!(workspace.tabs.len(), 1);
        assert_eq!(
            workspace.tabs[0].editor.read(cx).display_name(),
            "Untitled-1"
        );
        assert!(!workspace.tabs[0].editor.read(cx).is_dirty());
    });
    assert!(visual.debug_bounds("welcome-page").is_none());
    assert!(visual.debug_bounds("status-bar").is_some());
    assert!(visual.debug_bounds("document-group").is_some());
    visual.simulate_keystrokes("ctrl-w");
    assert_entry_chrome(visual, "welcome-page");
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn welcome_dialogs_cancel_open_and_return_from_folder_only_workspace(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("note.md");
    std::fs::write(&file, "contents").unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));
    click(visual, "welcome-open-file");
    assert!(visual.did_prompt_for_paths());
    visual.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories);
        None
    });
    assert_entry_chrome(visual, "welcome-page");
    click(visual, "welcome-open-folder");
    visual.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files);
        None
    });
    assert_entry_chrome(visual, "welcome-page");
    click(visual, "welcome-open-file");
    visual.simulate_path_prompt_response(|_| Some(vec![file.clone()]));
    visual.run_until_parked();
    workspace.read_with(visual, |workspace, _| {
        assert_eq!(workspace.tabs.len(), 1);
        assert_eq!(workspace.tabs[0].requested_path.as_ref(), Some(&file));
    });
    visual.simulate_keystrokes("ctrl-w");
    assert_entry_chrome(visual, "welcome-page");
    click(visual, "welcome-open-folder");
    visual.simulate_path_prompt_response(|_| Some(vec![directory.path().into()]));
    visual.run_until_parked();
    assert!(visual.debug_bounds("welcome-page").is_none());
    assert!(visual.debug_bounds("project-panel").is_some());
    assert!(visual.debug_bounds("status-bar").is_some());
    // Opening a folder must leave keyboard shortcuts usable without an editor.
    visual.simulate_keystrokes("ctrl-n");
    workspace.read_with(visual, |workspace, _| assert_eq!(workspace.tabs.len(), 1));
    visual.simulate_keystrokes("ctrl-w");
    assert!(visual.debug_bounds("welcome-page").is_none());
    workspace.update_in(visual, |workspace, window, cx| {
        workspace.folders.select_one(Some(directory.path().into()));
        workspace.remove_folder(&crate::project_actions::RemoveFolder, window, cx);
    });
    assert_entry_chrome(visual, "welcome-page");
    visual.simulate_keystrokes("ctrl-n");
    workspace.read_with(visual, |workspace, _| assert_eq!(workspace.tabs.len(), 1));
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn setup_completion_survives_restart_but_unfinished_setup_does_not_skip(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("session.sqlite");
    for completed in [false, true] {
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::with_session(Vec::new(), Ok(database.clone()), window, cx)
        });
        assert_entry_chrome(visual, "onboarding-page");
        if completed {
            click(visual, "onboarding-finish");
            assert_entry_chrome(visual, "welcome-page");
        }
        close_session(workspace, visual);
    }
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(Vec::new(), Ok(database), window, cx)
    });
    assert_entry_chrome(visual, "welcome-page");
    workspace.read_with(visual, |workspace, _| assert!(workspace.tabs.is_empty()));
    close_session(workspace, visual);
}

#[gpui::test]
fn setup_preserves_requested_files_and_returns_focus_to_the_editor(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("note.md");
    std::fs::write(&file, "contents").unwrap();
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(
            vec![file.clone()],
            Ok(directory.path().join("session.sqlite")),
            window,
            cx,
        )
    });
    assert_entry_chrome(visual, "onboarding-page");
    click(visual, "onboarding-finish");
    visual.update(|window, cx| {
        let workspace = workspace.read(cx);
        assert_eq!(workspace.tabs.len(), 1);
        let editor = workspace.tabs[0].editor.read(cx);
        assert_eq!(editor.path(), Some(file.as_path()));
        assert!(editor.focus_handle().is_focused(window));
    });
    assert!(visual.debug_bounds("document-group").is_some());
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn old_sessions_skip_setup_and_load_errors_do_not_claim_first_run(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("session.sqlite");
    {
        let store = crate::session::Store::open(database.clone()).unwrap();
        store
            .save(&crate::session::Snapshot {
                roots: Vec::new(),
                active: 0,
                documents: Vec::new(),
                auxiliary: Default::default(),
            })
            .unwrap();
    }
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(Vec::new(), Ok(database), window, cx)
    });
    assert_entry_chrome(visual, "welcome-page");
    close_session(workspace, visual);
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(Vec::new(), Err("unavailable".into()), window, cx)
    });
    assert_entry_chrome(visual, "welcome-page");
    workspace.read_with(visual, |workspace, _| {
        assert!(workspace.session_error.is_some())
    });
    visual.simulate_keystrokes("ctrl-n");
    workspace.read_with(visual, |workspace, _| assert_eq!(workspace.tabs.len(), 1));
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn entry_buttons_support_keyboard_navigation(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));
    visual.simulate_keystrokes("tab tab tab enter");
    workspace.read_with(visual, |workspace, _| assert_eq!(workspace.tabs.len(), 1));
    visual.simulate_keystrokes("ctrl-w");
    assert_entry_chrome(visual, "welcome-page");
    visual.simulate_keystrokes("ctrl-o");
    assert!(visual.did_prompt_for_paths());
    visual.simulate_path_prompt_response(|_| None);
    assert_entry_chrome(visual, "welcome-page");
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn onboarding_switches_save_independently_and_preserve_state_on_failure(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let settings_file = directory.path().join("settings.json");
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(settings_file.clone(), cx);
    });
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(
            Vec::new(),
            Ok(directory.path().join("session.sqlite")),
            window,
            cx,
        )
    });
    visual.simulate_resize(size(px(1000.), px(800.)));
    assert_entry_chrome(visual, "onboarding-page");
    assert!(visual.debug_bounds("onboarding-settings").is_none());
    for (selector, expected) in [
        ("onboarding-card-layout", (false, false, true)),
        ("onboarding-vim-mode", (false, true, true)),
        ("onboarding-cursor-animation", (false, true, false)),
    ] {
        click(visual, selector);
        visual.update(|_, cx| {
            let settings = settings::get(cx);
            assert_eq!(
                (
                    settings.interface.card_layout,
                    settings.vim_mode,
                    settings.cursor_animation
                ),
                expected,
            );
            assert!(settings::error(cx).is_none());
        });
        assert_entry_chrome(visual, "onboarding-page");
    }
    // Reload from disk instead of only checking the published in-memory values.
    visual.update(|_, cx| {
        settings::init_at(settings_file.clone(), cx);
        let settings = settings::get(cx);
        assert!(!settings.interface.card_layout);
        assert!(settings.vim_mode);
        assert!(!settings.cursor_animation);
    });
    // Three choices each for family, mode and language, then card layout.
    workspace.update_in(visual, |workspace, window, cx| {
        workspace.focus_workspace(window, cx)
    });
    visual.simulate_keystrokes("tab tab tab tab tab tab tab tab tab tab enter");
    visual.update(|_, cx| assert!(settings::get(cx).interface.card_layout));
    assert_entry_chrome(visual, "onboarding-page");

    // Failed writes must neither toggle the published value nor move its thumb.
    let thumb_offset = visual
        .debug_bounds("onboarding-vim-mode-thumb")
        .unwrap()
        .origin
        - visual.debug_bounds("onboarding-vim-mode").unwrap().origin;
    std::fs::write(&settings_file, "{ invalid").unwrap();
    click(visual, "onboarding-vim-mode");
    visual.update(|_, cx| {
        assert!(settings::get(cx).vim_mode);
        assert!(settings::error(cx).is_some());
    });
    assert_eq!(
        visual
            .debug_bounds("onboarding-vim-mode-thumb")
            .unwrap()
            .origin
            - visual.debug_bounds("onboarding-vim-mode").unwrap().origin,
        thumb_offset
    );
    assert!(visual.debug_bounds("onboarding-settings-error").is_some());
    assert_eq!(std::fs::read_to_string(settings_file).unwrap(), "{ invalid");
    visual.simulate_resize(size(px(480.), px(320.)));
    visual.run_until_parked();
    let page = visual.debug_bounds("onboarding-page").unwrap();
    assert!(visual.debug_bounds("onboarding-header").unwrap().top() >= page.top());
    for selector in [
        "onboarding-card-layout",
        "onboarding-vim-mode",
        "onboarding-cursor-animation",
    ] {
        let switch = visual.debug_bounds(selector).unwrap();
        assert!(switch.left() >= page.left() && switch.right() <= page.right());
    }
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn recent_folders_are_ordered_deduplicated_and_survive_restart(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("session.sqlite");
    let paths: Vec<_> = (0..7)
        .map(|index| directory.path().join(format!("folder-{index}")))
        .collect();
    for path in &paths {
        std::fs::create_dir(path).unwrap();
    }
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(Vec::new(), Ok(database.clone()), window, cx)
    });
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    visual
        .executor()
        .advance_clock(std::time::Duration::from_millis(450));
    visual.run_until_parked();
    workspace.update_in(visual, |workspace, window, cx| {
        for path in &paths {
            workspace.add_folder(path.clone(), cx);
            workspace.folders.select_one(Some(path.clone()));
            workspace.remove_folder(&crate::project_actions::RemoveFolder, window, cx);
        }
        assert_eq!(
            workspace.recent_folders,
            paths.iter().rev().cloned().collect::<Vec<_>>()
        );
    });
    assert_entry_chrome(visual, "welcome-page");
    assert!(visual.debug_bounds("welcome-recent-4").is_some());
    assert!(visual.debug_bounds("welcome-recent-5").is_none());
    let action = visual.debug_bounds("welcome-open-folder").unwrap();
    let recent = visual.debug_bounds("welcome-recent-0").unwrap();
    assert_eq!(action.size.height, px(28.));
    assert_eq!(action.size.width, recent.size.width);
    visual.simulate_keystrokes("ctrl-3");
    visual.run_until_parked();
    workspace.update_in(visual, |workspace, window, cx| {
        assert_eq!(workspace.folders.roots, vec![paths[4].clone()]);
        assert_eq!(workspace.recent_folders[0], paths[4]);
        assert_eq!(workspace.recent_folders.len(), paths.len());
        assert!(workspace.tabs.is_empty());
        workspace.folders.select_one(Some(paths[4].clone()));
        workspace.remove_folder(&crate::project_actions::RemoveFolder, window, cx);
    });
    let expected = workspace.read_with(visual, |workspace, _| workspace.recent_folders.clone());
    close_session(workspace, visual);
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(Vec::new(), Ok(database), window, cx)
    });
    assert_entry_chrome(visual, "welcome-page");
    workspace.read_with(visual, |workspace, _| {
        assert_eq!(workspace.recent_folders, expected)
    });
    click(visual, "welcome-recent-1");
    workspace.read_with(visual, |workspace, _| {
        assert_eq!(workspace.folders.roots, vec![paths[6].clone()]);
        assert_eq!(workspace.recent_folders[0], paths[6]);
    });
    close_session(workspace, visual);
}

#[gpui::test]
fn clearing_recent_history_survives_restore_of_open_files_and_roots(cx: &mut TestAppContext) {
    use crate::commands::Command;
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("session.sqlite");
    let file = dir.path().join("note.md");
    std::fs::write(&file, "note").unwrap();
    let paths = vec![file.clone(), dir.path().to_owned()];
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::with_session(paths, Ok(db.clone()), window, cx));
    visual.run_until_parked();
    close_session(workspace, visual);
    let (workspace, visual) = cx
        .add_window_view(|window, cx| Workspace::with_session(vec![], Ok(db.clone()), window, cx));
    workspace.update_in(visual, |w, window, cx| {
        assert_eq!(w.recent_files, [file.canonicalize().unwrap()]);
        assert_eq!(w.recent_folders, [dir.path().canonicalize().unwrap()]);
        w.run_app_menu_command(Command::ClearRecent, window, cx);
    });
    close_session(workspace, visual);
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::with_session(vec![], Ok(db), window, cx));
    workspace.read_with(visual, |w, _| {
        assert_eq!(w.tabs.len(), 1);
        assert_eq!(w.folders.roots.len(), 1);
        assert!(w.recent_files.is_empty() && w.recent_folders.is_empty());
    });
    close_session(workspace, visual);
}

#[gpui::test]
fn reopen_closed_retries_missing_and_unreadable_files_until_loaded(cx: &mut TestAppContext) {
    use crate::commands::Command;
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("offline.md");
    std::fs::write(&path, "original").unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![path.clone()], window, cx));
    visual.run_until_parked();
    workspace.update_in(visual, |w, window, cx| w.close_tab(w.active, window, cx));
    let reopen = |visual: &mut VisualTestContext| {
        workspace.update_in(visual, |w, window, cx| {
            w.run_app_menu_command(Command::ReopenClosed, window, cx)
        });
        visual.run_until_parked();
    };
    std::fs::remove_file(&path).unwrap();
    reopen(visual);
    workspace.read_with(visual, |w, _| {
        assert!(w.tabs.is_empty());
        assert_eq!(w.closed_files.len(), 1);
    });
    // Metadata now succeeds but the editor cannot decode the file.
    std::fs::write(&path, [0xff]).unwrap();
    reopen(visual);
    let id = workspace.read_with(visual, |w, _| {
        assert_eq!(w.closed_files.len(), 1);
        w.active
    });
    std::fs::write(&path, "online again").unwrap();
    reopen(visual);
    workspace.read_with(visual, |w, cx| {
        assert!(w.closed_files.is_empty());
        assert_eq!(w.tabs.len(), 1);
        assert_eq!(w.active, id);
        assert!(w.tabs[0].editor.read(cx).path().is_some());
    });
}

#[gpui::test]
fn unavailable_recent_folder_keeps_welcome_and_reports_the_error(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing");
    let file = directory.path().join("not-a-directory.md");
    std::fs::write(&file, "contents").unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));
    for path in [missing, file] {
        workspace.update(visual, |workspace, cx| {
            workspace.remember_folder(path.clone());
            cx.notify();
        });
        click(visual, "welcome-recent-0");
        assert_entry_chrome(visual, "welcome-page");
        assert!(visual.debug_bounds("project-error-notification").is_some());
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.folders.roots.is_empty());
            assert!(workspace.tabs.is_empty());
            assert_eq!(workspace.recent_folders[0], path);
            assert!(!workspace.recent_open_pending);
        });
        click(visual, "dismiss-project-error");
    }
    // The persisted history is bounded independently of the five visible rows.
    workspace.update(visual, |workspace, _| {
        for index in 0..30 {
            workspace.remember_folder(directory.path().join(format!("history-{index}")));
        }
        assert_eq!(workspace.recent_folders.len(), 20);
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn returning_to_onboarding_does_not_reset_completion_or_history(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("session.sqlite");
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(Vec::new(), Ok(database.clone()), window, cx)
    });
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    visual
        .executor()
        .advance_clock(std::time::Duration::from_millis(450));
    visual.run_until_parked();
    workspace.update(visual, |workspace, _| {
        workspace.remember_folder(directory.path().into())
    });
    click(visual, "welcome-onboarding");
    assert_entry_chrome(visual, "onboarding-page");
    visual.update(|window, cx| {
        let workspace = workspace.read(cx);
        assert_eq!(
            workspace
                .session_snapshot(window, cx)
                .unwrap()
                .auxiliary
                .onboarding_completed,
            Some(true)
        );
    });
    click(visual, "onboarding-finish");
    assert_entry_chrome(visual, "welcome-page");
    assert!(visual.debug_bounds("welcome-recent-0").is_some());
    let button = visual.debug_bounds("welcome-onboarding").unwrap();
    let label = visual.debug_bounds("welcome-onboarding-label").unwrap();
    let divider = visual.debug_bounds("welcome-onboarding-divider").unwrap();
    assert!((label.center().x - button.center().x).abs() <= px(0.5));
    assert_eq!(divider.size.width, button.size.width);
    assert!(divider.bottom() < button.top());
    click(visual, "welcome-onboarding");
    close_session(workspace, visual);
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(Vec::new(), Ok(database), window, cx)
    });
    assert_entry_chrome(visual, "welcome-page");
    assert!(visual.debug_bounds("welcome-recent-0").is_some());
    close_session(workspace, visual);
}
