use super::*;
use crate::{Document, Gesture, Tool, eraser, pointer::Stroke};
use drawing::{Element, Geometry, Scene, relations};
use gpui::Modifiers;
use std::{collections::HashSet, sync::Arc, time::Duration};

fn square(id: &str, x: f64) -> Element {
    Element::new(
        id,
        Geometry {
            x,
            y: 200.,
            width: 80.,
            height: 80.,
        },
        ElementKind::Rectangle,
    )
}

fn pending(e: &DrawingEditor) -> &relations::Selection {
    let Some(Gesture::Pointer(Stroke::Eraser { pending, .. })) = &e.gesture else {
        panic!("expected an eraser gesture")
    };
    pending
}

#[gpui::test]
#[ignore = "manual eraser collision timing"]
fn time_sparse_eraser(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        let scene = Scene {
            elements: (0..4096)
                .map(|i| square(&i.to_string(), 100. * i as f64))
                .collect(),
            ..Default::default()
        };
        e.document = Document::new(scene);
        e.tool = Tool::Eraser;
        let mut timings = Vec::new();
        for _ in 0..11 {
            let start = std::time::Instant::now();
            e.begin_pointer_stroke([-10., 240.], cx);
            for step in 1..=128 {
                e.update_pointer_stroke([step as f64 * 9. - 10., 240.], false, cx);
            }
            timings.push(start.elapsed());
            assert_eq!(pending(e).len(), 12);
            e.cancel_gesture();
        }
        timings.sort();
        eprintln!(
            "eraser: 4096 rectangles, median per 128 moves {:?}",
            timings[5]
        );
    });
}

#[gpui::test]
fn sweep_previews_group_alt_restores_and_release_commits_once(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let mut scene = Scene {
        elements: vec![square("a", 300.), square("b", 450.), square("c", 680.)],
        ..Default::default()
    };
    scene.elements[1].group_ids = vec!["outer".into()];
    scene.elements[2].group_ids = vec!["inner".into(), "outer".into()];
    let at = |x: f32| point(px(x + 32.), px(272.));
    editor.update(visual, |e, _| e.document = Document::new(scene.clone()));
    visual.simulate_keystrokes("e");
    visual.simulate_mouse_down(at(280.), MouseButton::Left, Default::default());
    visual.simulate_mouse_move(at(560.), MouseButton::Left, Default::default());
    editor.update_in(visual, |e, window, _| {
        assert_eq!(pending(e).len(), 3);
        assert_eq!(e.scene(), &scene);
        assert!(e.preview.is_none() && !e.is_dirty() && !e.document.can_undo());
        let recovery = e.recovery_snapshot(window).unwrap();
        assert_eq!(recovery.contents.as_deref(), Some(&scene));
        assert!(!recovery.dirty);
    });
    let alt = Modifiers {
        alt: true,
        ..Default::default()
    };
    visual.simulate_mouse_move(at(420.), MouseButton::Left, alt);
    editor.read_with(visual, |e, _| {
        assert_eq!(pending(e), &HashSet::from(["a".into()]))
    });
    visual.simulate_mouse_up(at(420.), MouseButton::Left, alt);
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.tool, Tool::Eraser);
        assert_eq!(e.scene().elements, scene.elements[1..]);
        assert!(e.is_dirty());
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene(), &scene);
        assert!(!e.is_dirty() && !e.document.can_undo());
    });
    // A fully restored swipe must not clear the redo branch.
    visual.simulate_mouse_down(at(280.), MouseButton::Left, Default::default());
    visual.simulate_mouse_move(at(340.), MouseButton::Left, Default::default());
    visual.simulate_mouse_up(at(290.), MouseButton::Left, alt);
    visual.simulate_keystrokes("ctrl-shift-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements, scene.elements[1..])
    });
}

#[gpui::test]
fn eraser_click_covers_layers_but_not_distant_group_peers(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let mut scene = Scene {
        elements: vec![square("a", 300.), square("b", 300.), square("c", 680.)],
        ..Default::default()
    };
    scene.elements[1].group_ids = vec!["g".into()];
    scene.elements[2].group_ids = vec!["g".into()];
    editor.update(visual, |e, _| e.document = Document::new(scene));
    button(visual, "drawing-tool-eraser");
    visual.simulate_click(point(px(372.), px(272.)), Default::default());
    assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
    visual.simulate_click(point(px(332.), px(272.)), Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements.len(), 1);
        assert_eq!(e.scene().elements[0].id, "c");
    });
}

