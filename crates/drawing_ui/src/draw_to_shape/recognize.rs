//! Single-stroke classifier. Feature definitions, prototypes and thresholds
//! follow Excalidraw's convertToShape.ts (see THIRD_PARTY_NOTICES.txt).
use drawing::{
    geometry,
    linear::{Point, distance, point_bounds},
};

const SAMPLES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shape {
    Rectangle,
    Diamond,
    Ellipse,
    Line(Point),
    Arrow(Point),
}

pub(super) fn recognize(points: &[Point], zoom: f64) -> Option<Shape> {
    if points.len() < 3 {
        return None;
    }
    let bounds = point_bounds(points);
    if bounds.width.max(bounds.height) * zoom < 25. {
        return None;
    }
    let samples = resample(points);
    let start = points[0];
    let end = *points.last()?;
    if distance(start, end) <= 0.15 * length(&samples) {
        return closed(&samples);
    }

    if !is_arrow(&samples)? {
        return Some(Shape::Line(end));
    }
    // The last point normally lies on a wing. Pick the original sample
    // closest to the bounding-box corner farthest from the pen-down point.
    let corner = [bounds.x, bounds.y];
    let size = [bounds.width, bounds.height];
    let ideal = std::array::from_fn(|i| {
        if start[i] <= corner[i] + size[i] / 2. {
            corner[i] + size[i]
        } else {
            corner[i]
        }
    });
    let tip = *points
        .iter()
        .min_by(|&&a, &&b| distance(a, ideal).total_cmp(&distance(b, ideal)))?;
    // Unlike the screen-space size gate, the minimum arrow length is in scene units.
    Some(if distance(start, tip) < 60. {
        Shape::Line(tip)
    } else {
        Shape::Arrow(tip)
    })
}

fn length(points: &[Point]) -> f64 {
    points.windows(2).map(|p| distance(p[0], p[1])).sum()
}

// Sample by arc length so slowing down at a corner doesn't change the
// distribution. Interpolate from the original edge even for sparse drags.
fn resample(points: &[Point]) -> [Point; SAMPLES] {
    let step = length(points) / (SAMPLES - 1) as f64;
    let mut samples = [points[0]; SAMPLES];
    let mut next = 1;
    let mut offset = 0.;
    for edge in points.windows(2) {
        let (a, b) = (edge[0], edge[1]);
        let span = distance(a, b);
        if span == 0. {
            continue;
        }
        while next < SAMPLES - 1 && step * next as f64 <= offset + span {
            let t = (step * next as f64 - offset) / span;
            samples[next] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
            next += 1;
        }
        offset += span;
    }
    samples[SAMPLES - 1] = points[points.len() - 1];
    samples
}

fn centered(points: &[Point; SAMPLES]) -> [Point; SAMPLES] {
    let mean: Point =
        std::array::from_fn(|i| points.iter().map(|p| p[i]).sum::<f64>() / SAMPLES as f64);
    points.map(|[x, y]| [x - mean[0], y - mean[1]])
}

/// None rejects bent/scribbled strokes; otherwise the skew along the axis
/// of greatest variance separates a retraced arrowhead from a plain line.
fn is_arrow(points: &[Point; SAMPLES]) -> Option<bool> {
    let start = points[0];
    let tip = *points
        .iter()
        .max_by(|&&a, &&b| distance(a, start).total_cmp(&distance(b, start)))?;
    let span = distance(start, tip);
    if points.iter().any(|&p| {
        distance(p, tip) > 0.5 * span && geometry::segment_distance(p, start, tip) > 0.15 * span
    }) {
        return None;
    }

    let centered = centered(points);
    let [xx, xy, yy] = centered.iter().fold([0.; 3], |[xx, xy, yy], &[x, y]| {
        [xx + x * x, xy + x * y, yy + y * y]
    });
    let diff = (xx - yy).hypot(2. * xy);
    let major = (xx + yy + diff) / 2.;
    let minor = (xx + yy - diff) / 2.;
    if major <= 0. || minor > 0.25 * major {
        return None;
    }
    let (sin, cos) = (0.5 * (2. * xy).atan2(xx - yy)).sin_cos();
    let sigma = (major / SAMPLES as f64).sqrt();
    let skew = centered
        .iter()
        .map(|[x, y]| ((x * cos + y * sin) / sigma).powi(3))
        .sum::<f64>()
        / SAMPLES as f64;
    Some(skew.abs() >= 0.3)
}

fn closed(points: &[Point; SAMPLES]) -> Option<Shape> {
    let bounds = point_bounds(points);
    if bounds.width == 0. || bounds.height == 0. {
        return None;
    }
    let fill = hull_area(points) / (bounds.width * bounds.height);
    let corners = corner_share(points);
    let centered = centered(points);
    let kurtosis = |axis: usize| {
        let sum2 = centered.iter().map(|p| p[axis].powi(2)).sum::<f64>();
        let sum4 = centered.iter().map(|p| p[axis].powi(4)).sum::<f64>();
        SAMPLES as f64 * sum4 / sum2.powi(2)
    };
    let product = kurtosis(0) * kurtosis(1);

    // Hull fill alone confuses a tapered rectangle with an ellipse.
    // Also compare how concentrated the turns and the axis projections are.
    let mut nearest = None;
    let mut best = 1.5_f64.powi(2);
    for (shape, area, turn, k) in [
        (Shape::Rectangle, 1., 0.95, 1.83),
        (Shape::Diamond, 0.5, 0.95, 3.24),
        (Shape::Ellipse, std::f64::consts::FRAC_PI_4, 0.55, 2.25),
    ] {
        let score = ((fill - area) / 0.2).powi(2)
            + ((corners - turn) / 0.2).powi(2)
            + ((product - k) / 0.7).powi(2);
        if score < best {
            nearest = Some(shape);
            best = score;
        }
    }
    nearest
}

