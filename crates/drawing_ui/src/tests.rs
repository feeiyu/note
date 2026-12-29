use super::{DrawingEditor, ElementKind, Limits};
use gpui::{
    Entity, EntityInputHandler, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
    point, px, size,
};
use std::path::Path;

#[path = "alignment_tests.rs"]
mod alignment;
#[path = "binding_tests.rs"]
mod binding;
#[path = "chrome_tests.rs"]
mod chrome;
#[path = "color_tools_tests.rs"]
mod color_tools;
#[path = "draw_to_shape_tests.rs"]
mod draw_to_shape;
#[path = "embeddable_tests.rs"]
mod embeddable;
#[path = "flowchart_tests.rs"]
mod flowchart;
#[path = "footer_tests.rs"]
mod footer;
#[path = "frame_tests.rs"]
mod frames;
#[path = "freehand_tests.rs"]
mod freehand;
#[path = "image_tests.rs"]
mod images;
#[path = "lasso_tests.rs"]
mod lasso;
#[path = "obsidian_tests.rs"]
mod obsidian;
#[path = "parity_tests.rs"]
mod parity;
#[path = "path_tests.rs"]
mod paths;
#[path = "pointer_tests.rs"]
mod pointer;
#[path = "property_tests.rs"]
mod properties;
#[path = "recovery_tests.rs"]
mod recovery;
#[path = "selection_tests.rs"]
mod selection;
#[path = "sticky_note_tests.rs"]
mod sticky_note;
#[path = "transaction_tests.rs"]
mod transactions;
#[path = "viewport_tests.rs"]
mod viewport;

fn open(cx: &mut TestAppContext) -> (Entity<DrawingEditor>, &mut VisualTestContext) {
    cx.update(theme::init);
    let (editor, visual) = cx.add_window_view(|window, cx| {
        let editor = DrawingEditor::new(None, window, cx);
        window.focus(&editor.focus, cx);
        editor
    });
    visual.simulate_resize(size(px(1200.), px(900.)));
    visual.run_until_parked();
    (editor, visual)
}

fn drag(visual: &mut VisualTestContext, start: Point<Pixels>, end: Point<Pixels>) {
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    visual.run_until_parked();
}

// Leave the floating left property card clear in scene-interaction fixtures.
fn drawing_origin(visual: &mut VisualTestContext) -> Point<Pixels> {
    visual.debug_bounds("drawing-surface").unwrap().origin + point(px(220.), px(0.))
}

#[gpui::test]
fn text_baseline_matches_official_metrics_independent_of_fallback_and_zoom(
    cx: &mut TestAppContext,
) {
    let (_, visual) = open(cx);
    visual.update(|window, _| {
        for (family, height, offset) in [
            (drawing::FontFamily::Helvetica, 1.25, 1106. / 4096.),
            (drawing::FontFamily::Cascadia, 1.2, 1420. / 4096.),
            (drawing::FontFamily::Excalifont, 1.25, 512. / 2000.),
        ] {
            for size in [16., 20., 32.] {
                for zoom in [0.5, 1., 2.] {
                    let font_size = px(size * zoom);
                    let line_height = font_size * height;
                    let expected = line_height / 2. + font_size * offset;
                    assert_eq!(
                        super::render::text_baseline(family, font_size, line_height),
                        expected
                    );
                    for value in ["Client → Worker", "中文架构", "Note 架构", ""] {
                        let shaped = super::render::shape(
                            value,
                            family,
                            size * zoom,
                            gpui::rgb(0).into(),
                            window,
                        );
                        let line_box = point(px(100.), px(50.));
                        let paint = super::render::text_paint_origin(
                            &shaped,
                            family,
                            line_box,
                            line_height,
                        );
                        let baseline = paint.y
                            + (line_height - shaped.ascent - shaped.descent) / 2.
                            + shaped.ascent;
                        assert!((f32::from(baseline - line_box.y - expected)).abs() < 1e-4);
                        assert_eq!(paint.x, line_box.x);
                    }
                }
            }
        }
    });
}

