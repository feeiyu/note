use drawing::{
    ArrowType, Arrowhead, Arrowheads, BindMode, BindingAnchor, ElbowRouting, Element, ElementKind,
    FixedAnchor, Geometry, Limits, PointBinding, Scene, Text, TextAlign, VerticalAlign, excalidraw,
    geometry, linear, relations, validate,
};

fn arrow(points: &[[f64; 2]], kind: ArrowType) -> Element {
    let mut e = Element::new(
        "arrow",
        Geometry {
            x: 0.,
            y: 0.,
            width: 1.,
            height: 1.,
        },
        ElementKind::Arrow {
            points: vec![],
            heads: Arrowheads::default(),
            start_binding: None,
            end_binding: None,
            elbow: (kind == ArrowType::Elbow).then(ElbowRouting::default),
        },
    );
    e.style.roundness = (kind == ArrowType::Curved).then_some(drawing::Roundness {
        kind: 2,
        value: None,
    });
    linear::set_vertices(&mut e, points);
    e
}

fn node(id: &str, x: f64, y: f64) -> Element {
    Element::new(
        id,
        Geometry {
            x,
            y,
            width: 100.,
            height: 80.,
        },
        ElementKind::Rectangle,
    )
}

fn binding(id: &str, point: [f64; 2], mode: BindMode) -> PointBinding {
    PointBinding {
        element_id: id.into(),
        anchor: BindingAnchor::Fixed(FixedAnchor {
            fixed_point: point,
            mode,
        }),
    }
}

fn roundtrip(scene: &Scene) {
    validate(scene, Limits::default()).unwrap();
    let bytes = excalidraw::encode(scene, Limits::default()).unwrap();
    assert_eq!(
        excalidraw::decode(&bytes, Limits::default()).unwrap(),
        *scene
    );
}

#[test]
fn editable_vertices_and_all_marker_styles_roundtrip_without_tessellation() {
    for kind in [ArrowType::Straight, ArrowType::Curved, ArrowType::Elbow] {
        for head in Arrowhead::ALL {
            let mut e = arrow(
                &[[100., 100.], [200., 100.], [200., 200.], [300., 200.]],
                kind,
            );
            if let ElementKind::Arrow { heads, .. } = &mut e.kind {
                *heads = Arrowheads {
                    start: head,
                    end: head,
                };
            }
            let scene = Scene {
                elements: vec![e.clone()],
                ..Default::default()
            };
            roundtrip(&scene);
            assert_eq!(e.points().unwrap().len(), 4);
            assert_eq!(linear::flatten(&e).len() > 4, kind != ArrowType::Straight);
            for start in [false, true] {
                let markers = linear::markers(&e, start);
                assert_eq!(markers.is_empty(), head == Arrowhead::None);
                for marker in markers {
                    assert!(marker.points.iter().flatten().all(|p| p.is_finite()));
                    assert!(geometry::hit(&e, marker.points[0], 1.));
                }
            }
        }
    }
}

#[test]
fn curves_share_hit_label_and_bounds_geometry_but_preserve_control_points() {
    let e = arrow(
        &[[0., 0.], [100., 100.], [200., 0.], [300., 100.]],
        ArrowType::Curved,
    );
    let path = linear::flatten(&e);
    let bounds = geometry::bounds(&e);
    for p in &path {
        assert!(geometry::contains(&bounds, *p));
        assert!(geometry::hit(&e, *p, 0.1));
    }
    for fraction in [0., 0.2, 0.5, 0.8, 1.] {
        let p = linear::point_at(&e, fraction);
        assert!((linear::nearest_fraction(&e, p) - fraction).abs() < 1e-8);
    }
    let mut moved = e.clone();
    geometry::transform(&mut moved, [0., 0.], [2., 0.5], [10., -20.]);
    assert_eq!(moved.points().unwrap().len(), 4);
    roundtrip(&Scene {
        elements: vec![moved],
        ..Default::default()
    });
}

