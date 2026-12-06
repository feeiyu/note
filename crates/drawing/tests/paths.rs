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
fn fixed_anchors_follow_local_shape_coordinates_and_reject_unknown_binding_fields() {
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
    assert!(excalidraw::decode(&serde_json::to_vec(&json).unwrap(), Limits::default()).is_err());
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
    let points: Vec<_> = (0..=linear::MAX_POINTS).map(|i| [i as f64, 0.]).collect();
    scene.elements[0] = arrow(&points, ArrowType::Straight);
    assert!(validate(&scene, Limits::default()).is_err());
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
