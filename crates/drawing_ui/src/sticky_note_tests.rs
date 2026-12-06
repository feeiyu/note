use super::*;
use crate::{
    interaction::Tool,
    properties::{Change, Property},
};
use drawing::{Element, Geometry, Scene, Text, TextAlign, relations};
use gpui::{MouseMoveEvent, MouseUpEvent, rgb};
use std::collections::HashSet;

#[gpui::test]
fn sticky_rotation_follows_the_markdown_preference(cx: &mut TestAppContext) {
    use crate::selection::Control;
    let config = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(config.path().join("settings.json"), cx);
        // Empty notes need no Markdown content, but the host must offer it.
        cx.set_global(crate::markdown::MarkdownProvider(|_, _, _, _| {
            unreachable!("this test has no note text")
        }));
    });
    let (editor, visual) = open(cx);
    let can_rotate = |e: &DrawingEditor| {
        e.selection_frame()
            .unwrap()
            .controls(e.viewport.zoom)
            .iter()
            .any(|(control, _)| *control == Control::Rotate)
    };
    editor.update(visual, |e, cx| {
        let geometry = Geometry {
            x: 410.,
            y: 230.,
            width: 250.,
            height: 250.,
        };
        let note = Element::new("note", geometry.clone(), ElementKind::sticky_note(250.));
        let rect = Element::new(
            "rect",
            Geometry {
                x: 700.,
                ..geometry
            },
            ElementKind::Rectangle,
        );
        e.document = drawing::Document::new(Scene {
            elements: vec![note, rect],
            ..Default::default()
        });
        e.set_selection(HashSet::from(["rect".into()]));
        assert!(can_rotate(e));
        e.set_selection(HashSet::from(["note".into(), "rect".into()]));
        assert!(!can_rotate(e));
        e.arrange("rotate-left", cx);
        assert!(!e.document.can_undo());
        e.set_selection(HashSet::from(["note".into()]));
        assert!(!can_rotate(e));
        assert!(
            e.selection_frame()
                .unwrap()
                .controls(1.)
                .iter()
                .any(|(control, _)| matches!(control, Control::Resize(_)))
        );
        cx.notify();
    });
    visual.simulate_keystrokes("ctrl-r");
    editor.read_with(visual, |e, _| assert!(!e.document.can_undo()));

    visual.update(|_, cx| settings::update(cx, |value| value.sticky_note_markdown = false));
    let (start, end) = editor.read_with(visual, |e, _| {
        let frame = e.selection_frame().unwrap();
        let (_, start) = frame
            .controls(e.viewport.zoom)
            .into_iter()
            .find(|(control, _)| *control == Control::Rotate)
            .unwrap();
        let center = e.viewport.to_screen(frame.center(), e.bounds);
        let start = e.viewport.to_screen(start, e.bounds);
        (start, center + point(center.y - start.y, px(0.)))
    });
    visual.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, gpui::MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| assert_ne!(e.scene().elements[0].angle, 0.));

    visual.update(|_, cx| settings::update(cx, |value| value.sticky_note_markdown = true));
    visual.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(!can_rotate(e));
        assert_eq!(e.scene().elements[0].angle, 0.);
        assert!(!e.document.can_undo());
    });

    visual.update(|_, cx| settings::update(cx, |value| value.sticky_note_markdown = false));
    visual.simulate_keystrokes("ctrl-r");
    editor.read_with(visual, |e, _| {
        assert!(can_rotate(e));
        assert_ne!(e.scene().elements[0].angle, 0.);
        assert!(e.document.can_undo());
    });
}

