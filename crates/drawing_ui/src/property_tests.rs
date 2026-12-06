use super::{button, drag, draw, drawing_origin, label, open};
use crate::interaction::Tool;
use crate::properties::{Change, Value, normalize_hex};
use drawing::{ElementKind, Limits};
use gpui::{
    ClipboardItem, EntityInputHandler, MouseButton, ScrollDelta, ScrollWheelEvent, TestAppContext,
    point, px, size,
};
use std::collections::HashSet;

#[gpui::test]
fn property_visibility_matches_each_element_kind_and_heterogeneous_selection(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    for (tool, fill, corners, heads, text) in [
        ("rectangle", true, true, false, false),
        ("diamond", true, true, false, false),
        ("ellipse", true, false, false, false),
        ("line", true, true, false, false),
        ("arrow", false, false, true, false),
        ("text", false, false, false, true),
    ] {
        let selector = match tool {
            "rectangle" => "drawing-tool-rectangle",
            "diamond" => "drawing-tool-diamond",
            "ellipse" => "drawing-tool-ellipse",
            "line" => "drawing-tool-line",
            "arrow" => "drawing-tool-arrow",
            _ => "drawing-tool-text",
        };
        button(visual, selector);
        assert_eq!(
            visual.debug_bounds("drawing-fill").is_some(),
            fill,
            "{tool}"
        );
        assert_eq!(
            visual.debug_bounds("drawing-roundness-round").is_some(),
            corners,
            "{tool}"
        );
        assert_eq!(
            visual.debug_bounds("drawing-start-head").is_some(),
            heads,
            "{tool}"
        );
        assert_eq!(
            visual.debug_bounds("drawing-font-20").is_some(),
            text,
            "{tool}"
        );
        assert_eq!(
            visual.debug_bounds("drawing-stroke-style-dashed").is_some(),
            !text,
            "{tool}"
        );
    }
    draw(visual, "rectangle", [100., 100.], [250., 200.]);
    draw(visual, "ellipse", [300., 100.], [450., 200.]);
    draw(visual, "arrow", [460., 250.], [650., 250.]);
    visual.simulate_keystrokes("ctrl-a");
    assert!(visual.debug_bounds("drawing-fill").is_some());
    assert!(visual.debug_bounds("drawing-roundness-round").is_some());
    assert!(visual.debug_bounds("drawing-start-head").is_some());
    assert!(visual.debug_bounds("drawing-font-20").is_none());
    button(visual, "drawing-roundness-round");
    editor.read_with(visual, |e, _| {
        assert!(e.scene().elements[0].style.roundness.is_some());
        assert!(e.scene().elements[1].style.roundness.is_none());
        assert!(e.scene().elements[2].style.roundness.is_none());
    });
}

#[gpui::test]
fn roughness_presets_change_tool_defaults_and_commit_one_selection_edit(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-rectangle");
    assert_eq!(
        editor.read_with(visual, |e, _| e.properties().roughness),
        Value::Common(1.)
    );
    button(visual, "drawing-roughness-architect");
    editor.read_with(visual, |e, _| assert!(!e.is_dirty()));
    draw(visual, "rectangle", [100., 100.], [250., 200.]);
    button(visual, "drawing-tool-stickynote");
    let at = drawing_origin(visual) + point(px(300.), px(100.));
    visual.simulate_click(at, Default::default());
    visual.simulate_input("Paper");
    visual.simulate_keystrokes("escape");
    // Start with a non-preset value, as on import, and include the note's text
    // in the selection without turning the handwriting setting into text style.
    editor.update(visual, |e, cx| {
        let mut scene = e.scene().clone();
        scene.elements[0].style.roughness = 1.75;
        e.document = drawing::Document::new(scene);
        e.set_selection(HashSet::from([e.scene().elements[0].id.clone()]));
        cx.notify();
    });
    assert_eq!(
        editor.read_with(visual, |e, _| e.properties().roughness),
        Value::Common(1.75)
    );
    visual.simulate_keystrokes("ctrl-a");
    let before = editor.read_with(visual, |e, _| {
        assert_eq!(e.properties().roughness, Value::Mixed);
        assert_eq!(e.scene().elements[1].style.roughness, 0.);
        e.scene().clone()
    });
    button(visual, "drawing-roughness-cartoonist");
    let after = editor.read_with(visual, |e, _| e.scene().clone());
    let mut expected = before.clone();
    assert_eq!(after.elements.len(), 3);
    for (element, painted) in expected.elements.iter_mut().zip(&after.elements).take(2) {
        element.style.roughness = 2.;
        assert_eq!(element.metadata.seed, painted.metadata.seed);
        element.metadata = painted.metadata.clone();
    }
    assert_eq!(after, expected);
    let encoded = drawing::excalidraw::encode(&after, Limits::default()).unwrap();
    assert_eq!(
        drawing::excalidraw::decode(&encoded, Limits::default()).unwrap(),
        after
    );
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), before);
    visual.simulate_keystrokes("ctrl-shift-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), after);
}

