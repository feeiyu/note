use super::*;
use crate::{properties::Value, selection::Control};
use drawing::{ArrowType, Element, Geometry, Scene, VerticalAlign, linear, relations};

fn screen(
    editor: &Entity<DrawingEditor>,
    visual: &VisualTestContext,
    p: [f64; 2],
) -> Point<Pixels> {
    editor.read_with(visual, |e, _| e.viewport.to_screen(p, e.bounds))
}

fn control(
    editor: &Entity<DrawingEditor>,
    visual: &VisualTestContext,
    wanted: Control,
) -> Point<Pixels> {
    editor.read_with(visual, |e, _| {
        let p = e
            .selection_frame()
            .unwrap()
            .controls(e.viewport.zoom)
            .into_iter()
            .find(|(c, _)| *c == wanted)
            .unwrap()
            .1;
        e.viewport.to_screen(p, e.bounds)
    })
}

fn check_roundtrip(editor: &Entity<DrawingEditor>, visual: &VisualTestContext) {
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        let bytes = drawing::excalidraw::encode(e.document.scene(), Limits::default()).unwrap();
        assert_eq!(
            *e.document.scene(),
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap()
        );
    });
}

#[gpui::test]
fn bound_web_paste_duplicate_and_move_only_translate_the_graph(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    // Reduced from a web clipboard: the exit is below a wide node, only
    // 12 units from a pinned turn. A center ray would exit to the right.
    let payload = serde_json::json!({"type":"excalidraw/clipboard", "elements":[
        {"id":"a","type":"rectangle","x":0,"y":0,"width":223,"height":76,"seed":910740377,
         "boundElements":[{"type":"arrow","id":"edge"}]},
        {"id":"b","type":"rectangle","x":186.7,"y":179,"width":222.52,"height":76,"seed":838564185,
         "boundElements":[{"type":"arrow","id":"edge"}]},
        {"id":"edge","type":"arrow","x":171,"y":82,"width":126.982252,"height":91,
         "seed":1044127065,"elbowed":true,"endArrowhead":"arrow",
         "points":[[0,0],[0,12],[126.982252,12],[126.982252,91]],
         "startBinding":{"elementId":"a","fixedPoint":[0.766816143497758,1.0789473684210527],"mode":"orbit"},
         "endBinding":{"elementId":"b","fixedPoint":[0.5001,-0.07894736842105263],"mode":"orbit"},
         "fixedSegments":[{"index":2,"start":[0,12],"end":[126.982252,12]}],
         "boundElements":[{"type":"text","id":"caption"}]},
        // A small imported layout offset makes even a label-only reflow detectable.
        {"id":"caption","type":"text","x":257.982252,"y":115.5,"width":80,"height":25,
         "seed":56691257,"text":"控制请求","containerId":"edge","fontFamily":5,
         "labelPosition":0.7912674101559424,"textAlign":"center","verticalAlign":"middle"}
    ]}).to_string();
    let source =
        drawing::excalidraw::decode_clipboard(payload.as_bytes(), Limits::default()).unwrap();
    let check = |elements: &[Element]| {
        assert_eq!(elements.len(), 4);
        let offset = [elements[0].geometry.x, elements[0].geometry.y];
        for (old, new) in source.elements.iter().zip(elements) {
            assert_ne!(new.id, old.id);
            assert_eq!(old.metadata.seed, new.metadata.seed);
            assert!((old.geometry.x + offset[0] - new.geometry.x).abs() < 1e-8);
            assert!((old.geometry.y + offset[1] - new.geometry.y).abs() < 1e-8);
            assert_eq!(old.points(), new.points());
        }
        let ElementKind::Arrow {
            start_binding,
            end_binding,
            elbow,
            ..
        } = &elements[2].kind
        else {
            panic!()
        };
        assert_eq!(start_binding.as_ref().unwrap().element_id, elements[0].id);
        assert_eq!(end_binding.as_ref().unwrap().element_id, elements[1].id);
        assert_eq!(elements[3].container_id(), Some(elements[2].id.as_str()));
        assert_eq!(
            elbow.as_ref().unwrap().fixed_segments.as_ref().unwrap()[0].index,
            2
        );
    };
    visual.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(payload)));
    visual.simulate_mouse_move(
        screen(&editor, visual, [650., 400.]),
        None,
        Default::default(),
    );
    visual.simulate_keystrokes("ctrl-v");
    let origin = editor.read_with(visual, |e, _| {
        check(&e.scene().elements);
        let a = &e.scene().elements[0].geometry;
        [a.x, a.y]
    });
    visual.simulate_keystrokes("right");
    editor.read_with(visual, |e, _| {
        check(&e.scene().elements);
        assert_eq!(e.scene().elements[0].geometry.x, origin[0] + 1.);
    });
    let start = screen(&editor, visual, [origin[0] + 80., origin[1] + 40.]);
    drag(visual, start, start + point(px(37.), px(23.)));
    editor.read_with(visual, |e, _| {
        check(&e.scene().elements);
        assert_eq!(e.scene().elements[0].geometry.y, origin[1] + 23.);
    });
    visual.simulate_keystrokes("ctrl-d ctrl-c ctrl-v");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements.len(), 12);
        for group in e.scene().elements.chunks(4) {
            check(group);
        }
    });
    check_roundtrip(&editor, visual);
}

