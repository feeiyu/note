use super::*;
use drawing::{Document, Element, Geometry, Scene};
use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, Modifiers};
use std::collections::HashSet;

fn scene() -> Scene {
    Scene {
        elements: vec![Element::new(
            "root",
            Geometry {
                x: 450.,
                y: 300.,
                width: 100.,
                height: 60.,
            },
            ElementKind::Rectangle,
        )],
        ..Default::default()
    }
}

fn key(value: &str) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke::parse(value).unwrap(),
        is_held: false,
        prefer_character_input: false,
    }
}

#[gpui::test]
fn flowchart_fades_only_pending_nodes_and_arrows(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update_in(visual, |e, window, cx| {
        let mut original = scene();
        original.elements[0].style.opacity = 60.;
        e.document = Document::new(original.clone());
        e.selected = HashSet::from(["root".into()]);
        e.key_down(&key("alt-right"), window, cx);
        assert!(e.preview.is_none(), "Alt does not create branches");
        e.key_down(&key("ctrl-right"), window, cx);
        e.key_up(
            &KeyUpEvent {
                keystroke: Keystroke::parse("ctrl-right").unwrap(),
            },
            window,
            cx,
        );
        let preview = e.preview.as_ref().unwrap();
        assert_eq!(preview.elements.len(), 3);
        for (index, element) in preview.elements.iter().enumerate() {
            assert_eq!(element.style.opacity, 60.);
            let painted = e.flowchart_paint_element(index, element);
            assert_eq!(painted.style.opacity, if index == 0 { 60. } else { 12. });
        }
        assert_eq!(e.document.scene(), &original);

        e.finish_flowchart(Modifiers::default(), cx);
        assert!(e.preview.is_none());
        let committed = e.document.scene();
        assert_eq!(committed.elements.len(), 3);
        for (index, element) in committed.elements.iter().enumerate() {
            assert_eq!(element.style.opacity, 60.);
            assert_eq!(e.flowchart_paint_element(index, element).style.opacity, 60.);
        }
    });
}

#[gpui::test]
fn flowchart_avoids_connected_nodes_and_cancellation_keeps_history(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update_in(visual, |e, window, cx| {
        e.document = Document::new(scene());
        e.selected = HashSet::from(["root".into()]);
        e.key_down(&key("ctrl-right"), window, cx);
        e.finish_flowchart(Modifiers::default(), cx);
        let committed = e.document.scene().clone();
        let existing = &committed.elements[1].geometry;
        e.selected = HashSet::from(["root".into()]);
        e.key_down(&key("ctrl-right"), window, cx);
        let draft = e.preview.as_ref().unwrap();
        let next = &draft.elements[3].geometry;
        assert_eq!(next.x, existing.x);
        assert!(
            next.y >= existing.y + existing.height + 100.
                || next.y + next.height + 100. <= existing.y
        );
        e.cancel_gesture();
        assert_eq!(e.document.scene(), &committed);
        assert!(e.preview.is_none());
        e.history(false, cx);
        assert_eq!(e.document.scene(), &scene());
        assert!(!e.document.can_undo());
    });
}

#[gpui::test]
fn lasso_alt_switch_and_escape_do_not_edit_the_scene(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update_in(visual, |e, window, cx| {
        e.document = Document::new(scene());
        e.selected = HashSet::from(["root".into()]);
        let start = e.viewport.to_screen([400., 250.], e.bounds);
        let end = e.viewport.to_screen([570., 390.], e.bounds);
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        e.mouse_down(
            &gpui::MouseDownEvent {
                position: start,
                button: MouseButton::Left,
                modifiers: alt,
                ..Default::default()
            },
            window,
            cx,
        );
        e.mouse_move(
            &gpui::MouseMoveEvent {
                position: end,
                modifiers: alt,
                ..Default::default()
            },
            window,
            cx,
        );
        assert!(matches!(e.gesture, Some(crate::Gesture::Lasso { .. })));
        e.key_down(&key("escape"), window, cx);
        assert_eq!(e.selected, HashSet::from(["root".into()]));
        e.mouse_down(
            &gpui::MouseDownEvent {
                position: start,
                button: MouseButton::Left,
                ..Default::default()
            },
            window,
            cx,
        );
        e.mouse_move(
            &gpui::MouseMoveEvent {
                position: end,
                modifiers: alt,
                ..Default::default()
            },
            window,
            cx,
        );
        assert!(matches!(e.gesture, Some(crate::Gesture::Lasso { .. })));
        e.mouse_move(
            &gpui::MouseMoveEvent {
                position: end,
                ..Default::default()
            },
            window,
            cx,
        );
        assert!(matches!(e.gesture, Some(crate::Gesture::Marquee { .. })));
        assert!(e.selected.contains("root"));
        e.mouse_up(
            &gpui::MouseUpEvent {
                position: end,
                button: MouseButton::Left,
                ..Default::default()
            },
            window,
            cx,
        );
        assert!(!e.document.can_undo());
        assert_eq!(e.document.scene(), &scene());
    });
}