#[gpui::test]
fn fill_styles_follow_background_and_roundtrip_with_history(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-rectangle");
    assert!(visual.debug_bounds("drawing-fill-style-hachure").is_none());
    editor.update_in(visual, |e, window, cx| {
        e.apply_property(Change::Fill("#b2f2bb".into()), window, cx);
    });
    button(visual, "drawing-fill-style-hachure");
    assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
    draw(visual, "rectangle", [100., 100.], [260., 200.]);
    let before = editor.read_with(visual, |e, _| e.scene().clone());
    assert_eq!(
        before.elements[0].style.fill_style,
        drawing::FillStyle::Hachure
    );
    button(visual, "drawing-fill-style-cross-hatch");
    editor.read_with(visual, |e, _| {
        assert_eq!(
            e.scene().elements[0].style.fill_style,
            drawing::FillStyle::CrossHatch
        );
        let bytes = drawing::excalidraw::encode(e.scene(), Limits::default()).unwrap();
        assert_eq!(
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
            *e.scene()
        );
    });
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), before);
    visual.simulate_keystrokes("ctrl-shift-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.scene().elements[0].style.fill_style),
        drawing::FillStyle::CrossHatch
    );
    button(visual, "drawing-fill-style-solid");
    editor.update_in(visual, |e, window, cx| {
        e.apply_property(Change::Fill("transparent".into()), window, cx);
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("drawing-fill-style-hachure").is_none());
}

#[gpui::test]
fn border_style_and_edges_edit_undo_and_reopen_as_official_fields(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-rectangle");
    button(visual, "drawing-stroke-style-dashed");
    button(visual, "drawing-roundness-round");
    assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
    draw(visual, "rectangle", [100., 100.], [260., 200.]);
    let before = editor.read_with(visual, |e, _| e.scene().clone());
    button(visual, "drawing-stroke-style-dotted");
    button(visual, "drawing-roundness-sharp");
    editor.read_with(visual, |e, _| {
        assert_eq!(
            e.scene().elements[0].style.stroke_style,
            drawing::StrokeStyle::Dotted
        );
        assert_eq!(e.scene().elements[0].style.roundness, None);
        let bytes = drawing::excalidraw::encode(e.scene(), Limits::default()).unwrap();
        assert_eq!(
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
            *e.scene()
        );
    });
    visual.simulate_keystrokes("ctrl-z ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), before);
    draw(visual, "ellipse", [400., 100.], [560., 200.]);
    assert!(editor.read_with(visual, |e, _| {
        e.scene().elements[1].style.roundness.is_none()
    }));
}

#[gpui::test]
fn arrowhead_popovers_only_change_the_chosen_endpoint(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "arrow", [100., 100.], [350., 200.]);
    let before = editor.read_with(visual, |e, _| e.scene().clone());
    button(visual, "drawing-start-head");
    button(visual, "drawing-head-arrow");
    visual.simulate_keystrokes("escape");
    button(visual, "drawing-end-head");
    button(visual, "drawing-head-none");
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |e, _| {
        assert!(matches!(
            e.scene().elements[0].kind,
            ElementKind::Arrow {
                heads: drawing::Arrowheads {
                    start: drawing::Arrowhead::Arrow,
                    end: drawing::Arrowhead::None
                },
                ..
            }
        ));
        assert_eq!(e.scene().elements[0].geometry, before.elements[0].geometry);
        let bytes = drawing::excalidraw::encode(e.scene(), Limits::default()).unwrap();
        assert_eq!(
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
            *e.scene()
        );
    });
    visual.simulate_keystrokes("ctrl-z ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), before);
}