#[gpui::test]
fn paste_web_elbows_with_fractional_coordinates_and_diagonal_segments(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let mut elements: Vec<_> = (0..6)
        .map(|i| {
            serde_json::json!({
                "id": format!("box-{i}"), "type":"rectangle", "x":i*50,"y":0,"width":30,"height":20
            })
        })
        .collect();
    elements.push(serde_json::json!({
        "type":"arrow","id":"fractional","x":10,"y":50,"width":180,"height":80,
        "elbowed":true,"points":[[0,0],[70,0.2],[70.5,80],[180,80]],
        "fixedSegments":[{"index":2,"start":[70,0],"end":[70,80]}],
        "endArrowhead":"arrow","startIsSpecial":true
    }));
    elements.push(serde_json::json!({
        "type":"arrow","id":"diagonal","x":10,"y":150,"width":180,"height":80,
        "elbowed":true,"points":[[0,0],[180,80]],"endArrowhead":"arrow"
    }));
    let payload = serde_json::json!({"type":"excalidraw/clipboard","elements":elements});
    visual.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(payload.to_string()))
    });
    visual.simulate_keystrokes("ctrl-v");
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.scene().elements.len(), 8);
        let mut arrow = e.scene().elements[6].clone();
        let ElementKind::Arrow {
            points,
            elbow: Some(routing),
            ..
        } = &arrow.kind
        else {
            panic!()
        };
        assert_eq!(
            points.as_slice(),
            [[0., 0.], [70., 0.2], [70.5, 80.], [180., 80.]]
        );
        assert_eq!(routing.start_is_special, Some(true));
        assert_eq!(routing.fixed_segments.as_ref().unwrap()[0].end, points[2]);
        linear::move_segment(&mut arrow, 2, [500., 200.]);
        let points = linear::vertices(&arrow);
        assert_eq!(points[1][0], 500.);
        assert_eq!(points[2][0], 500.);
        let repaired = &e.scene().elements[7];
        assert_eq!(repaired.arrow_type(), ArrowType::Elbow);
        assert_eq!(repaired.points().unwrap().len(), 3);
    });
    check_roundtrip(&editor, visual);
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| assert!(e.scene().elements.is_empty()));
    visual.simulate_keystrokes("ctrl-shift-z");
    check_roundtrip(&editor, visual);
}