#[gpui::test]
fn text_baseline_adjustment_does_not_move_editing_line_boxes_or_ime_coordinates(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    let position = drawing_origin(visual) + point(px(150.), px(180.));
    visual.simulate_keystrokes("t");
    visual.simulate_click(position, Default::default());
    visual.simulate_input("Client\n中文架构\nNote 架构");
    visual.run_until_parked();
    editor.update_in(visual, |e, window, cx| {
        let mut bounds = Vec::new();
        for index in [0, 7, 12] {
            bounds.push(
                e.bounds_for_range(index..index, e.bounds, window, cx)
                    .unwrap(),
            );
        }
        assert_eq!(bounds[0].origin.y, position.y);
        assert_eq!(
            bounds[1].origin.y - bounds[0].origin.y,
            bounds[0].size.height
        );
        assert_eq!(
            bounds[2].origin.y - bounds[1].origin.y,
            bounds[0].size.height
        );
        for (index, rect) in [0, 7, 12].into_iter().zip(bounds) {
            assert_eq!(
                e.character_index_for_point(
                    rect.origin + point(px(0.), rect.size.height / 2.),
                    window,
                    cx,
                ),
                Some(index)
            );
        }
    });
    visual.simulate_keystrokes("ctrl-enter");
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        let text = &e.document.scene().elements[0];
        assert_eq!(text.geometry.height, 75.);
    });
}

#[gpui::test]
fn floating_tools_are_ordered_centered_and_do_not_punch_through(cx: &mut TestAppContext) {
    use super::interaction::Tool;
    let (editor, visual) = open(cx);
    let surface = visual.debug_bounds("drawing-surface").unwrap();
    let toolbar = visual.debug_bounds("drawing-tools").unwrap();
    assert_eq!(toolbar.top() - surface.top(), px(16.));
    assert_eq!(toolbar.size.height, px(44.));
    assert!((f32::from(toolbar.center().x - surface.center().x)).abs() < 1.);
    let mut previous = visual.debug_bounds("drawing-tool-lock").unwrap();
    for (tool, selector) in Tool::ALL.into_iter().zip([
        "drawing-tool-hand",
        "drawing-tool-select",
        "drawing-tool-rectangle",
        "drawing-tool-diamond",
        "drawing-tool-ellipse",
        "drawing-tool-arrow",
        "drawing-tool-line",
        "drawing-tool-freedraw",
        "drawing-tool-text",
        "drawing-tool-stickynote",
        "drawing-tool-eraser",
    ]) {
        let bounds = visual.debug_bounds(selector).unwrap();
        assert_eq!(bounds.size, size(px(36.), px(36.)));
        assert!(bounds.left() > previous.right());
        visual.simulate_click(bounds.center(), Default::default());
        editor.read_with(visual, |e, _| {
            assert_eq!(e.tool, tool);
            assert!(e.gesture.is_none());
            assert!(e.preview.is_none());
            assert!(e.text.is_none());
            assert!(e.document.scene().elements.is_empty());
            assert!(!e.is_dirty());
        });
        previous = bounds;
    }
    visual.simulate_keystrokes("t");
    // Padding and the divider are also opaque to input, even with Text active.
    for p in [
        toolbar.origin + point(px(2.), px(2.)),
        toolbar.origin + point(px(46.), px(20.)),
    ] {
        drag(visual, p, p + point(px(1.), px(1.)));
        editor.read_with(visual, |e, _| {
            assert!(e.text.is_none());
            assert!(e.gesture.is_none());
            assert!(e.document.scene().elements.is_empty());
        });
    }
    // The transparent area beside the card must still accept canvas input.
    visual.simulate_click(
        surface.origin + point(px(100.), px(35.)),
        Default::default(),
    );
    assert!(editor.read_with(visual, |e, _| e.text.is_some()));
}

#[gpui::test]
fn toolbar_blocks_pan_and_wheel_and_space_pan_is_temporary(cx: &mut TestAppContext) {
    use super::interaction::Tool;
    use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, ScrollDelta, ScrollEvent};
    let (editor, visual) = open(cx);
    let card = visual.debug_bounds("drawing-tools").unwrap();
    let point_on_card = card.origin + point(px(2.), px(2.));
    let before = editor.read_with(visual, |e, _| e.viewport);
    visual.simulate_mouse_down(point_on_card, MouseButton::Middle, Default::default());
    visual.simulate_mouse_move(
        point_on_card + point(px(20.), px(0.)),
        MouseButton::Middle,
        Default::default(),
    );
    visual.simulate_mouse_up(point_on_card, MouseButton::Middle, Default::default());
    visual.simulate_event(ScrollEvent {
        position: point_on_card,
        delta: ScrollDelta::Pixels(point(px(0.), px(60.))),
        ..Default::default()
    });
    editor.read_with(visual, |e, _| {
        assert_eq!(e.viewport.offset, before.offset);
        assert_eq!(e.viewport.zoom, before.zoom);
        assert!(e.gesture.is_none());
    });
    visual.simulate_keystrokes("r");
    visual.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse("space").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    let origin = drawing_origin(visual);
    drag(
        visual,
        origin + point(px(100.), px(140.)),
        origin + point(px(120.), px(170.)),
    );
    visual.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("space").unwrap(),
    });
    editor.read_with(visual, |e, _| {
        assert_eq!(
            e.viewport.offset,
            [before.offset[0] + 20., before.offset[1] + 30.]
        );
        assert_eq!(e.tool, Tool::Rectangle);
        assert!(!e.space_pan);
        assert!(e.document.scene().elements.is_empty());
        assert!(!e.is_dirty());
    });
}

