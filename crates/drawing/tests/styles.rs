use drawing::{
    Arrowheads, ElementKind, Limits, Roundness, StrokeStyle, excalidraw, geometry, relations,
};
use std::collections::HashSet;

fn scene() -> drawing::Scene {
    excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap()
}

#[test]
fn strokes_corners_and_arrowheads_roundtrip_without_losing_style() {
    let mut scene = scene();
    for (i, e) in scene.elements.iter_mut().enumerate() {
        e.style.stroke_style =
            [StrokeStyle::Solid, StrokeStyle::Dashed, StrokeStyle::Dotted][i % 3];
        e.style.roundness = Roundness::for_kind(&e.kind);
        if let ElementKind::Arrow { heads, .. } = &mut e.kind {
            *heads = Arrowheads {
                start: drawing::Arrowhead::Arrow,
                end: drawing::Arrowhead::None,
            };
        }
        if matches!(e.kind, ElementKind::Line { .. }) {
            // A two-point line can retain background/roundness settings without
            // inventing a filled area or an extra bend.
            e.style.background_color = "#ffc9c9".into();
        }
    }
    let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["elements"][0]["roundness"]["type"], 3);
    assert_eq!(json["elements"][2]["roundness"]["type"], 2);
    assert_eq!(json["elements"][5]["startArrowhead"], "arrow");
    assert!(json["elements"][5]["endArrowhead"].is_null());
    assert_eq!(
        excalidraw::decode(&bytes, Limits::default()).unwrap(),
        scene
    );
}

#[test]
fn official_ellipse_roundness_survives_import_without_changing_geometry() {
    use serde_json::{Value, json};

    let limits = Limits::default();
    let mut file: Value = serde_json::from_slice(include_bytes!(
        "../../../tests/fixtures/drawings/basic.excalidraw"
    ))
    .unwrap();
    // Reproduce the reported index with the ellipse record that the official
    // editor can write when its current corner style is round.
    let elements = file["elements"].as_array_mut().unwrap();
    elements.swap(1, 3);
    let index = elements[1]["index"].take();
    elements[1]["index"] = elements[3]["index"].take();
    elements[3]["index"] = index;
    assert_eq!(file["elements"][3]["type"], "ellipse");
    file["elements"][3]["roundness"] = json!({"type": 2});
    let imported = excalidraw::decode(&serde_json::to_vec(&file).unwrap(), limits).unwrap();
    let ellipse = &imported.elements[3];
    let original = scene();
    let plain = &original.elements[1];
    assert_eq!(geometry::outline(ellipse), geometry::outline(plain));
    let toward = [ellipse.geometry.x + 123., ellipse.geometry.y + 67.];
    assert_eq!(
        relations::boundary(ellipse, toward, 4.),
        relations::boundary(plain, toward, 4.)
    );

    let bytes = excalidraw::encode(&imported, limits).unwrap();
    let saved: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved["elements"][3]["roundness"], json!({"type": 2}));
    assert_eq!(excalidraw::decode(&bytes, limits).unwrap(), imported);
    let clipboard = excalidraw::encode_clipboard(&imported, limits).unwrap();
    assert_eq!(
        excalidraw::decode_clipboard(&clipboard, limits)
            .unwrap()
            .elements,
        imported.elements
    );
}

#[test]
fn radius_algorithms_and_invalid_styles_do_not_silently_change() {
    for radius in [
        Roundness {
            kind: 1,
            value: None,
        },
        Roundness {
            kind: 2,
            value: None,
        },
        Roundness {
            kind: 3,
            value: None,
        },
        Roundness {
            kind: 3,
            value: Some(12.),
        },
    ] {
        let mut scene = scene();
        scene.elements[0].style.roundness = Some(radius);
        let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
        assert_eq!(
            excalidraw::decode(&bytes, Limits::default()).unwrap(),
            scene
        );
    }
    for (index, radius) in [
        (
            3,
            Roundness {
                kind: 3,
                value: None,
            },
        ), // text has no corner style
        (
            0,
            Roundness {
                kind: 99,
                value: None,
            },
        ),
        (
            0,
            Roundness {
                kind: 3,
                value: Some(-1.),
            },
        ),
        (
            0,
            Roundness {
                kind: 2,
                value: Some(4.),
            },
        ),
    ] {
        let mut scene = scene();
        scene.elements[index].style.roundness = Some(radius);
        assert!(excalidraw::encode(&scene, Limits::default()).is_err());
    }
}

#[test]
fn rounded_geometry_hit_and_binding_share_outline_without_changing_control_bounds() {
    let mut e = scene().elements[0].clone();
    let bounds = geometry::bounds(&e);
    let corner = [e.geometry.x, e.geometry.y];
    assert!(geometry::hit(&e, corner, 0.));
    e.style.roundness = Roundness::for_kind(&e.kind);
    assert_eq!(geometry::bounds(&e), bounds);
    assert!(!geometry::hit(&e, corner, 0.));
    assert!(geometry::hit(&e, geometry::center(&e), 0.));
    let bound = relations::boundary(&e, corner, 0.);
    assert!(geometry::hit(&e, bound, 0.01));
    let center = geometry::center(&e);
    geometry::rotate(&mut e, center, 0.7);
    let rotated_corner = geometry::rotate_point(corner, center, 0.7);
    assert!(!geometry::hit(&e, rotated_corner, 0.));
}

