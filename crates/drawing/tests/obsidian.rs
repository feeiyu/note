use std::path::Path;

use drawing::{
    Element, ElementKind, Geometry, Limits, Scene, Text, TextAlign, excalidraw,
    file_format::{self, Container},
    persistence,
};

const PATH: &str = "diagram.excalidraw.md";

#[test]
fn shared_decode_retains_the_exact_baseline_allocation() {
    let bytes = std::sync::Arc::new(note(&scene(), true).into_bytes());
    let loaded =
        file_format::decode_shared(Path::new(PATH), bytes.clone(), Limits::default()).unwrap();
    let Container::Obsidian(source) = loaded.container else {
        panic!()
    };
    assert!(std::sync::Arc::ptr_eq(&source, &bytes));
}

#[test]
fn text_index_validation_prevents_loss_without_redecoding_the_file() {
    let mut scene = scene();
    let mut second = scene.elements[0].clone();
    second.id = "text0002".into();
    scene.elements.push(second);
    for json_only in ["\nleading newline", "~~~\ncode", "ambiguous ^12345678"] {
        let ElementKind::Text(text) = &mut scene.elements[1].kind else {
            panic!()
        };
        text.text = json_only.into();
        let bytes =
            file_format::encode(Path::new(PATH), &scene, &Container::Json, Limits::default())
                .unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains(" ^text0002"));
        assert_eq!(
            file_format::decode(Path::new(PATH), &bytes, Limits::default())
                .unwrap()
                .scene,
            scene
        );
    }
    let ElementKind::Text(text) = &mut scene.elements[1].kind else {
        panic!()
    };
    text.text = " leading space\n\nmiddle blank\ntrailing\n".into();
    let bytes =
        file_format::encode(Path::new(PATH), &scene, &Container::Json, Limits::default()).unwrap();
    assert_eq!(
        file_format::decode(Path::new(PATH), &bytes, Limits::default())
            .unwrap()
            .scene,
        scene
    );
}

#[test]
fn opens_and_round_trips_markdown_in_indexed_text_labels() {
    let path = Path::new(PATH);
    let limits = Limits::default();
    for (label, indexed) in [
        (
            "# Heading\n[[note]] and [link](https://example.com) with %%",
            true,
        ),
        ("```md\n## Drawing\n%%\n```", false),
    ] {
        for compressed in [false, true] {
            let source = note(&scene(), compressed).replace(
                "中文😀\nsecond line ^text0001",
                &format!("{label} ^text0001"),
            );
            let loaded = file_format::decode(path, source.as_bytes(), limits).unwrap();
            let ElementKind::Text(text) = &loaded.scene.elements[0].kind else {
                panic!()
            };
            assert_eq!(text.text, label);
            let saved =
                file_format::encode(path, &loaded.scene, &loaded.container, limits).unwrap();
            assert_eq!(
                String::from_utf8_lossy(&saved).contains(" ^text0001"),
                indexed
            );
            assert_eq!(
                file_format::decode(path, &saved, limits).unwrap().scene,
                loaded.scene
            );
        }
    }
}

#[test]
fn saves_and_reopens_sticky_markdown_without_confusing_the_obsidian_index() {
    let limits = Limits::default();
    let sample = include_bytes!("../../../tests/fixtures/drawings/markdown-sticky.excalidraw");
    let mut scene = scene();
    let mut sticky = excalidraw::decode(sample, limits).unwrap();
    sticky.elements.truncate(2);
    sticky.elements[1].id = "sticky01".into();
    let ElementKind::Text(label) = &mut sticky.elements[1].kind else {
        panic!()
    };
    label.text = "Plain sticky".into();
    label.wrapped_text = None;
    scene.elements.extend(sticky.elements);
    drawing::relations::sync(&mut scene);
    let mut original =
        serde_json::from_slice::<serde_json::Value>(&excalidraw::encode(&scene, limits).unwrap())
            .unwrap();
    original["elements"][2]["rawText"] = "Plain sticky".into();
    let markdown = "\n# 标题\n\n```cpp\nint x = 1;\n// %% ^12345678\n```\n\n## Drawing\n\n![图](./image.png)\n";
    for compressed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PATH);
        let source = plugin_note(&original, compressed).replace(
            "## Text Elements\n",
            "## Text Elements\n中文😀\nsecond line ^text0001\n\nPlain sticky ^sticky01\n\n",
        );
        let source = if compressed {
            source.replace('\n', "\r\n")
        } else {
            source
        };
        std::fs::write(&path, &source).unwrap();
        let mut loaded = file_format::decode(&path, source.as_bytes(), limits).unwrap();
        let ElementKind::Text(label) = &mut loaded.scene.elements[2].kind else {
            panic!()
        };
        label.text = markdown.into();
        label.wrapped_text = None;
        drawing::relations::sync(&mut loaded.scene);
        persistence::save_with_container(
            &loaded.scene,
            &loaded.container,
            &path,
            limits,
            Some(source.as_bytes()),
        )
        .unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        let index = saved
            .split("## Text Elements")
            .nth(1)
            .unwrap()
            .split("%%")
            .next()
            .unwrap();
        assert!(index.contains("second line ^text0001"));
        assert!(!index.contains("^sticky01"));
        assert!(saved.contains("User note"));
        assert_eq!(saved.contains("```compressed-json"), compressed);
        assert_eq!(persistence::read(&path, limits).unwrap(), loaded.scene);
    }
}