#[gpui::test]
fn toolbar_lock_preserves_creation_tools_without_entering_document_history(
    cx: &mut TestAppContext,
) {
    use super::interaction::Tool;
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [240., 180.]);
    assert_eq!(editor.read_with(visual, |e, _| e.tool), Tool::Select);
    let original = editor.read_with(visual, |e, _| e.document.scene().clone());
    editor.update(visual, |e, _| e.document.mark_saved(&e.document.snapshot()));
    button(visual, "drawing-tool-lock");
    editor.read_with(visual, |e, _| {
        assert!(e.tool_locked);
        assert!(!e.is_dirty());
    });
    draw(visual, "ellipse", [320., 100.], [460., 180.]);
    editor.read_with(visual, |e, _| {
        assert_eq!(e.tool, Tool::Ellipse);
        assert_eq!(e.selected.len(), 1);
        assert!(e.tool_locked);
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &original);
        assert!(!e.is_dirty());
        assert!(e.tool_locked);
    });
    visual.simulate_keystrokes("q");
    assert!(!editor.read_with(visual, |e, _| e.tool_locked));
    draw(visual, "ellipse", [320., 100.], [460., 180.]);
    assert_eq!(editor.read_with(visual, |e, _| e.tool), Tool::Select);
}

#[gpui::test]
fn narrow_toolbar_scrolls_without_moving_canvas_and_focus_loss_releases_pan(
    cx: &mut TestAppContext,
) {
    use gpui::{KeyDownEvent, Keystroke, ScrollDelta, ScrollEvent};
    let (editor, visual) = open(cx);
    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    visual.simulate_resize(size(px(300.), px(900.)));
    visual.run_until_parked();
    let surface = visual.debug_bounds("drawing-surface").unwrap();
    let card = visual.debug_bounds("drawing-tools").unwrap();
    assert!(card.left() >= surface.left() && card.right() <= surface.right());
    let before = visual.debug_bounds("drawing-tool-text").unwrap();
    let offset = editor.read_with(visual, |e, _| e.viewport.offset);
    visual.simulate_event(ScrollEvent {
        position: card.center(),
        delta: ScrollDelta::Pixels(point(px(-250.), px(0.))),
        ..Default::default()
    });
    visual.run_until_parked();
    let after = visual.debug_bounds("drawing-tool-text").unwrap();
    assert!(
        after.left() < before.left(),
        "overflowing tools must be reachable"
    );
    assert!(after.right() <= card.right());
    assert_eq!(editor.read_with(visual, |e, _| e.viewport.offset), offset);
    visual.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse("space").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    assert!(editor.read_with(visual, |e, _| e.space_pan));
    visual.update(|window, cx| window.blur(cx));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.run_until_parked();
    assert!(!editor.read_with(visual, |e, _| e.space_pan));
}

#[gpui::test]
fn tooltips_appear_on_hover_without_changing_the_document(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let button = visual.debug_bounds("drawing-tool-ellipse").unwrap();
    visual.simulate_mouse_move(button.center(), None, Default::default());
    visual.run_until_parked();
    visual
        .executor()
        .advance_clock(std::time::Duration::from_secs(2));
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    assert!(visual.debug_bounds("drawing-tool-tooltip").is_some());
    assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
}