#[gpui::test]
fn arrowhead_picker_is_anchored_and_expands_without_editing(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "arrow", [100., 100.], [350., 200.]);
    let before = editor.read_with(visual, |e, _| e.scene().clone());
    button(visual, "drawing-end-head");
    let anchor = visual.debug_bounds("drawing-end-head").unwrap();
    let popup = visual.debug_bounds("drawing-property-popup").unwrap();
    assert!(popup.top() >= anchor.bottom());
    let offset = visual.update(|_, cx| ui::scaled(12., cx));
    assert!((popup.left() - anchor.left() - offset).abs() < px(1.));
    assert!(visual.debug_bounds("drawing-head-triangle").is_some());
    assert!(
        visual
            .debug_bounds("drawing-head-triangle_outline")
            .is_some()
    );
    assert!(visual.debug_bounds("drawing-head-bar").is_none());
    assert!(visual.debug_bounds("drawing-head-diamond").is_none());
    button(visual, "drawing-head-more");
    assert!(visual.debug_bounds("drawing-head-diamond").is_some());
    assert!(
        visual
            .debug_bounds("drawing-head-cardinality_zero_or_many")
            .is_some()
    );
    button(visual, "drawing-head-more");
    assert!(visual.debug_bounds("drawing-head-diamond").is_none());
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), before);
    visual.simulate_keystrokes("escape");
}

#[gpui::test]
fn arrowhead_picker_shortcuts_reveal_hidden_selection(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "arrow", [100., 100.], [350., 200.]);
    let before = editor.read_with(visual, |e, _| e.scene().clone());
    button(visual, "drawing-end-head");
    visual.simulate_keystrokes("d");
    assert!(visual.debug_bounds("drawing-head-diamond").is_some());
    editor.read_with(visual, |e, _| {
        assert!(matches!(
            e.scene().elements[0].kind,
            ElementKind::Arrow {
                heads: drawing::Arrowheads {
                    start: drawing::Arrowhead::None,
                    end: drawing::Arrowhead::Diamond
                },
                ..
            }
        ));
        assert_eq!(e.tool, Tool::Select);
    });
    visual.simulate_keystrokes("enter");
    assert!(visual.debug_bounds("drawing-property-popup").is_none());
    button(visual, "drawing-end-head");
    assert!(visual.debug_bounds("drawing-head-diamond").is_some());
    let more = visual.debug_bounds("drawing-head-more").unwrap();
    let diamond = visual.debug_bounds("drawing-head-diamond").unwrap();
    assert!(diamond.top() > more.bottom());
    visual.simulate_keystrokes("escape ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), before);
}

#[gpui::test]
fn zoom_shortcuts_do_not_edit_scene(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [260., 200.]);
    let before = editor.read_with(visual, |e, _| e.document.snapshot());
    visual.simulate_keystrokes("=");
    assert_eq!(editor.read_with(visual, |e, _| e.viewport.zoom), 1.25);
    visual.simulate_keystrokes("shift-0");
    assert_eq!(editor.read_with(visual, |e, _| e.viewport.zoom), 1.);
    visual.simulate_keystrokes("shift-2");
    assert!(editor.read_with(visual, |e, _| e.viewport.zoom) > 1.);
    visual.simulate_keystrokes("shift-0");
    assert_eq!(editor.read_with(visual, |e, _| e.viewport.zoom), 1.);
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.snapshot().state, before.state);
        assert_eq!(e.document.scene(), before.scene.as_ref());
    });
    button(visual, "drawing-duplicate");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().elements.len()), 2);
    button(visual, "drawing-delete");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().elements.len()), 1);
}

#[test]
fn hex_literals_are_validated_and_canonicalized() {
    assert_eq!(normalize_hex(" #AbC "), Some("#aabbcc".into()));
    assert_eq!(normalize_hex("123AbC"), Some("#123abc".into()));
    assert_eq!(normalize_hex(" #AbC8 "), Some("#aabbcc88".into()));
    assert_eq!(normalize_hex("12345678"), Some("#12345678".into()));
    for invalid in [
        "",
        "12",
        "12345",
        "#gg0000",
        "#123456789",
        "red",
        "🦀",
        "##abc",
    ] {
        assert_eq!(normalize_hex(invalid), None, "{invalid}");
    }
}

#[test]
fn rendered_color_multiplies_hex_alpha_by_fractional_opacity() {
    for (color, expected_alpha) in [
        ("#AbC", 1.),
        ("#AbC8", 136. / 255.),
        ("#aabbcc80", 128. / 255.),
        ("#aabbcc00", 0.),
    ] {
        let actual = crate::render::color(color, 50.5);
        let rgb = crate::render::color("#aabbcc", 100.);
        assert_eq!((actual.h, actual.s, actual.l), (rgb.h, rgb.s, rgb.l));
        assert!((actual.a - expected_alpha * 0.505).abs() < 1e-6);
    }
    assert_eq!(crate::render::color("transparent", 50.5).a, 0.);
}

