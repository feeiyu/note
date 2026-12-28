use super::{button, draw, label, open};
use crate::{
    Popup,
    properties::{Property, Value},
    toolbar::Palette,
};
use gpui::{
    EntityInputHandler, MouseButton, ScrollDelta, ScrollEvent, TestAppContext, point, px, size,
};

fn inside(inner: gpui::Bounds<gpui::Pixels>, outer: gpui::Bounds<gpui::Pixels>) {
    assert!(
        inner.left() >= outer.left() - px(1.)
            && inner.top() >= outer.top() - px(1.)
            && inner.right() <= outer.right() + px(1.)
            && inner.bottom() <= outer.bottom() + px(1.),
        "{inner:?} outside {outer:?}"
    );
}

#[gpui::test]
fn more_tools_stays_reachable_and_owns_input_without_changing_the_drawing(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let more = "drawing-more-tools";
    let menu = "drawing-tools-menu";
    visual.simulate_keystrokes("r");
    for (w, h) in [(1200., 900.), (300., 600.), (240., 180.)] {
        visual.simulate_resize(size(px(w), px(h)));
        visual.run_until_parked();
        let surface = visual.debug_bounds("drawing-surface").unwrap();
        let trigger = visual.debug_bounds(more).unwrap();
        inside(trigger, surface);
        button(visual, more);
        let bounds = visual.debug_bounds(menu).unwrap();
        inside(bounds, surface);
        assert_eq!(visual.debug_bounds(more), Some(trigger));
        assert!(bounds.top() > trigger.bottom());
        if h < 200. {
            visual.simulate_event(ScrollEvent {
                position: bounds.center(),
                delta: ScrollDelta::Pixels(point(px(0.), px(-400.))),
                ..Default::default()
            });
            visual.run_until_parked();
            inside(visual.debug_bounds("drawing-tool-lasso").unwrap(), bounds);
        }
        visual.simulate_keystrokes("escape");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.tool, crate::Tool::Rectangle);
            assert!(e.popup.is_none());
            assert!(!e.is_dirty());
        });
    }
    visual.simulate_resize(size(px(1200.), px(900.)));
    visual.run_until_parked();
    button(visual, more);
    button(visual, more);
    assert!(visual.debug_bounds(menu).is_none());
    button(visual, more);
    visual.simulate_click(point(px(600.), px(500.)), Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.popup.is_none());
        assert!(e.gesture.is_none());
        assert!(!e.is_dirty());
    });
    button(visual, more);
    button(visual, "drawing-tool-ellipse");
    editor.read_with(visual, |e, _| {
        assert!(e.popup.is_none());
        assert_eq!(e.tool, crate::Tool::Ellipse);
    });
}

#[gpui::test]
fn more_tools_centers_columns_and_uses_toolbar_highlights(cx: &mut TestAppContext) {
    let (_editor, visual) = open(cx);
    let settings_dir = tempfile::tempdir().unwrap();
    visual.update(|_, cx| settings::init_at(settings_dir.path().join("settings.json"), cx));
    visual.simulate_keystrokes("k");
    for (scale, mode) in [
        (100, theme::ThemeMode::Light),
        (150, theme::ThemeMode::Dark),
    ] {
        visual.update(|_, cx| {
            settings::update(cx, |s| s.interface.ui_scale = scale);
            theme::set_mode(mode, cx);
        });
        visual.run_until_parked();
        button(visual, "drawing-more-tools");
        let row = visual.debug_bounds("drawing-tool-draw-to-shape").unwrap();
        let selected = visual.debug_bounds("drawing-tool-laser").unwrap();
        assert_eq!(row.size.height, px(28. * scale as f32 / 100.));
        for selector in [
            "drawing-tool-draw-to-shape-icon",
            "drawing-tool-draw-to-shape-label",
            "drawing-tool-draw-to-shape-shortcut",
        ] {
            let bounds = visual.debug_bounds(selector).unwrap();
            inside(bounds, row);
            assert!(
                (bounds.center().y - row.center().y).abs() <= px(1.),
                "{selector}"
            );
        }
        visual.simulate_mouse_move(row.center(), None, Default::default());
        visual.run_until_parked();
        visual.update(|window, cx| {
            let palette = Palette::for_theme(&theme::theme(cx));
            for (bounds, color) in [(row, palette.hover), (selected, palette.selected)] {
                let center = bounds.center().scale(window.scale_factor());
                assert!(
                    window.painted_quads().iter().any(|quad| {
                        quad.background == gpui::rgb(color).into()
                            && quad.bounds.contains(&center)
                            && quad.content_mask.bounds.contains(&center)
                    }),
                    "expected menu color #{color:06x} at {center:?}"
                );
            }
        });
        visual.simulate_keystrokes("escape");
    }
}

