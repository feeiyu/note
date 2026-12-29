//! First-batch Excalidraw interaction contracts, including negative states.
use super::*;
use crate::{Document, Gesture, Scene, interaction::Tool};
use drawing::{Element, Geometry, Text, TextAlign, geometry, relations};
use gpui::{CursorStyle, KeyDownEvent, Keystroke, Modifiers, MouseDownEvent};
use std::collections::HashSet;

fn node(kind: ElementKind) -> Element {
    Element::new(
        "node",
        Geometry {
            x: 420.,
            y: 220.,
            width: 240.,
            height: 160.,
        },
        kind,
    )
}

fn scene_with_label(kind: ElementKind) -> Scene {
    let mut scene = Scene::default();
    scene.elements.push(node(kind));
    scene.elements.push(Element::new(
        "label",
        Geometry {
            x: 0.,
            y: 0.,
            width: 60.,
            height: 25.,
        },
        ElementKind::Text(Text {
            text: "label".into(),
            font_family: Default::default(),
            font_size: 20.,
            align: TextAlign::Center,
            vertical_align: drawing::VerticalAlign::Middle,
            label_position: None,
            container_id: Some("node".into()),
            wrapped_text: None,
            options: Default::default(),
        }),
    ));
    relations::sync(&mut scene);
    scene
}

fn screen(
    editor: &Entity<DrawingEditor>,
    visual: &VisualTestContext,
    p: [f64; 2],
) -> Point<Pixels> {
    editor.read_with(visual, |e, _| e.viewport.to_screen(p, e.bounds))
}

fn multi_click(visual: &mut VisualTestContext, position: Point<Pixels>, clicks: usize) {
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        click_count: clicks,
        ..Default::default()
    });
    visual.simulate_mouse_up(position, MouseButton::Left, Default::default());
    visual.run_until_parked();
}

#[gpui::test]
fn arrangement_units_keep_labels_and_outer_groups_together(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, _| {
        let mut scene = scene_with_label(ElementKind::Rectangle);
        let mut sibling = node(ElementKind::Ellipse);
        sibling.id = "sibling".into();
        sibling.geometry.x += 300.;
        scene.elements.push(sibling);
        e.document = Document::new(scene.clone());
        e.set_selection(HashSet::from(["label".into(), "sibling".into()]));
        assert_eq!(
            e.arrangement_units().map(<[_]>::len).collect::<Vec<_>>(),
            [2, 1]
        );
        relations::group(&mut scene, &e.selected, "outer".into());
        e.document = Document::new(scene);
        assert_eq!(
            e.arrangement_units().map(<[_]>::len).collect::<Vec<_>>(),
            [3]
        );
    });
}

#[gpui::test]
fn rectangles_default_to_round_and_can_still_be_sharp(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.simulate_keystrokes("r");
    let start = screen(&editor, visual, [420., 220.]);
    let end = screen(&editor, visual, [660., 380.]);
    drag(visual, start, end);
    editor.read_with(visual, |e, _| {
        let scene = e.document.scene();
        assert_eq!(scene.elements[0].style.roundness.unwrap().kind, 3);
        let bytes = drawing::excalidraw::encode(scene, Limits::default()).unwrap();
        assert_eq!(
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
            *scene
        );
    });

    visual.simulate_keystrokes("r");
    button(visual, "drawing-roundness-sharp");
    let start = start + point(px(280.), px(0.));
    let end = end + point(px(280.), px(0.));
    drag(visual, start, end);
    editor.read_with(visual, |e, _| {
        assert!(e.document.scene().elements[0].style.roundness.is_some());
        assert!(e.document.scene().elements[1].style.roundness.is_none());
    });
}

