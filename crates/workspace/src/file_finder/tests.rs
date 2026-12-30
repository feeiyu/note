use super::{List, Workspace};
use gpui::{Entity, ModifiersChangedEvent, TestAppContext, VisualTestContext};
use std::{
    fs,
    path::{Path, PathBuf},
};

const KEY: &str = if cfg!(target_os = "macos") {
    "cmd-p"
} else {
    "ctrl-p"
};

fn write(root: &Path, file: &str) -> PathBuf {
    let path = root.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "one\ntwo\nthree\n").unwrap();
    path
}

fn search(
    workspace: &Entity<Workspace>,
    visual: &mut VisualTestContext,
    query: &str,
) -> Vec<PathBuf> {
    visual.simulate_keystrokes(KEY);
    visual.run_until_parked();
    assert!(visual.debug_bounds("file-finder").is_some());
    if !query.is_empty() {
        visual.simulate_input(query);
        visual.run_until_parked();
    }
    workspace.read_with(visual, |w, _| {
        let palette = w.palette.as_ref().unwrap();
        let List::Files(files) = &palette.list else {
            panic!()
        };
        assert!(files.results.finished);
        assert_eq!(files.results.query, query);
        files
            .results
            .matches
            .iter()
            .map(|hit| hit.path.clone())
            .collect()
    })
}

#[gpui::test]
fn combines_workspace_and_loose_file_roots_only_while_open(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let project = base.join("project");
    let nested = project.join("nested");
    let deep = write(&project, "nested/deep/target.md");
    let sibling = write(&base, "external/target.txt");
    write(&base, "external/deep/target.excalidraw");
    let image = write(&base, "another/target.png");
    let first = write(&base, "external/first.md");
    let second = write(&base, "external/second.md");
    let other = write(&base, "another/open.md");
    write(&base, "unrelated/target.md");
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::new(
            vec![
                project.clone(),
                nested.clone(),
                first,
                second,
                other.clone(),
            ],
            window,
            cx,
        )
    });
    visual.run_until_parked();
    let mut paths = search(&workspace, visual, "target");
    paths.sort();
    assert_eq!(paths, [image, sibling, deep]);
    visual.simulate_keystrokes("escape");
    workspace.read_with(visual, |w, _| {
        assert_eq!(w.folders.roots, [project, nested]);
        assert_eq!(w.tabs.len(), 3);
        assert_eq!(w.tabs.last().unwrap().requested_path.as_ref(), Some(&other));
    });
    visual.simulate_keystrokes("ctrl-w");
    visual.run_until_parked();
    assert!(search(&workspace, visual, "another/target").is_empty());
    visual.simulate_keystrokes("escape");
    assert_eq!(search(&workspace, visual, "another/open"), [other]);
}

#[gpui::test]
fn loose_document_search_opens_at_line_and_reuses_dirty_tab(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let start = write(&base, "文档/open.md");
    let target = write(&base, "文档/设计方案.md");
    write(&base, "文档/子目录/设计方案.md");
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![start], window, cx));
    visual.run_until_parked();
    assert_eq!(
        search(&workspace, visual, "文档/设方:3"),
        std::slice::from_ref(&target)
    );
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    assert!(visual.debug_bounds("file-finder").is_none());
    workspace.read_with(visual, |w, cx| {
        assert!(w.folders.roots.is_empty());
        let editor = w.active_menu_document().unwrap().text().unwrap().read(cx);
        assert_eq!(editor.path(), Some(target.as_path()));
        assert_eq!(editor.recovery_view(), (8, 8, false));
    });
    visual.simulate_input("keep me");
    let focus = visual.update(|window, cx| window.focused(cx).unwrap());
    assert!(search(&workspace, visual, "nonexistent").is_empty());
    visual.simulate_keystrokes("ctrl-w tab enter");
    assert!(visual.debug_bounds("file-finder-empty").is_some());
    visual.simulate_keystrokes("escape");
    visual.update(|window, _| assert!(focus.is_focused(window)));
    fs::remove_file(&target).unwrap();
    assert_eq!(search(&workspace, visual, "设计方案.md"), [target]);
    let center = visual.debug_bounds("file-finder-row-0").unwrap().center();
    visual.simulate_click(center, Default::default());
    visual.run_until_parked();
    workspace.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 2);
        let editor = w.active_menu_document().unwrap().text().unwrap().read(cx);
        assert!(editor.is_dirty());
        assert!(
            editor
                .markdown_snapshot()
                .unwrap()
                .rope
                .to_string()
                .contains("keep me")
        );
    });
}