#[gpui::test]
fn sticky_click_text_properties_roundtrip_and_history(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-stickynote");
    assert!(visual.debug_bounds("drawing-fill").is_some());
    assert!(visual.debug_bounds("drawing-stroke-style-dashed").is_none());
    let at = drawing_origin(visual) + point(px(250.), px(250.));
    visual.simulate_click(at, Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements.len(), 1);
        let note = &e.document.scene().elements[0];
        assert!(matches!(
            note.kind,
            ElementKind::StickyNote {
                base_height: 250.,
                empty_font: None,
            }
        ));
        assert_eq!(note.style.background_color, "#ffdf6b");
        assert_eq!(note.geometry.width, 250.);
        assert!(note.metadata.created.is_some());
        assert!(e.text.is_some());
        assert!(e.property_available(Property::Fill));
        assert_eq!(
            e.properties().font_size,
            crate::properties::Value::Common(16.)
        );
    });
    visual.simulate_input("便签 Sticky note");
    editor.update_in(visual, |e, window, cx| {
        e.apply_property(Change::Fill("#fcc2d7".into()), window, cx);
        assert!(e.error.is_none(), "{:?}", e.error);
        assert!(e.text.is_some());
    });
    visual.simulate_keystrokes("escape");
    editor.update_in(visual, |e, window, cx| {
        assert_eq!(
            e.document.scene().elements[0].style.background_color,
            "#fcc2d7"
        );
        let id = e.document.scene().elements[0].id.clone();
        e.set_selection(relations::selection(e.scene(), &HashSet::from([id])));
        e.apply_property(Change::Stroke("#1971c2".into()), window, cx);
        e.apply_property(Change::FontSize(36.), window, cx);
        e.apply_property(Change::Roundness(true), window, cx);
        assert!(e.error.is_none(), "{:?}", e.error);
        assert!(
            e.scene()
                .elements
                .iter()
                .all(|e| e.style.stroke_color == "#1971c2")
        );
        let bytes = drawing::excalidraw::encode(e.scene(), Limits::default()).unwrap();
        assert_eq!(
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
            *e.scene()
        );
    });
    visual.simulate_keystrokes("ctrl-z");
    assert!(editor.read_with(visual, |e, _| {
        e.scene().elements[0].style.roundness.is_none()
    }));
    visual.simulate_keystrokes("ctrl-shift-z");
    assert!(editor.read_with(visual, |e, _| {
        e.scene().elements[0].style.roundness.is_some()
    }));
}

#[gpui::test]
fn empty_plain_sticky_note_keeps_the_selected_font(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-stickynote");
    let at = drawing_origin(visual) + point(px(250.), px(250.));
    visual.simulate_click(at, Default::default());
    button(visual, "drawing-font-36");
    visual.simulate_keystrokes("ctrl-enter enter");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements.len(), 1);
        assert_eq!(
            e.properties().font_size,
            crate::properties::Value::Common(36.)
        );
    });

    visual.simulate_input("New text");
    visual.simulate_keystrokes("ctrl-enter");
    let filled = editor.read_with(visual, |e, _| {
        let scene = e.document.scene();
        assert!(matches!(
            scene.elements[0].kind,
            ElementKind::StickyNote {
                empty_font: None,
                ..
            }
        ));
        assert!(matches!(&scene.elements[1].kind, ElementKind::Text(text)
            if text.font_size == 36. && text.options.fixed_font_size));
        scene.clone()
    });
    visual.simulate_keystrokes("enter ctrl-a backspace ctrl-enter");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements.len(), 1);
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| assert_eq!(e.document.scene(), &filled));
    visual.simulate_keystrokes("ctrl-y enter");
    editor.read_with(visual, |e, _| {
        assert_eq!(
            e.properties().font_size,
            crate::properties::Value::Common(36.)
        );
    });
}

