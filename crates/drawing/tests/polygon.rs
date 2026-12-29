use drawing::{Element, ElementKind, Geometry, Limits, Scene, excalidraw, geometry, linear};

fn line() -> Element {
    let mut element = Element::new(
        "polygon",
        Geometry {
            x: 0.,
            y: 0.,
            width: 100.,
            height: 100.,
        },
        ElementKind::Line {
            points: vec![],
            properties: Default::default(),
        },
    );
    linear::set_vertices(&mut element, &[[0., 0.], [100., 0.], [100., 100.]]);
    element.style.background_color = "#ff0000".into();
    element
}

#[test]
fn polygon_fill_hits_closing_edge_and_roundtrips() {
    let mut element = line();
    assert!(!geometry::hit(&element, [70., 30.], 0.));
    linear::set_polygon(&mut element, true);
    assert!(linear::is_closed(&element));
    assert!(geometry::hit(&element, [70., 30.], 0.));
    assert!(geometry::hit(&element, [50., 50.], 0.));
    assert!(!geometry::hit(&element, [20., 70.], 0.));
    let mut scene = Scene::default();
    scene.elements.push(element.clone());
    let encoded = excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        excalidraw::decode(&encoded, Limits::default()).unwrap(),
        scene
    );
    linear::set_polygon(&mut element, false);
    assert!(!linear::is_polygon(&element));
    assert!(linear::is_closed(&element));
    assert!(geometry::hit(&element, [70., 30.], 0.));
    element.style.background_color = "transparent".into();
    assert!(!geometry::hit(&element, [70., 30.], 0.));
    assert!(geometry::hit_with_interior(&element, [70., 30.], 0., true));
}

#[test]
fn near_loops_fill_without_polygon_and_preserve_their_points() {
    for gap in [0., 4., 8., 8.01] {
        for rounded in [false, true] {
            let mut element = line();
            linear::set_vertices(
                &mut element,
                &[[0., 0.], [100., 0.], [100., 100.], [0., 100.], [0., gap]],
            );
            if rounded {
                element.style.roundness = drawing::Roundness::for_kind(&element.kind);
            }
            let points = element.points().unwrap().to_vec();
            assert!(!linear::is_polygon(&element));
            assert_eq!(linear::is_loop(&element), gap <= 8.);
            for style in [
                drawing::FillStyle::Solid,
                drawing::FillStyle::Hachure,
                drawing::FillStyle::CrossHatch,
            ] {
                element.style.fill_style = style;
                assert_eq!(geometry::hit(&element, [50., 50.], 0.), gap <= 8.);
                if style != drawing::FillStyle::Solid {
                    assert_eq!(!geometry::hatch_paths(&element).is_empty(), gap <= 8.);
                }
                let mut scene = Scene::default();
                scene.elements.push(element.clone());
                let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
                assert_eq!(
                    excalidraw::decode(&bytes, Limits::default()).unwrap(),
                    scene
                );
                assert_eq!(element.points().unwrap(), &points);
            }
        }
    }
    let mut element = line();
    linear::set_vertices(&mut element, &[[0., 0.], [5., 0.]]);
    assert!(
        !linear::is_loop(&element),
        "two-point lines cannot be filled"
    );
}

#[test]
fn polygon_requires_closed_points_but_can_grow_past_the_old_vertex_budget() {
    let mut element = line();
    if let ElementKind::Line { properties, .. } = &mut element.kind {
        properties.polygon = true;
    }
    let mut scene = Scene::default();
    scene.elements.push(element);
    assert!(drawing::validate(&scene, Limits::default()).is_err());
    let element = &mut scene.elements[0];
    linear::set_polygon(element, true);
    assert!(drawing::validate(&scene, Limits::default()).is_ok());
    let mut element = line();
    let points: Vec<_> = (0..2048).map(|i| [i as f64, 0.]).collect();
    linear::set_vertices(&mut element, &points);
    assert!(linear::can_toggle_polygon(&element));
    linear::set_polygon(&mut element, true);
    assert!(linear::is_polygon(&element));
    assert_eq!(element.points().unwrap().len(), 2049);
}

#[test]
fn polygon_conversion_merges_near_endpoints_and_appends_distant_ones() {
    for (gap, expected_len) in [(0., 4), (20., 4), (20.01, 5)] {
        let mut element = line();
        linear::set_vertices(
            &mut element,
            &[[0., 0.], [100., 0.], [100., 100.], [0., gap]],
        );
        linear::set_polygon(&mut element, true);
        assert!(linear::is_closed(&element));
        assert_eq!(element.points().unwrap().len(), expected_len);
    }
    let mut triangle = line();
    linear::set_vertices(&mut triangle, &[[0., 0.], [100., 0.], [0., 10.]]);
    linear::set_polygon(&mut triangle, true);
    assert_eq!(triangle.points().unwrap().len(), 4);
    assert_eq!(triangle.points().unwrap()[2], [0., 10.]);
}

#[test]
fn concave_and_curved_polygons_share_fill_and_outline_geometry() {
    let mut element = line();
    linear::set_vertices(
        &mut element,
        &[[0., 0.], [100., 0.], [40., 40.], [0., 100.]],
    );
    linear::set_polygon(&mut element, true);
    assert!(geometry::hit(&element, [20., 20.], 0.));
    assert!(!geometry::hit(&element, [80., 80.], 0.));
    for style in [drawing::FillStyle::Hachure, drawing::FillStyle::CrossHatch] {
        element.style.fill_style = style;
        let paths = geometry::hatch_paths(&element);
        assert!(!paths.is_empty());
        for path in paths {
            let midpoint = [
                (path[0][0] + path[1][0]) / 2.,
                (path[0][1] + path[1][1]) / 2.,
            ];
            assert!(geometry::hit(&element, midpoint, 0.));
        }
    }
    element.style.roundness = drawing::Roundness::for_kind(&element.kind);
    let outline = geometry::outline(&element);
    assert!(outline.len() > element.points().unwrap().len());
    assert_eq!(outline.first(), outline.last());
    assert!(geometry::hit(&element, [20., 20.], 0.));
    assert!(!geometry::hit(&element, [80., 80.], 0.));
}
