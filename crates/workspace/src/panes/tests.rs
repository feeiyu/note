use super::{
    Direction::*, DocumentView, Node, PaneAction::*, Panes, Resize, Workspace, compare,
    review_protocol,
};
use gpui::{TestAppContext, point, px, size};

#[test]
fn tree_nesting_focus_resize_and_collapse() {
    let mut p = Panes::default();
    let right = p.insert(0, Right);
    let bottom = p.insert(right, Down);
    let left = p.insert(0, Left);
    assert_eq!(p.neighbor(bottom, Left), Some(0));
    assert_eq!(p.neighbor(right, Down), Some(bottom));
    assert_eq!(p.neighbor(left, Left), None);
    assert_eq!(p.root.children_at(&[]).unwrap().len(), 3);
    p.drag = Some(Resize {
        path: vec![],
        index: 0,
        horizontal: true,
        start: point(px(0.), px(0.)),
        scale: 0.01,
        minimum: 0.4,
        first: 1.,
        second: 1.,
    });
    p.resize(ui::DragEvent::Move(point(px(500.), px(0.))));
    assert_eq!(p.root.children_at(&[]).unwrap()[0].0, 1.6);
    p.remove(right);
    p.remove(left);
    p.remove(0);
    assert!(p.root == Node::Pane(bottom));
    assert_eq!(p.active, bottom);
}

#[gpui::test]
fn drag_to_edge_then_resize_and_move_back(cx: &mut TestAppContext) {
    use gpui::MouseButton;
    cx.update(theme::init);
    let (w, v) = cx.add_window_view(Workspace::with_empty_document);
    v.simulate_resize(size(px(1400.), px(800.)));
    v.simulate_keystrokes("ctrl-n");
    v.simulate_input("drag me");
    let editor = w.read_with(v, |w, _| w.tabs[1].editor.clone());
    let drag = |v: &mut gpui::VisualTestContext, start, end| {
        v.simulate_mouse_down(start, MouseButton::Left, Default::default());
        v.simulate_mouse_move(
            start + point(px(9.), px(0.)),
            Some(MouseButton::Left),
            Default::default(),
        );
        v.run_until_parked();
        v.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
        v.simulate_mouse_up(end, MouseButton::Left, Default::default());
        v.run_until_parked();
    };
    let start = v.debug_bounds("tab-label-1").unwrap().center();
    let pane = v.debug_bounds("editor-pane-0").unwrap();
    drag(v, start, point(pane.right() - px(20.), pane.center().y));
    w.read_with(v, |w, _| assert_eq!(w.panes.entries.len(), 2));
    let divider = v.debug_bounds("split-divider-[]-1").unwrap().center();
    drag(v, divider, divider + point(px(100.), px(0.)));
    let moved = v.debug_bounds("split-divider-[]-1").unwrap().center();
    assert!((moved.x - divider.x - px(100.)).abs() < px(2.));
    let start = v.debug_bounds("tab-label-1").unwrap().center();
    let end = v.debug_bounds("file-tab-0").unwrap().center();
    drag(v, start, end);
    w.read_with(v, |w, cx| {
        assert_eq!(w.panes.entries.len(), 1);
        assert_eq!(w.active_menu_document(), Some(&editor));
        assert!(editor.read(cx).is_dirty());
    });
    v.update(|window, _| window.remove_window());
}