#[gpui::test]
fn sticky_double_click_places_plain_text_caret_at_the_clicked_character(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-stickynote");
    let at = drawing_origin(visual) + point(px(250.), px(250.));
    visual.simulate_click(at, Default::default());
    visual.simulate_input("first row\n甲乙丙丁");
    visual.simulate_keystrokes("escape");
    let position = editor.update_in(visual, |e, window, cx| {
        e.viewport.zoom = 1.25;
        let label = &e.document.scene().elements[1];
        let ElementKind::Text(text) = &label.kind else {
            unreachable!();
        };
        let font_size = (text.font_size * e.viewport.zoom) as f32;
        let line = crate::render::shape(
            "甲乙丙丁",
            text.font_family,
            font_size,
            rgb(0).into(),
            window,
        );
        let spare = px((label.geometry.width * e.viewport.zoom) as f32) - line.width;
        let height = px(font_size * text.line_height() as f32);
        let position = e
            .viewport
            .to_screen([label.geometry.x, label.geometry.y], e.bounds)
            + point(spare / 2. + line.x_for_index("甲乙".len()), height * 1.5);
        cx.notify();
        position
    });
    visual.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position,
        click_count: 2,
        ..Default::default()
    });
    visual.simulate_mouse_up(position, gpui::MouseButton::Left, Default::default());
    visual.simulate_input("|");
    visual.simulate_keystrokes("escape");
    visual.simulate_keystrokes("enter");
    visual.simulate_input("!");
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |e, _| {
        let ElementKind::Text(text) = &e.document.scene().elements[1].kind else {
            unreachable!();
        };
        assert_eq!(text.text, "first row\n甲乙|!丙丁");
    });
}

#[gpui::test]
fn plain_sticky_respects_explicit_size(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-stickynote");
    let at = drawing_origin(visual) + point(px(250.), px(250.));
    visual.simulate_click(at, Default::default());
    visual.simulate_input(&"long text 中文 ".repeat(50));
    visual.simulate_keystrokes("escape");
    editor.update_in(visual, |e, window, cx| {
        for size in [36., 20., 28.] {
            e.apply_property(Change::FontSize(size), window, cx);
            assert!(e.error.is_none(), "{:?}", e.error);
            let note = e
                .scene()
                .elements
                .iter()
                .find(|e| matches!(e.kind, ElementKind::StickyNote { .. }))
                .unwrap();
            let label = relations::label(e.scene(), &note.id).unwrap();
            let ElementKind::Text(text) = &label.kind else {
                unreachable!()
            };
            assert!(text.options.fixed_font_size);
            assert_eq!(text.font_size, size);
            assert_eq!(text.options.base_font_size, Some(size));
            assert!(note.geometry.height >= label.geometry.height + 52.);
            let bytes = drawing::excalidraw::encode(e.scene(), Limits::default()).unwrap();
            let mut reopened = drawing::excalidraw::decode(&bytes, Limits::default()).unwrap();
            let affected = reopened.elements.iter().map(|e| e.id.clone()).collect();
            crate::render::layout_labels(&mut reopened, &affected, false, window);
            relations::sync(&mut reopened);
            assert_eq!(&reopened, e.scene());
        }
    });
}

