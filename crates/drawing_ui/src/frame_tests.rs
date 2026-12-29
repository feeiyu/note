use super::{button, drag, drawing_origin, open};
use crate::{
    frame,
    properties::{Change, Value},
};
use drawing::{Document, Element, ElementKind, Geometry, Limits, Scene, frames};
use gpui::{
    CursorStyle, EntityInputHandler, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
    TestAppContext, VisualTestContext, point, px, size,
};

#[gpui::test]
fn tool_wrap_create_resize_and_rename_operate_on_a_real_frame(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let origin = drawing_origin(visual);
    visual.simulate_keystrokes("r");
    drag(
        visual,
        origin + point(px(220.), px(220.)),
        origin + point(px(340.), px(300.)),
    );

    // The action wraps only the selection and leaves the frame as the sole
    // selected object, even though the box now owns an element.
    let wrap = visual.debug_bounds("drawing-wrap-frame").unwrap().center();
    visual.simulate_click(wrap, Default::default());
    let (id, child, before) = editor.read_with(visual, |e, _| {
        let frame = e.single_frame().unwrap();
        let child = frames::children(e.document.scene(), &frame.id)
            .next()
            .unwrap();
        (
            frame.id.clone(),
            child.geometry.clone(),
            frame.geometry.clone(),
        )
    });
    visual.simulate_keystrokes("enter");
    assert!(visual.debug_bounds("drawing-frame-name-input").is_some());
    editor.update_in(visual, |e, window, cx| {
        e.property_input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "标题", Some(2..2), window, cx);
            assert_eq!(input.marked_text_range(window, cx), Some(0..2));
            input.replace_text_in_range(None, "流程 📌", window, cx);
            assert_eq!(
                input.selected_text_range(false, window, cx).unwrap().range,
                5..5
            );
        });
    });
    visual.simulate_keystrokes("enter");
    assert!(visual.debug_bounds("drawing-frame-name-input").is_none());
    editor.read_with(visual, |e, _| {
        assert!(
            matches!(&e.single_frame().unwrap().kind, ElementKind::Frame { name }
            if name.as_deref() == Some("流程 📌"))
        );
    });
    let corner = editor.read_with(visual, |e, _| {
        let frame = e.selection_frame().unwrap();
        let (_, point) = frame
            .controls(e.viewport.zoom)
            .into_iter()
            .find(|(control, _)| {
                matches!(
                    control,
                    crate::selection::Control::Resize(crate::selection::ResizeHandle::SouthEast)
                )
            })
            .unwrap();
        assert!(
            !frame
                .controls(e.viewport.zoom)
                .iter()
                .any(|(control, _)| *control == crate::selection::Control::Rotate)
        );
        e.viewport.to_screen(point, e.bounds)
    });
    drag(visual, corner, corner + point(px(100.), px(40.)));
    editor.read_with(visual, |e, _| {
        let frame = e.single_frame().unwrap();
        assert_eq!(frame.id, id);
        assert_eq!(frame.geometry.width, before.width + 100.);
        assert_eq!(frame.geometry.height, before.height + 40.);
        assert_eq!(
            frames::children(e.document.scene(), &id)
                .next()
                .unwrap()
                .geometry,
            child
        );
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.single_frame().unwrap().geometry, before)
    });

    visual.simulate_keystrokes("delete");
    editor.read_with(visual, |e, _| {
        let scene = e.document.scene();
        assert_eq!(scene.elements.len(), 1);
        assert_eq!(scene.elements[0].geometry, child);
        assert_eq!(scene.elements[0].frame_id(), None);
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(frames::children(e.document.scene(), &id).count(), 1);
    });

    button(visual, "drawing-more-tools");
    let tool = visual.debug_bounds("drawing-tool-frame").unwrap().center();
    visual.simulate_click(tool, Default::default());
    drag(
        visual,
        origin + point(px(630.), px(330.)),
        origin + point(px(510.), px(220.)),
    );
    editor.read_with(visual, |e, _| {
        let frame = e.single_frame().unwrap();
        assert_ne!(frame.id, id);
        assert_eq!(frame.geometry.width, 120.);
        assert_eq!(frame.geometry.height, 110.);
        assert_eq!(frames::children(e.document.scene(), &frame.id).count(), 0);
        assert!(e.error.is_none(), "{:?}", e.error);
    });
}

