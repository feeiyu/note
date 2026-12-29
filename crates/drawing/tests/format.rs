use drawing::{ElementKind, Error, Limits, Scene, TextAlign, excalidraw, validate};
use serde_json::{Value, json};

const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw");

fn fixture() -> Value {
    serde_json::from_slice(FIXTURE).unwrap()
}
fn scene() -> Scene {
    excalidraw::decode(FIXTURE, Limits::default()).unwrap()
}
fn decode(value: &Value) -> Result<Scene, Error> {
    excalidraw::decode(&serde_json::to_vec(value).unwrap(), Limits::default())
}
fn invalid(value: &Value, at: &str) {
    let error = decode(value).unwrap_err();
    assert!(matches!(error, Error::Invalid { .. }), "{error}");
    assert!(error.to_string().contains(at), "{error}");
}
fn unsupported(value: &Value, at: &str) {
    let error = decode(value).unwrap_err();
    assert!(matches!(error, Error::Unsupported { .. }), "{error}");
    assert!(error.to_string().contains(at), "{error}");
}

#[test]
fn six_native_types_and_lossless_model_roundtrip() {
    let scene = scene();
    assert_eq!(scene.elements.len(), 6);
    assert!(matches!(scene.elements[0].kind, ElementKind::Rectangle));
    assert!(matches!(scene.elements[1].kind, ElementKind::Ellipse));
    assert!(matches!(scene.elements[2].kind, ElementKind::Diamond));
    let ElementKind::Text(text) = &scene.elements[3].kind else {
        panic!()
    };
    assert_eq!(text.text, "Note 架构\nClient → Worker");
    assert_eq!(text.align, TextAlign::Left);
    assert!(matches!(scene.elements[4].kind, ElementKind::Line { .. }));
    assert!(matches!(scene.elements[5].kind, ElementKind::Arrow { .. }));
    let encoded = excalidraw::encode(&scene, Limits::default()).unwrap();
    let restored = excalidraw::decode(&encoded, Limits::default()).unwrap();
    assert_eq!(scene, restored);
    assert_eq!(
        encoded,
        excalidraw::encode(&restored, Limits::default()).unwrap()
    );
}

#[test]
fn empty_scene_and_unassigned_indices_roundtrip() {
    for scene in [Scene::default(), {
        let mut scene = scene();
        for element in &mut scene.elements {
            element.metadata.index = None;
        }
        scene
    }] {
        let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
        assert_eq!(
            excalidraw::decode(&bytes, Limits::default()).unwrap(),
            scene
        );
    }
}

#[test]
fn native_fractional_coordinates_roundtrip_without_one_ulp_drift() {
    // Real XWayland pointer coordinates exposed serde_json's approximate default
    // float parsing. Geometry must survive JSON exchange, not merely look close.
    for coordinate in [
        969.0191650390625_f64,
        -969.0191650390625,
        0.10000000000000002,
    ] {
        let mut original = scene();
        original.elements[0].geometry.x = coordinate;
        for _ in 0..3 {
            let bytes = excalidraw::encode(&original, Limits::default()).unwrap();
            let restored = excalidraw::decode(&bytes, Limits::default()).unwrap();
            assert_eq!(
                restored.elements[0].geometry.x.to_bits(),
                coordinate.to_bits()
            );
            assert_eq!(restored, original);
            original = restored;
        }
    }
}

#[test]
fn optional_fields_and_official_export_settings_are_normalized() {
    let mut value = fixture();
    value["appState"]["gridSize"] = json!(20);
    value["appState"]["gridStep"] = json!(5);
    value["appState"]["gridModeEnabled"] = json!(false);
    for element in value["elements"].as_array_mut().unwrap() {
        let element = element.as_object_mut().unwrap();
        element.remove("index");
        element.remove("lastCommittedPoint");
        element.insert("boundElements".into(), Value::Null);
    }
    let scene = decode(&value).unwrap();
    assert_eq!(scene.settings.grid_size, Some(20));
    assert_eq!(scene.settings.grid_step, Some(5));
    assert_eq!(scene.settings.grid_mode_enabled, Some(false));
    let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        scene,
        excalidraw::decode(&bytes, Limits::default()).unwrap()
    );
}