#[test]
fn markdown_object_path_rejects_duplicate_keys_and_bounds_final_json() {
    let source = note(&scene(), false);
    let duplicate = source.replace("\"fontFamily\": 2", "\"fontFamily\": 2, \"fontFamily\": 3");
    assert_ne!(source, duplicate);
    assert!(file_format::decode(Path::new(PATH), duplicate.as_bytes(), Limits::default()).is_err());
    let mut json: serde_json::Value =
        serde_json::from_slice(&excalidraw::encode(&Scene::default(), Limits::default()).unwrap())
            .unwrap();
    json["appState"]["activeTool"] = serde_json::json!({"retained": "a".repeat(10000)});
    let compressed = plugin_note(&json, true);
    let loaded =
        file_format::decode(Path::new(PATH), compressed.as_bytes(), Limits::default()).unwrap();
    let limits = Limits {
        file_bytes: compressed.len() + 100,
        ..Limits::default()
    };
    // The file is small after compression, but JSON output must still be bounded
    // after merging opaque editor settings, not only before that merge.
    assert!(
        file_format::encode(Path::new(PATH), &loaded.scene, &loaded.container, limits).is_err()
    );
}

// Editor settings emitted by Obsidian Excalidraw 2.21.2 even for a single
// ordinary rectangle. Tool defaults are not properties of that rectangle.
fn plugin_editor_state() -> serde_json::Value {
    serde_json::json!({
        "theme": "light",
        "currentItemStrokeColor": "#1e1e1e",
        "currentItemBackgroundColor": "transparent",
        "currentItemFillStyle": "solid",
        "currentItemStrokeWidth": 2,
        "currentItemStrokeStyle": "solid",
        "currentItemRoughness": 0,
        "currentItemOpacity": 100,
        "currentItemFontFamily": 3,
        "currentItemFontSize": 20,
        "currentItemTextAlign": "left",
        "currentItemStartArrowhead": null,
        "currentItemEndArrowhead": "triangle",
        "currentItemArrowType": "round",
        "currentItemFrameRole": null,
        "scrollX": 636.25,
        "scrollY": 544.671875,
        "zoom": {"value": 1},
        "currentItemRoundness": "round",
        "gridColor": {
            "Bold": "rgba(217, 217, 217, 0.5)",
            "Regular": "rgba(230, 230, 230, 0.5)"
        },
        "currentStrokeOptions": null,
        "frameRendering": {
            "enabled": true, "clip": true, "name": true, "outline": true,
            "markerName": true, "markerEnabled": true
        },
        "objectsSnapModeEnabled": false,
        "activeTool": {
            "type": "selection", "customType": null, "locked": false,
            "fromSelection": false, "lastActiveTool": null
        },
        "disableContextMenu": false,
        "bindingPreference": "enabled",
        "isBindingEnabled": false,
        "isMidpointSnappingEnabled": true
    })
}

fn plugin_note(value: &serde_json::Value, compressed: bool) -> String {
    let json = serde_json::to_string(value).unwrap();
    let (kind, payload) = if compressed {
        ("compressed-json", lz_str::compress_to_base64(&json))
    } else {
        ("json", json)
    };
    format!(
        "---\nexcalidraw-plugin: parsed\n---\n\nUser note\n\n# Excalidraw Data\n\n## Text Elements\n%%\n## Drawing\n```{kind}\n{payload}\n```\n%%\n"
    )
}

#[test]
fn stale_fixed_sticky_font_settings_on_standalone_text_are_normalized() {
    let path = Path::new(PATH);
    let limits = Limits::default();
    let expected = scene();
    let mut json: serde_json::Value =
        serde_json::from_slice(&excalidraw::encode(&expected, limits).unwrap()).unwrap();
    let text = &mut json["elements"][0];
    text["baseFontSize"] = text["fontSize"].clone();
    text["noteFixedFontSize"] = true.into();

    for compressed in [false, true] {
        let source = plugin_note(&json, compressed);
        let loaded = file_format::decode(path, source.as_bytes(), limits).unwrap();
        assert_eq!(loaded.scene, expected);
        let saved = file_format::encode(path, &loaded.scene, &loaded.container, limits).unwrap();
        assert_eq!(
            file_format::decode(path, &saved, limits).unwrap().scene,
            expected
        );
    }

    // A different base size is not redundant and must not be silently removed.
    json["elements"][0]["baseFontSize"] = 28.into();
    let source = plugin_note(&json, true);
    let loaded = file_format::decode(path, source.as_bytes(), limits).unwrap();
    assert!(
        matches!(&loaded.scene.elements[0].kind, ElementKind::Text(t) if t.options.base_font_size == Some(28.))
    );
}