#[test]
fn web_elbow_heads_fit_each_terminal_leg_without_moving_the_tip() {
    // Node B's two short exits. Reference wing lengths from Excalidraw
    // getArrowheadPoints (65d0ecd9), before applying sketch jitter.
    for dx in [-89.76, 155.96] {
        let mut e = arrow(
            &[[0., 0.], [0., 12.], [dx, 12.], [dx, 270.]],
            ArrowType::Elbow,
        );
        if let ElementKind::Arrow { heads, .. } = &mut e.kind {
            heads.start = Arrowhead::Arrow;
        }
        for (width, expected) in [(1., 9.08882907952937), (2., 7.952725444588198), (4., 6.)] {
            e.style.stroke_width = width;
            let short = geometry::arrowhead_at(&e, true).unwrap();
            assert_eq!(short[1], [0., 0.]);
            for wing in [short[0], short[2]] {
                assert!((linear::distance(wing, short[1]) - expected).abs() < 1e-8);
                assert!((wing[0].abs() - expected * 0.5).abs() < 1e-8);
                assert!(wing[1] < 12.);
                assert!(geometry::hit(&e, wing, 0.));
            }
            let long = geometry::arrowhead_at(&e, false).unwrap();
            assert_eq!(long[1], [dx, 270.]);
            assert!((linear::distance(long[0], long[1]) - 25.).abs() < 1e-8);
        }
        assert!(!geometry::hit(&e, [8.55, 23.49], 0.));
    }
}

#[test]
fn short_ends_use_local_turn_and_clearance_not_total_length() {
    let mut e = arrow(&[[0., 0.], [24., 10.], [24., 17.]], ArrowType::Straight);
    e.style.stroke_width = 2.;
    for (head, expected) in [
        (Arrowhead::Arrow, 7.082313094984413),
        (Arrowhead::Triangle, 9.586193541462404),
        (Arrowhead::Diamond, 3.5),
        (Arrowhead::Bar, 10.5),
    ] {
        if let ElementKind::Arrow { heads, .. } = &mut e.kind {
            heads.end = head;
        }
        let markers = linear::markers(&e, false);
        let wing = markers[0].points[usize::from(head == Arrowhead::Diamond)];
        assert!(
            (linear::distance(wing, [24., 17.]) - expected).abs() < 1e-8,
            "{head:?}"
        );
    }
    let curved = arrow(&[[0., 0.], [24., 10.], [24., 17.]], ArrowType::Curved);
    let head = geometry::arrowhead(&curved).unwrap();
    assert!((linear::distance(head[0], head[1]) - 3.5).abs() < 1e-8);
}

#[test]
fn short_elbow_scales_composite_markers_before_the_rounded_corner() {
    let mut e = arrow(&[[0., 0.], [70., 0.], [70., 19.]], ArrowType::Elbow);
    if let ElementKind::Arrow { heads, .. } = &mut e.kind {
        heads.end = Arrowhead::CardinalityMany;
    }
    let foot = &linear::markers(&e, false)[0];
    assert_eq!(foot.points[1], [70., 4.75]);

    let mut e = arrow(&[[0., 0.], [24., 10.], [24., 17.]], ArrowType::Straight);
    if let ElementKind::Arrow { heads, .. } = &mut e.kind {
        heads.end = Arrowhead::CardinalityOneOrMany;
    }
    let markers = linear::markers(&e, false);
    let foot = linear::distance(markers[0].points[1], [24., 17.]);
    let bar = linear::distance(markers[1].points[0], markers[1].points[1]);
    assert!(foot > 3.5 && foot <= 7.);
    assert!((bar / foot - 40. * 25_f64.to_radians().sin() / 15.).abs() < 1e-8);
}

