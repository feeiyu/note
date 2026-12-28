use drawing::{
    Element, ElementKind, FillStyle, Geometry, Limits, Scene, Style, bucket, excalidraw, frames,
    freehand, geometry, linear,
};

fn rect(id: &str, x: f64, y: f64, width: f64, height: f64) -> Element {
    Element::new(
        id,
        Geometry {
            x,
            y,
            width,
            height,
        },
        ElementKind::Rectangle,
    )
}

fn line(id: &str, points: &[[f64; 2]]) -> Element {
    let mut line = Element::new(
        id,
        linear::point_bounds(points),
        ElementKind::Line {
            points: vec![],
            properties: Default::default(),
        },
    );
    linear::set_vertices(&mut line, points);
    line
}

fn fill(scene: &mut Scene, point: [f64; 2], id: &str) {
    let style = Style {
        background_color: "#ffec99".into(),
        ..Default::default()
    };
    assert_eq!(bucket::fill(scene, point, &style, id.into()), Ok(true));
    let bytes = excalidraw::encode(scene, Limits::default()).unwrap();
    assert_eq!(
        &excalidraw::decode(&bytes, Limits::default()).unwrap(),
        scene
    );
}

#[test]
fn paint_is_a_normalized_editable_polygon_with_owner_membership() {
    let mut owner = rect("owner", 100., 120., 240., 180.);
    owner.angle = 0.3;
    owner.group_ids.push("group".into());
    owner.attributes.frame_id = Some("frame".into());
    let frame = frames::new("frame".into(), rect("", 0., 0., 600., 500.).geometry);
    let mut scene = Scene {
        elements: vec![owner.clone(), frame],
        ..Default::default()
    };
    fill(&mut scene, [220., 210.], "paint");
    let p = &scene.elements[0];
    assert_eq!(scene.elements[1], owner);
    assert_eq!(p.id, "paint");
    assert!(linear::is_polygon(p) && linear::is_closed(p));
    assert_eq!(p.points().unwrap()[0], [0., 0.]);
    assert_eq!(p.frame_id(), Some("frame"));
    assert_eq!(p.group_ids, owner.group_ids);
    assert_eq!(p.style.stroke_color, "transparent");
    assert_eq!(p.style.stroke_width, 1.);
    assert_eq!(p.style.roughness, 0.);
    assert_eq!(p.style.roundness, None);
    for (a, b) in linear::vertices(p).iter().zip(geometry::outline(&owner)) {
        assert!(linear::distance(*a, b) < 1e-6);
    }
}

#[test]
fn islands_and_a_subsequent_divider_create_distinct_regions() {
    let mut island = rect("island", 40., 40., 20., 20.);
    island.kind = ElementKind::Ellipse;
    let mut scene = Scene {
        elements: vec![rect("owner", 0., 0., 100., 100.), island],
        ..Default::default()
    };
    fill(&mut scene, [10., 10.], "outside");
    assert!(!geometry::hit(&scene.elements[0], [50., 50.], 0.));
    assert!(geometry::hit(&scene.elements[0], [15., 15.], 0.));
    let same = Style {
        background_color: "#ffec99".into(),
        ..Default::default()
    };
    assert_eq!(
        bucket::fill(&mut scene, [10., 10.], &same, "duplicate".into()),
        Ok(false)
    );
    assert_eq!(scene.elements.len(), 3);
    fill(&mut scene, [50., 50.], "inside");
    assert_eq!(scene.elements.len(), 4);
    scene
        .elements
        .push(line("divider", &[[25., -10.], [25., 110.]]));
    fill(&mut scene, [10., 10.], "left");
    let left = scene.elements.iter().find(|e| e.id == "left").unwrap();
    assert_eq!(left.geometry.width, 25.);
    assert_eq!(left.geometry.height, 100.);
}

#[test]
fn only_visible_strokes_subdivide_the_clicked_face() {
    for (opacity, style, split) in [
        (100., FillStyle::Solid, false),
        (50., FillStyle::Solid, true),
        (100., FillStyle::Hachure, true),
    ] {
        let mut owner = rect("owner", 0., 0., 100., 100.);
        owner.style.background_color = "#abc".into();
        owner.style.opacity = opacity;
        owner.style.fill_style = style;
        let mut scene = Scene {
            elements: vec![line("divider", &[[50., -100.], [50., 120.]]), owner],
            ..Default::default()
        };
        fill(&mut scene, [20., 20.], "paint");
        let p = &scene.elements[if split { 0 } else { 2 }];
        assert_eq!(p.id, "paint");
        assert_eq!(p.geometry.width, if split { 50. } else { 100. });
    }
}