#[gpui::test]
fn alt_drag_commits_one_copy_and_remaps_the_group_and_label(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let mut original = scene_with_label(ElementKind::Rectangle);
    let mut sibling = node(ElementKind::Ellipse);
    sibling.id = "sibling".into();
    sibling.geometry.x += 300.;
    original.elements.push(sibling);
    relations::group(
        &mut original,
        &HashSet::from(["node".into(), "sibling".into()]),
        "group".into(),
    );
    editor.update(visual, |e, cx| {
        e.document = Document::new(original.clone());
        cx.notify();
    });
    let start = screen(&editor, visual, [480., 290.]);
    let middle = screen(&editor, visual, [510., 370.]);
    let end = screen(&editor, visual, [550., 460.]);
    let alt = Modifiers {
        alt: true,
        ..Default::default()
    };

    visual.simulate_click(start, alt);
    editor.read_with(visual, |e, _| assert_eq!(*e.document.scene(), original));
    visual.simulate_mouse_down(start, MouseButton::Left, alt);
    visual.simulate_mouse_move(middle, MouseButton::Left, alt);
    let first_ids = editor.read_with(visual, |e, _| {
        assert_eq!(*e.document.scene(), original);
        assert_eq!(&e.scene().elements[..3], original.elements.as_slice());
        assert_eq!(e.scene().elements.len(), 6);
        e.visual_selection().clone()
    });
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| assert_eq!(*e.visual_selection(), first_ids));
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |e, _| {
        assert_eq!(*e.scene(), original);
        assert!(e.selected.contains("node"));
        assert!(!e.is_dirty());
    });
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());

    visual.simulate_mouse_down(start, MouseButton::Left, alt);
    visual.simulate_mouse_move(middle, MouseButton::Left, alt);
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        let elements = &e.document.scene().elements;
        assert_eq!(&elements[..3], original.elements.as_slice());
        let copy = &elements[3];
        assert_ne!(copy.id, "node");
        assert_eq!(elements[4].container_id(), Some(copy.id.as_str()));
        assert_ne!(copy.group_ids, elements[0].group_ids);
        assert_eq!(copy.group_ids, elements[5].group_ids);
        assert_eq!(copy.geometry.x, elements[0].geometry.x + 70.);
        assert_eq!(copy.geometry.y, elements[0].geometry.y + 170.);
        assert!(e.selected.contains(&copy.id));
        assert!(!e.selected.contains("node"));
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| assert_eq!(*e.document.scene(), original));
    visual.simulate_keystrokes("ctrl-shift-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements.len(), 6)
    });
}

#[gpui::test]
fn interior_hit_matrix_respects_shape_rotation_labels_selection_and_stacking(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    for kind in [
        ElementKind::Rectangle,
        ElementKind::Ellipse,
        ElementKind::Diamond,
    ] {
        for angle in [0., std::f64::consts::FRAC_PI_4] {
            for zoom in [0.5, 1., 2.] {
                editor.update(visual, |e, _| {
                    let mut shape = node(kind.clone());
                    shape.angle = angle;
                    let inside =
                        geometry::rotate_point([540., 260.], geometry::center(&shape), angle);
                    let outside =
                        geometry::rotate_point([400., 200.], geometry::center(&shape), angle);
                    let mut scene = Scene::default();
                    scene.elements.push(shape);
                    e.document = Document::new(scene.clone());
                    e.viewport.zoom = zoom;
                    e.selected.clear();
                    assert!(
                        e.selection_hit(inside, true).is_none(),
                        "empty hollow shape"
                    );
                    e.selected.insert("node".into());
                    assert_eq!(e.selection_hit(inside, true).unwrap().id, "node");
                    assert!(
                        e.selection_hit(outside, true).is_none(),
                        "not the bounding box"
                    );
                    e.selected.clear();
                    scene.elements[0].style.background_color = "#ffffff".into();
                    e.document = Document::new(scene);
                    assert_eq!(e.selection_hit(inside, true).unwrap().id, "node");
                    let mut scene = scene_with_label(kind.clone());
                    scene.elements[0].angle = angle;
                    relations::sync(&mut scene);
                    e.document = Document::new(scene.clone());
                    assert_eq!(e.selection_hit(inside, true).unwrap().id, "node");
                    let mut front = node(kind.clone());
                    front.id = "front".into();
                    front.angle = angle;
                    // An unlabeled hollow shape doesn't steal its interior.
                    scene.elements.push(front);
                    e.document = Document::new(scene.clone());
                    assert_eq!(e.selection_hit(inside, true).unwrap().id, "node");
                    scene.elements.last_mut().unwrap().style.background_color = "#ffffff".into();
                    e.document = Document::new(scene);
                    assert_eq!(e.selection_hit(inside, true).unwrap().id, "front");
                });
            }
        }
    }
}

