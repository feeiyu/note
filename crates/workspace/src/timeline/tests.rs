use super::{Action, DocumentView, Source, Store, Timeline, Workspace, stamp, t};
use gpui::{Entity, EntityInputHandler, MouseButton, TestAppContext, VisualTestContext};
use std::fs;

fn markdown_owner(w: &Workspace, cx: &gpui::App) -> Entity<editor::Editor> {
    w.timeline_owner(cx).unwrap().2.text().unwrap().clone()
}

fn click(cx: &mut VisualTestContext, key: &'static str) {
    let pos = cx
        .debug_bounds(key)
        .unwrap_or_else(|| panic!("missing {key}"))
        .center();
    cx.simulate_click(pos, Default::default());
    cx.run_until_parked();
}

fn right_click(cx: &mut VisualTestContext, key: &'static str) {
    let pos = cx.debug_bounds(key).unwrap().center();
    cx.simulate_mouse_down(pos, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(pos, MouseButton::Right, Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("timeline-context-menu").is_some());
    assert!(
        cx.debug_bounds("timeline-compare-icons/compare_files.svg")
            .is_some()
    );
    assert!(cx.debug_bounds("project-context-menu").is_none());
}

fn setup<'a>(
    cx: &'a mut TestAppContext,
    root: &std::path::Path,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(root.join("settings.json"), cx);
    });
    let path = root.join("note.md");
    fs::write(&path, "original").unwrap();
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        let mut w = Workspace::new(vec![root.into(), path], window, cx);
        w.timeline = Timeline::start(Store::at(root.join("History")), cx);
        w
    });
    visual.run_until_parked();
    let files = visual.debug_bounds("directory-card").unwrap();
    assert!(visual.debug_bounds("timeline-card").is_none());
    click(visual, "toggle-timeline");
    assert!(visual.debug_bounds("directory-card").is_none());
    let timeline = visual.debug_bounds("timeline-card").unwrap();
    assert_eq!(files, timeline);
    assert!(timeline.right() < visual.debug_bounds("document-group").unwrap().left());
    (workspace, visual)
}

#[gpui::test]
fn timeline_moves_and_restores_independently_of_files(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let settings_path = root.path().join("settings.json");
    let (w, visual) = setup(cx, root.path());
    click(visual, "timeline-create");
    click(visual, "toggle-project-panel");
    assert!(visual.debug_bounds("directory-card").is_some());
    assert!(visual.debug_bounds("timeline-card").is_none());
    click(visual, "toggle-timeline");
    assert!(visual.debug_bounds("timeline-entry-0").is_some());

    let button = visual.debug_bounds("toggle-timeline").unwrap().center();
    visual.simulate_mouse_down(button, MouseButton::Right, Default::default());
    visual.simulate_mouse_up(button, MouseButton::Right, Default::default());
    click(visual, "move-panel-right");
    let saved: settings::Settings =
        serde_json::from_slice(&fs::read(settings_path).unwrap()).unwrap();
    assert_eq!(saved.timeline_panel.dock, settings::PanelPosition::Right);
    let timeline = visual.debug_bounds("timeline-card").unwrap();
    assert!(timeline.left() > visual.debug_bounds("document-group").unwrap().right());
    click(visual, "toggle-project-panel");
    assert!(visual.debug_bounds("directory-card").is_some());
    assert!(visual.debug_bounds("timeline-entry-0").is_some());
    let session = w.read_with(visual, |w, _| {
        serde_json::to_vec(&w.docks.snapshot()).unwrap()
    });
    click(visual, "toggle-timeline");
    assert!(visual.debug_bounds("timeline-card").is_none());
    w.update(visual, |w, cx| {
        w.docks.restore(serde_json::from_slice(&session).unwrap());
        cx.notify();
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("timeline-entry-0").is_some());
    assert!(visual.debug_bounds("directory-card").is_some());
}

#[gpui::test]
fn single_and_double_click_open_one_comparison_with_the_saved_file(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    click(visual, "timeline-create");
    click(visual, "timeline-create");
    click(visual, "timeline-entry-1");
    let time = w.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 2);
        assert!(matches!(
            w.active_menu_document(),
            Some(DocumentView::Compare(_))
        ));
        assert!(
            w.active_menu_document()
                .unwrap()
                .read(cx)
                .display_name()
                .ends_with(" ↔ note.md")
        );
        let entry = &w.timeline.entries[1];
        assert_eq!(w.timeline.selected, Some(entry.id));
        assert!(w.timeline.base.is_none());
        stamp(entry.timestamp_ms)
    });
    let position = visual.debug_bounds("timeline-entry-1").unwrap().center();
    visual.simulate_event(gpui::MouseDownEvent {
        button: MouseButton::Left,
        position,
        click_count: 2,
        ..Default::default()
    });
    visual.simulate_event(gpui::MouseUpEvent {
        button: MouseButton::Left,
        position,
        click_count: 2,
        ..Default::default()
    });
    visual.run_until_parked();
    w.update_in(visual, |w, window, cx| {
        assert!(
            w.active_menu_document()
                .unwrap()
                .read(cx)
                .focus_handle()
                .is_focused(window)
        );
    });
    let title = |visual: &mut VisualTestContext| {
        w.read_with(visual, |w, cx| {
            assert_eq!(w.tabs.len(), 2);
            w.active_menu_document().unwrap().read(cx).display_name()
        })
    };
    assert_eq!(title(visual), format!("note.md({time}) ↔ note.md"));
    let source = visual.debug_bounds("compare.source").unwrap();
    let swap = visual.debug_bounds("compare-swap").unwrap();
    assert!(swap.left() - source.right() < gpui::px(30.));
    click(visual, "compare-swap");
    assert_eq!(title(visual), format!("note.md ↔ note.md({time})"));
}