#[test]
fn curve_midpoints_and_open_heads_use_the_rendered_geometry() {
    let e = arrow(&[[0., 0.], [100., 100.], [200., 0.]], ArrowType::Curved);
    let path = linear::flatten(&e);
    for (index, expected) in [(1, [43.75, 56.25]), (2, [156.25, 56.25])] {
        let p = linear::midpoint(&e, index);
        assert!(linear::distance(p, expected) < 1e-8);
        assert!(
            path.iter()
                .any(|sample| linear::distance(*sample, p) < 1e-8)
        );
    }
    for points in [
        vec![[0., 0.], [20., 0.]],
        vec![[200., 100.], [100., -50.], [0., 100.]],
        vec![[0., 0.], [0.0001, 0.]],
    ] {
        let mut e = arrow(&points, ArrowType::Curved);
        if let ElementKind::Arrow { heads, .. } = &mut e.kind {
            heads.start = Arrowhead::Arrow;
        }
        for start in [false, true] {
            let markers = linear::markers(&e, start);
            match geometry::arrowhead_at(&e, start) {
                Some(head) => {
                    assert_eq!(markers.len(), 1);
                    assert_eq!(markers[0].points, head);
                    assert!(!markers[0].filled);
                }
                None => assert!(markers.is_empty()),
            }
        }
    }
}

#[test]
fn imported_elbows_repair_only_diagonal_legs_and_reindex_surviving_pins() {
    let limits = Limits::default();
    let original = arrow(
        &[[5., 8.], [45., 28.], [45., 88.], [125., 88.]],
        ArrowType::Elbow,
    );
    let mut scene = Scene {
        elements: vec![original.clone()],
        ..Default::default()
    };
    if let ElementKind::Arrow {
        elbow: Some(routing),
        ..
    } = &mut scene.elements[0].kind
    {
        routing.fixed_segments = Some(vec![
            drawing::FixedSegment {
                index: 2,
                start: [40., 20.],
                end: [40., 80.],
            },
            drawing::FixedSegment {
                index: 9,
                start: [0., 0.],
                end: [0., 10.],
            },
        ]);
    }
    // Only editable import repairs geometry; model I/O is lossless and
    // invalid native edits must still fail before saving.
    assert!(excalidraw::encode(&scene, limits).is_err());
    let bytes = excalidraw::encode_model(&scene, limits).unwrap();
    assert_eq!(
        excalidraw::decode_model(&bytes, limits).unwrap().elements[0].kind,
        scene.elements[0].kind
    );
    let restored = excalidraw::decode(&bytes, limits).unwrap();
    let e = &restored.elements[0];
    assert_eq!(linear::endpoints(e), linear::endpoints(&original));
    let points = e.points().unwrap();
    assert_eq!(&points[2..], &original.points().unwrap()[1..]);
    assert!(
        points
            .windows(2)
            .all(|p| p[0][0] == p[1][0] || p[0][1] == p[1][1])
    );
    let ElementKind::Arrow {
        elbow: Some(routing),
        ..
    } = &e.kind
    else {
        panic!()
    };
    assert_eq!(
        routing.fixed_segments.as_deref().unwrap(),
        &[drawing::FixedSegment {
            index: 3,
            start: points[2],
            end: points[3],
        }]
    );
    roundtrip(&restored);
    for name in ["elbows.excalidraw", "elbows.excalidraw.md"] {
        let source = if name.ends_with(".md") {
            format!(
                "## Drawing\n```json\n{}\n```\n",
                std::str::from_utf8(&bytes).unwrap()
            )
            .into_bytes()
        } else {
            bytes.clone()
        };
        let path = std::path::Path::new(name);
        let loaded = drawing::file_format::decode(path, &source, limits).unwrap();
        assert_eq!(loaded.scene, restored);
    }
}

#[test]
fn elbow_tolerance_is_strictly_less_than_one_scene_unit() {
    for (offset, count) in [(0.999, 2), (1., 3), (-20., 3)] {
        let scene = Scene {
            elements: vec![arrow(&[[0., 0.], [80., offset]], ArrowType::Elbow)],
            ..Default::default()
        };
        let bytes = excalidraw::encode_model(&scene, Limits::default()).unwrap();
        let restored = excalidraw::decode(&bytes, Limits::default()).unwrap();
        let points = restored.elements[0].points().unwrap();
        assert_eq!(points.len(), count);
        assert_eq!(points.last(), Some(&[80., offset]));
        roundtrip(&restored);
    }
}

