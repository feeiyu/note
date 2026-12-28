//! Temporary canvas tools. Nothing here is a Scene preview: neither a
//! fading trail nor an eraser highlight is a draft for save/recovery.
use super::*;
use drawing::relations;
use std::collections::VecDeque;

type Position = [f64; 2];

pub(crate) enum Stroke {
    Eraser {
        trail: Trail,
        pending: relations::Selection,
        sweep: Option<Box<eraser::Sweep>>,
    },
    Laser(Trail),
}

impl DrawingEditor {
    pub(super) fn begin_pointer_stroke(&mut self, point: Position, cx: &mut Context<Self>) {
        let trail = Trail::new(point, cx.background_executor().now());
        self.gesture = Some(Gesture::Pointer(if self.tool == Tool::Eraser {
            Stroke::Eraser {
                trail,
                pending: HashSet::new(),
                sweep: None,
            }
        } else {
            Stroke::Laser(trail)
        }));
        cx.notify();
    }

    pub(super) fn update_pointer_stroke(&mut self, point: Position, alt: bool, cx: &App) {
        let Some(Gesture::Pointer(stroke)) = &mut self.gesture else {
            return;
        };
        let now = cx.background_executor().now();
        match stroke {
            Stroke::Eraser {
                trail,
                pending,
                sweep,
            } => {
                if sweep
                    .as_ref()
                    .is_some_and(|s| !s.is_current(self.document.scene()))
                {
                    self.cancel_gesture();
                    return;
                }
                if point == trail.last {
                    return;
                }
                let view = self.viewport;
                let visible = interaction::rectangle(
                    view.to_scene(self.bounds.origin, self.bounds),
                    view.to_scene(self.bounds.bottom_right(), self.bounds),
                );
                // A stationary click has its own hit rules and needs no index.
                let sweep = sweep.get_or_insert_with(|| {
                    Box::new(eraser::Sweep::new(
                        self.document.snapshot().scene,
                        visible.clone(),
                        view.zoom,
                    ))
                });
                sweep.update_view(visible, view.zoom);
                sweep.apply(pending, trail.last, point, alt);
                trail.push(point, now, ERASER);
            }
            Stroke::Laser(trail) => trail.push(point, now, LASER),
        }
    }

    pub(super) fn finish_pointer_stroke(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        cx.notify();
        if !self.editable() {
            self.cancel_gesture();
            return;
        }
        // A fast swipe can arrive as just down/up. Don't drop its last segment.
        let point = self.viewport.to_scene(event.position, self.bounds);
        self.update_pointer_stroke(point, event.modifiers.alt, cx);
        let Some(Gesture::Pointer(stroke)) = self.gesture.take() else {
            return;
        };
        match stroke {
            Stroke::Eraser {
                trail, mut pending, ..
            } => {
                if trail.samples.len() == 1 {
                    pending = eraser::click(self.document.scene(), point, self.viewport.zoom);
                }
                if !pending.is_empty() {
                    let mut scene = self.document.scene().clone();
                    relations::erase(&mut scene, &pending);
                    self.commit_prepared(scene, cx);
                }
            }
            Stroke::Laser(trail) => {
                // Keep strokes separate, including rapid successive clicks.
                if self.fading_lasers.len() == 64 {
                    self.fading_lasers.pop_front();
                }
                self.fading_lasers.push_back(trail);
            }
        }
    }

