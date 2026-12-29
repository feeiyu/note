use super::*;
use crate::selection::{Control, ResizeHandle};
use drawing::{Document, geometry};
use gpui::Modifiers;

fn layout_scene() -> drawing::Scene {
    drawing::Scene {
        elements: [
            (400., 250., 40., 40.),
            (500., 320., 60., 60.),
            (700., 450., 80., 80.),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (x, y, width, height))| {
            drawing::Element::new(
                format!("shape-{i}"),
                drawing::Geometry {
                    x,
                    y,
                    width,
                    height,
                },
                ElementKind::Rectangle,
            )
        })
        .collect(),
        ..Default::default()
    }
}

#[gpui::test]
fn multi_selection_alignment_and_distribution_are_single_transactions(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for (action, axis, fraction) in [
        ("align-left", 0, 0.),
        ("align-center", 0, 0.5),
        ("align-right", 0, 1.),
        ("align-top", 1, 0.),
        ("align-middle", 1, 0.5),
        ("align-bottom", 1, 1.),
        ("distribute-horizontal", 0, 0.),
        ("distribute-vertical", 1, 0.),
    ] {
        editor.update(visual, |e, cx| {
            let original = layout_scene();
            e.document = Document::new(original.clone());
            e.selected = original.elements.iter().map(|e| e.id.clone()).collect();
            e.arrange(action, cx);
            assert!(e.error.is_none(), "{:?}", e.error);
            let bounds: Vec<_> = e
                .document
                .scene()
                .elements
                .iter()
                .map(geometry::bounds)
                .collect();
            let start = |b: &drawing::Geometry| if axis == 0 { b.x } else { b.y };
            let size = |b: &drawing::Geometry| if axis == 0 { b.width } else { b.height };
            if action.starts_with("distribute") {
                assert_eq!(
                    start(&bounds[1]) - start(&bounds[0]) - size(&bounds[0]),
                    start(&bounds[2]) - start(&bounds[1]) - size(&bounds[1])
                );
                assert_eq!(bounds[0], geometry::bounds(&original.elements[0]));
                assert_eq!(bounds[2], geometry::bounds(&original.elements[2]));
            } else {
                let target = start(&bounds[0]) + fraction * size(&bounds[0]);
                for b in &bounds {
                    assert_eq!(start(b) + fraction * size(b), target);
                }
            }
            e.history(false, cx);
            assert_eq!(e.document.scene(), &original);
            assert!(!e.document.can_undo());
        });
    }
}

#[gpui::test]
fn alignment_panel_moves_groups_as_units(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let original = editor.update(visual, |e, cx| {
        let mut scene = layout_scene();
        scene.elements[0].group_ids = vec!["group".into()];
        scene.elements[1].group_ids = vec!["group".into()];
        scene.elements[2].angle = std::f64::consts::FRAC_PI_4;
        e.selected = scene.elements.iter().map(|e| e.id.clone()).collect();
        e.document = Document::new(scene.clone());
        assert_eq!(e.arrangement_units().count(), 2);
        cx.notify();
        scene
    });
    visual.run_until_parked();
    let button = visual.debug_bounds("drawing-align-top").unwrap().center();
    visual.simulate_click(button, Default::default());
    editor.read_with(visual, |e, _| {
        let elements = &e.document.scene().elements;
        assert_eq!(elements[1].geometry.y - elements[0].geometry.y, 70.);
        assert!((geometry::bounds(&elements[2]).y - 250.).abs() < 1e-9);
        assert_eq!(elements[2].angle, original.elements[2].angle);
        assert!(e.error.is_none());
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| assert_eq!(e.document.scene(), &original));
}

#[gpui::test]
fn offscreen_members_contribute_to_bounds_but_not_painted_paths(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, _| {
        let scene = layout_scene();
        e.selected = scene.elements.iter().map(|e| e.id.clone()).collect();
        e.document = Document::new(scene);
        let frame = e.selection_frame().unwrap();
        assert_eq!(frame.bounds.width, 380.);
        let visible = drawing::Geometry {
            x: 0.,
            y: 0.,
            width: 497.,
            height: 400.,
        };
        // The second shape starts at 500 but its padded selection border is visible.
        let paths = frame.border_paths(1., &visible, false);
        assert_eq!(paths.selection.iter().filter(|p| p.len() == 5).count(), 2);
        assert!(frame.contains_multiple([720., 480.]));
    });
}