#[gpui::test]
fn selection_properties_button_follows_selection_without_moving_toolbar(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let _subscription = visual.update(|_, cx| {
        cx.subscribe(&editor, |editor, event, cx| {
            if matches!(event, crate::DrawingEvent::ShowProperties) {
                editor.update(cx, |editor, cx| {
                    editor.set_workspace_properties_visible(true, cx);
                });
            }
        })
    });
    let set_visible = |visual: &mut gpui::VisualTestContext, visible| {
        editor.update(visual, |editor, cx| {
            editor.set_workspace_properties_visible(visible, cx);
        });
        visual.run_until_parked();
    };
    let entry = "drawing-show-properties";
    set_visible(visual, false);
    assert!(visual.debug_bounds(entry).is_none());
    let toolbar = visual.debug_bounds("drawing-tools").unwrap();
    draw(visual, "rectangle", [100., 160.], [240., 260.]);
    assert_eq!(visual.debug_bounds("drawing-tools"), Some(toolbar));
    let initial = visual.debug_bounds(entry).unwrap();
    assert_eq!(initial.center().x, px(390.));
    assert_eq!(initial.bottom(), px(128.));
    assert!(visual.debug_bounds("drawing-properties").is_none());
    let selected = editor.read_with(visual, |e, _| e.selected.clone());
    assert_eq!(selected.len(), 1);

    visual.simulate_resize(size(px(260.), px(600.)));
    visual.run_until_parked();
    assert!(visual.debug_bounds(entry).is_none());
    editor.update(visual, |e, cx| {
        e.viewport.offset[0] -= 210.;
        cx.notify();
    });
    visual.run_until_parked();
    let moved = visual.debug_bounds(entry).unwrap();
    assert!(moved.right() <= px(252.));
    assert_eq!(moved.center().x, px(180.));
    assert_eq!(moved.top(), initial.top());

    // When the selection is close to the top toolbar, fall back below it.
    editor.update(visual, |e, cx| {
        e.viewport.offset[1] -= 40.;
        cx.notify();
    });
    visual.run_until_parked();
    let fallback = visual.debug_bounds(entry).unwrap();
    assert_eq!(fallback.top(), px(234.));
    inside(fallback, visual.debug_bounds("drawing-surface").unwrap());
    button(visual, entry);
    assert!(visual.debug_bounds(entry).is_none());
    editor.read_with(visual, |e, _| assert_eq!(e.selected, selected));

    set_visible(visual, false);
    assert!(visual.debug_bounds(entry).is_some());
    visual.simulate_keystrokes("escape");
    assert!(visual.debug_bounds(entry).is_none());
}

#[gpui::test]
fn compact_sections_share_controls_preserve_selection_and_own_keys(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [240., 200.]);
    let selected = editor.read_with(visual, |e, _| e.selected.clone());
    visual.simulate_resize(size(px(700.), px(600.)));
    visual.run_until_parked();
    assert!(visual.debug_bounds("drawing-properties").is_none());
    assert!(visual.debug_bounds("drawing-properties-compact").is_some());
    assert!(visual.debug_bounds("drawing-width-4").is_none());
    button(visual, "drawing-section-stroke");
    assert!(visual.debug_bounds("drawing-property-popup").is_some());
    assert!(visual.debug_bounds("drawing-font-20").is_none());
    assert!(visual.debug_bounds("drawing-roughness-artist").is_some());
    button(visual, "drawing-width-4");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.popup, Some(Popup::Stroke));
        assert_eq!(e.properties().width, Value::Common(4.));
        assert_eq!(e.selected, selected);
    });
    let scene = editor.read_with(visual, |e, _| e.document.scene().clone());
    visual.simulate_keystrokes("r delete right ctrl-a ctrl-z space");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene(), &scene);
        assert_eq!(e.selected, selected);
        assert!(!e.space_pan);
    });
    // One click switches to another rail popup; a second toggles it closed.
    button(visual, "drawing-fill");
    assert_eq!(
        editor.read_with(visual, |e, _| e.color_property()),
        Some(Property::Fill)
    );
    button(visual, "drawing-fill");
    assert!(editor.read_with(visual, |e, _| e.popup.is_none()));
    button(visual, "drawing-section-actions");
    assert!(visual.debug_bounds("drawing-front").is_some());
    assert!(visual.debug_bounds("drawing-width-4").is_none());
    visual.simulate_keystrokes("escape");
    editor.read_with(visual, |e, _| assert_eq!(e.selected, selected));
    visual.simulate_keystrokes("ctrl-z");
    assert_eq!(
        editor.read_with(visual, |e, _| e.properties().width),
        Value::Common(2.)
    );
}