#[test]
fn open_strokes_bridge_short_gaps_only_and_keep_shared_groups() {
    for gap in [0., 5., 10.] {
        let mut scene = Scene {
            elements: vec![
                line("a", &[[0., 0.], [150., 0.]]),
                line("b", &[[100., gap], [100., 100.], [0., 100.], [0., 0.]]),
            ],
            ..Default::default()
        };
        scene.elements[0].group_ids = vec!["a-group".into(), "shared".into()];
        scene.elements[1].group_ids = vec!["shared".into()];
        if gap > 6. {
            assert_eq!(
                bucket::fill(&mut scene, [50., 50.], &Style::default(), "miss".into()),
                Ok(false)
            );
            assert_eq!(scene.elements.len(), 2);
        } else {
            fill(&mut scene, [50., 50.], "paint");
            assert_eq!(scene.elements[0].group_ids, ["shared"]);
            assert_eq!(scene.elements[0].geometry.width, 100.);
        }
    }
}

#[test]
fn freedraw_loop_and_self_crossing_line_are_fillable() {
    let mut scene = Scene {
        elements: vec![
            freehand::element(
                "ink".into(),
                &[[0., 0.], [100., 0.], [100., 100.], [0., 100.], [5., 0.]],
            ),
            line(
                "cross",
                &[[200., 0.], [300., 100.], [200., 100.], [300., 0.]],
            ),
        ],
        ..Default::default()
    };
    fill(&mut scene, [35., 35.], "free");
    fill(&mut scene, [250., 85.], "lobe");
    let lobe = scene.elements.iter().find(|e| e.id == "lobe").unwrap();
    assert_eq!(lobe.geometry.height, 50.);
    assert_eq!(lobe.points().unwrap().len(), 4);
}

#[test]
fn orphan_restyles_in_place_but_a_new_visible_stroke_becomes_a_boundary() {
    let mut scene = Scene {
        elements: vec![rect("owner", 0., 0., 100., 100.)],
        ..Default::default()
    };
    fill(&mut scene, [30., 30.], "paint");
    scene.elements.pop();
    let style = Style {
        background_color: "#fff".into(),
        fill_style: FillStyle::CrossHatch,
        opacity: 70.,
        ..Default::default()
    };
    bucket::fill(&mut scene, [30., 30.], &style, "duplicate".into()).unwrap();
    assert_eq!(scene.elements.len(), 1);
    assert_eq!(scene.elements[0].style.background_color, "#fff");
    assert_eq!(scene.elements[0].style.opacity, 70.);
    assert_eq!(scene.elements[0].style.fill_style, FillStyle::CrossHatch);
    scene.elements[0].style.stroke_color = "#123".into();
    fill(&mut scene, [30., 30.], "new");
    assert_eq!(scene.elements.len(), 2);
    assert_eq!(scene.elements[0].id, "new");
}

#[test]
fn overlapping_shapes_fill_only_the_clicked_face_and_ignore_invisible_strokes() {
    let mut hidden = line("hidden", &[[70., -5.], [70., 120.]]);
    hidden.style.opacity = 0.;
    let mut scene = Scene {
        elements: vec![
            rect("left", 0., 0., 100., 100.),
            rect("right", 50., 20., 100., 100.),
            hidden,
        ],
        ..Default::default()
    };
    fill(&mut scene, [60., 60.], "overlap");
    assert_eq!(scene.elements[0].geometry.width, 50.);
    assert_eq!(scene.elements[0].geometry.height, 80.);
    fill(&mut scene, [10., 60.], "outside");
    let outside = scene.elements.iter().find(|e| e.id == "outside").unwrap();
    assert!(!geometry::hit(outside, [60., 60.], 0.));
    assert!(geometry::hit(outside, [60., 10.], 0.));
    assert!(geometry::hit(outside, [20., 70.], 0.));
}

#[test]
fn rounded_opaque_owner_keeps_its_original_shape_and_prior_paint_can_be_replaced() {
    let mut owner = rect("rounded", 10., 10., 400., 240.);
    owner.style.roundness = drawing::Roundness::for_kind(&owner.kind);
    owner.style.background_color = "#123456".into();
    let mut scene = Scene {
        elements: vec![owner.clone()],
        ..Default::default()
    };
    fill(&mut scene, [120., 60.], "paint");
    assert_eq!(scene.elements[0], owner);
    assert!(!geometry::hit(&scene.elements[1], [11., 11.], 0.));
    let style = Style {
        background_color: "#ffffff".into(),
        ..Default::default()
    };
    assert_eq!(
        bucket::fill(&mut scene, [120., 60.], &style, "duplicate".into()),
        Ok(true)
    );
    assert_eq!(scene.elements.len(), 2);
    assert_eq!(scene.elements[1].style.background_color, "#ffffff");
}