#[gpui::test]
fn empty_frame_names_have_no_title_and_double_click_opens_the_popup_near_the_frame(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    let start = drawing_origin(visual) + point(px(640.), px(320.));
    visual.simulate_keystrokes("f");
    drag(visual, start, start + point(px(180.), px(120.)));
    let border = start + point(px(56.), px(0.));
    let title = start + point(px(56.), px(-12.));
    let title_is_hit = |e: &crate::DrawingEditor| {
        e.selection_hit(e.viewport.to_scene(title, e.bounds), false)
            .is_some_and(drawing::Element::is_frame)
    };
    assert!(!editor.read_with(visual, |e, _| title_is_hit(e)));
    let long = "架构画框".repeat(80);
    for (position, name) in [(border, long.as_str()), (title, "")] {
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            click_count: 2,
            position,
            ..Default::default()
        });
        visual.simulate_mouse_up(position, MouseButton::Left, Default::default());
        let popup = visual.debug_bounds("drawing-frame-name-popup").unwrap();
        assert!((popup.left() - start.x).abs() <= px(1.));
        assert!((px(0.)..=px(20.)).contains(&(start.y - popup.bottom())));
        if name.is_empty() {
            visual.simulate_keystrokes("backspace");
        } else {
            visual.simulate_input(name);
        }
        visual.simulate_keystrokes("enter");
        assert!(visual.debug_bounds("drawing-frame-name-popup").is_none());
        if !name.is_empty() {
            editor.read_with(visual, |e, _| {
                assert!(matches!(&e.single_frame().unwrap().kind,ElementKind::Frame{name:Some(stored)} if stored==name));
            });
        }
        assert_eq!(
            editor.read_with(visual, |e, _| title_is_hit(e)),
            !name.is_empty()
        );
    }
}

#[gpui::test]
fn selected_frame_drags_from_blank_space_or_a_member(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let start = drawing_origin(visual) + point(px(230.), px(200.));
    let member = start + point(px(40.), px(50.));
    visual.simulate_keystrokes("r");
    drag(visual, member, member + point(px(90.), px(60.)));
    visual.simulate_keystrokes("f");
    drag(visual, start, start + point(px(240.), px(170.)));

    let (id, before) = editor.read_with(visual, |e, _| {
        (
            e.single_frame().unwrap().id.clone(),
            e.document.scene().clone(),
        )
    });
    let blank = start + point(px(185.), px(120.));
    let member_edge = member + point(px(0.), px(30.));
    for position in [blank, member_edge] {
        assert_eq!(
            editor.read_with(visual, |e, _| e.canvas_cursor(position)),
            CursorStyle::Crosshair
        );
        drag(visual, position, position + point(px(60.), px(30.)));
        editor.read_with(visual, |e, _| {
            assert_eq!(e.single_frame().unwrap().id, id);
            let scene = e.document.scene();
            assert_eq!(frames::children(scene, &id).count(), 1);
            for (moved, original) in scene.elements.iter().zip(&before.elements) {
                assert_eq!(moved.id, original.id);
                assert_eq!(moved.geometry.x, original.geometry.x + 60.);
                assert_eq!(moved.geometry.y, original.geometry.y + 30.);
            }
        });
        visual.simulate_keystrokes("ctrl-z");
    }
    visual.simulate_event(MouseDownEvent {
        position: member_edge,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    assert!(editor.read_with(visual, |e, _| e.text.is_some()));
    assert!(visual.debug_bounds("drawing-frame-name-popup").is_none());
    visual.simulate_keystrokes("escape escape");
    assert_eq!(
        editor.read_with(visual, |e, _| e.canvas_cursor(blank)),
        CursorStyle::Arrow
    );
    visual.simulate_click(member_edge, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.selected.contains(&before.elements[0].id));
        assert!(!e.selected.contains(&id));
    });
}