#[gpui::test]
fn sticky_corners_are_hidden_during_plain_text_editing_and_scale_afterwards(
    cx: &mut TestAppContext,
) {
    use crate::selection::{Control, ResizeHandle};
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-stickynote");
    let at = drawing_origin(visual) + point(px(320.), px(300.));
    visual.simulate_click(at, Default::default());
    visual.simulate_input("Sticky note");
    visual.simulate_keystrokes("escape");
    {
        editor.update_in(visual, |e, window, cx| {
            e.apply_property(Change::FontSize(20.), window, cx);
        });
        let original = editor.read_with(visual, |e, _| e.document.scene().clone());
        for kind in [
            ResizeHandle::NorthWest,
            ResizeHandle::NorthEast,
            ResizeHandle::SouthEast,
            ResizeHandle::SouthWest,
        ] {
            editor.update(visual, |e, cx| {
                e.document = drawing::Document::new(original.clone());
                let note = original
                    .elements
                    .iter()
                    .find(|e| matches!(e.kind, ElementKind::StickyNote { .. }))
                    .unwrap()
                    .clone();
                e.start_bound_text(note, [0., 0.], cx);
                assert!(!e.show_selection_controls());
                cx.notify();
            });
            visual.run_until_parked();
            let start = editor.read_with(visual, |e, _| {
                let position = e
                    .selection_frame()
                    .unwrap()
                    .controls(e.viewport.zoom)
                    .into_iter()
                    .find(|(control, _)| *control == Control::Resize(kind))
                    .unwrap()
                    .1;
                let corner = e.viewport.to_screen(position, e.bounds);
                assert_eq!(e.canvas_cursor(corner), gpui::CursorStyle::IBeam);
                corner
            });
            visual.simulate_keystrokes("escape");
            editor.read_with(visual, |e, _| assert!(e.show_selection_controls()));
            let direction = kind.direction();
            drag(
                visual,
                start,
                start + point(px(direction[0] as f32 * 50.), px(direction[1] as f32 * 30.)),
            );
            editor.read_with(visual, |e, _| {
                assert!(e.text.is_none());
                assert!(e.error.is_none(), "{:?}", e.error);
                let old = original
                    .elements
                    .iter()
                    .find(|e| matches!(e.kind, ElementKind::StickyNote { .. }))
                    .unwrap();
                let new = e.scene().elements.iter().find(|e| e.id == old.id).unwrap();
                let factor = new.geometry.width / old.geometry.width;
                assert!(factor > 1.);
                assert!((new.geometry.height / old.geometry.height - factor).abs() < 0.001);
                let properties = e.properties();
                assert!(properties.has_sticky_font_size);
                assert!(properties.font_size.available());
                let ElementKind::Text(text) = &relations::label(e.scene(), &new.id).unwrap().kind
                else {
                    unreachable!()
                };
                assert!((text.options.base_font_size.unwrap() - 20. * factor).abs() < 0.001);
            });
            visual.simulate_keystrokes("ctrl-z");
            editor.read_with(visual, |e, _| assert_eq!(e.document.scene(), &original));
        }
    }
}

#[gpui::test]
fn sticky_resize_coalesces_moves_flushes_release_and_discards_cancelled_work(
    cx: &mut TestAppContext,
) {
    use crate::selection::ResizeHandle;
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-stickynote");
    let at = drawing_origin(visual) + point(px(300.), px(250.));
    visual.simulate_click(at, Default::default());
    visual.simulate_input("Resize");
    visual.simulate_keystrokes("escape");
    let original = editor.read_with(visual, |e, _| e.document.scene().clone());
    for cancel in [false, true] {
        editor.update_in(visual, |e, window, cx| {
            e.document = drawing::Document::new(original.clone());
            let frame = e.selection_frame().unwrap();
            let start = [
                frame.bounds.x + frame.bounds.width,
                frame.bounds.y + frame.bounds.height,
            ];
            e.gesture = Some(crate::interaction::Gesture::Resize {
                start,
                frame,
                handle: ResizeHandle::SouthEast,
            });
            for delta in 1..=100 {
                e.mouse_move(
                    &MouseMoveEvent {
                        position: e
                            .viewport
                            .to_screen([start[0] + delta as f64, start[1]], e.bounds),
                        pressed_button: Some(MouseButton::Left),
                        ..Default::default()
                    },
                    window,
                    cx,
                );
            }
            assert!(e.pending_resize.is_some());
            assert!(
                e.preview.is_none(),
                "moves must wait for a frame, not reflow 100 times"
            );
            if cancel {
                e.cancel_gesture();
            } else {
                e.mouse_up(
                    &MouseUpEvent {
                        position: e.viewport.to_screen([start[0] + 120., start[1]], e.bounds),
                        button: MouseButton::Left,
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                assert_eq!(
                    e.document.scene().elements[0].geometry.width,
                    original.elements[0].geometry.width + 120.
                );
            }
            assert!(e.pending_resize.is_none());
        });
        let committed = editor.read_with(visual, |e, _| e.document.scene().clone());
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            assert_eq!(
                e.document.scene(),
                &committed,
                "stale callbacks must not change the scene"
            );
            assert!(e.preview.is_none());
            if cancel {
                assert_eq!(e.document.scene(), &original);
            }
        });
    }
}