#[gpui::test]
fn split_text_shares_history_and_keeps_view_state(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (w, v) = cx.add_window_view(Workspace::with_empty_document);
    v.simulate_resize(size(px(1200.), px(740.)));
    v.simulate_input("中文📝");
    v.simulate_keystrokes("ctrl-k right");
    let (a, b) = w.read_with(v, |w, _| {
        assert_eq!(w.tabs.len(), 2);
        assert_eq!(w.panes.active, 1);
        assert_eq!(w.tabs[0].document, w.tabs[1].document);
        (
            w.tabs[0].editor.text().unwrap().clone(),
            w.tabs[1].editor.text().unwrap().clone(),
        )
    });
    assert_ne!(a, b);
    let left = v.debug_bounds("editor-pane-0").unwrap();
    let right = v.debug_bounds("editor-pane-1").unwrap();
    assert_eq!(left.right(), right.left());
    assert!(left.size.width > px(280.));
    v.simulate_keystrokes("ctrl-/ ctrl-home");
    v.simulate_input("前");
    w.read_with(v, |_, cx| {
        let (a, b) = (a.read(cx), b.read(cx));
        assert_ne!(a.is_source_mode(), b.is_source_mode());
        assert_eq!(a.recovery_view().0, 4);
        assert_eq!(b.recovery_view().0, 1);
        for e in [a, b] {
            assert_eq!(e.markdown_snapshot().unwrap().rope.to_string(), "前中文📝");
        }
    });
    v.simulate_keystrokes("ctrl-k ctrl-left ctrl-z");
    w.read_with(v, |w, cx| {
        assert_eq!(w.panes.active, 0);
        for e in [&a, &b] {
            assert_eq!(
                e.read(cx).markdown_snapshot().unwrap().rope.to_string(),
                "中文📝"
            );
        }
    });
    v.simulate_keystrokes("ctrl-shift-z");
    w.read_with(v, |_, cx| {
        for e in [&a, &b] {
            assert_eq!(
                e.read(cx).markdown_snapshot().unwrap().rope.to_string(),
                "前中文📝"
            );
        }
    });
    v.simulate_click(right.center(), Default::default());
    w.read_with(v, |w, _| assert_eq!(w.panes.active, 1));
    v.simulate_keystrokes("ctrl-w");
    w.read_with(v, |w, cx| {
        assert_eq!(w.tabs.len(), 1);
        assert_eq!(w.panes.entries.len(), 1);
        assert!(w.is_dirty(cx));
    });
    v.update(|window, _| window.remove_window());
}

#[gpui::test]
fn every_view_kind_can_move_to_a_pane(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (w, v) = cx.add_window_view(Workspace::with_empty_document);
    v.simulate_resize(size(px(1400.), px(900.)));
    let folder = tempfile::tempdir().unwrap();
    let txt = folder.path().join("text.txt");
    let svg = folder.path().join("image.svg");
    std::fs::write(&txt, "hello").unwrap();
    std::fs::write(
        &svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"/>"#,
    )
    .unwrap();
    w.update_in(v, |w, window, cx| {
        w.add_drawing(None, window, cx);
        let board = w.active_drawing().unwrap().clone();
        w.pane_action(&Split(Right), window, cx);
        assert_eq!(w.active_drawing(), Some(&board));
        assert_eq!(w.panes.active, 1);
        w.open_path(svg, window, cx);
        let image = w.active_menu_document().unwrap().clone();
        assert!(matches!(image, DocumentView::Image(_)));
        w.pane_action(&Split(Down), window, cx);
        assert_eq!(w.active_menu_document(), Some(&image));
        w.open_path(txt, window, cx);
        let input = |path: &str| compare::Input {
            path: path.into(),
            version: None,
            unsaved: false,
            review_label: None,
            snapshot: text::Buffer::new(text::Rope::from_str(path)).snapshot(),
        };
        w.open_comparison(None, input("a.md"), input("b.md"), window, cx);
        let diff = w.active_menu_document().unwrap().clone();
        assert!(matches!(diff, DocumentView::Compare(_)));
        w.pane_action(&Split(Left), window, cx);
        assert_eq!(w.active_menu_document(), Some(&diff));
        assert_eq!(w.panes.entries.len(), 4);
    });
    v.run_until_parked();
    w.update_in(v, |w, window, cx| {
        w.focus_pane(2, window, cx);
        assert!(
            !w.active_menu_document()
                .unwrap()
                .text()
                .unwrap()
                .read(cx)
                .is_markdown()
        );
        w.pane_action(&Maximize, window, cx);
        assert!(w.panes.zoom);
        w.pane_action(&Join, window, cx);
        assert_eq!(w.panes.entries.len(), 1);
        assert_eq!(w.tabs.len(), 5);
    });
    v.update(|window, _| window.remove_window());
}

#[gpui::test]
fn saved_file_and_review_have_one_owner(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("a.md");
    std::fs::write(&path, "file").unwrap();
    let (w, v) = cx.add_window_view(|window, cx| Workspace::new(vec![path.clone()], window, cx));
    v.run_until_parked();
    v.simulate_keystrokes("ctrl-k down ctrl-end");
    v.simulate_input("!");
    v.simulate_keystrokes("ctrl-s");
    v.run_until_parked();
    w.read_with(v, |w, cx| {
        assert_eq!(w.tabs.len(), 2);
        assert!(
            w.review_owner(
                &review_protocol::ReviewTarget::File { path: path.clone() },
                cx
            )
            .unwrap()
            .is_some()
        );
        for t in &w.tabs {
            assert!(!t.editor.read(cx).is_dirty());
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "file!");
    });
    v.update(|window, _| window.remove_window());
}