#[test]
fn plugin_editor_state_is_preserved_without_becoming_scene_properties() {
    let limits = Limits::default();
    let mut scene = Scene::default();
    scene.elements.push(Element::new(
        "rect0001",
        Geometry {
            x: 10.,
            y: 20.,
            width: 143.,
            height: 86.,
        },
        ElementKind::Rectangle,
    ));
    let mut json: serde_json::Value =
        serde_json::from_slice(&excalidraw::encode(&scene, limits).unwrap()).unwrap();
    let preferences = plugin_editor_state();
    json["appState"]
        .as_object_mut()
        .unwrap()
        .extend(preferences.as_object().unwrap().clone());
    let native = excalidraw::decode(&serde_json::to_vec(&json).unwrap(), limits).unwrap();
    assert_eq!(
        native.extra_app_state["activeTool"],
        preferences["activeTool"]
    );
    for compressed in [false, true] {
        let original = plugin_note(&json, compressed);
        let mut loaded = file_format::decode(Path::new(PATH), original.as_bytes(), limits).unwrap();
        assert_eq!(loaded.scene, scene);
        loaded.scene.elements[0].geometry.x += 50.;
        loaded.scene.settings.grid_size = Some(40);
        let saved =
            file_format::encode(Path::new(PATH), &loaded.scene, &loaded.container, limits).unwrap();
        let reopened = file_format::decode(Path::new(PATH), &saved, limits).unwrap();
        assert_eq!(reopened.scene, loaded.scene);
        let saved = String::from_utf8(saved).unwrap();
        assert!(saved.starts_with("---\nexcalidraw-plugin: parsed\n---\n\nUser note\n"));
        let marker = if compressed {
            "```compressed-json\n"
        } else {
            "```json\n"
        };
        let payload = saved
            .split(marker)
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        let decoded = if compressed {
            String::from_utf16(
                &lz_str::decompress_from_base64(&payload.replace(['\r', '\n'], "")).unwrap(),
            )
            .unwrap()
        } else {
            payload.into()
        };
        let value: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        for (key, expected) in preferences.as_object().unwrap() {
            assert_eq!(&value["appState"][key], expected, "{key}");
        }
        assert_eq!(value["appState"]["gridSize"], 40);
    }
    // Other state, including multi-selection locks, is opaque scene data.
    for (field, value) in [
        ("futureSceneSemantics", serde_json::json!(true)),
        (
            "lockedMultiSelections",
            serde_json::json!({"rect0001": true}),
        ),
    ] {
        let mut extended = json.clone();
        extended["appState"][field] = value.clone();
        let loaded = file_format::decode(
            Path::new(PATH),
            plugin_note(&extended, true).as_bytes(),
            limits,
        )
        .unwrap();
        assert_eq!(loaded.scene.extra_app_state[field], value);
    }
    json["elements"][0]["roughness"] = serde_json::json!(1);
    let loaded =
        file_format::decode(Path::new(PATH), plugin_note(&json, true).as_bytes(), limits).unwrap();
    assert_eq!(loaded.scene.elements[0].style.roughness, 1.);
}