    pub(super) fn paint_pointer_tools(&mut self, hovered: bool, window: &mut Window, cx: &App) {
        if self.fading_lasers.is_empty() && !matches!(self.tool, Tool::Laser | Tool::Eraser) {
            return;
        }
        let now = cx.background_executor().now();
        let view = self.viewport;
        let bounds = self.bounds;
        // Unlike the web canvas, Note does not invert paper colors in dark
        // mode. Keep the trail visible against the actual paper.
        let paper = render::color(&self.scene().settings.background_color, 100);
        let dark = if paper.a == 0. {
            theme::theme(cx).is_dark
        } else {
            paper.l < 0.5
        };
        self.fading_lasers
            .retain(|trail| trail.paint(now, LASER, dark, view, bounds, window));
        let active = match &self.gesture {
            Some(Gesture::Pointer(Stroke::Eraser { trail, .. })) => {
                trail.paint(now, ERASER, dark, view, bounds, window)
            }
            Some(Gesture::Pointer(Stroke::Laser(trail))) => {
                trail.paint(now, LASER, dark, view, bounds, window)
            }
            _ => false,
        };
        if active || !self.fading_lasers.is_empty() {
            window.request_animation_frame();
        }
        if hovered
            && self.editable()
            && self.picker.is_none()
            && !self.space_pan
            && !matches!(self.gesture, Some(Gesture::Pan { .. }))
        {
            paint_cursor(self.tool, window.mouse_position(), dark, window);
        }
    }
}

// Excalidraw laserTrails.ts and eraser/index.ts: radius in screen pixels,
// quartic ease-out constrained by both age and distance in samples.
#[derive(Clone, Copy)]
struct TrailStyle {
    radius: f32,
    seconds: f32,
    samples: usize,
    streamline: f64,
    color: fn(bool) -> Rgba,
}

const ERASER: TrailStyle = TrailStyle {
    radius: 5.,
    seconds: 0.2,
    samples: 10,
    streamline: 0.2,
    color: |dark| rgba(if dark { 0xffffff33 } else { 0x00000033 }),
};
const LASER: TrailStyle = TrailStyle {
    radius: 2.,
    seconds: 1.,
    samples: 50,
    streamline: 0.4,
    color: |_| rgb(0xff0000),
};

impl TrailStyle {
    fn radius(self, age: f32, behind: usize) -> f32 {
        let decay = (age / self.seconds).max(behind as f32 / self.samples as f32);
        self.radius * (1. - decay.min(1.).powi(4))
    }
}

pub(crate) struct Trail {
    last: Position,
    samples: VecDeque<(Position, Instant)>,
}

impl Trail {
    fn new(point: Position, now: Instant) -> Self {
        Self {
            last: point,
            samples: VecDeque::from([(point, now)]),
        }
    }

    fn push(&mut self, point: Position, now: Instant, style: TrailStyle) {
        if self.last == point {
            return;
        }
        self.last = point;
        let previous = self.samples.back().unwrap().0;
        let smoothed =
            std::array::from_fn(|i| point[i] + (previous[i] - point[i]) * style.streamline);
        if self.samples.len() == style.samples {
            self.samples.pop_front();
        }
        self.samples.push_back((smoothed, now));
    }

    /// Return false once invisible, including when the mouse is held still.
    /// Store scene positions, so zoom and pan also move the fading strokes.
    fn paint(
        &self,
        now: Instant,
        style: TrailStyle,
        dark: bool,
        view: Viewport,
        bounds: Bounds<Pixels>,
        window: &mut Window,
    ) -> bool {
        let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
            fill_rule: FillRule::NonZero,
        }));
        let mut previous = None;
        let mut control = None;
        for (i, &(sample, time)) in self.samples.iter().enumerate() {
            let behind = self.samples.len() - 1 - i;
            let radius = style.radius((now - time).as_secs_f32(), behind);
            if radius <= 0. {
                continue;
            }
            let p = view.to_screen(if behind == 0 { self.last } else { sample }, bounds);
            // Midpoint quadratics keep sparse pointer events from leaving sharp
            // corners. Only smooth the visual trail, never the eraser hit path.
            if let Some((a, ar)) = previous
                && let Some((b, br)) = control
            {
                let end = if behind == 0 { p } else { (b + p) / 2. };
                let end_radius = if behind == 0 {
                    radius
                } else {
                    (br + radius) / 2.
                };
                let bend: Point<Pixels> = a - b * 2. + end;
                let steps = f32::from(bend.x)
                    .hypot(f32::from(bend.y))
                    .sqrt()
                    .ceil()
                    .clamp(1., 8.) as usize;
                for step in 1..=steps {
                    let t = step as f32 / steps as f32;
                    let u = 1. - t;
                    let at = a * (u * u) + b * (2. * u * t) + end * (t * t);
                    let r = ar * u + end_radius * t;
                    add_sample(&mut path, previous, at, r);
                    previous = Some((at, r));
                }
            } else if previous.is_none() || behind == 0 {
                add_sample(&mut path, previous, p, radius);
                previous = Some((p, radius));
                continue;
            }
            control = Some((p, radius));
        }
        if previous.is_none() {
            return false;
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, (style.color)(dark));
        }
        true
    }
}