#[gpui::test]
fn shared_load_save_as_and_disk_conflict(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("loaded.md");
    let dest = path.with_file_name("renamed.md");
    let history = || crate::local_history::Store::at(dir.path().join("History"));
    std::fs::write(&path, "original").unwrap();
    let (w, v) = cx.add_window_view(|window, cx| {
        let mut w = Workspace::new(vec![path.clone()], window, cx);
        w.timeline = crate::timeline::Timeline::start(history(), cx);
        w.pane_action(&Split(Right), window, cx);
        assert_eq!(w.tabs.len(), 2);
        w.close_tab(0, window, cx);
        assert_eq!(w.tabs.len(), 2);
        w
    });
    v.run_until_parked();
    w.read_with(v, |w, cx| {
        for t in &w.tabs {
            let e = t.editor.text().unwrap().read(cx);
            assert_eq!(e.markdown_snapshot().unwrap().rope.to_string(), "original");
        }
    });
    v.simulate_keystrokes("ctrl-end");
    v.simulate_input("!");
    w.update_in(v, |w, window, cx| {
        w.active_menu_document().unwrap().save(true, window, cx)
    });
    v.simulate_new_path_selection(|_| Some(dest.clone()));
    v.run_until_parked();
    assert!(history().list(&path).unwrap().is_empty());
    let saved = history().list(&dest).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(history().read(saved[0].id).unwrap(), "original!");
    w.read_with(v, |w, cx| {
        for t in &w.tabs {
            assert_eq!(t.requested_path.as_ref(), Some(&dest));
            assert_eq!(t.editor.read(cx).path(), Some(dest.as_path()));
            assert!(!t.editor.read(cx).is_dirty());
        }
    });
    v.simulate_input(" keep");
    std::fs::write(&dest, "from disk").unwrap();
    w.update_in(v, |w, _, cx| {
        let e = w.tabs[0].editor.text().unwrap();
        e.update(cx, |e, cx| e.refresh_from_disk(cx));
    });
    v.run_until_parked();
    v.simulate_prompt_answer(i18n::t!("files.keep_local"));
    v.run_until_parked();
    v.simulate_keystrokes("ctrl-w ctrl-s");
    v.run_until_parked();
    assert_eq!(std::fs::read_to_string(dest).unwrap(), "original! keep");
    assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
    v.update(|window, _| window.remove_window());
}

#[gpui::test]
fn pin_close_and_open_are_local_to_a_pane(cx: &mut TestAppContext) {
    use crate::tab_menu::CloseScope;
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.md");
    let b = dir.path().join("b.txt");
    std::fs::write(&a, "one").unwrap();
    std::fs::write(&b, "two").unwrap();
    let (w, v) = cx.add_window_view(|window, cx| Workspace::new(vec![a.clone(), b], window, cx));
    v.run_until_parked();
    v.simulate_keystrokes("ctrl-\\");
    w.update_in(v, |w, window, cx| {
        assert_eq!(w.panes.entries.len(), 2);
        w.open_path(a.clone(), window, cx);
        w.open_path(a, window, cx);
        assert_eq!(w.tabs.len(), 4);
        assert_eq!(w.tabs[0].document, w.tabs[3].document);
        assert_eq!(w.tabs[1].document, w.tabs[2].document);
        w.toggle_pin(3, cx);
        assert_eq!(w.tab_targets(3, CloseScope::All, cx), vec![2]);
        assert_eq!(w.tab_targets(0, CloseScope::All, cx), vec![0, 1]);
        w.activate(0, window, cx);
        w.pane_action(&Join, window, cx);
        assert_eq!(w.tabs.len(), 2);
        assert_eq!(w.active, 0);
        assert_eq!(w.tabs[0].id, 0);
        assert!(w.tabs[0].pinned);
    });
    v.update(|window, _| window.remove_window());
}

