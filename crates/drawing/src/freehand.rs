//! Bounded freehand samples and a shared pressure-aware outline for paint/hits.
use crate::{Element, ElementKind, FreeDraw, Geometry, StrokeOptions, StrokeVariability};

pub const MAX_POINTS: usize = 16_384;

pub fn element(id: String, points: &[[f64; 2]]) -> Element {
    let start = points[0];
    let local: Vec<_> = points
        .iter()
        .map(|p| [p[0] - start[0], p[1] - start[1]])
        .collect();
    let bounds = crate::linear::point_bounds(&local);
    Element::new(
        id,
        Geometry {
            x: start[0],
            y: start[1],
            width: bounds.width,
            height: bounds.height,
        },
        ElementKind::FreeDraw(FreeDraw {
            points: local,
            pressures: Vec::new(),
            simulate_pressure: true,
            stroke_options: StrokeOptions {
                variability: StrokeVariability::Variable,
                streamline: 0.5,
            },
        }),
    )
}

pub fn is_loop(element: &Element) -> bool {
    matches!(&element.kind, ElementKind::FreeDraw(stroke)
        if crate::linear::points_form_loop(&stroke.points))
}

/// Fill the centerline, never the narrow polygon used to paint the ink.
/// Closing this transient contour leaves samples, pressures and stroke caps intact.
pub fn fill_outline(element: &Element) -> Vec<[f64; 2]> {
    if !is_loop(element) {
        return Vec::new();
    }
    let mut points = centerline(element);
    if points.last() != points.first() {
        points.push(points[0]);
    }
    points
}

/// The bucket also needs the smoothed path of open strokes.
pub(crate) fn centerline(element: &Element) -> Vec<[f64; 2]> {
    let ElementKind::FreeDraw(stroke) = &element.kind else {
        unreachable!()
    };
    let center = crate::geometry::center(element);
    samples(stroke, element.style.stroke_width)
        .into_iter()
        .map(|(p, _)| {
            crate::geometry::rotate_point(
                [p[0] + element.geometry.x, p[1] + element.geometry.y],
                center,
                element.angle,
            )
        })
        .collect()
}

fn samples(stroke: &FreeDraw, width: f64) -> Vec<([f64; 2], f64)> {
    if stroke.points.is_empty() {
        return Vec::new();
    }
    let mut samples = Vec::with_capacity(stroke.points.len());
    let mut previous = stroke.points[0];
    let mut pressure = 0.5;
    for (i, &raw) in stroke.points.iter().enumerate() {
        let amount = 1. - 0.75 * stroke.stroke_options.streamline;
        let p = if i + 1 == stroke.points.len() {
            raw
        } else {
            [
                previous[0] + (raw[0] - previous[0]) * amount,
                previous[1] + (raw[1] - previous[1]) * amount,
            ]
        };
        let distance = (p[0] - previous[0]).hypot(p[1] - previous[1]);
        pressure = if stroke.simulate_pressure {
            pressure * 0.8 + (1. - distance / (width * 8.).max(1.)).clamp(0.1, 1.) * 0.2
        } else {
            stroke.pressures.get(i).copied().unwrap_or(0.5)
        };
        let radius = width
            * if stroke.stroke_options.variability == StrokeVariability::Constant {
                0.5
            } else {
                0.25 + pressure * 0.75
            };
        if samples.last().is_none_or(|(last, _)| *last != p) {
            samples.push((p, radius));
        }
        previous = p;
    }
    samples
}

/// A smoothed centerline with round caps. This native outline is intentionally
/// not a pixel-identical implementation of Excalidraw's perfect-freehand.
pub fn outline(element: &Element) -> Vec<[f64; 2]> {
    let ElementKind::FreeDraw(stroke) = &element.kind else {
        return Vec::new();
    };
    let samples = samples(stroke, element.style.stroke_width);
    if samples.is_empty() {
        return Vec::new();
    }
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut angles = Vec::new();
    for (i, &(p, radius)) in samples.iter().enumerate() {
        let a = samples[i.saturating_sub(1)].0;
        let b = samples[(i + 1).min(samples.len() - 1)].0;
        let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
        angles.push(angle);
        left.push([p[0] - angle.sin() * radius, p[1] + angle.cos() * radius]);
        right.push([p[0] + angle.sin() * radius, p[1] - angle.cos() * radius]);
    }
    let cap = |p: [f64; 2], radius: f64, angle: f64| {
        (0..=12).map(move |i| {
            let a = angle + std::f64::consts::FRAC_PI_2 - i as f64 * std::f64::consts::PI / 12.;
            [p[0] + a.cos() * radius, p[1] + a.sin() * radius]
        })
    };
    let &(end, radius) = samples.last().unwrap();
    left.extend(cap(end, radius, *angles.last().unwrap()));
    left.extend(right.into_iter().rev());
    left.extend(cap(
        samples[0].0,
        samples[0].1,
        angles[0] + std::f64::consts::PI,
    ));
    left.push(left[0]);
    let center = crate::geometry::center(element);
    left.into_iter()
        .map(|p| {
            crate::geometry::rotate_point(
                [p[0] + element.geometry.x, p[1] + element.geometry.y],
                center,
                element.angle,
            )
        })
        .collect()
}