fn cross(a: Point, b: Point, c: Point) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn hull_area(points: &[Point; SAMPLES]) -> f64 {
    let mut sorted = *points;
    sorted.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let mut hull = Vec::with_capacity(SAMPLES + 1);
    for _ in 0..2 {
        let base = hull.len();
        for &p in &sorted {
            while hull.len() >= base + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.
            {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
        sorted.reverse();
    }
    hull[1..]
        .windows(2)
        .map(|p| cross(hull[0], p[0], p[1]))
        .sum::<f64>()
        / 2.
}

fn corner_share(points: &[Point; SAMPLES]) -> f64 {
    // Don't wrap around the pen lift: a small gap isn't an extra corner.
    const RADIUS: usize = 3;
    let mut turns = [0.; SAMPLES - 2 * RADIUS];
    for (turn, span) in turns.iter_mut().zip(points.windows(2 * RADIUS + 1)) {
        let (a, b, c) = (span[0], span[RADIUS], span[2 * RADIUS]);
        let dot = (b[0] - a[0]) * (c[0] - b[0]) + (b[1] - a[1]) * (c[1] - b[1]);
        *turn = cross(a, b, c).atan2(dot).abs();
    }
    let total = turns.iter().sum::<f64>();
    if total == 0. {
        return 0.;
    }
    for _ in 0..4 {
        let peak = (0..turns.len())
            .max_by(|&i, &j| turns[i].total_cmp(&turns[j]))
            .unwrap();
        let end = (peak + RADIUS + 1).min(turns.len());
        turns[peak.saturating_sub(RADIUS)..end].fill(0.);
    }
    1. - turns.iter().sum::<f64>() / total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uneven_speed_round_corners_and_open_gap() {
        let mut rectangle = vec![[0., 0.]; 10];
        rectangle.extend((0..100).map(|i| [i as f64, 0.]));
        rectangle.extend([[180., 3.], [170., 120.], [-2., 118.], [2., 28.]]);
        assert_eq!(recognize(&rectangle, 1.), Some(Shape::Rectangle));
        let bucket = [[0., 0.], [115., 2.], [92., 150.], [21., 150.], [0., 0.]];
        assert_eq!(recognize(&bucket, 1.), Some(Shape::Rectangle));
        let diamond = [[3., -90.], [150., 2.], [-3., 90.], [-147., 0.], [0., -88.]];
        assert_eq!(recognize(&diamond, 1.), Some(Shape::Diamond));
        for (exponent, shape) in [(1., Shape::Ellipse), (0.5, Shape::Rectangle)] {
            let outline: Vec<_> = (0..=80)
                .map(|i| {
                    let (y, x) = (std::f64::consts::TAU * i as f64 / 80.).sin_cos();
                    [
                        x.signum() * x.abs().powf(exponent) * 100.,
                        y.signum() * y.abs().powf(exponent) * 70.,
                    ]
                })
                .collect();
            assert_eq!(recognize(&outline, 1.), Some(shape));
        }
    }

    #[test]
    fn rotated_wobbly_ellipses_lines_and_arrows() {
        for angle in [0., 0.3, 1.2, std::f64::consts::FRAC_PI_2, 2.5, 4.7] {
            let transform = |p| geometry::rotate_point(p, [50., 75.], angle);
            let ellipse: Vec<_> = (0..=90)
                .map(|i| {
                    let (y, x) = (std::f64::consts::TAU * i as f64 / 90.).sin_cos();
                    transform([150. * x + (i as f64).sin(), 75. * y])
                })
                .collect();
            assert_eq!(recognize(&ellipse, 1.), Some(Shape::Ellipse));
            let mut stroke = vec![
                transform([0., 0.]),
                transform([100., 2.]),
                transform([200., -1.]),
                transform([300., 0.]),
            ];
            let tip = stroke[3];
            assert_eq!(recognize(&stroke, 1.), Some(Shape::Line(tip)));
            for length in [45., 90., 135.] {
                let base = 300. - length * 0.866;
                stroke.truncate(4);
                stroke.extend([
                    transform([base, length / 2.]),
                    tip,
                    transform([base, -length / 2.]),
                ]);
                assert_eq!(
                    recognize(&stroke, 1.),
                    Some(Shape::Arrow(tip)),
                    "angle {angle}, head {length}"
                );
            }
        }
    }

    #[test]
    fn rejects_bends_but_accepts_bowed_lines_and_applies_size_gates() {
        assert_eq!(recognize(&[[0., 0.]; 10], 1.), None);
        assert_eq!(recognize(&[[0., 0.], [300., 0.]], 1.), None);
        assert_eq!(recognize(&[[0., 0.], [0., 150.], [150., 150.]], 1.), None);
        assert_eq!(recognize(&[[0., 60.], [60., 120.], [200., 0.]], 1.), None);
        let line = [[0., 0.], [50., 7.], [100., 0.]];
        assert_eq!(recognize(&line, 0.24), None);
        assert_eq!(recognize(&line, 0.25), Some(Shape::Line(line[2])));
        let arrow = [[0., 0.], [50., 0.], [38., 7.], [50., 0.], [38., -7.]];
        assert_eq!(recognize(&arrow, 4.), Some(Shape::Line(arrow[1])));
    }
}