#[gpui::test]
fn split_moves_dirty_whiteboard_and_empty_pane_can_close(cx: &mut TestAppContext) {
    use crate::comments_tests::click;
    cx.update(theme::init);
    let (w, v) = cx.add_window_view(|window, cx| {
        let mut w = Workspace::new(Vec::new(), window, cx);
        w.add_drawing(None, window, cx);
        w
    });
    v.simulate_resize(size(px(1400.), px(800.)));
    let board = w.read_with(v, |w, _| w.active_drawing().unwrap().clone());
    v.simulate_keystrokes("t");
    click(v, "drawing-surface");
    v.simulate_input("白板草稿");
    v.simulate_keystrokes("escape");
    assert!(v.debug_bounds("split-right-0").is_none());
    v.simulate_keystrokes("ctrl-\\");
    w.read_with(v, |w, cx| {
        assert_eq!(w.panes.entries.len(), 2);
        assert_eq!(w.panes.active, 1);
        assert_eq!(w.active_drawing(), Some(&board));
        assert!(board.read(cx).is_dirty());
    });
    click(v, "editor-pane-0");
    w.read_with(v, |w, _| assert!(w.active_menu_document().is_none()));
    v.simulate_keystrokes("ctrl-w");
    w.read_with(v, |w, cx| {
        assert_eq!(w.panes.entries.len(), 1);
        assert_eq!(w.active_drawing(), Some(&board));
        assert!(w.is_dirty(cx));
    });
    v.update(|window, _| window.remove_window());
}

#[gpui::test]
fn malformed_layout_leaves_recovered_draft_in_single_pane(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (w, v) = cx.add_window_view(Workspace::with_empty_document);
    v.simulate_input("草稿");
    w.update_in(v, |w, window, cx| {
        let layout = serde_json::from_value(serde_json::json!({
            "root": {"Pane": 3}, "active": 3, "zoom": false,
            "tabs": [{"document": 7, "pane": 3, "pinned": false, "selected": true}]
        }))
        .unwrap();
        w.restore_panes(layout, window, cx);
        assert_eq!(w.panes.active, 0);
        assert_eq!(w.tabs.len(), 1);
        assert!(w.is_dirty(cx));
        window.remove_window();
    });
}

#[gpui::test]
fn split_dividers_match_dock_line_and_hover_delay(cx: &mut TestAppContext) {
    use std::time::Duration;
    cx.update(theme::init);
    let (w, v) = cx.add_window_view(Workspace::with_empty_document);
    v.simulate_resize(size(px(1400.), px(900.)));
    v.simulate_keystrokes("ctrl-k right ctrl-k down");
    if v.debug_bounds("project-divider").is_none() {
        crate::comments_tests::click(v, "toggle-project-panel");
    }
    let dock = v.debug_bounds("project-divider").unwrap();
    let line = v.debug_bounds("project-divider-line").unwrap();
    let columns = v.debug_bounds("split-divider-[]-1").unwrap();
    let vertical = v.debug_bounds("split-divider-[]-1-line").unwrap();
    assert_eq!(columns.size.width, dock.size.width);
    assert_eq!(vertical.size.width, line.size.width);
    assert_eq!(vertical.center(), columns.center());
    let rows = v.debug_bounds("split-divider-[1]-1").unwrap();
    let horizontal = v.debug_bounds("split-divider-[1]-1-line").unwrap();
    assert_eq!(rows.size.height, dock.size.width);
    assert_eq!(horizontal.size.height, line.size.width);
    assert_eq!(horizontal.center(), rows.center());

    for (id, center) in [
        ("split-divider-[]-1", columns.center()),
        ("split-divider-[1]-1", rows.center()),
    ] {
        v.simulate_mouse_move(center, None, Default::default());
        v.run_until_parked();
        v.executor().advance_clock(Duration::from_millis(200));
        v.run_until_parked();
        w.read_with(v, |w, _| assert!(!w.panes.hover.visible(id)));
        v.executor().advance_clock(Duration::from_millis(60));
        v.run_until_parked();
        w.read_with(v, |w, _| assert!(w.panes.hover.visible(id)));
        v.simulate_mouse_move(dock.center(), None, Default::default());
        v.run_until_parked();
        w.read_with(v, |w, _| assert!(!w.panes.hover.visible(id)));
    }
    v.update(|window, _| window.remove_window());
}