#[test]
fn plugin_extensions_and_rough_shapes_round_trip_without_stale_text() {
    let limits = Limits::default();
    let mut json: serde_json::Value =
        serde_json::from_slice(&excalidraw::encode(&scene(), limits).unwrap()).unwrap();
    // Generate a native shape so text-only properties do not leak into it.
    let mut shapes = Scene::default();
    shapes.elements.push(Element::new(
        "rect0001",
        Geometry {
            x: 0.,
            y: 0.,
            width: 100.,
            height: 100.,
        },
        ElementKind::Rectangle,
    ));
    let shape_json: serde_json::Value =
        serde_json::from_slice(&excalidraw::encode(&shapes, limits).unwrap()).unwrap();
    let mut rectangle = shape_json["elements"][0].clone();
    rectangle["hasTextLink"] = false.into();
    rectangle["customData"] = serde_json::json!({"legacyTextWrap": true});
    rectangle["roughness"] = 1.into();
    let mut arrow = shape_json["elements"][0].clone();
    arrow["id"] = "arrow001".into();
    arrow["type"] = "arrow".into();
    arrow["points"] = serde_json::json!([[0, 0], [100, 100]]);
    arrow["moveMidPointsWithElement"] = false.into();
    arrow["hasTextLink"] = false.into();
    json["elements"].as_array_mut().unwrap().push(rectangle);
    json["elements"].as_array_mut().unwrap().push(arrow);
    json["elements"][0]["hasTextLink"] = false.into();
    json["elements"][0]["rawText"] = "stale".into();

    for compressed in [false, true] {
        let source = plugin_note(&json, compressed);
        let mut loaded = file_format::decode(Path::new(PATH), source.as_bytes(), limits).unwrap();
        assert_eq!(loaded.scene.elements[1].style.roughness, 1.);
        loaded.scene.elements[1].geometry.x += 10.;
        let ElementKind::Text(text) = &mut loaded.scene.elements[0].kind else {
            panic!()
        };
        text.text = "edited".into();
        let saved =
            file_format::encode(Path::new(PATH), &loaded.scene, &loaded.container, limits).unwrap();
        let reopened = file_format::decode(Path::new(PATH), &saved, limits).unwrap();
        assert_eq!(reopened.scene, loaded.scene);
        let saved = String::from_utf8(saved).unwrap();
        let marker = if compressed {
            "```compressed-json\n"
        } else {
            "```json\n"
        };
        let payload = saved
            .split(marker)
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        let decoded = if compressed {
            String::from_utf16(
                &lz_str::decompress_from_base64(&payload.replace(['\r', '\n'], "")).unwrap(),
            )
            .unwrap()
        } else {
            payload.into()
        };
        let output: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(output["elements"][0]["rawText"], "edited");
        assert_eq!(output["elements"][2]["moveMidPointsWithElement"], false);
        assert_eq!(output["elements"][1]["hasTextLink"], false);
        assert_eq!(
            output["elements"][1]["customData"],
            json["elements"][1]["customData"]
        );
        assert_eq!(output["elements"][1]["roughness"], 1.);
    }
    for (field, value) in [
        ("hasTextLink", serde_json::json!(true)),
        ("moveMidPointsWithElement", serde_json::json!(true)),
        (
            "customData",
            serde_json::json!({"legacyTextWrap": true, "unknown": 1}),
        ),
        ("customData", serde_json::json!({"legacyTextWrap": "true"})),
        ("roughness", serde_json::json!(-1)),
    ] {
        let mut extended = json.clone();
        extended["elements"][1][field] = value.clone();
        let loaded = file_format::decode(
            Path::new(PATH),
            plugin_note(&extended, false).as_bytes(),
            limits,
        )
        .unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&excalidraw::encode(&loaded.scene, limits).unwrap()).unwrap();
        if field == "roughness" {
            assert_eq!(saved["elements"][1][field].as_f64(), value.as_f64());
        } else {
            assert_eq!(saved["elements"][1][field], value);
        }
    }
    let native = excalidraw::decode(&serde_json::to_vec(&json).unwrap(), limits).unwrap();
    assert_eq!(
        native.elements[0].attributes.extra_fields["hasTextLink"],
        false
    );
}

fn colored_frame_note() -> (Scene, serde_json::Value) {
    let mut scene = scene();
    scene.elements[0].attributes.frame_id = Some("frame001".into());
    scene.elements.push(drawing::frames::new(
        "frame001".into(),
        Geometry {
            x: 0.,
            y: 0.,
            width: 200.,
            height: 200.,
        },
    ));
    let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    json["elements"][1]["customData"] = serde_json::json!({
        "frameColor": {"stroke": "#D4D4D4", "fill": "#ADADAD", "nameColor": "#7A7A7A"}
    });
    (scene, json)
}

#[test]
fn plugin_frame_colors_roundtrip_without_affecting_the_editable_frame() {
    let limits = Limits::default();
    let path = Path::new(PATH);
    let (scene, original) = colored_frame_note();
    for (compressed, legacy_text_wrap) in [(false, false), (true, false), (true, true)] {
        let mut json = original.clone();
        if legacy_text_wrap {
            json["elements"][1]["customData"]["legacyTextWrap"] = true.into();
        }
        let source = plugin_note(&json, compressed);
        let mut loaded = file_format::decode(path, source.as_bytes(), limits).unwrap();
        assert_eq!(loaded.scene, scene);
        let ElementKind::Frame { name } = &mut loaded.scene.elements[1].kind else {
            panic!("expected an editable frame");
        };
        *name = Some("Renamed frame".into());
        let saved = file_format::encode(path, &loaded.scene, &loaded.container, limits).unwrap();
        assert_eq!(
            file_format::decode(path, &saved, limits).unwrap().scene,
            loaded.scene
        );
        let marker = if compressed {
            "\n## Drawing\n```compressed-json\n"
        } else {
            "\n## Drawing\n```json\n"
        };
        let text = std::str::from_utf8(&saved).unwrap();
        assert!(text.contains("\nUser note\n"));
        let (_, block) = text.split_once(marker).unwrap();
        let (payload, _) = block.split_once("\n```").unwrap();
        let output: serde_json::Value = if compressed {
            let payload = payload.replace('\n', "");
            let json =
                String::from_utf16(&lz_str::decompress_from_base64(&payload).unwrap()).unwrap();
            serde_json::from_str(&json).unwrap()
        } else {
            serde_json::from_str(payload).unwrap()
        };
        assert_eq!(
            output["elements"][1]["customData"],
            json["elements"][1]["customData"]
        );
    }
}

#[test]
fn plugin_frame_colors_are_not_restored_to_a_different_element_type() {
    let limits = Limits::default();
    let path = Path::new(PATH);
    let (_, original) = colored_frame_note();
    let source = plugin_note(&original, false);
    let mut loaded = file_format::decode(path, source.as_bytes(), limits).unwrap();
    loaded.scene.elements[0].attributes.frame_id = None;
    loaded.scene.elements[1].kind = ElementKind::Rectangle;
    let saved = file_format::encode(path, &loaded.scene, &loaded.container, limits).unwrap();
    assert!(!std::str::from_utf8(&saved).unwrap().contains("frameColor"));
    assert_eq!(
        file_format::decode(path, &saved, limits).unwrap().scene,
        loaded.scene
    );
}

