//! The shared list owns scrolling. The overview maps changes to display rows
//! (including folded diagrams), so unmeasured rows still have stable markers.
use super::*;
use model::Change;

const TRACK: f32 = 16.;

pub(super) struct Viewport {
    ratio: f32,
    drag: Option<Drag>,
    list_width: Pixels,
}

impl Viewport {
    pub fn new(list_width: Pixels) -> Self {
        Self {
            ratio: 0.5,
            drag: None,
            list_width,
        }
    }
}

#[derive(Clone, Copy)]
enum Drag {
    Split {
        offset: Pixels,
    },
    Scroll {
        grab: Pixels,
        start: Pixels,
        change: Option<usize>,
    },
}

struct Bar {
    track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    max: Pixels,
}

impl Bar {
    fn new(list: &ListState, track: Bounds<Pixels>) -> Self {
        let max = list.max_offset_for_scrollbar().y;
        let height = track.size.height;
        let length = (height * (height / (height + max).max(px(1.))))
            .max(px(25.))
            .min(height);
        let fraction = if max > px(0.) {
            (-list.scroll_px_offset_for_scrollbar().y / max).clamp(0., 1.)
        } else {
            0.
        };
        let thumb = Bounds::new(
            track.origin + point(px(0.), (height - length) * fraction),
            size(track.size.width, length),
        );
        Self { track, thumb, max }
    }

    fn scroll(&self, list: &ListState, y: Pixels, grab: Pixels) {
        let travel = self.track.size.height - self.thumb.size.height;
        if travel <= px(0.) {
            return;
        }
        let fraction = ((y - self.track.top() - grab) / travel).clamp(0., 1.);
        if fraction == 1. {
            list.scroll_to_end();
        } else {
            list.set_offset_from_scrollbar(point(px(0.), -self.max * fraction));
        }
    }

    fn mark(&self, change: &Change, total: usize) -> Bounds<Pixels> {
        let unit = self.track.size.height / total.max(1) as f32;
        let height = (unit * (change.end - change.start) as f32)
            .clamp(px(5.), px(24.))
            .min(self.track.size.height);
        let top = (self.track.top() + unit * change.start as f32).min(self.track.bottom() - height);
        Bounds::new(
            point(self.track.left(), top),
            size(self.track.size.width, height),
        )
    }
}

impl ReadOnlyText {
    fn split_x(&self, ratio: f32, cx: &App) -> Pixels {
        let width = self.viewport.list_width.max(px(1.));
        let min = ui::scaled(180., cx).min(width / 2.);
        (width * ratio).clamp(min, width - min).round()
    }

    pub(super) fn widths(&self, cx: &App) -> [Pixels; 2] {
        let width = self.viewport.list_width.max(px(1.));
        if self.split {
            let left = self.split_x(self.viewport.ratio, cx);
            [left, width - left]
        } else {
            [width; 2]
        }
    }

    fn bar(&self, cx: &App) -> Bar {
        let bounds = self.list.viewport_bounds();
        Bar::new(
            &self.list,
            Bounds::new(
                point(bounds.right(), bounds.top()),
                size(ui::scaled(TRACK, cx), bounds.size.height),
            ),
        )
    }

    pub(super) fn end_drag(&mut self) {
        self.viewport.drag = None;
        if self.list.is_scrollbar_dragging() {
            self.list.scrollbar_drag_ended();
        }
    }

    fn handle_drag(
        &mut self,
        event: ui::DragEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use ui::DragEvent::{Move, Release};
        let Some(drag) = self.viewport.drag else {
            return false;
        };
        match (event, drag) {
            (Move(pos), Drag::Split { offset }) => {
                let x = pos.x - self.list.viewport_bounds().left() - offset;
                let width = self.viewport.list_width.max(px(1.));
                let left = self.split_x(x / width, cx);
                if left != self.widths(cx)[0] {
                    self.viewport.ratio = left / width;
                    self.list.remeasure();
                }
            }
            (Move(pos), Drag::Scroll { grab, start, .. }) => {
                if (pos.y - start).abs() > px(2.) {
                    self.viewport.drag = Some(Drag::Scroll {
                        grab,
                        start,
                        change: None,
                    });
                }
                self.bar(cx).scroll(&self.list, pos.y, grab);
            }
            (
                Release,
                Drag::Scroll {
                    change: Some(hunk), ..
                },
            ) => {
                self.current = hunk;
                self.jump(0);
                self.end_drag();
            }
            _ => self.end_drag(),
        }
        true
    }