#[test]
fn current_official_exports_normalize_only_inert_fields_and_preserve_creation_time() {
    // Fields observed in a native -> excalidraw.com -> native round trip.
    let mut value = fixture();
    value["appState"]["lockedMultiSelections"] = json!({});
    for element in value["elements"].as_array_mut().unwrap() {
        element["created"] = Value::Null;
    }
    value["elements"][0]["created"] = json!(1_700_000_000_123_u64);
    value["elements"][1]["arc"] = Value::Null;
    value["elements"][3]["labelPosition"] = Value::Null;
    value["elements"][3]["baseFontSize"] = Value::Null;
    value["elements"][4]["polygon"] = json!(false);
    let scene = decode(&value).unwrap();
    let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
    let encoded: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        encoded["elements"][0]["created"],
        value["elements"][0]["created"]
    );
    assert_eq!(
        scene,
        excalidraw::decode(&bytes, Limits::default()).unwrap()
    );

    value["appState"]["lockedMultiSelections"] = json!({"selection": ["basic-rectangle"]});
    assert_eq!(
        decode(&value).unwrap().extra_app_state["lockedMultiSelections"],
        value["appState"]["lockedMultiSelections"]
    );
    value["appState"]["lockedMultiSelections"] = json!({});
    let mut unsupported_scene = value.clone();
    unsupported_scene["elements"][1]["arc"] = json!({"startAngle": 0, "endAngle": 1});
    unsupported(&unsupported_scene, "arc");
    unsupported_scene["elements"][1]["arc"] = Value::Null;
    unsupported_scene["elements"][3]["baseFontSize"] = json!(20);
    let restored = decode(&unsupported_scene).unwrap();
    assert!(
        matches!(&restored.elements[3].kind, ElementKind::Text(t) if t.options.base_font_size == Some(20.))
    );
    for created in [
        json!(-1),
        json!(1.5),
        json!("now"),
        json!(9_007_199_254_740_992_u64),
    ] {
        value["elements"][0]["created"] = created;
        invalid(&value, "created");
    }
}

#[test]
fn horizontal_vertical_and_negative_direction_lines_are_valid() {
    for end in [[160.0f64, 0.0f64], [0.0, -80.0], [-160.0, -80.0]] {
        let mut scene = scene();
        for element in &mut scene.elements[4..] {
            element.geometry.width = end[0].abs();
            element.geometry.height = end[1].abs();
            match &mut element.kind {
                ElementKind::Line { points, .. } | ElementKind::Arrow { points, .. } => {
                    *points = vec![[0., 0.], end]
                }
                _ => panic!(),
            }
        }
        let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
        assert_eq!(
            scene,
            excalidraw::decode(&bytes, Limits::default()).unwrap()
        );
    }
}