#[gpui::test]
fn labeled_interior_selects_group_and_selected_hollow_interior_drags(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        let mut scene = scene_with_label(ElementKind::Rectangle);
        let mut other = node(ElementKind::Ellipse);
        other.id = "other".into();
        other.geometry.x += 300.;
        scene.elements.push(other);
        for element in &mut scene.elements {
            element.group_ids = vec!["group".into()];
        }
        e.document = Document::new(scene);
        cx.notify();
    });
    visual.run_until_parked();
    let p = screen(&editor, visual, [540., 260.]);
    visual.simulate_click(p, Default::default());
    assert_eq!(editor.read_with(visual, |e, _| e.selected.len()), 3);
    visual.simulate_click(
        p,
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    assert!(editor.read_with(visual, |e, _| e.selected.is_empty()));
    editor.update(visual, |e, cx| {
        let mut scene = Scene::default();
        scene.elements.push(node(ElementKind::Rectangle));
        e.document = Document::new(scene);
        e.selected = HashSet::from(["node".into()]);
        cx.notify();
    });
    visual.run_until_parked();
    drag(visual, p, p + point(px(30.), px(20.)));
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements[0].geometry.x, 450.);
        assert_eq!(e.document.scene().elements[0].geometry.y, 240.);
    });
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().elements[0].geometry.x),
        420.
    );
}

#[gpui::test]
fn canvas_cursor_tracks_tools_hover_controls_and_pan_without_changing_scene(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    editor.update_in(visual, |e, window, cx| {
        e.document = Document::new(scene_with_label(ElementKind::Rectangle));
        let inside = e.viewport.to_screen([540., 260.], e.bounds);
        let blank = e.viewport.to_screen([900., 600.], e.bounds);
        let (pan_ready, panning) = if cfg!(target_os = "windows") {
            (CursorStyle::PointingHand, CursorStyle::PointingHand)
        } else {
            (CursorStyle::OpenHand, CursorStyle::ClosedHand)
        };
        for (tool, cursor) in [
            (Tool::Select, CursorStyle::Arrow),
            (Tool::Rectangle, CursorStyle::Crosshair),
            (Tool::Ellipse, CursorStyle::Crosshair),
            (Tool::Diamond, CursorStyle::Crosshair),
            (Tool::Arrow, CursorStyle::Crosshair),
            (Tool::Line, CursorStyle::Crosshair),
            (Tool::Text, CursorStyle::IBeam),
            (Tool::Hand, pan_ready),
        ] {
            e.change_tool(tool, window, cx);
            assert_eq!(e.canvas_cursor(blank), cursor);
        }
        e.change_tool(Tool::Select, window, cx);
        assert_eq!(e.canvas_cursor(inside), CursorStyle::Crosshair);
        e.selected.insert("node".into());
        let frame = e.selection_frame().unwrap();
        for (control, p) in frame.controls(e.viewport.zoom) {
            assert_eq!(
                e.canvas_cursor(e.viewport.to_screen(p, e.bounds)),
                control.cursor(frame.angle)
            );
        }
        e.space_pan = true;
        assert_eq!(e.canvas_cursor(inside), pan_ready);
        assert!(
            e.selection_hitboxes(e.visible_selection_frame().as_ref(), e.bounds, window)
                .is_empty()
        );
        e.gesture = Some(Gesture::Pan {
            start: inside,
            offset: [0., 0.],
        });
        assert_eq!(e.canvas_cursor(blank), panning);
        e.cancel_gesture();
        assert_eq!(e.canvas_cursor(blank), pan_ready);
        e.space_pan = false;
        e.gesture = Some(Gesture::moving([540., 260.]));
        assert_eq!(e.canvas_cursor(inside), CursorStyle::Crosshair);
        assert_eq!(e.canvas_cursor(blank), CursorStyle::Crosshair);
        e.cancel_gesture();
        assert_eq!(e.canvas_cursor(blank), CursorStyle::Arrow);
        e.load_failed = true;
        assert_eq!(e.canvas_cursor(inside), CursorStyle::Arrow);
        assert!(!e.is_dirty());
    });
}

