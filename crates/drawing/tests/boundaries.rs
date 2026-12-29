//! Default imports cross the old boundaries. Opt-in budgets still apply.
use drawing::{
    Document, Element, ElementKind, Error, Geometry, Limits, Scene, excalidraw, persistence,
};

fn rectangle(id: usize) -> Element {
    Element::new(
        format!("boundary-{id}"),
        Geometry {
            x: 0.,
            y: 0.,
            width: 100.,
            height: 60.,
        },
        ElementKind::Rectangle,
    )
}

fn text() -> Element {
    let scene = excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap();
    let mut text = scene.elements[3].clone();
    text.metadata.index = None;
    text
}

#[test]
fn element_budget_is_opt_in_and_large_edits_are_undoable() {
    let limits = Limits {
        elements: 4096,
        ..Default::default()
    };
    let scene = Scene {
        elements: (0..limits.elements).map(rectangle).collect(),
        ..Scene::default()
    };
    let bytes = excalidraw::encode(&scene, limits).unwrap();
    assert_eq!(excalidraw::decode(&bytes, limits).unwrap(), scene);
    let mut document = Document::new(scene);
    let before = document.snapshot();
    let mut excessive = document.scene().clone();
    excessive.elements.push(rectangle(limits.elements));
    assert!(document.commit(excessive).unwrap());
    assert_eq!(document.scene().elements.len(), 4097);
    document.undo();
    assert!(std::sync::Arc::ptr_eq(
        &before.scene,
        &document.snapshot().scene
    ));
    assert!(!document.is_dirty());
    assert!(!document.can_undo());
    let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let mut extra = json["elements"][0].clone();
    extra["id"] = "one-too-many".into();
    json["elements"].as_array_mut().unwrap().push(extra);
    assert_eq!(
        excalidraw::decode(&serde_json::to_vec(&json).unwrap(), Limits::default())
            .unwrap()
            .elements
            .len(),
        4097
    );
    assert!(matches!(
        excalidraw::decode(&serde_json::to_vec(&json).unwrap(), limits),
        Err(Error::Limit { .. })
    ));
}

#[test]
fn optional_file_limit_includes_trailing_bytes_and_preserves_failed_save_target() {
    let limits = Limits {
        file_bytes: 8 * 1024 * 1024,
        ..Default::default()
    };
    let mut bytes = excalidraw::encode(&Scene::default(), limits).unwrap();
    bytes.resize(limits.file_bytes, b' ');
    assert!(excalidraw::decode(&bytes, limits).is_ok());
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("boundary.excalidraw");
    std::fs::write(&path, &bytes).unwrap();
    assert!(persistence::read(&path, limits).is_ok());
    bytes.push(b' ');
    std::fs::write(&path, &bytes).unwrap();
    persistence::read(&path, Limits::default()).unwrap();
    assert!(matches!(
        persistence::read(&path, limits),
        Err(Error::Limit { .. })
    ));
    assert!(matches!(
        excalidraw::decode(&bytes, limits),
        Err(Error::Limit { .. })
    ));
    let small = Limits {
        file_bytes: 1,
        ..limits
    };
    assert!(matches!(
        persistence::save(&Scene::default(), &path, small),
        Err(Error::Limit { .. })
    ));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[test]
fn optional_text_budgets_count_utf8_and_wrapped_copies() {
    let limits = Limits {
        text_bytes: 64 * 1024,
        total_text_bytes: 1024 * 1024,
        ..Default::default()
    };
    let mut element = text();
    let ElementKind::Text(t) = &mut element.kind else {
        panic!()
    };
    // Exactly 64 KiB, including multibyte characters.
    t.text = "文".repeat(limits.text_bytes / 3) + &"a".repeat(limits.text_bytes % 3);
    let mut scene = Scene::default();
    for index in 0..limits.total_text_bytes / limits.text_bytes {
        let mut copy = element.clone();
        copy.id = format!("text-{index}");
        scene.elements.push(copy);
    }
    let bytes = excalidraw::encode(&scene, limits).unwrap();
    assert_eq!(excalidraw::decode(&bytes, limits).unwrap(), scene);
    let mut extra = text();
    extra.id = "extra".into();
    let ElementKind::Text(t) = &mut extra.kind else {
        panic!()
    };
    t.text = "a".into();
    scene.elements.push(extra);
    drawing::validate(&scene, Limits::default()).unwrap();
    assert!(matches!(
        drawing::validate(&scene, limits),
        Err(Error::Limit { .. })
    ));
    scene.elements = vec![element.clone()];
    let ElementKind::Text(t) = &mut scene.elements[0].kind else {
        panic!()
    };
    t.text.push('a');
    excalidraw::encode(&scene, Limits::default()).unwrap();
    assert!(matches!(
        excalidraw::encode(&scene, limits),
        Err(Error::Limit { .. })
    ));

    // Both original text and layout-produced text count toward the total.
    element.id = "label".into();
    let ElementKind::Text(t) = &mut element.kind else {
        panic!()
    };
    t.container_id = Some("boundary-0".into());
    t.wrapped_text = Some(t.text.clone());
    scene.elements = vec![rectangle(0), element];
    assert!(drawing::validate(&scene, limits).is_ok());
    assert!(matches!(
        drawing::validate(
            &scene,
            Limits {
                total_text_bytes: 2 * limits.text_bytes - 1,
                ..limits
            }
        ),
        Err(Error::Limit { .. })
    ));
}

#[test]
fn group_depth_and_geometric_extremes_have_explicit_boundaries() {
    let mut element = rectangle(0);
    element.group_ids = (0..32).map(|i| format!("group-{i}")).collect();
    element.geometry = Geometry {
        x: -1_000_000.,
        y: 1_000_000.,
        width: 75_000.,
        height: 75_000.,
    };
    let mut scene = Scene {
        elements: vec![element],
        ..Scene::default()
    };
    let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        excalidraw::decode(&bytes, Limits::default()).unwrap(),
        scene
    );
    scene.elements[0].group_ids.push("level-33".into());
    drawing::validate(&scene, Limits::default()).unwrap();
    scene.elements[0].group_ids.clear();
    scene.elements[0].geometry.width += 1.;
    assert!(matches!(
        drawing::validate(&scene, Limits::default()),
        Err(Error::Invalid { .. })
    ));
}
