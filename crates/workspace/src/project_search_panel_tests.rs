use super::Workspace;
use gpui::{
    EntityInputHandler, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px, size,
};
use std::{fs, path::Path, sync::Arc, time::Duration};

fn click(visual: &mut VisualTestContext, id: &'static str) {
    let point = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} not visible"))
        .center();
    visual.simulate_click(point, Modifiers::default());
    visual.run_until_parked();
}

fn settle_search(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.executor().advance_clock(Duration::from_millis(160));
    visual.run_until_parked();
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

#[gpui::test]
fn status_button_opens_search_and_clicking_a_result_keeps_rendered_markdown(
    cx: &mut TestAppContext,
) {
    cx.update(theme::init);
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let note = root.join("a.md");
    let source = format!("# Title\r\n{}😀中文 **范围**\r\n", "intro\r\n".repeat(160));
    fs::write(&note, &source).unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![root], window, cx));
    visual.simulate_resize(size(px(900.), px(650.)));
    visual.run_until_parked();
    assert!(visual.debug_bounds("project-search-panel").is_none());
    click(visual, "toggle-project-search");
    assert!(visual.debug_bounds("project-panel").is_none());
    let panel = visual.debug_bounds("project-search-panel").unwrap();
    let document = visual.debug_bounds("document-group").unwrap();
    assert!(panel.right() < document.left());
    assert_eq!(panel.top(), document.top());
    assert_eq!(panel.bottom(), document.bottom());
    visual.simulate_input("not the query");
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("范围");
    settle_search(visual);
    assert!(visual.debug_bounds("project-search-file-0").is_some());
    assert!(visual.debug_bounds("project-search-file-1").is_none());
    click(visual, "project-search-file-0");
    assert!(visual.debug_bounds("project-search-hit-0-0").is_none());
    click(visual, "project-search-file-0");
    click(visual, "project-search-hit-0-0");
    let editor = workspace.read_with(visual, |workspace, cx| {
        let editor = workspace.tabs[0].editor.text().unwrap();
        let view = editor.read(cx);
        assert_eq!(view.path(), Some(note.as_path()));
        assert!(!view.is_source_mode());
        let byte = source.find("范围").unwrap();
        let anchor = source[..byte].chars().count();
        assert_eq!(view.recovery_view(), (anchor + 2, anchor, false));
        let row = source[..byte].bytes().filter(|byte| *byte == b'\n').count();
        assert!((row.saturating_sub(30)..=row).contains(&view.recovery_scroll().row));
        editor.clone()
    });

    // Reusing a tab honors a mode the user chose explicitly.
    editor.update(visual, |editor, cx| {
        editor.execute(editor::Command::Source, cx)
    });
    click(visual, "project-search-hit-0-0");
    editor.read_with(visual, |editor, _| assert!(editor.is_source_mode()));
    click(visual, "toggle-project-search");
    assert!(visual.debug_bounds("project-search-panel").is_none());
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn filters_and_replacement_toggle_independently_and_escape_leaves_the_panel_open(
    cx: &mut TestAppContext,
) {
    cx.update(theme::init);
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    fs::write(root.join("a.md"), "needle").unwrap();
    fs::write(root.join("b.txt"), "needle").unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![root], window, cx));
    visual.simulate_resize(size(px(900.), px(650.)));
    visual.run_until_parked();
    click(visual, "toggle-project-search");
    let count = |visual: &mut VisualTestContext| {
        workspace.read_with(visual, |workspace, _| {
            workspace.project_search.ready().unwrap().results.count
        })
    };
    for id in [
        "project-search-include",
        "project-search-exclude",
        "project-search-replacement",
        "project-search-close",
    ] {
        assert!(
            visual.debug_bounds(id).is_none(),
            "{id} must be hidden by default"
        );
    }
    visual.simulate_keystrokes("tab");
    visual.simulate_input("needle");
    settle_search(visual);
    assert_eq!(count(visual), 2);
    visual.simulate_keystrokes("escape");
    assert!(visual.debug_bounds("project-search-panel").is_some());
    assert_eq!(count(visual), 2);

    click(visual, "project-search-toggle-filter");
    assert!(visual.debug_bounds("project-search-replacement").is_none());
    visual.simulate_keystrokes("tab");
    visual.simulate_input("*.md");
    settle_search(visual);
    assert_eq!(count(visual), 1);
    click(visual, "project-search-toggle-filter");
    settle_search(visual);
    assert!(visual.debug_bounds("project-search-include").is_none());
    assert_eq!(count(visual), 2);
    click(visual, "project-search-toggle-filter");
    settle_search(visual);
    assert_eq!(count(visual), 1);

    click(visual, "project-search-toggle-replace");
    visual.simulate_input("updated");
    visual.simulate_keystrokes("escape");
    assert!(visual.debug_bounds("project-search-replacement").is_some());
    click(visual, "project-search-toggle-replace");
    assert!(visual.debug_bounds("project-search-replacement").is_none());
    assert!(visual.debug_bounds("project-search-include").is_some());
    assert_eq!(count(visual), 1);
    click(visual, "project-search-toggle-replace");
    workspace.read_with(visual, |workspace, cx| {
        assert_eq!(
            workspace
                .project_search
                .replacement
                .read(cx)
                .text
                .to_string(),
            "updated"
        );
    });

    visual.simulate_resize(size(px(480.), px(320.)));
    visual.run_until_parked();
    let panel = visual.debug_bounds("project-search-panel").unwrap();
    for id in [
        "project-search-query",
        "project-search-replacement",
        "project-search-include",
        "project-search-exclude",
        "project-search-toggle-filter",
        "project-search-toggle-replace",
        "project-search-case",
        "project-search-regex",
        "project-search-replace-all",
    ] {
        let bounds = visual.debug_bounds(id).unwrap();
        assert!(
            bounds.left() >= panel.left()
                && bounds.right() <= panel.right()
                && bounds.bottom() <= panel.bottom(),
            "{id}: {bounds:?} outside {panel:?}"
        );
    }
    let query = visual.debug_bounds("project-search-query").unwrap();
    for id in [
        "project-search-toggle-filter",
        "project-search-toggle-replace",
    ] {
        let toggle = visual.debug_bounds(id).unwrap();
        assert!(toggle.left() > query.right());
        assert_eq!(toggle.center().y, query.center().y);
    }
    let include = visual.debug_bounds("project-search-include").unwrap();
    let exclude = visual.debug_bounds("project-search-exclude").unwrap();
    assert!(include.bottom() < exclude.top());
    click(visual, "toggle-project-search");
    assert!(visual.debug_bounds("project-search-panel").is_none());
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn search_moves_and_resizes_like_the_file_and_outline_docks(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let config = folder.path().join("settings.json");
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(config.clone(), cx);
    });
    let note = folder.path().join("note.md");
    fs::write(&note, "# Found\n\nneedle").unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![note.clone()], window, cx));
    visual.simulate_resize(size(px(1200.), px(750.)));
    visual.run_until_parked();
    click(visual, "toggle-project-search");
    visual.simulate_input("needle");
    settle_search(visual);
    let results = workspace.read_with(visual, |workspace, _| {
        workspace.project_search.ready().unwrap().results.clone()
    });
    assert_eq!(results.count, 1);
    let move_search = |visual: &mut VisualTestContext, target| {
        let button = visual
            .debug_bounds("toggle-project-search")
            .unwrap()
            .center();
        visual.simulate_mouse_down(button, MouseButton::Right, Modifiers::default());
        visual.simulate_mouse_up(button, MouseButton::Right, Modifiers::default());
        visual.run_until_parked();
        click(visual, target);
    };
    move_search(visual, "move-panel-right");
    let panel = visual.debug_bounds("project-search-panel").unwrap();
    let document = visual.debug_bounds("document-group").unwrap();
    assert!(panel.left() > document.right());
    assert!(
        visual
            .debug_bounds("toggle-project-search")
            .unwrap()
            .center()
            .x
            > panel.left()
    );
    assert_eq!(panel.top(), document.top());
    assert!(visual.debug_bounds("project-search-hit-0-0").is_some());
    let saved: serde_json::Value = serde_json::from_str(&read(&config)).unwrap();
    assert_eq!(saved["search_panel"]["dock"], "right");
    workspace.read_with(visual, |workspace, _| {
        assert!(Arc::ptr_eq(
            &workspace.project_search.ready().unwrap().results,
            &results
        ));
    });

    click(visual, "toggle-project-panel");
    assert!(visual.debug_bounds("project-panel").is_some());
    click(visual, "toggle-outline-panel");
    assert!(visual.debug_bounds("project-panel").is_none());
    assert!(visual.debug_bounds("outline-card").is_some());
    let divider = visual
        .debug_bounds("project-search-divider")
        .unwrap()
        .center();
    let resized = divider - point(px(65.), px(0.));
    visual.simulate_mouse_down(divider, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(resized, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(resized, MouseButton::Left, Modifiers::default());
    visual.run_until_parked();
    assert_eq!(
        visual
            .debug_bounds("project-search-panel")
            .unwrap()
            .size
            .width,
        panel.size.width + px(65.)
    );

    move_search(visual, "move-panel-left");
    assert!(visual.debug_bounds("right-dock").is_none());
    assert!(visual.debug_bounds("outline-card").is_none());
    let panel = visual.debug_bounds("project-search-panel").unwrap();
    assert!(panel.right() < visual.debug_bounds("document-group").unwrap().left());
    workspace.read_with(visual, |workspace, _| {
        assert!(Arc::ptr_eq(
            &workspace.project_search.ready().unwrap().results,
            &results
        ));
    });
    click(visual, "project-search-query");
    click(visual, "toggle-project-panel");
    assert!(visual.debug_bounds("project-search-panel").is_none());
    visual.update(|window, cx| {
        let workspace = workspace.read(cx);
        let editor = workspace.tabs[0].editor.text().unwrap().read(cx);
        assert!(editor.focus_handle().is_focused(window));
    });
    click(visual, "toggle-project-search");
    settle_search(visual);
    workspace.read_with(visual, |workspace, _| {
        assert_eq!(workspace.project_search.ready().unwrap().results.count, 1);
    });
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(visual.debug_bounds("project-search-panel").is_some());
    click(visual, "toggle-project-search");
    assert!(visual.debug_bounds("project-search-panel").is_none());
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn opening_a_folder_from_search_keeps_the_search_dock_active(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("note.md"), "needle").unwrap();
    let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
    visual.simulate_resize(size(px(900.), px(600.)));
    visual.run_until_parked();
    click(visual, "toggle-project-search");
    visual.simulate_input("needle");
    click(visual, "project-search-no-scope");
    assert!(visual.did_prompt_for_paths());
    visual.simulate_path_prompt_response(|options| {
        assert!(options.directories);
        Some(vec![folder.path().to_owned()])
    });
    settle_search(visual);
    assert!(visual.debug_bounds("project-panel").is_none());
    assert!(visual.debug_bounds("project-search-hit-0-0").is_some());
    visual.update(|window, cx| {
        assert!(workspace.read(cx).project_search.has_focus(window, cx));
        window.remove_window();
    });
}

#[gpui::test]
fn search_scope_tracks_tabs_and_roots_without_restarting_on_redraw(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let parent = folder.path().canonicalize().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(parent.join("settings.json"), cx);
        settings::update(cx, |settings| {
            settings.project_panel.dock = settings::PanelPosition::Right
        });
    });
    let first = parent.join("one.txt");
    let second = parent.join("two.txt");
    let saved = parent.join("new.md");
    fs::write(&first, "needle").unwrap();
    fs::write(&second, "needle").unwrap();
    let root = parent.join("notes");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("three.md"), "needle needle needle").unwrap();

    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![first], window, cx));
    click(visual, "toggle-project-search");
    visual.simulate_input("needle");
    let results = |visual: &mut VisualTestContext| {
        settle_search(visual);
        workspace.read_with(visual, |workspace, _| {
            workspace.project_search.ready().unwrap().results.clone()
        })
    };
    let initial = results(visual);
    assert_eq!(initial.count, 1);
    visual.simulate_keystrokes("left");
    visual.simulate_resize(size(px(950.), px(660.)));
    assert!(Arc::ptr_eq(&initial, &results(visual)));

    workspace.update_in(visual, |workspace, window, cx| {
        workspace.open_path(second, window, cx);
    });
    assert_eq!(results(visual).count, 2);
    visual.simulate_keystrokes("ctrl-w");
    assert_eq!(results(visual).count, 1);

    visual.simulate_keystrokes("ctrl-n");
    visual.simulate_input("needle");
    visual.simulate_keystrokes("ctrl-s");
    visual.simulate_new_path_selection(|_| Some(saved.clone()));
    assert_eq!(results(visual).count, 2);
    assert_eq!(read(&saved), "needle");

    workspace.update(visual, |workspace, cx| {
        workspace.add_folder(root.clone(), cx)
    });
    assert_eq!(results(visual).count, 3);
    workspace.update_in(visual, |workspace, window, cx| {
        workspace.folders.select_one(Some(root));
        workspace.remove_folder(&crate::project_actions::RemoveFolder, window, cx);
    });
    assert_eq!(results(visual).count, 2);
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn replace_actions_refresh_clean_tabs_and_keep_dirty_or_externally_changed_files(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        theme::init(cx);
        crate::install_prompt_renderer(cx);
    });
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let clean = root.join("a.txt");
    let external = root.join("b.txt");
    let dirty = root.join("c.txt");
    fs::write(&clean, "old old").unwrap();
    fs::write(&external, "old").unwrap();
    fs::write(&dirty, "old").unwrap();
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::new(vec![root, clean.clone(), dirty.clone()], window, cx)
    });
    visual.simulate_resize(size(px(900.), px(650.)));
    visual.run_until_parked();
    visual.simulate_input("draft ");
    visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-f"
    } else {
        "ctrl-shift-f"
    });
    visual.simulate_input("old");
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    assert!(visual.debug_bounds("project-search-hit-0-1").is_some());
    click(visual, "project-search-toggle-replace");
    visual.simulate_input("new");
    // Both the visible button and Enter must refuse to replace without a selected hit.
    click(visual, "project-search-replace-one");
    click(visual, "project-search-replacement");
    visual.simulate_keystrokes("enter");
    assert_eq!(read(&clean), "old old");
    click(visual, "project-search-hit-0-1");
    click(visual, "project-search-replace-one");
    assert_eq!(read(&clean), "old new");
    assert_eq!(read(&external), "old");
    click(visual, "project-search-replace-one");
    assert_eq!(read(&clean), "old new"); // The refreshed results have no selection.

    click(visual, "project-search-replace-all");
    click(visual, "prompt-answer-0");
    assert_eq!(read(&clean), "old new");
    fs::write(&external, "old on disk").unwrap();
    click(visual, "project-search-replace-all");
    click(visual, "prompt-answer-1");
    assert_eq!(read(&clean), "new new");
    assert_eq!(read(&external), "old on disk");
    assert_eq!(read(&dirty), "old");

    visual.update(|window, cx| {
        let workspace = workspace.read(cx);
        let report = workspace
            .project_search
            .report
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap();
        assert_eq!(
            (report.matches, report.files, report.busy, report.changed),
            (1, 1, 1, 1)
        );
        assert_eq!(workspace.project_search.ready().unwrap().results.count, 2);
        let clean_editor = workspace.tabs[0].editor.text().unwrap().clone();
        let dirty_editor = workspace.tabs[1].editor.text().unwrap().clone();
        for (editor, text, dirty) in [
            (clean_editor, "new new", false),
            (dirty_editor, "draft old", true),
        ] {
            editor.update(cx, |editor, cx| {
                assert_eq!(editor.is_dirty(), dirty);
                assert_eq!(
                    editor.text_for_range(0..usize::MAX, &mut None, window, cx),
                    Some(text.into()),
                );
            });
        }
        window.remove_window();
    });
}

#[gpui::test]
fn truncated_results_cannot_be_replaced_in_bulk_by_mouse_or_keyboard(cx: &mut TestAppContext) {
    cx.update(|cx| {
        theme::init(cx);
        crate::install_prompt_renderer(cx);
    });
    let folder = tempfile::tempdir().unwrap();
    let note = folder.path().join("note.txt");
    let contents = "needle\n".repeat(2100);
    fs::write(&note, &contents).unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![note.clone()], window, cx));
    click(visual, "toggle-project-search");
    visual.simulate_input("needle");
    settle_search(visual);
    workspace.read_with(visual, |workspace, _| {
        assert!(workspace.project_search.ready().unwrap().results.truncated);
    });
    click(visual, "project-search-toggle-replace");
    visual.simulate_input("new");
    visual.simulate_keystrokes("ctrl-enter");
    assert!(visual.debug_bounds("prompt-content").is_none());
    click(visual, "project-search-replace-all");
    assert!(visual.debug_bounds("prompt-content").is_none());
    assert_eq!(read(&note), contents);
    visual.update(|window, _| window.remove_window());
}