#[gpui::test]
fn enter_and_double_click_edit_one_target_and_escape_commits_once(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for kind in [
        ElementKind::Rectangle,
        ElementKind::Ellipse,
        ElementKind::Diamond,
    ] {
        editor.update(visual, |e, cx| {
            let mut scene = Scene::default();
            scene.elements.push(node(kind));
            e.document = Document::new(scene);
            e.selected = HashSet::from(["node".into()]);
            cx.notify();
        });
        visual.run_until_parked();
        visual.simulate_keystrokes("enter");
        assert!(editor.read_with(visual, |e, _| e.text.is_some()));
        visual.simulate_keystrokes("escape");
        editor.read_with(visual, |e, _| {
            assert!(e.text.is_none());
            assert!(!e.is_dirty());
            assert!(!e.document.can_undo());
            assert_eq!(e.selected, HashSet::from(["node".into()]));
        });
        visual.simulate_keystrokes("enter");
        visual.simulate_input("first\nsecond");
        visual.simulate_keystrokes("escape");
        editor.read_with(visual, |e, _| {
            assert!(e.text.is_none());
            assert_eq!(e.document.scene().elements.len(), 2);
            assert_eq!(e.selected.len(), 2);
        });
        visual.simulate_keystrokes("enter ctrl-a");
        visual.simulate_input("replacement");
        visual.simulate_keystrokes("escape ctrl-z");
        editor.read_with(visual, |e, _| {
            let ElementKind::Text(text) = &e.document.scene().elements[1].kind else {
                panic!()
            };
            assert_eq!(text.text, "first\nsecond");
        });
        visual.simulate_keystrokes("ctrl-z");
        assert_eq!(
            editor.read_with(visual, |e, _| e.document.scene().elements.len()),
            1
        );
    }
    let blank = screen(&editor, visual, [900., 550.]);
    multi_click(visual, blank, 2);
    assert!(editor.read_with(visual, |e, _| {
        e.text.as_ref().unwrap().element.container_id().is_none()
    }));
    visual.simulate_input("standalone");
    visual.simulate_keystrokes("escape enter");
    assert!(editor.read_with(visual, |e, _| e.text.is_some()));
    visual.simulate_keystrokes("escape ctrl-a enter");
    assert!(
        editor.read_with(visual, |e, _| e.text.is_none()),
        "multiple roots must not pick an arbitrary target"
    );
    let empty = screen(&editor, visual, [900., 650.]);
    multi_click(visual, empty, 2);
    visual.simulate_keystrokes("escape");
    assert!(editor.read_with(visual, |e, _| e.selected.is_empty()));
}

