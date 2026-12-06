use super::*;
use crate::{
    Document,
    interaction::Tool,
    properties::{Change, Value},
};
use drawing::{Element, Geometry, Scene, Text, TextAlign, VerticalAlign};

fn scene(kind: Option<ElementKind>) -> Scene {
    let mut elements = Vec::new();
    let container_id = kind.as_ref().map(|_| "node".into());
    if let Some(kind) = kind {
        elements.push(Element::new(
            "node",
            Geometry {
                x: 420.,
                y: 220.,
                width: 240.,
                height: 160.,
            },
            kind,
        ));
    }
    elements.push(Element::new(
        "label",
        Geometry {
            x: 450.,
            y: 250.,
            width: 80.,
            height: 25.,
        },
        ElementKind::Text(Text {
            text: "Text".into(),
            font_family: Default::default(),
            font_size: 20.,
            align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            label_position: None,
            container_id,
            wrapped_text: None,
            options: Default::default(),
        }),
    ));
    Scene {
        elements,
        ..Default::default()
    }
}

#[gpui::test]
fn alignment_controls_keep_all_text_kinds_editing_and_commit_styles(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    for kind in [
        None,
        Some(ElementKind::Rectangle),
        Some(ElementKind::Ellipse),
        Some(ElementKind::Diamond),
        Some(ElementKind::sticky_note(160.)),
        Some(ElementKind::Arrow {
            points: vec![[0., 0.], [240., 160.]],
            heads: Default::default(),
            start_binding: None,
            end_binding: None,
            elbow: None,
        }),
    ] {
        let vertical = kind
            .as_ref()
            .is_some_and(|kind| !matches!(kind, ElementKind::Arrow { .. }));
        editor.update_in(visual, |e, window, cx| {
            let mut scene = scene(kind);
            crate::render::layout_labels(&mut scene, &["label".into()].into(), false, window);
            drawing::relations::sync(&mut scene);
            let label = scene.elements.last().unwrap().clone();
            e.document = Document::new(scene);
            e.tool = Tool::Select;
            e.start_text(Some(label), [450., 250.], cx);
            e.text.as_mut().unwrap().anchor = 1;
            e.text.as_mut().unwrap().cursor = 3;
        });
        visual.run_until_parked();
        let group = visual.debug_bounds("drawing-text-alignment").unwrap();
        assert!(group.contains(&visual.debug_bounds("drawing-align-right").unwrap().center()));
        button(visual, "drawing-align-right");
        if vertical {
            assert!(
                group.contains(
                    &visual
                        .debug_bounds("drawing-vertical-bottom")
                        .unwrap()
                        .center()
                )
            );
            button(visual, "drawing-vertical-bottom");
        } else {
            assert!(visual.debug_bounds("drawing-vertical-bottom").is_none());
        }
        editor.read_with(visual, |e, _| {
            let edit = e
                .text
                .as_ref()
                .expect("alignment must retain the editing session");
            assert_eq!((edit.anchor, edit.cursor), (1, 3));
            assert!(edit.changed(e.document.scene()));
            assert_eq!(e.properties().align, Value::Common(TextAlign::Right));
            assert!(
                !e.document.can_undo(),
                "draft changes must not commit early"
            );
        });
        editor.update_in(visual, |e, window, _| {
            let recovered = e.recovery_snapshot(window).unwrap().contents.unwrap();
            let ElementKind::Text(text) = &recovered.elements.last().unwrap().kind else {
                panic!()
            };
            assert_eq!(text.align, TextAlign::Right);
            if vertical {
                assert_eq!(text.vertical_align, VerticalAlign::Bottom);
            }
        });
        visual.simulate_keystrokes("ctrl-z ctrl-shift-z");
        visual.simulate_input("X");
        editor.read_with(visual, |e, _| {
            let ElementKind::Text(text) = &e.text.as_ref().unwrap().element.kind else {
                panic!()
            };
            assert_eq!(text.text, "TXt");
            assert_eq!(text.align, TextAlign::Right);
        });
        visual.simulate_keystrokes("escape");
        editor.read_with(visual, |e, _| {
            assert!(e.text.is_none());
            let ElementKind::Text(text) = &e.scene().elements.last().unwrap().kind else {
                panic!()
            };
            assert_eq!(text.align, TextAlign::Right);
            if vertical {
                assert_eq!(text.vertical_align, VerticalAlign::Bottom);
            }
        });
        visual.simulate_keystrokes("ctrl-z");
        editor.read_with(visual, |e, _| {
            let ElementKind::Text(text) = &e.scene().elements.last().unwrap().kind else {
                panic!()
            };
            assert_eq!(text.text, "Text");
            assert_eq!(text.align, TextAlign::Left);
        });
    }
}

#[gpui::test]
fn compact_text_panel_keeps_empty_draft_and_typing_focus(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.simulate_resize(size(px(800.), px(700.)));
    editor.update_in(visual, |e, window, cx| {
        e.start_text(None, [400., 200.], cx);
        e.open_section(crate::chrome::Popup::Text, window, cx);
    });
    visual.run_until_parked();
    button(visual, "drawing-align-center");
    editor.read_with(visual, |e, _| assert!(e.text.is_some()));
    visual.simulate_input("continue");
    editor.update_in(visual, |e, window, cx| {
        assert!(e.focus.is_focused(window));
        e.apply_property(Change::Align(TextAlign::Right), window, cx);
        e.dismiss_popup(window, cx);
        e.finish_text(window, cx);
    });
    editor.read_with(visual, |e, _| {
        let ElementKind::Text(text) = &e.scene().elements[0].kind else {
            panic!()
        };
        assert_eq!(text.text, "continue");
        assert_eq!(text.align, TextAlign::Right);
    });
}

#[gpui::test]
fn font_size_only_edit_preserves_selection_and_commits_once(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update_in(visual, |e, window, cx| {
        let mut scene = scene(None);
        crate::render::layout_labels(&mut scene, &["label".into()].into(), false, window);
        let label = scene.elements[0].clone();
        e.document = Document::new(scene);
        e.start_text(Some(label), [450., 250.], cx);
        let edit = e.text.as_mut().unwrap();
        edit.anchor = 1;
        edit.cursor = 3;
    });
    visual.run_until_parked();
    button(visual, "drawing-font-36");
    editor.read_with(visual, |e, _| {
        let edit = e.text.as_ref().unwrap();
        assert_eq!((edit.anchor, edit.cursor), (1, 3));
        assert_eq!(e.properties().font_size, Value::Common(36.));
        assert!(e.is_dirty());
        assert!(!e.document.can_undo());
    });
    visual.simulate_keystrokes("ctrl-enter");
    editor.read_with(visual, |e, _| {
        assert!(e.text.is_none());
        assert!(matches!(&e.scene().elements[0].kind, ElementKind::Text(t)
                if t.text == "Text" && t.font_size == 36.));
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.properties().font_size, Value::Common(20.));
        assert!(!e.document.can_undo());
    });
}
