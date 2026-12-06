use super::*;
use crate::{Document, Gesture};
use gpui::{IntoElement, Modifiers, MouseMoveEvent, ScrollDelta, ScrollWheelEvent, Styled};
use std::sync::Arc;

fn draw_frame(editor: &Entity<DrawingEditor>, visual: &mut VisualTestContext) {
    // Invalidate the entity so the assertions exercise a redraw, not a cached view.
    editor.update(visual, |_, cx| cx.notify());
    visual.draw(point(px(0.), px(0.)), size(px(1200.), px(900.)), |_, _| {
        editor.clone().into_any_element()
    });
}

#[gpui::test]
fn viewport_and_preview_keep_the_scene_snapshot_and_save_point(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let scene = drawing::excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap();
    editor.update(visual, |e, _| e.document = Document::new(scene));
    let snapshot = editor.read_with(visual, |e, _| e.document.snapshot());
    let preview = crate::PreviewSource::new(snapshot.scene.clone(), None).preview();
    for i in 1..=20 {
        editor.update_in(visual, |e, window, cx| {
            let origin = e.bounds.center();
            e.gesture = Some(Gesture::Pan {
                start: origin,
                offset: e.viewport.offset,
            });
            e.mouse_move(
                &MouseMoveEvent {
                    position: origin + point(px(1.), px(1.)),
                    ..Default::default()
                },
                window,
                cx,
            );
            e.cancel_gesture();
            e.viewport
                .zoom_at(origin, e.bounds, if i % 2 == 0 { 1.25 } else { 0.8 });
        });
        draw_frame(&editor, visual);
        visual.draw(point(px(0.), px(0.)), size(px(600.), px(400.)), |_, _| {
            let preview = preview.clone();
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| preview.paint(bounds, window, cx),
            )
            .size_full()
            .into_any_element()
        });
        editor.read_with(visual, |e, _| {
            assert!(Arc::ptr_eq(&snapshot.scene, &e.document.snapshot().scene));
            assert_eq!(snapshot.state, e.document.snapshot().state);
            assert!(!e.is_dirty());
            assert!(!e.document.can_undo());
            assert!(e.preview.is_none());
        });
    }
}

#[gpui::test]
fn ctrl_scroll_zoom_follows_native_scroll_direction(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let position = drawing_origin(visual) + point(px(100.), px(140.));
    // GPUI reports content movement. With natural scrolling, the trackpad
    // moves content in the same direction as the fingers.
    for (input, delta, zooms_in) in [
        ("wheel up", ScrollDelta::Lines(point(0., 1.)), true),
        ("wheel down", ScrollDelta::Lines(point(0., -1.)), false),
        (
            "swipe up",
            ScrollDelta::Pixels(point(px(0.), px(-12.))),
            false,
        ),
        (
            "swipe down",
            ScrollDelta::Pixels(point(px(0.), px(12.))),
            true,
        ),
    ] {
        let (before, anchor) = editor.read_with(visual, |e, _| {
            (e.viewport.zoom, e.viewport.to_scene(position, e.bounds))
        });
        visual.simulate_event(ScrollWheelEvent {
            position,
            delta,
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            ..Default::default()
        });
        editor.read_with(visual, |e, _| {
            let after = e.viewport.zoom;
            let direction = if zooms_in { "in" } else { "out" };
            assert!(
                if zooms_in {
                    after > before
                } else {
                    after < before
                },
                "{input} should zoom {direction}: {before} -> {after}"
            );
            assert_eq!(e.viewport.to_screen(anchor, e.bounds), position, "{input}");
        });
    }
}

#[gpui::test]
fn shifted_number_viewport_shortcuts_accept_platform_symbols(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let scene = drawing::excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap();
    editor.update(visual, |e, _| e.document = Document::new(scene));
    for key in ["shift-1", "shift-!", "!"] {
        editor.update(visual, |e, _| e.viewport.zoom = 8.);
        visual.simulate_keystrokes(key);
        assert!(editor.read_with(visual, |e, _| e.viewport.zoom < 8.));
    }
    for key in ["shift-2", "shift-@", "@"] {
        editor.update(visual, |e, _| {
            e.selected = [e.scene().elements[0].id.clone()].into();
            e.viewport.zoom = 0.1;
        });
        visual.simulate_keystrokes(key);
        assert!(editor.read_with(visual, |e, _| e.viewport.zoom > 0.1));
    }
    for key in ["shift-0", "shift-)", ")"] {
        editor.update(visual, |e, _| e.viewport.zoom = 2.);
        visual.simulate_keystrokes(key);
        assert_eq!(editor.read_with(visual, |e, _| e.viewport.zoom), 1.);
    }
    editor.read_with(visual, |e, _| {
        assert!(!e.is_dirty());
        assert!(!e.document.can_undo());
    });
}
