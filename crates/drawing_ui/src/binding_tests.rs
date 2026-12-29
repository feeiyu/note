use super::*;
use crate::{Document, Gesture, binding, interaction::Tool};
use drawing::{ArrowType, Element, Geometry, Scene, Text, TextAlign, geometry, linear, relations};
use gpui::{Modifiers, ModifiersChangedEvent};

fn node(id: &str, x: f64, kind: ElementKind) -> Element {
    Element::new(
        id,
        Geometry {
            x,
            y: 220.,
            width: 160.,
            height: 100.,
        },
        kind,
    )
}

fn covering_rectangle() -> Element {
    let mut cover = node("cover", 390., ElementKind::Rectangle);
    cover.geometry.y = 180.;
    cover.geometry.width = 220.;
    cover.geometry.height = 180.;
    cover
}

fn text() -> ElementKind {
    ElementKind::Text(Text {
        text: "Target".into(),
        font_family: Default::default(),
        font_size: 20.,
        align: TextAlign::Left,
        vertical_align: Default::default(),
        label_position: None,
        container_id: None,
        wrapped_text: None,
        options: Default::default(),
    })
}

#[test]
fn binding_hints_follow_shape_rotation_roundness_zoom_and_arrow_type() {
    for kind in [
        ElementKind::Rectangle,
        ElementKind::sticky_note(100.),
        ElementKind::Ellipse,
        ElementKind::Diamond,
        ElementKind::Image(drawing::Image {
            file_id: None,
            status: drawing::ImageStatus::Saved,
            scale: [1., 1.],
            crop: None,
        }),
        text(),
    ] {
        for rounded in [false, true] {
            for angle in [0., std::f64::consts::FRAC_PI_4] {
                for zoom in [0.5, 1., 2.] {
                    let mut target = node("target", 420., kind.clone());
                    target.angle = angle;
                    if rounded {
                        target.style.roundness = drawing::Roundness::for_kind(&kind);
                    }
                    let points = binding::midpoints(&target);
                    let center = geometry::center(&target);
                    let right = points[1];
                    let distance = linear::distance(center, right);
                    let pointer = std::array::from_fn(|i| {
                        right[i] + (right[i] - center[i]) / distance * 4. / zoom
                    });
                    let scene = Scene {
                        elements: vec![target],
                        ..Default::default()
                    };
                    for arrow_type in [ArrowType::Straight, ArrowType::Curved, ArrowType::Elbow] {
                        let resolve = |point, modifiers| {
                            binding::suggest(&scene, point, zoom, arrow_type, modifiers)
                        };
                        let suggestion = resolve(pointer, Modifiers::default()).unwrap();
                        assert_eq!(suggestion.target.id, "target");
                        assert_eq!(suggestion.active, Some(right));
                        assert_eq!(suggestion.midpoints, points);
                        let binding = suggestion.binding();
                        if arrow_type == ArrowType::Elbow {
                            let drawing::BindingAnchor::Fixed(anchor) = binding.anchor else {
                                panic!()
                            };
                            assert!(
                                (anchor.fixed_point[0] - (0.5 + (distance + 5.) / 160.)).abs()
                                    < 1e-8
                            );
                            assert!((anchor.fixed_point[1] - 0.5).abs() < 1e-8);
                        } else {
                            assert_eq!(binding, relations::bind_to(&scene.elements[0], right));
                        }
                        let inside = resolve(center, Modifiers::default()).unwrap();
                        assert!(inside.active.is_none());
                        assert_eq!(inside.midpoints, points);
                        let expected_mode = if arrow_type == ArrowType::Elbow {
                            drawing::BindMode::Orbit
                        } else {
                            drawing::BindMode::Inside
                        };
                        assert!(matches!(
                            inside.binding().anchor,
                            drawing::BindingAnchor::Fixed(a) if a.mode == expected_mode
                        ));
                        let shift = resolve(
                            pointer,
                            Modifiers {
                                shift: true,
                                ..Default::default()
                            },
                        )
                        .unwrap();
                        assert!(shift.midpoints.is_empty());
                        assert!(shift.active.is_none());
                        let alt = resolve(
                            pointer,
                            Modifiers {
                                alt: true,
                                ..Default::default()
                            },
                        )
                        .unwrap();
                        assert!(alt.active.is_none());
                        assert!(matches!(
                            alt.binding().anchor,
                            drawing::BindingAnchor::Fixed(a) if a.mode == expected_mode
                        ));
                        for modifiers in [
                            Modifiers {
                                control: true,
                                ..Default::default()
                            },
                            Modifiers {
                                platform: true,
                                ..Default::default()
                            },
                        ] {
                            assert!(resolve(pointer, modifiers).is_none());
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn binding_hints_break_ties_by_layer_and_skip_labels_and_paths() {
    let mut scene = Scene {
        elements: vec![
            node("bottom", 420., ElementKind::Rectangle),
            node("top", 420., ElementKind::Rectangle),
        ],
        ..Default::default()
    };
    let mut label = node("label", 450., text());
    if let ElementKind::Text(t) = &mut label.kind {
        t.container_id = Some("top".into());
    }
    scene.elements.push(label);
    let resolve = |scene: &Scene, p| {
        binding::suggest(scene, p, 1., ArrowType::Elbow, Default::default())
            .map(|s| s.target.id.clone())
    };
    assert_eq!(resolve(&scene, [500., 250.]).as_deref(), Some("top"));
    assert!(resolve(&scene, [900., 500.]).is_none());
    for kind in [
        ElementKind::Line {
            points: vec![[0., 0.], [160., 100.]],
            properties: Default::default(),
        },
        ElementKind::Arrow {
            points: vec![[0., 0.], [160., 100.]],
            elbow: None,
            heads: Default::default(),
            start_binding: None,
            end_binding: None,
        },
    ] {
        let scene = Scene {
            elements: vec![node("path", 420., kind)],
            ..Default::default()
        };
        for p in [[420., 220.], [500., 270.], [580., 320.]] {
            assert!(resolve(&scene, p).is_none());
        }
    }
}

#[test]
fn binding_hints_reach_lower_shapes_through_a_hollow_cover() {
    let lower = node("lower", 420., ElementKind::Ellipse);
    let midpoint = binding::midpoints(&lower)[1];
    let pointer = [midpoint[0] + 4., midpoint[1]];
    let mut scene = Scene {
        elements: vec![lower, covering_rectangle()],
        ..Default::default()
    };

    for zoom in [0.5, 1., 2.] {
        for arrow_type in [ArrowType::Straight, ArrowType::Curved, ArrowType::Elbow] {
            let hint =
                binding::suggest(&scene, pointer, zoom, arrow_type, Default::default()).unwrap();
            assert_eq!(hint.target.id, "lower");
            assert_eq!(hint.active, Some(midpoint));
            assert_eq!(hint.binding().element_id, "lower");
        }
    }

    let resolve = |scene: &Scene, p| {
        binding::suggest(scene, p, 1., ArrowType::Straight, Default::default())
            .map(|s| s.target.id.clone())
    };
    assert_eq!(resolve(&scene, [500., 270.]).as_deref(), Some("lower"));
    assert_eq!(resolve(&scene, [605., 270.]).as_deref(), Some("cover"));
    scene.elements[1].style.background_color = "#fff".into();
    scene.elements[1].style.fill_style = drawing::FillStyle::Solid;
    assert_eq!(resolve(&scene, pointer).as_deref(), Some("cover"));
    scene.elements[1].style.opacity = 50.;
    assert_eq!(resolve(&scene, pointer).as_deref(), Some("lower"));
}

fn screen(
    editor: &Entity<DrawingEditor>,
    visual: &VisualTestContext,
    p: [f64; 2],
) -> Point<Pixels> {
    editor.read_with(visual, |e, _| e.viewport.to_screen(p, e.bounds))
}

fn hint(
    editor: &Entity<DrawingEditor>,
    visual: &VisualTestContext,
    p: Point<Pixels>,
    modifiers: Modifiers,
) -> Option<String> {
    editor.read_with(visual, |e, _| {
        e.binding_suggestion(p, modifiers)
            .map(|s| s.target.id.clone())
    })
}

fn painted_markers(window: &gpui::Window, color: gpui::Background) -> usize {
    // GPUI splits a rounded quad into masked strips and an interior. Count
    // the piece that paints the center, not the number of GPU primitives.
    let diameter = px(8.).scale(window.scale_factor());
    window
        .painted_quads()
        .iter()
        .filter(|quad| {
            quad.background == color && quad.content_mask.bounds.contains(&quad.bounds.center())
        })
        .inspect(|quad| {
            assert_eq!(quad.bounds.size.width, diameter);
            assert_eq!(quad.bounds.size.height, diameter);
        })
        .count()
}

#[gpui::test]
fn hovering_target_shows_all_four_markers_without_needing_to_hover_an_anchor(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    for arrow_type in [ArrowType::Straight, ArrowType::Curved, ArrowType::Elbow] {
        editor.update(visual, |e, cx| {
            e.document = Document::new(Scene {
                elements: vec![
                    node("a", 420., ElementKind::Rectangle),
                    covering_rectangle(),
                ],
                ..Default::default()
            });
            e.tool = Tool::Arrow;
            e.arrow_type = arrow_type;
            cx.notify();
        });
        for (position, expected) in [([500., 270.], [4, 0]), ([584., 270.], [3, 1])] {
            let position = screen(&editor, visual, position);
            visual.simulate_mouse_move(position, None, Default::default());
            visual.run_until_parked();
            visual.update(|window, cx| {
                let theme = theme::theme(cx);
                let palette = crate::toolbar::Palette::for_theme(&theme);
                let mut inactive: gpui::Hsla = gpui::rgb(palette.binding_midpoint).into();
                inactive.a = if theme.is_dark { 0.8 } else { 0.5 };
                let colors: [gpui::Background; 2] =
                    [inactive.into(), gpui::rgb(palette.binding).into()];
                let counts = colors.map(|color| painted_markers(window, color));
                assert_eq!(counts, expected, "{arrow_type:?}");
            });
        }
        assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
    }
}

#[gpui::test]
fn binding_markers_are_painted_and_clear_over_chrome_blank_and_other_tools(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    for mode in [theme::ThemeMode::Light, theme::ThemeMode::Dark] {
        visual.update(|_, cx| theme::set_mode(mode, cx));
        for zoom in [0.5, 1., 2.] {
            editor.update(visual, |e, cx| {
                e.document = Document::new(Scene {
                    elements: vec![node("a", 420., ElementKind::Rectangle)],
                    ..Default::default()
                });
                e.viewport.zoom = zoom;
                // Keep the node visible at every zoom, clear of floating chrome.
                e.viewport.offset = [600. - 500. * zoom, 350. - 270. * zoom];
                e.arrow_type = ArrowType::Elbow;
                e.tool = Tool::Arrow;
                cx.notify();
            });
            visual.run_until_parked();
            let a = screen(&editor, visual, [580. + 4. / zoom, 270.]);
            visual.simulate_mouse_move(a, None, Default::default());
            visual.run_until_parked();
            let count = |visual: &mut VisualTestContext| {
                visual.update(|window, cx| {
                    let palette = crate::toolbar::Palette::for_theme(&theme::theme(cx));
                    let color: gpui::Background = gpui::rgb(palette.binding).into();
                    painted_markers(window, color)
                })
            };
            assert_eq!(
                count(visual),
                1,
                "active connection point must actually paint"
            );
            let alt = Modifiers {
                alt: true,
                ..Default::default()
            };
            visual.simulate_event(ModifiersChangedEvent {
                modifiers: alt,
                ..Default::default()
            });
            visual.run_until_parked();
            assert_eq!(count(visual), 0);
            visual.simulate_event(ModifiersChangedEvent::default());
            visual.run_until_parked();
            assert_eq!(count(visual), 1, "Alt release restores a stationary hover");
            let toolbar = visual.debug_bounds("drawing-tools").unwrap().center();
            let blank = screen(&editor, visual, [780., 600.]);
            for position in [toolbar, blank, point(px(-1.), px(-1.))] {
                visual.simulate_mouse_move(position, None, Default::default());
                visual.run_until_parked();
                assert_eq!(count(visual), 0);
            }
            visual.simulate_mouse_move(a, None, Default::default());
            visual.simulate_keystrokes("l");
            visual.simulate_mouse_move(a, None, Default::default());
            visual.run_until_parked();
            assert_eq!(count(visual), 0);
            assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
            // A real target under the toolbar must not leak a connection hint.
            editor.update(visual, |e, cx| {
                let pointer = e.viewport.to_scene(toolbar, e.bounds);
                let mut target = node(
                    "covered",
                    pointer[0] - 160. - 4. / zoom,
                    ElementKind::Rectangle,
                );
                target.geometry.y = pointer[1] - 50.;
                e.document = Document::new(Scene {
                    elements: vec![target],
                    ..Default::default()
                });
                e.tool = Tool::Arrow;
                cx.notify();
            });
            visual.simulate_mouse_move(toolbar, None, Default::default());
            visual.run_until_parked();
            assert!(hint(&editor, visual, toolbar, Default::default()).is_some());
            assert_eq!(count(visual), 0);
        }
    }
}

#[gpui::test]
fn binding_hover_creation_and_both_endpoint_drags_share_targets_without_dirtying(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        e.document = Document::new(Scene {
            elements: vec![
                node("a", 420., ElementKind::Rectangle),
                node("b", 820., ElementKind::Ellipse),
                covering_rectangle(),
            ],
            ..Default::default()
        });
        cx.notify();
    });
    visual.simulate_keystrokes("a");
    let a = screen(&editor, visual, [584., 270.]);
    let b = screen(&editor, visual, [816., 270.]);
    let blank = screen(&editor, visual, [720., 500.]);
    visual.simulate_mouse_move(a, None, Default::default());
    assert_eq!(
        hint(&editor, visual, a, Default::default()).as_deref(),
        Some("a")
    );
    editor.read_with(visual, |e, _| {
        assert!(!e.is_dirty());
        assert!(!e.document.can_undo());
        assert!(e.selected.is_empty());
        assert!(e.preview.is_none());
    });
    visual.simulate_mouse_down(a, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(b, MouseButton::Left, Default::default());
    assert_eq!(
        hint(&editor, visual, b, Default::default()).as_deref(),
        Some("b")
    );
    visual.simulate_mouse_up(b, MouseButton::Left, Default::default());
    let connected = editor.read_with(visual, |e, _| e.scene().clone());
    let arrow = connected.elements.last().unwrap();
    let ElementKind::Arrow {
        start_binding,
        end_binding,
        ..
    } = &arrow.kind
    else {
        panic!()
    };
    assert_eq!(start_binding.as_ref().unwrap().element_id, "a");
    assert_eq!(end_binding.as_ref().unwrap().element_id, "b");
    // Connected targets are still eligible for the next arrow at either end.
    visual.simulate_keystrokes("a");
    for (p, id) in [(a, "a"), (b, "b")] {
        visual.simulate_mouse_move(p, None, Default::default());
        assert_eq!(
            hint(&editor, visual, p, Default::default()).as_deref(),
            Some(id)
        );
    }
    visual.simulate_keystrokes("v");
    assert!(hint(&editor, visual, a, Default::default()).is_none());
    for start in [true, false] {
        editor.update(visual, |e, cx| {
            e.selected = [arrow.id.clone()].into_iter().collect();
            cx.notify();
        });
        visual.run_until_parked();
        let ends = linear::endpoints(arrow).unwrap();
        let endpoint = screen(&editor, visual, ends[usize::from(!start)]);
        visual.simulate_mouse_down(endpoint, MouseButton::Left, Default::default());
        assert!(editor.read_with(visual, |e, _| matches!(
            e.gesture,
            Some(Gesture::Endpoint { .. })
        )));
        visual.simulate_mouse_move(a, MouseButton::Left, Default::default());
        assert_eq!(
            hint(&editor, visual, a, Default::default()).as_deref(),
            Some("a")
        );
        visual.simulate_mouse_move(blank, MouseButton::Left, Default::default());
        assert!(hint(&editor, visual, blank, Default::default()).is_none());
        visual.simulate_mouse_move(b, MouseButton::Left, Default::default());
        assert_eq!(
            hint(&editor, visual, b, Default::default()).as_deref(),
            Some("b")
        );
        visual.simulate_keystrokes("escape");
        visual.simulate_mouse_up(b, MouseButton::Left, Default::default());
        assert_eq!(
            editor.read_with(visual, |e, _| e.scene().clone()),
            connected
        );
    }
    editor.update_in(visual, |e, window, cx| {
        e.change_tool(Tool::Arrow, window, cx);
        e.space_pan = true;
        assert!(e.binding_suggestion(a, Default::default()).is_none());
        e.space_pan = false;
        e.load_failed = true;
        assert!(e.binding_suggestion(a, Default::default()).is_none());
    });
}

#[gpui::test]
fn binding_modifiers_refresh_stationary_draft_and_click_creation(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        e.document = Document::new(Scene {
            elements: vec![node("a", 420., ElementKind::Rectangle)],
            ..Default::default()
        });
        cx.notify();
    });
    visual.simulate_keystrokes("a");
    let a = screen(&editor, visual, [584., 270.]);
    let blank = screen(&editor, visual, [780., 400.]);
    visual.simulate_click(blank, Default::default());
    visual.simulate_mouse_move(a, None, Default::default());
    assert_eq!(
        hint(&editor, visual, a, Default::default()).as_deref(),
        Some("a")
    );
    for alt in [true, false] {
        let modifiers = Modifiers {
            alt,
            ..Default::default()
        };
        visual.simulate_event(ModifiersChangedEvent {
            modifiers,
            ..Default::default()
        });
        visual.run_until_parked();
        assert_eq!(hint(&editor, visual, a, modifiers).as_deref(), Some("a"));
        editor.read_with(visual, |e, _| {
            let ElementKind::Arrow { end_binding, .. } = &e.scene().elements.last().unwrap().kind
            else {
                panic!()
            };
            let expected = if alt {
                drawing::BindMode::Inside
            } else {
                drawing::BindMode::Orbit
            };
            assert!(matches!(
                &end_binding.as_ref().unwrap().anchor,
                drawing::BindingAnchor::Fixed(anchor) if anchor.mode == expected
            ));
            assert!(!e.document.is_dirty());
        });
    }
    visual.simulate_keystrokes("enter");
    editor.read_with(visual, |e, _| {
        assert!(e.gesture.is_none());
        assert_eq!(e.scene().elements.len(), 2);
        let bytes = drawing::excalidraw::encode(e.scene(), Limits::default()).unwrap();
        assert_eq!(
            *e.scene(),
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap()
        );
    });
    visual.simulate_keystrokes("ctrl-z");
    assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
}

#[gpui::test]
fn interior_endpoint_edit_preserves_other_binding_and_roundtrips(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        e.document = Document::new(Scene {
            elements: vec![
                node("a", 420., ElementKind::Rectangle),
                node("b", 820., ElementKind::Ellipse),
            ],
            ..Default::default()
        });
        cx.notify();
    });
    visual.simulate_keystrokes("a");
    let a = screen(&editor, visual, [584., 270.]);
    let b = screen(&editor, visual, [816., 270.]);
    visual.simulate_mouse_down(a, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(b, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(b, MouseButton::Left, Default::default());
    let original = editor.read_with(visual, |e, _| e.scene().clone());
    let arrow = original.elements.last().unwrap();
    for start in [false, true] {
        let endpoint = screen(
            &editor,
            visual,
            linear::endpoints(arrow).unwrap()[usize::from(!start)],
        );
        let destination = if start { [500., 270.] } else { [900., 270.] };
        let inside = screen(&editor, visual, destination);
        visual.simulate_mouse_down(endpoint, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(inside, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(inside, MouseButton::Left, Default::default());
        editor.read_with(visual, |e, _| {
            let edited = e.scene().elements.last().unwrap();
            let bindings = |element: &Element| {
                let ElementKind::Arrow {
                    start_binding,
                    end_binding,
                    ..
                } = &element.kind
                else {
                    panic!()
                };
                [start_binding.clone(), end_binding.clone()]
            };
            let result = bindings(edited);
            assert_eq!(
                result[usize::from(start)],
                bindings(arrow)[usize::from(start)]
            );
            assert!(matches!(
                &result[usize::from(!start)].as_ref().unwrap().anchor,
                drawing::BindingAnchor::Fixed(anchor) if anchor.mode == drawing::BindMode::Inside
            ));
            assert_eq!(
                linear::endpoints(edited).unwrap()[usize::from(!start)],
                destination
            );
        });
        editor.read_with(visual, |e, _| {
            let bytes = drawing::excalidraw::encode(e.document.scene(), Limits::default()).unwrap();
            assert_eq!(
                *e.document.scene(),
                drawing::excalidraw::decode(&bytes, Limits::default()).unwrap()
            );
        });
        visual.simulate_keystrokes("ctrl-z");
        editor.read_with(visual, |e, _| assert_eq!(e.scene(), &original));
    }
}

#[gpui::test]
fn creation_modifier_changes_only_rebind_the_moving_tip(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for click_path in [false, true] {
        for initial_alt in [false, true] {
            editor.update(visual, |e, cx| {
                e.document = Document::new(Scene {
                    elements: vec![
                        node("a", 420., ElementKind::Rectangle),
                        node("b", 820., ElementKind::Rectangle),
                    ],
                    ..Default::default()
                });
                e.set_selection(Default::default());
                cx.notify();
            });
            visual.simulate_keystrokes("a");
            let a = screen(&editor, visual, [580., 270.]);
            let b = screen(&editor, visual, [820., 270.]);
            let initial = Modifiers {
                alt: initial_alt,
                ..Default::default()
            };
            let changed = Modifiers {
                alt: !initial_alt,
                ..Default::default()
            };
            visual.simulate_mouse_down(a, MouseButton::Left, initial);
            if click_path {
                visual.simulate_mouse_up(a, MouseButton::Left, initial);
                visual.simulate_mouse_move(b, None, initial);
            } else {
                visual.simulate_mouse_move(b, MouseButton::Left, initial);
            }
            let start = editor.read_with(visual, |e, _| {
                let ElementKind::Arrow { start_binding, .. } =
                    &e.scene().elements.last().unwrap().kind
                else {
                    panic!()
                };
                start_binding.clone()
            });
            // Changing Alt without moving the pointer must not rewrite the origin.
            visual.simulate_event(ModifiersChangedEvent {
                modifiers: changed,
                ..Default::default()
            });
            editor.read_with(visual, |e, _| {
                let ElementKind::Arrow {
                    start_binding,
                    end_binding,
                    ..
                } = &e.scene().elements.last().unwrap().kind
                else {
                    panic!()
                };
                assert_eq!(start_binding, &start);
                let expected = if changed.alt {
                    drawing::BindMode::Inside
                } else {
                    drawing::BindMode::Orbit
                };
                assert!(matches!(
                    &end_binding.as_ref().unwrap().anchor,
                    drawing::BindingAnchor::Fixed(anchor) if anchor.mode == expected
                ));
                assert!(!e.document.is_dirty());
            });
            if click_path {
                visual.simulate_mouse_down(b, MouseButton::Left, changed);
                visual.simulate_mouse_up(b, MouseButton::Left, changed);
                visual.simulate_keystrokes("enter");
            } else {
                visual.simulate_mouse_up(b, MouseButton::Left, changed);
            }
            editor.read_with(visual, |e, _| {
                let ElementKind::Arrow { start_binding, .. } =
                    &e.scene().elements.last().unwrap().kind
                else {
                    panic!()
                };
                assert_eq!(start_binding, &start);
                let bytes = drawing::excalidraw::encode(e.scene(), Limits::default()).unwrap();
                assert_eq!(
                    *e.scene(),
                    drawing::excalidraw::decode(&bytes, Limits::default()).unwrap()
                );
            });
            visual.simulate_keystrokes("ctrl-z");
            editor.read_with(visual, |e, _| assert_eq!(e.scene().elements.len(), 2));
        }
    }
}