#[gpui::test]
fn multi_selection_gap_drag_moves_all_at_each_zoom(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for zoom in [0.5, 1., 2.] {
        let start = editor.update(visual, |e, cx| {
            e.document = Document::new(layout_scene());
            e.selected = e
                .document
                .scene()
                .elements
                .iter()
                .map(|e| e.id.clone())
                .collect();
            e.viewport.zoom = zoom;
            e.viewport.offset = [600. - 600. * zoom, 400. - 400. * zoom];
            cx.notify();
            e.viewport.to_screen([600., 400.], e.bounds)
        });
        visual.run_until_parked();
        let end = start + point(px(20.), px(10.));
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        editor.read_with(visual, |e, _| {
            assert_eq!(e.document.scene(), &layout_scene());
            assert_eq!(e.selected.len(), 3);
            assert!(e.preview.is_some());
        });
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        editor.update(visual, |e, cx| {
            for (actual, before) in e
                .document
                .scene()
                .elements
                .iter()
                .zip(layout_scene().elements)
            {
                assert_eq!(actual.geometry.x, before.geometry.x + 20. / zoom);
                assert_eq!(actual.geometry.y, before.geometry.y + 10. / zoom);
            }
            e.history(false, cx);
            assert_eq!(e.document.scene(), &layout_scene());
        });
    }
}

fn path_scene(arrow: bool, points: &[[f64; 2]], elbow: bool) -> drawing::Scene {
    let kind = if arrow {
        ElementKind::Arrow {
            points: Vec::new(),
            heads: Default::default(),
            start_binding: None,
            end_binding: None,
            elbow: elbow.then(Default::default),
        }
    } else {
        ElementKind::Line {
            points: Vec::new(),
            properties: Default::default(),
        }
    };
    let mut element = drawing::Element::new(
        "path",
        drawing::Geometry {
            x: 0.,
            y: 0.,
            width: 1.,
            height: 1.,
        },
        kind,
    );
    drawing::linear::set_vertices(&mut element, points);
    drawing::Scene {
        elements: vec![element],
        ..Default::default()
    }
}

#[gpui::test]
fn selected_paths_use_type_specific_boxes_and_screen_sized_round_handles(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for (arrow, elbow, points, boxed) in [
        (false, false, vec![[420., 300.], [720., 400.]], false),
        (true, false, vec![[420., 300.], [720., 400.]], false),
        (
            false,
            false,
            vec![[420., 300.], [570., 200.], [720., 300.]],
            true,
        ),
        (
            true,
            false,
            vec![[420., 300.], [570., 200.], [720., 300.]],
            true,
        ),
        (
            true,
            true,
            vec![[420., 300.], [570., 300.], [570., 400.], [720., 400.]],
            false,
        ),
    ] {
        for zoom in [0.5, 1., 2.] {
            editor.update(visual, |e, cx| {
                e.document = Document::new(path_scene(arrow, &points, elbow));
                e.selected = ["path".into()].into_iter().collect();
                e.viewport.zoom = zoom;
                let frame = e.selection_frame().unwrap();
                assert_eq!(frame.boxed, boxed);
                assert_eq!(frame.outline(zoom).is_empty(), !boxed);
                let controls = frame.controls(zoom);
                assert_eq!(
                    controls
                        .iter()
                        .filter(|(c, _)| matches!(c, Control::Resize(_)))
                        .count(),
                    if boxed { 4 } else { 0 }
                );
                assert_eq!(controls.iter().any(|(c, _)| *c == Control::Rotate), boxed);
                assert_eq!(
                    controls
                        .iter()
                        .filter(|(c, _)| matches!(c, Control::Insert(_)))
                        .count(),
                    usize::from(points.len() == 2)
                );
                for (control, point) in controls {
                    assert_eq!(frame.hit(point, zoom), Some(control));
                    if control.is_path_point() {
                        assert_eq!(frame.point_radius(control), 5.);
                    }
                }
                if !boxed {
                    let center = frame.center();
                    assert_eq!(
                        frame.hit([center[0], frame.bounds.y - 28. / zoom], zoom),
                        None,
                        "removed rotation handle must not remain interactive"
                    );
                }
                assert!(!e.is_dirty());
                cx.notify();
            });
        }
    }
}