#[gpui::test]
fn color_popup_repositions_on_resize_keeps_draft_and_exposes_focused_input(
    cx: &mut TestAppContext,
) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [240., 200.]);
    let scene = editor.read_with(visual, |e, _| e.document.scene().clone());
    button(visual, "drawing-stroke");
    visual.simulate_input("aBc");
    for (w, h) in [(700., 600.), (400., 300.), (240., 200.), (1200., 900.)] {
        visual.simulate_resize(size(px(w), px(h)));
        visual.run_until_parked();
        let canvas = visual.debug_bounds("drawing-surface").unwrap();
        let popup = visual.debug_bounds("drawing-color-popup").unwrap();
        let close = visual.debug_bounds("drawing-popup-close").unwrap();
        let input = visual.debug_bounds("drawing-hex-input").unwrap();
        inside(popup, canvas);
        inside(close, popup);
        inside(input, visual.debug_bounds("drawing-popup-scroll").unwrap());
        editor.update_in(visual, |e, window, cx| {
            assert_eq!(e.document.scene(), &scene);
            e.property_input.update(cx, |input, cx| {
                assert!(input.focus.is_focused(window));
                assert_eq!(
                    input
                        .text_for_range(0..99, &mut None, window, cx)
                        .as_deref(),
                    Some("aBc")
                );
            });
        });
    }
    visual.simulate_keystrokes("enter");
    editor.update_in(visual, |e, window, _| {
        assert_eq!(e.document.scene().elements[0].style.stroke_color, "#aabbcc");
        assert!(e.popup.is_none());
        assert!(e.focus.is_focused(window));
    });
}

#[gpui::test]
fn color_tab_enter_escape_and_outside_focus_never_leak_to_scene(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.update(|window, _| window.activate_window());
    draw(visual, "rectangle", [100., 100.], [240., 200.]);
    let scene = editor.read_with(visual, |e, _| e.document.scene().clone());
    button(visual, "drawing-stroke");
    visual.simulate_input("12");
    visual.simulate_keystrokes("tab");
    editor.update_in(visual, |e, window, _| {
        assert!(e.popup_focus.is_focused(window))
    });
    visual.simulate_keystrokes("enter");
    editor.update_in(visual, |e, window, cx| {
        assert_eq!(e.document.scene(), &scene);
        assert!(e.property_input.read(cx).focus.is_focused(window));
    });
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("fedcba");
    visual.simulate_keystrokes("shift-tab tab escape");
    editor.update_in(visual, |e, window, _| {
        assert_eq!(e.document.scene(), &scene);
        assert!(e.popup.is_none());
        assert!(e.focus.is_focused(window));
    });
    button(visual, "drawing-stroke");
    // Leaving the editor (e.g. another tab or the project tree) discards the UI
    // draft without restoring drawing focus over the new focus owner.
    let other = visual.update(|_, cx| cx.focus_handle());
    visual.update(|window, cx| window.focus(&other, cx));
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert!(e.popup.is_none());
        assert_eq!(e.document.scene(), &scene);
    });
    visual.update(|window, _| assert!(other.is_focused(window)));
}

