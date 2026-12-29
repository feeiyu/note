use drawing::{
    ElementKind, FillStyle, Limits, StrokeStyle, excalidraw, file_format, geometry, linear,
    relations,
};
use serde_json::{Value, json};
use std::path::Path;

fn decode(value: &Value) -> drawing::Scene {
    excalidraw::decode(&serde_json::to_vec(value).unwrap(), Limits::default()).unwrap()
}

fn encoded(scene: &drawing::Scene) -> Value {
    serde_json::from_slice(&excalidraw::encode(scene, Limits::default()).unwrap()).unwrap()
}

#[test]
fn defaults_and_bounded_projections_keep_the_imported_values_until_edited() {
    let source = json!({"type":"excalidraw", "appState":{"gridSize":0,"gridStep":0},
    "elements":[
        {"type":"rectangle","id":"r","width":100,"height":50,"groupIds":["","inner","inner","outer"],
         "strokeWidth":50,"strokeStyle":"future-stroke","fillStyle":"future-fill",
         "roundness":{"type":500,"value":4,"other":{"unit":"em"}},"seed":4294967295u64,"versionNonce":4294967295u64},
        {"type":"text","id":"t","width":180,"height":700,"originalText":"large","fontSize":600,
         "baseFontSize":-1,"lineHeight":0,"opacity":201},
        {"type":"arrow","id":"a","width":100,"height":0,"elbowed":false,"fixedSegments":[{"legacy":1}],
         "startIsSpecial":true,"endIsSpecial":false,"startArrowhead":"future-start","endArrowhead":"future-end"},
        {"type":"stickynote","id":"paper","width":250,"height":300,"maxHeight":250,"noteEmptyFont":{"fixed":false,"size":-1}},
        {"type":"frame","id":"frame","name":"A\nB\tC","width":100,"height":100}
    ]});
    let mut scene = decode(&source);
    assert_eq!(scene.settings.grid_size, None);
    assert_eq!(scene.settings.grid_step, None);
    let r = &scene.elements[0];
    assert_eq!(r.group_ids, ["inner", "outer"]);
    assert_eq!((r.geometry.x, r.geometry.y), (0., 0.));
    assert_eq!(r.style.stroke_width, 32.);
    assert_eq!(r.style.fill_style, FillStyle::Solid);
    assert_eq!(r.style.stroke_style, StrokeStyle::Solid);
    assert_eq!(scene.elements[1].style.opacity, 100.);
    assert!(matches!(&scene.elements[1].kind, ElementKind::Text(t)
        if t.text=="large" && t.font_size==512. && t.line_height()==1.25 && t.options.base_font_size==Some(512.)));
    assert!(
        matches!(scene.elements[3].kind,ElementKind::StickyNote{base_height:250.,empty_font:Some(f)} if f.size==drawing::StickyNoteFont::DEFAULT_SIZE)
    );
    scene.elements[0].geometry.x += 17.;
    let saved = encoded(&scene);
    for (index, fields) in [
        (
            0,
            &[
                "roundness",
                "strokeStyle",
                "fillStyle",
                "seed",
                "versionNonce",
            ][..],
        ),
        (
            2,
            &[
                "fixedSegments",
                "startIsSpecial",
                "endIsSpecial",
                "startArrowhead",
                "endArrowhead",
            ][..],
        ),
        (4, &["name"][..]),
    ] {
        for &field in fields {
            assert_eq!(
                saved["elements"][index][field],
                source["elements"][index][field]
            );
        }
    }
    assert_eq!(saved["elements"][0]["strokeWidth"].as_f64(), Some(50.));
    assert_eq!(saved["elements"][1]["fontSize"].as_f64(), Some(600.));
    assert_eq!(decode(&saved), scene);
    scene.elements[0].style.stroke_width = 3.;
    scene.elements[0].style.fill_style = FillStyle::Zigzag;
    scene.elements[0]
        .attributes
        .extensions
        .edited("strokeStyle");
    let edited = encoded(&scene);
    assert_eq!(edited["elements"][0]["strokeWidth"].as_f64(), Some(3.));
    assert_eq!(edited["elements"][0]["strokeStyle"], "solid");
    assert_eq!(edited["elements"][0]["fillStyle"], "zigzag");
}