#[gpui::test]
fn dragging_elements_highlights_only_the_topmost_frame_under_the_pointer(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let rect = |x, y, width, height| Geometry {
        x,
        y,
        width,
        height,
    };
    editor.update(visual, |e, cx| {
        let mut element = Element::new("rect", rect(340., 330., 80., 60.), ElementKind::Rectangle);
        element.style.background_color = "#eeeeee".into();
        e.document = Document::new(Scene {
            elements: vec![
                element,
                frames::new("back".into(), rect(500., 240., 275., 240.)),
                frames::new("front".into(), rect(650., 275., 240., 200.)),
            ],
            ..Default::default()
        });
        e.viewport.zoom = 0.5;
        e.viewport.offset = [220., 32.];
        cx.notify();
    });
    let screen = |visual: &VisualTestContext, p| {
        editor.read_with(visual, |e, _| e.viewport.to_screen(p, e.bounds))
    };
    let assert_highlight = |visual: &mut VisualTestContext, frame_x: Option<f64>| {
        visual.run_until_parked();
        let expected = frame_x.map(|x| screen(visual, [x, 0.]).x);
        visual.update(|window, _| {
            let blue: gpui::Hsla = gpui::rgb(frame::DRAG_HIGHLIGHT).into();
            let scale = window.scale_factor();
            let mut outlines = window
                .painted_quads()
                .into_iter()
                .filter(|quad| quad.border_color == blue)
                .peekable();
            assert_eq!(outlines.peek().is_some(), expected.is_some());
            for quad in outlines {
                assert_eq!(Some(quad.bounds.origin.x), expected.map(|x| x.scale(scale)));
                assert_eq!(quad.border_widths.left, px(2.).scale(scale));
            }
        });
    };
    let left = MouseButton::Left;
    let start = screen(visual, [380., 360.]);
    let overlap = screen(visual, [700., 360.]);
    visual.simulate_mouse_move(overlap, None, Default::default());
    assert_highlight(visual, None);
    visual.simulate_mouse_down(start, left, Default::default());
    for (position, frame_x) in [
        (screen(visual, [570., 360.]), Some(500.)),
        (overlap, Some(650.)),
        (screen(visual, [970., 360.]), None),
        (overlap, Some(650.)),
    ] {
        visual.simulate_mouse_move(position, left, Default::default());
        assert_highlight(visual, frame_x);
    }
    visual.simulate_mouse_up(overlap, left, Default::default());
    assert_highlight(visual, None);
    let dropped = editor.read_with(visual, |e, _| e.document.scene().clone());
    assert_eq!(frames::children(&dropped, "front").count(), 1);

    // Pressing a member is not yet a drag; moving it within its frame is.
    visual.simulate_mouse_down(overlap, left, Default::default());
    assert_highlight(visual, None);
    let member_move = screen(visual, [720., 390.]);
    visual.simulate_mouse_move(member_move, left, Default::default());
    assert_highlight(visual, Some(650.));
    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_up(member_move, left, Default::default());
    assert_highlight(visual, None);
    editor.read_with(visual, |e, _| assert_eq!(*e.document.scene(), dropped));

    // The moving frame must not highlight itself or the frame below it.
    let border = screen(visual, [760., 275.]);
    visual.simulate_click(border, Default::default());
    let interior = screen(visual, [810., 400.]);
    let destination = screen(visual, [740., 400.]);
    visual.simulate_mouse_down(interior, left, Default::default());
    visual.simulate_mouse_move(destination, left, Default::default());
    assert_highlight(visual, None);
    visual.simulate_mouse_up(destination, left, Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.single_frame().unwrap().geometry.x, 580.)
    });
}

#[gpui::test]
fn frame_properties_work_in_full_and_compact_panels(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let origin = drawing_origin(visual);
    visual.simulate_keystrokes("r");
    drag(
        visual,
        origin + point(px(230.), px(240.)),
        origin + point(px(330.), px(300.)),
    );
    editor.update_in(visual, |e, window, cx| {
        e.apply_property(Change::Opacity(50), window, cx);
    });
    button(visual, "drawing-wrap-frame");
    let before = editor.read_with(visual, |e, _| e.document.scene().clone());
    for id in [
        "drawing-opacity",
        "drawing-back",
        "drawing-backward",
        "drawing-forward",
        "drawing-front",
        "drawing-duplicate",
        "drawing-delete",
        "drawing-link",
    ] {
        assert!(visual.debug_bounds(id).is_some(), "{id}");
    }
    for id in [
        "drawing-stroke",
        "drawing-fill",
        "drawing-width-2",
        "drawing-roundness-round",
    ] {
        assert!(visual.debug_bounds(id).is_none(), "{id}");
    }

    let slider = visual.debug_bounds("drawing-opacity").unwrap();
    visual.update(|window, cx| {
        let position = slider.center();
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    });
    editor.read_with(visual, |e, _| {
        assert!(e.opacity.is_none());
        assert_eq!(e.single_frame().unwrap().style.opacity, 50.);
    });
    visual.simulate_keystrokes("ctrl-z");

    visual.simulate_resize(size(px(700.), px(640.)));
    button(visual, "drawing-section-actions");
    let slider = visual.debug_bounds("drawing-opacity").unwrap();
    let at =
        |fraction| slider.origin + point(slider.size.width * fraction, slider.size.height / 2.);
    visual.simulate_mouse_down(at(0.7), MouseButton::Left, Default::default());
    visual.simulate_mouse_move(at(0.4), MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.properties().opacity, Value::Common(40.));
        assert_eq!(e.document.scene(), &before);
        assert_eq!(e.scene().elements[0], before.elements[0]);
    });
    visual.simulate_mouse_up(at(0.4), MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        let scene = e.document.scene();
        assert_eq!(scene.elements[0], before.elements[0]);
        assert_eq!(e.single_frame().unwrap().style.opacity, 40.);
        let bytes = drawing::excalidraw::encode(scene, Limits::default()).unwrap();
        assert_eq!(
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
            *scene
        );
    });
    visual.simulate_keystrokes("escape ctrl-z");
    editor.read_with(visual, |e, _| assert_eq!(e.document.scene(), &before));
}
