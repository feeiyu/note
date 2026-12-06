use drawing::{Element, ElementKind, Geometry, Limits, Scene, geometry, relations};
use std::collections::HashSet;

#[test]
fn sticky_source_roundtrips_without_persisting_the_legacy_markdown_preference() {
    use drawing::file_format::{self, Container};
    use serde_json::{Value, json};
    use std::{path::Path, sync::Arc};

    let bytes = include_bytes!("../../../tests/fixtures/drawings/markdown-sticky.excalidraw");
    let limits = Limits::default();
    let scene = drawing::excalidraw::decode(bytes, limits).unwrap();
    assert_eq!(scene.elements.len(), 4);
    let encoded = drawing::excalidraw::encode(&scene, limits).unwrap();
    assert_eq!(
        drawing::excalidraw::decode(&encoded, limits).unwrap(),
        scene
    );
    for element in &scene.elements {
        if let ElementKind::Text(text) = &element.kind {
            assert!(text.text.starts_with("# "));
            assert!(text.wrapped_text.is_none());
        }
    }

    for markdown in [false, true] {
        let mut scene = scene.clone();
        let path = Path::new(if markdown {
            // The Obsidian text index does not support headings or fences.
            for element in &mut scene.elements {
                if let ElementKind::Text(text) = &mut element.kind {
                    text.text = "**Sticky note**".into();
                }
            }
            "test.excalidraw.md"
        } else {
            "test.excalidraw"
        });
        let clean = file_format::encode(path, &scene, &Container::Json, limits).unwrap();
        let clean = std::str::from_utf8(&clean).unwrap();
        let (prefix, json, suffix) = if markdown {
            let (prefix, rest) = clean.split_once("```json\n").unwrap();
            let (json, suffix) = rest.split_once("\n```").unwrap();
            (prefix, json, suffix)
        } else {
            ("", clean, "")
        };
        let mut legacy: Value = serde_json::from_str(json).unwrap();
        for element in legacy["elements"].as_array_mut().unwrap() {
            if element["type"] == "text" {
                element["noteMarkdown"] = json!(true);
            } else {
                element["customData"] = json!({"noteMarkdown": false});
            }
        }
        let mut tombstone = legacy["elements"][0].clone();
        tombstone["id"] = json!("deleted");
        tombstone["isDeleted"] = json!(true);
        legacy["elements"].as_array_mut().unwrap().push(tombstone);
        let input = if markdown {
            format!("{prefix}```json\n{legacy}\n```{suffix}")
        } else {
            legacy.to_string()
        };
        let loaded =
            file_format::decode_shared(path, Arc::new(input.into_bytes()), limits).unwrap();
        let expected = file_format::decode(path, clean.as_bytes(), limits)
            .unwrap()
            .scene;
        assert_eq!(loaded.scene, expected);
        let saved = file_format::encode(path, &loaded.scene, &loaded.container, limits).unwrap();
        assert!(
            !std::str::from_utf8(&saved)
                .unwrap()
                .contains("noteMarkdown")
        );
        assert_eq!(
            file_format::decode(path, &saved, limits).unwrap().scene,
            expected
        );
    }
}

#[test]
fn empty_sticky_font_survives_file_and_clipboard_round_trips() {
    use drawing::file_format::{self, Container};
    use std::path::Path;

    let note = Element::new(
        "note",
        Geometry {
            x: 0.,
            y: 0.,
            width: 250.,
            height: 250.,
        },
        ElementKind::StickyNote {
            base_height: 250.,
            empty_font: Some(drawing::StickyNoteFont {
                size: 36.,
                fixed: true,
            }),
        },
    );
    let mut scene = Scene {
        elements: vec![note],
        ..Default::default()
    };
    let limits = Limits::default();
    for name in ["font.excalidraw", "font.excalidraw.md"] {
        let path = Path::new(name);
        let bytes = file_format::encode(path, &scene, &Container::Json, limits).unwrap();
        assert_eq!(
            file_format::decode(path, &bytes, limits).unwrap().scene,
            scene
        );
    }
    let copy = drawing::excalidraw::encode_clipboard(&scene, limits).unwrap();
    let pasted = drawing::excalidraw::decode_clipboard(&copy, limits).unwrap();
    assert_eq!(pasted.elements, scene.elements);

    let ElementKind::StickyNote {
        empty_font: Some(font),
        ..
    } = &mut scene.elements[0].kind
    else {
        unreachable!();
    };
    font.size = 513.;
    let error = drawing::validate(&scene, limits).unwrap_err();
    assert!(error.to_string().contains("noteEmptyFont.size"));
}

#[test]
fn sticky_binding_transform_copy_and_codec_share_shape_rules() {
    let mut note = Element::new(
        "note",
        Geometry {
            x: 0.,
            y: 0.,
            width: 250.,
            height: 250.,
        },
        ElementKind::sticky_note(250.),
    );
    note.style.roundness = drawing::Roundness::for_kind(&note.kind);
    // Legacy transparent notes still paint solid and must be hittable inside.
    assert!(geometry::hit(&note, [125., 125.], 0.));
    assert!(note.is_text_container());
    let binding = relations::bind_to(&note, [250., 125.]);
    let arrow = Element::new(
        "arrow",
        Geometry {
            x: 250.,
            y: 125.,
            width: 100.,
            height: 0.,
        },
        ElementKind::Arrow {
            points: vec![[0., 0.], [100., 0.]],
            heads: Default::default(),
            start_binding: Some(binding),
            end_binding: None,
            elbow: None,
        },
    );
    let mut scene = Scene {
        elements: vec![note, arrow],
        ..Default::default()
    };
    relations::sync(&mut scene);
    let selected = HashSet::from(["note".to_owned()]);
    relations::transform(&mut scene, &selected, [0., 0.], [1., 1.], [30., 50.]);
    assert_eq!(scene.elements[0].geometry.x, 30.);
    assert!(scene.elements[1].geometry.x > 250.);
    let bytes = drawing::excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
        scene
    );
    let copied = relations::extract(&scene, &HashSet::from(["note".into(), "arrow".into()]));
    drawing::validate(&copied, Limits::default()).unwrap();
    relations::remove(&mut scene, &selected);
    assert_eq!(scene.elements.len(), 1);
    assert!(matches!(
        scene.elements[0].kind,
        ElementKind::Arrow {
            start_binding: None,
            ..
        }
    ));
    drawing::validate(&scene, Limits::default()).unwrap();
}
