use super::*;
use crate::{Gesture, Tool};
use drawing::{BindMode, BindingAnchor, linear};

fn p(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

fn sketch(visual: &mut VisualTestContext, points: &[[f32; 2]]) {
    visual.simulate_mouse_down(
        p(points[0][0], points[0][1]),
        MouseButton::Left,
        Default::default(),
    );
    for &[x, y] in &points[1..points.len() - 1] {
        visual.simulate_mouse_move(p(x, y), MouseButton::Left, Default::default());
    }
    let &[x, y] = points.last().unwrap();
    visual.simulate_mouse_up(p(x, y), MouseButton::Left, Default::default());
}

#[gpui::test]
fn shift_x_keeps_a_transient_trail_then_commits_once(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.simulate_keystrokes("x alt-shift-x");
    assert_eq!(editor.read_with(visual, |e, _| e.tool), Tool::Select);
    visual.simulate_keystrokes("shift-x");
    editor.update_in(visual, |e, window, cx| {
        use crate::properties::Change;
        assert!(!e.properties().fill_style.available());
        e.apply_property(Change::Fill("#a5d8ff".into()), window, cx);
        e.apply_property(Change::Width(4.), window, cx);
    });
    visual.simulate_mouse_down(p(350., 220.), MouseButton::Left, Default::default());
    for point in [p(500., 220.), p(500., 320.), p(350., 320.), p(350., 224.)] {
        visual.simulate_mouse_move(point, MouseButton::Left, Default::default());
    }
    editor.read_with(visual, |e, _| {
        assert_eq!(e.tool, Tool::DrawToShape);
        assert!(e.document.scene().elements.is_empty());
        assert!(!e.is_dirty());
        let Some(Gesture::DrawToShape(draft)) = &e.gesture else {
            panic!()
        };
        let preview = draft.preview(e).unwrap();
        assert_eq!(preview.kind, ElementKind::Rectangle);
        assert_eq!(preview.style.opacity, 70.);
        let defaults = e.properties();
        assert!(
            defaults.fill_style.available()
                && defaults.roughness.available()
                && defaults.stroke_style.available()
        );
        assert!(!defaults.roundness.available() && !defaults.opacity.available());
        assert_eq!(preview.style.background_color, "#a5d8ff");
        assert!(e.selected.is_empty());
    });
    visual.simulate_mouse_up(p(350., 220.), MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        assert!(e.gesture.is_none());
        assert!(e.selected.is_empty());
        assert_eq!(e.tool, Tool::DrawToShape);
        let element = &e.scene().elements[0];
        assert_eq!(element.kind, ElementKind::Rectangle);
        assert_eq!(element.geometry.width, 150.);
        assert_eq!(element.style.opacity, 100.);
        assert_eq!(element.style.stroke_width, 4.);
        assert_eq!(element.style.background_color, "#a5d8ff");
    });
    sketch(
        visual,
        &[
            [600., 300.],
            [650., 350.],
            [700., 300.],
            [650., 250.],
            [600., 300.],
        ],
    );
    assert_eq!(
        editor.read_with(visual, |e, _| e.scene().elements[1].kind.clone()),
        ElementKind::Diamond
    );
    visual.simulate_keystrokes("ctrl-z ctrl-z");
    assert!(editor.read_with(visual, |e, _| e.scene().elements.is_empty()));
    visual.simulate_keystrokes("ctrl-shift-z v");
    visual.simulate_click(p(420., 220.), Default::default());
    assert_eq!(editor.read_with(visual, |e, _| e.selected.len()), 1);
    visual.simulate_keystrokes("delete");
    assert!(editor.read_with(visual, |e, _| e.scene().elements.is_empty()));
}

fn start_line(visual: &mut VisualTestContext) {
    visual.simulate_mouse_down(p(350., 220.), MouseButton::Left, Default::default());
    visual.simulate_mouse_move(p(450., 223.), MouseButton::Left, Default::default());
    visual.simulate_mouse_move(p(580., 220.), MouseButton::Left, Default::default());
}