#[gpui::test]
fn imported_fractional_opacity_survives_selection_unrelated_edits_and_history(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    let mut scene = drawing::excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap();
    scene.elements[0].style.opacity = 50.5;
    scene.elements[1].style.opacity = 50.75;
    scene.elements[0].style.background_color = "#abc8".into();
    scene.elements[5].style.background_color = "#ff000080".into();
    let first_id = scene.elements[0].id.clone();
    editor.update(visual, |e, cx| {
        e.document = crate::Document::new(scene.clone());
        e.selected = HashSet::from([first_id.clone()]);
        cx.notify();
    });
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert_eq!(e.properties().opacity, Value::Common(50.5));
        assert_eq!(e.properties().fill, Value::Common("#aabbcc88".into()));
        assert_eq!(*e.scene(), scene);
        assert!(!e.is_dirty());
    });
    editor.update(visual, |e, cx| {
        e.selected.insert(scene.elements[1].id.clone());
        cx.notify();
    });
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert_eq!(e.properties().opacity, Value::Mixed)
    });
    editor.update_in(visual, |e, window, cx| {
        e.apply_property(Change::Stroke("#1234".into()), window, cx);
        for (before, after) in scene.elements.iter().zip(&e.scene().elements) {
            assert_eq!(before.style.opacity, after.style.opacity);
            assert_eq!(before.style.background_color, after.style.background_color);
        }
        let bytes = drawing::excalidraw::encode(e.scene(), Limits::default()).unwrap();
        assert_eq!(
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
            *e.scene(),
        );
    });
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().clone()), scene);
}

#[gpui::test]
fn property_defaults_do_not_dirty_scene_and_selection_displays_actual_values(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    assert!(visual.debug_bounds("drawing-properties").is_none());
    button(visual, "drawing-tool-rectangle");
    button(visual, "drawing-fill-1");
    button(visual, "drawing-width-4");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.style.background_color, "#ffc9c9");
        assert_eq!(e.style.stroke_width, 4.);
        assert!(!e.is_dirty());
        assert_eq!(e.document.snapshot().state, 0);
    });
    draw(visual, "rectangle", [100., 100.], [240., 200.]);
    button(visual, "drawing-stroke-1");
    let red_id = editor.read_with(visual, |e, _| e.document.scene().elements[0].id.clone());
    draw(visual, "rectangle", [400., 100.], [540., 200.]);
    button(visual, "drawing-stroke-3");
    editor.update(visual, |e, cx| {
        e.selected = HashSet::from([red_id]);
        cx.notify();
    });
    editor.read_with(visual, |e, _| {
        assert_eq!(e.style.stroke_color, "#1971c2"); // New creation default is blue.
        assert_eq!(e.properties().stroke, Value::Common("#e03131".into())); // Selected red.
    });
    button(visual, "drawing-fill-3");
    editor.read_with(visual, |e, _| {
        let elements = &e.document.scene().elements;
        assert_eq!(elements[0].style.stroke_color, "#e03131");
        assert_eq!(elements[0].style.background_color, "#a5d8ff");
        assert_eq!(elements[1].style.background_color, "#ffc9c9");
        assert_eq!(elements[1].style.stroke_color, "#1971c2");
    });
}

#[gpui::test]
fn mixed_properties_apply_atomically_and_preserve_unrelated_fields(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [240., 200.]);
    button(visual, "drawing-stroke-1");
    draw(visual, "ellipse", [400., 100.], [540., 200.]);
    button(visual, "drawing-stroke-3");
    button(visual, "drawing-width-4");
    let before = editor.read_with(visual, |e, _| e.document.scene().clone());
    editor.update(visual, |e, _| e.document.mark_saved(&e.document.snapshot()));
    visual.simulate_keystrokes("ctrl-a");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.properties().stroke, Value::Mixed);
        assert_eq!(e.properties().width, Value::Mixed);
        assert_eq!(e.properties().opacity, Value::Common(100.));
        assert_eq!(e.properties().font_size, Value::Unavailable);
    });
    button(visual, "drawing-stroke-2");
    editor.read_with(visual, |e, _| {
        for (element, old) in e.document.scene().elements.iter().zip(&before.elements) {
            assert_eq!(element.style.stroke_color, "#2f9e44");
            assert_eq!(element.style.stroke_width, old.style.stroke_width);
            assert_eq!(element.geometry, old.geometry);
        }
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &before);
        assert!(!e.is_dirty());
        assert_eq!(e.properties().stroke, Value::Mixed);
    });
}