#[gpui::test]
fn eraser_frame_preview_cascades_and_detaches_arrows_in_one_undo(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let mut scene = transactions::graph();
    for e in &mut scene.elements[..2] {
        e.attributes.frame_id = Some("frame".into());
    }
    scene.elements.push(drawing::frames::new(
        "frame".into(),
        Geometry {
            x: 70.,
            y: 80.,
            width: 170.,
            height: 160.,
        },
    ));
    editor.update(visual, |e, _| e.document = Document::new(scene.clone()));
    visual.simulate_keystrokes("0");
    let end = point(px(116.), px(242.));
    visual.simulate_mouse_down(
        point(px(86.), px(242.)),
        MouseButton::Left,
        Default::default(),
    );
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    visual.run_until_parked();
    visual.update(|window, _| {
        // Assert on actual GPUI paint output, not only the pending ids.
        let faded = crate::render::color("#bbb", 20.);
        assert!(
            window
                .painted_quads()
                .iter()
                .any(|q| q.border_color == faded)
        );
    });
    editor.read_with(visual, |e, _| {
        for element in &scene.elements {
            assert_eq!(
                relations::pending_erasure(element, pending(e)),
                element.id != "arrow"
            );
        }
    });
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.scene().elements.len(), 1);
        assert!(matches!(
            e.scene().elements[0].kind,
            ElementKind::Arrow {
                start_binding: None,
                ..
            }
        ));
        drawing::excalidraw::encode(e.scene(), Limits::default()).unwrap();
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| assert_eq!(e.scene(), &scene));
    // Only down and up: cross the bound label entirely inside the hollow node.
    visual.simulate_mouse_down(
        point(px(151.), px(170.)),
        MouseButton::Left,
        Default::default(),
    );
    visual.simulate_mouse_up(
        point(px(201.), px(170.)),
        MouseButton::Left,
        Default::default(),
    );
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements.len(), 2);
        assert!(e.scene().elements.iter().any(Element::is_frame));
    });
}

#[gpui::test]
fn interrupted_eraser_and_laser_never_save_or_commit_stale_releases(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let scene = Scene {
        elements: vec![square("node", 300.)],
        ..Default::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tools.excalidraw");
    drawing::persistence::save(&scene, &path, Limits::default()).unwrap();
    editor.update(visual, |e, _| {
        e.path = Some(path.clone());
        e.external.baseline = Some(Arc::new(std::fs::read(&path).unwrap()));
        e.document = Document::new(scene.clone());
    });
    let end = point(px(440.), px(272.));
    for (start, cancel, expected) in [
        ("p e", "escape", Tool::FreeDraw),
        ("0", "k", Tool::Laser),
        ("k", "escape", Tool::Select),
        ("e", "ctrl-s", Tool::Eraser),
        ("k", "ctrl-s", Tool::Laser),
    ] {
        visual.simulate_keystrokes(start);
        visual.simulate_mouse_down(
            point(px(300.), px(272.)),
            MouseButton::Left,
            Default::default(),
        );
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        visual.simulate_keystrokes(cancel);
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            assert!(e.error.is_none(), "{:?}", e.error);
            assert_eq!(e.tool, expected);
            assert!(e.gesture.is_none() && e.fading_lasers.is_empty());
            assert_eq!(e.scene(), &scene);
            assert!(!e.is_dirty() && !e.document.can_undo());
        });
    }
    assert_eq!(
        drawing::persistence::read(&path, Limits::default()).unwrap(),
        scene
    );
}

#[gpui::test]
fn laser_uses_separate_expiring_strokes_without_a_draft(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let start = point(px(420.), px(270.));
    let end = point(px(620.), px(320.));
    let snapshot = editor.read_with(visual, |e, _| e.document.snapshot());
    button(visual, "drawing-more-tools");
    button(visual, "drawing-tool-laser");
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    editor.update_in(visual, |e, window, _| {
        assert!(matches!(
            e.gesture,
            Some(Gesture::Pointer(Stroke::Laser(_)))
        ));
        assert!(e.preview.is_none() && !e.is_dirty());
        let recovery = e.recovery_snapshot(window).unwrap();
        assert!(Arc::ptr_eq(
            &snapshot.scene,
            recovery.contents.as_ref().unwrap()
        ));
    });
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    let advance = |visual: &mut VisualTestContext, ms| {
        visual.executor().advance_clock(Duration::from_millis(ms));
        visual.update(|window, cx| {
            assert!(window.simulate_next_frame(cx) > 0);
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    };
    advance(visual, 600);
    visual.simulate_click(start, Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.tool, Tool::Laser);
        assert_eq!(e.fading_lasers.len(), 2);
    });
    advance(visual, 401);
    assert_eq!(editor.read_with(visual, |e, _| e.fading_lasers.len()), 1);
    advance(visual, 600);
    visual.update(|window, cx| assert_eq!(window.simulate_next_frame(cx), 0));
    editor.read_with(visual, |e, _| {
        assert!(e.fading_lasers.is_empty() && e.gesture.is_none());
        assert!(Arc::ptr_eq(&snapshot.scene, &e.document.snapshot().scene));
        assert!(!e.is_dirty() && !e.document.can_undo());
    });
}

