use super::*;
use crate::interaction::Tool;

#[gpui::test]
fn freehand_background_defaults_preview_selection_and_history(cx: &mut TestAppContext) {
    use crate::properties::{Change, Property};
    use drawing::{FillStyle, freehand, geometry};
    let (editor, visual) = open(cx);
    visual.simulate_keystrokes("p");
    editor.update_in(visual, |e, window, cx| {
        e.apply_property(Change::Fill("#a5d8ff".into()), window, cx);
        e.apply_property(Change::FillStyle(FillStyle::Solid), window, cx);
        assert!(!e.is_dirty());
    });
    let start = drawing_origin(visual) + point(px(200.), px(220.));
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    for delta in [[100., 0.], [100., 100.], [0., 100.], [0., 5.]] {
        visual.simulate_mouse_move(
            start + point(px(delta[0]), px(delta[1])),
            MouseButton::Left,
            Default::default(),
        );
    }
    editor.read_with(visual, |e, _| {
        assert!(e.document.scene().elements.is_empty());
        let stroke = &e.preview.as_ref().unwrap().elements[0];
        assert!(freehand::is_loop(stroke));
        assert_eq!(stroke.style.background_color, "#a5d8ff");
        assert!(Property::Fill.supports(&stroke.kind));
        assert!(Property::FillStyle.supports(&stroke.kind));
        assert!(!Property::Polygon.supports(&stroke.kind));
    });
    visual.simulate_mouse_up(
        start + point(px(0.), px(5.)),
        MouseButton::Left,
        Default::default(),
    );
    visual.simulate_keystrokes("v");
    visual.simulate_click(start + point(px(50.), px(50.)), Default::default());
    let original = editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.selected.len(), 1);
        e.scene().elements[0].kind.clone()
    });
    editor.update_in(visual, |e, window, cx| {
        e.apply_property(Change::Fill("transparent".into()), window, cx);
        let stroke = &e.scene().elements[0];
        assert_eq!(stroke.kind, original);
        assert!(!geometry::hit(
            stroke,
            [stroke.geometry.x + 50., stroke.geometry.y + 50.],
            0.
        ));
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements[0].style.background_color, "#a5d8ff");
        assert_eq!(e.scene().elements[0].kind, original);
    });
    visual.simulate_keystrokes("ctrl-z");
    assert!(editor.read_with(visual, |e, _| e.scene().elements.is_empty()));
}

#[gpui::test]
fn freehand_samples_release_point_and_commits_one_undo_per_stroke(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-tool-freedraw");
    let start = drawing_origin(visual) + point(px(200.), px(220.));
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    for delta in [point(px(30.), px(-40.)), point(px(60.), px(20.))] {
        visual.simulate_mouse_move(start + delta, MouseButton::Left, Default::default());
    }
    editor.read_with(visual, |e, _| {
        assert!(e.document.scene().elements.is_empty());
        assert!(e.preview.is_some());
    });
    let end = start + point(px(90.), px(30.));
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.tool, Tool::FreeDraw);
        let ElementKind::FreeDraw(stroke) = &e.scene().elements[0].kind else {
            panic!()
        };
        assert_eq!(stroke.points.len(), 4);
        assert_eq!(stroke.points.last(), Some(&[90., 30.]));
        let bytes = drawing::excalidraw::encode(e.scene(), Limits::default()).unwrap();
        assert_eq!(
            *e.scene(),
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap()
        );
    });
    visual.simulate_click(end + point(px(60.), px(0.)), Default::default());
    assert_eq!(editor.read_with(visual, |e, _| e.scene().elements.len()), 2);
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().elements.len()), 1);
    visual.simulate_keystrokes("ctrl-z");
    assert!(editor.read_with(visual, |e, _| e.scene().elements.is_empty()));
    visual.simulate_keystrokes("ctrl-shift-z");
    assert_eq!(editor.read_with(visual, |e, _| e.scene().elements.len()), 1);
}

#[gpui::test]
fn freehand_cancel_select_move_and_delete(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.simulate_keystrokes("7");
    let start = drawing_origin(visual) + point(px(200.), px(220.));
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        start + point(px(40.), px(0.)),
        MouseButton::Left,
        Default::default(),
    );
    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_up(start, MouseButton::Left, Default::default());
    assert!(editor.read_with(visual, |e, _| e.scene().elements.is_empty()));
    visual.simulate_keystrokes("p");
    drag(visual, start, start + point(px(-80.), px(-50.)));
    visual.simulate_keystrokes("v");
    visual.simulate_click(start, Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.selected.len(), 1);
        let bounds = drawing::geometry::unrotated_bounds(&e.scene().elements[0]);
        assert_eq!(e.selection_frame().unwrap().bounds, bounds);
    });
    let before = editor.read_with(visual, |e, _| e.scene().elements[0].geometry.x);
    visual.simulate_keystrokes("right");
    assert_eq!(
        editor.read_with(visual, |e, _| e.scene().elements[0].geometry.x),
        before + 1.
    );
    visual.simulate_keystrokes("delete");
    assert!(editor.read_with(visual, |e, _| e.scene().elements.is_empty()));
}