#[test]
fn dash_phase_continues_at_corners_and_is_independent_of_tessellation() {
    let paths = geometry::stroke_paths(&[[0., 0.], [6., 0.], [6., 24.]], StrokeStyle::Dashed, 2.);
    assert_eq!(paths[0], [[0., 0.], [6., 0.], [6., 2.]]);
    assert_eq!(paths[1], [[6., 12.], [6., 20.]]);
    for style in [StrokeStyle::Dashed, StrokeStyle::Dotted] {
        let full = geometry::stroke_paths(&[[0., 0.], [100., 0.]], style, 2.);
        let split = geometry::stroke_paths(&[[0., 0.], [3., 0.], [50., 0.], [100., 0.]], style, 2.);
        assert_eq!(full.len(), split.len());
        for (a, b) in full.iter().zip(split) {
            assert_eq!(a.first(), b.first());
            assert_eq!(a.last(), b.last());
        }
    }
}

#[test]
fn closed_outlines_have_exact_seams_and_dashes_join_across_them() {
    let original = scene();
    for index in [0, 1, 2] {
        let mut element = original.elements[index].clone();
        // In particular, tiny ellipses must not rely on sin(TAU) rounding to zero.
        for extent in [0.01, 1., 160., 50_000.] {
            element.geometry.width = extent;
            element.geometry.height = extent;
            for angle in [0., 0.3, std::f64::consts::FRAC_PI_2] {
                element.angle = angle;
                let points = geometry::outline(&element);
                assert_eq!(points.first(), points.last());
            }
        }
    }
    let square = [[0., 0.], [10., 0.], [10., 10.], [0., 10.], [0., 0.]];
    let paths = geometry::stroke_paths(&square, StrokeStyle::Dashed, 2.);
    assert_eq!(paths.len(), 2);
    assert_eq!(paths[0], [[0., 4.], [0., 0.], [8., 0.]]);
    // Open paths retain independent end caps.
    let open = geometry::stroke_paths(&square[..4], StrokeStyle::Dashed, 2.);
    assert_eq!(open[0], [[0., 0.], [8., 0.]]);
}

#[test]
fn arrowhead_hit_testing_handles_both_ends() {
    let mut e = scene().elements[5].clone();
    if let ElementKind::Arrow { heads, .. } = &mut e.kind {
        *heads = Arrowheads {
            start: drawing::Arrowhead::Arrow,
            end: drawing::Arrowhead::None,
        };
    }
    assert!(geometry::arrowhead(&e).is_none());
    let head = geometry::arrowhead_at(&e, true).unwrap();
    assert!(geometry::hit(&e, head[0], 0.01));
}

#[test]
fn open_arrowhead_matches_official_size_angle_and_short_arrow_limit() {
    let mut e = scene().elements[5].clone();
    geometry::set_endpoints(&mut e, [0., 0.], [100., 0.]);
    for width in [1., 2., 4., 8.] {
        e.style.stroke_width = width;
        let head = geometry::arrowhead(&e).unwrap();
        assert_eq!(head[1], [100., 0.]);
        for wing in [head[0], head[2]] {
            assert!(((wing[0] - 100.).hypot(wing[1]) - 25.).abs() < 1e-9);
            assert!((wing[0] - (100. - 25. * 20_f64.to_radians().cos())).abs() < 1e-9);
            assert!((wing[1].abs() - 25. * 20_f64.to_radians().sin()).abs() < 1e-9);
        }
    }
    geometry::set_endpoints(&mut e, [20., 0.], [0., 0.]);
    if let ElementKind::Arrow { heads, .. } = &mut e.kind {
        heads.start = drawing::Arrowhead::Arrow;
    }
    let head = geometry::arrowhead(&e).unwrap();
    assert!((head[0][0] - 10. * 30_f64.to_radians().cos()).abs() < 1e-9);
    assert!((head[0][1].abs() - 5.).abs() < 1e-9);
    let start = geometry::arrowhead_at(&e, true).unwrap();
    assert!((start[0][0] + head[0][0] - 20.).abs() < 1e-9);
    assert!(geometry::hit(&e, head[0], 0.));
    geometry::set_endpoints(&mut e, [0., 0.], [0., 0.]);
    assert!(geometry::arrowhead(&e).is_none());
}

#[test]
fn arrowhead_wings_have_independent_dense_dots_but_dashed_heads_stay_solid() {
    let head = [[0., 0.], [25., 0.], [25., 25.]];
    let solid = geometry::arrowhead_paths(head, StrokeStyle::Solid, 2.);
    assert_eq!(solid, vec![vec![head[0], head[1]], vec![head[2], head[1]]]);
    assert_eq!(
        geometry::arrowhead_paths(head, StrokeStyle::Dashed, 2.),
        solid
    );
    let dots = geometry::arrowhead_paths(head, StrokeStyle::Dotted, 2.);
    assert_eq!(dots.len(), 8);
    assert_eq!(dots[0], [[0., 0.], [1.5, 0.]]);
    assert_eq!(dots[1], [[7.5, 0.], [9., 0.]]);
    assert_eq!(dots[4], [[25., 25.], [25., 23.5]]);
}

#[test]
fn one_step_layers_move_over_a_whole_group_and_preserve_order() {
    let mut scene = scene();
    let id = scene.elements[0].id.clone();
    let neighbors = HashSet::from([scene.elements[1].id.clone(), scene.elements[2].id.clone()]);
    for e in &mut scene.elements {
        if neighbors.contains(&e.id) {
            e.group_ids.push("neighbors".into());
        }
    }
    let before: Vec<_> = scene.elements.iter().map(|e| e.id.clone()).collect();
    relations::layer_step(&mut scene, &HashSet::from([id.clone()]), true);
    assert_eq!(scene.elements[2].id, id);
    assert_eq!(scene.elements[0].id, before[1]);
    assert_eq!(scene.elements[1].id, before[2]);
    relations::layer_step(&mut scene, &HashSet::from([id]), false);
    assert_eq!(
        scene
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>(),
        before
    );
}
