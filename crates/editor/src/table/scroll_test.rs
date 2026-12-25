use super::{Bar, surface};
use gpui::{
    Bounds, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
    point, px, size,
};
use std::time::Duration;

fn table(columns: usize, rows: usize) -> String {
    format!(
        "{}|\n{}|\n{}",
        "| id ".repeat(columns),
        "| --- ".repeat(columns),
        format!("{}|\n", "| x ".repeat(columns)).repeat(rows),
    )
}

#[gpui::test]
fn hover_only_shows_overflow_and_reentry_cancels_hide(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let text = format!("intro\n\n{}\n{}", table(18, 1), table(2, 1));
    let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, &text, |_| {});
    visual.simulate_resize(size(px(760.), px(540.)));
    let (bar, narrow) = editor.read_with(visual, |e, _| {
        assert!(e.table_views.is_empty());
        assert_eq!(e.table_scroll.bars.len(), 1);
        let bar = e.table_scroll.bars[0];
        let narrow = e
            .painted
            .iter()
            .find(|r| r.row == 6)
            .unwrap()
            .bounds
            .center();
        assert_eq!(bar.header, 2);
        assert_eq!(bar.track.bottom(), bar.visible.bottom());
        assert_eq!(bar.track.size.height, px(12.));
        assert_eq!(bar.thumb_bounds().size.height, px(6.));
        assert_eq!(e.table_scroll.opacity(2), None);
        (bar, narrow)
    });
    let opacity =
        |visual: &mut VisualTestContext| editor.read_with(visual, |e, _| e.table_scroll.opacity(2));
    visual.simulate_mouse_move(bar.visible.center(), None, Default::default());
    let idle = opacity(visual).unwrap();
    visual.simulate_mouse_move(bar.thumb.center(), None, Default::default());
    let hovered = opacity(visual).unwrap();
    assert!(0. < idle && idle < hovered && hovered < 1.);
    visual.simulate_mouse_move(narrow, None, Default::default());
    visual.executor().advance_clock(Duration::from_millis(250));
    assert_eq!(opacity(visual), Some(idle));
    visual.simulate_mouse_move(bar.visible.center(), None, Default::default());
    visual.executor().advance_clock(Duration::from_millis(100));
    assert_eq!(opacity(visual), Some(idle));
    visual.simulate_mouse_move(narrow, None, Default::default());
    visual.executor().advance_clock(Duration::from_millis(310));
    assert_eq!(opacity(visual), None);
    editor.read_with(visual, |e, _| assert!(e.table_scroll.active.is_none()));
}

#[gpui::test]
fn thumb_capture_and_track_jump_preserve_selection(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let text = format!("intro\n\n{}", table(24, 1));
    let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, &text, |e| {
        e.anchor = 1;
        e.cursor = 4;
    });
    visual.simulate_resize(size(px(740.), px(540.)));
    let (bar, outside) = editor.read_with(visual, |e, _| {
        let pane = e.bounds.unwrap();
        (
            e.table_scroll.bars[0],
            pane.bottom_right() + point(px(30.), px(20.)),
        )
    });
    let start = bar.thumb.origin + point(px(7.), px(1.));
    assert!(!bar.thumb_bounds().contains(&start));
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(outside, MouseButton::Left, Default::default());
    visual.executor().advance_clock(Duration::from_millis(350));
    editor.read_with(visual, |e, _| {
        assert!(e.table_scroll.drag.is_some());
        assert!(e.table_scroll.opacity(2).is_some());
        assert_eq!(e.table_offset(2), bar.max_offset);
        assert!(e.selection_drag.is_none());
        assert!(!e.table_interaction.is_dragging());
        assert_eq!((e.anchor, e.cursor), (1, 4));
    });
    visual.simulate_mouse_up(outside, MouseButton::Left, Default::default());
    visual.executor().advance_clock(Duration::from_millis(310));
    editor.read_with(visual, |e, _| {
        assert!(e.table_scroll.drag.is_none());
        assert!(e.table_scroll.opacity(2).is_none());
    });
    let middle = bar.track.center();
    visual.simulate_mouse_down(middle, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!((e.table_offset(2) - bar.max_offset / 2.).abs() < px(0.01));
    });
    visual.simulate_mouse_move(start, MouseButton::Left, Default::default());
    // Recover if the release happened outside the window and was never delivered.
    visual.simulate_mouse_move(middle, None, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.table_scroll.drag.is_none());
        assert_eq!(e.table_offset(2), px(0.));
        assert_eq!((e.anchor, e.cursor), (1, 4));
        assert_eq!(e.buffer.rope().to_string(), text);
        assert!(!e.is_dirty());
    });
}