#[gpui::test]
fn point_editing_has_distinct_handles_and_exits_without_dirtying_scene(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        e.document = Document::new(path_scene(
            false,
            &[[420., 300.], [570., 200.], [720., 300.]],
            false,
        ));
        e.selected = ["path".into()].into_iter().collect();
        cx.notify();
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("enter");
    editor.read_with(visual, |e, _| {
        let frame = e.selection_frame().unwrap();
        assert!(frame.editing);
        assert!(!frame.boxed);
        assert_eq!(frame.point_radius(Control::Vertex(1)), 10.);
        assert_eq!(frame.point_radius(Control::Insert(1)), 5.);
        assert!(frame.phantom(Control::Insert(1)));
        assert!(!frame.phantom(Control::Vertex(1)));
        assert_eq!(frame.controls(1.).len(), 5);
        assert!(!e.is_dirty());
    });
    let from = handle(&editor, visual, Control::Insert(1));
    drag(visual, from, from + point(px(0.), px(40.)));
    assert_eq!(
        editor.read_with(visual, |e, _| e.scene().elements[0].points().unwrap().len()),
        4
    );
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.scene().elements[0].points().unwrap().len()),
        3
    );
    button(visual, "drawing-edit-points");
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |e, _| {
        assert!(e.path_edit.is_none());
        assert!(e.selected.contains("path"));
        assert!(e.selection_frame().unwrap().boxed);
        assert!(!e.is_dirty());
    });
    button(visual, "drawing-edit-points");
    button(visual, "drawing-tool-rectangle");
    assert!(editor.read_with(visual, |e, _| e.path_edit.is_none()));
}

#[gpui::test]
fn multipoint_corner_resize_and_rotation_preserve_vertices_and_undo(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        let mut scene = path_scene(true, &[[420., 300.], [570., 200.], [720., 300.]], false);
        scene.elements[0].style.roundness = Some(drawing::Roundness {
            kind: 2,
            value: None,
        });
        e.document = Document::new(scene);
        e.selected = ["path".into()].into_iter().collect();
        cx.notify();
    });
    visual.run_until_parked();
    let original = editor.read_with(visual, |e, _| e.scene().clone());
    for control in [Control::Resize(ResizeHandle::SouthEast), Control::Rotate] {
        let from = handle(&editor, visual, control);
        drag(visual, from, from + point(px(60.), px(45.)));
        editor.read_with(visual, |e, _| {
            assert_eq!(e.scene().elements[0].points().unwrap().len(), 3);
            assert_ne!(*e.scene(), original);
            assert!(e.error.is_none(), "{:?}", e.error);
            drawing::validate(e.scene(), Limits::default()).unwrap();
        });
        visual.simulate_keystrokes("ctrl-z");
        assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), original);
    }
}