#[gpui::test]
fn small_property_and_color_bodies_scroll_without_moving_canvas(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [260., 200.]);
    label(visual, [170., 150.], "bound text");
    visual.simulate_resize(size(px(1200.), px(500.)));
    visual.run_until_parked();
    let panel = visual.debug_bounds("drawing-properties").unwrap();
    let offset = editor.read_with(visual, |e, _| e.viewport.offset);
    visual.simulate_event(ScrollEvent {
        position: panel.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-500.))),
        ..Default::default()
    });
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert!(e.property_scroll.offset().y < px(0.));
        assert_eq!(e.viewport.offset, offset);
    });
    inside(visual.debug_bounds("drawing-front").unwrap(), panel);
    // Short popovers place the input first, while the close header stays fixed.
    editor.update_in(visual, |e, window, cx| {
        e.open_color(Property::Stroke, window, cx)
    });
    visual.simulate_resize(size(px(400.), px(240.)));
    visual.run_until_parked();
    let body = visual.debug_bounds("drawing-popup-scroll").unwrap();
    let close = visual.debug_bounds("drawing-popup-close").unwrap();
    inside(visual.debug_bounds("drawing-hex-input").unwrap(), body);
    visual.simulate_event(ScrollEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-300.))),
        ..Default::default()
    });
    visual.run_until_parked();
    assert!(editor.read_with(visual, |e, _| e.popup_scroll.offset().y < px(0.)));
    visual.simulate_event(ScrollEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(1000.))),
        ..Default::default()
    });
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds("drawing-popup-close").unwrap(), close);
    editor.read_with(visual, |e, _| {
        assert_eq!(e.viewport.offset, offset);
        assert_eq!(e.popup_scroll.offset().y, px(0.));
    });
    button(visual, "drawing-popup-close");
    assert!(editor.read_with(visual, |e, _| e.popup.is_none()));
}

#[gpui::test]
fn resize_from_compact_to_full_cancels_opacity_preview_and_restores_focus(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [260., 200.]);
    editor.update(visual, |e, _| e.document.mark_saved(&e.document.snapshot()));
    let scene = editor.read_with(visual, |e, _| e.document.scene().clone());
    visual.simulate_resize(size(px(700.), px(500.)));
    visual.run_until_parked();
    button(visual, "drawing-section-stroke");
    let slider = visual.debug_bounds("drawing-opacity").unwrap();
    visual.simulate_mouse_down(slider.center(), MouseButton::Left, Default::default());
    assert!(editor.read_with(visual, |e, _| e.opacity.is_some()));
    visual.simulate_resize(size(px(1200.), px(900.)));
    visual.run_until_parked();
    visual.simulate_mouse_up(slider.center(), MouseButton::Left, Default::default());
    editor.update_in(visual, |e, window, _| {
        assert_eq!(e.document.scene(), &scene);
        assert!(!e.is_dirty());
        assert!(e.popup.is_none());
        assert!(e.opacity.is_none());
        assert!(e.focus.is_focused(window));
    });
}

#[gpui::test]
fn theme_and_interface_scale_relayout_chrome_without_editing_file(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (editor, visual) = open(cx);
    visual.update(|_, cx| settings::init_at(directory.path().join("settings.json"), cx));
    draw(visual, "rectangle", [100., 100.], [260., 200.]);
    let scene = editor.read_with(visual, |e, _| e.document.scene().clone());
    editor.update(visual, |e, _| e.document.mark_saved(&e.document.snapshot()));
    let light = Palette::for_theme(&theme::LIGHT);
    let dark = Palette::for_theme(&theme::DARK);
    assert_ne!(light.surface, dark.surface);
    assert_ne!(light.checker, dark.checker);
    assert_ne!(light.accent, dark.accent);
    for scale in [75, 100, 125, 150, 200] {
        visual.update(|_, cx| settings::update(cx, |s| s.interface.ui_scale = scale));
        for mode in [theme::ThemeMode::Light, theme::ThemeMode::Dark] {
            visual.update(|_, cx| theme::set_mode(mode, cx));
            visual.run_until_parked();
            let surface = visual.debug_bounds("drawing-surface").unwrap();
            inside(visual.debug_bounds("drawing-tools").unwrap(), surface);
            let compact = 1200. / (f32::from(scale) / 100.) < 960.;
            assert_eq!(
                visual.debug_bounds("drawing-properties-compact").is_some(),
                compact
            );
            button(visual, "drawing-stroke");
            inside(visual.debug_bounds("drawing-color-popup").unwrap(), surface);
            visual.simulate_keystrokes("escape");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.document.scene(), &scene);
                assert!(!e.is_dirty());
            });
        }
    }
}

#[gpui::test]
fn compact_rail_remains_reachable(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    draw(visual, "rectangle", [100., 100.], [260., 200.]);
    visual.simulate_resize(size(px(180.), px(300.)));
    visual.run_until_parked();
    let offset = editor.read_with(visual, |e, _| e.viewport.offset);
    let rail = visual.debug_bounds("drawing-properties-compact").unwrap();
    visual.simulate_event(ScrollEvent {
        position: rail.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-300.))),
        ..Default::default()
    });
    visual.run_until_parked();
    inside(
        visual.debug_bounds("drawing-section-actions").unwrap(),
        rail,
    );
    editor.read_with(visual, |e, _| assert_eq!(e.viewport.offset, offset));
}