#[test]
fn malformed_json_utf8_deep_nesting_and_wrong_root_are_errors() {
    for bytes in [
        b"not json".as_slice(),
        b"{}\0",
        b"\xff",
        b"{} {}",
        format!("{}0{}", "[".repeat(150), "]".repeat(150)).as_bytes(),
    ] {
        assert!(matches!(
            excalidraw::decode(bytes, Limits::default()),
            Err(Error::Json(_))
        ));
    }
    assert!(matches!(
        excalidraw::decode(b"[]", Limits::default()),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn duplicate_json_keys_at_any_depth_are_rejected() {
    for bytes in [
        br#"{"elements":[],"elements":[]}"#.as_slice(),
        br#"{"elements":[{"id":"first","id":"second"}]}"#,
        br#"{"appState":{"gridSize":null,"gridSize":20}}"#,
    ] {
        let error = excalidraw::decode(bytes, Limits::default()).unwrap_err();
        assert!(matches!(error, Error::Json(_)));
        assert!(error.to_string().contains("duplicate key"), "{error}");
    }
}

#[test]
fn envelope_missing_wrong_and_future_fields_do_not_become_empty_scenes() {
    for field in ["type", "elements"] {
        let mut value = fixture();
        value.as_object_mut().unwrap().remove(field);
        invalid(&value, field);
    }
    for (field, content) in [("type", json!("excalidrawlib")), ("version", json!(3))] {
        let mut value = fixture();
        value[field] = content;
        unsupported(&value, field);
    }
    let mut value = fixture();
    value["files"] = json!({"image": {}});
    assert_eq!(decode(&value).unwrap().files["image"], json!({}));
    value = fixture();
    value["elements"] = Value::Null;
    invalid(&value, "elements");
    value = fixture();
    value["appState"]["newFeature"] = json!(false);
    assert_eq!(decode(&value).unwrap().extra_app_state["newFeature"], false);
    value = fixture();
    value["appState"]["gridModeEnabled"] = json!(true);
    assert_eq!(
        decode(&value).unwrap().settings.grid_mode_enabled,
        Some(true)
    );
    value = fixture();
    value["appState"]["gridSize"] = json!(0);
    assert_eq!(decode(&value).unwrap().settings.grid_size, None);
}

#[test]
fn unknown_types_fields_and_unsupported_styles_fail_closed() {
    for (field, content) in [
        ("type", json!("future-element")),
        ("isDeleted", json!(true)),
        ("strokeColor", json!("var(--color)")),
    ] {
        let mut value = fixture();
        value["elements"][0][field] = content;
        unsupported(&value, field);
    }
}

#[test]
fn missing_fields_and_type_mismatches_identify_the_element() {
    for field in ["id", "type", "width"] {
        let mut value = fixture();
        value["elements"][1].as_object_mut().unwrap().remove(field);
        invalid(&value, &format!("elements[1].{field}"));
    }
    for (field, content) in [
        ("width", json!("100")),
        ("seed", json!(-1)),
        ("version", json!(1.5)),
        ("opacity", json!("100")),
    ] {
        let mut value = fixture();
        value["elements"][0][field] = content;
        invalid(&value, field);
    }
}

#[test]
fn duplicate_ids_are_rejected_but_missing_targets_are_detached() {
    let mut value = fixture();
    value["elements"][1]["id"] = value["elements"][0]["id"].clone();
    invalid(&value, "elements[1].id");
    for (element, field, content) in [
        (
            0,
            "boundElements",
            json!([{"id": "missing", "type": "arrow"}]),
        ),
        (0, "frameId", json!("missing")),
        (3, "containerId", json!("missing")),
        (
            5,
            "startBinding",
            json!({"elementId": "missing", "focus": 0, "gap": 1}),
        ),
        (
            5,
            "endBinding",
            json!({"elementId": "missing", "focus": 0, "gap": 1}),
        ),
    ] {
        let mut value = fixture();
        value["elements"][element][field] = content;
        let restored = decode(&value).unwrap();
        let saved = excalidraw::encode(&restored, Limits::default()).unwrap();
        assert!(!String::from_utf8_lossy(&saved).contains("missing"));
        assert_eq!(restored.elements.len(), 6);
    }
}

#[test]
fn valid_forward_bindings_are_authoritative() {
    for (element, field, content) in [
        (
            0,
            "boundElements",
            json!([{"id": "basic-arrow", "type": "arrow"}]),
        ),
        (3, "containerId", json!("basic-rectangle")),
        (
            5,
            "startBinding",
            json!({"elementId": "basic-rectangle", "focus": 0, "gap": 1}),
        ),
    ] {
        let mut value = fixture();
        value["elements"][element][field] = content;
        let scene = decode(&value).unwrap();
        let saved: Value =
            serde_json::from_slice(&excalidraw::encode(&scene, Limits::default()).unwrap())
                .unwrap();
        assert_eq!(
            saved["elements"][0]["boundElements"]
                .as_array()
                .unwrap()
                .len(),
            usize::from(field != "boundElements")
        );
    }
}

#[test]
fn invalid_numeric_geometry_and_metadata_are_rejected_on_input_and_output() {
    for (field, content) in [
        ("x", json!(1_000_001)),
        ("seed", json!(4294967296u64)),
        ("versionNonce", json!(4294967296u64)),
        ("updated", json!(9007199254740992u64)),
    ] {
        let mut value = fixture();
        value["elements"][0][field] = content;
        invalid(&value, field);
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1_000_001.0] {
        let mut scene = scene();
        scene.elements[0].geometry.x = value;
        assert!(matches!(
            excalidraw::encode(&scene, Limits::default()),
            Err(Error::Invalid { .. })
        ));
    }
}

#[test]
fn linear_points_are_normalized_but_malformed_vertices_fail() {
    for points in [json!([[1, 0], [160, 80]]), json!([[0, 0], [160, 81]])] {
        let mut value = fixture();
        value["elements"][4]["points"] = points;
        let scene = decode(&value).unwrap();
        let line = &scene.elements[4];
        assert_eq!(line.points().unwrap()[0], [0., 0.]);
        assert_eq!(
            line.geometry.height,
            drawing::linear::point_bounds(line.points().unwrap()).height
        );
    }
    for points in [json!([]), json!([[0, 0]])] {
        let mut value = fixture();
        value["elements"][4]["points"] = points;
        let scene = decode(&value).unwrap();
        assert_eq!(scene.elements[4].points().unwrap(), [[0., 0.], [160., 80.]]);
    }
    let mut value = fixture();
    value["elements"][4]["points"] = json!([[0, 0], [160]]);
    invalid(&value, "points");
    value = fixture();
    value["elements"][5]["endArrowhead"] = json!("unknown-head");
    let saved = excalidraw::encode(&decode(&value).unwrap(), Limits::default()).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&saved).unwrap()["elements"][5]["endArrowhead"],
        "unknown-head"
    );
}

#[test]
fn fixed_width_text_keeps_its_width_and_soft_wraps() {
    let mut value = fixture();
    let label = &mut value["elements"][3];
    label["autoResize"] = json!(false);
    label["width"] = json!(123.);
    label["originalText"] = json!("one two");
    label["text"] = json!("one\ntwo");
    let scene = decode(&value).unwrap();
    let label = &scene.elements[3];
    let ElementKind::Text(text) = &label.kind else {
        panic!()
    };
    assert!(!text.options.auto_resize);
    assert_eq!(text.text, "one two");
    assert_eq!(text.displayed(), "one\ntwo");
    assert_eq!(label.geometry.width, 123.);
    let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        excalidraw::decode(&bytes, Limits::default()).unwrap(),
        scene
    );
}