#[gpui::test]
fn recognized_diamonds_use_the_same_corner_preference_as_sketch_rectangles(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    visual.simulate_keystrokes("shift-x");
    sketch(
        visual,
        &[
            [520., 150.],
            [600., 230.],
            [520., 310.],
            [440., 230.],
            [520., 150.],
        ],
    );
    editor.read_with(visual, |e, _| {
        let diamond = &e.scene().elements[0];
        assert_eq!(diamond.kind, ElementKind::Diamond);
        assert_eq!(diamond.style.roundness.unwrap().kind, 2);
    });
}

#[gpui::test]
fn no_line_preview_release_point_and_interrupted_gestures(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.simulate_keystrokes("shift-x");
    sketch(visual, &[[350., 220.], [357., 222.], [369., 220.]]);
    sketch(visual, &[[350., 220.], [350., 370.], [500., 370.]]);
    start_line(visual);
    editor.read_with(visual, |e, _| {
        let Some(Gesture::DrawToShape(draft)) = &e.gesture else {
            panic!()
        };
        assert!(draft.preview(e).is_none());
        assert_eq!(draft.points.len(), 3);
        assert!(!e.document.can_undo());
    });
    visual.simulate_mouse_up(p(610., 220.), MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        let line = &e.scene().elements[0];
        assert!(matches!(line.kind, ElementKind::Line { .. }));
        assert_eq!(linear::vertices(line), [[318., 188.], [578., 188.]]);
    });
    start_line(visual);
    visual.simulate_keystrokes("ctrl-z escape");
    visual.simulate_mouse_up(p(700., 220.), MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.gesture.is_none());
        assert_eq!(e.scene().elements.len(), 1);
        assert_eq!(e.tool, Tool::Select);
    });
    visual.simulate_keystrokes("shift-x");
    start_line(visual);
    visual.simulate_keystrokes("r");
    visual.simulate_mouse_up(p(700., 220.), MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements.len(), 2);
        assert_eq!(e.tool, Tool::Rectangle);
        assert!(e.gesture.is_none());
    });
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().elements.len()), 1);
}

#[gpui::test]
fn preview_is_cleared_on_blur_and_missing_release_is_resolved_once(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    visual.simulate_keystrokes("shift-x");
    start_line(visual);
    // A fresh down after a lost release finalizes the previous stroke.
    visual.simulate_mouse_down(p(350., 450.), MouseButton::Left, Default::default());
    for point in [p(550., 450.), p(500., 475.), p(550., 450.), p(500., 425.)] {
        visual.simulate_mouse_move(point, MouseButton::Left, Default::default());
    }
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements.len(), 1);
        let Some(Gesture::DrawToShape(draft)) = &e.gesture else {
            panic!()
        };
        let preview = draft.preview(e).unwrap();
        assert!(matches!(preview.kind, ElementKind::Arrow { .. }));
        assert_eq!(linear::vertices(&preview), [[318., 418.], [518., 418.]]);
    });
    visual.update(|window, cx| window.blur(cx));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.run_until_parked();
    assert!(editor.read_with(visual, |e, _| e.gesture.is_none()));
    visual.simulate_mouse_up(p(500., 425.), MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.gesture.is_none());
        assert_eq!(e.scene().elements.len(), 1);
    });
}

#[gpui::test]
fn zoomed_ellipse_and_partial_overlap_use_whole_sketch_for_frame_membership(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    visual.simulate_keystrokes("f");
    drag(visual, p(300., 150.), p(600., 450.));
    editor.update(visual, |e, cx| {
        e.viewport.zoom_at(p(450., 300.), e.bounds, 2.);
        cx.notify();
    });
    visual.simulate_keystrokes("shift-x");
    let circle: Vec<_> = (0..=32)
        .map(|i| {
            let (y, x) = (std::f32::consts::TAU * i as f32 / 32.).sin_cos();
            [450. + 16. * x, 300. + 16. * y]
        })
        .collect();
    sketch(visual, &circle);
    sketch(
        visual,
        &[
            [620., 200.],
            [820., 200.],
            [820., 400.],
            [620., 400.],
            [620., 200.],
        ],
    );
    editor.read_with(visual, |e, _| {
        let elements = &e.scene().elements;
        assert_eq!(elements.len(), 3);
        assert_eq!(elements[0].kind, ElementKind::Ellipse);
        assert_eq!(elements[0].geometry.width, 16.);
        assert!(elements[1].is_frame());
        assert_eq!(elements[0].frame_id(), Some(elements[1].id.as_str()));
        assert_eq!(elements[2].kind, ElementKind::Rectangle);
        assert!(elements[2].frame_id().is_none());
    });
}