#[test]
fn unknown_plugin_frame_colors_are_inert_metadata() {
    use serde_json::json;

    let (_, original) = colored_frame_note();
    let colors = &original["elements"][1]["customData"]["frameColor"];
    for data in [
        json!({"frameColor": false}),
        json!({"frameColor": {"stroke": "#aaa", "fill": "#fff"}}),
        json!({"frameColor": {"stroke": "var(--border)", "fill": "#fff", "nameColor": "#000"}}),
        json!({"frameColor": {"stroke": "#aaa", "fill": "#fff", "nameColor": "#000", "extra": true}}),
        json!({"frameColor": colors, "extra": true}),
    ] {
        let mut value = original.clone();
        value["elements"][1]["customData"] = data;
        let source = plugin_note(&value, false);
        let loaded =
            file_format::decode(Path::new(PATH), source.as_bytes(), Limits::default()).unwrap();
        assert_eq!(
            loaded.scene.elements[1].attributes.custom_data.as_ref(),
            value["elements"][1]["customData"].as_object()
        );
    }

    let mut value = original.clone();
    value["elements"][0]["customData"] = original["elements"][1]["customData"].clone();
    let source = plugin_note(&value, false);
    let loaded =
        file_format::decode(Path::new(PATH), source.as_bytes(), Limits::default()).unwrap();
    assert_eq!(
        loaded.scene.elements[0].attributes.custom_data.as_ref(),
        value["elements"][0]["customData"].as_object()
    );
}

#[test]
fn deleted_plugin_elements_are_inert_and_preserved_on_save() {
    let limits = Limits::default();
    let mut json: serde_json::Value =
        serde_json::from_slice(&excalidraw::encode(&scene(), limits).unwrap()).unwrap();
    let tombstone = serde_json::json!({
        "id": "deleted1", "type": "frame", "isDeleted": true,
        "hasTextLink": true, "futureProperty": {"keep": [1, 2, 3]}
    });
    let mut deleted_text = json["elements"][0].clone();
    deleted_text["id"] = "deleted2".into();
    deleted_text["isDeleted"] = true.into();
    deleted_text["fontFamily"] = 5.into();
    deleted_text["frameId"] = "deleted1".into();
    json["elements"]
        .as_array_mut()
        .unwrap()
        .insert(0, tombstone.clone());
    json["elements"]
        .as_array_mut()
        .unwrap()
        .push(deleted_text.clone());
    for compressed in [false, true] {
        let source = plugin_note(&json, compressed);
        let mut loaded = file_format::decode(Path::new(PATH), source.as_bytes(), limits).unwrap();
        assert_eq!(loaded.scene, scene());
        let ElementKind::Text(text) = &mut loaded.scene.elements[0].kind else {
            panic!()
        };
        text.text = "edited live text".into();
        let saved =
            file_format::encode(Path::new(PATH), &loaded.scene, &loaded.container, limits).unwrap();
        let reopened = file_format::decode(Path::new(PATH), &saved, limits).unwrap();
        assert_eq!(reopened.scene, loaded.scene);
        let saved = String::from_utf8(saved).unwrap();
        let marker = if compressed {
            "```compressed-json\n"
        } else {
            "```json\n"
        };
        let payload = saved
            .split(marker)
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        let decoded = if compressed {
            String::from_utf16(
                &lz_str::decompress_from_base64(&payload.replace(['\r', '\n'], "")).unwrap(),
            )
            .unwrap()
        } else {
            payload.into()
        };
        let output: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(output["elements"][0], tombstone);
        assert_eq!(output["elements"][2], deleted_text);

        // A document containing only tombstones opens as an empty drawing.
        loaded.scene.elements.clear();
        let saved =
            file_format::encode(Path::new(PATH), &loaded.scene, &loaded.container, limits).unwrap();
        assert!(
            file_format::decode(Path::new(PATH), &saved, limits)
                .unwrap()
                .scene
                .elements
                .is_empty()
        );
        // Retained tombstones still count towards the complete file budget.
        assert!(
            file_format::encode(
                Path::new(PATH),
                &reopened.scene,
                &loaded.container,
                Limits {
                    elements: 2,
                    ..limits
                },
            )
            .is_err()
        );
    }
    assert!(
        file_format::decode(
            Path::new(PATH),
            plugin_note(&json, false).as_bytes(),
            Limits {
                elements: 2,
                ..limits
            },
        )
        .is_err()
    );
    for flag in [
        serde_json::json!(false),
        serde_json::json!("true"),
        serde_json::Value::Null,
    ] {
        let mut invalid = json.clone();
        invalid["elements"][0]["isDeleted"] = flag;
        assert!(
            file_format::decode(
                Path::new(PATH),
                plugin_note(&invalid, false).as_bytes(),
                limits
            )
            .is_err()
        );
    }
    let mut duplicate = json.clone();
    duplicate["elements"][0]["id"] = duplicate["elements"][1]["id"].clone();
    assert!(
        file_format::decode(
            Path::new(PATH),
            plugin_note(&duplicate, false).as_bytes(),
            limits
        )
        .is_err()
    );
}