#[gpui::test]
fn selection_and_content_changes_end_point_editing_before_paint(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update_in(visual, |e, window, cx| {
        let mut scene = path_scene(true, &[[420., 300.], [570., 200.], [720., 300.]], false);
        let mut second = scene.elements[0].clone();
        second.id = "second".into();
        second.geometry.y += 200.;
        scene.elements.push(second);
        e.document = Document::new(scene);
        e.set_selection(["path".into()].into_iter().collect());
        e.begin_path_edit(cx);
        let select_all = gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("ctrl-a").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        e.key_down(&select_all, window, cx);
        assert!(
            e.path_edit.is_none(),
            "no paint is needed to invalidate the mode"
        );
        e.set_selection(["path".into()].into_iter().collect());
        e.begin_path_edit(cx);
        e.set_selection(["second".into()].into_iter().collect());
        assert!(e.path_edit.is_none());
        e.begin_path_edit(cx);
        e.apply_property(
            crate::properties::Change::ArrowType(drawing::ArrowType::Elbow),
            window,
            cx,
        );
        assert!(
            e.path_edit.is_none(),
            "content changes can make a path non-editable"
        );
        e.set_selection(["path".into()].into_iter().collect());
        e.begin_path_edit(cx);
        let delete = gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("delete").unwrap(),
            ..select_all
        };
        e.key_down(&delete, window, cx);
        assert!(e.path_edit.is_none());
        assert!(
            !e.scene()
                .elements
                .iter()
                .any(|element| element.id == "path")
        );
    });
}

#[gpui::test]
fn short_midpoints_fixed_segments_and_multiselection_keep_distinct_rules(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        for length in [39., 40.] {
            e.document = Document::new(path_scene(
                false,
                &[[420., 300.], [420. + length, 300.]],
                false,
            ));
            e.selected = ["path".into()].into_iter().collect();
            let frame = e.selection_frame().unwrap();
            assert_eq!(
                frame
                    .controls(1.)
                    .iter()
                    .any(|(c, _)| matches!(c, Control::Insert(_))),
                length >= 40.
            );
        }
        let mut scene = path_scene(
            true,
            &[[420., 300.], [570., 300.], [570., 400.], [720., 400.]],
            true,
        );
        if let ElementKind::Arrow { elbow: Some(r), .. } = &mut scene.elements[0].kind {
            r.fixed_segments
                .get_or_insert_with(Vec::new)
                .push(drawing::FixedSegment {
                    index: 2,
                    start: [150., 0.],
                    end: [150., 100.],
                });
        }
        e.document = Document::new(scene.clone());
        let frame = e.selection_frame().unwrap();
        assert!(frame.phantom(Control::Segment(1)));
        assert!(!frame.phantom(Control::Segment(2)));
        let mut second = scene.elements[0].clone();
        second.id = "second".into();
        second.geometry.y += 200.;
        scene.elements.push(second);
        e.document = Document::new(scene);
        e.selected.insert("second".into());
        let frame = e.selection_frame().unwrap();
        assert!(frame.boxed);
        assert_eq!(
            frame
                .controls(1.)
                .iter()
                .filter(|(c, _)| matches!(c, Control::Resize(_)))
                .count(),
            4
        );
        let visible = drawing::Geometry {
            x: 0.,
            y: 0.,
            width: 1200.,
            height: 900.,
        };
        let crate::selection::SelectionBorderPaths {
            selection: paths,
            groups,
        } = frame.border_paths(1., &visible, false);
        assert!(groups.is_empty());
        assert_eq!(paths.iter().filter(|p| p.len() == 5).count(), 2);
        assert!(paths.iter().any(|p| p.len() == 2));
        let mut huge = frame.clone();
        huge.bounds = drawing::Geometry {
            x: -30_000.,
            y: 4.,
            width: 60_000.,
            height: 60_000.,
        };
        assert!(
            huge.border_paths(1., &visible, false).selection.len() < 400,
            "dash generation must be viewport bounded"
        );
        assert!(
            frame
                .controls(1.)
                .iter()
                .any(|(c, _)| *c == Control::Rotate)
        );
        assert!(!frame.controls(1.).iter().any(|(c, _)| c.is_path_point()));
        cx.notify();
    });
}