#[gpui::test]
fn lasso_skips_subpixel_moves_but_samples_release(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for zoom in [0.5, 1., 2.] {
        editor.update_in(visual, |e, window, cx| {
            e.document = Document::new(scene());
            e.viewport.zoom = zoom;
            let alt = Modifiers {
                alt: true,
                ..Default::default()
            };
            // Start outside the shape's screen-sized hit tolerance.
            let start = e.viewport.to_screen([430., 280.], e.bounds);
            e.mouse_down(
                &gpui::MouseDownEvent {
                    position: start,
                    button: MouseButton::Left,
                    modifiers: alt,
                    ..Default::default()
                },
                window,
                cx,
            );
            for _ in 0..100 {
                e.mouse_move(
                    &gpui::MouseMoveEvent {
                        position: start + point(px(1.), px(0.)),
                        modifiers: alt,
                        ..Default::default()
                    },
                    window,
                    cx,
                );
            }
            let Some(crate::Gesture::Lasso { points, .. }) = &e.gesture else {
                panic!()
            };
            assert_eq!(points.len(), 1);
            for p in [[570., 280.], [570., 380.]] {
                e.mouse_move(
                    &gpui::MouseMoveEvent {
                        position: e.viewport.to_screen(p, e.bounds),
                        modifiers: alt,
                        ..Default::default()
                    },
                    window,
                    cx,
                );
            }
            assert!(
                !e.selected.contains("root"),
                "triangle does not enclose the rectangle"
            );
            e.mouse_up(
                &gpui::MouseUpEvent {
                    position: e.viewport.to_screen([430., 380.], e.bounds),
                    button: MouseButton::Left,
                    modifiers: alt,
                    ..Default::default()
                },
                window,
                cx,
            );
            assert!(!e.document.can_undo());
        });
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            assert!(
                e.selected.contains("root"),
                "release completes the rectangle"
            );
            assert!(e.gesture.is_none());
        });
    }
}

#[gpui::test]
fn lasso_coalesces_long_input_and_discards_canceled_work(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for cancel in [true, false] {
        editor.update_in(visual, |e, window, cx| {
            e.document = Document::new(scene());
            e.selected.clear();
            let alt = Modifiers {
                alt: true,
                ..Default::default()
            };
            let at = |i: usize| {
                let a = i as f64 * std::f64::consts::TAU / 240.;
                [500. + 180. * a.cos(), 330. + 180. * a.sin()]
            };
            e.mouse_down(
                &gpui::MouseDownEvent {
                    position: e.viewport.to_screen(at(0), e.bounds),
                    button: MouseButton::Left,
                    modifiers: alt,
                    ..Default::default()
                },
                window,
                cx,
            );
            // No executor turn between events: all input after the first
            // submission must coalesce, not enqueue 1,200 background jobs.
            for i in 1..=1200 {
                e.mouse_move(
                    &gpui::MouseMoveEvent {
                        position: e.viewport.to_screen(at(i), e.bounds),
                        modifiers: alt,
                        ..Default::default()
                    },
                    window,
                    cx,
                );
            }
            assert!(
                e.selected.is_empty(),
                "selection must not run on the input thread"
            );
            if cancel {
                e.cancel_gesture();
            } else {
                e.mouse_up(
                    &gpui::MouseUpEvent {
                        position: e.viewport.to_screen(at(1200), e.bounds),
                        button: MouseButton::Left,
                        modifiers: alt,
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                assert!(
                    matches!(&e.gesture, Some(crate::Gesture::Lasso {work, ..}) if work.is_finished())
                );
            }
        });
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            assert_eq!(e.selected.contains("root"), !cancel);
            assert!(e.gesture.is_none());
            assert!(e.error.is_none(), "{:?}", e.error);
            assert_eq!(e.document.scene(), &scene());
        });
    }
}