#[gpui::test]
fn polygon_toggle_fill_vertex_edit_and_history(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-line");
    for p in [[420., 200.], [620., 200.]] {
        let p = screen(&editor, visual, p);
        visual.simulate_mouse_down(p, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(p, MouseButton::Left, Default::default());
    }
    let tip = screen(&editor, visual, [620., 400.]);
    visual.simulate_mouse_move(tip, MouseButton::Left, Default::default());
    visual.simulate_keystrokes("enter");
    let open_line = editor.read_with(visual, |e, _| e.scene().clone());
    assert!(visual.debug_bounds("drawing-polygon").is_none());
    editor.update_in(visual, |e, window, cx| {
        e.apply_property(
            crate::properties::Change::Fill("#ff0000".into()),
            window,
            cx,
        );
    });
    editor.read_with(visual, |e, _| {
        let line = &e.scene().elements[0];
        assert!(linear::is_polygon(line));
        assert!(linear::is_closed(line));
        assert!(drawing::geometry::hit(line, [570., 250.], 0.));
        assert!(
            !e.selection_frame()
                .unwrap()
                .controls(e.viewport.zoom)
                .iter()
                .any(|(c, _)| matches!(c, Control::Endpoint(_)))
        );
    });
    let polygon = editor.read_with(visual, |e, _| e.scene().clone());
    visual.simulate_keystrokes("enter");
    let p = control(&editor, visual, Control::Vertex(0));
    drag(visual, p, p + point(px(-30.), px(20.)));
    editor.read_with(visual, |e, _| {
        assert!(linear::is_closed(&e.scene().elements[0]));
        assert_ne!(e.scene(), &polygon);
    });
    check_roundtrip(&editor, visual);
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), polygon);
    visual.simulate_keystrokes("escape ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.scene().clone()),
        open_line
    );
    visual.simulate_keystrokes("ctrl-shift-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), polygon);
    visual.simulate_keystrokes("ctrl-a");
    button(visual, "drawing-polygon");
    editor.read_with(visual, |e, _| {
        assert!(!linear::is_polygon(&e.scene().elements[0]));
        assert_eq!(e.scene().elements[0].style.background_color, "transparent");
        assert_eq!(e.scene().elements[0].points(), polygon.elements[0].points());
        assert!(
            e.selection_frame()
                .unwrap()
                .controls(e.viewport.zoom)
                .iter()
                .any(|(c, _)| matches!(c, Control::Endpoint(_)))
        );
    });
    assert!(visual.debug_bounds("drawing-polygon").is_none());
    check_roundtrip(&editor, visual);
}

#[gpui::test]
fn large_polygon_can_insert_beyond_the_bucket_budget_and_move_the_seam(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let mut points = vec![[400., 200.], [800., 200.], [800., 500.]];
    let count = linear::MAX_POLYGON_POINTS - 4;
    points.extend((0..count).map(|i| {
        [
            800. - 400. * (i + 1) as f64 / count as f64,
            500. + (i % 2) as f64,
        ]
    }));
    points.push(points[0]);
    let mut polygon = Element::new(
        "paint",
        linear::point_bounds(&points),
        ElementKind::Line {
            points: Vec::new(),
            properties: drawing::LineProperties {
                polygon: true,
                ..Default::default()
            },
        },
    );
    linear::set_vertices(&mut polygon, &points);
    editor.update(visual, |e, cx| {
        e.document = drawing::Document::new(Scene {
            elements: vec![polygon],
            ..Default::default()
        });
        cx.notify();
    });
    visual.simulate_keystrokes("ctrl-a enter");
    let insert = control(&editor, visual, Control::Insert(1));
    drag(visual, insert, insert + point(px(0.), px(30.)));
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements[0].points().unwrap().len(), 1537);
        assert!(
            e.selection_frame()
                .unwrap()
                .controls(e.viewport.zoom)
                .iter()
                .any(|(c, _)| matches!(c, Control::Insert(_)))
        );
    });
    let start = control(&editor, visual, Control::Vertex(0));
    drag(visual, start, start + point(px(-20.), px(20.)));
    editor.read_with(visual, |e, _| {
        let polygon = &e.scene().elements[0];
        assert_eq!(polygon.geometry.x, 380.);
        assert!(linear::is_closed(polygon));
    });
    check_roundtrip(&editor, visual);
    visual.simulate_keystrokes("ctrl-z ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(linear::vertices(&e.scene().elements[0]), points)
    });
}