fn handle(
    editor: &Entity<DrawingEditor>,
    visual: &mut VisualTestContext,
    control: Control,
) -> Point<Pixels> {
    editor.read_with(visual, |e, _| {
        let frame = e.selection_frame().unwrap();
        let (_, p) = frame
            .controls(e.viewport.zoom)
            .into_iter()
            .find(|(kind, _)| *kind == control)
            .unwrap();
        assert_eq!(frame.hit(p, e.viewport.zoom), Some(control));
        e.viewport.to_screen(p, e.bounds)
    })
}

#[gpui::test]
fn all_resize_handles_keep_the_opposite_edge_and_commit_one_undo(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 180.], [260., 280.]);
    let original = editor.read_with(visual, |e, _| e.document.scene().clone());
    let old = &original.elements[0].geometry;
    for (kind, dx, dy) in [
        (ResizeHandle::NorthWest, -40., -20.),
        (ResizeHandle::North, 0., -20.),
        (ResizeHandle::NorthEast, 40., -20.),
        (ResizeHandle::East, 40., 0.),
        (ResizeHandle::SouthEast, 40., 20.),
        (ResizeHandle::South, 0., 20.),
        (ResizeHandle::SouthWest, -40., 20.),
        (ResizeHandle::West, -40., 0.),
    ] {
        editor.update(visual, |e, cx| {
            e.document = Document::new(original.clone());
            cx.notify();
        });
        visual.run_until_parked();
        let p = if dx == 0. || dy == 0. {
            editor.read_with(visual, |e, _| {
                let frame = e.selection_frame().unwrap();
                let edge = match kind {
                    ResizeHandle::North => 0,
                    ResizeHandle::East => 1,
                    ResizeHandle::South => 2,
                    ResizeHandle::West => 3,
                    _ => unreachable!(),
                };
                let outline = frame.outline(e.viewport.zoom);
                let p = std::array::from_fn(|axis| {
                    outline[edge][axis] * 0.75 + outline[edge + 1][axis] * 0.25
                });
                assert_eq!(frame.hit(p, e.viewport.zoom), Some(Control::Resize(kind)));
                let p = e.viewport.to_screen(p, e.bounds);
                assert_eq!(
                    e.canvas_cursor(p),
                    Control::Resize(kind).cursor(frame.angle)
                );
                p
            })
        } else {
            handle(&editor, visual, Control::Resize(kind))
        };
        drag(visual, p, p + point(px(dx), px(dy)));
        editor.read_with(visual, |e, _| {
            let g = &e.document.scene().elements[0].geometry;
            assert_eq!(g.x, old.x + f64::from(dx.min(0.)));
            assert_eq!(g.y, old.y + f64::from(dy.min(0.)));
            assert_eq!(g.width, old.width + f64::from(dx.abs()));
            assert_eq!(g.height, old.height + f64::from(dy.abs()));
            assert!(e.error.is_none(), "{:?}", e.error);
        });
        visual.simulate_keystrokes("ctrl-z");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.document.scene(), &original);
            assert!(!e.document.can_undo());
        });
        visual.simulate_keystrokes("ctrl-y");
        assert_ne!(
            editor.read_with(visual, |e, _| e.document.scene().clone()),
            original
        );
    }
}