#[gpui::test]
fn lasso_reuses_prepared_mesh_until_view_or_input_changes(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update_in(visual, |e, window, cx| {
        e.document = Document::new(scene());
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        e.mouse_down(
            &gpui::MouseDownEvent {
                position: e.viewport.to_screen([400., 250.], e.bounds),
                button: MouseButton::Left,
                modifiers: alt,
                ..Default::default()
            },
            window,
            cx,
        );
        for p in [[600., 250.], [600., 400.], [400., 400.]] {
            e.mouse_move(
                &gpui::MouseMoveEvent {
                    position: e.viewport.to_screen(p, e.bounds),
                    modifiers: alt,
                    ..Default::default()
                },
                window,
                cx,
            );
        }
    });
    visual.run_until_parked();
    let cached = editor.update(visual, |e, cx| {
        let Some(crate::Gesture::Lasso { work, .. }) = &e.gesture else {
            panic!()
        };
        assert!(e.selected.contains("root"));
        let address = work
            .mesh(e.viewport, e.bounds)
            .unwrap()
            .fill
            .vertices
            .as_ptr() as usize;
        cx.notify();
        address
    });
    visual.run_until_parked();
    editor.update(visual, |e, cx| {
        let Some(crate::Gesture::Lasso { work, .. }) = &e.gesture else {
            panic!()
        };
        assert_eq!(
            work.mesh(e.viewport, e.bounds)
                .unwrap()
                .fill
                .vertices
                .as_ptr() as usize,
            cached
        );
        e.viewport.zoom *= 2.;
        assert!(work.mesh(e.viewport, e.bounds).is_none());
        cx.notify();
    });
    visual.run_until_parked();
    editor.update(visual, |e, _| {
        let Some(crate::Gesture::Lasso { work, .. }) = &e.gesture else {
            panic!()
        };
        assert!(work.mesh(e.viewport, e.bounds).is_some());
        assert!(e.selected.contains("root"));
        e.cancel_gesture();
    });
}

#[gpui::test]
fn flowchart_repeats_preview_then_release_commits_bound_branches_once(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for direction in ["left", "right", "up", "down"] {
        editor.update_in(visual, |e, window, cx| {
            e.document = Document::new(scene());
            e.selected = HashSet::from(["root".into()]);
            for _ in 0..3 {
                e.key_down(&key(&format!("ctrl-{direction}")), window, cx);
            }
            assert_eq!(e.document.scene(), &scene());
            assert!(!e.document.can_undo());
            let preview = e.preview.as_ref().unwrap();
            assert_eq!(preview.elements.len(), 7);
            for node in preview.elements.iter().skip(1).filter(|n| n.is_shape()) {
                match direction {
                    "left" => assert_eq!(node.geometry.x, 250.),
                    "right" => assert_eq!(node.geometry.x, 650.),
                    "up" => assert_eq!(node.geometry.y, 140.),
                    _ => assert_eq!(node.geometry.y, 460.),
                }
                assert_eq!(node.style, preview.elements[0].style);
                assert!(node.group_ids.is_empty());
            }
            // Releasing an arrow while Ctrl stays held must not commit.
            e.key_up(
                &KeyUpEvent {
                    keystroke: Keystroke::parse(&format!("ctrl-{direction}")).unwrap(),
                },
                window,
                cx,
            );
            assert!(e.preview.is_some());
            e.binding_modifiers_changed(
                &gpui::ModifiersChangedEvent {
                    modifiers: Modifiers::default(),
                    capslock: Default::default(),
                },
                window,
                cx,
            );
            assert!(e.preview.is_none());
            assert!(e.error.is_none(), "{:?}", e.error);
            let result = e.document.scene().clone();
            assert_eq!(result.elements.len(), 7);
            assert_eq!(e.selected.len(), 1);
            assert!(!e.selected.contains("root"));
            for arrow in result.elements.iter().filter(|n| !n.is_shape()) {
                let ElementKind::Arrow {
                    start_binding,
                    end_binding,
                    elbow,
                    ..
                } = &arrow.kind
                else {
                    panic!()
                };
                assert!(elbow.is_some());
                assert_eq!(start_binding.as_ref().unwrap().element_id, "root");
                assert!(
                    result
                        .elements
                        .iter()
                        .any(|n| n.id == end_binding.as_ref().unwrap().element_id)
                );
                for edge in drawing::linear::vertices(arrow).windows(2) {
                    assert!(edge[0][0] == edge[1][0] || edge[0][1] == edge[1][1]);
                }
            }
            let bytes = drawing::excalidraw::encode(&result, Limits::default()).unwrap();
            assert_eq!(
                drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
                result
            );
            e.history(false, cx);
            assert_eq!(e.document.scene(), &scene());
            assert!(!e.document.can_undo());
            e.history(true, cx);
            assert_eq!(e.document.scene(), &result);
        });
    }
}