#[gpui::test]
fn sticky_corner_preview_reuses_lines_without_persisting_approximate_layout(
    cx: &mut TestAppContext,
) {
    use crate::selection::ResizeHandle;
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-stickynote");
    let at = drawing_origin(visual) + point(px(300.), px(250.));
    visual.simulate_click(at, Default::default());
    visual.simulate_input(&"中文 sticky note text ".repeat(40));
    visual.simulate_keystrokes("escape");
    editor.update_in(visual, |e, window, cx| {
        let original = e.document.scene().clone();
        let frame = e.selection_frame().unwrap();
        let start = [
            frame.bounds.x + frame.bounds.width,
            frame.bounds.y + frame.bounds.height,
        ];
        let end = [start[0] + 80., start[1] + 40.];
        let mut transformed = original.clone();
        frame.resize(
            &mut transformed,
            &e.selected,
            ResizeHandle::SouthEast,
            start,
            end,
            false,
        );
        let mut expected = transformed.clone();
        crate::render::layout_labels(&mut expected, &e.selected, false, window);
        relations::sync(&mut expected);
        let mut preview = transformed;
        assert!(crate::sticky_note::scale_preview(
            &mut preview,
            &frame,
            ResizeHandle::SouthEast
        ));
        let note_id = frame.root.as_ref().unwrap();
        let ElementKind::Text(before) = &relations::label(&original, note_id).unwrap().kind else {
            unreachable!()
        };
        let ElementKind::Text(after) = &relations::label(&preview, note_id).unwrap().kind else {
            unreachable!()
        };
        assert_eq!(after.wrapped_text, before.wrapped_text);
        assert_eq!(after.text, before.text);
        let scale = preview
            .elements
            .iter()
            .find(|e| &e.id == note_id)
            .unwrap()
            .geometry
            .width
            / frame.bounds.width;
        assert!((after.font_size - before.font_size * scale).abs() < 1e-6);
        e.gesture = Some(crate::interaction::Gesture::Resize {
            start,
            frame,
            handle: ResizeHandle::SouthEast,
        });
        e.preview = Some(preview);
        e.mouse_up(
            &MouseUpEvent {
                position: e.viewport.to_screen(end, e.bounds),
                button: MouseButton::Left,
                ..Default::default()
            },
            window,
            cx,
        );
        for (actual, expected) in e.document.scene().elements.iter().zip(&expected.elements) {
            assert_eq!(actual.geometry, expected.geometry);
            assert_eq!(
                actual.kind, expected.kind,
                "release must lay out the original scene, not scale a previous preview"
            );
        }
    });
}

#[gpui::test]
fn cached_wrap_matches_uncached_grapheme_measurements(cx: &mut TestAppContext) {
    use unicode_segmentation::UnicodeSegmentation;
    let (_, visual) = open(cx);
    visual.update(|window, _| {
        for source in [
            "hello world  hello world\n",
            "中文测试中文测试👨‍👩‍👧‍👦e\u{301}",
            "averylongwordwithoutbreaks    end",
            "  \n\n \t",
        ] {
            for width in [1., 40., 100., 218.] {
                let mut text = Text {
                    text: source.repeat(3),
                    font_family: Default::default(),
                    font_size: 23.75,
                    align: TextAlign::Left,
                    vertical_align: Default::default(),
                    label_position: None,
                    container_id: None,
                    wrapped_text: None,
                    options: Default::default(),
                };
                let advance = |s: &str| {
                    f32::from(
                        crate::render::shape(
                            s,
                            text.font_family,
                            text.font_size as f32,
                            rgb(0).into(),
                            window,
                        )
                        .width,
                    ) as f64
                };
                let mut expected = String::new();
                for (i, paragraph) in text.text.split('\n').enumerate() {
                    if i > 0 {
                        expected.push('\n');
                    }
                    let mut x = 0.;
                    for word in paragraph.split_word_bounds() {
                        if x > 0. && x + advance(word) > width && !word.trim().is_empty() {
                            expected.push('\n');
                            x = 0.;
                        }
                        for g in word.graphemes(true) {
                            let a = advance(g);
                            if x > 0. && x + a > width {
                                expected.push('\n');
                                x = 0.;
                            }
                            expected.push_str(g);
                            x += a;
                        }
                    }
                }
                crate::render::wrap(&mut text, width, window);
                assert_eq!(text.displayed(), expected);
            }
        }
    });
}