fn scene() -> Scene {
    let mut scene = Scene::default();
    scene.elements.push(Element::new(
        "text0001",
        Geometry {
            x: 10.,
            y: 20.,
            width: 100.,
            height: 50.,
        },
        ElementKind::Text(Text {
            text: "中文😀\nsecond line".into(),
            font_family: Default::default(),
            font_size: 20.,
            align: TextAlign::Left,
            vertical_align: drawing::VerticalAlign::Top,
            label_position: None,
            container_id: None,
            wrapped_text: None,
            options: Default::default(),
        }),
    ));
    scene
}

fn note(scene: &Scene, compressed: bool) -> String {
    let json = String::from_utf8(excalidraw::encode(scene, Limits::default()).unwrap()).unwrap();
    let (kind, body) = if compressed {
        ("compressed-json", lz_str::compress_to_base64(&json))
    } else {
        ("json", json)
    };
    format!(
        "---\nexcalidraw-plugin: parsed\ncustom: keep # comment\n---\n\nMy notes\n```json\n{{\"unrelated\":true}}\n```\n\n# Excalidraw Data\n\n## Text Elements\n中文😀\nsecond line ^text0001\n\n%%\n## Drawing\n```{kind}\n{body}\n```\n%%\n\nAfter drawing\n"
    )
}

#[test]
fn reads_both_encodings_and_preserves_unrelated_bytes() {
    for compressed in [false, true] {
        for crlf in [false, true] {
            let source = note(&scene(), compressed);
            let source = if crlf {
                source.replace('\n', "\r\n")
            } else {
                source
            };
            let mut loaded =
                file_format::decode(Path::new(PATH), source.as_bytes(), Limits::default()).unwrap();
            // CRLF in the Markdown text index is normalized to scene newlines.
            let ElementKind::Text(text) = &mut loaded.scene.elements[0].kind else {
                panic!()
            };
            text.text = "modified 中文😀".into();
            text.wrapped_text = None;
            let saved = file_format::encode(
                Path::new(PATH),
                &loaded.scene,
                &loaded.container,
                Limits::default(),
            )
            .unwrap();
            let saved = String::from_utf8(saved).unwrap();
            let prefix = source.split("## Text Elements").next().unwrap();
            assert!(saved.starts_with(prefix));
            assert!(saved.ends_with(if crlf {
                "```\r\n%%\r\n\r\nAfter drawing\r\n"
            } else {
                "```\n%%\n\nAfter drawing\n"
            }));
            assert!(saved.contains(if crlf {
                "modified 中文😀 ^text0001\r\n"
            } else {
                "modified 中文😀 ^text0001\n"
            }));
            assert_eq!(saved.contains("```compressed-json"), compressed);
            assert_eq!(
                file_format::decode(Path::new(PATH), saved.as_bytes(), Limits::default())
                    .unwrap()
                    .scene,
                loaded.scene
            );
        }
    }
}

#[test]
fn markdown_text_takes_priority_and_plugin_raw_fields_are_understood() {
    let source =
        note(&scene(), false).replace("second line ^text0001", "edited externally ^text0001");
    let source = source.replace(
        "\"originalText\":",
        "\"rawText\": \"stale\", \"hasTextLink\": false, \"originalText\":",
    );
    let loaded =
        file_format::decode(Path::new(PATH), source.as_bytes(), Limits::default()).unwrap();
    let ElementKind::Text(text) = &loaded.scene.elements[0].kind else {
        panic!()
    };
    assert_eq!(text.text, "中文😀\nedited externally");
}

#[test]
fn obsidian_cascadia_text_survives_edits_and_both_container_encodings() {
    let mut expected = scene();
    let ElementKind::Text(text) = &mut expected.elements[0].kind else {
        panic!()
    };
    text.font_family = drawing::FontFamily::Cascadia;
    for compressed in [false, true] {
        let source = note(&expected, compressed);
        let mut loaded =
            file_format::decode(Path::new(PATH), source.as_bytes(), Limits::default()).unwrap();
        assert_eq!(loaded.scene, expected);
        let ElementKind::Text(text) = &mut loaded.scene.elements[0].kind else {
            panic!()
        };
        text.text = "- edited\n- monospace 中文".into();
        let bytes = file_format::encode(
            Path::new(PATH),
            &loaded.scene,
            &loaded.container,
            Limits::default(),
        )
        .unwrap();
        let reopened = file_format::decode(Path::new(PATH), &bytes, Limits::default()).unwrap();
        assert_eq!(loaded.scene, reopened.scene);
        let ElementKind::Text(text) = &reopened.scene.elements[0].kind else {
            panic!()
        };
        assert_eq!(text.font_family.id(), 3);
        assert_eq!(text.font_family.line_height(), 1.2);
    }
}