#[gpui::test]
fn tool_shortcuts_share_registry_and_respect_modifiers_and_text(cx: &mut TestAppContext) {
    use super::interaction::Tool;
    let (editor, visual) = open(cx);
    visual.simulate_keystrokes("n");
    assert_eq!(editor.read_with(visual, |e, _| e.tool), Tool::StickyNote);
    visual.simulate_keystrokes("v s");
    assert_eq!(editor.read_with(visual, |e, _| e.tool), Tool::Select);
    visual.simulate_keystrokes("9");
    assert!(visual.did_prompt_for_paths());
    visual.simulate_path_prompt_response(|_| None);
    visual.run_until_parked();
    for tool in Tool::ALL {
        let Some((letter, number)) = tool.shortcut() else {
            assert!(matches!(tool, Tool::Embeddable | Tool::Lasso));
            continue;
        };
        for key in std::iter::once(letter).chain(number) {
            visual.simulate_keystrokes("v");
            visual.simulate_keystrokes(key);
            assert_eq!(editor.read_with(visual, |e, _| e.tool), tool);
        }
    }
    visual.simulate_keystrokes("o e 0 alt-r ctrl-h shift-d");
    assert_eq!(editor.read_with(visual, |e, _| e.tool), Tool::Ellipse);
    visual.simulate_keystrokes("q t");
    let origin = drawing_origin(visual);
    visual.simulate_click(origin + point(px(100.), px(100.)), Default::default());
    visual.simulate_input("qorh1234568");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.tool, Tool::Text);
        assert!(e.tool_locked);
    });
    visual.simulate_keystrokes("ctrl-enter");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.tool, Tool::Text);
        let ElementKind::Text(t) = &e.document.scene().elements[0].kind else {
            panic!()
        };
        assert_eq!(t.text, "qorh1234568");
    });
    // Changing tool must submit the text before switching, without clearing it.
    visual.simulate_click(origin + point(px(300.), px(200.)), Default::default());
    visual.simulate_input("second");
    button(visual, "drawing-tool-rectangle");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.tool, Tool::Rectangle);
        assert!(e.text.is_none());
        assert_eq!(e.document.scene().elements.len(), 2);
    });
    visual.simulate_keystrokes("escape");
    assert_eq!(editor.read_with(visual, |e, _| e.tool), Tool::Select);
}

#[gpui::test]
fn disabled_tools_do_not_change_state_or_create_elements(cx: &mut TestAppContext) {
    use super::interaction::Tool;
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        e.load_failed = true;
        cx.notify();
    });
    visual.run_until_parked();
    button(visual, "drawing-tool-rectangle");
    button(visual, "drawing-tool-lock");
    visual.simulate_keystrokes("q o");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.tool, Tool::Select);
        assert!(!e.tool_locked);
        assert!(e.document.scene().elements.is_empty());
        assert!(!e.is_dirty());
    });
}

fn draw(visual: &mut VisualTestContext, tool: &str, from: [f32; 2], to: [f32; 2]) {
    let selector = match tool {
        "rectangle" => "drawing-tool-rectangle",
        "ellipse" => "drawing-tool-ellipse",
        "diamond" => "drawing-tool-diamond",
        "line" => "drawing-tool-line",
        "arrow" => "drawing-tool-arrow",
        _ => panic!("unknown tool"),
    };
    let button = visual.debug_bounds(selector).unwrap().center();
    visual.simulate_click(button, Default::default());
    let origin = drawing_origin(visual);
    drag(
        visual,
        origin + point(px(from[0]), px(from[1])),
        origin + point(px(to[0]), px(to[1])),
    );
}

#[gpui::test]
fn locked_units_survive_pointer_and_select_all_edits(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let mut scene = drawing::Scene::default();
    for i in 0..3 {
        let mut e = drawing::Element::new(
            format!("shape-{i}"),
            drawing::Geometry {
                x: 300. + i as f64 * 150.,
                y: 200.,
                width: 100.,
                height: 100.,
            },
            ElementKind::Rectangle,
        );
        e.attributes.locked = i == 0;
        if i < 2 {
            e.group_ids.push("group".into());
        }
        scene.elements.push(e);
    }
    editor.update(visual, |e, cx| {
        e.document = drawing::Document::new(scene);
        assert!(e.selection_hit([300., 200.], true).is_none());
        assert!(e.selection_hit([450., 200.], true).is_none());
        cx.notify();
    });
    visual.simulate_keystrokes("ctrl-a delete");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements.len(), 2);
        assert!(e.scene().elements[0].attributes.locked);
        assert_eq!(e.scene().elements[1].id, "shape-1");
    });
}

