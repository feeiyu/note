use drawing::{Document, ElementKind, Limits, excalidraw, file_format, geometry, relations};
use serde_json::{Value, json};
use std::path::Path;

#[test]
fn legacy_defaults_and_path_migrations_are_shared_by_json_and_clipboard() {
    let elements = json!([
        {"type":"selection"},
        {"type":"rectangle","id":"box","x":30,"y":20,"width":-10,"height":-20,"version":0,"angle":-1},
        {"type":"text","id":"label","x":0,"y":0,"width":90,"height":60,"text":"old\tfont\r\nnext",
         "font":"24px Virgil","roundness":{"type":2},"labelPosition":2},
        {"type":"draw","id":"line","x":10,"y":20,"width":5,"height":40,"endArrowhead":"arrow"},
        {"type":"line","id":"rotated","x":10,"y":20,"width":50,"height":70,
         "points":[[5,10],[25,10]],"angle":std::f64::consts::FRAC_PI_2,"polygon":true,
         "startBinding":{"elementId":"missing","focus":0,"gap":1}},
        {"type":"text","id":"default","x":0,"y":0,"width":100,"height":25,"text":"default"}
    ]);
    let limits = Limits::default();
    let bytes = serde_json::to_vec(&json!({"type":"excalidraw","elements":elements})).unwrap();
    let loaded = file_format::decode(Path::new("legacy.excalidraw"), &bytes, limits).unwrap();
    let scene = loaded.scene;
    let clipboard =
        serde_json::to_vec(&json!({"type":"excalidraw/clipboard","elements":elements})).unwrap();
    assert_eq!(
        scene,
        excalidraw::decode_clipboard(&clipboard, limits).unwrap()
    );
    assert_eq!(scene.elements.len(), 5);
    assert_eq!(scene.settings.background_color, "#ffffff");
    let shape = &scene.elements[0];
    assert_eq!((shape.geometry.x, shape.geometry.y), (20., 0.));
    assert_eq!(shape.metadata.version, 1);
    assert_eq!(shape.angle, std::f64::consts::TAU - 1.);
    let ElementKind::Text(text) = &scene.elements[1].kind else {
        panic!()
    };
    assert_eq!(text.text, "old    font\nnext");
    assert_eq!(text.font_family.id(), 1);
    assert_eq!(text.font_size, 24.);
    assert_eq!(text.label_position, Some(1.));
    assert!(text.options.auto_resize);
    let line = &scene.elements[2];
    assert_eq!(line.points().unwrap(), [[0., 0.], [5., 40.]]);
    assert!(geometry::arrowhead_at(line, false).is_some());
    let rotated = &scene.elements[3];
    assert_eq!(rotated.angle, 0.);
    assert_eq!(drawing::linear::vertices(rotated), [[25., 20.], [25., 40.]]);
    assert!(matches!(&rotated.kind, ElementKind::Line { properties, .. }
        if !properties.polygon && properties.start_binding.is_none()));
    assert!(
        matches!(&scene.elements[4].kind, ElementKind::Text(t) if t.font_size == 20. && t.font_family.id() == 5)
    );
    let path = Path::new("legacy.excalidraw");
    let saved = file_format::encode(path, &scene, &loaded.container, limits).unwrap();
    assert_eq!(
        file_format::decode(path, &saved, limits).unwrap().scene,
        scene
    );
}

