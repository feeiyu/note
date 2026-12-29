use drawing::{Element, ElementKind, Error, Geometry, Limits, Scene, excalidraw, file_format};
use serde_json::{Value, json};
use std::path::Path;

fn base() -> Value {
    let scene = Scene {
        elements: vec![Element::new(
            "element",
            Geometry {
                x: 10.,
                y: 20.,
                width: 100.,
                height: 80.,
            },
            ElementKind::Rectangle,
        )],
        ..Scene::default()
    };
    serde_json::from_slice(&excalidraw::encode(&scene, Limits::default()).unwrap()).unwrap()
}

fn assert_fields_preserved(before: &Value, after: &Value) {
    match (before, after) {
        (Value::Object(before), Value::Object(after)) => {
            for (key, value) in before {
                assert!(after.contains_key(key), "lost field {key}");
                assert_fields_preserved(value, &after[key]);
            }
        }
        (Value::Array(before), Value::Array(after)) => {
            assert_eq!(before.len(), after.len());
            for (a, b) in before.iter().zip(after) {
                assert_fields_preserved(a, b);
            }
        }
        (Value::Number(a), Value::Number(b)) => assert_eq!(a.as_f64(), b.as_f64()),
        _ => assert_eq!(before, after),
    }
}

fn roundtrip(value: &Value) -> Scene {
    let limits = Limits::default();
    let bytes = serde_json::to_vec(value).unwrap();
    let scene = excalidraw::decode_model(&bytes, limits).unwrap();
    let encoded = excalidraw::encode_model(&scene, limits).unwrap();
    assert_fields_preserved(value, &serde_json::from_slice(&encoded).unwrap());
    assert_eq!(scene, excalidraw::decode_model(&encoded, limits).unwrap());
    scene
}

fn editor_roundtrip(value: &Value) {
    let limits = Limits::default();
    let scene = excalidraw::decode(&serde_json::to_vec(value).unwrap(), limits).unwrap();
    let saved = excalidraw::encode(&scene, limits).unwrap();
    assert_fields_preserved(value, &serde_json::from_slice(&saved).unwrap());
    assert_eq!(scene, excalidraw::decode(&saved, limits).unwrap());
}

fn editor_rejects(value: &Value) {
    let bytes = serde_json::to_vec(value).unwrap();
    assert!(matches!(
        excalidraw::decode(&bytes, Limits::default()),
        Err(Error::Unsupported { .. })
    ));
    assert!(file_format::decode(Path::new("scene.excalidraw"), &bytes, Limits::default()).is_err());
    let markdown = format!(
        "# Excalidraw Data\n\n## Drawing\n```json\n{}\n```\n",
        String::from_utf8(bytes).unwrap()
    );
    assert!(
        file_format::decode(
            Path::new("scene.excalidraw.md"),
            markdown.as_bytes(),
            Limits::default()
        )
        .is_err()
    );
}

#[test]
fn every_new_element_variant_roundtrips_and_respects_editor_capabilities() {
    let cases = [
        json!({"type": "selection"}),
        json!({"type": "stickynote", "baseHeight": 120.}),
        json!({"type": "frame", "name": "Frame"}),
        json!({"type": "magicframe", "name": null}),
        json!({"type": "iframe", "customData": {"generationData": {"status": "done", "html": "<h1>preserved, not executed</h1>"}}}),
        json!({"type": "embeddable", "link": "https://example.com"}),
        json!({"type": "image", "fileId": "asset", "status": "pending", "scale": [-1., 1.],
            "crop": {"x": 1., "y": 2., "width": 40., "height": 50., "naturalWidth": 100., "naturalHeight": 200.}}),
    ];
    for (index, fields) in cases.into_iter().enumerate() {
        let mut value = base();
        value["elements"][0]
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let scene = roundtrip(&value);
        assert!(matches!(
            (&scene.elements[0].kind, index),
            (ElementKind::Selection, 0)
                | (ElementKind::StickyNote { .. }, 1)
                | (ElementKind::Frame { .. }, 2)
                | (ElementKind::MagicFrame { .. }, 3)
                | (ElementKind::Iframe, 4)
                | (ElementKind::Embeddable, 5)
                | (ElementKind::Image(_), 6)
        ));
        if matches!(scene.elements[0].kind, ElementKind::Selection) {
            assert!(
                excalidraw::decode(&serde_json::to_vec(&value).unwrap(), Limits::default())
                    .unwrap()
                    .elements
                    .is_empty()
            );
        } else {
            editor_roundtrip(&value);
        }
    }
}