#[gpui::test]
fn six_native_tools_save_and_reopen(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("native.excalidraw");
    let (editor, visual) = open(cx);
    for (tool, a, b) in [
        ("rectangle", [100., 100.], [240., 180.]),
        ("ellipse", [320., 100.], [460., 180.]),
        ("diamond", [540., 100.], [680., 180.]),
        ("line", [100., 300.], [240., 350.]),
        ("arrow", [320., 300.], [460., 350.]),
    ] {
        draw(visual, tool, a, b);
    }
    let tool = visual.debug_bounds("drawing-tool-text").unwrap().center();
    visual.simulate_click(tool, Default::default());
    let origin = drawing_origin(visual);
    visual.simulate_click(origin + point(px(540.), px(300.)), Default::default());
    visual.simulate_input("Note 原生画图");
    visual.simulate_keystrokes("enter");
    visual.simulate_input("Client → Worker");
    visual.simulate_keystrokes("ctrl-enter");
    editor.read_with(visual, |editor, _| {
        assert_eq!(editor.document.scene().elements.len(), 6);
        assert!(editor.is_dirty());
        assert!(editor.error.is_none(), "{:?}", editor.error);
    });
    // Exercise the actual Save action and platform path picker.
    visual.simulate_keystrokes("ctrl-s");
    visual.simulate_new_path_selection(|_| Some(path.clone()));
    visual.run_until_parked();
    let scene = drawing::persistence::read(&path, Limits::default()).unwrap();
    assert_eq!(scene.elements.len(), 6);
    editor.read_with(visual, |editor, _| {
        assert!(!editor.is_dirty());
        assert_eq!(editor.document.scene(), &scene);
    });
    let (reopened, other) =
        visual.add_window_view(|window, cx| DrawingEditor::new(Some(path), window, cx));
    other.run_until_parked();
    reopened.read_with(other, |editor, _| {
        assert_eq!(editor.document.scene(), &scene);
        assert!(!editor.is_dirty());
    });
}

#[gpui::test]
fn gestures_cancel_and_commit_once_and_saved_state_survives_undo(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [240., 180.]);
    let original = editor.read_with(visual, |e, _| e.document.scene().clone());
    editor.update(visual, |e, _| e.document.mark_saved(&e.document.snapshot()));
    let origin = drawing_origin(visual);
    // A hollow rectangle is selected by its edge.
    let start = origin + point(px(100.), px(140.));
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        start + point(px(20.), px(10.)),
        MouseButton::Left,
        Default::default(),
    );
    visual.simulate_mouse_move(
        start + point(px(40.), px(20.)),
        MouseButton::Left,
        Default::default(),
    );
    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_up(start, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &original);
        assert!(!e.is_dirty());
    });
    drag(visual, start, start + point(px(40.), px(20.)));
    assert!(editor.read_with(visual, |e, _| e.is_dirty()));
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &original);
        assert!(!e.is_dirty());
    });
    visual.simulate_keystrokes("ctrl-shift-z ctrl-a ctrl-c ctrl-v");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements.len(), 2);
        assert_ne!(
            e.document.scene().elements[0].id,
            e.document.scene().elements[1].id
        );
    });
    visual.simulate_keystrokes("delete ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().elements.len()),
        2
    );
}

#[gpui::test]
fn resize_and_marquee_preserve_linear_signs_and_history(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [240., 180.]);
    let origin = drawing_origin(visual);
    drag(
        visual,
        origin + point(px(240.), px(180.)),
        origin + point(px(300.), px(220.)),
    );
    editor.read_with(visual, |e, _| {
        let g = &e.document.scene().elements[0].geometry;
        assert_eq!((g.width, g.height), (200., 120.));
    });
    draw(visual, "arrow", [500., 300.], [400., 200.]);
    drag(
        visual,
        origin + point(px(400.), px(200.)),
        origin + point(px(350.), px(220.)),
    );
    visual.simulate_keystrokes("escape");
    drag(
        visual,
        origin + point(px(60.), px(60.)),
        origin + point(px(600.), px(400.)),
    );
    assert_eq!(editor.read_with(visual, |e, _| e.selected.len()), 2);
    visual.simulate_keystrokes("right");
    editor.read_with(visual, |e, _| {
        assert!(matches!(
            &e.document.scene().elements[1].kind,
            ElementKind::Arrow {
                points,
                ..
            } if points == &[[0., 0.], [-150., -80.]]
        ));
    });
}