#[gpui::test]
fn actual_save_snapshot_then_manual_compare_restore_and_undo(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    let editor = w.read_with(visual, markdown_owner);
    click(visual, "toggle-timeline");
    editor.update_in(visual, |e, window, cx| {
        e.save(cx);
        e.replace_text_in_range(None, "draft ", window, cx);
    });
    visual.run_until_parked();
    let store = Store::at(root.path().join("History"));
    let path = root.path().join("note.md").canonicalize().unwrap();
    let saved = store.list(&path).unwrap()[0].id;
    assert_eq!(store.read(saved).unwrap(), "original");
    w.read_with(visual, |w, _| assert!(w.timeline.entries.is_empty()));
    click(visual, "toggle-timeline");
    assert!(visual.debug_bounds("timeline-entry-0").is_some());
    click(visual, "timeline-create");
    let manual = store.list(&path).unwrap()[0].id;
    assert_eq!(store.read(manual).unwrap(), "draft original");
    right_click(visual, "timeline-entry-1");
    click(visual, "timeline-compare");
    w.read_with(visual, |w, cx| {
        let DocumentView::Compare(view) = w.active_menu_document().unwrap() else {
            panic!()
        };
        let draft = t!("compare.unsaved");
        let time = stamp(w.timeline.entries[1].timestamp_ms);
        assert_eq!(
            view.read(cx).display_name(),
            format!("note.md({time}) ↔ note.md({draft})")
        );
        assert!(view.read(cx).tab_tooltip().contains(draft));
    });
    click(visual, "compare.source");
    click(visual, "compare.unified");
    right_click(visual, "timeline-entry-1");
    click(visual, "timeline-restore");
    let text = |v: &mut VisualTestContext| {
        editor.read_with(v, |e, _| e.markdown_snapshot().unwrap().rope.to_string())
    };
    assert_eq!(text(visual), "original");
    let backup = store.list(&path).unwrap()[0].clone();
    assert_eq!(backup.source, Source::BeforeRestore);
    assert_eq!(store.read(backup.id).unwrap(), "draft original");
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(text(visual), "draft original");
    assert_eq!(fs::read_to_string(path).unwrap(), "original");
}

