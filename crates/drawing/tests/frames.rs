use drawing::{
    Document, Element, ElementKind, Geometry, Limits, Scene, excalidraw, frames, persistence,
    relations,
};
use std::collections::HashSet;

fn bounds(x: f64, y: f64, width: f64, height: f64) -> Geometry {
    Geometry {
        x,
        y,
        width,
        height,
    }
}

fn rect(id: &str, x: f64) -> Element {
    Element::new(id, bounds(x, 20., 30., 30.), ElementKind::Rectangle)
}

fn element<'a>(scene: &'a Scene, id: &str) -> &'a Element {
    scene.elements.iter().find(|e| e.id == id).unwrap()
}

fn members<'a>(scene: &'a Scene, frame: &'a str) -> Vec<&'a str> {
    frames::children(scene, frame)
        .map(|e| e.id.as_str())
        .collect()
}

#[test]
fn a_frame_claims_complete_unowned_units_including_bound_labels() {
    let mut label = excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap()
    .elements
    .remove(3);
    let ElementKind::Text(text) = &mut label.kind else {
        unreachable!()
    };
    text.container_id = Some("inside".into());
    label.id = "label".into();
    label.metadata.index = None;
    let mut left = rect("left-of-group", 10.);
    let mut right = rect("right-of-group", 90.);
    left.group_ids.push("group".into());
    right.group_ids.push("group".into());
    let mut scene = Scene {
        elements: vec![
            rect("inside", 20.),
            label,
            rect("overlap", 95.),
            left,
            right,
            rect("other-child", 50.),
            frames::new("other".into(), bounds(45., 10., 50., 50.)),
            frames::new("new".into(), bounds(0., 0., 100., 100.)),
        ],
        ..Scene::default()
    };
    frames::set_members(
        &mut scene,
        &HashSet::from(["other-child".into()]),
        Some("other"),
    );
    relations::sync(&mut scene);
    frames::capture(&mut scene, "new");
    assert_eq!(members(&scene, "new"), ["inside", "label"]);
    assert_eq!(members(&scene, "other"), ["other-child"]);
    assert_eq!(element(&scene, "overlap").frame_id(), None);
    assert_eq!(element(&scene, "left-of-group").frame_id(), None);
    assert_eq!(element(&scene, "right-of-group").frame_id(), None);
    drawing::validate(&scene, Limits::default()).unwrap();

    let copied = relations::extract(&scene, &HashSet::from(["new".into()]));
    assert_eq!(copied.elements.len(), 3);
    let encoded = excalidraw::encode_clipboard(&copied, Limits::default()).unwrap();
    let copied = excalidraw::decode_clipboard(&encoded, Limits::default()).unwrap();
    let mut counter = 0;
    let duplicated = relations::duplicate(&copied, || {
        counter += 1;
        format!("duplicate-{counter}")
    });
    let new = duplicated.elements.iter().find(|e| e.is_frame()).unwrap();
    assert_ne!(new.id, "new");
    assert_eq!(members(&duplicated, &new.id).len(), 2);
    assert_eq!(new.geometry.x, 20.);
    drawing::validate(&duplicated, Limits::default()).unwrap();

    let single = relations::extract(&scene, &HashSet::from(["inside".into()]));
    assert_eq!(single.elements.len(), 2);
    assert!(single.elements.iter().all(|e| e.frame_id().is_none()));

    let selected = HashSet::from(["new".into()]);
    let cut = relations::extract_for_cut(&scene, &selected);
    assert_eq!(cut.elements.len(), 1);
    assert_eq!(cut.elements[0].id, "new");
    let mut expected = scene.elements.clone();
    expected.retain(|e| e.id != "new");
    for element in &mut expected {
        if element.frame_id() == Some("new") {
            element.attributes.frame_id = None;
        }
    }
    relations::remove(&mut scene, &selected);
    assert_eq!(scene.elements, expected);
    drawing::validate(&scene, Limits::default()).unwrap();
}

#[test]
fn move_carries_members_resize_changes_membership_and_order_is_local() {
    let mut scene = Scene {
        elements: vec![
            rect("child", 40.),
            rect("also-inside", 60.),
            frames::new("frame".into(), bounds(0., 0., 100., 100.)),
            rect("outside", 260.),
        ],
        ..Scene::default()
    };
    frames::capture(&mut scene, "frame");
    let mut document = Document::new(scene);
    let frame = HashSet::from(["frame".into()]);
    let mut scene = document.scene().clone();
    relations::transform(&mut scene, &frame, [0., 0.], [1., 1.], [200., 0.]);
    frames::reconcile(document.scene(), &mut scene);
    assert_eq!(element(&scene, "child").geometry.x, 240.);
    assert_eq!(element(&scene, "outside").frame_id(), None);
    assert_eq!(members(&scene, "frame"), ["child", "also-inside"]);
    document.commit(scene).unwrap();

    let mut scene = document.scene().clone();
    relations::transform(&mut scene, &frame, [300., 0.], [0.52, 1.], [0., 0.]);
    frames::reconcile(document.scene(), &mut scene);
    // x=248 is now the left edge; the first child is clipped, not resized.
    assert_eq!(
        element(&scene, "child").geometry,
        bounds(240., 20., 30., 30.)
    );
    assert_eq!(
        members(&scene, "frame"),
        ["child", "also-inside", "outside"]
    );
    assert!(relations::target_at(&scene, [242., 30.], 5.).is_none());
    document.commit(scene).unwrap();
    assert_eq!(element(document.scene(), "outside").metadata.version, 2);

    let mut scene = document.scene().clone();
    relations::layer(&mut scene, &HashSet::from(["child".into()]), true);
    assert_eq!(
        members(&scene, "frame"),
        ["also-inside", "outside", "child"]
    );
    assert_eq!(scene.elements.last().unwrap().id, "frame");
    relations::transform(
        &mut scene,
        &HashSet::from(["child".into()]),
        [0., 0.],
        [1., 1.],
        [100., 0.],
    );
    frames::reconcile(document.scene(), &mut scene);
    assert_eq!(element(&scene, "child").frame_id(), None);
    document.commit(scene).unwrap();
    document.undo();
    assert_eq!(element(document.scene(), "child").frame_id(), Some("frame"));
    document.redo();
    assert_eq!(element(document.scene(), "child").frame_id(), None);
}

#[test]
fn both_file_formats_keep_frame_identity_and_reject_invalid_parentage() {
    let mut scene = Scene {
        elements: vec![
            rect("child", 10.),
            frames::new("stable-id".into(), bounds(0., 0., 100., 100.)),
        ],
        ..Scene::default()
    };
    frames::capture(&mut scene, "stable-id");
    scene.elements[1].kind = ElementKind::Frame {
        name: Some("标题 📌".into()),
    };
    let dir = tempfile::tempdir().unwrap();
    for filename in ["drawing.excalidraw", "drawing.excalidraw.md"] {
        let path = dir.path().join(filename);
        persistence::save(&scene, &path, Limits::default()).unwrap();
        assert_eq!(persistence::read(&path, Limits::default()).unwrap(), scene);
    }
    let mut malformed = scene.clone();
    malformed.elements[0].attributes.frame_id = Some("child".into());
    assert!(drawing::validate(&malformed, Limits::default()).is_err());
    malformed = scene.clone();
    malformed.elements[1].attributes.frame_id = Some("stable-id".into());
    assert!(drawing::validate(&malformed, Limits::default()).is_err());
    malformed = scene.clone();
    malformed.elements[1].angle = 0.5;
    assert!(drawing::validate(&malformed, Limits::default()).is_err());
}