#[gpui::test]
fn ime_multiline_selection_escape_commit_and_text_undo(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| e.start_text(None, [100., 100.], cx));
    visual.run_until_parked();
    visual.simulate_input("a🦀z");
    editor.update_in(visual, |e, window, cx| {
        let edit = e.text.as_mut().unwrap();
        edit.anchor = 1;
        edit.cursor = 5; // UTF-8 crab
        for value in ["n", "ni", "你"] {
            e.replace_and_mark_text_in_range(None, value, None, window, cx);
        }
        e.replace_text_in_range(None, "你", window, cx);
        assert_eq!(
            e.text_for_range(0..99, &mut None, window, cx).unwrap(),
            "a你z"
        );
        let selection = e.selected_text_range(false, window, cx).unwrap();
        assert_eq!(selection.range, 2..2);
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.update_in(visual, |e, window, cx| {
        assert_eq!(
            e.text_for_range(0..99, &mut None, window, cx).unwrap(),
            "a🦀z"
        );
    });
    visual.simulate_keystrokes("ctrl-y ctrl-a");
    visual.simulate_input("中文\nsecond line");
    visual.simulate_keystrokes("ctrl-enter");
    editor.read_with(visual, |e, _| {
        let ElementKind::Text(text) = &e.document.scene().elements[0].kind else {
            panic!()
        };
        assert_eq!(text.text, "中文\nsecond line");
    });
    visual.simulate_keystrokes("ctrl-z");
    assert!(editor.read_with(visual, |e, _| e.document.scene().elements.is_empty()));
    editor.update(visual, |e, cx| e.start_text(None, [20., 20.], cx));
    visual.run_until_parked();
    visual.simulate_input("keep this");
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |e, _| {
        assert!(e.text.is_none());
        let ElementKind::Text(text) = &e.document.scene().elements[0].kind else {
            panic!()
        };
        assert_eq!(text.text, "keep this");
    });
    visual.simulate_keystrokes("ctrl-z");
    assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
}

#[gpui::test]
fn save_failure_is_retryable_and_save_as_does_not_move_path_on_failure(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [200., 200.]);
    let missing = directory.path().join("missing").join("a.excalidraw");
    editor.update(visual, |e, cx| e.save_to(missing, cx));
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert!(e.is_dirty());
        assert!(e.path.is_none());
        assert!(e.error.is_some());
        assert!(e.editable());
    });
    let good = directory.path().join("a.excalidraw");
    editor.update(visual, |e, cx| e.save_to(good.clone(), cx));
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert!(!e.is_dirty());
        assert_eq!(e.path(), Some(good.as_path()));
    });
    // Save an immutable snapshot, then change the document before completion.
    editor.update(visual, |e, cx| {
        e.save_to(good, cx);
        let mut scene = e.document.scene().clone();
        scene.elements[0].geometry.x += 12.;
        e.commit(scene, cx);
    });
    visual.run_until_parked();
    assert!(editor.read_with(visual, |e, _| e.is_dirty()));
}

#[gpui::test]
fn save_as_alias_checks_the_original_disk_contents(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.excalidraw");
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| e.save_to(path.clone(), cx));
    visual.run_until_parked();
    draw(visual, "rectangle", [100., 100.], [200., 200.]);
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let alias = sub.join("..").join("drawing.excalidraw");
    std::fs::write(&path, "changed externally").unwrap();
    editor.update_in(visual, |e, window, cx| e.save(true, window, cx));
    visual.simulate_new_path_selection(|_| Some(alias));
    visual.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "changed externally"
    );
    editor.read_with(visual, |e, _| {
        assert_eq!(e.path(), Some(path.as_path()));
        assert!(e.is_dirty());
        assert!(e.error.is_some());
    });
}

#[gpui::test]
fn unsupported_file_cannot_be_edited_or_overwritten(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("bad.excalidraw");
    std::fs::write(
        &path,
        r#"{"type":"excalidraw","elements":[{"type":"freedraw"}]}"#,
    )
    .unwrap();
    let before = std::fs::read(&path).unwrap();
    let (editor, visual) =
        cx.add_window_view(|window, cx| DrawingEditor::new(Some(path.clone()), window, cx));
    visual.run_until_parked();
    editor.update_in(visual, |e, window, cx| {
        assert!(e.load_failed);
        assert!(!e.editable());
        e.save(false, window, cx);
    });
    visual.run_until_parked();
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[gpui::test]
fn style_controls_roundtrip_and_text_size_and_alignment_remain_editable(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [200., 180.]);
    for selector in ["drawing-stroke-3", "drawing-fill-1", "drawing-width-4"] {
        let p = visual.debug_bounds(selector).unwrap().center();
        visual.simulate_click(p, Default::default());
    }
    let slider = visual.debug_bounds("drawing-opacity").unwrap();
    visual.simulate_click(
        slider.origin + point(slider.size.width * 0.6, slider.size.height / 2.),
        Default::default(),
    );
    editor.read_with(visual, |e, _| {
        let style = &e.document.scene().elements[0].style;
        assert_eq!(style.stroke_color, "#1971c2");
        assert_eq!(style.background_color, "#ffc9c9");
        assert_eq!(style.stroke_width, 4.);
        assert_eq!(style.opacity, 60.);
        let bytes = drawing::excalidraw::encode(e.document.scene(), Limits::default()).unwrap();
        assert_eq!(
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
            *e.document.scene()
        );
    });
    editor.update(visual, |e, cx| e.start_text(None, [300., 100.], cx));
    visual.run_until_parked();
    visual.simulate_input("中文\nAlign me");
    visual.simulate_keystrokes("ctrl-enter");
    for selector in ["drawing-font-28", "drawing-align-center"] {
        let p = visual.debug_bounds(selector).unwrap().center();
        visual.simulate_click(p, Default::default());
    }
    editor.read_with(visual, |e, _| {
        let element = &e.document.scene().elements[1];
        let ElementKind::Text(text) = &element.kind else {
            panic!()
        };
        assert_eq!(text.font_size, 28.);
        assert_eq!(text.align, drawing::TextAlign::Center);
        assert_eq!(element.geometry.height, 70.);
        assert_eq!(e.document.scene().elements[0].style.opacity, 60.);
    });
}