#[test]
fn web_embeds_are_inert_link_data_across_native_markdown_and_clipboard_io() {
    let limits = Limits::default();
    for link in [
        Value::Null,
        json!("https://youtu.be/clip?t=42"),
        json!("http://example.org/foo"),
    ] {
        let mut value = base();
        let element = &mut value["elements"][0];
        element["type"] = json!("embeddable");
        element["roundness"] = json!({"type":3});
        element["link"] = link.clone();
        let bytes = serde_json::to_vec(&value).unwrap();
        let scene = excalidraw::decode(&bytes, limits).unwrap();
        let card = &scene.elements[0];
        assert!(card.is_bindable());
        assert!(drawing::geometry::hit_with_interior(
            card,
            drawing::geometry::center(card),
            1.,
            false
        ));
        for path in ["scene.excalidraw", "scene.excalidraw.md"] {
            let path = Path::new(path);
            let bytes = file_format::encode(path, &scene, &Default::default(), limits).unwrap();
            assert_eq!(
                file_format::decode(path, &bytes, limits).unwrap().scene,
                scene
            );
        }
        let bytes = excalidraw::encode_clipboard(&scene, limits).unwrap();
        let payload: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["elements"][0]["type"], "embeddable");
        assert_eq!(payload["elements"][0]["link"], link);
        assert_eq!(
            excalidraw::decode_clipboard(&bytes, limits)
                .unwrap()
                .elements,
            scene.elements
        );
    }
}

#[test]
fn web_embeds_do_not_grant_html_or_non_web_protocol_capabilities() {
    for link in [
        "mailto:reader@example.org",
        "javascript:alert(1)",
        "data:text/html,hi",
        "file:///etc/passwd",
        "https://user@example.org",
        "https://example.com/\n",
        "https:example.org",
        "http:///example.org",
        "https://example.org\\@other.org",
    ] {
        let mut value = base();
        value["elements"][0]["type"] = json!("embeddable");
        value["elements"][0]["link"] = json!(link);
        let bytes = serde_json::to_vec(&value).unwrap();
        editor_roundtrip(&value);
        let scene = excalidraw::decode_clipboard(&bytes, Limits::default()).unwrap();
        assert_eq!(scene.elements[0].attributes.link.as_deref(), Some(link));
        assert!(drawing::links::web_url(link).is_err());
    }
    let mut value = base();
    value["elements"][0]["type"] = json!("embeddable");
    value["elements"][0]["customData"] = json!({"html":"<script>bad()</script>"});
    editor_roundtrip(&value);
}

#[test]
fn common_features_and_container_data_are_not_replaced_with_native_defaults() {
    for (field, content) in [
        ("futureField", json!({"nested": [3, 2, 1]})),
        ("locked", json!(true)),
        ("link", json!("javascript:alert(1)")),
        (
            "customData",
            json!({"nested": [null, true, {"key": "value"}]}),
        ),
    ] {
        let mut value = base();
        value["elements"][0][field] = content;
        roundtrip(&value);
        editor_roundtrip(&value);
    }
    let mut value = base();
    value["files"] = json!({"asset": {"id": "asset", "mimeType": "image/png", "dataURL": "data:image/png;base64,AA==", "created": 1}});
    value["appState"]["lockedMultiSelections"] = json!({"group": true});
    value["appState"]["futureViewSetting"] = json!({"keep": true});
    roundtrip(&value);
    editor_roundtrip(&value);
    value["elements"][0]["fillStyle"] = json!("zigzag");
    editor_roundtrip(&value);
    value["elements"][0]["type"] = json!("unknown-element");
    editor_rejects(&value);
}