#[test]
fn text_preserves_fonts_and_wrapping_and_normalizes_input() {
    for (field, content) in [
        ("fontFamily", json!(999)),
        ("originalText", json!("different")),
    ] {
        let mut value = fixture();
        value["elements"][3][field] = content;
        let scene = decode(&value).unwrap();
        let saved: Value =
            serde_json::from_slice(&excalidraw::encode(&scene, Limits::default()).unwrap())
                .unwrap();
        assert_eq!(saved["elements"][3][field], value["elements"][3][field]);
    }
    for text in ["", " \n ", "abc\tdef", "abc\r\ndef"] {
        let mut value = fixture();
        value["elements"][3]["text"] = json!(text);
        value["elements"][3]["originalText"] = json!(text);
        if text.is_empty() {
            assert_eq!(decode(&value).unwrap().elements.len(), 5);
        } else {
            let scene = decode(&value).unwrap();
            assert!(
                matches!(&scene.elements[3].kind, ElementKind::Text(t) if t.text == drawing::Text::normalize_input(text))
            );
        }
    }
    for align in [TextAlign::Left, TextAlign::Center, TextAlign::Right] {
        let mut scene = scene();
        let ElementKind::Text(text) = &mut scene.elements[3].kind else {
            panic!()
        };
        text.align = align;
        text.text = "中文 🦀\nsecond line".into();
        let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
        assert_eq!(
            scene,
            excalidraw::decode(&bytes, Limits::default()).unwrap()
        );
    }
}

