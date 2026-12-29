//! Native read-only canvas, independent of version storage and tab identity.
use drawing_ui::{PreviewSource, Viewport};
use gpui::{prelude::*, *};
use ui::content_zoom::{self, Zoom};

pub(super) struct CanvasView {
    pub(super) focus: FocusHandle,
    source: PreviewSource,
    bounds: Bounds<Pixels>,
    viewport: Option<Viewport>,
    drag: Option<Point<Pixels>>,
}

impl CanvasView {
    pub(super) fn new(source: PreviewSource, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            source,
            bounds: Default::default(),
            viewport: None,
            drag: None,
        }
    }

    fn viewport(&self) -> Viewport {
        self.viewport
            .unwrap_or_else(|| self.source.fit(self.bounds))
    }

    fn pan(&mut self, delta: Point<Pixels>) {
        let mut view = self.viewport();
        view.offset[0] += f64::from(f32::from(delta.x));
        view.offset[1] += f64::from(f32::from(delta.y));
        self.viewport = Some(view);
    }

    fn zoom(&mut self, anchor: Point<Pixels>, factor: f64) {
        let mut view = self.viewport();
        view.zoom_at(anchor, self.bounds, factor);
        self.viewport = Some(view);
    }
}

impl Render for CanvasView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        div()
            .id("drawing-snapshot")
            .debug_selector(|| "drawing-snapshot".into())
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .cursor(if self.drag.is_some() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            })
            .key_context(content_zoom::CONTEXT)
            .on_action(cx.listener(|this, zoom: &Zoom, _, cx| {
                this.zoom(
                    this.bounds.center(),
                    match zoom {
                        Zoom::In => 1.25,
                        Zoom::Out => 0.8,
                    },
                );
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                let command = key.modifiers.control || key.modifiers.platform;
                if !key.modifiers.alt
                    && ((command && key.key == "0")
                        || (!command
                            && (key.key == "!" || (key.modifiers.shift && key.key == "1"))))
                {
                    this.viewport = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(24.));
                if event.modifiers.control || event.modifiers.platform {
                    this.zoom(event.position, (f64::from(f32::from(delta.y)) * 0.01).exp());
                } else {
                    this.pan(delta);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if event.click_count == 2 {
                        this.viewport = None;
                    } else {
                        this.drag = Some(event.position);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(start) = this.drag {
                    if event.pressed_button != Some(MouseButton::Left) {
                        this.drag = None;
                        cx.notify();
                        return;
                    }
                    this.pan(event.position - start);
                    this.drag = Some(event.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.drag = None;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.drag = None;
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.bounds = bounds;
                            this.source
                                .paint_canvas(bounds, this.viewport(), window, cx);
                        });
                    },
                )
                .size_full(),
            )
    }
}