#[gpui::test]
fn two_history_versions_view_delete_and_save_as(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    click(visual, "timeline-create");
    let editor = w.read_with(visual, markdown_owner);
    editor.update_in(visual, |e, window, cx| {
        e.replace_text_in_range(None, "new ", window, cx)
    });
    click(visual, "timeline-create");
    right_click(visual, "timeline-entry-1");
    click(visual, "timeline-base");
    // A left click ignores the chosen base but keeps it for the menu.
    click(visual, "timeline-entry-0");
    w.read_with(visual, |w, cx| {
        assert_eq!(w.timeline.base, Some(w.timeline.entries[1].id));
        let time = stamp(w.timeline.entries[0].timestamp_ms);
        assert_eq!(
            w.active_menu_document().unwrap().read(cx).display_name(),
            format!("note.md({time}) ↔ note.md({})", t!("compare.unsaved"))
        );
    });
    right_click(visual, "timeline-entry-0");
    click(visual, "timeline-compare");
    w.read_with(visual, |w, cx| {
        let DocumentView::Compare(view) = w.active_menu_document().unwrap() else {
            panic!()
        };
        let old = stamp(w.timeline.entries[1].timestamp_ms);
        let new = stamp(w.timeline.entries[0].timestamp_ms);
        assert_eq!(
            view.read(cx).display_name(),
            format!("note.md({old}) ↔ note.md({new})")
        );
        assert!(!view.read(cx).tab_tooltip().contains(t!("compare.unsaved")));
        assert!(w.timeline.base.is_none());
    });
    right_click(visual, "timeline-entry-0");
    click(visual, "timeline-view");
    assert!(visual.debug_bounds("compare.split").is_none());
    w.read_with(visual, |w, cx| {
        let DocumentView::Snapshot(view) = w.active_menu_document().unwrap() else {
            panic!()
        };
        let view = view.read(cx);
        assert!(view.title.starts_with("note.md · "));
        assert!(!view.title.contains("↔"));
        assert!(view.has_outline());
    });
    assert!(visual.debug_bounds("compare.source").is_none());
    assert!(visual.debug_bounds("compare-gutter-1-0").is_none());
    visual.simulate_keystrokes("ctrl-/");
    visual.run_until_parked();
    assert!(visual.debug_bounds("compare.source").is_none());
    assert!(visual.debug_bounds("compare-gutter-1-0").is_some());
    visual.simulate_keystrokes("ctrl-/");
    visual.run_until_parked();
    assert!(visual.debug_bounds("compare-gutter-1-0").is_none());
    right_click(visual, "timeline-entry-0");
    click(visual, "timeline-delete");
    visual.simulate_prompt_answer(t!("files.delete"));
    visual.run_until_parked();
    w.update_in(visual, |w, window, cx| {
        assert_eq!(w.timeline.entries.len(), 1);
        w.activate(w.tabs[0].id, window, cx);
        editor.update(cx, |e, cx| e.save_document(true, cx));
    });
    let copy = root.path().join("copy.md");
    visual.simulate_new_path_selection(|_| Some(copy.clone()));
    visual.run_until_parked();
    let store = Store::at(root.path().join("History"));
    assert_eq!(
        store
            .list(&root.path().join("note.md").canonicalize().unwrap())
            .unwrap()
            .len(),
        1
    );
    w.read_with(visual, |w, _| {
        assert_eq!(
            w.timeline.path.as_ref(),
            Some(&copy.canonicalize().unwrap())
        );
        assert_eq!(w.timeline.entries[0].source, Source::Save);
    });
    w.update_in(visual, |w, window, cx| w.activate(w.tabs[1].id, window, cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("timeline-create").is_none());
}

#[gpui::test]
fn racing_edit_or_failed_backup_aborts_restore(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    click(visual, "timeline-create");
    w.update_in(visual, |w, window, cx| {
        w.timeline_action(Action::Restore, window, cx);
        markdown_owner(w, cx).update(cx, |e, cx| {
            e.replace_text_in_range(None, "new ", window, cx)
        });
    });
    visual.run_until_parked();
    fs::rename(root.path().join("History"), root.path().join("offline")).unwrap();
    fs::write(root.path().join("History"), "blocked").unwrap();
    right_click(visual, "timeline-entry-1");
    click(visual, "timeline-restore");
    w.read_with(visual, |w, cx| {
        assert_eq!(
            markdown_owner(w, cx)
                .read(cx)
                .markdown_snapshot()
                .unwrap()
                .rope
                .to_string(),
            "new original"
        );
    });
}

#[gpui::test]
fn failed_document_save_records_nothing_and_history_failure_cannot_block_saving(
    cx: &mut TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    let editor = w.read_with(visual, markdown_owner);
    let path = root.path().join("note.md");
    let history = root.path().join("History");
    editor.update_in(visual, |e, window, cx| {
        e.replace_text_in_range(None, "mine ", window, cx);
        fs::write(&path, "external").unwrap();
        e.save(cx);
    });
    visual.run_until_parked();
    assert!(
        Store::at(history.clone())
            .list(&path.canonicalize().unwrap())
            .unwrap()
            .is_empty()
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "external");
    visual.simulate_prompt_answer(t!("files.keep_local"));
    visual.run_until_parked();
    fs::rename(&history, root.path().join("disabled")).unwrap();
    fs::write(&history, "blocked").unwrap();
    editor.update(visual, |e, cx| e.save(cx));
    visual.run_until_parked();
    assert_eq!(fs::read_to_string(path).unwrap(), "mine original");
    assert_eq!(fs::read_to_string(history).unwrap(), "blocked");
    assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
}

#[gpui::test]
fn project_rename_and_switching_tabs_keep_versions_with_their_document(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    click(visual, "timeline-create");
    let version = w.read_with(visual, |w, _| w.timeline.entries[0].id);
    click(visual, "toggle-project-panel");
    // History itself lives under this test project, so find the file by
    // selection instead of relying on directory enumeration order.
    w.update_in(visual, |w, window, cx| {
        window.focus(w.folders.focus.as_ref().unwrap(), cx);
    });
    visual.simulate_keystrokes("f2");
    visual.simulate_input("renamed");
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    click(visual, "toggle-timeline");
    let renamed = root.path().join("renamed.md").canonicalize().unwrap();
    let other = root.path().join("other.md");
    fs::write(&other, "other").unwrap();
    w.update_in(visual, |w, window, cx| {
        assert_eq!(w.timeline.path.as_ref(), Some(&renamed));
        assert_eq!(w.timeline.entries[0].id, version);
        w.open_path(other, window, cx);
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("timeline-entry-0").is_none());
    visual.simulate_keystrokes("ctrl-w");
    visual.run_until_parked();
    w.read_with(visual, |w, _| assert_eq!(w.timeline.entries[0].id, version));
}

#[gpui::test]
fn menu_follows_right_clicked_id_and_skips_protected_delete(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    click(visual, "timeline-create");
    let store = Store::at(root.path().join("History"));
    let path = root.path().join("note.md").canonicalize().unwrap();
    let id = store.list(&path).unwrap()[0].id;
    store.set_reference(id, "pinned".into(), true).unwrap();
    click(visual, "timeline-create");
    assert!(visual.debug_bounds("timeline-delete").is_none());
    right_click(visual, "timeline-entry-1");
    w.read_with(visual, |w, _| assert_eq!(w.timeline.selected, Some(id)));
    click(visual, "timeline-delete");
    assert!(visual.debug_bounds("timeline-context-menu").is_some());
    visual.simulate_keystrokes("end");
    w.read_with(visual, |w, _| {
        assert_eq!(w.timeline.menu.as_ref().unwrap().highlighted, Some(3))
    });
    visual.simulate_keystrokes("escape");
    assert!(visual.debug_bounds("timeline-context-menu").is_none());
    right_click(visual, "timeline-entry-0");
    click(visual, "timeline-header");
    assert!(visual.debug_bounds("timeline-context-menu").is_none());
    right_click(visual, "timeline-entry-1");
    visual.simulate_keystrokes("down down enter");
    w.read_with(visual, |w, _| assert_eq!(w.timeline.base, Some(id)));
    assert_eq!(store.list(&path).unwrap().len(), 2);
}

#[gpui::test]
fn menu_closes_if_target_disappears_during_refresh(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    click(visual, "timeline-create");
    click(visual, "timeline-create");
    right_click(visual, "timeline-entry-1");
    let target = w.read_with(visual, |w, _| w.timeline.menu.as_ref().unwrap().target);
    Store::at(root.path().join("History"))
        .delete(target)
        .unwrap();
    w.update(visual, |w, cx| w.load_timeline(cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("timeline-context-menu").is_none());
    assert!(visual.debug_bounds("timeline-entry-0").is_some());
}

#[gpui::test]
fn revisiting_a_version_reuses_the_tab_and_refreshes_current_edits(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    click(visual, "timeline-create");
    click(visual, "timeline-entry-0");
    let compare = w.read_with(visual, |w, _| w.active);
    click(visual, "compare.source");
    click(visual, "compare.split");
    click(visual, "timeline-entry-0");
    w.update_in(visual, |w, window, cx| {
        assert_eq!(w.tabs.len(), 2);
        assert_eq!(w.active, compare);
        w.activate(w.tabs[0].id, window, cx);
        markdown_owner(w, cx).update(cx, |e, cx| {
            e.replace_text_in_range(None, "draft ", window, cx)
        });
    });
    right_click(visual, "timeline-entry-0");
    click(visual, "timeline-compare");
    w.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 2);
        assert_eq!(w.active, compare);
        assert!(
            w.active_menu_document()
                .unwrap()
                .read(cx)
                .display_name()
                .ends_with(&format!("note.md({})", t!("compare.unsaved")))
        );
    });
    visual.simulate_keystrokes("ctrl-a ctrl-c");
    visual.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "draft original"
        );
    });
    click(visual, "compare-swap");
    click(visual, "timeline-entry-0");
    w.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 2);
        assert_eq!(w.active, compare);
        assert!(
            w.active_menu_document()
                .unwrap()
                .read(cx)
                .display_name()
                .starts_with(&format!("note.md({}) ↔ ", t!("compare.unsaved")))
        );
    });
}