#[gpui::test]
fn mixed_selection_resizes_from_its_shared_edge_and_distinguishes_group_borders(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [140., 240.], [280., 400.]);
    draw(visual, "rectangle", [370., 240.], [510., 400.]);
    let (start, original) = editor.update(visual, |e, cx| {
        let mut scene = e.document.scene().clone();
        scene.elements[0].kind = ElementKind::sticky_note(160.);
        scene.elements[0].style.fill_style = drawing::FillStyle::Solid;
        scene.elements[0].style.background_color = "#ffdf6b".into();
        e.document = Document::new(scene.clone());
        e.set_selection(scene.elements.iter().map(|e| e.id.clone()).collect());
        let frame = e.selection_frame().unwrap();
        let zoom = e.viewport.zoom;
        let visible = drawing::Geometry {
            x: 0.,
            y: 0.,
            width: 1200.,
            height: 900.,
        };
        let crate::selection::SelectionBorderPaths { selection, groups } =
            frame.border_paths(zoom, &visible, false);
        assert!(groups.is_empty());
        assert_eq!(selection.iter().filter(|path| path.len() == 5).count(), 2);
        assert!(selection.iter().any(|path| path.len() == 2));
        let [left, top] = frame.outline(zoom)[0];
        let p = [left + frame.bounds.width * 0.28, top];
        assert_eq!(
            frame.hit(p, zoom),
            Some(Control::Resize(ResizeHandle::North))
        );
        cx.notify();
        (e.viewport.to_screen(p, e.bounds), scene)
    });
    drag(visual, start, start - point(px(0.), px(40.)));
    editor.update(visual, |e, cx| {
        for (current, old) in e.document.scene().elements.iter().zip(&original.elements) {
            assert_eq!(current.geometry.y, old.geometry.y - 40.);
            assert_eq!(current.geometry.height, old.geometry.height + 40.);
        }
        e.arrange("group", cx);
        let frame = e.selection_frame().unwrap();
        let visible = drawing::Geometry {
            x: 0.,
            y: 0.,
            width: 1200.,
            height: 900.,
        };
        let crate::selection::SelectionBorderPaths { selection, groups } =
            frame.border_paths(1., &visible, false);
        assert!(selection.iter().all(|path| path.len() == 2));
        assert!(groups.iter().any(|path| path.len() == 2));
    });
}

#[gpui::test]
fn shift_resize_is_proportional_and_escape_discards_the_preview(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [180., 260.], [340., 360.]);
    editor.update(visual, |e, _| {
        e.document = Document::new(e.document.scene().clone())
    });
    let original = editor.read_with(visual, |e, _| e.document.scene().clone());
    let p = handle(&editor, visual, Control::Resize(ResizeHandle::NorthWest));
    let end = p - point(px(40.), px(10.));
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    visual.simulate_mouse_down(p, MouseButton::Left, shift);
    visual.simulate_mouse_move(end, MouseButton::Left, shift);
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &original);
        let g = &e.scene().elements[0].geometry;
        let old = &original.elements[0].geometry;
        assert_eq!((g.width, g.height), (200., 125.));
        assert_eq!(g.x + g.width, old.x + old.width);
        assert_eq!(g.y + g.height, old.y + old.height);
    });
    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_up(end, MouseButton::Left, shift);
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &original);
        assert!(!e.document.can_undo());
        assert!(e.preview.is_none());
    });
}

#[gpui::test]
fn rotation_handle_supports_preview_cancel_shift_snap_and_undo(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [160., 200.], [320., 300.]);
    editor.update(visual, |e, _| {
        e.document = Document::new(e.document.scene().clone())
    });
    let original = editor.read_with(visual, |e, _| e.document.scene().clone());
    let p = handle(&editor, visual, Control::Rotate);
    let center = editor.read_with(visual, |e, _| {
        e.viewport
            .to_screen(e.selection_frame().unwrap().center(), e.bounds)
    });
    let end = center + point(center.y - p.y, px(0.));
    visual.simulate_mouse_down(p, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &original);
        assert!((e.scene().elements[0].angle - std::f64::consts::FRAC_PI_2).abs() < 1e-6);
    });
    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &original);
        assert!(e.preview.is_none());
        assert!(!e.document.can_undo());
    });
    // Esc clears selection: reselect the rectangle's edge.
    visual.simulate_click(center + point(px(80.), px(0.)), Default::default());
    let p = handle(&editor, visual, Control::Rotate);
    let end = center + point(px(35.), px(-70.));
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    visual.simulate_mouse_down(p, MouseButton::Left, shift);
    visual.simulate_mouse_move(end, MouseButton::Left, shift);
    visual.simulate_mouse_up(end, MouseButton::Left, shift);
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert!((e.document.scene().elements[0].angle - std::f64::consts::PI / 6.).abs() < 1e-6);
        assert_eq!(
            e.document.scene().elements[0].geometry,
            original.elements[0].geometry
        );
        drawing::validate(e.document.scene(), Limits::default()).unwrap();
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &original);
        assert!(!e.document.can_undo());
    });
}