#[gpui::test]
fn pointer_cursors_follow_the_hotspot_and_blur_cancels_pending_work(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    let start = point(px(300.), px(272.));
    let end = point(px(420.), px(272.));
    let other = visual.update(|_, cx| cx.focus_handle());
    editor.update(visual, |e, _| {
        e.document = Document::new(Scene {
            elements: vec![square("node", 300.)],
            ..Default::default()
        });
    });
    for (shortcut, diameter) in [("k", 6.), ("e", 10.)] {
        visual.simulate_keystrokes(shortcut);
        visual.simulate_mouse_move(start, None, Default::default());
        visual.run_until_parked();
        visual.update(|window, _| {
            let scale = window.scale_factor();
            assert!(window.painted_quads().iter().any(|q| {
                q.bounds.center() == start.scale(scale)
                    && q.bounds.size.width == px(diameter).scale(scale)
            }));
        });
        if shortcut == "k" {
            visual.simulate_click(start, Default::default());
        }
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        visual.update(|window, cx| window.focus(&other, cx));
        visual.run_until_parked();
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        editor.update_in(visual, |e, window, cx| {
            assert!(e.gesture.is_none() && e.fading_lasers.is_empty());
            assert!(!e.is_dirty());
            window.focus(&e.focus, cx);
        });
    }
}

#[gpui::test]
fn releasing_beyond_the_canvas_only_erases_visible_content(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, _| {
        e.document = Document::new(Scene {
            elements: vec![square("visible", 500.), square("outside", 660.)],
            ..Default::default()
        });
        e.viewport.zoom = 2.;
    });
    visual.simulate_keystrokes("e");
    visual.simulate_mouse_down(
        point(px(900.), px(512.)),
        MouseButton::Left,
        Default::default(),
    );
    visual.simulate_mouse_up(
        point(px(1600.), px(512.)),
        MouseButton::Left,
        Default::default(),
    );
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements.len(), 1);
        assert_eq!(e.scene().elements[0].id, "outside");
    });
}

#[test]
fn cached_sweep_tracks_view_changes_and_offscreen_group_members() {
    let mut scene = Scene {
        elements: vec![square("a", 20.), square("b", 600.), square("c", 620.)],
        ..Default::default()
    };
    scene.elements[0].group_ids.push("g".into());
    scene.elements[1].group_ids.push("g".into());
    let view = Geometry {
        x: 0.,
        y: 0.,
        width: 200.,
        height: 400.,
    };
    let mut sweep = eraser::Sweep::new(Arc::new(scene), view.clone(), 1.);
    let mut ids = HashSet::new();
    sweep.apply(&mut ids, [0., 240.], [750., 240.], false);
    assert_eq!(ids, HashSet::from(["a".into(), "b".into()]));
    sweep.apply(&mut ids, [0., 240.], [200., 240.], true);
    assert!(ids.is_empty());
    sweep.update_view(Geometry { x: 550., ..view }, 2.);
    sweep.apply(&mut ids, [610., 240.], [640., 240.], false);
    assert_eq!(ids, HashSet::from(["c".into()]));
}

#[gpui::test]
fn scene_replacement_during_erasure_cannot_delete_reused_ids(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        e.document = Document::new(Scene {
            elements: vec![square("a", 20.)],
            ..Default::default()
        });
        e.tool = Tool::Eraser;
        e.begin_pointer_stroke([0., 240.], cx);
        e.update_pointer_stroke([100., 240.], false, cx);
        assert!(pending(e).contains("a"));
        e.document = Document::new(Scene {
            elements: vec![square("a", 500.)],
            ..Default::default()
        });
    });
    visual.simulate_mouse_up(
        point(px(132.), px(272.)),
        MouseButton::Left,
        Default::default(),
    );
    editor.read_with(visual, |e, _| {
        assert!(e.gesture.is_none());
        assert_eq!(e.scene().elements.len(), 1);
        assert!(!e.is_dirty());
    });
}

#[test]
fn sweep_hits_real_outlines_not_boxes_and_respects_clipping_and_locks() {
    let mut shape = square("shape", 300.);
    shape.kind = ElementKind::Diamond;
    shape.style.background_color = "#a5d8ff".into();
    let mut locked = square("locked", 300.);
    locked.attributes.locked = true;
    let mut clipped = square("clipped", 300.);
    clipped.attributes.frame_id = Some("frame".into());
    let scene = Scene {
        elements: vec![
            shape,
            locked,
            clipped,
            drawing::frames::new(
                "frame".into(),
                Geometry {
                    x: 360.,
                    y: 190.,
                    width: 80.,
                    height: 100.,
                },
            ),
            drawing::freehand::element("pen".into(), &[[310., 310.], [380., 310.]]),
        ],
        ..Default::default()
    };
    let visible = Geometry {
        x: 0.,
        y: 0.,
        width: 900.,
        height: 900.,
    };
    let sweep = eraser::Sweep::new(Arc::new(scene), visible, 1.);
    let hits = |a, b| {
        let mut ids = HashSet::new();
        sweep.apply(&mut ids, a, b, false);
        ids
    };
    assert!(hits([295., 205.], [308., 205.]).is_empty());
    assert_eq!(
        hits([330., 240.], [340., 240.]),
        HashSet::from(["shape".into()])
    );
    assert_eq!(
        hits([345., 295.], [345., 350.]),
        HashSet::from(["pen".into()])
    );
}