#[test]
fn native_deletion_and_undo_publish_newer_versions() {
    let limits = Limits::default();
    for compressed in [false, true] {
        for native_id in ["text0001", "note-long-native-id"] {
            let mut original = scene();
            original.elements[0].id = native_id.into();
            let initial =
                file_format::encode(Path::new(PATH), &original, &Container::Json, limits).unwrap();
            let loaded = file_format::decode(Path::new(PATH), &initial, limits).unwrap();
            let source = plugin_note(
                &serde_json::from_slice(&excalidraw::encode(&loaded.scene, limits).unwrap())
                    .unwrap(),
                compressed,
            );
            let loaded = file_format::decode(Path::new(PATH), source.as_bytes(), limits).unwrap();
            let id = loaded.scene.elements[0].id.clone();
            let old_version = loaded.scene.elements[0].metadata.version;
            let deleted = file_format::encode(
                Path::new(PATH),
                &Scene::default(),
                &loaded.container,
                limits,
            )
            .unwrap();
            let payload = |bytes: &[u8]| -> serde_json::Value {
                let text = std::str::from_utf8(bytes).unwrap();
                let marker = if compressed {
                    "```compressed-json\n"
                } else {
                    "```json\n"
                };
                let data = text
                    .split(marker)
                    .nth(1)
                    .unwrap()
                    .split("```")
                    .next()
                    .unwrap();
                let json = if compressed {
                    String::from_utf16(
                        &lz_str::decompress_from_base64(&data.replace(['\r', '\n'], "")).unwrap(),
                    )
                    .unwrap()
                } else {
                    data.to_owned()
                };
                serde_json::from_str(&json).unwrap()
            };
            let json = payload(&deleted);
            assert_eq!(json["elements"].as_array().unwrap().len(), 1);
            assert_eq!(json["elements"][0]["id"], id);
            assert_eq!(json["elements"][0]["isDeleted"], true);
            assert_eq!(json["elements"][0]["version"], old_version + 1);
            let empty = file_format::decode(Path::new(PATH), &deleted, limits).unwrap();
            assert!(empty.scene.elements.is_empty());
            let again =
                file_format::encode(Path::new(PATH), &empty.scene, &empty.container, limits)
                    .unwrap();
            assert_eq!(deleted, again);

            // Undo retains the pre-save native ID and metadata, not the exported
            // tombstone's version. Saving must restore exactly one live element.
            let restored =
                file_format::encode(Path::new(PATH), &original, &empty.container, limits).unwrap();
            let json = payload(&restored);
            assert_eq!(json["elements"].as_array().unwrap().len(), 1);
            assert_eq!(json["elements"][0]["id"], id);
            assert_eq!(json["elements"][0]["isDeleted"], false);
            assert_eq!(json["elements"][0]["version"], old_version + 2);
            let reopened = file_format::decode(Path::new(PATH), &restored, limits).unwrap();
            assert_eq!(reopened.scene.elements.len(), 1);
            let again =
                file_format::encode(Path::new(PATH), &original, &reopened.container, limits)
                    .unwrap();
            assert_eq!(restored, again);
            let redone = file_format::encode(
                Path::new(PATH),
                &Scene::default(),
                &reopened.container,
                limits,
            )
            .unwrap();
            let json = payload(&redone);
            assert_eq!(json["elements"].as_array().unwrap().len(), 1);
            assert_eq!(json["elements"][0]["isDeleted"], true);
            assert_eq!(json["elements"][0]["version"], old_version + 3);
        }
    }
}

#[test]
fn deletion_version_overflow_fails_instead_of_publishing_a_stale_tombstone() {
    let limits = Limits::default();
    let mut scene = scene();
    scene.elements[0].metadata.version = i32::MAX as u32;
    let source = note(&scene, false);
    let loaded = file_format::decode(Path::new(PATH), source.as_bytes(), limits).unwrap();
    assert!(
        file_format::encode(
            Path::new(PATH),
            &Scene::default(),
            &loaded.container,
            limits,
        )
        .is_err()
    );
}

#[test]
fn creation_deletion_and_export_ids_round_trip() {
    let mut scene = scene();
    scene.elements[0].id = "note-long-native-id".into();
    let bytes =
        file_format::encode(Path::new(PATH), &scene, &Container::Json, Limits::default()).unwrap();
    let mut loaded = file_format::decode(Path::new(PATH), &bytes, Limits::default()).unwrap();
    assert_eq!(loaded.scene.elements[0].id.len(), 8);
    let again = file_format::encode(
        Path::new(PATH),
        &scene,
        &loaded.container,
        Limits::default(),
    )
    .unwrap();
    assert_eq!(bytes, again);
    loaded.scene.elements.clear();
    let deleted = file_format::encode(
        Path::new(PATH),
        &loaded.scene,
        &loaded.container,
        Limits::default(),
    )
    .unwrap();
    assert!(!String::from_utf8_lossy(&deleted).contains("^"));
    assert!(
        file_format::decode(Path::new(PATH), &deleted, Limits::default())
            .unwrap()
            .scene
            .elements
            .is_empty()
    );
    // Explicit export to native JSON does not carry Markdown, but does retain
    // deletion records for baseline IDs absent from the exported live scene.
    let json = file_format::encode(
        Path::new("export.excalidraw"),
        &scene,
        &loaded.container,
        Limits::default(),
    )
    .unwrap();
    assert_eq!(
        file_format::decode(Path::new("export.excalidraw"), &json, Limits::default())
            .unwrap()
            .scene,
        scene
    );
}

