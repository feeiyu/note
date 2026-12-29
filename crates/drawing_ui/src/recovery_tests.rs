use super::*;
use crate::{Document, Scene};
use std::sync::Arc;

fn scene() -> Scene {
    drawing::excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap()
}

fn load_fixture(editor: &Entity<DrawingEditor>, visual: &mut VisualTestContext, path: &Path) {
    drawing::persistence::save(&scene(), path, Limits::default()).unwrap();
    editor.update(visual, |e, _| {
        e.document = Document::new(scene());
        e.path = Some(path.to_owned());
        e.external.baseline = Some(Arc::new(std::fs::read(path).unwrap()));
    });
}

#[gpui::test]
fn clean_reload_dirty_conflict_keep_local_and_deleted_file(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.excalidraw");
    load_fixture(&editor, visual, &path);
    let mut disk = scene();
    disk.elements[0].geometry.x += 50.;
    drawing::persistence::save(&disk, &path, Limits::default()).unwrap();
    editor.update(visual, |e, cx| e.refresh_from_disk(cx));
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &disk);
        assert!(!e.is_dirty());
    });
    editor.update(visual, |e, cx| {
        let mut local = e.document.scene().clone();
        local.elements[0].geometry.x += 10.;
        e.commit(local, cx);
    });
    disk.elements[0].geometry.x += 100.;
    drawing::persistence::save(&disk, &path, Limits::default()).unwrap();
    // Saving before the watcher delivers its event is also protected.
    editor.update(visual, |e, cx| e.save_to(path.clone(), cx));
    visual.run_until_parked();
    assert_eq!(
        drawing::persistence::read(&path, Limits::default()).unwrap(),
        disk
    );
    editor.read_with(visual, |e, _| {
        assert!(e.external.pending.is_some());
        assert!(e.is_dirty());
        assert_ne!(e.document.scene(), &disk);
    });
    editor.update(visual, |e, cx| e.resolve_external_change(false, cx));
    visual.run_until_parked();
    editor.update(visual, |e, cx| e.save_to(path.clone(), cx));
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert!(!e.is_dirty());
        assert!(e.external.pending.is_none());
        assert_eq!(
            drawing::persistence::read(&path, Limits::default()).unwrap(),
            *e.document.scene()
        );
    });
    std::fs::remove_file(&path).unwrap();
    editor.update(visual, |e, cx| e.refresh_from_disk(cx));
    visual.run_until_parked();
    assert!(editor.read_with(visual, |e, _| e.is_dirty()));
    editor.update(visual, |e, cx| e.save_to(path.clone(), cx));
    visual.run_until_parked();
    assert!(path.exists());
    assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
}

#[gpui::test]
fn recovery_keeps_pending_text_view_and_dirty_state_without_touching_disk(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    assert!(visual.debug_bounds("drawing-status").is_none());
    assert!(visual.debug_bounds("drawing-notice").is_none());
    visual.simulate_keystrokes("t");
    let position = drawing_origin(visual) + point(px(200.), px(200.));
    visual.simulate_click(position, Default::default());
    visual.simulate_input("尚未提交的文字😀");
    let snapshot = visual.update(|window, cx| editor.read(cx).recovery_snapshot(window).unwrap());
    assert_eq!(
        snapshot,
        visual.update(|window, cx| editor.read(cx).recovery_snapshot(window).unwrap())
    );
    assert!(snapshot.dirty);
    assert!(snapshot.path.is_none());
    let content = snapshot.contents.as_ref().unwrap();
    assert!(
        content
            .elements
            .iter()
            .any(|e| matches!(&e.kind, ElementKind::Text(t) if t.text == "尚未提交的文字😀"))
    );
    editor.read_with(visual, |e, _| {
        assert!(
            e.document.scene().elements.is_empty(),
            "snapshot must not commit the editing session"
        );
        assert!(e.text.is_some());
    });
    let (restored, restored_visual) = cx.add_window_view(|window, cx| {
        let mut e = DrawingEditor::new(None, window, cx);
        e.restore_recovery(snapshot, cx);
        e
    });
    restored.read_with(restored_visual, |e, _| {
        assert!(e.is_dirty());
        assert_eq!(e.document.scene().elements.len(), 1);
    });
}

#[gpui::test]
fn recovery_and_commit_put_unfinished_text_in_the_same_frame(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let origin = drawing_origin(visual) + point(px(180.), px(150.));
    visual.simulate_keystrokes("f");
    drag(visual, origin, origin + point(px(340.), px(160.)));
    let frame_id = editor.read_with(visual, |e, _| e.single_frame().unwrap().id.clone());
    visual.simulate_keystrokes("t");
    visual.simulate_click(origin + point(px(20.), px(40.)), Default::default());
    visual.simulate_input("画框内的草稿");
    visual.run_until_parked();
    let draft = editor.read_with(visual, |e, _| {
        let preview = e.text.as_ref().unwrap().preview_scene().unwrap();
        drawing::frames::children(preview, &frame_id)
            .next()
            .unwrap()
            .clone()
    });
    let snapshot = visual.update(|window, cx| editor.read(cx).recovery_snapshot(window).unwrap());
    assert_eq!(
        drawing::frames::children(snapshot.contents.as_ref().unwrap(), &frame_id)
            .next()
            .unwrap(),
        &draft
    );
    visual.simulate_keystrokes("ctrl-enter");
    editor.read_with(visual, |e, _| {
        assert_eq!(
            e.document.scene(),
            snapshot.contents.as_ref().unwrap().as_ref()
        );
        assert!(e.text.is_none());
    });
}

