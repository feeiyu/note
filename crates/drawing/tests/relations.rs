use drawing::{
    Document, Element, ElementKind, Geometry, Limits, PointBinding, Scene, Text, TextAlign,
    excalidraw, file_format, geometry, relations, validate,
};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

fn selected(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|id| (*id).into()).collect()
}

fn shape(id: &str, x: f64) -> Element {
    Element::new(
        id,
        Geometry {
            x,
            y: 100.,
            width: 160.,
            height: 100.,
        },
        ElementKind::Rectangle,
    )
}

fn fixture() -> Scene {
    let a = shape("a", 100.);
    let b = shape("b", 500.);
    let text = Element::new(
        "text",
        Geometry {
            x: 0.,
            y: 0.,
            width: 50.,
            height: 25.,
        },
        ElementKind::Text(Text {
            text: "Client".into(),
            font_family: Default::default(),
            font_size: 20.,
            align: TextAlign::Center,
            vertical_align: drawing::VerticalAlign::Middle,
            label_position: None,
            container_id: Some("a".into()),
            wrapped_text: None,
            options: Default::default(),
        }),
    );
    let arrow = Element::new(
        "arrow",
        Geometry {
            x: 260.,
            y: 150.,
            width: 240.,
            height: 0.,
        },
        ElementKind::Arrow {
            points: vec![[0., 0.], [240., 0.]],
            elbow: None,
            heads: Default::default(),
            start_binding: Some(PointBinding {
                element_id: "a".into(),
                anchor: drawing::BindingAnchor::Legacy(drawing::LegacyAnchor {
                    focus: 0.,
                    gap: 5.,
                    fixed_point: None,
                }),
            }),
            end_binding: Some(PointBinding {
                element_id: "b".into(),
                anchor: drawing::BindingAnchor::Legacy(drawing::LegacyAnchor {
                    focus: 0.,
                    gap: 5.,
                    fixed_point: None,
                }),
            }),
        },
    );
    let mut scene = Scene {
        elements: vec![a, text, b, arrow],
        ..Scene::default()
    };
    relations::sync(&mut scene);
    validate(&scene, Limits::default()).unwrap();
    scene
}

#[test]
fn independent_text_targets_roundtrip_follow_edits_and_detach_on_delete() {
    let mut scene = fixture();
    let mut target = scene.elements.remove(1);
    target.id = "a".into();
    let ElementKind::Text(text) = &mut target.kind else {
        panic!()
    };
    text.container_id = None;
    scene.elements[0] = target;
    relations::sync(&mut scene);
    validate(&scene, Limits::default()).unwrap();
    let original = scene.clone();
    let encoded = excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        scene,
        excalidraw::decode(&encoded, Limits::default()).unwrap()
    );
    let edge = [
        scene.elements[0].geometry.x - 4.,
        scene.elements[0].geometry.y + 12.,
    ];
    assert_eq!(
        relations::bind_at(&scene, edge, 10.).unwrap().element_id,
        "a"
    );
    relations::transform(
        &mut scene,
        &selected(&["a"]),
        [0., 0.],
        [1., 1.],
        [40., 30.],
    );
    assert_ne!(
        geometry::outline(&scene.elements[2]),
        geometry::outline(&original.elements[2])
    );
    validate(&scene, Limits::default()).unwrap();
    let mut document = Document::new(original.clone());
    document.commit(scene.clone()).unwrap();
    document.undo();
    assert_eq!(*document.scene(), original);
    relations::remove(&mut scene, &selected(&["a"]));
    let ElementKind::Arrow {
        start_binding,
        end_binding,
        ..
    } = &scene.elements[1].kind
    else {
        panic!()
    };
    assert!(start_binding.is_none());
    assert_eq!(end_binding.as_ref().unwrap().element_id, "b");
    validate(&scene, Limits::default()).unwrap();
    // An owned label must never become a separate target (or create cycles).
    let mut scene = fixture();
    let ElementKind::Arrow { start_binding, .. } = &mut scene.elements[3].kind else {
        panic!()
    };
    start_binding.as_mut().unwrap().element_id = "text".into();
    assert!(validate(&scene, Limits::default()).is_err());
}