#[gpui::test]
fn properties_filter_heterogeneous_selection_and_reflow_bound_text(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [260., 200.]);
    label(
        visual,
        [170., 150.],
        "中文 label that must wrap after enlargement",
    );
    draw(visual, "arrow", [260., 150.], [500., 150.]);
    visual.simulate_keystrokes("ctrl-a");
    let before = editor.read_with(visual, |e, _| e.document.scene().clone());
    button(visual, "drawing-width-4");
    button(visual, "drawing-fill-3");
    button(visual, "drawing-font-36");
    editor.read_with(visual, |e, _| {
        let scene = e.document.scene();
        drawing::validate(scene, Limits::default()).unwrap();
        let text = scene.elements.iter().find(|e| matches!(e.kind,ElementKind::Text(_))).unwrap();
        assert_eq!(text.style.stroke_width, before.elements[1].style.stroke_width);
        assert_eq!(text.style.background_color,"transparent");
        assert!(matches!(&text.kind, ElementKind::Text(t) if t.font_size == 36. && t.wrapped_text.is_some()));
        let node = &scene.elements[0];
        assert_eq!(node.style.stroke_width,4.);
        assert_eq!(node.style.background_color,"#a5d8ff");
        assert!(node.geometry.height > before.elements[0].geometry.height);
        assert!(matches!(&scene.elements[2].kind,ElementKind::Arrow {start_binding:Some(_),..}));
        let bytes = drawing::excalidraw::encode(scene,Limits::default()).unwrap();
        assert_eq!(drawing::excalidraw::decode(&bytes,Limits::default()).unwrap(),*scene);
    });
    // Text-only selection has no fill/line-width controls.
    editor.update(visual, |e, cx| {
        e.start_text(None, [700., 350.], cx);
    });
    visual.run_until_parked();
    visual.simulate_input("independent");
    visual.simulate_keystrokes("ctrl-enter");
    assert!(visual.debug_bounds("drawing-fill").is_none());
    assert!(visual.debug_bounds("drawing-width-4").is_none());
    assert!(visual.debug_bounds("drawing-font-20").is_some());
}

#[gpui::test]
fn opacity_drag_is_one_transaction_cancelable_and_does_not_pan(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [240., 200.]);
    draw(visual, "ellipse", [400., 100.], [540., 200.]);
    editor.update_in(visual, |e, window, cx| {
        e.apply_property(Change::Opacity(40), window, cx)
    });
    visual.simulate_keystrokes("ctrl-a");
    let before = editor.read_with(visual, |e, _| e.document.scene().clone());
    editor.update(visual, |e, _| e.document.mark_saved(&e.document.snapshot()));
    let slider = visual.debug_bounds("drawing-opacity").unwrap();
    let start = slider.origin + point(slider.size.width * 0.8, slider.size.height / 2.);
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    for fraction in [0.6, 0.5, 0.3] {
        visual.simulate_mouse_move(
            slider.origin + point(slider.size.width * fraction, slider.size.height / 2.),
            MouseButton::Left,
            Default::default(),
        );
    }
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &before);
        assert!(e.is_dirty());
        assert!(e.scene().elements.iter().all(|e| e.style.opacity == 30.));
    });
    // Release outside the slider: the captured drag clamps and commits exactly once.
    visual.simulate_mouse_up(
        slider.origin - point(px(20.), px(10.)),
        MouseButton::Left,
        Default::default(),
    );
    editor.read_with(visual, |e, _| {
        assert!(e.opacity.is_none());
        assert!(e.preview.is_none());
        assert!(
            e.document
                .scene()
                .elements
                .iter()
                .all(|e| e.style.opacity == 0.)
        );
        assert_eq!(e.viewport.offset, [32., 32.]);
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &before);
        assert!(!e.is_dirty());
    });
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_up(start, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &before);
        assert!(e.preview.is_none());
        assert!(e.opacity.is_none());
        assert!(!e.is_dirty());
    });
}