#[gpui::test]
fn flowchart_direction_change_cancel_and_unsupported_selection(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update_in(visual, |e, window, cx| {
        e.document = Document::new(scene());
        e.selected = HashSet::from(["root".into()]);
        e.key_down(&key("ctrl-right"), window, cx);
        e.key_down(&key("ctrl-right"), window, cx);
        e.key_down(&key("ctrl-down"), window, cx);
        assert_eq!(e.preview.as_ref().unwrap().elements.len(), 3);
        e.key_down(&key("escape"), window, cx);
        assert!(e.preview.is_none());
        assert_eq!(e.document.scene(), &scene());
        assert!(e.selected.contains("root"));
        e.key_down(&key("ctrl-shift-right"), window, cx);
        assert_eq!(e.document.scene(), &scene());
        assert!(e.preview.is_none());
        e.selected.clear();
        e.key_down(&key("ctrl-right"), window, cx);
        assert!(e.preview.is_none());
        assert!(!e.document.can_undo());
        // Plain and Shift arrows retain the existing movement behavior.
        e.selected.insert("root".into());
        e.key_down(&key("right"), window, cx);
        e.key_down(&key("shift-right"), window, cx);
        assert_eq!(e.document.scene().elements[0].geometry.x, 461.);
    });
}

#[gpui::test]
fn lasso_pointer_selection_is_transient_additive_and_zoom_independent(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for zoom in [0.5, 1., 2.] {
        for additive in [false, true] {
            let points = editor.update(visual, |e, cx| {
                let mut s = scene();
                let mut outside = s.elements[0].clone();
                outside.id = "outside".into();
                outside.geometry.x = 600.;
                s.elements.push(outside);
                e.document = Document::new(s);
                e.selected = HashSet::from(["outside".into()]);
                e.viewport.zoom = zoom;
                e.viewport.offset = [500. - 500. * zoom, 350. - 350. * zoom];
                cx.notify();
                // A concave outline excludes the second shape, although it is
                // inside the lasso's bounding rectangle.
                [
                    [420., 270.],
                    [740., 270.],
                    [740., 290.],
                    [570., 290.],
                    [570., 390.],
                    [420., 390.],
                ]
                .map(|p| e.viewport.to_screen(p, e.bounds))
            });
            visual.run_until_parked();
            let mods = Modifiers {
                alt: true,
                shift: additive,
                ..Default::default()
            };
            visual.simulate_mouse_down(points[0], MouseButton::Left, mods);
            for p in &points[1..] {
                visual.simulate_mouse_move(*p, MouseButton::Left, mods);
            }
            visual.simulate_mouse_up(points[0], MouseButton::Left, mods);
            editor.read_with(visual, |e, _| {
                assert!(e.selected.contains("root"), "{:?}", e.selected);
                assert_eq!(e.selected.contains("outside"), additive);
                assert!(!e.document.can_undo());
                assert!(e.preview.is_none());
            });
        }
    }
}