#[gpui::test]
fn identical_looking_versions_pairs_and_views_have_distinct_reusable_tabs(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    click(visual, "timeline-create");
    click(visual, "timeline-create");
    // Deliberately make both identical snapshots show the same timestamp.
    w.update(visual, |w, _| {
        w.timeline.entries[0].timestamp_ms = w.timeline.entries[1].timestamp_ms;
    });
    click(visual, "timeline-entry-0");
    let first = w.read_with(visual, |w, _| w.active);
    click(visual, "timeline-entry-1");
    let second = w.read_with(visual, |w, _| w.active);
    assert_ne!(first, second);
    click(visual, "timeline-entry-0");
    w.read_with(visual, |w, _| assert_eq!(w.active, first));

    let pair = |v: &mut VisualTestContext, left, right| {
        right_click(v, left);
        click(v, "timeline-base");
        right_click(v, right);
        click(v, "timeline-compare");
    };
    pair(visual, "timeline-entry-0", "timeline-entry-1");
    let pair_id = w.read_with(visual, |w, _| w.active);
    right_click(visual, "timeline-entry-0");
    click(visual, "timeline-view");
    let single = w.read_with(visual, |w, _| w.active);
    pair(visual, "timeline-entry-1", "timeline-entry-0");
    w.read_with(visual, |w, _| {
        assert_eq!(w.active, pair_id);
        assert!(w.timeline.base.is_none());
    });
    right_click(visual, "timeline-entry-0");
    click(visual, "timeline-view");
    w.read_with(visual, |w, _| {
        assert_eq!(w.active, single);
        assert_eq!(w.tabs.len(), 5);
    });
}

