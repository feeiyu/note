use drawing::{ElementKind, Limits, Scene, excalidraw, freehand, geometry};

#[test]
fn loop_fill_threshold_styles_and_rotated_hits_share_geometry() {
    use drawing::FillStyle;
    for gap in [0., 8., 8.001] {
        let points = [[0., 0.], [100., 0.], [100., 100.], [0., 100.], [0., gap]];
        let mut scene = scene(&points);
        let element = &mut scene.elements[0];
        let original = element.kind.clone();
        assert_eq!(freehand::is_loop(element), gap <= 8.);
        assert!(!geometry::hit(element, [50., 50.], 0.));
        for style in [FillStyle::Solid, FillStyle::Hachure, FillStyle::CrossHatch] {
            element.style.background_color = "#a5d8ff".into();
            element.style.fill_style = style;
            element.style.opacity = 50.;
            element.angle = 0.7;
            let pivot = geometry::center(element);
            let inside = geometry::rotate_point([50., 50.], pivot, element.angle);
            assert_eq!(geometry::hit(element, inside, 0.), gap <= 8.);
            assert_eq!(freehand::fill_outline(element).is_empty(), gap > 8.);
            let hatches = geometry::hatch_paths(element);
            assert_eq!(hatches.is_empty(), gap > 8. || style == FillStyle::Solid);
            for p in hatches.iter().flatten() {
                assert!(geometry::hit(element, *p, 0.01));
            }
            // Fill is derived: it must not snap samples or synthesize pressure entries.
            assert_eq!(element.kind, original);
        }
        let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
        assert_eq!(
            scene,
            excalidraw::decode(&bytes, Limits::default()).unwrap()
        );
    }
    for points in [vec![[0., 0.]], vec![[0., 0.], [1., 0.]]] {
        let mut scene = scene(&points);
        scene.elements[0].style.background_color = "#a5d8ff".into();
        assert!(freehand::fill_outline(&scene.elements[0]).is_empty());
        assert!(geometry::hatch_paths(&scene.elements[0]).is_empty());
    }
}

fn scene(points: &[[f64; 2]]) -> Scene {
    Scene {
        elements: vec![freehand::element("stroke".into(), points)],
        ..Default::default()
    }
}

#[test]
fn freehand_dots_axes_negative_samples_and_transforms_roundtrip() {
    for points in [
        vec![[40., 50.]],
        vec![[40., 50.], [10., 50.]],
        vec![[40., 50.], [40., -10.]],
        vec![[40., 50.], [-10., 10.], [20., -10.]],
    ] {
        let mut scene = scene(&points);
        assert!(geometry::hit(&scene.elements[0], points[0], 0.));
        assert!(!geometry::hit(&scene.elements[0], [1000., 1000.], 2.));
        geometry::transform(&mut scene.elements[0], [0., 0.], [2., 3.], [20., -10.]);
        geometry::rotate(&mut scene.elements[0], [0., 0.], 0.7);
        let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
        assert_eq!(
            scene,
            excalidraw::decode(&bytes, Limits::default()).unwrap()
        );
        assert!(
            geometry::outline(&scene.elements[0])
                .iter()
                .flatten()
                .all(|v| v.is_finite())
        );
    }
}

#[test]
fn official_pressure_and_legacy_defaults_are_preserved() {
    let mut scene = scene(&[[0., 0.], [20., 0.], [40., 20.]]);
    let ElementKind::FreeDraw(stroke) = &mut scene.elements[0].kind else {
        unreachable!()
    };
    stroke.pressures = vec![0.1, 0.8, 0.3];
    stroke.simulate_pressure = false;
    let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        scene,
        excalidraw::decode(&bytes, Limits::default()).unwrap()
    );
    let clipboard = excalidraw::encode_clipboard(&scene, Limits::default()).unwrap();
    assert_eq!(
        scene.elements,
        excalidraw::decode_clipboard(&clipboard, Limits::default())
            .unwrap()
            .elements
    );
    let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    json["elements"][0]
        .as_object_mut()
        .unwrap()
        .remove("strokeOptions");
    assert_eq!(
        scene,
        excalidraw::decode(&serde_json::to_vec(&json).unwrap(), Limits::default()).unwrap()
    );
}

#[test]
fn invalid_samples_pressure_and_bounds_fail_before_editing() {
    for case in 0..6 {
        let mut scene = scene(&[[0., 0.], [20., 10.]]);
        let ElementKind::FreeDraw(stroke) = &mut scene.elements[0].kind else {
            unreachable!()
        };
        match case {
            0 => stroke.points.clear(),
            1 => stroke.points = vec![[0., 0.]; freehand::MAX_POINTS + 1],
            2 => stroke.pressures = vec![0.5],
            3 => stroke.pressures = vec![-0.1, 1.2],
            4 => stroke.stroke_options.streamline = 1.1,
            _ => scene.elements[0].geometry.width = 100.,
        }
        assert!(
            excalidraw::encode(&scene, Limits::default()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn pressure_changes_ink_and_hit_testing_does_not_fill_a_loop() {
    let mut scene = scene(&[[0., 0.], [100., 0.], [100., 100.], [0., 100.], [0., 0.]]);
    let element = &mut scene.elements[0];
    element.style.stroke_width = 10.;
    let thin = geometry::outline(element);
    let ElementKind::FreeDraw(stroke) = &mut element.kind else {
        unreachable!()
    };
    stroke.simulate_pressure = false;
    stroke.pressures = vec![1.; 5];
    assert_ne!(thin, geometry::outline(element));
    assert!(!geometry::hit(element, [50., 50.], 0.));
}
