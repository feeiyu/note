//! Contracts at the draft, preview, and committed-document boundaries.
use super::*;
use crate::{
    Document, Gesture, Scene, Viewport,
    properties::{Change, Property},
};
use drawing::{Element, Geometry, Text, TextAlign, frames, relations};
use gpui::MouseMoveEvent;
use std::collections::HashSet;

pub(super) fn graph() -> Scene {
    let mut scene = Scene::default();
    scene.elements.push(Element::new(
        "node",
        Geometry {
            x: 100.,
            y: 100.,
            width: 120.,
            height: 80.,
        },
        ElementKind::Rectangle,
    ));
    scene.elements.push(Element::new(
        "label",
        Geometry {
            x: 110.,
            y: 110.,
            width: 70.,
            height: 25.,
        },
        ElementKind::Text(Text {
            text: "long label for wrapping".into(),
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
    scene.elements.push(Element::new(
        "arrow",
        Geometry {
            x: 220.,
            y: 140.,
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
    scene
}

#[gpui::test]
fn text_recovery_and_commit_materialize_the_same_draft(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for (bound, value) in [
        (false, "new text"),
        (true, "wrapped 中文 😀 text\nsecond line"),
        (true, ""),
    ] {
        editor.update_in(visual, |e, window, cx| {
            let mut original = graph();
            for (i, element) in original.elements.iter_mut().enumerate() {
                element.metadata.index = Some(format!("a{i}"));
            }
            e.document = Document::new(original.clone());
            if bound {
                e.start_bound_text(original.elements[0].clone(), [140., 140.], cx);
            } else {
                e.start_text(None, [500., 200.], cx);
            }
            let edit = e.text.as_mut().unwrap();
            let ElementKind::Text(text) = &mut edit.element.kind else {
                unreachable!()
            };
            text.text = value.into();
            let recovered = e.recovery_snapshot(window).unwrap().contents.unwrap();
            assert_eq!(e.document.scene(), &original);
            assert!(e.text.is_some());
            e.finish_text(window, cx);
            assert!(e.text.is_none(), "{:?}", e.error);
            let mut committed = e.document.scene().clone();
            // History advances metadata only at commit, not during recovery.
            for (element, draft) in committed.elements.iter_mut().zip(&recovered.elements) {
                element.metadata = draft.metadata.clone();
            }
            assert_eq!(committed, *recovered);
            assert!(
                committed
                    .elements
                    .iter()
                    .all(|e| e.metadata.index.is_none())
            );
            assert!(drawing::validate(&committed, Limits::default()).is_ok());
        });
    }
}

#[gpui::test]
fn invalid_text_retains_draft_and_viewport_restore_uses_one_policy(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update_in(visual, |e, window, cx| {
        e.start_text(None, [0., 0.], cx);
        let ElementKind::Text(text) = &mut e.text.as_mut().unwrap().element.kind else {
            unreachable!()
        };
        text.text = "keep this draft".into();
        text.font_size = 513.;
        assert!(e.recovery_snapshot(window).is_err());
        e.finish_text(window, cx);
        assert!(e.text.is_some());
        assert!(e.document.scene().elements.is_empty());
        e.text = None;
        for viewport in [
            Viewport {
                zoom: 100.,
                offset: [10., 20.],
            },
            Viewport {
                zoom: -1.,
                offset: [-10., -20.],
            },
            Viewport {
                zoom: f64::NAN,
                offset: [10., 20.],
            },
            Viewport {
                zoom: 2.,
                offset: [f64::INFINITY, 20.],
            },
        ] {
            e.viewport = Viewport::default();
            e.restore_viewport(viewport);
            let expected = e.viewport;
            e.viewport = Viewport::default();
            let mut state = e.recovery_snapshot(window).unwrap();
            state.viewport = viewport;
            e.restore_recovery(state, cx);
            assert_eq!(e.viewport, expected);
        }
    });
}

#[gpui::test]
fn shape_creation_previews_one_element_at_its_commit_layer(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let mut original = graph();
    for id in ["back", "front"] {
        original.elements.push(frames::new(
            id.into(),
            Geometry {
                x: 500.,
                y: 300.,
                width: 160.,
                height: 140.,
            },
        ));
    }
    let mut cover = original.elements[0].clone();
    cover.id = "cover".into();
    original.elements.push(cover);
    editor.update(visual, |e, _| e.document = Document::new(original.clone()));
    let start = point(px(492.), px(312.));
    let end = start + point(px(160.), px(100.));
    for tool in ["r", "d", "o"] {
        visual.simulate_keystrokes(tool);
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        let (expected, created_id) = editor.update_in(visual, |e, window, _| {
            assert!(e.preview.is_none(), "creation must not materialize a scene");
            assert!(!e.document.can_undo() && e.is_dirty());
            assert_eq!(
                *e.recovery_snapshot(window).unwrap().contents.unwrap(),
                original
            );
            let (index, draft) = e.box_preview(e.document.scene()).unwrap();
            assert_eq!(draft.frame_id(), Some("front"));
            assert_eq!(original.elements[index].id, "front");
            let mut expected = original.clone();
            expected.elements.insert(index, draft.clone());
            let created_id = draft.id.clone();
            // Compare with the full reconciliation rule for overlapping frames.
            let mut reference = original.clone();
            let mut unplaced = draft;
            unplaced.attributes.frame_id = None;
            reference.elements.push(unplaced);
            frames::reconcile(&original, &mut reference);
            assert_eq!(expected, reference);
            (expected, created_id)
        });
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        editor.read_with(visual, |e, _| {
            assert_eq!(e.document.scene(), &expected);
            assert_eq!(e.selected, HashSet::from([created_id]));
            assert!(e.gesture.is_none());
        });
        visual.simulate_keystrokes("ctrl-z");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.document.scene(), &original);
            assert!(!e.document.can_undo() && !e.is_dirty());
        });
    }
}

#[gpui::test]
fn shape_creation_cancels_and_uses_final_release_position(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let start = point(px(480.), px(300.));
    let end = start + point(px(100.), px(65.));
    visual.simulate_keystrokes("r");
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        start + point(px(1.), px(0.)),
        MouseButton::Left,
        Default::default(),
    );
    editor.read_with(visual, |e, _| {
        assert!(e.box_preview(e.document.scene()).is_none() && !e.is_dirty());
    });
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.document.scene().elements.is_empty());
        assert!(!e.document.can_undo() && !e.is_dirty());
    });
    visual.simulate_keystrokes("r");
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    let id = editor.read_with(visual, |e, _| {
        e.box_preview(e.document.scene()).unwrap().1.id
    });
    visual.simulate_mouse_up(
        end + point(px(20.), px(0.)),
        MouseButton::Left,
        gpui::Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    editor.read_with(visual, |e, _| {
        let shape = &e.document.scene().elements[0];
        assert_eq!(shape.id, id);
        assert_eq!((shape.geometry.width, shape.geometry.height), (120., 120.));
    });
}

#[gpui::test]
fn drag_previews_finish_relationships_before_commit(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for resize in [false, true] {
        editor.update_in(visual, |e, window, cx| {
            let mut original = graph();
            crate::render::layout_labels(
                &mut original,
                &HashSet::from(["node".into()]),
                false,
                window,
            );
            relations::sync(&mut original);
            e.document = Document::new(original.clone());
            e.selected = relations::selection(&original, &HashSet::from(["node".into()]));
            let bounds = e.selection_bounds().unwrap();
            let start = [bounds.x + bounds.width, bounds.y + bounds.height];
            e.gesture = Some(if resize {
                Gesture::Resize {
                    start,
                    frame: e.selection_frame().unwrap(),
                    handle: crate::selection::ResizeHandle::SouthEast,
                }
            } else {
                Gesture::moving(start)
            });
            for delta in [[20., 10.], [50., 30.], [-10., -10.]] {
                let position = e
                    .viewport
                    .to_screen([start[0] + delta[0], start[1] + delta[1]], e.bounds);
                e.mouse_move(
                    &MouseMoveEvent {
                        position,
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                let preview = e.scene().clone();
                assert_eq!(e.document.scene(), &original);
                assert_ne!(preview.elements[0].geometry, original.elements[0].geometry);
                assert_ne!(preview.elements[2].geometry, original.elements[2].geometry);
                let mut synchronized = preview.clone();
                relations::sync(&mut synchronized);
                assert_eq!(
                    preview, synchronized,
                    "preview must already have positioned its labels/arrows"
                );
                drawing::validate(&preview, Limits::default()).unwrap();
            }
            let preview = e.scene().clone();
            e.mouse_up(&Default::default(), window, cx);
            for (saved, preview) in e.document.scene().elements.iter().zip(&preview.elements) {
                assert_eq!(saved.geometry, preview.geometry);
                assert_eq!(saved.kind, preview.kind);
            }
            e.history(false, cx);
            assert_eq!(e.document.scene(), &original);
            assert!(!e.document.can_undo(), "one drag is one transaction");
        });
    }
}

#[gpui::test]
fn popup_targets_and_slider_previews_end_with_their_sessions(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update_in(visual, |e, window, cx| {
        e.document = Document::new(graph());
        e.selected = HashSet::from(["node".into()]);
        e.opacity_bounds = gpui::Bounds::new(point(px(0.), px(0.)), size(px(100.), px(20.)));
        let original = e.document.scene().clone();
        for cancel in ["escape", "tool", "save", "popup"] {
            e.begin_opacity(px(30.), window, cx);
            assert_eq!(e.opacity.as_ref().unwrap().value, 30);
            assert!(e.preview.is_none(), "slider owns its preview");
            assert_eq!(
                e.recovery_snapshot(window)
                    .unwrap()
                    .contents
                    .unwrap()
                    .as_ref(),
                &original
            );
            match cancel {
                "escape" => e.cancel_gesture(),
                "tool" => e.change_tool(crate::interaction::Tool::Ellipse, window, cx),
                "save" => {
                    // Saving is blocked here, but must still cancel its pending gesture.
                    e.path_locked = true;
                    e.save(false, window, cx);
                    e.path_locked = false;
                }
                _ => {
                    e.open_color(Property::Stroke, window, cx);
                    e.clear_popup(cx);
                }
            }
            assert!(e.opacity.is_none());
            assert_eq!(e.scene(), &original);
            assert_eq!(e.style.opacity, 100.);
            e.selected = HashSet::from(["node".into()]);
        }
        e.open_color(Property::Stroke, window, cx);
        assert!(e.color_property().is_some());
        e.clear_popup(cx);
        e.selected = HashSet::from(["arrow".into()]);
        assert_eq!(e.property_targets(Property::Stroke), e.selected);
        e.apply_property(Change::Stroke("#e03131".into()), window, cx);
        assert_eq!(e.document.scene().elements[0].style.stroke_color, "#1e1e1e");

        e.selected.clear();
        e.tool = crate::interaction::Tool::Rectangle;
        e.begin_opacity(px(60.), window, cx);
        assert!(
            e.opacity.as_ref().unwrap().preview.is_none(),
            "defaults need no scene clone"
        );
        e.finish_opacity(cx);
        assert_eq!(e.style.opacity, 60.);
    });
}

#[gpui::test]
fn losing_focus_drops_slider_session_without_changing_saved_content(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    let other_focus = visual.update(|_, cx| cx.focus_handle());
    editor.update_in(visual, |e, window, cx| {
        e.document = Document::new(graph());
        e.selected = HashSet::from(["node".into()]);
        e.opacity_bounds = gpui::Bounds::new(point(px(0.), px(0.)), size(px(100.), px(20.)));
        e.begin_opacity(px(30.), window, cx);
    });
    visual.run_until_parked();
    assert!(editor.read_with(visual, |e, _| e.opacity.is_some()));
    visual.update(|window, cx| window.focus(&other_focus, cx));
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert!(e.opacity.is_none());
        assert_eq!(e.scene(), &graph());
        assert!(!e.is_dirty());
        assert_eq!(e.style.opacity, 100.);
    });
}
