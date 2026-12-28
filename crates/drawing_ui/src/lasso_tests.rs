use super::{button, drag, open};
use crate::{DrawingEditor, Gesture, Tool};
use drawing::{Document, Element, ElementKind, Geometry, Scene};
use gpui::{
    CursorStyle, Entity, KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, TestAppContext, VisualTestContext, point, px,
};
use std::collections::HashSet;

fn open_lasso(cx: &mut TestAppContext) -> (Entity<DrawingEditor>, &mut VisualTestContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        let shape = |id, x| {
            Element::new(
                id,
                Geometry {
                    x,
                    y: 300.,
                    width: 80.,
                    height: 60.,
                },
                ElementKind::Rectangle,
            )
        };
        e.document = Document::new(Scene {
            elements: vec![shape("a", 400.), shape("b", 600.)],
            ..Default::default()
        });
        e.set_selection(HashSet::from(["b".into()]));
        cx.notify();
    });
    visual.run_until_parked();
    button(visual, "drawing-more-tools");
    button(visual, "drawing-tool-lasso");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.tool, Tool::Lasso);
        assert!(e.selected.is_empty());
        assert!(e.gesture.is_none());
    });
    (editor, visual)
}

fn around(e: &DrawingEditor, x: f64) -> [Point<Pixels>; 4] {
    [
        [x - 30., 270.],
        [x + 110., 270.],
        [x + 110., 390.],
        [x - 30., 390.],
    ]
    .map(|p| e.viewport.to_screen(p, e.bounds))
}

#[gpui::test]
fn lasso_repeats_with_or_without_lock_and_tracks_shift_and_alt(cx: &mut TestAppContext) {
    let (editor, visual) = open_lasso(cx);
    assert_eq!(Tool::Lasso.shortcut(), None);
    assert_eq!(Tool::from_shortcut("", false), None);
    assert!(visual.debug_bounds("drawing-properties").is_none());
    let [a, b] = editor.read_with(visual, |e, _| {
        let a = around(e, 400.);
        assert_eq!(e.canvas_cursor(a[0]), CursorStyle::Crosshair);
        [a, around(e, 600.)]
    });
    let left = MouseButton::Left;
    let plain = Modifiers::default();
    let shift = Modifiers {
        shift: true,
        ..plain
    };
    let alt = Modifiers { alt: true, ..plain };
    for locked in [false, true] {
        if locked {
            visual.simulate_keystrokes("q");
        }
        visual.simulate_mouse_down(a[0], left, plain);
        visual.simulate_mouse_move(a[1], left, alt);
        visual.simulate_mouse_move(a[2], left, plain);
        visual.simulate_mouse_up(a[3], left, plain);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.selected, HashSet::from(["a".into()]));
            assert_eq!(e.tool, Tool::Lasso);
            assert_eq!(e.tool_locked, locked);
            assert!(e.gesture.is_none());
        });
        visual.simulate_mouse_down(b[0], left, shift);
        for p in &b[1..] {
            visual.simulate_mouse_move(*p, left, shift);
        }
        let both = HashSet::from(["a".into(), "b".into()]);
        editor.read_with(visual, |e, _| assert_eq!(e.selected, both));
        visual.simulate_mouse_move(b[3], left, plain);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.selected, HashSet::from(["b".into()]));
        });
        visual.simulate_mouse_up(b[3], left, shift);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.selected, both);
            assert_eq!(e.tool, Tool::Lasso);
            assert_eq!(e.tool_locked, locked);
            assert!(!e.is_dirty() && !e.document.can_undo());
        });
    }
    visual.simulate_keystrokes("v");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.tool, Tool::Select);
        assert_eq!(e.selected.len(), 2);
    });
}

#[gpui::test]
fn lasso_drags_selection_and_copies_but_command_alt_forces_reselection(cx: &mut TestAppContext) {
    let (editor, visual) = open_lasso(cx);
    let center = editor.update(visual, |e, cx| {
        e.set_selection(HashSet::from(["a".into()]));
        cx.notify();
        e.viewport.to_screen([440., 330.], e.bounds)
    });
    let left = MouseButton::Left;
    let alt = Modifiers {
        alt: true,
        ..Default::default()
    };
    let ctrl_alt = Modifiers {
        control: true,
        ..alt
    };
    let cmd_alt = Modifiers {
        platform: true,
        ..alt
    };
    for mods in [ctrl_alt, cmd_alt] {
        let corner = center + point(px(46.), px(36.));
        visual.simulate_mouse_down(corner, left, mods);
        editor.read_with(visual, |e, _| {
            assert!(matches!(e.gesture, Some(Gesture::Resize { .. })))
        });
        visual.simulate_mouse_up(corner, left, mods);
        visual.simulate_mouse_down(center, left, mods);
        editor.read_with(visual, |e, _| {
            assert!(matches!(e.gesture, Some(Gesture::Lasso { .. })));
            assert!(e.selected.is_empty());
        });
        visual.simulate_keystrokes("escape");
        visual.simulate_mouse_up(center, left, mods);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.tool, Tool::Select);
            assert_eq!(e.selected, HashSet::from(["a".into()]));
            assert!(!e.document.can_undo());
        });
        button(visual, "drawing-more-tools");
        button(visual, "drawing-tool-lasso");
        editor.update(visual, |e, cx| {
            e.set_selection(HashSet::from(["a".into()]));
            cx.notify();
        });
    }
    let moved = center + point(px(20.), px(0.));
    drag(visual, center, moved);
    let copied = moved + point(px(0.), px(100.));
    visual.simulate_mouse_down(moved, left, alt);
    visual.simulate_mouse_move(copied, left, alt);
    visual.simulate_mouse_up(copied, left, alt);
    editor.read_with(visual, |e, _| {
        let scene = e.document.scene();
        assert_eq!(scene.elements[0].geometry.x, 420.);
        assert_eq!(scene.elements.len(), 3);
        assert_eq!(scene.elements[2].geometry.y, 400.);
        assert!(e.selected.contains(&scene.elements[2].id));
        assert_eq!(e.tool, Tool::Lasso);
    });
    // The empty gap inside a shared selection is also a drag target.
    visual.simulate_keystrokes("ctrl-a");
    let gap = center + point(px(100.), px(0.));
    drag(visual, gap, gap + point(px(10.), px(0.)));
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements[0].geometry.x, 430.);
        assert_eq!(e.document.scene().elements[1].geometry.x, 610.);
    });
}