fn button(visual: &mut VisualTestContext, selector: &'static str) {
    // Property groups can extend below the visible panel. Exercise the real
    // scroll container instead of clicking a clipped control's layout bounds.
    for _ in 0..4 {
        let target = visual.debug_bounds(selector).unwrap();
        let panel = visual.debug_bounds("drawing-properties");
        let Some(panel) =
            panel.filter(|panel| target.left() >= panel.left() && target.right() <= panel.right())
        else {
            break;
        };
        let delta = if target.bottom() > panel.bottom() {
            panel.bottom() - target.bottom() - px(12.)
        } else if target.top() < panel.top() {
            panel.top() - target.top() + px(12.)
        } else {
            break;
        };
        visual.simulate_event(gpui::ScrollEvent {
            position: panel.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), delta)),
            ..Default::default()
        });
        visual.run_until_parked();
    }
    let position = visual.debug_bounds(selector).unwrap().center();
    visual.simulate_click(position, Default::default());
    visual.run_until_parked();
}

fn label(visual: &mut VisualTestContext, point: [f32; 2], text: &str) {
    button(visual, "drawing-tool-text");
    let origin = drawing_origin(visual);
    visual.simulate_click(
        origin + gpui::point(px(point[0]), px(point[1])),
        Default::default(),
    );
    visual.simulate_input(text);
    visual.simulate_keystrokes("ctrl-enter");
    visual.run_until_parked();
}

#[gpui::test]
fn bound_graph_group_rotate_save_and_reopen(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [300., 100.], [480., 220.]);
    label(visual, [370., 160.], "Client 客户端");
    draw(visual, "ellipse", [700., 100.], [880., 220.]);
    label(visual, [780., 160.], "Worker 工作节点");
    draw(visual, "arrow", [480., 160.], [700., 160.]);
    draw(visual, "diamond", [500., 380.], [660., 500.]);
    let scene = editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.document.scene().elements.len(), 6);
        e.document.scene().clone()
    });
    let origin = drawing_origin(visual);
    visual.simulate_click(origin + point(px(300.), px(160.)), Default::default());
    visual.simulate_keystrokes("right");
    editor.read_with(visual, |e, _| {
        assert_eq!(
            e.document.scene().elements[0].geometry.x,
            scene.elements[0].geometry.x + 1.
        );
        assert_eq!(
            e.document.scene().elements[1].geometry.x,
            scene.elements[1].geometry.x + 1.
        );
        assert_eq!(
            e.document.scene().elements[4].geometry.x,
            scene.elements[4].geometry.x + 1.
        );
    });
    visual.simulate_click(
        origin + point(px(880.), px(160.)),
        gpui::Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    button(visual, "drawing-group");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.selected.len(), 4);
        assert!(e.error.is_none(), "{:?}", e.error);
    });
    let before_rotate = editor.read_with(visual, |e, _| e.document.scene().clone());
    visual.simulate_keystrokes("ctrl-r");
    editor.read_with(visual, |e, _| {
        assert!(
            e.document
                .scene()
                .elements
                .iter()
                .filter(|e| e.container_id().is_some())
                .all(|e| e.angle > 0.)
        );
        assert!(e.error.is_none(), "{:?}", e.error);
    });
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().clone()),
        before_rotate
    );
    visual.simulate_keystrokes("ctrl-shift-z");
    button(visual, "drawing-back");
    button(visual, "drawing-front");
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("graph.excalidraw");
    editor.update(visual, |e, cx| e.save_to(path.clone(), cx));
    visual.run_until_parked();
    let saved = drawing::persistence::read(&path, Limits::default()).unwrap();
    editor.read_with(visual, |e, _| {
        assert!(!e.is_dirty(), "{:?}", e.error);
        assert_eq!(e.document.scene(), &saved);
    });
    // Clicking one grouped shape selects the whole group and its owned labels.
    editor.update(visual, |e, _| e.selected.clear());
    let rectangle = saved
        .elements
        .iter()
        .find(|e| matches!(e.kind, ElementKind::Rectangle))
        .unwrap();
    // Use the midpoint of the lower edge, away from rounded corners and tools.
    let center = drawing::geometry::center(rectangle);
    let p = drawing::geometry::rotate_point(
        [center[0], rectangle.geometry.y + rectangle.geometry.height],
        center,
        rectangle.angle,
    );
    let p = editor.read_with(visual, |e, _| e.viewport.to_screen(p, e.bounds));
    visual.simulate_click(p, Default::default());
    assert_eq!(editor.read_with(visual, |e, _| e.selected.len()), 4);
    visual.simulate_keystrokes("ctrl-d");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements.len(), 10);
        drawing::validate(e.document.scene(), Limits::default()).unwrap();
    });
    visual.simulate_keystrokes("delete ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().elements.len()),
        10
    );
}