#[gpui::test]
fn keyboard_selection_and_dismissal_are_scoped_to_one_search(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let first = write(&root, "guide.md");
    let second = write(&root, "guide-notes.md");
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![root], window, cx));
    assert_eq!(search(&workspace, visual, "guide"), [first, second.clone()]);
    let requests = workspace.read_with(visual, |w, _| {
        let List::Files(files) = &w.palette.as_ref().unwrap().list else {
            panic!()
        };
        files.requests.clone()
    });
    visual.simulate_keystrokes("escape");
    assert!(requests.is_closed());
    visual.simulate_keystrokes(KEY);
    visual.simulate_input("guide");
    visual.run_until_parked();
    visual.simulate_keystrokes("up enter");
    visual.run_until_parked();
    workspace.read_with(visual, |w, cx| {
        assert_eq!(
            w.active_menu_document().unwrap().read(cx).path(),
            Some(second.as_path())
        );
    });
}

#[gpui::test]
fn filtered_files_use_menu_navigation_and_tab_completes_the_path(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for name in ["guide.md", "guide-a.md", "guide-b.md"] {
        write(&root, name);
    }
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![root], window, cx));
    let paths = search(&workspace, visual, "guide");
    assert_eq!(paths.len(), 3);
    for (key, expected) in [
        ("ctrl-p", 2),
        ("ctrl-n", 0),
        ("end", 2),
        ("shift-tab", 2),
        ("ctrl-c", 2),
        ("pageup", 0),
        ("ctrl-n", 1),
    ] {
        visual.simulate_keystrokes(key);
        workspace.read_with(visual, |w, _| {
            let palette = w.palette.as_ref().unwrap();
            assert_eq!(palette.selected, expected, "{key}");
            assert_eq!(palette.query, "guide");
            assert!(w.tabs.is_empty());
        });
    }
    visual.simulate_keystrokes("tab");
    workspace.read_with(visual, |w, _| {
        assert_eq!(
            w.palette.as_ref().unwrap().query,
            i18n::display_path(&paths[1])
        );
    });
    visual.simulate_keystrokes("escape");
    workspace.read_with(visual, |w, _| {
        assert!(w.palette.is_none() && w.tabs.is_empty())
    });
}

#[gpui::test]
fn directories_follow_file_names_and_show_absolute_paths_outside_project(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("project");
    let project = write(&root, "docs/guide.md");
    let external = write(&base, "other/文档/guide for users.md");
    let paired = write(&base, "other/文档/guide.md");
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![root, external.clone()], window, cx));
    let hits = search(&workspace, visual, "guide");
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0], external);
    workspace.read_with(visual, |w, _| {
        let List::Files(files) = &w.palette.as_ref().unwrap().list else {
            panic!()
        };
        for hit in &files.results.matches {
            if hit.path == project {
                assert_eq!(hit.label, "docs/guide.md");
            } else {
                assert_eq!(hit.label, i18n::display_path(&hit.path).replace('\\', "/"));
            }
        }
    });
    let directory = visual.debug_bounds("file-finder-directory-2").unwrap();
    let name = visual.debug_bounds("file-finder-name-2").unwrap();
    let long_name = visual.debug_bounds("file-finder-name-0").unwrap();
    let after_long_name = visual.debug_bounds("file-finder-directory-0").unwrap();
    assert!(name.right() < directory.left());
    assert!(after_long_name.left() > directory.left());
    assert_eq!(
        directory.left() - name.right(),
        after_long_name.left() - long_name.right()
    );

    visual.simulate_keystrokes("escape");
    assert_eq!(
        search(&workspace, visual, "文档/guide.md"),
        [paired.clone(), external]
    );
    visual.simulate_keystrokes("tab");
    workspace.read_with(visual, |w, _| {
        assert_eq!(
            w.palette.as_ref().unwrap().query,
            i18n::display_path(&paired)
        );
        assert_eq!(w.tabs.len(), 1);
    });
    visual.simulate_keystrokes("enter");
    workspace.read_with(visual, |w, cx| {
        assert_eq!(
            w.active_menu_document().unwrap().read(cx).path(),
            Some(paired.as_path())
        );
    });
}

