//! Shared media viewer and its modal shell. Hosts choose where to mount it.
use crate::{DiagramImage, LoadedImage, RetiredImages};
use ::mermaid::Diagram;
use gpui::{prelude::*, *};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use ui::content_zoom::{self, Zoom};

const OVERLAY_CORNER_RADIUS: f32 = 8.;

#[derive(Default)]
struct Transform {
    zoom: Option<f32>,
    pan: Point<f32>,
}

impl Transform {
    fn fit(image: Size<f32>, viewport: Size<f32>) -> f32 {
        ((viewport.width - 48.).max(1.) / image.width)
            .min((viewport.height - 48.).max(1.) / image.height)
            .clamp(0.0001, 8.)
    }

    fn scale(&self, image: Size<f32>, viewport: Size<f32>) -> f32 {
        self.zoom.unwrap_or_else(|| Self::fit(image, viewport))
    }

    fn zoom_at(&mut self, factor: f32, anchor: Point<f32>, image: Size<f32>, viewport: Size<f32>) {
        if !factor.is_finite() || factor <= 0. {
            return;
        }
        let old = self.scale(image, viewport);
        let new = (old * factor).clamp(Self::fit(image, viewport).min(0.1), 8.);
        self.pan = anchor - (anchor - self.pan) * (new / old);
        self.zoom = Some(new);
        self.constrain(image, viewport);
    }

    fn constrain(&mut self, image: Size<f32>, viewport: Size<f32>) {
        let scale = self.scale(image, viewport);
        let limit_x = ((viewport.width + image.width * scale) / 2. - 32.).max(0.);
        let limit_y = ((viewport.height + image.height * scale) / 2. - 32.).max(0.);
        self.pan.x = self.pan.x.clamp(-limit_x, limit_x);
        self.pan.y = self.pan.y.clamp(-limit_y, limit_y);
    }
}

struct InspectionImage {
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
    vector: Option<Arc<::mermaid::Vector>>,
}

impl From<LoadedImage> for InspectionImage {
    fn from(loaded: LoadedImage) -> Self {
        Self {
            image: loaded.image,
            width: loaded.natural.0.max(1) as f32,
            height: loaded.natural.1.max(1) as f32,
            vector: None,
        }
    }
}

impl From<DiagramImage> for InspectionImage {
    fn from(image: DiagramImage) -> Self {
        Self {
            image: image.image,
            width: image.width,
            height: image.height,
            vector: Some(image.vector),
        }
    }
}

pub enum InspectorEvent {
    /// The host should remove the modal and restore its own focus.
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InspectorPlacement {
    /// Fill the host's document body and leave window commands available.
    Document,
    /// Show a scrim and a dismissible viewer over the host.
    Overlay,
}

/// Document editing, scrolling and tab ownership are deliberately absent.
pub struct Inspector {
    placement: InspectorPlacement,
    diagram: Option<Diagram>,
    // Taken on release before collecting the shared retirement queue.
    image: Option<InspectionImage>,
    retired: RetiredImages,
    focus: FocusHandle,
    transform: Transform,
    bounds: Option<Bounds<Pixels>>,
    drag: Option<(Point<Pixels>, Point<f32>)>,
    token: Arc<()>,
    last_change: Instant,
    raster_attempted: f32,
    device_scale: f32,
}

impl EventEmitter<InspectorEvent> for Inspector {}
impl Focusable for Inspector {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A detail render tied to both the view session and the source vector.
#[derive(Clone)]
pub struct DetailJob {
    token: Arc<()>,
    vector: Arc<::mermaid::Vector>,
    target: f32,
}

impl DetailJob {
    pub fn run(&self) -> Result<DiagramImage, i18n::Message> {
        ::mermaid::render_detail(self.vector.clone(), self.target).map(DiagramImage::from_raster)
    }
}

#[derive(Clone, Copy)]
enum Action {
    Zoom(Zoom),
    Fit,
    Actual,
    Close,
}

impl Inspector {
    pub fn for_diagram(
        diagram: Diagram,
        image: DiagramImage,
        retired: RetiredImages,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(
            InspectorPlacement::Overlay,
            Some(diagram),
            image.into(),
            retired,
            cx.focus_handle(),
            cx,
        )
    }

    pub fn for_image(
        image: LoadedImage,
        placement: InspectorPlacement,
        focus: FocusHandle,
        retired: RetiredImages,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(placement, None, image.into(), retired, focus, cx)
    }