    // Measure the list itself, excluding the overview track. Rewrap visible rows
    // at the new width and restore the height estimate GPUI discarded.
    fn finish_layout(&mut self, cx: &mut Context<Self>) {
        let width = self.list.viewport_bounds().size.width;
        if self.viewport.list_width != width {
            self.viewport.list_width = width;
            self.list.remeasure();
            self.list
                .clone()
                .with_uniform_item_height(px(f32::from(self.typography.document.line_height)));
            cx.notify();
        } else if matches!(self.navigation, Navigation::RevealChange) {
            // A tall wrapped context line can push the change off screen.
            self.navigation = Navigation::FollowScroll;
            if let Some(change) = self.index.changes.get(self.current)
                && self.list.item_is_below_viewport(change.start) != Some(false)
            {
                self.scroll_to(change.start);
                cx.notify();
            }
        }
    }

    fn paint_bar(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &App) {
        let bar = Bar::new(&self.list, bounds);
        let theme = theme::theme(cx);
        if bar.max > px(0.) {
            window.paint_quad(fill(bar.thumb, rgba(theme.scrollbar)));
        }
        for (index, change) in self.index.changes.iter().enumerate() {
            let mark = bar.mark(change, self.index.len);
            let half = mark.size.width / 2.;
            for (side, present) in change.sides.into_iter().enumerate() {
                if present {
                    let rect = Bounds::new(
                        mark.origin + point(half * side as f32, px(0.)),
                        size(half, mark.size.height),
                    );
                    let color = render::ink(side, theme);
                    window.paint_quad(fill(
                        rect,
                        color.opacity(if index == self.current { 1. } else { 0.66 }),
                    ));
                }
            }
        }
    }