#[test]
fn overlapping_objects_do_not_split_a_group_or_separate_fill_from_its_owner() {
    let mut scene = Scene {
        elements: vec![
            rect("behind", 40., 40., 30., 30.),
            rect("neighbor", 200., 200., 30., 30.),
            rect("owner", 0., 0., 100., 100.),
        ],
        ..Default::default()
    };
    scene.elements[1].group_ids.push("g".into());
    scene.elements[2].group_ids.push("g".into());
    fill(&mut scene, [20., 20.], "paint");
    assert_eq!(scene.elements[1].id, "paint");
    assert_eq!(scene.elements[1].group_ids, ["g"]);
}

#[test]
fn full_budget_fill_from_open_lines_survives_save_copy_and_reopen() {
    // All teeth are wider than the simplification tolerance. No single
    // input line exceeds its own smaller point budget.
    let mut ring: Vec<_> = (0..1533)
        .map(|i| [f64::from(i) * 4., f64::from(i % 2) * 8.])
        .collect();
    ring.extend([[6128., 100.], [0., 100.], [0., 0.]]);
    let mut scene = Scene::default();
    for start in (0..ring.len() - 1).step_by(240) {
        let end = (start + 240).min(ring.len() - 1);
        scene
            .elements
            .push(line(&format!("edge-{start}"), &ring[start..=end]));
    }
    fill(&mut scene, [3064., 50.], "paint");
    let paint = scene.elements.iter().find(|e| e.id == "paint").unwrap();
    assert!(linear::is_polygon(paint));
    assert_eq!(paint.points().unwrap().len(), 1536);
    assert!(!linear::can_toggle_polygon(paint));
    let bytes = excalidraw::encode_clipboard(&scene, Limits::default()).unwrap();
    assert_eq!(
        excalidraw::decode_clipboard(&bytes, Limits::default())
            .unwrap()
            .elements,
        scene.elements
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("paint.excalidraw");
    drawing::persistence::save(&scene, &file, Limits::default()).unwrap();
    assert_eq!(
        drawing::persistence::read(&file, Limits::default()).unwrap(),
        scene
    );

    let paint = scene.elements.iter_mut().find(|e| e.id == "paint").unwrap();
    linear::set_polygon(paint, false);
    assert!(linear::is_polygon(paint));
    ring.insert(1, [2., 1.]);
    linear::set_vertices(paint, &ring);
    assert!(drawing::validate(&scene, Limits::default()).is_err());
}

#[test]
#[ignore = "manual bucket geometry timing"]
fn time_sparse_bucket() {
    // A long hollow rectangle intersects a row of 600 smaller rectangles.
    // Clicking their overlap yields a small face despite the many candidates.
    let mut source = Scene::default();
    for i in 0..600 {
        source
            .elements
            .push(rect(&format!("box-{i}"), 20. * i as f64, 0., 12., 40.));
    }
    source.elements.push(rect("band", -10., 20., 12020., 80.));
    let style = Style {
        background_color: "#ffec99".into(),
        ..Default::default()
    };
    let mut timings = Vec::new();
    for _ in 0..11 {
        let mut scene = source.clone();
        let start = std::time::Instant::now();
        let result = bucket::fill(&mut scene, [6006., 30.], &style, "paint".into());
        timings.push(start.elapsed());
        assert_eq!(result, Ok(true));
        let paint = scene.elements.iter().find(|e| e.id == "paint").unwrap();
        assert!((paint.geometry.width - 12.).abs() < 1e-6);
        assert!((paint.geometry.height - 20.).abs() < 1e-6);
    }
    timings.sort();
    eprintln!("bucket: 2404 segments, median per fill {:?}", timings[5]);
}

#[test]
fn complex_region_is_rejected_without_mutating_scene() {
    let mut scene = Scene {
        elements: vec![rect("owner", 0., 0., 100., 100.)],
        ..Default::default()
    };
    let points: Vec<_> = (0..3000)
        .map(|i| [i as f64 / 30., (i % 2) as f64])
        .collect();
    scene
        .elements
        .push(freehand::element("ink".into(), &points));
    let before = scene.clone();
    assert_eq!(
        bucket::fill(&mut scene, [60., 60.], &Style::default(), "paint".into()),
        Err(bucket::Failure::TooComplex)
    );
    assert_eq!(scene, before);
}