#[gpui::test]
fn color_popup_validates_input_isolates_shortcuts_and_cancels_without_edit(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [240., 200.]);
    let before = editor.read_with(visual, |e, _| e.document.scene().clone());
    button(visual, "drawing-stroke");
    assert!(visual.debug_bounds("drawing-color-popup").is_some());
    editor.update_in(visual, |e, window, cx| {
        assert!(e.property_input.read(cx).focus.is_focused(window));
    });
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("12");
    editor.update_in(visual, |e, window, cx| {
        e.property_input.update(cx, |input, cx| {
            assert_eq!(
                input
                    .text_for_range(0..99, &mut None, window, cx)
                    .as_deref(),
                Some("12")
            );
        });
    });
    visual.simulate_keystrokes("enter");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &before);
        assert!(e.color_property().is_some());
    });
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("#AbC");
    visual.simulate_keystrokes("enter");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements[0].style.stroke_color, "#aabbcc");
        assert!(e.color_property().is_none());
        assert_eq!(e.tool, Tool::Select);
    });
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().clone()),
        before
    );
    button(visual, "drawing-stroke");
    visual.simulate_keystrokes("ctrl-a delete q r o ctrl-z");
    // Invalid letters cannot switch tools, delete shapes, or undo the drawing.
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &before);
        assert_eq!(e.tool, Tool::Select);
        assert!(!e.tool_locked);
        assert!(e.color_property().is_some());
    });
    visual.simulate_keystrokes("escape");
    assert!(visual.debug_bounds("drawing-color-popup").is_none());
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().clone()),
        before
    );
    // Clipboard support accepts a normal #RRGGBB value.
    button(visual, "drawing-fill");
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("#123456".into())));
    visual.simulate_keystrokes("ctrl-a ctrl-v");
    button(visual, "drawing-color-apply");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().elements[0]
            .style
            .background_color
            .clone()),
        "#123456"
    );
}

#[gpui::test]
fn property_chrome_does_not_leak_pointer_events_or_create_history(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-rectangle");
    let card = visual.debug_bounds("drawing-properties").unwrap();
    let p = card.origin + point(px(3.), px(3.));
    drag(visual, p, p + point(px(5.), px(5.)));
    visual.simulate_event(ScrollWheelEvent {
        position: p,
        delta: ScrollDelta::Pixels(point(px(0.), px(20.))),
        ..Default::default()
    });
    editor.read_with(visual, |e, _| {
        assert!(e.gesture.is_none());
        assert!(e.document.scene().elements.is_empty());
        assert!(!e.is_dirty());
        assert_eq!(e.viewport.offset, [32., 32.]);
    });
    button(visual, "drawing-stroke");
    let outside = drawing_origin(visual) + point(px(450.), px(250.));
    visual.simulate_click(outside, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.color_property().is_none());
        assert!(e.gesture.is_none());
        assert!(e.document.scene().elements.is_empty());
    });
}

#[gpui::test]
fn stroke_targets_both_shape_and_label_when_selected_but_only_label_when_editing(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [260., 200.]);
    label(visual, [170., 150.], "label");
    button(visual, "drawing-stroke-1");
    editor.read_with(visual, |e, _| {
        assert!(
            e.scene()
                .elements
                .iter()
                .all(|e| e.style.stroke_color == "#e03131")
        );
    });
    editor.update(visual, |e, cx| {
        let label = e.document.scene().elements[1].clone();
        e.start_text(Some(label), [0., 0.], cx);
    });
    visual.run_until_parked();
    button(visual, "drawing-stroke-3");
    assert!(editor.read_with(visual, |e, _| e.text.is_some()));
    visual.simulate_keystrokes("ctrl-enter");
    editor.read_with(visual, |e, _| {
        let elements = &e.scene().elements;
        assert_eq!(elements[0].style.stroke_color, "#e03131");
        assert_eq!(elements[1].style.stroke_color, "#1971c2");
        assert_eq!(e.properties().stroke, Value::Common("#e03131".into()));
    });
    button(visual, "drawing-stroke-1"); // The active swatch still recolors the label.
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements[1].style.stroke_color, "#e03131");
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements[1].style.stroke_color, "#1971c2");
    });
}

#[gpui::test]
fn editing_bound_label_color_does_not_recolor_its_container(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [260., 200.]);
    label(visual, [170., 150.], "label");
    visual.simulate_resize(size(px(700.), px(600.)));
    editor.update(visual, |e, cx| {
        let label = e.document.scene().elements[1].clone();
        e.start_text(Some(label), [0., 0.], cx);
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("drawing-properties-compact").is_some());
    button(visual, "drawing-stroke");
    visual.simulate_input("e03131");
    visual.simulate_keystrokes("enter");
    assert!(editor.read_with(visual, |e, _| e.text.is_some()));
    visual.simulate_keystrokes("ctrl-enter");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements[0].style.stroke_color, "#1e1e1e");
        assert_eq!(e.document.scene().elements[1].style.stroke_color, "#e03131");
    });
}