#[gpui::test]
fn reusing_history_after_reopening_the_document_targets_the_new_editor(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    click(visual, "timeline-create");
    click(visual, "timeline-entry-0");
    let compare = w.read_with(visual, |w, _| w.active);
    w.update_in(visual, |w, window, cx| {
        w.close_tab(w.tabs[0].id, window, cx);
        w.open_path(root.path().join("note.md"), window, cx);
    });
    visual.run_until_parked();
    let owner = w.read_with(visual, |w, _| w.active);
    click(visual, "timeline-entry-0");
    w.read_with(visual, |w, cx| {
        assert_eq!(w.active, compare);
        assert_eq!(w.tabs.len(), 2);
        assert_eq!(w.timeline_owner(cx).unwrap().0, owner);
    });
}

fn snapshot_menu(visual: &mut VisualTestContext, row: &'static str) {
    let pos = visual.debug_bounds(row).unwrap().center();
    visual.simulate_mouse_down(pos, MouseButton::Right, Default::default());
    visual.simulate_mouse_up(pos, MouseButton::Right, Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("timeline-view").is_some());
    assert!(visual.debug_bounds("timeline-compare").is_none());
    assert!(visual.debug_bounds("timeline-base").is_none());
}

#[gpui::test]
fn drawing_save_manual_preview_restore_undo_and_delete(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    let store = Store::at(root.path().join("History"));
    let path = root.path().join("board.excalidraw");
    click(visual, "toggle-timeline");
    w.update_in(visual, |w, window, cx| w.add_drawing(None, window, cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("timeline-create").is_none());
    visual.simulate_keystrokes("ctrl-s");
    visual.simulate_new_path_selection(|_| Some(path.clone()));
    visual.run_until_parked();
    let path = path.canonicalize().unwrap();
    let saved = store.list(&path).unwrap()[0].clone();
    assert_eq!(saved.source, Source::Save);
    let disk = fs::read_to_string(&path).unwrap();
    assert_eq!(store.read(saved.id).unwrap(), disk);
    let editor = w.read_with(visual, |w, _| w.active_drawing().unwrap().clone());
    visual.simulate_keystrokes("ctrl-shift-t");
    visual.run_until_parked();
    assert!(visual.debug_bounds("timeline-entry-0").is_some());
    visual.simulate_keystrokes("t");
    let pos = visual.debug_bounds("drawing-surface").unwrap().center();
    visual.simulate_click(pos, Default::default());
    visual.simulate_input("draft");
    click(visual, "timeline-create");
    let manual = store.list(&path).unwrap()[0].clone();
    assert_eq!(manual.source, Source::Manual);
    let draft = store.read(manual.id).unwrap();
    assert!(draft.contains("draft"));
    assert_eq!(fs::read_to_string(&path).unwrap(), disk);

    click(visual, "timeline-entry-0");
    assert!(visual.debug_bounds("drawing-snapshot").is_some());
    assert!(visual.debug_bounds("drawing-surface").is_none());
    visual.simulate_keystrokes("ctrl-s ctrl-z ctrl-+");
    visual.simulate_keystrokes("ctrl-shift-t");
    visual.run_until_parked();
    assert!(visual.debug_bounds("timeline-card").is_some());
    assert!(visual.debug_bounds("timeline-create").is_some());
    snapshot_menu(visual, "timeline-entry-0");
    click(visual, "timeline-view");
    w.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 3);
        let view = w.active_menu_document().unwrap();
        assert!(matches!(view, DocumentView::Snapshot(_)));
        assert!(view.read(cx).path().is_none());
        assert!(!view.read(cx).is_dirty());
        assert_eq!(w.timeline.path.as_ref(), Some(&path));
    });
    assert_eq!(store.list(&path).unwrap().len(), 2);
    snapshot_menu(visual, "timeline-entry-1");
    click(visual, "timeline-restore");
    assert!(visual.debug_bounds("drawing-surface").is_some());
    let count = |v: &mut VisualTestContext| {
        editor.read_with(v, |e, _| e.draft_for_embed(&path).unwrap().elements.len())
    };
    assert_eq!(count(visual), 0);
    assert_eq!(fs::read_to_string(&path).unwrap(), disk);
    let backup = store.list(&path).unwrap()[0].clone();
    assert_eq!(backup.source, Source::BeforeRestore);
    assert!(store.read(backup.id).unwrap().contains("draft"));
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(count(visual), 1);
    visual.simulate_keystrokes("ctrl-shift-z");
    assert_eq!(count(visual), 0);
    snapshot_menu(visual, "timeline-entry-1");
    click(visual, "timeline-delete");
    visual.simulate_prompt_answer(t!("files.delete"));
    visual.run_until_parked();
    assert!(store.read(manual.id).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), disk);
}