/// A single nonzero fill keeps round joins and self-crossings translucent
/// without accumulating extra opacity at every sample.
fn add_sample(
    path: &mut PathBuilder,
    previous: Option<(Point<Pixels>, f32)>,
    p: Point<Pixels>,
    r: f32,
) {
    if let Some((a, ar)) = previous {
        let dx = f32::from(p.x - a.x);
        let dy = f32::from(p.y - a.y);
        let len = dx.hypot(dy);
        if len > 0. {
            let normal = point(px(-dy / len), px(dx / len));
            path.add_polygon(
                &[
                    a - normal * ar,
                    p - normal * r,
                    p + normal * r,
                    a + normal * ar,
                ],
                true,
            );
        }
    }
    let circle: [_; 12] = std::array::from_fn(|i| {
        let angle = i as f32 * std::f32::consts::TAU / 12.;
        p + point(px(angle.cos() * r), px(angle.sin() * r))
    });
    path.add_polygon(&circle, true);
}

/// GPUI provides a system crosshair, not custom cursor bitmaps. Paint the
/// tool feedback at the hotspot underneath it, clipped to the canvas.
fn paint_cursor(tool: Tool, p: Point<Pixels>, dark: bool, window: &mut Window) {
    let (radius, bg, border) = match tool {
        Tool::Eraser if dark => (5., 0x000000, 0xffffff),
        Tool::Eraser => (5., 0xffffff, 0x000000),
        Tool::Laser => (3., 0xff0000, 0xffffff),
        _ => return,
    };
    let r = px(radius);
    window.paint_quad(
        fill(Bounds::new(p - point(r, r), size(r * 2., r * 2.)), rgb(bg))
            .corner_radii(r)
            .border_widths(px(1.))
            .border_color(rgb(border)),
    );
    if tool == Tool::Laser {
        let at = |x, y| p + point(px(x), px(y));
        let ink = if dark { 0xffffff } else { 0x1b1b1f };
        let body = |pen: &mut PathBuilder| {
            pen.move_to(at(6., 10.));
            pen.line_to(at(10., 6.));
            pen.line_to(at(21., 17.));
            pen.curve_to(at(17., 21.), at(23., 23.));
            pen.close();
        };
        let mut fill = PathBuilder::fill();
        body(&mut fill);
        if let Ok(path) = fill.build() {
            window.paint_path(path, rgb(if dark { 0x1b1b1f } else { 0xffffff }));
        }
        let mut pen = PathBuilder::stroke(px(1.25));
        body(&mut pen);
        pen.move_to(at(17., 13.));
        pen.line_to(at(13., 17.));
        pen.move_to(at(4., 4.));
        pen.line_to(at(8., 8.));
        if let Ok(path) = pen.build() {
            window.paint_path(path, rgb(ink));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ERASER, Instant, LASER, Trail};

    #[test]
    fn fixed_screen_radii_decay_by_time_and_sample_count() {
        for (style, radius, duration, limit) in [(ERASER, 5., 0.2, 10), (LASER, 2., 1., 50)] {
            assert_eq!(style.radius(0., 0), radius);
            assert_eq!(style.radius(duration, 0), 0.);
            assert_eq!(style.radius(0., limit), 0.);
            assert_eq!(style.radius(duration / 2., 0), radius * 0.9375);
            assert_eq!(style.radius(0., limit / 2), radius * 0.9375);
            let now = Instant::now();
            let mut trail = Trail::new([0., 0.], now);
            for i in 1..1000 {
                trail.push([i as f64, 0.], now, style);
            }
            assert_eq!(trail.samples.len(), limit);
            assert_eq!(trail.last, [999., 0.]);
        }
    }
}