#[gpui::test]
fn wheel_targets_only_the_table_under_the_pointer(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let text = format!(
        "intro\n\n{}\n{}\n{}",
        table(18, 1),
        table(16, 1),
        "body\n".repeat(60)
    );
    let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, &text, |_| {});
    visual.simulate_resize(size(px(730.), px(540.)));
    let (first, second, prose, before) = editor.read_with(visual, |e, _| {
        let bars = &e.table_scroll.bars;
        assert_eq!(bars.len(), 2);
        (
            bars[0].visible.center(),
            bars[1].visible.center(),
            e.painted[0].bounds.center(),
            e.recovery_scroll(),
        )
    });
    let scroll = |visual: &mut VisualTestContext, position, dx, dy, shift| {
        visual.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
            modifiers: Modifiers {
                shift,
                ..Default::default()
            },
            ..Default::default()
        });
    };
    scroll(visual, first, -85., 0., false);
    scroll(visual, second, 0., -120., true);
    scroll(visual, prose, -100., 0., false);
    editor.read_with(visual, |e, _| {
        assert_eq!(e.table_offset(2), px(85.));
        assert_eq!(e.table_offset(6), px(120.));
        assert_eq!(e.recovery_scroll(), before);
        let viewport = e.table_viewport(e.bounds.unwrap());
        for (header, span) in surface::visible_tables(&e.painted) {
            assert_eq!(span.left(), viewport.left() - e.table_offset(header));
        }
    });
    scroll(visual, second, 0., -40., false);
    editor.update(visual, |e, _| {
        assert_ne!(e.recovery_scroll(), before);
        assert_eq!(e.table_offset(2), px(85.));
        assert_eq!(e.table_offset(6), px(120.));
        e.table_views.get_mut(&2).unwrap().widths = vec![Some(px(120.)); 18];
    });
    visual.simulate_keystrokes("ctrl-home");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.table_offset(2), px(0.));
        assert_eq!(e.table_offset(6), px(0.));
        assert_eq!(e.table_views[&2].widths[0], Some(px(120.)));
    });
}

#[gpui::test]
fn tab_reveals_the_destination_without_moving_the_other_table(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let text = format!("intro\n\n{}\n{}", table(18, 1), table(16, 1));
    let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, &text, |e| {
        e.set_table_offset(6, px(95.));
    });
    visual.simulate_resize(size(px(730.), px(540.)));
    editor.update(visual, |e, cx| {
        let info = e.table_at(2).unwrap();
        e.select_cell(&info, 2, 16, false, cx);
    });
    visual.simulate_keystrokes("tab");
    editor.read_with(visual, |e, _| {
        let (_, cell) = e.cell_at(e.anchor).unwrap();
        assert_eq!((cell.row, cell.column), (2, 17));
        assert!(e.table_offset(2) > px(0.));
        assert_eq!(e.table_offset(6), px(95.));
        let viewport = e.table_viewport(e.bounds.unwrap());
        let (_, first) = surface::visible_tables(&e.painted).next().unwrap();
        assert_eq!(first.right(), viewport.right());
        assert_eq!(e.buffer.rope().to_string(), text);
    });
}

#[gpui::test]
fn tall_table_pins_to_viewport_and_reflow_clamps_offset(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, &table(20, 40), |e| {
        e.caret_reveal = None;
    });
    visual.simulate_resize(size(px(600.), px(540.)));
    editor.update(visual, |e, cx| {
        e.set_table_offset(0, px(10_000.));
        cx.notify();
    });
    visual.run_until_parked();
    let old = editor.read_with(visual, |e, _| {
        let bar = e.table_scroll.bars[0];
        assert_eq!(bar.track.bottom(), e.bounds.unwrap().bottom());
        assert_eq!(e.table_offset(0), bar.max_offset);
        bar.max_offset
    });
    visual.simulate_resize(size(px(840.), px(540.)));
    editor.update(visual, |e, _| {
        let bar = e.table_scroll.bars[0];
        assert!(bar.max_offset < old);
        assert_eq!(e.table_offset(0), bar.max_offset);
        assert!((bar.thumb.right() - bar.track.right()).abs() < px(0.01));
        assert_eq!(e.layout_table_offset(0, px(300.), px(500.)), px(0.));
        assert_eq!(e.table_offset(0), px(0.));
    });
}

#[test]
fn minimum_thumb_maps_the_full_range() {
    let viewport = Bounds::new(point(px(20.), px(40.)), size(px(400.), px(120.)));
    let table = Bounds::new(viewport.origin, size(px(20_000.), px(80.)));
    let bar = Bar::new(2, table, viewport).unwrap();
    assert_eq!(bar.thumb.size.width, px(32.));
    let grab = px(7.);
    assert_eq!(bar.offset_at(bar.thumb.left() + grab, grab), px(0.));
    assert_eq!(
        bar.offset_at(bar.track.right() - px(32.) + grab, grab),
        bar.max_offset
    );
    assert!(Bar::new(2, viewport, viewport).is_none());
}