#[test]
fn editing_a_mixed_board_keeps_opaque_metadata_and_unavailable_images() {
    let mut value = json!({
        "type":"excalidraw","plugin":{"version":3},"source":"x".repeat(1200),
        "appState":{"viewBackgroundColor":"#ffffff","gridModeEnabled":true,"gridSize":2048,"lockedMultiSelections":{"g":true},"plugin":{"flag":1}},
        "elements":[
            {"type":"magicframe","id":"frame","name":"界".repeat(200),"width":300,"height":200},
            {"type":"iframe","id":"embed","frameId":"frame","locked":true,"groupIds":["g"],
             "link":"obsidian://open?vault=test","customData":{"generationData":{"html":"<script>ignored()</script>"}}},
            {"type":"image","id":"pending","fileId":"missing","status":"pending"},
            {"type":"image","id":"error","fileId":null,"status":"error"},
            {"type":"image","id":"vector","fileId":"svg","status":"saved"},
            {"type":"rectangle","id":"edit","roughness":-1,"future":{"items":[1,true,null]},
             "customData":{"plugin":["opaque"]},"hasTextLink":true,"moveMidPointsWithElement":true}
        ],
        "files":{"svg":{"id":"svg","mimeType":"image/svg+xml","dataURL":"data:image/svg+xml,<svg/>"},
                 "orphan":{"id":"orphan","mimeType":"image/png","dataURL":"not an image"}}
    });
    for e in value["elements"].as_array_mut().unwrap() {
        e["x"] = json!(0);
        e["y"] = json!(0);
        e["width"] = json!(120);
        e["height"] = json!(80);
    }
    let limits = Limits::default();
    for name in ["board.excalidraw", "board.excalidraw.md"] {
        let path = Path::new(name);
        let bytes = if file_format::is_markdown(path) {
            format!("## Drawing\n```json\n{value}\n```\n").into_bytes()
        } else {
            serde_json::to_vec(&value).unwrap()
        };
        let loaded = file_format::decode(path, &bytes, limits).unwrap();
        let mut doc = Document::new(loaded.scene);
        let mut edited = doc.scene().clone();
        assert!(edited.elements[0].is_frame());
        assert!(edited.elements[1].is_embed());
        edited.elements[5].geometry.x += 50.;
        assert!(doc.commit(edited).unwrap());
        let saved = file_format::encode(path, doc.scene(), &loaded.container, limits).unwrap();
        let reopened = file_format::decode(path, &saved, limits).unwrap().scene;
        assert_eq!(doc.scene(), &reopened);
        let json: Value =
            serde_json::from_slice(&excalidraw::encode(&reopened, limits).unwrap()).unwrap();
        for key in ["files", "plugin", "appState", "source"] {
            assert_eq!(json[key], value[key]);
        }
        for (i, fields) in [
            (1, &["type", "link", "locked", "customData"][..]),
            (
                5,
                &[
                    "future",
                    "customData",
                    "hasTextLink",
                    "moveMidPointsWithElement",
                ][..],
            ),
        ] {
            for field in fields {
                assert_eq!(json["elements"][i][*field], value["elements"][i][*field]);
            }
        }
        let copy = excalidraw::encode_clipboard(&reopened, limits).unwrap();
        let pasted = excalidraw::decode_clipboard(&copy, limits).unwrap();
        assert_eq!(pasted.elements, reopened.elements);
        let mut after_delete = reopened.clone();
        relations::remove(&mut after_delete, &["edit".to_owned()].into());
        assert_eq!(after_delete.files, reopened.files);
    }
}

#[test]
fn long_freehand_recomputes_bounds_without_discarding_samples() {
    let points: Vec<_> = (0..17000).map(|i| [i, i % 10]).collect();
    let value = json!({"type":"excalidraw","elements":[{
        "id":"ink","type":"freedraw","x":0,"y":0,"width":1,"height":1,
        "points":points,"pressures":[],"simulatePressure":true
    }]});
    let limits = Limits::default();
    let scene = excalidraw::decode(&serde_json::to_vec(&value).unwrap(), limits).unwrap();
    let e = &scene.elements[0];
    assert_eq!((e.geometry.width, e.geometry.height), (16999., 9.));
    assert!(matches!(&e.kind, ElementKind::FreeDraw(s) if s.points.len() == points.len()));
    let saved = excalidraw::encode(&scene, limits).unwrap();
    assert_eq!(excalidraw::decode(&saved, limits).unwrap(), scene);
}