#[test]
fn file_clipboard_and_markdown_repair_the_same_graph_without_relayout() {
    let mut value = json!({"type":"excalidraw","elements":[
        {"type":"rectangle","id":"owner","x":40,"y":60,"width":130,"height":55,"angle":0.3,
         "frameId":"frame","groupIds":["g"],"boundElements":[{"id":"edge","type":"arrow","extra":17},
         {"id":"edge","type":"arrow"},{"id":"deleted","type":"text"}]},
        {"type":"rectangle","id":"other","width":22,"height":20,"frameId":"deleted"},
        {"type":"text","id":"label001","x":54,"y":70,"width":40,"height":25,"text":"keep",
         "groupIds":["stale"],"angle":1,"containerId":"owner"},
        {"type":"arrow","id":"edge","x":170,"y":80,"width":50,"height":40,
         "points":[[0,0],[10,0],[10,40],[50,40]],"elbowed":true,
         "fixedSegments":[{"index":2,"start":[10,0],"end":[10,40],"plugin":"pinned"}],
         "startBinding":{"elementId":"owner","mode":"orbit","fixedPoint":[100,0.2],"extra":[1,2]},
         "endBinding":{"elementId":"deleted","focus":0,"gap":0}},
        {"type":"frame","id":"frame","width":400,"height":400}
    ]});
    let scene = decode(&value);
    let label = &scene.elements[1];
    assert_eq!(label.id, "label001");
    assert_eq!(
        (label.geometry.x, label.geometry.y, label.angle),
        (54., 70., 0.3)
    );
    assert_eq!(label.group_ids, ["g"]);
    assert_eq!(label.frame_id(), Some("frame"));
    assert_eq!(scene.elements[2].frame_id(), None);
    let saved = encoded(&scene);
    let edge = &saved["elements"][3];
    assert!(edge["endBinding"].is_null());
    assert_eq!(edge["startBinding"]["extra"], json!([1, 2]));
    let p = geometry::rotate_point([170., 80.], geometry::center(&scene.elements[0]), -0.3);
    assert_eq!(
        edge["startBinding"]["fixedPoint"],
        json!([(p[0] - 40.) / 130., (p[1] - 60.) / 55.])
    );
    assert_eq!(edge["fixedSegments"][0]["plugin"], "pinned");
    assert_eq!(
        saved["elements"][0]["boundElements"],
        json!([
        {"type":"text","id":"label001"},{"type":"arrow","id":"edge","extra":17}])
    );
    let limits = Limits::default();
    for name in ["graph.excalidraw", "graph.excalidraw.md"] {
        let path = Path::new(name);
        let bytes = if file_format::is_markdown(path) {
            format!("## Drawing\n```json\n{value}\n```\n").into_bytes()
        } else {
            serde_json::to_vec(&value).unwrap()
        };
        let loaded = file_format::decode(path, &bytes, limits).unwrap();
        assert_eq!(loaded.scene, scene);
        let bytes = file_format::encode(path, &scene, &loaded.container, limits).unwrap();
        assert_eq!(
            file_format::decode(path, &bytes, limits).unwrap().scene,
            scene
        );
    }
    value["type"] = json!("excalidraw/clipboard");
    let clipboard =
        excalidraw::decode_clipboard(&serde_json::to_vec(&value).unwrap(), limits).unwrap();
    assert_eq!(clipboard, scene);
    let mut i = 0;
    let mut copy = relations::duplicate(&clipboard, || {
        i += 1;
        format!("copy-{i}")
    });
    linear::move_segment(&mut copy.elements[3], 1, [180., 120.]);
    let exported = encoded(&copy);
    assert_eq!(
        exported["elements"][3]["fixedSegments"][1]["plugin"],
        "pinned"
    );
    assert_eq!(
        exported["elements"][3]["startBinding"]["extra"],
        json!([1, 2])
    );
    assert_eq!(exported["elements"][0]["boundElements"][1]["extra"], 17);
    assert_eq!(exported["elements"][0]["boundElements"][1]["id"], "copy-4");
}