    fn new(
        placement: InspectorPlacement,
        diagram: Option<Diagram>,
        image: InspectionImage,
        retired: RetiredImages,
        focus: FocusHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        content_zoom::init_shortcuts(cx);
        cx.on_release(|inspector, cx| {
            if let Some(image) = inspector.image.take() {
                inspector.retired.retire(image.image);
            }
            inspector.retired.collect(cx);
        })
        .detach();
        Self {
            placement,
            diagram,
            image: Some(image),
            retired,
            focus,
            transform: Transform::default(),
            bounds: None,
            drag: None,
            token: Arc::new(()),
            last_change: Instant::now(),
            raster_attempted: 0.,
            device_scale: 1.,
        }
    }

    pub fn diagram(&self) -> Option<&Diagram> {
        self.diagram.as_ref()
    }

    fn image(&self) -> &InspectionImage {
        self.image
            .as_ref()
            .expect("inspector image is present until release")
    }

    fn image_size(&self) -> Size<f32> {
        size(self.image().width, self.image().height)
    }

    pub fn natural_image_size(&self) -> (u32, u32) {
        // Use the decoded size, not the downsampled texture size.
        (self.image().width as u32, self.image().height as u32)
    }

    pub fn update_image(&mut self, image: LoadedImage, cx: &mut Context<Self>) {
        debug_assert!(self.diagram.is_none());
        self.replace_image(image.into());
        self.retired.collect(cx);
        cx.notify();
    }

    /// Replace a changed source/theme preview without downgrading a detail
    /// raster that was generated from the same vector.
    pub fn update_preview(&mut self, image: DiagramImage, cx: &mut Context<Self>) {
        if self
            .image()
            .vector
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &image.vector))
        {
            return;
        }
        self.replace_image(image.into());
        self.raster_attempted = 0.;
        self.last_change = Instant::now();
        cx.notify();
    }

    fn replace_image(&mut self, image: InspectionImage) {
        if let Some(old) = self.image.replace(image) {
            self.retired.retire(old.image);
        }
    }

    fn zoom(&mut self, factor: f32, position: Option<Point<Pixels>>) {
        let Some(bounds) = self.bounds else { return };
        let anchor = position.map(|p| p - bounds.center()).unwrap_or_default();
        self.transform.zoom_at(
            factor,
            point(f32::from(anchor.x), f32::from(anchor.y)),
            self.image_size(),
            bounds.size.map(f32::from),
        );
        self.last_change = Instant::now();
    }