#[gpui::test]
fn escape_preserves_ime_composition_and_failed_validation(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update_in(visual, |e, window, cx| {
        e.start_text(None, [500., 300.], cx);
        e.replace_and_mark_text_in_range(None, "中文", None, window, cx);
        let event = KeyDownEvent {
            keystroke: Keystroke::parse("escape").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        e.text_key(&event, window, cx);
        assert!(e.marked_text_range(window, cx).is_some());
        assert!(e.document.scene().elements.is_empty());
        e.unmark_text(window, cx);
        let ElementKind::Text(text) = &mut e.text.as_mut().unwrap().element.kind else {
            panic!()
        };
        text.font_size = 513.;
        e.text_key(&event, window, cx);
        assert!(e.text.is_some(), "failed commit must retain the draft");
        assert!(e.document.scene().elements.is_empty());
        let ElementKind::Text(text) = &mut e.text.as_mut().unwrap().element.kind else {
            panic!()
        };
        text.font_size = 20.;
        e.text_key(&event, window, cx);
        assert!(e.text.is_none());
        assert_eq!(e.document.scene().elements.len(), 1);
    });
}

#[gpui::test]
fn bound_draft_layout_matches_commit_and_recovery_without_changing_source(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for kind in [
        ElementKind::Rectangle,
        ElementKind::Ellipse,
        ElementKind::Diamond,
    ] {
        for value in [
            "Centered",
            "Long 中文 😀 label with words and anUnbrokenLongWord0123456789\n\nlast line\n",
            "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine",
        ] {
            editor.update(visual, |e, cx| {
                let mut scene = Scene::default();
                scene.elements.push(node(kind.clone()));
                scene.elements.push(Element::new(
                    "arrow",
                    Geometry {
                        x: 665.,
                        y: 300.,
                        width: 200.,
                        height: 0.,
                    },
                    ElementKind::Arrow {
                        points: vec![[0., 0.], [200., 0.]],
                        elbow: None,
                        heads: Default::default(),
                        start_binding: Some(drawing::PointBinding {
                            element_id: "node".into(),
                            anchor: drawing::BindingAnchor::Legacy(drawing::LegacyAnchor {
                                focus: 0.,
                                gap: 5.,
                                fixed_point: None,
                            }),
                        }),
                        end_binding: None,
                    },
                ));
                relations::sync(&mut scene);
                e.document = Document::new(scene);
                e.start_bound_text(e.document.scene().elements[0].clone(), [440., 250.], cx);
            });
            visual.run_until_parked();
            editor.read_with(visual, |e, _| {
                let edit = e.text.as_ref().unwrap();
                let preview = edit.preview_scene().unwrap();
                let text = relations::label(preview, "node").unwrap();
                assert_eq!(
                    geometry::center(text),
                    geometry::center(&preview.elements[0])
                );
                assert!(
                    !e.is_dirty(),
                    "empty centered caret must not dirty the document"
                );
            });
            let original = editor.read_with(visual, |e, _| e.document.scene().clone());
            visual.simulate_input(value);
            visual.run_until_parked();
            let preview = editor.update_in(visual, |e, window, _| {
                assert_eq!(e.document.scene(), &original);
                let edit = e.text.as_ref().unwrap();
                let preview = edit.preview_scene().unwrap();
                let element = relations::label(preview, "node").unwrap();
                let ElementKind::Text(text) = &element.kind else {
                    panic!()
                };
                assert_eq!(text.text, value);
                assert_eq!(
                    geometry::center(element),
                    geometry::center(&preview.elements[0])
                );
                let area = relations::text_area(&preview.elements[0]);
                assert!(element.geometry.width <= area.width + 1e-6);
                assert!(element.geometry.height <= area.height + 1e-6);
                assert_eq!(
                    &*e.recovery_snapshot(window).unwrap().contents.unwrap(),
                    preview
                );
                preview.clone()
            });
            // Cached scene must survive caret movement/zoom without a scene clone.
            let allocation = editor.read_with(visual, |e, _| {
                e.text
                    .as_ref()
                    .unwrap()
                    .preview_scene()
                    .unwrap()
                    .elements
                    .as_ptr() as usize
            });
            visual.simulate_keystrokes("left right");
            visual.run_until_parked();
            assert_eq!(
                editor.read_with(visual, |e, _| {
                    e.text
                        .as_ref()
                        .unwrap()
                        .preview_scene()
                        .unwrap()
                        .elements
                        .as_ptr() as usize
                }),
                allocation
            );
            visual.simulate_keystrokes("escape");
            editor.read_with(visual, |e, _| {
                let mut actual = e.document.scene().clone();
                for (element, expected) in actual.elements.iter_mut().zip(&preview.elements) {
                    element.metadata = expected.metadata.clone();
                }
                assert_eq!(actual, preview);
            });
            visual.simulate_keystrokes("ctrl-z");
            assert_eq!(
                editor.read_with(visual, |e, _| e.document.scene().clone()),
                original
            );
        }
    }
}

#[gpui::test]
fn text_selection_uses_word_line_and_vertical_edges(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| e.start_text(None, [450., 250.], cx));
    visual.simulate_input("one cafe\u{301} two\nlast");
    let p = editor.update_in(visual, |e, window, cx| {
        // The right half of the final glyph still belongs to the word, not
        // the space after it. bounds_for_range takes UTF-16 offsets.
        let rect = e.bounds_for_range(7..9, e.bounds, window, cx).unwrap();
        rect.origin + point(rect.size.width * 0.8, rect.size.height / 2.)
    });
    for (clicks, expected) in [(2, 4..9), (3, 0..14)] {
        multi_click(visual, p, clicks);
        editor.update_in(visual, |e, window, cx| {
            assert_eq!(
                e.selected_text_range(false, window, cx).unwrap().range,
                expected
            );
        });
    }
    for (keys, expected, reversed) in [
        ("home right shift-down shift-down", 15..18, false),
        ("home up home right shift-up", 0..1, true),
    ] {
        visual.simulate_keystrokes(keys);
        editor.update_in(visual, |e, window, cx| {
            let selection = e.selected_text_range(false, window, cx).unwrap();
            assert_eq!((selection.range, selection.reversed), (expected, reversed));
        });
    }
}