#[gpui::test]
fn polygon_background_conversion_respects_the_entire_selection(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for companion in ["line", "two-point-line", "rectangle", "arrow"] {
        editor.update(visual, |e, cx| {
            let mut line = Element::new(
                "line",
                Geometry {
                    x: 420.,
                    y: 200.,
                    width: 100.,
                    height: 100.,
                },
                ElementKind::Line {
                    points: vec![[0., 0.], [100., 0.], [100., 100.]],
                    properties: Default::default(),
                },
            );
            line.style.background_color = "transparent".into();
            let mut other = line.clone();
            other.id = "other".into();
            other.geometry.x = 700.;
            match companion {
                "two-point-line" => linear::set_vertices(&mut other, &[[700., 200.], [800., 300.]]),
                "rectangle" => other.kind = ElementKind::Rectangle,
                "arrow" => {
                    other.kind = ElementKind::Arrow {
                        points: vec![[0., 0.], [100., 100.]],
                        heads: Default::default(),
                        start_binding: None,
                        end_binding: None,
                        elbow: None,
                    };
                }
                _ => {}
            }
            e.document = crate::Document::new(Scene {
                elements: vec![line, other],
                ..Default::default()
            });
            e.set_selection(["line".into(), "other".into()].into());
            cx.notify();
        });
        assert!(visual.debug_bounds("drawing-polygon").is_none());
        let before = editor.read_with(visual, |e, _| e.scene().clone());
        button(visual, "drawing-fill-3");
        editor.read_with(visual, |e, _| {
            assert!(e.error.is_none(), "{:?}", e.error);
            assert_eq!(
                linear::is_polygon(&e.scene().elements[0]),
                companion == "line"
            );
            assert_eq!(e.properties().polygon.available(), companion == "line");
            if companion != "line" {
                assert_eq!(e.scene().elements[0].points(), before.elements[0].points());
            }
        });
        check_roundtrip(&editor, visual);
        if companion == "line" {
            button(visual, "drawing-polygon");
            editor.read_with(visual, |e, _| {
                assert!(e.scene().elements.iter().all(
                    |el| !linear::is_polygon(el) && el.style.background_color == "transparent"
                ));
            });
            visual.simulate_keystrokes("ctrl-z");
        }
        visual.simulate_keystrokes("ctrl-z");
        assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), before);
    }
}

#[gpui::test]
fn closing_a_line_uses_existing_background_without_polygon_toggle(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-line");
    editor.update_in(visual, |e, window, cx| {
        e.apply_property(
            crate::properties::Change::Fill("#a5d8ff".into()),
            window,
            cx,
        );
        e.apply_property(
            crate::properties::Change::FillStyle(drawing::FillStyle::Hachure),
            window,
            cx,
        );
    });
    for p in [[420., 200.], [620., 200.], [620., 400.], [420., 400.]] {
        let p = screen(&editor, visual, p);
        visual.simulate_mouse_move(p, MouseButton::Left, Default::default());
        visual.simulate_mouse_down(p, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(p, MouseButton::Left, Default::default());
    }
    let tip = screen(&editor, visual, [423., 204.]);
    visual.simulate_mouse_move(tip, MouseButton::Left, Default::default());
    visual.simulate_keystrokes("enter");
    editor.read_with(visual, |e, _| {
        let line = &e.scene().elements[0];
        assert!(!linear::is_polygon(line));
        assert!(!linear::is_closed(line));
        assert!(linear::is_loop(line));
        assert!(!drawing::geometry::hatch_paths(line).is_empty());
        assert!(drawing::geometry::hit(line, [520., 300.], 0.));
    });
    check_roundtrip(&editor, visual);
    let p = control(&editor, visual, Control::Endpoint(false));
    let away = screen(&editor, visual, [450., 250.]);
    drag(visual, p, away);
    editor.read_with(visual, |e, _| {
        let line = &e.scene().elements[0];
        assert!(!linear::is_loop(line));
        assert!(drawing::geometry::hatch_paths(line).is_empty());
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert!(linear::is_loop(&e.scene().elements[0]));
    });
    check_roundtrip(&editor, visual);
}

#[gpui::test]
fn path_type_vertex_edit_cancel_undo_and_roundtrip(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "arrow", [180., 200.], [580., 300.]);
    let original = editor.read_with(visual, |e, _| e.scene().clone());
    button(visual, "drawing-arrow-type-curved");
    let p = control(&editor, visual, Control::Insert(1));
    drag(visual, p, p + point(px(0.), px(-120.)));
    editor.read_with(visual, |e, _| {
        let arrow = &e.scene().elements[0];
        assert_eq!(arrow.arrow_type(), ArrowType::Curved);
        assert_eq!(arrow.points().unwrap().len(), 3);
        assert!(linear::flatten(arrow).len() > 3);
    });
    let baseline = editor.read_with(visual, |e, _| e.scene().clone());
    let p = control(&editor, visual, Control::Vertex(1));
    visual.simulate_mouse_down(p, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        p + point(px(80.), px(0.)),
        MouseButton::Left,
        Default::default(),
    );
    visual.simulate_keystrokes("escape");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), baseline);
    visual.simulate_keystrokes("ctrl-z ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), original);
    check_roundtrip(&editor, visual);
}