#[test]
fn move_resize_rotate_and_undo_keep_owned_text_and_connected_arrows() {
    let mut document = Document::new(fixture());
    let saved = document.snapshot();
    let mut scene = document.scene().clone();
    let old_arrow = geometry::outline(&scene.elements[3]);
    relations::transform(
        &mut scene,
        &selected(&["a"]),
        [0., 0.],
        [1., 1.],
        [40., 20.],
    );
    assert_eq!(
        scene.elements[1].geometry.x,
        saved.scene.elements[1].geometry.x + 40.
    );
    assert_ne!(geometry::outline(&scene.elements[3]), old_arrow);
    assert_eq!(scene.elements[2], saved.scene.elements[2]);
    document.commit(scene).unwrap();
    document.undo();
    assert_eq!(document.scene(), saved.scene.as_ref());
    assert!(!document.is_dirty());
    document.redo();
    let mut scene = document.scene().clone();
    relations::transform(
        &mut scene,
        &selected(&["a"]),
        [140., 120.],
        [2., 1.5],
        [0., 0.],
    );
    relations::rotate(&mut scene, &selected(&["a"]), std::f64::consts::FRAC_PI_2);
    assert_eq!(scene.elements[0].angle, scene.elements[1].angle);
    assert_eq!(scene.elements[0].geometry.width, 320.);
    validate(&scene, Limits::default()).unwrap();
    let encoded = excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        scene,
        excalidraw::decode(&encoded, Limits::default()).unwrap()
    );
}

#[test]
fn deleting_node_removes_owned_label_and_detaches_only_incident_endpoint() {
    let mut scene = fixture();
    let before = geometry::outline(&scene.elements[3]);
    relations::remove(&mut scene, &selected(&["text"]));
    assert_eq!(
        scene
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect::<Vec<_>>(),
        ["b", "arrow"]
    );
    let ElementKind::Arrow {
        start_binding,
        end_binding,
        ..
    } = &scene.elements[1].kind
    else {
        panic!()
    };
    assert!(start_binding.is_none());
    assert_eq!(end_binding.as_ref().unwrap().element_id, "b");
    assert_eq!(geometry::outline(&scene.elements[1]), before);
    validate(&scene, Limits::default()).unwrap();
}