#[test]
fn legacy_committed_points_are_metadata_not_geometry_and_survive_exports() {
    use drawing::file_format::{self, Container};
    use std::path::Path;
    let limits = Limits::default();
    for index in [4, 5] {
        let mut value = fixture();
        let marker = json!([510.69444444444457, -2.6041666666666288]);
        value["elements"][index]["lastCommittedPoint"] = marker.clone();
        let original_points: Vec<[f64; 2]> =
            serde_json::from_value(value["elements"][index]["points"].clone()).unwrap();
        let bytes = serde_json::to_vec(&value).unwrap();
        let model = excalidraw::decode_model(&bytes, limits).unwrap();
        let encoded: Value =
            serde_json::from_slice(&excalidraw::encode_model(&model, limits).unwrap()).unwrap();
        assert_eq!(encoded["elements"][index]["lastCommittedPoint"], marker);
        let mut scene = decode(&value).unwrap();
        scene.elements[index].geometry.x += 10.;
        for path in ["legacy.excalidraw", "legacy.excalidraw.md"] {
            let path = Path::new(path);
            let saved = file_format::encode(path, &scene, &Container::Json, limits).unwrap();
            let loaded = file_format::decode(path, &saved, limits).unwrap();
            assert_eq!(
                loaded.scene.elements[index].metadata.last_committed_point,
                scene.elements[index].metadata.last_committed_point,
            );
            let exported: Value =
                serde_json::from_slice(&excalidraw::encode(&loaded.scene, limits).unwrap())
                    .unwrap();
            assert_eq!(exported["elements"][index]["lastCommittedPoint"], marker);
            let saved_points: Vec<[f64; 2]> =
                serde_json::from_value(exported["elements"][index]["points"].clone()).unwrap();
            assert_eq!(saved_points, original_points);
        }
        for invalid_point in [
            json!([]),
            json!([1]),
            json!([1, 2, 3]),
            json!(true),
            json!(["1", 2]),
        ] {
            value["elements"][index]["lastCommittedPoint"] = invalid_point;
            invalid(&value, "lastCommittedPoint");
        }
        scene.elements[index].metadata.last_committed_point = Some([f64::NAN, 0.]);
        assert!(excalidraw::encode_model(&scene, limits).is_err());
    }
    let mut value = fixture();
    value["elements"][0]["lastCommittedPoint"] = json!([1, 2]);
    assert_eq!(
        decode(&value).unwrap().elements[0].attributes.extra_fields["lastCommittedPoint"],
        json!([1, 2])
    );
}

#[test]
fn font_identity_and_family_specific_line_height_round_trip() {
    for (id, family, height) in [
        (2, drawing::FontFamily::Helvetica, 1.25),
        (3, drawing::FontFamily::Cascadia, 1.2),
        (5, drawing::FontFamily::Excalifont, 1.25),
    ] {
        let mut value = fixture();
        value["elements"][3]["fontFamily"] = json!(id);
        value["elements"][3]["lineHeight"] = json!(height);
        let scene = decode(&value).unwrap();
        let ElementKind::Text(text) = &scene.elements[3].kind else {
            panic!()
        };
        assert_eq!(text.font_family, family);
        let encoded = excalidraw::encode(&scene, Limits::default()).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(saved["elements"][3]["fontFamily"], id);
        assert_eq!(saved["elements"][3]["lineHeight"], height);
        assert_eq!(
            excalidraw::decode(&encoded, Limits::default()).unwrap(),
            scene
        );
        for spacing in [1.15, 1.5, 2.] {
            value["elements"][3]["lineHeight"] = json!(spacing);
            let scene = decode(&value).unwrap();
            let ElementKind::Text(text) = &scene.elements[3].kind else {
                panic!()
            };
            assert_eq!(text.line_height(), spacing);
            let encoded = excalidraw::encode(&scene, Limits::default()).unwrap();
            let saved: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(saved["elements"][3]["lineHeight"], spacing);
            assert_eq!(
                excalidraw::decode(&encoded, Limits::default()).unwrap(),
                scene
            );
        }
        for spacing in [0., -1., 1e100] {
            value["elements"][3]["lineHeight"] = json!(spacing);
            let scene = decode(&value).unwrap();
            assert!(
                matches!(&scene.elements[3].kind,ElementKind::Text(t) if t.line_height()==family.line_height())
            );
        }
    }
}