#[test]
fn roughness_survives_native_and_obsidian_edits_and_exports() {
    let mut value = base();
    value["elements"][0]["roughness"] = json!(1.75);
    roundtrip(&value);
    let bytes = serde_json::to_vec(&value).unwrap();
    let native = excalidraw::decode(&bytes, Limits::default()).unwrap();
    assert_eq!(native.elements[0].style.roughness, 1.75);
    let markdown = format!("## Drawing\n```json\n{value}\n```\n");
    let mut loaded = file_format::decode(
        Path::new("scene.excalidraw.md"),
        markdown.as_bytes(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(loaded.scene.elements[0].style.roughness, 1.75);
    loaded.scene.elements[0].geometry.x += 20.;
    for path in ["scene.excalidraw.md", "scene.excalidraw"] {
        let path = Path::new(path);
        let saved =
            file_format::encode(path, &loaded.scene, &loaded.container, Limits::default()).unwrap();
        let reopened = file_format::decode(path, &saved, Limits::default()).unwrap();
        assert_eq!(reopened.scene, loaded.scene);
        assert_eq!(reopened.scene.elements[0].style.roughness, 1.75);
    }
}

#[test]
fn text_retains_all_fonts_layout_fields_and_wrapped_original_text() {
    for id in [1, 2, 3, 5, 6, 7, 8, 9, 10] {
        let mut value = base();
        value["elements"][0].as_object_mut().unwrap().extend(
            json!({
                "type": "text", "fontSize": 20., "fontFamily": id,
                "baseFontSize": 28., "text": "soft\nwrap", "originalText": "soft wrap",
                "textAlign": "right", "verticalAlign": "bottom", "containerId": null,
                "autoResize": false, "lineHeight": 1.7, "labelPosition": null,
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        let scene = roundtrip(&value);
        let ElementKind::Text(text) = &scene.elements[0].kind else {
            panic!()
        };
        assert_eq!(text.font_family, drawing::FontFamily::from_id(id));
        assert_eq!(text.options.line_height, Some(1.7));
        editor_roundtrip(&value);
    }
}

#[test]
fn line_bindings_polygon_and_heads_are_preserved() {
    let mut value = base();
    value["elements"][0].as_object_mut().unwrap().extend(
        json!({
            "type": "line", "points": [[0., 0.], [100., 0.], [0., 80.]],
            "polygon": true, "startBinding": {"elementId": "outside-subset", "fixedPoint": [0.5, 1.], "mode": "inside"},
            "endBinding": null, "startArrowhead": "circle_outline", "endArrowhead": "cardinality_zero_or_many",
        }).as_object().unwrap().clone(),
    );
    let scene = roundtrip(&value);
    let ElementKind::Line { properties, .. } = &scene.elements[0].kind else {
        panic!()
    };
    assert!(properties.polygon);
    assert_eq!(properties.heads.start, drawing::Arrowhead::CircleOutline);
    assert!(drawing::validate(&scene, Limits::default()).is_err());
}

#[test]
fn nullable_routing_and_reverse_references_survive_model_io() {
    for routing in [
        json!({"fixedSegments": null, "startIsSpecial": null, "endIsSpecial": null}),
        json!({"fixedSegments": [], "startIsSpecial": false, "endIsSpecial": true}),
        json!({"fixedSegments": [{"start": [100., 0.], "end": [100., 80.], "index": 2}],
            "startIsSpecial": true, "endIsSpecial": false}),
    ] {
        let mut value = base();
        value["elements"][0].as_object_mut().unwrap().extend(
            json!({
                "type": "arrow", "points": [[0., 0.], [100., 0.], [100., 80.], [200., 80.]],
                "elbowed": true, "startBinding": null, "endBinding": null,
                "startArrowhead": null, "endArrowhead": "arrow",
                "boundElements": [{"id": "label-outside-subset", "type": "text"}],
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        value["elements"][0]
            .as_object_mut()
            .unwrap()
            .extend(routing.as_object().unwrap().clone());
        roundtrip(&value);
    }
}

#[test]
fn container_excludes_deleted_frame_members_but_preserves_them_on_disk() {
    let mut value = base();
    let mut frame = value["elements"][0].clone();
    frame["id"] = json!("frame");
    frame["type"] = json!("frame");
    frame["name"] = Value::Null;
    value["elements"][0]["frameId"] = json!("frame");
    value["elements"][0]["created"] = json!(1_700_000_000_123_u64);
    value["elements"][0]["isDeleted"] = json!(true);
    value["elements"][0]["boundElements"] = Value::Null;
    value["elements"].as_array_mut().unwrap().push(frame);
    roundtrip(&value);
    let bytes = serde_json::to_vec(&value).unwrap();
    let limits = Limits::default();
    assert!(excalidraw::decode(&bytes, limits).is_err());
    let path = Path::new("scene.excalidraw");
    let loaded = file_format::decode(path, &bytes, limits).unwrap();
    assert_eq!(loaded.scene.elements.len(), 1);
    assert!(loaded.scene.elements[0].is_frame());
    let saved: Value = serde_json::from_slice(
        &file_format::encode(path, &loaded.scene, &loaded.container, limits).unwrap(),
    )
    .unwrap();
    assert_eq!(saved["elements"][0]["frameId"], "frame");
    assert_eq!(saved["elements"][0]["isDeleted"], true);
}

#[test]
fn model_keeps_unknown_fields_but_rejects_bad_types_nonfinite_values_and_limits() {
    let mut value = base();
    value["elements"][0]["futureField"] = json!(true);
    roundtrip(&value);
    value = base();
    value["elements"][0]["fillStyle"] = json!("future-fill");
    roundtrip(&value);
    value["elements"][0]["fillStyle"] = json!(false);
    assert!(
        excalidraw::decode_model(&serde_json::to_vec(&value).unwrap(), Limits::default()).is_err()
    );
    let mut scene = roundtrip(&base());
    scene.elements[0].style.roughness = f64::NAN;
    assert!(excalidraw::encode_model(&scene, Limits::default()).is_err());
    let bytes = serde_json::to_vec(&base()).unwrap();
    for limits in [
        Limits {
            file_bytes: bytes.len() - 1,
            ..Limits::default()
        },
        Limits {
            elements: 0,
            ..Limits::default()
        },
    ] {
        assert!(excalidraw::decode_model(&bytes, limits).is_err());
    }
    let scene = roundtrip(&base());
    assert!(
        excalidraw::encode_model(
            &scene,
            Limits {
                file_bytes: 1,
                ..Limits::default()
            }
        )
        .is_err()
    );
}

#[test]
fn native_save_never_discards_explicit_inconsistent_reverse_lists() {
    let mut value = base();
    value["elements"][0]["boundElements"] = json!([{"id": "missing", "type": "text"}]);
    let scene = roundtrip(&value);
    assert!(drawing::validate_editable(&scene, Limits::default()).is_err());
    assert!(excalidraw::encode(&scene, Limits::default()).is_err());
}

#[test]
fn container_known_fields_have_one_source_of_truth() {
    let mut scene = roundtrip(&base());
    scene.extra_app_state.insert("gridSize".into(), json!(100));
    assert!(excalidraw::encode_model(&scene, Limits::default()).is_err());
}

#[test]
fn full_model_encoder_also_resolves_native_derived_relationships() {
    let mut value = base();
    let mut target = value["elements"][0].clone();
    target["id"] = json!("target");
    value["elements"].as_array_mut().unwrap().push(target);
    value["elements"][0].as_object_mut().unwrap().extend(
        json!({
            "type": "arrow", "points": [[0., 0.], [100., 80.]], "elbowed": false,
            "startBinding": {"elementId": "target", "fixedPoint": [0.5, 0.5], "mode": "inside"},
            "endBinding": null, "startArrowhead": null, "endArrowhead": "arrow",
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let mut scene = roundtrip(&value);
    for element in &mut scene.elements {
        element.attributes.bound_elements = drawing::ReverseBindings::Derived;
    }
    let bytes = excalidraw::encode_model(&scene, Limits::default()).unwrap();
    let encoded: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        encoded["elements"][1]["boundElements"],
        json!([{"id": "element", "type": "arrow"}])
    );
    assert!(excalidraw::decode_model(&bytes, Limits::default()).is_ok());
}