#[gpui::test]
fn wrapped_text_pointer_caret_and_ime_use_source_offsets(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let value = "中文😀 long words wrap over several visual lines\n\nend";
    editor.update(visual, |e, cx| {
        let mut scene = Scene::default();
        let mut shape = node(ElementKind::Rectangle);
        shape.geometry.width = 100.;
        scene.elements.push(shape.clone());
        e.document = Document::new(scene);
        e.start_bound_text(shape, [430., 250.], cx);
    });
    visual.run_until_parked();
    visual.simulate_input(value);
    visual.run_until_parked();
    let rows = editor.read_with(visual, |e, _| {
        let preview = e.text.as_ref().unwrap().preview_scene().unwrap();
        let ElementKind::Text(text) = &relations::label(preview, "node").unwrap().kind else {
            panic!()
        };
        let mut byte = 0;
        text.displayed()
            .split('\n')
            .map(|line| {
                let start = byte;
                byte += line.len();
                byte += usize::from(value.as_bytes().get(byte) == Some(&b'\n'));
                value[..start].encode_utf16().count()
            })
            .collect::<Vec<_>>()
    });
    assert!(rows.len() > 3);
    for zoom in [0.5, 1., 2.] {
        editor.update(visual, |e, cx| {
            e.viewport.zoom = zoom;
            cx.notify();
        });
        visual.run_until_parked();
        editor.update_in(visual, |e, window, cx| {
            let mut previous_y = None;
            for &offset in &rows {
                let rect = e
                    .bounds_for_range(offset..offset, e.bounds, window, cx)
                    .unwrap();
                if let Some(y) = previous_y {
                    assert!(
                        rect.origin.y > y,
                        "soft-boundary caret must use the next row"
                    );
                }
                previous_y = Some(rect.origin.y);
                assert_eq!(
                    e.character_index_for_point(
                        rect.origin + point(px(0.), rect.size.height / 2.),
                        window,
                        cx
                    ),
                    Some(offset),
                );
            }
            assert_eq!(
                e.text_for_range(0..999, &mut None, window, cx).unwrap(),
                value
            );
        });
    }
    // Actual pointer selection on the second visual row, then insertion.
    editor.update(visual, |e, cx| {
        e.viewport.zoom = 1.;
        cx.notify();
    });
    visual.run_until_parked();
    let p = editor.update_in(visual, |e, window, cx| {
        let rect = e
            .bounds_for_range(rows[1]..rows[1], e.bounds, window, cx)
            .unwrap();
        rect.origin + point(px(0.), rect.size.height / 2.)
    });
    multi_click(visual, p, 3);
    editor.update_in(visual, |e, window, cx| {
        let first_line = value.split_inclusive('\n').next().unwrap();
        assert_eq!(
            e.selected_text_range(false, window, cx).unwrap().range,
            0..first_line.encode_utf16().count()
        );
    });
    visual.simulate_click(p, Default::default());
    editor.update_in(visual, |e, window, cx| {
        assert_eq!(
            e.selected_text_range(false, window, cx).unwrap().range,
            rows[1]..rows[1]
        );
        e.replace_and_mark_text_in_range(None, "拼音", Some(2..2), window, cx);
    });
    visual.run_until_parked();
    editor.update_in(visual, |e, window, cx| {
        assert_eq!(e.marked_text_range(window, cx), Some(rows[1]..rows[1] + 2));
        assert!(
            e.bounds_for_range(rows[1]..rows[1] + 2, e.bounds, window, cx)
                .is_some()
        );
        e.replace_text_in_range(None, "中", window, cx);
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.update_in(visual, |e, window, cx| {
        assert_eq!(
            e.text_for_range(0..999, &mut None, window, cx).unwrap(),
            value
        );
    });
}

#[gpui::test]
fn shift_linear_creation_and_endpoint_edit_snap_but_plain_drags_do_not(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let shift = Modifiers {
        shift: true,
        alt: true,
        ..Default::default()
    };
    for tool in ["l", "a"] {
        for (dx, dy) in [
            (200., 20.),
            (-200., -20.),
            (20., 200.),
            (-20., -200.),
            (200., 190.),
        ] {
            editor.update(visual, |e, cx| {
                e.document = Document::new(Scene::default());
                e.selected.clear();
                cx.notify();
            });
            visual.simulate_keystrokes(tool);
            let p = screen(&editor, visual, [700., 450.]);
            let end = p + point(px(dx), px(dy));
            visual.simulate_mouse_down(p, MouseButton::Left, shift);
            visual.simulate_mouse_move(end, MouseButton::Left, shift);
            visual.simulate_mouse_up(end, MouseButton::Left, shift);
            visual.run_until_parked();
            editor.read_with(visual, |e, _| {
                let points = geometry::outline(&e.document.scene().elements[0]);
                let x = points[1][0] - points[0][0];
                let y = points[1][1] - points[0][1];
                let step = std::f64::consts::PI / 12.;
                assert!((y.atan2(x) / step - (y.atan2(x) / step).round()).abs() < 1e-8);
                assert!((x.abs().max(y.abs()) - f64::from(dx.abs().max(dy.abs()))).abs() < 1e-5);
            });
            let endpoint = editor.read_with(visual, |e, _| {
                e.viewport.to_screen(
                    geometry::outline(&e.document.scene().elements[0])[1],
                    e.bounds,
                )
            });
            visual.simulate_mouse_down(endpoint, MouseButton::Left, shift);
            let next = p + point(px(180.), px(15.));
            visual.simulate_mouse_move(next, MouseButton::Left, shift);
            visual.simulate_mouse_up(next, MouseButton::Left, shift);
            editor.read_with(visual, |e, _| {
                let points = geometry::outline(&e.document.scene().elements[0]);
                assert!((points[1][1] - points[0][1]).abs() < 1e-8);
            });
        }
    }
    visual.simulate_keystrokes("l");
    let p = screen(&editor, visual, [500., 650.]);
    drag(visual, p, p + point(px(200.), px(20.)));
    editor.read_with(visual, |e, _| {
        let points = geometry::outline(e.document.scene().elements.last().unwrap());
        assert!((points[1][1] - points[0][1] - 20.).abs() < 1e-8);
    });
}