#[gpui::test]
fn bound_text_reflows_on_resize_and_escape_commit_is_undoable(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [300., 100.], [500., 200.]);
    label(
        visual,
        [350., 140.],
        "A long 中文 label that wraps inside its node",
    );
    let before = editor.read_with(visual, |e, _| e.document.scene().clone());
    let handle = editor.read_with(visual, |e, _| {
        let frame = e.selection_frame().unwrap();
        let (_, position) = frame
            .controls(e.viewport.zoom)
            .into_iter()
            .find(|(control, _)| {
                *control
                    == super::selection::Control::Resize(super::selection::ResizeHandle::SouthEast)
            })
            .unwrap();
        e.viewport.to_screen(position, e.bounds)
    });
    drag(visual, handle, handle + point(px(-80.), px(0.)));
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        let scene = e.document.scene();
        let ElementKind::Text(text) = &scene.elements[1].kind else {
            panic!()
        };
        assert!(text.wrapped_text.is_some());
        assert_eq!(text.text, "A long 中文 label that wraps inside its node");
        assert!(scene.elements[0].geometry.width < before.elements[0].geometry.width);
        assert!(scene.elements[0].geometry.height >= scene.elements[1].geometry.height + 10.);
    });
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().clone()),
        before
    );
    editor.update(visual, |e, cx| {
        let container = e.document.scene().elements[0].clone();
        e.start_bound_text(container, [350., 140.], cx);
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("committed replacement");
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |e, _| {
        assert!(e.text.is_none());
        let ElementKind::Text(text) = &e.document.scene().elements[1].kind else {
            panic!()
        };
        assert_eq!(text.text, "committed replacement");
    });
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().clone()),
        before
    );
}

#[gpui::test]
fn arrow_endpoints_bind_rebind_unbind_and_node_deletion_is_atomic(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [300., 100.], [480., 220.]);
    label(visual, [350., 150.], "node");
    draw(visual, "ellipse", [700., 100.], [880., 220.]);
    draw(visual, "arrow", [480., 160.], [700., 160.]);
    let before = editor.read_with(visual, |e, _| e.document.scene().clone());
    let origin = drawing_origin(visual);
    drag(
        visual,
        origin + point(px(695.), px(160.)),
        origin + point(px(600.), px(300.)),
    );
    editor.read_with(visual, |e, _| {
        let ElementKind::Arrow {
            start_binding,
            end_binding,
            ..
        } = &e.document.scene().elements[3].kind
        else {
            panic!()
        };
        assert!(start_binding.is_some());
        assert!(end_binding.is_none());
    });
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().clone()),
        before
    );
    button(visual, "drawing-unbind");
    editor.read_with(visual, |e, _| {
        assert!(matches!(
            e.document.scene().elements[3].kind,
            ElementKind::Arrow {
                start_binding: None,
                end_binding: None,
                ..
            }
        ));
    });
    visual.simulate_keystrokes("ctrl-z escape");
    visual.simulate_click(origin + point(px(300.), px(160.)), Default::default());
    visual.simulate_keystrokes("delete");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().elements.len()),
        2
    );
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.document.scene().clone()),
        before
    );
}