#[gpui::test]
fn obsidian_history_restores_only_canvas_and_save_as_is_independent(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    let path = root
        .path()
        .canonicalize()
        .unwrap()
        .join("board.excalidraw.md");
    let store = Store::at(root.path().join("History"));
    let limits = drawing::Limits::default();
    let old_scene = drawing::excalidraw::decode(
        include_bytes!("../../../../tests/fixtures/drawings/basic.excalidraw"),
        limits,
    )
    .unwrap();
    let note = |scene: &drawing::Scene, body: &str| {
        String::from_utf8(
            drawing::file_format::encode(&path, scene, &Default::default(), limits).unwrap(),
        )
        .unwrap()
        .replace("# Excalidraw Data", &format!("{body}\n\n# Excalidraw Data"))
    };
    store
        .record(&path, &note(&old_scene, "old note"), Source::Manual, None)
        .unwrap();
    let current = note(&drawing::Scene::default(), "current note");
    fs::write(&path, &current).unwrap();
    w.update_in(visual, |w, window, cx| {
        w.open_path(path.clone(), window, cx)
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("ctrl-shift-t");
    visual.run_until_parked();
    assert!(visual.debug_bounds("timeline-card").is_some());
    assert!(visual.debug_bounds("timeline-create").is_some());
    snapshot_menu(visual, "timeline-entry-0");
    visual.simulate_keystrokes("down down enter");
    visual.run_until_parked();
    assert_eq!(fs::read_to_string(&path).unwrap(), current);
    assert_eq!(
        store.read(store.list(&path).unwrap()[0].id).unwrap(),
        current
    );
    visual.simulate_keystrokes("ctrl-s");
    visual.run_until_parked();
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.contains("current note") && !saved.contains("old note"));
    assert_eq!(
        drawing::persistence::read(&path, limits)
            .unwrap()
            .elements
            .len(),
        old_scene.elements.len()
    );
    assert_eq!(store.read(store.list(&path).unwrap()[0].id).unwrap(), saved);
    click(visual, "timeline-entry-0");
    w.update_in(visual, |w, window, cx| {
        w.activate(w.tabs[1].id, window, cx);
        w.active_drawing()
            .unwrap()
            .update(cx, |e, cx| e.save(true, window, cx));
    });
    let copy = root.path().join("copy.excalidraw");
    visual.simulate_new_path_selection(|_| Some(copy.clone()));
    visual.run_until_parked();
    assert_eq!(store.list(&path).unwrap().len(), 3);
    assert_eq!(store.list(&copy.canonicalize().unwrap()).unwrap().len(), 1);
    w.update_in(visual, |w, window, cx| w.activate(w.tabs[2].id, window, cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("timeline-create").is_none());
}

#[gpui::test]
fn drawing_invalid_version_or_failed_backup_keeps_live_scene(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    let history = root.path().join("History");
    let store = Store::at(history.clone());
    let path = root.path().canonicalize().unwrap().join("safe.excalidraw");
    let disk = include_str!("../../../../tests/fixtures/drawings/basic.excalidraw");
    fs::write(&path, disk).unwrap();
    let empty = drawing::file_format::encode(
        &path,
        &drawing::Scene::default(),
        &Default::default(),
        drawing::Limits::default(),
    )
    .unwrap();
    let valid = store
        .record(
            &path,
            std::str::from_utf8(&empty).unwrap(),
            Source::Manual,
            None,
        )
        .unwrap()
        .unwrap();
    store.record(&path, "broken", Source::Manual, None).unwrap();
    w.update_in(visual, |w, window, cx| {
        w.open_path(path.clone(), window, cx)
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("ctrl-shift-t");
    visual.run_until_parked();
    click(visual, "timeline-entry-0");
    assert!(visual.debug_bounds("drawing-snapshot").is_none());
    snapshot_menu(visual, "timeline-entry-0");
    click(visual, "timeline-restore");
    w.read_with(visual, |w, cx| {
        assert!(!w.active_drawing().unwrap().read(cx).is_dirty())
    });
    fs::rename(&history, root.path().join("offline")).unwrap();
    fs::write(&history, "blocked").unwrap();
    w.update_in(visual, |w, window, cx| {
        w.timeline.selected = Some(valid);
        w.timeline_action(Action::Restore, window, cx)
    });
    visual.run_until_parked();
    w.read_with(visual, |w, cx| {
        assert!(!w.active_drawing().unwrap().read(cx).is_dirty())
    });
    assert_eq!(fs::read_to_string(path).unwrap(), disk);
}

#[gpui::test]
fn all_plain_text_extensions_share_history_and_literal_preview(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (w, visual) = setup(cx, root.path());
    let store = Store::at(root.path().join("History"));
    for name in ["app.js", "notes.txt", "other.custom"] {
        let path = root.path().canonicalize().unwrap().join(name);
        let original = "# plain **text**\r\n\tconst x = '中文';\r\n";
        fs::write(&path, original).unwrap();
        w.update_in(visual, |w, window, cx| {
            w.open_path(path.clone(), window, cx)
        });
        visual.run_until_parked();
        let editor = w.read_with(visual, |w, cx| {
            let editor = w.active_menu_document().unwrap().text().unwrap();
            assert!(!editor.read(cx).is_markdown());
            assert!(editor.read(cx).markdown_snapshot().is_none());
            assert!(!w.timeline.can_compare);
            assert_eq!(w.timeline.path.as_ref(), Some(&path));
            editor.clone()
        });
        editor.update_in(visual, |editor, window, cx| {
            editor.save(cx);
            editor.replace_text_in_range(None, "draft ", window, cx);
        });
        visual.run_until_parked();
        let saved = store.list(&path).unwrap()[0].clone();
        assert_eq!(saved.source, Source::Save);
        assert_eq!(store.read(saved.id).unwrap(), original);
        click(visual, "timeline-create");
        let draft = format!("draft {original}");
        let manual = store.list(&path).unwrap()[0].clone();
        assert_eq!(manual.source, Source::Manual);
        assert_eq!(store.read(manual.id).unwrap(), draft);
        click(visual, "timeline-entry-1");
        assert!(visual.debug_bounds("text-snapshot").is_some());
        assert!(visual.debug_bounds("compare-view").is_none());
        assert!(visual.debug_bounds("compare-gutter-1-0").is_some());
        assert!(visual.debug_bounds("compare.split").is_none());
        visual.simulate_keystrokes("ctrl-/ ctrl-a ctrl-c ctrl-s");
        visual.run_until_parked();
        assert_eq!(
            visual.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
            original
        );
        w.read_with(visual, |w, cx| {
            let DocumentView::Snapshot(view) = w.active_menu_document().unwrap() else {
                panic!()
            };
            assert!(!view.read(cx).has_outline());
            assert_eq!(view.read(cx).version, saved.id);
            assert_eq!(w.timeline_owner(cx).unwrap().2.text(), Some(&editor));
        });
        snapshot_menu(visual, "timeline-entry-1");
        click(visual, "timeline-restore");
        let live = |visual: &mut VisualTestContext| {
            editor.read_with(visual, |e, _| {
                e.history_snapshot().unwrap().rope.to_string()
            })
        };
        assert_eq!(live(visual), original);
        let backup = store.list(&path).unwrap()[0].clone();
        assert_eq!(backup.source, Source::BeforeRestore);
        assert_eq!(store.read(backup.id).unwrap(), draft);
        visual.simulate_keystrokes("ctrl-z");
        assert_eq!(live(visual), draft);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        snapshot_menu(visual, "timeline-entry-1");
        click(visual, "timeline-delete");
        visual.simulate_prompt_answer(t!("files.delete"));
        visual.run_until_parked();
        assert!(store.read(manual.id).is_err());
    }
}