#[test]
fn copying_graph_remaps_ids_groups_and_both_directions_of_bindings() {
    let mut scene = fixture();
    relations::group(&mut scene, &selected(&["a", "b", "arrow"]), "group".into());
    relations::sync(&mut scene);
    let mut next = 0;
    let copied = relations::duplicate(&relations::extract(&scene, &selected(&["text"])), || {
        next += 1;
        format!("copy-{next}")
    });
    assert_eq!(copied.elements.len(), 4);
    assert!(
        copied
            .elements
            .iter()
            .all(|e| !scene.elements.iter().any(|s| s.id == e.id))
    );
    assert!(copied.elements.iter().all(|e| e.group_ids[0] != "group"));
    let bytes = excalidraw::encode(&copied, Limits::default()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        json["elements"][0]["boundElements"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        copied,
        excalidraw::decode(&bytes, Limits::default()).unwrap()
    );
}

#[test]
fn copying_only_arrow_detaches_external_targets_and_node_copy_keeps_label() {
    let scene = fixture();
    let arrow = relations::extract(&scene, &selected(&["arrow"]));
    assert!(matches!(
        &arrow.elements[0].kind,
        ElementKind::Arrow {
            start_binding: None,
            end_binding: None,
            ..
        }
    ));
    validate(&arrow, Limits::default()).unwrap();
    let node = relations::extract(&scene, &selected(&["a"]));
    assert_eq!(node.elements.len(), 2);
    validate(&node, Limits::default()).unwrap();
}

#[test]
fn nested_groups_layer_as_units_and_ungroup_one_level() {
    let mut scene = fixture();
    relations::group(&mut scene, &selected(&["a", "b"]), "inner".into());
    relations::group(&mut scene, &selected(&["a", "arrow"]), "outer".into());
    relations::sync(&mut scene);
    assert_eq!(relations::selection(&scene, &selected(&["b"])).len(), 4);
    validate(&scene, Limits::default()).unwrap();
    relations::ungroup(&mut scene, &selected(&["a"]));
    assert_eq!(relations::selection(&scene, &selected(&["a"])).len(), 3);
    relations::layer(&mut scene, &selected(&["a"]), false);
    assert_eq!(scene.elements[0].id, "a");
    assert_eq!(scene.elements[1].id, "text");
    relations::layer(&mut scene, &selected(&["a"]), true);
    assert_eq!(scene.elements[0].id, "arrow");
    validate(&scene, Limits::default()).unwrap();
}

#[test]
fn rotated_shape_hit_and_binding_respect_actual_geometry() {
    let mut shape = shape("shape", 100.);
    shape.angle = std::f64::consts::FRAC_PI_2;
    let edge = relations::boundary(&shape, [180., 400.], 5.);
    assert!((edge[0] - 180.).abs() < 1e-8);
    assert!((edge[1] - 235.).abs() < 1e-8);
    assert!(geometry::hit(&shape, [180., 230.], 1.));
    assert!(!geometry::hit(&shape, [100., 150.], 1.));
    let bounds = geometry::bounds(&shape);
    assert!((bounds.width - 100.).abs() < 1e-8);
    assert!((bounds.height - 160.).abs() < 1e-8);
}

#[test]
fn imports_repair_relations_but_native_edits_must_remain_consistent() {
    let scene = fixture();
    let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
    let original: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    for field in ["boundElements", "containerId", "startBinding"] {
        let mut value = original.clone();
        match field {
            "boundElements" => value["elements"][0][field] = serde_json::json!([]),
            "containerId" => value["elements"][1][field] = serde_json::json!("b"),
            _ => value["elements"][3][field]["focus"] = serde_json::json!(1.5),
        }
        let restored =
            excalidraw::decode(&serde_json::to_vec(&value).unwrap(), Limits::default()).unwrap();
        validate(&restored, Limits::default()).unwrap();
        if field == "containerId" {
            assert_eq!(restored.elements[2].container_id(), Some("b"));
        }
    }
    let mut invalid = scene.clone();
    invalid.elements[0].group_ids = vec!["g".into(), "g".into()];
    assert!(validate(&invalid, Limits::default()).is_err());
    let mut invalid = scene.clone();
    invalid.elements[1].angle = 0.5;
    assert!(validate(&invalid, Limits::default()).is_err());
}

fn drawing_files(value: &Value) -> [(&'static Path, String); 3] {
    let json = value.to_string();
    let compressed = lz_str::compress_to_base64(&json);
    let markdown = |kind: &str, payload: &str| {
        format!("# Excalidraw Data\n\n## Drawing\n```{kind}\n{payload}\n```\n")
    };
    [
        (Path::new("scene.excalidraw.md"), markdown("json", &json)),
        (
            Path::new("scene.excalidraw.md"),
            markdown("compressed-json", &compressed),
        ),
        (Path::new("scene.excalidraw"), json),
    ]
}

#[test]
fn drawing_files_rebuild_arrow_reverse_references_without_changing_bindings() {
    let limits = Limits::default();
    let mut scene = fixture();
    scene.elements[1].id = "label001".into();
    scene.elements.push(shape("old-target", 800.));
    let bytes = excalidraw::encode(&scene, limits).unwrap();
    let mut value: Value = serde_json::from_slice(&bytes).unwrap();
    value["elements"][0]["boundElements"] = json!([{"type": "text", "id": "label001"}]);
    value["elements"][2]["boundElements"] = json!([
        {"type": "arrow", "id": "arrow"},
        {"type": "arrow", "id": "arrow"},
    ]);
    value["elements"][4]["boundElements"] = json!([
        {"type": "arrow", "id": "arrow"},
        {"type": "arrow", "id": "missing-arrow"},
    ]);

    for (path, source) in drawing_files(&value) {
        let loaded = file_format::decode(path, source.as_bytes(), limits).unwrap();
        assert_eq!(loaded.scene, scene);

        let saved = file_format::encode(path, &loaded.scene, &loaded.container, limits).unwrap();
        let saved = std::str::from_utf8(&saved).unwrap();
        let json = if let Some((_, block)) = saved.split_once("\n## Drawing\n```") {
            let (kind, body) = block.split_once('\n').unwrap();
            let (body, _) = body.split_once("\n```").unwrap();
            if kind == "compressed-json" {
                let payload = body.replace('\n', "");
                String::from_utf16(&lz_str::decompress_from_base64(&payload).unwrap()).unwrap()
            } else {
                body.to_owned()
            }
        } else {
            saved.to_owned()
        };
        // Inspect the serialized lists without repairing them a second time.
        let model = excalidraw::decode_model(json.as_bytes(), limits).unwrap();
        validate(&model, limits).unwrap();
        assert_eq!(excalidraw::decode(json.as_bytes(), limits).unwrap(), scene);
    }
}

#[test]
fn drawing_file_repair_detaches_lost_targets_and_rebuilds_label_references() {
    let limits = Limits::default();
    let bytes = excalidraw::encode(&fixture(), limits).unwrap();
    let original: Value = serde_json::from_slice(&bytes).unwrap();
    let mut value = original.clone();
    value["elements"][0]["boundElements"] = json!([{"type":"arrow","id":"arrow"}]);
    for (path, source) in drawing_files(&value) {
        assert_eq!(
            file_format::decode(path, source.as_bytes(), limits)
                .unwrap()
                .scene,
            fixture()
        );
    }
    value["elements"][3]["startBinding"]["elementId"] = json!("missing-target");
    for (path, source) in drawing_files(&value) {
        let scene = file_format::decode(path, source.as_bytes(), limits)
            .unwrap()
            .scene;
        assert!(matches!(
            scene.elements[3].kind,
            ElementKind::Arrow {
                start_binding: None,
                ..
            }
        ));
    }
    value["elements"][2]["boundElements"][0]["id"] = json!(1);
    for (path, source) in drawing_files(&value) {
        let error = file_format::decode(path, source.as_bytes(), limits)
            .err()
            .unwrap();
        assert!(error.to_string().contains("boundElements"));
    }
}

#[test]
fn moving_a_subgraph_only_reconnects_arrows_crossing_its_boundary() {
    let mut scene = fixture();
    // Preserve the original positions even if the local text engine
    // would lay these labels out differently.
    scene.elements[1].geometry.y += 2.;
    let mut next_id = 0;
    let another = relations::duplicate_with_offset(&scene, [0., 250.], || {
        next_id += 1;
        format!("copy-{next_id}")
    });
    scene.elements.extend(another.elements.clone());
    let label = scene.elements[1].geometry.clone();
    let arrow = scene.elements[3].clone();
    relations::transform(&mut scene, &selected(&["a"]), [0., 0.], [1., 1.], [15., 7.]);
    assert_eq!(scene.elements[1].geometry.y, label.y + 7.);
    assert_ne!(scene.elements[3].geometry, arrow.geometry);
    assert_eq!(&scene.elements[4..], another.elements.as_slice());

    let before = scene.clone();
    if let ElementKind::Text(text) = &mut scene.elements[1].kind {
        text.text = "edited".into();
    }
    relations::sync_after(&before, &mut scene);
    assert_ne!(before.elements[1].geometry.y, scene.elements[1].geometry.y);
    assert_eq!(scene.elements[3], before.elements[3]);
    assert_eq!(&scene.elements[4..], another.elements.as_slice());
    validate(&scene, Limits::default()).unwrap();
}

#[test]
fn independent_arrow_move_detaches_but_whole_graph_move_retains_bindings() {
    let mut scene = fixture();
    relations::transform(
        &mut scene,
        &selected(&["arrow"]),
        [0., 0.],
        [1., 1.],
        [20., 0.],
    );
    assert!(matches!(
        scene.elements[3].kind,
        ElementKind::Arrow {
            start_binding: None,
            end_binding: None,
            ..
        }
    ));
    let mut scene = fixture();
    relations::transform(
        &mut scene,
        &selected(&["a", "b", "arrow"]),
        [0., 0.],
        [1., 1.],
        [20., 0.],
    );
    assert!(matches!(
        scene.elements[3].kind,
        ElementKind::Arrow {
            start_binding: Some(_),
            end_binding: Some(_),
            ..
        }
    ));
    assert_eq!(scene.elements[3].geometry.x, 285.);
}