#[gpui::test]
fn connectors_upgrade_bind_and_round_trip(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.simulate_keystrokes("shift-x");
    for x in [300., 700.] {
        sketch(
            visual,
            &[
                [x, 200.],
                [x + 200., 200.],
                [x + 200., 400.],
                [x, 400.],
                [x, 200.],
            ],
        );
    }
    sketch(visual, &[[400., 300.], [600., 300.], [800., 300.]]);
    sketch(visual, &[[330., 270.], [390., 270.], [460., 270.]]);
    sketch(
        visual,
        &[
            [330., 330.],
            [460., 330.],
            [430., 345.],
            [460., 330.],
            [430., 315.],
        ],
    );
    sketch(visual, &[[800., 300.], [800., 420.], [800., 540.]]);
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        let elements = &e.scene().elements;
        assert_eq!(elements.len(), 6);
        let ElementKind::Arrow {
            start_binding: Some(a),
            end_binding: Some(b),
            ..
        } = &elements[2].kind
        else {
            panic!()
        };
        assert_eq!(a.element_id, elements[0].id);
        assert_eq!(b.element_id, elements[1].id);
        assert!(matches!(&a.anchor, BindingAnchor::Fixed(f) if f.mode == BindMode::Orbit));
        let [start, end] = linear::endpoints(&elements[2]).unwrap();
        assert!(start[0] > 468. && end[0] < 668.);
        assert!(matches!(elements[3].kind, ElementKind::Line { .. }));
        let ElementKind::Arrow {
            start_binding: Some(a),
            end_binding: Some(b),
            ..
        } = &elements[4].kind
        else {
            panic!()
        };
        assert_eq!(a.element_id, b.element_id);
        assert!(matches!(&b.anchor, BindingAnchor::Fixed(f) if f.mode == BindMode::Inside));
        assert_eq!(linear::vertices(&elements[4]), [[298., 298.], [428., 298.]]);
        assert!(matches!(
            elements[5].kind,
            ElementKind::Arrow {
                start_binding: Some(_),
                end_binding: None,
                ..
            }
        ));
        assert!(e.selected.is_empty());
        let bytes = drawing::excalidraw::encode(e.scene(), Limits::default()).unwrap();
        assert_eq!(
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
            *e.scene()
        );
    });
}

#[gpui::test]
fn double_click_types_in_a_hollow_shape_and_alt_forces_free_text(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.simulate_keystrokes("shift-x");
    sketch(
        visual,
        &[
            [300., 200.],
            [520., 200.],
            [520., 400.],
            [300., 400.],
            [300., 200.],
        ],
    );
    for (alt, value) in [(false, "label"), (false, "edited"), (true, "free")] {
        let position = p(345., 235.);
        let modifiers = gpui::Modifiers {
            alt,
            ..Default::default()
        };
        visual.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 2,
            modifiers,
            ..Default::default()
        });
        visual.simulate_mouse_up(position, MouseButton::Left, modifiers);
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input(value);
        visual.simulate_keystrokes("escape");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.tool, Tool::DrawToShape);
            assert!(e.text.is_none() && e.selected.is_empty());
            let elements = &e.scene().elements;
            assert_eq!(elements.len(), if alt { 3 } else { 2 });
            let ElementKind::Text(text) = &elements.last().unwrap().kind else {
                panic!()
            };
            assert_eq!(text.text, value);
            assert_eq!(
                text.container_id.as_ref(),
                (!alt).then_some(&elements[0].id)
            );
        });
    }
    visual.simulate_keystrokes("ctrl-z ctrl-z ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().elements.len()), 1);
}