#[gpui::test]
fn sticky_fit_restores_ceiling_and_base_height(cx: &mut TestAppContext) {
    let (_, visual) = open(cx);
    visual.update(|window, _| {
        let note = Element::new(
            "note",
            Geometry {
                x: 0.,
                y: 0.,
                width: 250.,
                height: 250.,
            },
            ElementKind::sticky_note(250.),
        );
        let label = Element::new(
            "label",
            Geometry {
                x: 0.,
                y: 0.,
                width: 1.,
                height: 1.,
            },
            ElementKind::Text(Text {
                text: "long text 中文 ".repeat(200),
                font_family: Default::default(),
                font_size: 28.,
                align: TextAlign::Center,
                vertical_align: Default::default(),
                label_position: None,
                container_id: Some("note".into()),
                wrapped_text: None,
                options: Default::default(),
            }),
        );
        let mut scene = Scene {
            elements: vec![note, label],
            ..Default::default()
        };
        let ids = HashSet::from(["note".to_owned()]);
        crate::render::layout_labels(&mut scene, &ids, false, window);
        relations::sync(&mut scene);
        assert!(scene.elements[0].geometry.height > 250.);
        let ElementKind::Text(text) = &mut scene.elements[1].kind else {
            unreachable!()
        };
        assert_eq!(text.font_size, 16.);
        assert_eq!(text.options.base_font_size, Some(28.));
        text.text = "短".into();
        crate::render::layout_labels(&mut scene, &ids, false, window);
        relations::sync(&mut scene);
        assert_eq!(scene.elements[0].geometry.height, 250.);
        let ElementKind::Text(text) = &scene.elements[1].kind else {
            unreachable!()
        };
        assert_eq!(text.font_size, 28.);
        drawing::validate(&scene, Limits::default()).unwrap();
        relations::transform_roots(&mut scene, &ids, [0., 0.], [2., 2.], [0., 0.]);
        crate::render::layout_labels(&mut scene, &ids, false, window);
        relations::sync(&mut scene);
        let ElementKind::Text(text) = &scene.elements[1].kind else {
            unreachable!()
        };
        assert_eq!(text.options.base_font_size, Some(56.));
    });
}

#[gpui::test]
fn sticky_drag_cancel_lock_and_hover_are_transactional(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.simulate_keystrokes("n q");
    let start = drawing_origin(visual) + point(px(250.), px(250.));
    let end = start + point(px(150.), px(120.));
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    visual.simulate_keystrokes("escape");
    assert!(editor.read_with(visual, |e, _| e.document.scene().elements.is_empty()));
    visual.simulate_keystrokes("n");
    drag(visual, start, end);
    editor.read_with(visual, |e, _| {
        assert_eq!(e.tool, Tool::StickyNote);
        assert!(e.text.is_none());
        assert_eq!(e.scene().elements.len(), 1);
    });
    visual.simulate_keystrokes("a");
    let before = editor.read_with(visual, |e, _| e.scene().clone());
    visual.simulate_mouse_move(start + point(px(40.), px(40.)), None, Default::default());
    editor.read_with(visual, |e, _| {
        let hint = e
            .binding_suggestion(start + point(px(40.), px(40.)), Default::default())
            .unwrap();
        assert_eq!(hint.midpoints.len(), 4);
        assert_eq!(*e.scene(), before);
    });
    visual.simulate_keystrokes("ctrl-z");
    assert!(editor.read_with(visual, |e, _| e.scene().elements.is_empty()));
}