    pub(super) fn viewport(&self, list: Div, cx: &Context<Self>) -> Div {
        let owner = cx.entity();
        let theme = theme::theme(cx);
        let split = self.widths(cx)[0];
        let dragging = matches!(self.viewport.drag, Some(Drag::Split { .. }));
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list.mr(ui::u(TRACK)))
            .when(self.split, |el| {
                el.child(
                    div()
                        .id("compare-divider")
                        .debug_selector(|| "compare-divider".into())
                        .group("compare-divider")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(split - px(4.))
                        .w(px(9.))
                        .flex()
                        .justify_center()
                        .cursor(CursorStyle::ResizeLeftRight)
                        .child(
                            div()
                                .w_px()
                                .h_full()
                                .bg(rgb(theme.border))
                                .group_hover("compare-divider", |line| {
                                    line.w(px(3.)).bg(rgb(theme.accent))
                                })
                                .when(dragging, |line| line.w(px(3.)).bg(rgb(theme.accent))),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                                window.focus(&this.focus, cx);
                                if e.click_count == 2 {
                                    this.viewport.ratio = 0.5;
                                    this.list.remeasure();
                                } else {
                                    let offset =
                                        e.position.x - this.list.viewport_bounds().left() - split;
                                    this.viewport.drag = Some(Drag::Split { offset });
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
            })
            .child(
                div()
                    .id("compare-overview")
                    .debug_selector(|| "compare-overview".into())
                    .absolute()
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .w(ui::u(TRACK))
                    .bg(rgb(theme.panel))
                    .cursor_pointer()
                    .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                        this.navigation = Navigation::FollowScroll;
                        this.list.scroll_by(
                            -e.delta
                                .pixel_delta(px(f32::from(this.typography.document.line_height)))
                                .y,
                        );
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.navigation = Navigation::FollowScroll;
                            let bar = this.bar(cx);
                            let y = e.position.y;
                            let change = this
                                .index
                                .changes
                                .iter()
                                .enumerate()
                                .filter_map(|(i, change)| {
                                    let mark = bar.mark(change, this.index.len);
                                    (y >= mark.top() && y <= mark.bottom())
                                        .then_some((i, (mark.center().y - y).abs()))
                                })
                                .min_by_key(|&(_, distance)| distance)
                                .map(|(i, _)| i);
                            let on_thumb = bar.thumb.contains(&e.position);
                            let grab = if on_thumb {
                                y - bar.thumb.top()
                            } else {
                                bar.thumb.size.height / 2.
                            };
                            this.list.scrollbar_drag_started();
                            this.viewport.drag = Some(Drag::Scroll {
                                grab,
                                start: y,
                                change,
                            });
                            if !on_thumb && change.is_none() {
                                bar.scroll(&this.list, y, grab);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, cx| {
                                ui::observe_drag(window, owner.downgrade(), Self::handle_drag);
                                owner.update(cx, |this, cx| {
                                    this.finish_layout(cx);
                                    this.paint_bar(bounds, window, cx);
                                });
                            },
                        )
                        .size_full(),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{click, input};
    use super::ReadOnlyText;
    use gpui::{MouseButton, Pixels, Point, point, px, size};
    use gpui::{TestAppContext, VisualTestContext};

    fn drag(visual: &mut VisualTestContext, start: Point<Pixels>, end: Point<Pixels>) {
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        visual.run_until_parked();
    }

    #[gpui::test]
    fn resize_and_navigate_with_the_overview(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let tabs = [false, true].map(|revised| {
            let mut source = String::new();
            for i in 0..400 {
                if i == 100 && revised {
                    continue;
                }
                if i == 300 && revised {
                    source.push_str("新增条目\n");
                }
                source.push_str(&format!(
                    "- 第 {i} 项{}\n",
                    if i == 3 && revised { "已完成" } else { "" }
                ));
            }
            input("列表.md", &source)
        });
        let (view, visual) = cx.add_window_view(|window, cx| ReadOnlyText::new(tabs, window, cx));
        visual.simulate_resize(size(px(1100.), px(540.)));
        visual.run_until_parked();
        click(visual, "compare.split");
        let divider = visual.debug_bounds("compare-divider").unwrap().center();
        drag(visual, divider, divider - point(px(120.), px(0.)));
        let ratio = view.read_with(visual, |v, cx| {
            let [left, right] = v.widths(cx);
            assert!((right - left - px(240.)).abs() <= px(2.));
            assert!(v.viewport.drag.is_none());
            assert_eq!(
                v.index.changes.iter().map(|c| c.sides).collect::<Vec<_>>(),
                [[true, true], [true, false], [false, true]]
            );
            v.viewport.ratio
        });
        visual.simulate_resize(size(px(980.), px(580.)));
        visual.run_until_parked();
        let bar = view.read_with(visual, |v, cx| v.bar(cx));
        assert_eq!(bar.track, visual.debug_bounds("compare-overview").unwrap());
        assert!(bar.thumb.size.height < bar.track.size.height / 5.);
        drag(visual, bar.thumb.center(), bar.track.center());
        view.read_with(visual, |v, _| {
            assert!((155..235).contains(&v.list.logical_scroll_top().item_ix));
            assert!(!v.list.is_scrollbar_dragging());
        });
        for (mode, target) in [("compare.unified", 2), ("compare.split", 1)] {
            click(visual, mode);
            let mark = view.read_with(visual, |v, cx| {
                assert_eq!(v.viewport.ratio, ratio);
                v.bar(cx)
                    .mark(&v.index.changes[target], v.index.len)
                    .center()
            });
            visual.simulate_click(mark, Default::default());
            visual.run_until_parked();
            view.read_with(visual, |v, _| {
                assert_eq!(v.current, target);
                assert_eq!(
                    v.list.item_is_below_viewport(v.index.changes[target].start),
                    Some(false)
                );
                assert!(!v.list.is_scrollbar_dragging());
            });
        }
    }
}