#[gpui::test]
fn rotated_resize_uses_local_axes_and_controls_have_screen_sized_hit_targets(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [180., 260.], [340., 360.]);
    editor.update(visual, |e, cx| {
        let mut scene = e.document.scene().clone();
        scene.elements[0].angle = std::f64::consts::PI / 4.;
        e.document = Document::new(scene);
        cx.notify();
    });
    visual.run_until_parked();
    let original = editor.read_with(visual, |e, _| e.document.scene().clone());
    let old = &original.elements[0];
    let fixed = geometry::rotate_point(
        [
            old.geometry.x + old.geometry.width,
            old.geometry.y + old.geometry.height,
        ],
        geometry::center(old),
        old.angle,
    );
    let p = handle(&editor, visual, Control::Resize(ResizeHandle::NorthWest));
    let delta = geometry::rotate_point([-40., -20.], [0., 0.], old.angle);
    drag(
        visual,
        p,
        p + point(px(delta[0] as f32), px(delta[1] as f32)),
    );
    editor.read_with(visual, |e, _| {
        let changed = &e.document.scene().elements[0];
        assert!((changed.geometry.width - 200.).abs() < 1e-4);
        assert!((changed.geometry.height - 120.).abs() < 1e-4);
        let actual = geometry::rotate_point(
            [
                changed.geometry.x + changed.geometry.width,
                changed.geometry.y + changed.geometry.height,
            ],
            geometry::center(changed),
            changed.angle,
        );
        assert!((actual[0] - fixed[0]).hypot(actual[1] - fixed[1]) < 1e-4);
        let frame = e.selection_frame().unwrap();
        for zoom in [0.1, 0.5, 1., 2., 8.] {
            let p = frame
                .controls(zoom)
                .into_iter()
                .find(|(kind, _)| *kind == Control::Rotate)
                .unwrap()
                .1;
            assert_eq!(
                frame.hit([p[0] + 7. / zoom, p[1]], zoom),
                Some(Control::Rotate)
            );
            assert_ne!(
                frame.hit([p[0] + 10. / zoom, p[1]], zoom),
                Some(Control::Rotate)
            );
        }
        let bytes = drawing::excalidraw::encode(e.document.scene(), Limits::default()).unwrap();
        assert_eq!(
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
            *e.document.scene()
        );
    });
}

#[gpui::test]
fn group_rotation_keeps_labels_and_bindings_valid(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [120., 220.], [300., 320.]);
    label(visual, [180., 260.], "label");
    draw(visual, "rectangle", [400., 220.], [560., 320.]);
    draw(visual, "arrow", [300., 270.], [400., 270.]);
    visual.simulate_keystrokes("ctrl-a ctrl-g");
    let original = editor.read_with(visual, |e, _| e.document.scene().clone());
    let p = handle(&editor, visual, Control::Rotate);
    let center = editor.read_with(visual, |e, _| {
        e.viewport
            .to_screen(e.selection_frame().unwrap().center(), e.bounds)
    });
    drag(visual, p, center + point(center.y - p.y, px(0.)));
    editor.read_with(visual, |e, _| {
        let scene = e.document.scene();
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_ne!(scene, &original);
        assert_eq!(scene.elements[0].angle, scene.elements[1].angle);
        let mut synchronized = scene.clone();
        drawing::relations::sync(&mut synchronized);
        assert_eq!(&synchronized, scene);
        drawing::validate(scene, Limits::default()).unwrap();
    });
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().clone()),
        original
    );
}