#[gpui::test]
fn click_paths_commit_once_and_escape_leaves_no_partial_element(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for cancel in [true, false] {
        button(visual, "drawing-tool-line");
        let a = screen(&editor, visual, [420., 200.]);
        let b = screen(&editor, visual, [620., 300.]);
        let c = screen(&editor, visual, [820., 200.]);
        visual.simulate_mouse_down(a, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(a, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(b, MouseButton::Left, Default::default());
        visual.simulate_mouse_down(b, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(b, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(c, MouseButton::Left, Default::default());
        visual.simulate_keystrokes(if cancel { "escape" } else { "enter" });
        editor.read_with(visual, |e, _| {
            assert!(e.gesture.is_none());
            assert_eq!(e.scene().elements.len(), usize::from(!cancel));
            if !cancel {
                assert_eq!(e.scene().elements[0].points().unwrap().len(), 3);
            }
        });
    }
    check_roundtrip(&editor, visual);
    visual.simulate_keystrokes("ctrl-z");
    assert!(editor.read_with(visual, |e, _| e.scene().elements.is_empty()));
}

#[gpui::test]
fn elbow_segments_can_be_pinned_unpinned_and_undone(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-arrow");
    button(visual, "drawing-arrow-type-elbow");
    let a = screen(&editor, visual, [420., 200.]);
    let b = screen(&editor, visual, [820., 400.]);
    drag(visual, a, b);
    let original = editor.read_with(visual, |e, _| e.scene().clone());
    let p = control(&editor, visual, Control::Segment(1));
    drag(visual, p, p + point(px(60.), px(60.)));
    let index = editor.read_with(visual, |e, _| {
        let ElementKind::Arrow { elbow: Some(r), .. } = &e.scene().elements[0].kind else {
            panic!()
        };
        assert_eq!(r.fixed_segments.as_ref().unwrap().len(), 1);
        r.fixed_segments.as_ref().unwrap()[0].index
    });
    check_roundtrip(&editor, visual);
    let p = control(&editor, visual, Control::Segment(index));
    let pinned = editor.read_with(visual, |e, _| e.scene().clone());
    button(visual, "drawing-arrow-type-elbow");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), pinned);
    let modifiers = gpui::Modifiers {
        alt: true,
        ..Default::default()
    };
    visual.simulate_mouse_down(p, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(p, MouseButton::Left, modifiers);
    editor.read_with(visual, |e, _| {
        let ElementKind::Arrow { elbow: Some(r), .. } = &e.scene().elements[0].kind else {
            panic!()
        };
        assert!(r.fixed_segments.as_ref().is_none_or(Vec::is_empty));
    });
    visual.simulate_keystrokes("ctrl-z ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), original);
}

#[gpui::test]
fn path_clicks_confirm_the_snapped_tip_and_commit_without_a_mouse_move(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let shift = gpui::Modifiers {
        shift: true,
        alt: true,
        ..Default::default()
    };
    for double_finish in [false, true] {
        button(visual, "drawing-tool-line");
        let a = screen(&editor, visual, [420., 200.]);
        visual.simulate_click(a, Default::default());
        let b = screen(&editor, visual, [620., 215.]);
        visual.simulate_mouse_move(b, MouseButton::Left, shift);
        let preview = editor.read_with(visual, |e, _| linear::vertices(&e.scene().elements[0]));
        visual.simulate_mouse_down(b, MouseButton::Left, shift);
        visual.simulate_mouse_up(b, MouseButton::Left, shift);
        assert_eq!(
            editor.read_with(visual, |e, _| linear::vertices(&e.scene().elements[0])),
            preview
        );
        assert_eq!(preview, vec![[420., 200.], [620., 200.]]);
        // No mouse move between confirming b and clicking c. The click itself
        // must refresh the tip, using snapped b rather than its raw pointer.
        let c = screen(&editor, visual, [635., 400.]);
        visual.simulate_event(gpui::MouseDownEvent {
            position: c,
            button: MouseButton::Left,
            modifiers: shift,
            click_count: if double_finish { 2 } else { 1 },
            ..Default::default()
        });
        visual.simulate_mouse_up(c, MouseButton::Left, shift);
        if !double_finish {
            // Commit derives from the draft even if its paint cache is gone.
            editor.update(visual, |e, _| e.preview = None);
            visual.simulate_keystrokes("enter");
        }
        editor.read_with(visual, |e, _| {
            assert!(e.gesture.is_none());
            assert_eq!(
                linear::vertices(&e.document.scene().elements[0]),
                vec![[420., 200.], [620., 200.], [620., 400.]]
            );
        });
        check_roundtrip(&editor, visual);
        visual.simulate_keystrokes("ctrl-z");
        assert!(editor.read_with(visual, |e, _| e.scene().elements.is_empty()));
    }
}

#[gpui::test]
fn drag_and_click_creation_share_path_styles_and_bindings(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for tool in ["drawing-tool-line", "drawing-tool-arrow"] {
        for alt in [false, true] {
            editor.update(visual, |e, cx| {
                e.document = crate::Document::new(Scene {
                    elements: [("a", 420.), ("b", 820.)]
                        .map(|(id, x)| {
                            Element::new(
                                id,
                                Geometry {
                                    x,
                                    y: 200.,
                                    width: 100.,
                                    height: 100.,
                                },
                                ElementKind::Rectangle,
                            )
                        })
                        .to_vec(),
                    ..Default::default()
                });
                e.set_selection(Default::default());
                e.arrow_type = ArrowType::Curved;
                e.style.roundness = Some(drawing::Roundness {
                    kind: 3,
                    value: None,
                });
                cx.notify();
            });
            let modifiers = gpui::Modifiers {
                alt,
                ..Default::default()
            };
            let a = screen(&editor, visual, [470., 250.]);
            let b = screen(&editor, visual, [870., 250.]);
            button(visual, tool);
            visual.simulate_mouse_down(a, MouseButton::Left, modifiers);
            visual.simulate_mouse_move(b, MouseButton::Left, modifiers);
            visual.simulate_mouse_up(b, MouseButton::Left, modifiers);
            let dragged =
                editor.read_with(visual, |e, _| e.scene().elements.last().unwrap().clone());
            visual.simulate_keystrokes("ctrl-z");
            button(visual, tool);
            visual.simulate_mouse_down(a, MouseButton::Left, modifiers);
            visual.simulate_mouse_up(a, MouseButton::Left, modifiers);
            visual.simulate_mouse_down(b, MouseButton::Left, modifiers);
            visual.simulate_mouse_up(b, MouseButton::Left, modifiers);
            visual.simulate_keystrokes("enter");
            editor.read_with(visual, |e, _| {
                let clicked = e.scene().elements.last().unwrap();
                assert_eq!(clicked.kind, dragged.kind);
                assert_eq!(clicked.geometry, dragged.geometry);
                assert_eq!(clicked.style, dragged.style);
            });
            check_roundtrip(&editor, visual);
        }
    }
}

#[gpui::test]
fn path_icon_buttons_keep_their_actions_and_undo(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [300., 100.], [480., 220.]);
    draw(visual, "ellipse", [700., 100.], [880., 220.]);
    draw(visual, "arrow", [480., 160.], [700., 160.]);
    visual.run_until_parked();
    assert!(visual.debug_bounds("drawing-binding-inside").is_none());
    assert!(visual.debug_bounds("drawing-binding-orbit").is_none());
    for (id, kind) in [
        ("drawing-arrow-type-curved", ArrowType::Curved),
        ("drawing-arrow-type-elbow", ArrowType::Elbow),
        ("drawing-arrow-type-straight", ArrowType::Straight),
    ] {
        button(visual, id);
        assert_eq!(
            editor.read_with(visual, |e, _| e.properties().arrow_type),
            Value::Common(kind)
        );
        check_roundtrip(&editor, visual);
    }
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.properties().arrow_type),
        Value::Common(ArrowType::Elbow)
    );
}

#[gpui::test]
fn arrow_text_is_owned_editable_and_movable_without_resizing_path(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "arrow", [180., 200.], [580., 300.]);
    let path = editor.read_with(visual, |e, _| e.scene().elements[0].clone());
    visual.simulate_keystrokes("enter");
    visual.simulate_input("Arrow label");
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements[0].geometry, path.geometry);
        assert_eq!(e.scene().elements[0].kind, path.kind);
        assert_eq!(e.scene().elements[1].container_id(), Some(path.id.as_str()));
        assert!(!e.properties().vertical_align.available());
        assert!(
            e.property_targets(crate::properties::Property::VerticalAlign)
                .is_empty()
        );
    });
    let p = control(&editor, visual, Control::Label);
    let to = screen(&editor, visual, linear::point_at(&path, 0.75));
    drag(visual, p, to);
    editor.read_with(visual, |e, _| {
        let ElementKind::Text(t) = &e.scene().elements[1].kind else {
            panic!()
        };
        assert!((t.label_position.unwrap() - 0.75).abs() < 1e-6);
    });
    check_roundtrip(&editor, visual);
    visual.simulate_keystrokes("delete");
    assert!(editor.read_with(visual, |e, _| e.scene().elements.is_empty()));
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().elements.len()), 2);
}