#[test]
fn damaged_samples_and_crops_do_not_hide_other_records() {
    let source = json!({"type":"excalidraw","elements":[
        {"type":"freedraw","id":"pen","width":0,"height":0,"points":[[0,0],[20,40]]},
        {"type":"freedraw","id":"ink","width":20,"height":40,"points":[[0,0],[20,40],[35,9]],
         "pressures":[-1,2],"strokeOptions":{"variability":"variable","streamline":2,"plugin":42}},
        {"type":"image","id":"pic","fileId":"asset","width":50,"height":50,"crop":{
          "x":-5,"y":1,"width":40,"height":60,"naturalWidth":50,"naturalHeight":50,"plugin":"crop"}},
        {"type":"image","id":"pic2","width":100,"height":75,"crop":{
          "x":200,"y":0,"width":50,"height":60,"naturalWidth":50,"naturalHeight":50}},
        {"type":"stickynote","id":"paper","width":200,"height":210},
        {"type":"rectangle","id":"shape","width":100,"height":60,"strokeSharpness":"round",
         "fillStyle":"zigzag","backgroundColor":"rgba(255, 0, 0, 0.4)","boundElementIds":["link"]},
        {"type":"arrow","id":"link","width":25,"height":0,"points":[],
         "startBinding":{"elementId":"shape","focus":1.2,"gap":-5,"plugin":"anchor"}}
    ],"files":{"asset":{"mimeType":"image/png","dataURL":"data:image/png;base64,invalid"}}});
    let scene = decode(&source);
    assert!(
        matches!(&scene.elements[0].kind,ElementKind::FreeDraw(s) if s.simulate_pressure && s.pressures.is_empty())
    );
    assert!(
        matches!(&scene.elements[1].kind,ElementKind::FreeDraw(s) if s.pressures==[0.,1.,0.5] && s.stroke_options.streamline==1.)
    );
    assert!(
        matches!(&scene.elements[2].kind,ElementKind::Image(i) if i.crop.as_ref().is_some_and(|c| c.x==0. && c.width==35. && c.height==49.))
    );
    assert!(matches!(&scene.elements[3].kind,ElementKind::Image(i) if i.crop.is_none()));
    assert!(matches!(
        scene.elements[4].kind,
        ElementKind::StickyNote {
            base_height: 210.,
            ..
        }
    ));
    assert_eq!(scene.elements[5].style.roundness.unwrap().kind, 1);
    let paths = geometry::hatch_paths(&scene.elements[5]);
    assert!(paths.len() >= 2 && paths[0][1] == paths[1][1] && paths[0][0] != paths[1][0]);
    let saved = encoded(&scene);
    assert_eq!(saved["files"]["asset"]["id"], "asset");
    assert_eq!(saved["elements"][1]["strokeOptions"]["plugin"], 42);
    assert_eq!(saved["elements"][2]["crop"]["plugin"], "crop");
    assert_eq!(
        saved["elements"][5]["boundElements"],
        json!([{"type":"arrow","id":"link"}])
    );
    assert_eq!(
        saved["elements"][6]["startBinding"],
        json!({"elementId":"shape","focus":1.0,"gap":0.0,"plugin":"anchor"})
    );
    assert_eq!(decode(&saved), scene);
}

#[test]
fn deleted_targets_detach_in_both_files_and_selections() {
    let mut value = json!({"type":"excalidraw","elements":[
        {"type":"rectangle","id":"lost","isDeleted":true},
        {"type":"frame","id":"old-frame","isDeleted":true},
        {"type":"text","id":"label","x":3,"y":4,"width":40,"height":50,
         "text":"soft\nwrap","originalText":"soft wrap","containerId":"lost","frameId":"old-frame"},
        {"type":"arrow","id":"link","width":120,"height":0,"endBinding":{"elementId":"lost","gap":1,"focus":0}}
    ]});
    let limits = Limits::default();
    let scene = file_format::decode(
        Path::new("example.excalidraw"),
        &serde_json::to_vec(&value).unwrap(),
        limits,
    )
    .unwrap()
    .scene;
    value["type"] = json!("excalidraw/clipboard");
    assert_eq!(
        excalidraw::decode_clipboard(&serde_json::to_vec(&value).unwrap(), limits).unwrap(),
        scene
    );
    assert_eq!(scene.elements.len(), 2);
    assert_eq!(scene.elements[0].frame_id(), None);
    assert!(matches!(&scene.elements[0].kind, ElementKind::Text(t)
        if t.container_id.is_none() && t.text=="soft wrap" && t.displayed()=="soft\nwrap"));
    assert!(matches!(
        scene.elements[1].kind,
        ElementKind::Arrow {
            end_binding: None,
            ..
        }
    ));
    assert_eq!(decode(&encoded(&scene)), scene);
}

#[test]
fn invisible_records_become_tombstones_on_file_save_not_on_open() {
    let value = json!({"type":"excalidraw","elements":[
        {"type":"text","id":"empty","width":20,"height":25,"text":""},
        {"type":"rectangle","id":"tiny","width":0,"height":0,"plugin":{"data":7}},
        {"type":"text","id":"space","width":0,"height":25,"text":"  "},
        {"type":"arrow","id":"arrow","width":50,"height":0,"startBinding":{"elementId":"tiny","gap":5,"focus":0}}
    ]});
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("board.excalidraw");
    let bytes = serde_json::to_vec(&value).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let scene = drawing::persistence::read(&path, Limits::default()).unwrap();
    assert_eq!(scene.elements.len(), 2);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    drawing::persistence::save(&scene, &path, Limits::default()).unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["elements"][0]["isDeleted"], true);
    assert_eq!(saved["elements"][1]["isDeleted"], true);
    assert_eq!(saved["elements"][1]["plugin"]["data"], 7);
    assert_eq!(saved["elements"][2]["text"], "  ");
    assert!(saved["elements"][3]["startBinding"].is_null());
    assert_eq!(
        drawing::persistence::read(&path, Limits::default()).unwrap(),
        scene
    );
}