#[test]
fn fixed_elbow_exits_and_pinned_bends_follow_only_relative_changes() {
    let mut a = node("a", 0., 0.);
    a.geometry.width = 220.;
    let b = node("b", 240., 180.);
    let mut e = arrow(
        &[[165., 86.], [165., 98.], [290., 98.], [290., 174.]],
        ArrowType::Elbow,
    );
    let ElementKind::Arrow {
        start_binding,
        end_binding,
        elbow: Some(routing),
        ..
    } = &mut e.kind
    else {
        panic!()
    };
    *start_binding = Some(binding("a", [0.75, 1.075], BindMode::Orbit));
    *end_binding = Some(binding("b", [0.5, -0.075], BindMode::Orbit));
    routing.fixed_segments = Some(vec![drawing::FixedSegment {
        start: [0., 12.],
        end: [125., 12.],
        index: 2,
    }]);
    let mut scene = Scene {
        elements: vec![a, b, e],
        ..Default::default()
    };
    let original = scene.clone();
    relations::sync(&mut scene);
    assert_eq!(scene, original);
    let selected = ["a".to_owned()].into();
    relations::transform(&mut scene, &selected, [0., 0.], [1., 1.], [0., -4.]);
    assert_eq!(
        linear::vertices(&scene.elements[2]),
        [[165., 82.], [165., 98.], [290., 98.], [290., 174.]]
    );
    relations::transform(&mut scene, &selected, [0., -4.], [1.2, 1.], [0., 0.]);
    let points = linear::vertices(&scene.elements[2]);
    assert_eq!(points[0], [198., 82.]);
    assert_eq!(
        points[1][0], points[0][0],
        "exit must point down, not right"
    );
    assert!(points[1][1] > points[0][1] && points[1][1] <= 98.);
    assert!(
        points
            .windows(2)
            .any(|pair| pair == [[165., 98.], [290., 98.]])
    );
    assert_eq!(points.last(), Some(&[290., 174.]));
    roundtrip(&scene);
}

#[test]
fn elbow_label_offsets_use_logical_legs_and_visual_jogs_do_not_mutate_them() {
    let e = arrow(
        &[[0., 0.], [0., 12.], [126.982252, 12.], [126.982252, 91.]],
        ArrowType::Elbow,
    );
    let label = [126.982252, 45.5];
    let t = 0.7912674101559424;
    assert!(linear::distance(linear::point_at(&e, t), label) < 1e-8);
    assert!((linear::nearest_fraction(&e, label) - t).abs() < 1e-8);
    let jog = [[0., 0.], [0., 50.], [0.2, 50.], [0.2, 100.]];
    let e = arrow(&jog, ArrowType::Elbow);
    assert_eq!(linear::flatten(&e), [jog[0], jog[3]]);
    assert_eq!(linear::vertices(&e), jog);
    let turn = [jog[0], jog[1], jog[2], [0.2, 0.]];
    assert_eq!(linear::elbow_stroke_points(&turn).as_ref(), turn);
}

