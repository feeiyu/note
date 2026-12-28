use super::*;
use crate::{Document, Tool, properties::Property};
use drawing::{Element, Geometry, Scene, linear};
use gpui::{Modifiers, ModifiersChangedEvent};

fn scene() -> Scene {
    let mut target = Element::new(
        "target",
        Geometry {
            x: 450.,
            y: 200.,
            width: 140.,
            height: 120.,
        },
        ElementKind::Rectangle,
    );
    target.style.stroke_color = "#ff0000".into();
    target.style.stroke_width = 4.;
    let mut source = target.clone();
    source.id = "source".into();
    source.geometry.x = 750.;
    source.style.background_color = "#127b3f".into();
    Scene {
        elements: vec![target, source],
        ..Default::default()
    }
}

fn setup(cx: &mut TestAppContext) -> (Entity<DrawingEditor>, &mut VisualTestContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        e.document = Document::new(scene());
        e.viewport.offset = [0., 0.];
        cx.notify();
    });
    visual.run_until_parked();
    (editor, visual)
}

fn target() -> Point<Pixels> {
    point(px(520.), px(260.))
}
fn source() -> Point<Pixels> {
    point(px(820.), px(260.))
}

#[gpui::test]
fn bucket_repaints_a_solid_labeled_shape_without_covering_or_detaching_text(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = setup(cx);
    visual.simulate_click(source(), Default::default());
    visual.simulate_keystrokes("enter");
    visual.simulate_input("example");
    visual.simulate_keystrokes("escape b");
    visual.simulate_click(source() + point(px(0.), px(36.)), Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.scene().elements[1].style.background_color, "#b2f2bb");
        assert_eq!(e.scene().elements[2].container_id(), Some("source"));
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.scene().elements[1].style.background_color, "#127b3f");
    });
}

#[gpui::test]
fn bucket_defers_to_release_restyles_and_keeps_the_tool_without_selection(cx: &mut TestAppContext) {
    let (editor, visual) = setup(cx);
    button(visual, "drawing-more-tools");
    button(visual, "drawing-tool-bucket");
    assert!(visual.debug_bounds("drawing-fill-style-hachure").is_some());
    assert!(visual.debug_bounds("drawing-stroke").is_none());
    visual.simulate_mouse_down(target(), MouseButton::Left, Default::default());
    visual.simulate_mouse_move(source(), MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(!e.is_dirty());
        assert_eq!(e.style.background_color, "transparent");
    });
    visual.simulate_mouse_up(source(), MouseButton::Left, Default::default());
    let id = editor.read_with(visual, |e, _| {
        assert_eq!(e.tool, Tool::Bucket);
        assert!(e.selected.is_empty());
        let fill = &e.document.scene().elements[0];
        assert!(linear::is_polygon(fill));
        assert_eq!(fill.style.background_color, "#b2f2bb");
        fill.id.clone()
    });
    visual.simulate_click(target(), Default::default());
    visual.simulate_keystrokes("b");
    button(visual, "drawing-fill-style-hachure");
    visual.simulate_click(target(), Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements.len(), 3);
        let fill = &e.document.scene().elements[0];
        assert_eq!(fill.id, id);
        assert_eq!(fill.style.fill_style, drawing::FillStyle::Hachure);
        assert_eq!(fill.style.background_color, "#a5d8ff");
    });
    visual.simulate_keystrokes("ctrl-z ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &scene());
        assert!(!e.is_dirty());
    });
    visual.simulate_keystrokes("ctrl-shift-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements[0].id, id)
    });
}