#[gpui::test]
fn absolute_file_opens_outside_scope_without_adding_its_directory(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("project");
    fs::create_dir(&root).unwrap();
    let target = write(&base, "outside/设计 方案.md");
    let sibling = write(&base, "outside/sibling.txt");
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![root.clone()], window, cx));

    let full = i18n::display_path(&target);
    assert_eq!(
        search(&workspace, visual, &full),
        std::slice::from_ref(&target)
    );
    assert!(visual.debug_bounds("file-finder-history-0").is_none());
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("sibling");
    assert!(visual.debug_bounds("file-finder-empty").is_some());
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input(&format!("{full}:3"));
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    workspace.read_with(visual, |w, cx| {
        assert!(w.palette.is_none());
        assert_eq!(w.folders.roots, [root]);
        let editor = w.active_menu_document().unwrap().text().unwrap().read(cx);
        assert_eq!(editor.path(), Some(target.as_path()));
        assert_eq!(editor.recovery_view(), (8, 8, false));
    });
    // Only opening the file makes its siblings searchable in the next session.
    assert_eq!(search(&workspace, visual, "sibling"), [sibling]);
    visual.simulate_keystrokes("escape");
    assert_eq!(search(&workspace, visual, &full), [target]);
    assert!(visual.debug_bounds("file-finder-history-0").is_some());
    visual.simulate_keystrokes("enter");
    workspace.read_with(visual, |w, _| assert_eq!(w.tabs.len(), 1));
}

#[gpui::test]
fn absolute_lookup_needs_no_workspace_and_rejects_missing_files_and_directories(
    cx: &mut TestAppContext,
) {
    cx.update(theme::init);
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let file = write(&base, "first.txt");
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));
    for path in [&base, &base.join("not-found.md")] {
        assert!(search(&workspace, visual, &i18n::display_path(path)).is_empty());
        visual.simulate_keystrokes("enter");
        assert!(visual.debug_bounds("file-finder-empty").is_some());
        visual.simulate_keystrokes("escape");
    }
    assert_eq!(
        search(&workspace, visual, &i18n::display_path(&file)),
        std::slice::from_ref(&file)
    );
    let center = visual.debug_bounds("file-finder-row-0").unwrap().center();
    visual.simulate_click(center, Default::default());
    visual.run_until_parked();
    workspace.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 1);
        assert_eq!(w.tabs[0].path(cx), Some(file.as_path()));
        assert!(w.folders.roots.is_empty());
    });
}

#[gpui::test]
fn tab_completes_selected_workspace_file_and_keeps_caret_at_end(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    write(&root, "设计.md");
    let target = write(&root, "docs/设计 方案.md");
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![root], window, cx));
    assert_eq!(search(&workspace, visual, "设计").len(), 2);
    visual.simulate_keystrokes("down tab");
    let full = i18n::display_path(&target);
    workspace.read_with(visual, |w, _| {
        let palette = w.palette.as_ref().unwrap();
        assert_eq!(palette.query, full);
        assert!(w.tabs.is_empty());
        let List::Files(files) = &palette.list else {
            panic!()
        };
        assert_eq!(files.results.matches[palette.selected].path, target);
    });
    visual.simulate_input(":");
    assert!(visual.debug_bounds("file-finder-row-0").is_some());
    visual.simulate_input("2");
    assert_eq!(
        workspace.read_with(visual, |w, _| w.palette.as_ref().unwrap().query.clone()),
        format!("{full}:2")
    );
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    workspace.read_with(visual, |w, cx| {
        let editor = w.active_menu_document().unwrap().text().unwrap().read(cx);
        assert_eq!(editor.path(), Some(target.as_path()));
        assert_eq!(editor.recovery_view(), (4, 4, false));
    });
}

#[gpui::test]
fn pending_query_keeps_list_and_selection_but_never_opens_a_stale_row(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let target = write(&root, "guide.md");
    write(&root, "guide-notes.md");
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![root], window, cx));
    assert_eq!(search(&workspace, visual, "guide").len(), 2);
    visual.simulate_keystrokes("down");
    let bounds = visual.debug_bounds("file-finder").unwrap();
    // Pause delivery so the frame between typing and the response is observable.
    let (paused, queries) = async_channel::unbounded();
    let requests = workspace.update(visual, |w, _| {
        let List::Files(files) = &mut w.palette.as_mut().unwrap().list else {
            panic!()
        };
        std::mem::replace(&mut files.requests, paused)
    });
    visual.simulate_input(".md");
    visual.simulate_keystrokes("home");
    assert_eq!(visual.debug_bounds("file-finder"), Some(bounds));
    assert!(visual.debug_bounds("file-finder-row-1").is_some());
    assert!(visual.debug_bounds("file-finder-empty").is_none());
    workspace.read_with(visual, |w, _| {
        assert_eq!(w.palette.as_ref().unwrap().selected, 1)
    });
    visual.simulate_keystrokes("enter");
    workspace.read_with(visual, |w, _| {
        assert!(w.palette.is_some() && w.tabs.is_empty())
    });
    while let Ok(query) = queries.try_recv() {
        requests.try_send(query).unwrap();
    }
    visual.run_until_parked();
    workspace.read_with(visual, |w, cx| {
        assert_eq!(
            w.active_menu_document().unwrap().read(cx).path(),
            Some(target.as_path())
        );
    });
}