#[test]
fn invalid_or_mixed_indices_are_cleared_without_changing_array_order() {
    for index in ["", "a", "a!", "a00", "A00000000000000000000000000", "a1"] {
        let mut value = fixture();
        value["elements"][0]["index"] = json!(index);
        let scene = decode(&value).unwrap();
        assert!(scene.elements.iter().all(|e| e.metadata.index.is_none()));
        assert_eq!(scene.elements[0].id, "basic-rectangle");
    }
    let mut value = fixture();
    value["elements"][0]["index"] = Value::Null;
    assert!(
        decode(&value)
            .unwrap()
            .elements
            .iter()
            .all(|e| e.metadata.index.is_none())
    );
    value = fixture();
    value["elements"][0]["index"] = json!("a0V");
    assert!(decode(&value).is_ok());
}

#[test]
fn all_resource_budgets_apply_to_decode_and_encode() {
    for limits in [
        Limits {
            file_bytes: FIXTURE.len() - 1,
            ..Limits::default()
        },
        Limits {
            elements: 5,
            ..Limits::default()
        },
        Limits {
            text_bytes: 4,
            ..Limits::default()
        },
        Limits {
            total_text_bytes: 4,
            ..Limits::default()
        },
    ] {
        assert!(matches!(
            excalidraw::decode(FIXTURE, limits),
            Err(Error::Limit { .. })
        ));
    }
    for limits in [
        Limits {
            file_bytes: 50,
            ..Limits::default()
        },
        Limits {
            elements: 5,
            ..Limits::default()
        },
        Limits {
            text_bytes: 4,
            ..Limits::default()
        },
        Limits {
            total_text_bytes: 4,
            ..Limits::default()
        },
    ] {
        assert!(matches!(
            excalidraw::encode(&scene(), limits),
            Err(Error::Limit { .. })
        ));
    }
    let bytes = excalidraw::encode(&scene(), Limits::default()).unwrap();
    assert!(
        excalidraw::encode(
            &scene(),
            Limits {
                file_bytes: bytes.len(),
                ..Limits::default()
            }
        )
        .is_ok()
    );
    assert!(matches!(
        excalidraw::encode(
            &scene(),
            Limits {
                file_bytes: bytes.len() - 1,
                ..Limits::default()
            }
        ),
        Err(Error::Limit { .. })
    ));
    assert!(
        excalidraw::decode(
            FIXTURE,
            Limits {
                file_bytes: FIXTURE.len(),
                ..Limits::default()
            }
        )
        .is_ok()
    );
}

#[test]
fn explicit_text_budget_covers_multiple_elements_and_long_ids_are_accepted() {
    let mut scene = scene();
    let text_len = match &scene.elements[3].kind {
        ElementKind::Text(text) => text.text.len(),
        _ => panic!(),
    };
    let mut second = scene.elements[3].clone();
    second.id = "another-text".into();
    second.metadata.index = Some("a6".into());
    scene.elements.push(second);
    let limits = Limits {
        total_text_bytes: text_len,
        ..Limits::default()
    };
    assert!(matches!(validate(&scene, limits), Err(Error::Limit { .. })));
    scene.elements[0].id = "a".repeat(129);
    validate(&scene, Limits::default()).unwrap();
}