#[test]
fn rejects_ambiguous_unsupported_and_damaged_notes() {
    let valid = note(&scene(), false);
    for source in [
        valid.replace(" ^text0001", " ^missing1"),
        valid.replace("## Drawing", "## Drawing\n```json\n{}\n```\n## Drawing"),
        valid.replace(
            "%%\n## Drawing",
            "## Embedded Files\nasset: [[photo.png]]\n%%\n## Drawing",
        ),
        valid.replace(
            "%%\n## Drawing",
            "## Element Links\ntext0001: [[note]]\n%%\n## Drawing",
        ),
        valid.replace("```json\n{", "```compressed-json\n{"),
        valid.replace("```\n%%", "%%"),
        valid.replace(" ^text0001", " ^text0001\n\nextra ^text0001"),
    ] {
        assert!(
            file_format::decode(Path::new(PATH), source.as_bytes(), Limits::default()).is_err(),
            "{source}"
        );
    }
}

#[test]
fn compressed_input_expansion_and_complete_output_are_bounded() {
    let source = note(&scene(), true);
    let mut limits = Limits {
        file_bytes: source.len(),
        ..Limits::default()
    };
    assert!(file_format::decode(Path::new(PATH), source.as_bytes(), limits).is_err());
    limits.file_bytes = 100;
    assert!(file_format::encode(Path::new(PATH), &scene(), &Container::Json, limits).is_err());
}

#[test]
fn checked_save_and_save_as_keep_source_note_not_destination_note() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(PATH);
    let source = note(&scene(), true);
    std::fs::write(&path, &source).unwrap();
    let loaded = file_format::decode(&path, source.as_bytes(), Limits::default()).unwrap();
    let changed = source.replace("My notes", "Externally changed notes");
    std::fs::write(&path, &changed).unwrap();
    assert!(matches!(
        persistence::save_with_container(
            &loaded.scene,
            &loaded.container,
            &path,
            Limits::default(),
            Some(source.as_bytes())
        ),
        Err(drawing::Error::Conflict { .. })
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), changed);
    let dest = dir.path().join("copy.excalidraw.md");
    let bytes = persistence::save_with_container(
        &loaded.scene,
        &loaded.container,
        &dest,
        Limits::default(),
        None,
    )
    .unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("My notes"));
    assert_eq!(
        persistence::read(&dest, Limits::default()).unwrap(),
        loaded.scene
    );
    // Disk deletion does not destroy the retained container.
    std::fs::remove_file(&path).unwrap();
    persistence::save_with_container(
        &loaded.scene,
        &loaded.container,
        &path,
        Limits::default(),
        None,
    )
    .unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains("My notes"));
}

#[test]
fn recognizes_only_explicit_drawing_extensions() {
    for path in ["a.excalidraw", "a.EXCALIDRAW.MD"] {
        assert!(file_format::is_drawing(Path::new(path)));
    }
    for path in ["a.md", "a.excalidraw.md.backup"] {
        assert!(!file_format::is_drawing(Path::new(path)));
    }
}

#[test]
fn invalid_json_roots_are_errors_not_panics() {
    for json in ["[]", "null", "true", "123", "\"string\"", "{}"] {
        let source = format!("## Drawing\n```json\n{json}\n```\n");
        assert!(
            file_format::decode(Path::new(PATH), source.as_bytes(), Limits::default()).is_err()
        );
    }
}

#[test]
fn text_index_matches_upstream_heading_and_block_separator_contract() {
    let mut scene = scene();
    let mut second = scene.elements[0].clone();
    second.id = "text0002".into();
    scene.elements.push(second);
    let bytes =
        file_format::encode(Path::new(PATH), &scene, &Container::Json, Limits::default()).unwrap();
    let source = String::from_utf8(bytes).unwrap();
    // ExcalidrawData.loadData consumes exactly one newline after the heading
    // and all newlines after each " ^xxxxxxxx" marker; it does not trim text.
    let body = source.split("## Text Elements\n").nth(1).unwrap();
    assert!(body.starts_with("中文😀\nsecond line ^text0001\n\n中文😀\nsecond line ^text0002\n\n"));
    let without_index = source.replace(
        "## Text Elements\n中文😀\nsecond line ^text0001\n\n中文😀\nsecond line ^text0002\n\n",
        "",
    );
    let loaded =
        file_format::decode(Path::new(PATH), without_index.as_bytes(), Limits::default()).unwrap();
    let restored = file_format::encode(
        Path::new(PATH),
        &loaded.scene,
        &loaded.container,
        Limits::default(),
    )
    .unwrap();
    assert!(
        String::from_utf8(restored)
            .unwrap()
            .contains("# Excalidraw Data\n\n## Text Elements\n中文")
    );
}