#[gpui::test]
fn lasso_starts_on_an_unselected_element_and_focus_loss_restores_selection(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open_lasso(cx);
    visual.update(|window, _| window.activate_window());
    let other = visual.update(|_, cx| cx.focus_handle());
    let [start, top, right, end] = editor.update(visual, |e, cx| {
        e.set_selection(HashSet::from(["b".into()]));
        cx.notify();
        // Start on a's stroke, not on empty canvas.
        [[400., 300.], [510., 300.], [510., 390.], [400., 390.]]
            .map(|p| e.viewport.to_screen(p, e.bounds))
    });
    visual.run_until_parked();
    let left = MouseButton::Left;
    visual.simulate_mouse_down(start, left, Modifiers::default());
    for p in [top, right, end] {
        visual.simulate_mouse_move(p, left, Modifiers::default());
    }
    editor.read_with(visual, |e, _| {
        assert!(matches!(e.gesture, Some(Gesture::Lasso { .. })));
        assert_eq!(e.selected, HashSet::from(["a".into()]));
        assert!(e.preview.is_none());
    });
    visual.update(|window, cx| window.focus(&other, cx));
    visual.run_until_parked();
    visual.simulate_mouse_up(end, left, Modifiers::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.selected, HashSet::from(["b".into()]));
        assert!(e.gesture.is_none());
        assert!(!e.is_dirty());
    });
}

#[gpui::test]
fn lasso_release_and_cancellation_isolate_in_flight_work(cx: &mut TestAppContext) {
    let (editor, visual) = open_lasso(cx);
    for interrupt in ["escape", "v", "pan", "restart", "finish"] {
        editor.update_in(visual, |e, window, cx| {
            e.change_tool(Tool::Lasso, window, cx);
            e.set_selection(HashSet::from(["b".into()]));
            let [start, top, right, end] = around(e, 400.);
            let down = |position, button| MouseDownEvent {
                position,
                button,
                ..Default::default()
            };
            let up = |position, button| MouseUpEvent {
                position,
                button,
                ..Default::default()
            };
            let left = MouseButton::Left;
            let middle = MouseButton::Middle;
            e.mouse_down(&down(start, left), window, cx);
            for position in [top, right] {
                e.mouse_move(
                    &MouseMoveEvent {
                        position,
                        ..Default::default()
                    },
                    window,
                    cx,
                );
            }
            e.mouse_up(&up(right, middle), window, cx);
            if interrupt == "pan" {
                e.mouse_down(&down(right, middle), window, cx);
                assert!(matches!(e.gesture, Some(Gesture::Pan { .. })));
                e.mouse_up(&up(right, middle), window, cx);
                return;
            }
            // No executor turn: a preview still owns the worker at release.
            e.mouse_up(&up(end, left), window, cx);
            e.mouse_up(&up(top, left), window, cx);
            e.mouse_move(
                &MouseMoveEvent {
                    position: start,
                    ..Default::default()
                },
                window,
                cx,
            );
            let Some(Gesture::Lasso { work, points, .. }) = &e.gesture else {
                panic!()
            };
            assert!(work.is_finished());
            assert_eq!(points.len(), 4);
            assert!(e.selected.is_empty());
            match interrupt {
                "escape" | "v" => e.key_down(
                    &KeyDownEvent {
                        keystroke: Keystroke::parse(interrupt).unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    },
                    window,
                    cx,
                ),
                "restart" => {
                    e.mouse_down(&down(start, left), window, cx);
                    e.mouse_up(&up(start, left), window, cx);
                }
                _ => {}
            }
        });
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            let expected = match interrupt {
                "finish" => HashSet::from(["a".into()]),
                "restart" => HashSet::new(),
                _ => HashSet::from(["b".into()]),
            };
            assert_eq!(e.selected, expected, "{interrupt}");
            assert!(e.gesture.is_none() && e.preview.is_none());
            assert!(!e.is_dirty() && !e.document.can_undo());
        });
    }
}