#[gpui::test]
fn history_marks_open_and_closed_files_and_promotes_only_name_matches(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let ordinary = write(&root, "memo.md");
    let closed = write(&root, "memo-archive.md");
    let open = write(&root, "memo/unrelated.md");
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::new(vec![root, open.clone(), closed.clone()], window, cx)
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("ctrl-w");
    assert_eq!(
        search(&workspace, visual, "memo"),
        [closed.clone(), ordinary.clone(), open]
    );
    let first = visual.debug_bounds("file-finder-history-0").unwrap();
    let last = visual.debug_bounds("file-finder-history-2").unwrap();
    assert!(visual.debug_bounds("file-finder-history-1").is_none());
    assert_eq!(first.right(), last.right());
    assert!(first.left() > visual.debug_bounds("file-finder-name-0").unwrap().left());
    visual.simulate_keystrokes("enter");
    workspace.read_with(visual, |w, cx| {
        assert_eq!(
            w.active_menu_document().unwrap().read(cx).path(),
            Some(closed.as_path())
        );
    });
    assert_eq!(
        search(&workspace, visual, &i18n::display_path(&ordinary)),
        [ordinary]
    );
    assert!(visual.debug_bounds("file-finder-history-0").is_none());
}

#[gpui::test]
fn ctrl_p_always_selects_previous_and_releasing_ctrl_never_opens_a_file(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let a = write(&base, "a.md");
    let b = write(&base, "b.md");
    let c = write(&base, "c.md");
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::new(vec![a.clone(), b.clone(), c.clone()], window, cx)
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("ctrl-tab");
    assert_eq!(search(&workspace, visual, ""), [c, b.clone(), a.clone()]);
    assert!(visual.debug_bounds("file-finder-history-0").is_some());
    for expected in [2, 1] {
        visual.simulate_keystrokes("ctrl-p");
        workspace.read_with(visual, |w, _| {
            assert_eq!(w.palette.as_ref().unwrap().selected, expected);
        });
    }
    visual.simulate_event(ModifiersChangedEvent::default());
    visual.run_until_parked();
    workspace.read_with(visual, |w, cx| {
        assert_eq!(w.palette.as_ref().unwrap().selected, 1);
        assert_eq!(
            w.active_menu_document().unwrap().read(cx).path(),
            Some(a.as_path())
        );
    });
    visual.simulate_keystrokes("enter");
    assert!(visual.debug_bounds("file-finder").is_none());
    workspace.read_with(visual, |w, cx| {
        assert_eq!(
            w.active_menu_document().unwrap().read(cx).path(),
            Some(b.as_path())
        );
    });
}

#[gpui::test]
fn search_respects_ignored_paths_and_only_refreshes_on_reopen(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::write(root.join(".gitignore"), "ignored/\n.env*\n").unwrap();
    write(&root, "ignored/target.md");
    write(&root, ".git/target.md");
    write(&root, "target.md.comments.json");
    let included = write(&root, ".env.target");
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("ignored"), root.join("linked")).unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![root.clone()], window, cx));
    visual.run_until_parked();
    assert_eq!(search(&workspace, visual, "target"), [included]);
    let new = write(&root, "target-new.md");
    visual.simulate_input("-new");
    visual.run_until_parked();
    assert!(visual.debug_bounds("file-finder-empty").is_some());
    visual.simulate_keystrokes("escape");
    assert_eq!(
        search(&workspace, visual, "target-new"),
        std::slice::from_ref(&new)
    );
    fs::remove_file(&new).unwrap();
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    workspace.read_with(visual, |w, _| {
        assert!(w.tabs.is_empty());
        assert!(w.folders.error.is_some());
    });
}

#[gpui::test]
fn command_palette_and_custom_shortcut_share_finder_and_restore_focus(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    fs::write(
        &settings,
        r#"{"key_bindings":{"workspace.file_finder":"ctrl-k p"}}"#,
    )
    .unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(settings, cx);
    });
    let (_, visual) = cx.add_window_view(Workspace::with_empty_document);
    let original = visual.update(|window, cx| window.focused(cx).unwrap());
    visual.simulate_keystrokes(KEY);
    assert!(visual.debug_bounds("file-finder").is_none());
    visual.simulate_keystrokes("ctrl-k p");
    assert!(visual.debug_bounds("file-finder").is_some());
    visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-p"
    } else {
        "ctrl-shift-p"
    });
    assert!(visual.debug_bounds("command-palette").is_some());
    assert!(visual.debug_bounds("file-finder").is_none());
    visual.simulate_input("File Finder");
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    assert!(visual.debug_bounds("command-palette").is_none());
    assert!(visual.debug_bounds("file-finder").is_some());
    visual.simulate_keystrokes("escape");
    visual.update(|window, _| assert!(original.is_focused(window)));
}
