use super::*;
use drawing::file_format::{self, Container};
use std::sync::Arc;

#[gpui::test]
fn cascadian_text_edit_measure_save_and_recovery_preserve_font(cx: &mut TestAppContext) {
    font_edit_roundtrip(cx, drawing::FontFamily::Cascadia, None);
}

#[gpui::test]
fn excalifont_edit_measure_save_and_recovery_preserve_font(cx: &mut TestAppContext) {
    let mut fonts = usvg::fontdb::Database::new();
    fonts.load_font_data(crate::render::EXCALIFONT.to_vec());
    let family = crate::render::font_family(drawing::FontFamily::Excalifont);
    let id = fonts
        .query(&usvg::fontdb::Query {
            families: &[usvg::fontdb::Family::Name(family)],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        fonts.face(id).unwrap().post_script_name,
        "Excalifont-Regular"
    );
    font_edit_roundtrip(cx, drawing::FontFamily::Excalifont, None);
}

#[gpui::test]
fn unknown_font_falls_back_without_changing_its_id(cx: &mut TestAppContext) {
    font_edit_roundtrip(cx, drawing::FontFamily::Other(999), Some(1.3));
}

#[gpui::test]
fn custom_line_height_drives_editing_measurement_recovery_and_save(cx: &mut TestAppContext) {
    font_edit_roundtrip(cx, drawing::FontFamily::Helvetica, Some(1.15));
}

#[gpui::test]
fn editing_fixed_width_text_wraps_without_changing_its_width(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let mut scene = drawing::excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap();
    let mut element = scene.elements.remove(3);
    element.id = "text0001".into();
    element.geometry.width = 100.;
    let ElementKind::Text(text) = &mut element.kind else {
        panic!()
    };
    text.options.auto_resize = false;
    scene.elements = vec![element.clone()];
    editor.update(visual, |e, cx| {
        e.document = crate::Document::new(scene);
        e.start_text(Some(element), [0., 0.], cx);
    });
    let input = "Fixed width text should wrap and grow in height, not in width.";
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input(input);
    visual.simulate_keystrokes("ctrl-enter");
    editor.read_with(visual, |e, _| {
        assert!(e.text.is_none(), "{:?}", e.error);
        let element = &e.scene().elements[0];
        let ElementKind::Text(text) = &element.kind else {
            panic!()
        };
        assert!(!text.options.auto_resize);
        assert_eq!(text.text, input);
        assert!(text.displayed().contains('\n'));
        assert_eq!(element.geometry.width, 100.);
        assert_eq!(
            element.geometry.height,
            text.displayed().lines().count() as f64 * text.font_size * text.line_height()
        );
        for path in ["fixed.excalidraw", "fixed.excalidraw.md"] {
            let path = Path::new(path);
            let bytes =
                file_format::encode(path, e.scene(), &Container::Json, Limits::default()).unwrap();
            assert_eq!(
                file_format::decode(path, &bytes, Limits::default())
                    .unwrap()
                    .scene,
                *e.scene()
            );
        }
    });
}

fn font_edit_roundtrip(
    cx: &mut TestAppContext,
    family: drawing::FontFamily,
    line_height: Option<f64>,
) {
    let (editor, visual) = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("font.excalidraw.md");
    let mut scene = drawing::excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap();
    let mut element = scene.elements.remove(3);
    element.id = "text0001".into();
    element.metadata.index = None;
    element.style.roughness = 1.75;
    let ElementKind::Text(text) = &mut element.kind else {
        panic!()
    };
    text.font_family = family;
    text.options.line_height = line_height;
    text.container_id = None;
    text.wrapped_text = None;
    let spacing = text.line_height();
    let font_size = text.font_size;
    scene.elements = vec![element.clone()];
    editor.update(visual, |e, cx| {
        e.document = crate::Document::new(scene);
        e.start_text(Some(element), [0., 0.], cx);
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("- first\n- second 中文");
    visual.run_until_parked();
    editor.update_in(visual, |e, window, cx| {
        let first = e.bounds_for_range(0..0, e.bounds, window, cx).unwrap();
        let second = e.bounds_for_range(8..8, e.bounds, window, cx).unwrap();
        let expected = px((font_size * spacing * e.viewport.zoom) as f32);
        assert!((f32::from(first.size.height - expected)).abs() < 0.001);
        assert!((f32::from(second.origin.y - first.origin.y - expected)).abs() < 0.001);
        e.finish_text(window, cx);
        let text_element = &e.document.scene().elements[0];
        assert_eq!(text_element.style.roughness, 1.75);
        let ElementKind::Text(text) = &text_element.kind else {
            panic!()
        };
        assert_eq!(text.font_family, family);
        assert_eq!(text_element.geometry.height, text.font_size * spacing * 2.);
        let state = e.recovery_snapshot(window).unwrap();
        let recovered_scene = state.contents.unwrap();
        assert_eq!(recovered_scene.elements[0].style.roughness, 1.75);
        let ElementKind::Text(recovered) = &recovered_scene.elements[0].kind else {
            panic!()
        };
        assert_eq!(recovered.font_family, text.font_family);
        assert_eq!(recovered.line_height(), spacing);
        e.save_to(path.clone(), cx);
    });
    visual.run_until_parked();
    editor.read_with(visual, |e, _| assert!(!e.is_dirty(), "{:?}", e.error));
    let saved = drawing::persistence::read(&path, Limits::default()).unwrap();
    assert_eq!(saved.elements[0].style.roughness, 1.75);
    let ElementKind::Text(text) = &saved.elements[0].kind else {
        panic!()
    };
    assert_eq!(text.font_family, family);
    assert_eq!(text.line_height(), spacing);
    assert_eq!(text.options.line_height, line_height);
    assert_eq!(text.text, "- first\n- second 中文");
}

fn note(path: &Path) -> String {
    let scene = drawing::excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap();
    let bytes = file_format::encode(path, &scene, &Container::Json, Limits::default()).unwrap();
    String::from_utf8(bytes)
        .unwrap()
        .replace("# Excalidraw Data", "User note\n\n# Excalidraw Data")
}

#[gpui::test]
fn json_deleted_records_survive_load_delete_save_and_undo(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.excalidraw");
    let mut value: serde_json::Value = serde_json::from_slice(include_bytes!(
        "../../../tests/fixtures/drawings/basic.excalidraw"
    ))
    .unwrap();
    value["elements"][0]["isDeleted"] = true.into();
    let existing_tombstone = value["elements"][0].clone();
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let (editor, visual) =
        cx.add_window_view(|window, cx| DrawingEditor::new(Some(path.clone()), window, cx));
    visual.run_until_parked();
    editor.update(visual, |e, cx| {
        assert!(!e.load_failed, "{:?}", e.error);
        assert_eq!(e.scene().elements.len(), 5);
        let Container::JsonSource(source) = &e.container else {
            panic!()
        };
        assert!(Arc::ptr_eq(source, e.external.baseline.as_ref().unwrap()));
        let mut scene = e.scene().clone();
        scene.elements.remove(0);
        e.commit(scene, cx);
        e.save_to(path.clone(), cx);
    });
    visual.run_until_parked();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["elements"][0], existing_tombstone);
    assert_eq!(saved["elements"][1]["isDeleted"], true);
    let version = saved["elements"][1]["version"].as_u64().unwrap();
    editor.update(visual, |e, cx| {
        assert!(!e.is_dirty(), "{:?}", e.error);
        e.document.undo();
        e.save_to(path.clone(), cx);
    });
    visual.run_until_parked();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["elements"][0], existing_tombstone);
    assert_eq!(saved["elements"][1]["isDeleted"], false);
    assert_eq!(
        saved["elements"][1]["version"].as_u64().unwrap(),
        version + 1
    );
}

#[gpui::test]
fn markdown_load_save_external_note_change_and_recovery(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.excalidraw.md");
    std::fs::write(&path, note(&path)).unwrap();
    let (editor, visual) =
        cx.add_window_view(|window, cx| DrawingEditor::new(Some(path.clone()), window, cx));
    visual.run_until_parked();
    editor.update(visual, |e, cx| {
        assert!(!e.load_failed, "{:?}", e.error);
        assert!(!e.is_dirty());
        let Container::Obsidian(source) = &e.container else {
            panic!()
        };
        assert!(Arc::ptr_eq(source, e.external.baseline.as_ref().unwrap()));
        let mut scene = e.document.scene().clone();
        scene.elements[0].geometry.x += 10.;
        e.commit(scene, cx);
    });
    let external = std::fs::read_to_string(&path)
        .unwrap()
        .replace("User note", "External note");
    std::fs::write(&path, external).unwrap();
    editor.update(visual, |e, cx| e.refresh_from_disk(cx));
    visual.run_until_parked();
    editor.update(visual, |e, cx| {
        assert!(e.external.pending.is_some());
        e.resolve_external_change(false, cx);
    });
    visual.run_until_parked();
    editor.update(visual, |e, cx| e.save_to(path.clone(), cx));
    visual.run_until_parked();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("External note")
    );
    editor.read_with(visual, |e, _| {
        assert!(!e.is_dirty(), "{:?}", e.error);
        let Container::Obsidian(source) = &e.container else {
            panic!()
        };
        assert!(Arc::ptr_eq(source, e.external.baseline.as_ref().unwrap()));
        assert_eq!(
            drawing::persistence::read(&path, Limits::default()).unwrap(),
            *e.document.scene()
        );
    });
    // Deletion must not discard the note's container in a recovery snapshot.
    std::fs::remove_file(&path).unwrap();
    editor.update(visual, |e, cx| e.refresh_from_disk(cx));
    visual.run_until_parked();
    let state = visual.update(|window, cx| editor.read(cx).recovery_snapshot(window).unwrap());
    assert!(state.dirty);
    assert!(state.baseline.is_none());
    assert!(
        matches!(&state.container, Container::Obsidian(s) if String::from_utf8_lossy(s).contains("External note"))
    );
    let (restored, visual) = cx.add_window_view(|window, cx| {
        let mut editor = DrawingEditor::new(None, window, cx);
        editor.restore_recovery(state, cx);
        editor
    });
    visual.run_until_parked();
    restored.update(visual, |e, cx| e.save_to(path.clone(), cx));
    visual.run_until_parked();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("External note")
    );
    assert!(!restored.read_with(visual, |e, _| e.is_dirty()));
}

#[gpui::test]
fn invalid_external_markdown_cannot_be_overwritten_by_keep_local(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.excalidraw.md");
    let original = note(&path);
    let loaded = file_format::decode(&path, original.as_bytes(), Limits::default()).unwrap();
    std::fs::write(&path, &original).unwrap();
    editor.update(visual, |e, _| {
        e.document = crate::Document::new(loaded.scene);
        e.container = loaded.container;
        e.path = Some(path.clone());
        e.external.baseline = Some(Arc::new(original.into_bytes()));
    });
    std::fs::write(&path, "not a drawing").unwrap();
    editor.update(visual, |e, cx| e.refresh_from_disk(cx));
    visual.run_until_parked();
    editor.update(visual, |e, cx| {
        e.resolve_external_change(false, cx);
        assert!(e.external.pending.is_some());
        assert!(e.error.is_some());
        e.save_to(path.clone(), cx);
    });
    visual.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "not a drawing");
}