#[test]
fn elbow_routes_retain_pinned_segments_and_survive_node_edits() {
    let mut e = arrow(&[[105., 40.], [295., 240.]], ArrowType::Elbow);
    if let ElementKind::Arrow {
        start_binding,
        end_binding,
        ..
    } = &mut e.kind
    {
        *start_binding = Some(binding("a", [1., 0.5], BindMode::Orbit));
        *end_binding = Some(binding("b", [0., 0.5], BindMode::Orbit));
    }
    let mut scene = Scene {
        elements: vec![node("a", 0., 0.), node("b", 300., 200.), e],
        ..Default::default()
    };
    relations::sync(&mut scene);
    roundtrip(&scene);
    let e = &mut scene.elements[2];
    let points = linear::vertices(e);
    assert!(points.len() >= 3);
    linear::move_segment(e, 1, [points[0][0], -90.]);
    roundtrip(&scene);
    let fixed = match &scene.elements[2].kind {
        ElementKind::Arrow { elbow: Some(r), .. } => {
            let s = &r.fixed_segments.as_ref().unwrap()[0];
            let g = &scene.elements[2].geometry;
            [s.start, s.end].map(|p| [p[0] + g.x, p[1] + g.y])
        }
        _ => panic!(),
    };
    scene.elements[1].geometry.y += 100.;
    relations::sync(&mut scene);
    roundtrip(&scene);
    let points = linear::vertices(&scene.elements[2]);
    assert!(points.windows(2).any(|pair| pair == fixed));
    let baseline = scene.clone();
    relations::sync(&mut scene);
    assert_eq!(scene, baseline, "relationship refresh must be idempotent");
}