#[gpui::test]
fn bucket_palette_shortcuts_alt_and_cancel_never_create_paint(cx: &mut TestAppContext) {
    let (editor, visual) = setup(cx);
    visual.simulate_keystrokes("b g");
    assert!(visual.debug_bounds("drawing-color-popup").is_some());
    assert!(visual.debug_bounds("drawing-palette-0").is_none());
    visual.simulate_keystrokes("escape");
    button(visual, "drawing-fill-0");
    for expected in [
        "#ffffff", "#ffc9c9", "#b2f2bb", "#a5d8ff", "#ffec99", "#ffc9c9",
    ] {
        editor.read_with(visual, |e, _| assert_eq!(e.bucket_color(), expected));
        visual.simulate_keystrokes("b");
    }
    let alt = Modifiers {
        alt: true,
        ..Default::default()
    };
    visual.simulate_event(ModifiersChangedEvent {
        modifiers: alt,
        ..Default::default()
    });
    visual.simulate_click(source(), alt);
    editor.read_with(visual, |e, _| {
        assert!(e.picker.is_some());
        assert_eq!(e.bucket_color(), "#127b3f");
    });
    visual.simulate_event(ModifiersChangedEvent::default());
    visual.simulate_click(point(px(980.), px(740.)), Default::default());
    visual.simulate_mouse_down(target(), MouseButton::Left, Default::default());
    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_up(target(), MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.picker.is_none());
        assert_eq!(e.tool, Tool::Select);
        assert!(!e.is_dirty() && !e.document.can_undo());
    });
}

#[gpui::test]
fn picker_uses_composited_canvas_not_selection_hits_or_chrome(cx: &mut TestAppContext) {
    let (editor, visual) = setup(cx);
    editor.update_in(visual, |e, window, _| {
        let mut scene = scene();
        scene.settings.background_color = "#0000ff".into();
        let mut overlay = scene.elements[1].clone();
        overlay.id = "overlay".into();
        overlay.style.background_color = "#ff000080".into();
        overlay.style.opacity = 50.;
        scene.elements.push(overlay);
        scene.elements[1].style.background_color = "#0000ff".into();
        e.document = Document::new(scene);
        for zoom in [0.5, 1., 2.] {
            e.viewport.zoom = zoom;
            e.viewport.offset = [420. - 450. * zoom, 220. - 200. * zoom];
            for (point, color) in [
                ([520., 260.], 0x0000ff),
                ([450., 260.], 0xff0000),
                ([820., 260.], 0x4000bf),
            ] {
                let screen = e.viewport.to_screen(point, e.bounds);
                assert_eq!(e.sample_color(screen, window), color, "{zoom} {point:?}");
            }
        }
    });
}