    fn action(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::Close => cx.emit(InspectorEvent::Close),
            Action::Zoom(Zoom::In) => self.zoom(1.25, None),
            Action::Zoom(Zoom::Out) => self.zoom(0.8, None),
            Action::Fit => self.transform = Transform::default(),
            Action::Actual => {
                self.transform = Transform {
                    zoom: Some(1.),
                    pan: Point::default(),
                }
            }
        }
        self.last_change = Instant::now();
        cx.notify();
    }

    /// Handle the viewer's single-key controls, including during a host's modal input guard.
    pub fn key(&mut self, stroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        if stroke.modifiers.control || stroke.modifiers.platform || stroke.modifiers.alt {
            return false;
        }
        let action = match stroke.key.as_str() {
            "escape" if self.placement == InspectorPlacement::Overlay => Action::Close,
            "+" | "=" => Action::Zoom(Zoom::In),
            "-" => Action::Zoom(Zoom::Out),
            "0" => Action::Fit,
            "1" => Action::Actual,
            _ => return false,
        };
        self.action(action, cx);
        true
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        if self.bounds.is_none_or(|old| old.size != bounds.size)
            || self.device_scale != window.scale_factor()
        {
            self.last_change = Instant::now();
        }
        self.device_scale = window.scale_factor();
        self.bounds = Some(bounds);
        let viewport = bounds.size.map(f32::from);
        self.transform.constrain(self.image_size(), viewport);
        let scale = self.transform.scale(self.image_size(), viewport);
        let size = size(
            px(self.image().width * scale),
            px(self.image().height * scale),
        );
        let origin = bounds.center()
            + point(
                px(self.transform.pan.x) - size.width / 2.,
                px(self.transform.pan.y) - size.height / 2.,
            );
        let image = Bounds::new(origin, size);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window
                .paint_image(
                    image,
                    image,
                    Corners::default(),
                    self.image().image.clone(),
                    0,
                    false,
                )
                .ok();
        });
    }

    /// The host serializes jobs across close/reopen and runs them off-thread.
    pub fn next_detail(&mut self) -> Option<DetailJob> {
        let vector = self.image().vector.clone()?;
        let bounds = self.bounds?;
        if self.last_change.elapsed() < Duration::from_millis(150) {
            return None;
        }
        let target = (self
            .transform
            .scale(self.image_size(), bounds.size.map(f32::from))
            * self.device_scale
            * 1.5)
            .min(3200. / self.image().width)
            .min(3200. / self.image().height);
        let current = self.image().image.size(0).width.0 as f32 / self.image().width;
        if target <= current * 1.05 || target <= self.raster_attempted * 1.05 {
            return None;
        }
        self.raster_attempted = target;
        Some(DetailJob {
            token: self.token.clone(),
            vector,
            target,
        })
    }

    pub fn finish_detail(
        &mut self,
        job: DetailJob,
        result: Result<DiagramImage, i18n::Message>,
        cx: &mut Context<Self>,
    ) {
        let Ok(image) = result else { return };
        if Arc::ptr_eq(&job.token, &self.token)
            && self
                .image()
                .vector
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(&job.vector, current))
        {
            self.replace_image(image.into());
            cx.notify();
        } else {
            self.retired.retire(image.image);
        }
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let theme = theme::theme(cx);
        let zoom = self
            .bounds
            .map(|bounds| {
                format!(
                    "{:.0}%",
                    self.transform
                        .scale(self.image_size(), bounds.size.map(f32::from))
                        * 100.
                )
            })
            .unwrap_or_else(|| "…".to_owned());
        div()
            .absolute()
            .top_3()
            .right_3()
            .p_1()
            .gap_1()
            .flex()
            .items_center()
            .bg(rgb(theme.modal))
            .border_1()
            .border_color(rgb(theme.border))
            .rounded_lg()
            .font(ui::font(cx))
            .text_size(ui::u(12.))
            .text_color(rgb(theme.text))
            .cursor_default()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|inspector, _, window, cx| {
                    window.focus(&inspector.focus, cx);
                    cx.stop_propagation();
                }),
            )
            .children(
                [
                    ("mermaid-fit", None, Action::Fit),
                    (
                        "mermaid-zoom-in",
                        Some(ui::Icon::Plus),
                        Action::Zoom(Zoom::In),
                    ),
                    (
                        "mermaid-zoom-out",
                        Some(ui::Icon::Dash),
                        Action::Zoom(Zoom::Out),
                    ),
                    ("mermaid-close", Some(ui::Icon::Close), Action::Close),
                ]
                .into_iter()
                .filter(|(_, _, action)| {
                    self.placement == InspectorPlacement::Overlay
                        || !matches!(action, Action::Close)
                })
                .map(|(id, icon, action)| {
                    let label = match icon {
                        Some(icon) => icon.element(rgb(theme.text).into()).into_any_element(),
                        None => div()
                            .id("mermaid-zoom-label")
                            .debug_selector(|| "mermaid-zoom-label".into())
                            .min_w(ui::u(48.))
                            .h(ui::u(28.))
                            .text_size(ui::u(12.))
                            .line_height(ui::u(28.))
                            .text_center()
                            .child(zoom.clone())
                            .into_any_element(),
                    };
                    div()
                        .id(id)
                        .debug_selector(move || id.into())
                        .h(ui::u(28.))
                        .px_2()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(theme.button_hover)))
                        .child(label)
                        .on_click(cx.listener(move |inspector, _, _, cx| {
                            inspector.action(action, cx);
                            cx.stop_propagation();
                        }))
                }),
            )
    }
}

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::configure(window, cx);
        let theme = theme::theme(cx);
        let overlay = self.placement == InspectorPlacement::Overlay;
        let corner_radius = ui::scaled(OVERLAY_CORNER_RADIUS, cx);
        let entity = cx.entity();
        let cursor = if self.drag.is_some() {
            CursorStyle::ClosedHand
        } else {
            CursorStyle::OpenHand
        };
        div()
            .id("mermaid-inspector")
            .size_full()
            .flex()
            .when(overlay, |root| {
                root.absolute()
                    .inset_0()
                    .p_6()
                    .debug_selector(|| "media-overlay".into())
                    .bg(rgba(theme.scrim))
                    .occlude()
                    .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            })
            .track_focus(&self.focus)
            .key_context(content_zoom::CONTEXT)
            .on_action(cx.listener(|inspector, zoom: &Zoom, _, cx| {
                inspector.action(Action::Zoom(*zoom), cx)
            }))
            .on_key_down(cx.listener(|inspector, event: &KeyDownEvent, _, cx| {
                if inspector.key(&event.keystroke, cx)
                    || inspector.placement == InspectorPlacement::Overlay
                {
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .when(!overlay, |panel| panel.bg(rgb(theme.code_block)))
                    .when(overlay, |panel| {
                        panel
                            .debug_selector(|| "media-overlay-panel".into())
                            // Paint the outline in the same quad as the background
                            // so their antialiased edges share one silhouette.
                            .child(
                                canvas(
                                    |_, _, _| (),
                                    move |bounds, _, window, _| {
                                        window.paint_quad(
                                            fill(bounds, rgb(theme.code_block))
                                                .corner_radii(corner_radius)
                                                .border_widths(px(1.))
                                                .border_color(rgb(theme.border)),
                                        );
                                    },
                                )
                                .absolute()
                                .inset_0(),
                            )
                            // GPUI clips descendants to a rectangle. Inset it
                            // so even a zoomed image stays within the rounded rim.
                            .p(corner_radius / 2. + px(1.))
                    })
                    .overflow_hidden()
                    .child(
                        div()
                            .id("mermaid-inspector-stage")
                            .debug_selector(|| "mermaid-inspector-stage".into())
                            .flex_1()
                            .min_h_0()
                            .cursor(cursor)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|inspector, event: &MouseDownEvent, window, cx| {
                                    window.focus(&inspector.focus, cx);
                                    inspector.drag =
                                        Some((event.position, inspector.transform.pan));
                                    cx.notify();
                                    cx.stop_propagation();
                                }),
                            )
                            .on_mouse_move(cx.listener(
                                |inspector, event: &MouseMoveEvent, _, cx| {
                                    if let Some((start, pan)) = inspector.drag
                                        && let Some(bounds) = inspector.bounds
                                    {
                                        let delta = event.position - start;
                                        inspector.transform.pan =
                                            pan + point(f32::from(delta.x), f32::from(delta.y));
                                        inspector.transform.constrain(
                                            inspector.image_size(),
                                            bounds.size.map(f32::from),
                                        );
                                        cx.notify();
                                    }
                                },
                            ))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|inspector, _, _, cx| {
                                    inspector.drag = None;
                                    cx.notify();
                                }),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|inspector, _, _, cx| {
                                    inspector.drag = None;
                                    cx.notify();
                                }),
                            )
                            .on_scroll_wheel(cx.listener(
                                |inspector, event: &ScrollWheelEvent, _, cx| {
                                    // Same 34px wheel line unit as before; independent of document layout.
                                    let delta = f32::from(event.delta.pixel_delta(px(34.)).y);
                                    inspector.zoom(
                                        (delta / 200.).clamp(-1., 1.).exp(),
                                        Some(event.position),
                                    );
                                    cx.notify();
                                    cx.stop_propagation();
                                },
                            ))
                            .child(
                                canvas(
                                    |_, _, _| (),
                                    move |bounds, _, window, cx| {
                                        entity.update(cx, |inspector, cx| {
                                            let resized = inspector
                                                .bounds
                                                .is_none_or(|old| old.size != bounds.size);
                                            inspector.paint(bounds, window);
                                            if resized {
                                                cx.notify();
                                            }
                                        });
                                    },
                                )
                                .size_full(),
                            ),
                    )
                    .child(self.toolbar(cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Inspector, InspectorPlacement, Transform};
    use crate::{LoadedImage, RetiredImages};
    use gpui::{App, AppContext, Bounds, IntoElement, MouseButton, RenderImage, point, px, size};
    use std::sync::Arc;

    fn sample_image() -> LoadedImage {
        LoadedImage {
            image: Arc::new(RenderImage::new(vec![image::Frame::new(
                image::RgbaImage::new(800, 400),
            )])),
            natural: (800, 400),
        }
    }

    #[gpui::test]
    fn zoom_shortcuts_use_viewer_controls_in_both_placements(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for placement in [InspectorPlacement::Document, InspectorPlacement::Overlay] {
            let (view, visual) = cx.add_window_view(|window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                Inspector::for_image(
                    sample_image(),
                    placement,
                    focus,
                    RetiredImages::default(),
                    cx,
                )
            });
            visual.simulate_resize(size(px(1000.), px(600.)));
            visual.run_until_parked();
            let scale = |inspector: &Inspector, _: &App| {
                inspector.transform.scale(
                    inspector.image_size(),
                    inspector.bounds.unwrap().size.map(f32::from),
                )
            };
            let fit = view.read_with(visual, scale);
            for (key, expected) in [
                ("ctrl-=", fit * 1.25),
                ("ctrl-shift-=", fit * 1.25 * 1.25),
                ("ctrl--", fit * 1.25),
                ("cmd--", fit),
                ("ctrl-alt-=", fit),
                ("1", 1.),
                ("ctrl-+", 1.25),
                ("-", 1.),
                ("+", 1.25),
                ("0", fit),
                #[cfg(target_os = "linux")]
                ("ctrl-add", fit * 1.25),
                #[cfg(target_os = "linux")]
                ("ctrl-subtract", fit),
            ] {
                visual.simulate_keystrokes(key);
                assert!(
                    (view.read_with(visual, scale) - expected).abs() < 0.0001,
                    "{key}"
                );
            }
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn floating_controls_and_drag_release(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (view, visual) = cx.add_window_view(|_, cx| {
            Inspector::for_image(
                sample_image(),
                InspectorPlacement::Overlay,
                cx.focus_handle(),
                RetiredImages::default(),
                cx,
            )
        });
        visual.simulate_resize(size(px(1000.), px(600.)));
        for _ in 0..2 {
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                view.clone().into_any_element()
            });
        }
        let stage = visual.update(|_, cx| view.read(cx).bounds.unwrap());
        let panel = visual.debug_bounds("media-overlay-panel").unwrap();
        let inset = px(super::OVERLAY_CORNER_RADIUS / 2. + 1.);
        assert_eq!(stage, panel.inset(inset));
        let fit = visual.debug_bounds("mermaid-fit").unwrap();
        let zoom_in = visual.debug_bounds("mermaid-zoom-in").unwrap();
        let zoom_out = visual.debug_bounds("mermaid-zoom-out").unwrap();
        let close = visual.debug_bounds("mermaid-close").unwrap();
        let label = visual.debug_bounds("mermaid-zoom-label").unwrap();
        assert_eq!(label.size.height, px(28.));
        assert_eq!(label.center().y, fit.center().y);
        assert!(stage.contains(&fit.center()) && stage.contains(&close.center()));
        assert!(fit.right() <= zoom_in.left() && zoom_in.right() <= zoom_out.left());
        assert!(zoom_out.right() <= close.left());
        let start = stage.center();
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.update(|_, cx| assert!(view.read(cx).drag.is_some()));
        visual.simulate_mouse_move(
            start + point(px(40.), px(20.)),
            MouseButton::Left,
            Default::default(),
        );
        visual.simulate_mouse_up(point(px(0.), px(0.)), MouseButton::Left, Default::default());
        visual.update(|_, cx| {
            let inspector = view.read(cx);
            assert!(inspector.drag.is_none());
            assert_eq!(inspector.transform.pan, point(40., 20.));
        });
        for button in [zoom_in, fit] {
            visual.simulate_mouse_down(button.center(), MouseButton::Left, Default::default());
            visual.update(|_, cx| assert!(view.read(cx).drag.is_none()));
            visual.simulate_mouse_up(button.center(), MouseButton::Left, Default::default());
        }
        visual.update(|_, cx| {
            let inspector = view.read(cx);
            assert!(inspector.transform.zoom.is_none());
            assert_eq!(inspector.transform.pan, point(0., 0.));
        });
    }

    #[test]
    fn zoom_keeps_pointer_anchor_and_reset_fits_after_resize() {
        let image = size(800., 400.);
        let viewport = size(1200., 800.);
        let mut view = Transform {
            zoom: Some(1.),
            pan: point(20., -10.),
        };
        let anchor = point(100., 80.);
        let before = (anchor - view.pan) * (1. / view.scale(image, viewport));
        view.zoom_at(1.5, anchor, image, viewport);
        let after = (anchor - view.pan) * (1. / view.scale(image, viewport));
        assert!((before.x - after.x).abs() < 0.001);
        assert!((before.y - after.y).abs() < 0.001);
        view = Transform::default();
        assert!(view.scale(image, size(600., 400.)) < view.scale(image, viewport));
    }

    #[test]
    fn zoom_and_pan_are_bounded() {
        let mut view = Transform::default();
        let image = size(800., 400.);
        let viewport = size(1000., 600.);
        view.zoom_at(1e9, point(0., 0.), image, viewport);
        assert_eq!(view.zoom, Some(8.));
        view.zoom_at(1e-9, point(0., 0.), image, viewport);
        assert_eq!(view.zoom, Some(0.1));
        view.pan = point(1e9, -1e9);
        view.constrain(image, viewport);
        assert!(view.pan.x < 1000. && view.pan.y > -1000.);
    }

    #[gpui::test]
    fn raster_inspection_does_not_request_vector_jobs(cx: &mut gpui::TestAppContext) {
        let view = cx.new(|cx| {
            Inspector::for_image(
                sample_image(),
                InspectorPlacement::Document,
                cx.focus_handle(),
                RetiredImages::default(),
                cx,
            )
        });
        view.update(cx, |inspector, cx| {
            inspector.bounds = Some(Bounds::new(
                point(px(0.), px(0.)),
                size(px(1000.), px(600.)),
            ));
            inspector.action(Action::Actual, cx);
            assert!(inspector.next_detail().is_none());
        });
    }

    #[gpui::test]
    fn detail_results_are_session_and_vector_scoped(cx: &mut gpui::TestAppContext) {
        use crate::DiagramImage;
        use ::mermaid::{Diagram, Palette};
        use std::time::Duration;

        let diagram = Diagram {
            lines: 0..4,
            bytes: 0..20,
            content_start: 3,
            source: "flowchart LR\nA-->B".into(),
        };
        let picture = || {
            DiagramImage::from_raster(
                ::mermaid::render(
                    &diagram.source,
                    Palette {
                        dark: true,
                        background: 0,
                        surface: 0,
                        secondary: 0,
                        hover: 0,
                        text: 0xffffff,
                        border: 0xffffff,
                        border_variant: 0xffffff,
                        accents: [0xffffff; 8],
                    },
                )
                .unwrap(),
            )
        };
        let original = picture();
        let view = cx.new(|cx| {
            Inspector::for_diagram(
                diagram.clone(),
                original.clone(),
                RetiredImages::default(),
                cx,
            )
        });
        let job = view.update(cx, |inspector, _| {
            inspector.bounds = Some(Bounds::new(
                point(px(0.), px(0.)),
                size(px(1000.), px(600.)),
            ));
            inspector.transform.zoom = Some(8.);
            inspector.last_change -= Duration::from_millis(151);
            let job = inspector.next_detail().unwrap();
            assert!(
                inspector.next_detail().is_none(),
                "same target is attempted only once"
            );
            assert!(job.target * inspector.image().width <= 3200.);
            assert!(job.target * inspector.image().height <= 3200.);
            job
        });
        let detail = job.run().unwrap();
        let detail_id = detail.image.id;
        view.update(cx, |inspector, cx| {
            inspector.finish_detail(job.clone(), Ok(detail.clone()), cx);
            assert_eq!(inspector.image().image.id, detail_id);
            inspector.update_preview(original.clone(), cx);
            assert_eq!(
                inspector.image().image.id,
                detail_id,
                "base cache must not downgrade detail"
            );

            let changed = picture(); // Same text, but a new vector (also models theme changes).
            let changed_id = changed.image.id;
            inspector.update_preview(changed, cx);
            inspector.finish_detail(job.clone(), Ok(detail.clone()), cx);
            assert_eq!(
                inspector.image().image.id,
                changed_id,
                "old vector completion must be ignored"
            );
        });
        let reopened = cx.new(|cx| {
            Inspector::for_diagram(
                diagram.clone(),
                original.clone(),
                RetiredImages::default(),
                cx,
            )
        });
        reopened.update(cx, |inspector, cx| {
            inspector.finish_detail(job, Ok(detail), cx);
            assert_eq!(
                inspector.image().image.id,
                original.image.id,
                "old session must not replace reopened view"
            );
        });
    }

    #[gpui::test]
    fn release_drops_the_view_reference_before_collecting_images(cx: &mut gpui::TestAppContext) {
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::new(1, 1),
        )]));
        let weak = Arc::downgrade(&image);
        let queue = RetiredImages::default();
        let view = cx.new(|cx| {
            Inspector::for_image(
                LoadedImage {
                    image,
                    natural: (1, 1),
                },
                InspectorPlacement::Overlay,
                cx.focus_handle(),
                queue.clone(),
                cx,
            )
        });
        // Entity releases are flushed at the end of an App update, not by
        // merely parking the background executor.
        cx.update(|_| drop(view));
        cx.run_until_parked();
        assert!(
            weak.upgrade().is_none(),
            "release must not leave the image in the shared queue"
        );
    }
}