#[gpui::test]
fn restored_draft_detects_conflict_and_reload_can_be_undone(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.excalidraw");
    load_fixture(&editor, visual, &path);
    editor.update(visual, |e, cx| {
        let mut local = e.document.scene().clone();
        local.elements[0].geometry.x += 10.;
        e.commit(local, cx);
    });
    let snapshot = visual.update(|window, cx| editor.read(cx).recovery_snapshot(window).unwrap());
    let mut disk = scene();
    disk.elements[0].geometry.x += 200.;
    drawing::persistence::save(&disk, &path, Limits::default()).unwrap();
    editor.update(visual, |e, cx| e.restore_recovery(snapshot.clone(), cx));
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert!(e.external.pending.is_some());
        assert!(e.is_dirty());
        assert_eq!(
            e.document.scene(),
            snapshot.contents.as_ref().unwrap().as_ref()
        );
    });
    editor.update(visual, |e, cx| e.resolve_external_change(true, cx));
    visual.run_until_parked();
    editor.read_with(visual, |e, _| assert!(!e.is_dirty()));
    editor.update(visual, |e, cx| e.history(false, cx));
    editor.read_with(visual, |e, _| {
        assert!(e.is_dirty());
        assert_eq!(
            e.document.scene(),
            snapshot.contents.as_ref().unwrap().as_ref()
        );
    });
}

#[gpui::test]
fn failed_save_retains_dirty_state_and_notice(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let dir = tempfile::tempdir().unwrap();
    editor.update(visual, |e, cx| {
        e.commit(scene(), cx);
        e.save_to(dir.path().join("absent/drawing.excalidraw"), cx);
    });
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert!(e.is_dirty());
        assert!(e.error.is_some());
        assert!(e.path.is_none());
    });
    assert!(visual.debug_bounds("drawing-notice").is_some());
}

#[gpui::test]
fn text_draft_recovery_normalizes_imported_indices_and_keeps_layer_order(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, _| {
        let mut scene = scene();
        for (i, element) in scene.elements.iter_mut().enumerate() {
            element.metadata.index = Some(format!("a{i}"));
        }
        e.document = Document::new(scene);
    });
    let original_ids = editor.read_with(visual, |e, _| {
        e.document
            .scene()
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>()
    });
    visual.simulate_keystrokes("t");
    let position = drawing_origin(visual) + point(px(650.), px(550.));
    visual.simulate_click(position, Default::default());
    visual.simulate_input("new draft");
    let snapshot = visual.update(|window, cx| editor.read(cx).recovery_snapshot(window).unwrap());
    let scene = snapshot.contents.unwrap();
    assert_eq!(scene.elements.len(), original_ids.len() + 1);
    assert!(scene.elements.iter().all(|e| e.metadata.index.is_none()));
    assert_eq!(
        scene.elements[..original_ids.len()]
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>(),
        original_ids
    );
    let bytes = drawing::excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
        *scene
    );
}

#[gpui::test]
fn deferred_watch_read_and_invalid_external_scene_preserve_recoverable_content(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.excalidraw");
    load_fixture(&editor, visual, &path);
    let mut disk = scene();
    disk.elements[0].geometry.x += 30.;
    drawing::persistence::save(&disk, &path, Limits::default()).unwrap();
    editor.update(visual, |e, cx| {
        e.loading = true;
        e.refresh_from_disk(cx);
        e.loading = false;
        e.refresh_pending_disk_read(cx);
    });
    visual.run_until_parked();
    editor.read_with(visual, |e, _| assert_eq!(e.document.scene(), &disk));
    std::fs::write(&path, [0xff, 0xfe]).unwrap();
    editor.update(visual, |e, cx| e.refresh_from_disk(cx));
    visual.run_until_parked();
    visual.update(|window, cx| {
        let e = editor.read(cx);
        assert!(
            e.is_dirty(),
            "pending invalid disk state must not become path-only recovery"
        );
        assert_eq!(
            e.recovery_snapshot(window)
                .unwrap()
                .contents
                .unwrap()
                .as_ref(),
            &disk
        );
    });
    editor.update(visual, |e, cx| e.resolve_external_change(false, cx));
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert_eq!(
            e.external.baseline.as_deref().unwrap().as_slice(),
            &[0xff, 0xfe]
        );
        assert!(e.is_dirty());
    });
}

#[gpui::test]
fn history_restore_rechecks_pending_text_and_disk_baseline(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("guard.excalidraw");
    load_fixture(&editor, visual, &path);
    let clean =
        visual.update(|window, cx| editor.read(cx).history_snapshot(true, window, cx).unwrap());
    editor.update_in(visual, |e, window, cx| {
        // An acknowledged external change can replace the note without changing the scene.
        e.external.baseline = Some(Arc::new(vec![]));
        assert!(!e.restore_history(clean, Scene::default(), window, cx));
        assert!(!e.document.scene().elements.is_empty());
        e.external.baseline = Some(Arc::new(std::fs::read(&path).unwrap()));
    });
    visual.simulate_keystrokes("t");
    let position = drawing_origin(visual) + point(px(520.), px(400.));
    visual.simulate_click(position, Default::default());
    visual.simulate_input("first");
    let before =
        visual.update(|window, cx| editor.read(cx).history_snapshot(true, window, cx).unwrap());
    visual.simulate_input(" second");
    editor.update_in(visual, |e, window, cx| {
        assert!(!e.restore_history(before, Scene::default(), window, cx));
        let live = e.history_snapshot(false, window, cx).unwrap();
        assert!(live.encode(&path).unwrap().contains("first second"));
        assert!(e.text.is_some());
    });
}