#[gpui::test]
fn vertical_alignment_applies_to_shapes_and_live_drafts_without_font_changes(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    for kind in [
        ElementKind::Rectangle,
        ElementKind::Ellipse,
        ElementKind::Diamond,
    ] {
        editor.update(visual, |e, cx| {
            e.document = crate::Document::new(Scene {
                elements: vec![Element::new(
                    "node",
                    Geometry {
                        x: 420.,
                        y: 220.,
                        width: 240.,
                        height: 160.,
                    },
                    kind,
                )],
                ..Default::default()
            });
            e.selected = ["node".into()].into_iter().collect();
            e.tool = crate::interaction::Tool::Select;
            cx.notify();
        });
        visual.run_until_parked();
        visual.simulate_keystrokes("enter");
        visual.simulate_input("Text");
        visual.simulate_keystrokes("escape");
        let font = editor.read_with(visual, |e, _| {
            let ElementKind::Text(t) = &e.scene().elements[1].kind else {
                panic!()
            };
            t.font_family
        });
        for align in [
            VerticalAlign::Top,
            VerticalAlign::Bottom,
            VerticalAlign::Middle,
        ] {
            button(
                visual,
                match align {
                    VerticalAlign::Top => "drawing-vertical-top",
                    VerticalAlign::Middle => "drawing-vertical-middle",
                    VerticalAlign::Bottom => "drawing-vertical-bottom",
                },
            );
            visual.run_until_parked();
            editor.read_with(visual, |e, _| {
                assert_eq!(e.properties().vertical_align, Value::Common(align));
                let area = relations::text_area(&e.scene().elements[0]);
                let label = &e.scene().elements[1];
                assert_eq!(
                    e.property_targets(crate::properties::Property::VerticalAlign),
                    [label.id.clone()].into_iter().collect()
                );
                let ElementKind::Text(t) = &label.kind else {
                    panic!()
                };
                assert_eq!(t.font_family, font);
                let expected = match align {
                    VerticalAlign::Top => area.y,
                    VerticalAlign::Middle => area.y + (area.height - label.geometry.height) / 2.,
                    VerticalAlign::Bottom => area.y + area.height - label.geometry.height,
                };
                assert!((label.geometry.y - expected).abs() < 1e-8);
            });
            visual.simulate_keystrokes("enter");
            visual.simulate_input(" more");
            visual.run_until_parked();
            let draft = editor.read_with(visual, |e, _| {
                e.text.as_ref().unwrap().preview_scene().unwrap().elements[1]
                    .geometry
                    .clone()
            });
            visual.simulate_keystrokes("escape");
            assert_eq!(
                editor.read_with(visual, |e, _| e.scene().elements[1].geometry.clone()),
                draft
            );
            check_roundtrip(&editor, visual);
        }
    }
}