#[gpui::test]
fn picker_samples_raster_alpha_and_frame_clipping(cx: &mut TestAppContext) {
    let (editor, visual) = setup(cx);
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(10, 10, image::Rgba([255, 0, 64, 128]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    editor.update(visual, |e, cx| e.paste_image(png.get_ref(), cx));
    visual.run_until_parked();
    editor.update_in(visual, |e, window, _| {
        assert_eq!(e.sample_color(e.bounds.center(), window), 0xff7f9f);
        let mut scene = scene();
        let mut frame = drawing::frames::new(
            "frame".into(),
            Geometry {
                x: 800.,
                y: 180.,
                width: 120.,
                height: 180.,
            },
        );
        frame.style.opacity = 50.;
        scene.elements[1].attributes.frame_id = Some("frame".into());
        scene.elements[1].style.background_color = "#000".into();
        scene.elements.push(frame);
        e.document = Document::new(scene);
        assert_eq!(e.sample_color(point(px(780.), px(250.)), window), 0xffffff);
        assert_eq!(e.sample_color(source(), window), 0x7f7f7f);
    });
}

#[gpui::test]
fn picker_cursor_tracks_canvas_edges_and_contrasts_with_sample(cx: &mut TestAppContext) {
    let (editor, visual) = setup(cx);
    editor.update(visual, |e, cx| {
        let mut scene = scene();
        scene.settings.background_color = "#efefef".into();
        e.document = Document::new(scene);
        cx.notify();
    });
    visual.simulate_keystrokes("i");
    let bounds = visual.debug_bounds("drawing-surface").unwrap();
    for (p, color, border) in [
        (source(), 0x127b3f, 0xffffff),
        (
            bounds.bottom_right() - point(px(2.), px(2.)),
            0xefefef,
            0x222222,
        ),
    ] {
        visual.simulate_mouse_move(p, None, Default::default());
        visual.run_until_parked();
        visual.update(|window, _| {
            let scale = window.scale_factor();
            let marker = window
                .painted_quads()
                .into_iter()
                .find(|quad| {
                    quad.background == gpui::rgb(color).into()
                        && quad.bounds.size.width == px(32.).scale(scale)
                        && quad.border_color == gpui::rgb(border).into()
                })
                .expect("color preview should be painted");
            assert!(marker.bounds.right() <= bounds.right().scale(scale));
            assert!(marker.bounds.bottom() <= bounds.bottom().scale(scale));
        });
    }
}

#[gpui::test]
fn picker_respects_hatch_gaps_and_does_not_steal_text_input(cx: &mut TestAppContext) {
    let (editor, visual) = setup(cx);
    editor.update_in(visual, |e, window, _| {
        let mut scene = scene();
        scene.elements[1].style.fill_style = drawing::FillStyle::Hachure;
        e.document = Document::new(scene);
        let row: Vec<_> = (760..880)
            .map(|x| e.sample_color(point(px(x as f32), px(260.)), window))
            .collect();
        assert!(row.contains(&0xffffff));
        assert!(row.iter().any(|&color| color != 0xffffff));
    });
    visual.simulate_keystrokes("t");
    visual.simulate_click(point(px(500.), px(640.)), Default::default());
    visual.simulate_keystrokes("b i shift-s shift-g");
    editor.read_with(visual, |e, _| {
        assert!(e.text.is_some());
        assert!(e.picker.is_none());
        assert!(e.popup.is_none());
    });
}

#[gpui::test]
fn picker_shortcuts_swap_on_alt_preview_without_mutation_and_cancel(cx: &mut TestAppContext) {
    let (editor, visual) = setup(cx);
    editor.update(visual, |e, cx| {
        e.selected.insert("target".into());
        cx.notify();
    });
    visual.simulate_keystrokes("i");
    visual.simulate_mouse_down(source(), MouseButton::Left, Default::default());
    visual.simulate_mouse_move(source(), MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        let mut copy = std::borrow::Cow::Borrowed(&e.document.scene().elements[0]);
        e.picker.as_ref().unwrap().apply_preview(&mut copy);
        assert_eq!(copy.style.background_color, "#127b3f");
        assert!(!e.is_dirty());
        assert_eq!(e.document.scene(), &scene());
    });
    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_up(source(), MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.picker.is_none());
        assert!(e.selected.contains("target"));
        assert!(!e.document.can_undo());
    });
    for (keys, alt, stroke) in [
        ("i", false, false),
        ("shift-g", false, false),
        ("shift-s", false, true),
        ("i", true, true),
        ("shift-s", true, false),
    ] {
        visual.simulate_keystrokes(keys);
        visual.simulate_click(
            source(),
            Modifiers {
                alt,
                ..Default::default()
            },
        );
        editor.read_with(visual, |e, _| {
            let style = &e.document.scene().elements[0].style;
            assert_eq!(
                style.background_color,
                if stroke { "transparent" } else { "#127b3f" },
                "{keys}"
            );
            assert_eq!(
                style.stroke_color,
                if stroke { "#127b3f" } else { "#ff0000" }
            );
            assert!(e.picker.is_none());
            assert_eq!(e.style.background_color, "transparent");
        });
        visual.simulate_keystrokes("ctrl-z");
        editor.read_with(visual, |e, _| assert!(!e.is_dirty()));
    }
}

#[gpui::test]
fn picker_popup_button_and_i_use_popup_property_and_restore_focus(cx: &mut TestAppContext) {
    let (editor, visual) = setup(cx);
    visual.simulate_keystrokes("r s");
    button(visual, "drawing-picker");
    visual.simulate_click(source(), Default::default());
    editor.update_in(visual, |e, window, cx| {
        assert_eq!(e.style.stroke_color, "#127b3f");
        assert_eq!(e.tool, Tool::Rectangle);
        assert_eq!(e.color_property(), Some(Property::Stroke));
        assert!(e.property_input.read(cx).focus.is_focused(window));
    });
    visual.simulate_keystrokes("i");
    editor.read_with(visual, |e, _| assert!(e.picker.is_some()));
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.color_property(), Some(Property::Stroke))
    });
    visual.simulate_keystrokes("escape i");
    visual.simulate_click(source(), Default::default());
    editor.read_with(visual, |e, _| {
        assert_eq!(e.style.background_color, "#127b3f");
        assert_eq!(e.tool, Tool::Rectangle);
        assert!(e.popup.is_none());
        assert!(e.gesture.is_none() && !e.is_dirty() && !e.document.can_undo());
    });
}