#[test]
fn same_node_connections_have_one_reverse_reference_and_distinct_anchors() {
    let mut e = arrow(
        &[
            [105., 40.],
            [160., 40.],
            [160., -40.],
            [50., -40.],
            [50., -5.],
        ],
        ArrowType::Elbow,
    );
    if let ElementKind::Arrow {
        start_binding,
        end_binding,
        ..
    } = &mut e.kind
    {
        *start_binding = Some(binding("a", [1., 0.5], BindMode::Orbit));
        *end_binding = Some(binding("a", [0.5, 0.], BindMode::Orbit));
    }
    let mut scene = Scene {
        elements: vec![node("a", 0., 0.), e],
        ..Default::default()
    };
    relations::sync(&mut scene);
    roundtrip(&scene);
    let json: serde_json::Value =
        serde_json::from_slice(&excalidraw::encode(&scene, Limits::default()).unwrap()).unwrap();
    assert_eq!(
        json["elements"][0]["boundElements"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_ne!(
        linear::endpoints(&scene.elements[1]).unwrap()[0],
        linear::endpoints(&scene.elements[1]).unwrap()[1]
    );
}

#[test]
fn fixed_anchors_follow_local_shape_coordinates_and_keep_unknown_binding_fields() {
    let mut target = node("node", 10., 20.);
    let inside = binding("node", [0.25, 0.75], BindMode::Inside);
    assert_eq!(
        relations::binding_point(&target, &inside, [400., 50.]),
        [35., 80.]
    );
    target.angle = std::f64::consts::FRAC_PI_2;
    let p = relations::binding_point(&target, &inside, [400., 50.]);
    assert!(
        linear::distance(
            p,
            geometry::rotate_point([35., 80.], [60., 60.], target.angle)
        ) < 1e-8
    );
    let mut e = arrow(&[[35., 80.], [300., 90.]], ArrowType::Straight);
    if let ElementKind::Arrow { start_binding, .. } = &mut e.kind {
        *start_binding = Some(inside);
    }
    let scene = Scene {
        elements: vec![target, e],
        ..Default::default()
    };
    roundtrip(&scene);
    let mut json: serde_json::Value =
        serde_json::from_slice(&excalidraw::encode(&scene, Limits::default()).unwrap()).unwrap();
    json["elements"][1]["startBinding"]["futureField"] = serde_json::json!(1);
    let restored =
        excalidraw::decode(&serde_json::to_vec(&json).unwrap(), Limits::default()).unwrap();
    let saved: serde_json::Value =
        serde_json::from_slice(&excalidraw::encode(&restored, Limits::default()).unwrap()).unwrap();
    assert_eq!(
        saved["elements"][1]["startBinding"],
        json["elements"][1]["startBinding"]
    );
}

#[test]
fn label_alignment_and_arrow_position_are_stable_on_save_and_transform() {
    let mut label = Element::new(
        "label",
        Geometry {
            x: 0.,
            y: 0.,
            width: 30.,
            height: 25.,
        },
        ElementKind::Text(Text {
            text: "label".into(),
            font_family: Default::default(),
            font_size: 20.,
            align: TextAlign::Center,
            vertical_align: VerticalAlign::Top,
            label_position: None,
            container_id: Some("node".into()),
            wrapped_text: None,
            options: Default::default(),
        }),
    );
    for (align, expected) in [
        (VerticalAlign::Top, 25.),
        (VerticalAlign::Middle, 47.5),
        (VerticalAlign::Bottom, 70.),
    ] {
        if let ElementKind::Text(text) = &mut label.kind {
            text.vertical_align = align;
        }
        let mut scene = Scene {
            elements: vec![node("node", 10., 20.), label.clone()],
            ..Default::default()
        };
        relations::sync(&mut scene);
        assert_eq!(scene.elements[1].geometry.y, expected);
        roundtrip(&scene);
    }
    let e = arrow(&[[0., 0.], [200., 200.], [400., 0.]], ArrowType::Curved);
    if let ElementKind::Text(text) = &mut label.kind {
        text.container_id = Some("arrow".into());
        text.vertical_align = VerticalAlign::Middle;
        text.label_position = Some(0.25);
    }
    let mut scene = Scene {
        elements: vec![e, label],
        ..Default::default()
    };
    relations::sync(&mut scene);
    assert!(
        linear::distance(
            geometry::center(&scene.elements[1]),
            linear::point_at(&scene.elements[0], 0.25)
        ) < 1e-8
    );
    roundtrip(&scene);
}

#[test]
fn label_mask_clips_only_crossing_shaft_portions() {
    let rect = Geometry {
        x: 40.,
        y: 10.,
        width: 20.,
        height: 20.,
    };
    let clipped = linear::outside_label(vec![vec![[0., 20.], [50., 20.], [100., 20.]]], &rect);
    assert_eq!(
        clipped,
        vec![vec![[0., 20.], [36., 20.]], vec![[64., 20.], [100., 20.]]]
    );
    assert_eq!(
        linear::outside_label(vec![vec![[0., 0.], [100., 0.]]], &rect),
        vec![vec![[0., 0.], [100., 0.]]]
    );
}

#[test]
fn path_budgets_and_routing_metadata_fail_closed() {
    let mut e = arrow(
        &[[0., 0.], [100., 0.], [100., 100.], [200., 100.]],
        ArrowType::Elbow,
    );
    if let ElementKind::Arrow { elbow: Some(r), .. } = &mut e.kind {
        r.fixed_segments
            .get_or_insert_with(Vec::new)
            .push(drawing::FixedSegment {
                start: [100., 0.],
                end: [100., 100.],
                index: 2,
            });
        r.start_is_special = Some(true);
    }
    let mut scene = Scene {
        elements: vec![e],
        ..Default::default()
    };
    roundtrip(&scene);
    if let ElementKind::Arrow { elbow: Some(r), .. } = &mut scene.elements[0].kind {
        r.fixed_segments.as_mut().unwrap()[0].index = usize::MAX;
    }
    assert!(validate(&scene, Limits::default()).is_err());
    let points: Vec<_> = (0..=2048).map(|i| [i as f64, 0.]).collect();
    scene.elements[0] = arrow(&points, ArrowType::Straight);
    roundtrip(&scene);
}

#[test]
fn growing_a_bound_obstacle_reroutes_even_when_anchors_stay_put() {
    let mut e = arrow(
        &[[105., 40.], [180., 40.], [180., 140.], [320., 140.]],
        ArrowType::Elbow,
    );
    let mut a = node("a", 0., 0.);
    let before = linear::vertices(&e);
    let ends = linear::endpoints(&e).unwrap();
    a.geometry.width = 200.;
    linear::route_elbow(&mut e, ends, [Some(&a), None], false);
    assert_ne!(linear::vertices(&e), before);
    roundtrip(&Scene {
        elements: vec![e],
        ..Default::default()
    });
}
