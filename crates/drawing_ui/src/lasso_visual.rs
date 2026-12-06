//! Screen-space lasso presentation, independent of selection geometry.
//! Reference: Excalidraw's lasso/index.ts, animatedTrail.ts and css/theme.scss.
pub(crate) const FILL_ALPHA: f32 = 0.05;
pub(crate) const DASH: f64 = 7.;
const DASH_OFFSET: f64 = 10.;

pub(crate) fn color(dark: bool) -> u32 {
    if dark { 0xb4b0ff } else { 0x6965db }
}

type Point = [f64; 2];

/// CPU-prepared meshes. The canvas only submits these; it does not tessellate.
pub(crate) struct Mesh {
    pub fill: gpui::Path<gpui::Pixels>,
    pub stroke: gpui::Path<gpui::Pixels>,
}

pub(crate) fn prepare(points: &[Point]) -> Result<Mesh, String> {
    use gpui::{FillOptions, FillRule, PathBuilder, PathStyle, point, px};
    let contour = contour(points);
    let mut fill = PathBuilder::fill().with_style(PathStyle::Fill(
        FillOptions::default().with_fill_rule(FillRule::NonZero),
    ));
    for (i, p) in contour.iter().enumerate() {
        let p = point(px(p[0] as f32), px(p[1] as f32));
        if i == 0 {
            fill.move_to(p);
        } else {
            fill.line_to(p);
        }
    }
    fill.close();
    let mut stroke = PathBuilder::stroke(px(1.));
    dashes(&contour, |p, move_to| {
        let p = point(px(p[0] as f32), px(p[1] as f32));
        if move_to {
            stroke.move_to(p);
        } else {
            stroke.line_to(p);
        }
    });
    Ok(Mesh {
        fill: fill.build().map_err(|e| e.to_string())?,
        stroke: stroke.build().map_err(|e| e.to_string())?,
    })
}

fn lerp(a: Point, b: Point, t: f64) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn distance_squared(p: Point, a: Point, b: Point) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let length = d[0] * d[0] + d[1] * d[1];
    let t = if length == 0. {
        0.
    } else {
        (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / length).clamp(0., 1.)
    };
    let closest = lerp(a, b, t);
    (p[0] - closest[0]).powi(2) + (p[1] - closest[1]).powi(2)
}

/// Iterative Ramer–Douglas–Peucker, applied only to presentation coordinates.
/// A subpixel error budget avoids feeding thousands of nearly collinear edges
/// into the fill tessellator when the pointer repeatedly circles the same area.
fn simplify(points: &[Point], tolerance: f64) -> Vec<Point> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0, points.len() - 1)];
    while let Some((start, end)) = stack.pop() {
        let mut farthest = None;
        let mut distance = tolerance * tolerance;
        for i in start + 1..end {
            let candidate = distance_squared(points[i], points[start], points[end]);
            if candidate > distance {
                distance = candidate;
                farthest = Some(i);
            }
        }
        if let Some(i) = farthest {
            keep[i] = true;
            stack.extend([(start, i), (i, end)]);
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(&p, keep)| keep.then_some(p))
        .collect()
}

/// Streamline the pointer trail (upstream: 0.4), then use midpoint
/// quadratics rather than sharp straight-line joins. Flatten in screen units
/// so both the fill and the static outline follow exactly the same contour.
pub(crate) fn contour(points: &[Point]) -> Vec<Point> {
    let Some(&first) = points.first() else {
        return Vec::new();
    };
    let mut smooth = vec![first];
    for &point in &points[1..] {
        let previous = *smooth.last().unwrap();
        if point != previous {
            smooth.push(lerp(previous, point, 0.6));
        }
    }
    if smooth.len() < 3 {
        return Vec::new();
    }
    let mut result = vec![first];
    for i in 1..smooth.len() - 1 {
        let start = *result.last().unwrap();
        let control = smooth[i];
        let end = lerp(control, smooth[i + 1], 0.5);
        // Quadratic interpolation error is bounded by |P0 - 2P1 + P2| / (4n²).
        // Curvature, not travel distance, determines the tessellation density.
        let curvature =
            (start[0] - 2. * control[0] + end[0]).hypot(start[1] - 2. * control[1] + end[1]);
        let steps = (curvature / (4. * 0.25)).sqrt().ceil().clamp(1., 128.) as usize;
        for step in 1..=steps {
            let t = step as f64 / steps as f64;
            result.push(lerp(lerp(start, control, t), lerp(control, end, t), t));
        }
    }
    // SVG Z closes the smoothed trail with a straight edge, also dashed.
    result.push(first);
    simplify(&result, 0.25)
}

/// SVG stroke-dasharray="7 7", fixed stroke-dashoffset="10".
/// Upstream sets begin="indefinite"; its offset animation does not auto-start.
/// Stream move/line commands to the caller without allocating one Vec per dash.
pub(crate) fn dashes(contour: &[Point], mut emit: impl FnMut(Point, bool)) {
    let mut phase = DASH_OFFSET.rem_euclid(2. * DASH);
    let mut pen_down = false;
    for edge in contour.windows(2) {
        let [a, b] = [edge[0], edge[1]];
        let length = (b[0] - a[0]).hypot(b[1] - a[1]);
        let mut distance = 0.;
        while distance < length {
            let drawing = phase < DASH;
            let remaining = if drawing {
                DASH - phase
            } else {
                2. * DASH - phase
            };
            let step = remaining.min(length - distance);
            if drawing {
                if !pen_down {
                    emit(lerp(a, b, distance / length), true);
                    pen_down = true;
                }
                emit(lerp(a, b, (distance + step) / length), false);
            }
            distance += step;
            phase += step;
            if phase >= DASH && drawing {
                pen_down = false;
            }
            if phase >= 2. * DASH {
                phase = 0.;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_dashes(points: &[Point]) -> Vec<Vec<Point>> {
        let mut result: Vec<Vec<Point>> = Vec::new();
        dashes(points, |point, move_to| {
            if move_to {
                result.push(Vec::new());
            }
            result.last_mut().unwrap().push(point);
        });
        result
    }

    #[test]
    fn official_style_and_fixed_offset() {
        assert_eq!(color(false), 0x6965db);
        assert_eq!(color(true), 0xb4b0ff);
        assert_eq!(FILL_ALPHA, 0.05);
        let line = [[0., 0.], [3., 0.], [28., 0.]];
        assert_eq!(
            collect_dashes(&line),
            vec![vec![[4., 0.], [11., 0.]], vec![[18., 0.], [25., 0.]],]
        );
        assert_eq!(
            collect_dashes(&[[0., 0.], [8., 0.], [8., 8.]]),
            vec![vec![[4., 0.], [8., 0.], [8., 3.]]]
        );
    }

    #[test]
    fn smooth_closed_contour_does_not_change_input() {
        let points = [[0., 0.], [100., 0.], [100., 100.], [0., 100.]];
        let path = contour(&points);
        assert_eq!(path.first(), path.last());
        assert!(path.len() > points.len());
        assert!(path.iter().all(|p| p.iter().all(|x| x.is_finite())));
        assert!(!path.contains(&[100., 0.]));
        assert!(contour(&[]).is_empty());
        assert!(contour(&[[0., 0.]; 3]).is_empty());
        assert!(collect_dashes(&[[0., 0.]; 3]).is_empty());
    }

    fn circles(count: usize) -> Vec<Point> {
        (0..=count)
            .map(|i| {
                let a = i as f64 * std::f64::consts::TAU / 240.;
                let r = 230. + 12. * (i as f64 * 0.077).sin();
                [800. + r * a.cos(), 520. + r * a.sin()]
            })
            .collect()
    }

    #[test]
    fn overlapping_turns_keep_nonzero_fill_and_selection() {
        use drawing::{Element, ElementKind, Geometry, Scene};
        let scene = Scene {
            elements: vec![Element::new(
                "inside",
                Geometry {
                    x: 790.,
                    y: 510.,
                    width: 20.,
                    height: 20.,
                },
                ElementKind::Rectangle,
            )],
            ..Default::default()
        };
        for turns in [1, 2, 3, 4, 10, 17] {
            let points = circles(turns * 240);
            assert!(crate::lasso::selection(&scene, &points).contains("inside"));
            let mesh = prepare(&points).unwrap();
            // Inspect the actual tessellated fill, not only the input polygon.
            let p = [803., 527.];
            let covered = mesh.fill.vertices.chunks_exact(3).any(|triangle| {
                let vertices: Vec<_> = triangle
                    .iter()
                    .map(|v| {
                        [
                            f32::from(v.xy_position.x) as f64,
                            f32::from(v.xy_position.y) as f64,
                        ]
                    })
                    .collect();
                let mut positive = false;
                let mut negative = false;
                for i in 0..3 {
                    let a = vertices[i];
                    let b = vertices[(i + 1) % 3];
                    let side = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
                    positive |= side > 1e-6;
                    negative |= side < -1e-6;
                }
                !(positive && negative)
            });
            assert!(covered, "center lost its fill after {turns} turns");
        }
    }

    #[test]
    fn repeated_circles_reduce_visual_vertices_without_erasing_turns() {
        let points = circles(2400);
        let path = contour(&points);
        assert!(path.len() < points.len() / 2, "{} vertices", path.len());
        assert_eq!(path.first(), path.last());
        let angle: f64 = path
            .windows(2)
            .map(|edge| {
                let a = [edge[0][0] - 800., edge[0][1] - 520.];
                let b = [edge[1][0] - 800., edge[1][1] - 520.];
                (a[0] * b[1] - a[1] * b[0]).atan2(a[0] * b[0] + a[1] * b[1])
            })
            .sum();
        assert!((angle / std::f64::consts::TAU - 10.).abs() < 1e-9);
        // RDP's error bound also holds for a highly self-intersecting input.
        let reduced = simplify(&points, 0.25);
        for p in &points {
            assert!(
                reduced
                    .windows(2)
                    .any(|e| distance_squared(*p, e[0], e[1]) <= 0.25_f64.powi(2) + 1e-9)
            );
        }
    }

    /// Includes GPUI/Lyon tessellation, not just the cheap contour helpers.
    /// Run in the unoptimized test profile; timing is diagnostic, not a CI gate.
    #[test]
    #[ignore = "manual debug-profile tessellation timing"]
    fn debug_repeated_circle_tessellation() {
        for count in [240, 1200, 2400, 4096] {
            let points = circles(count);
            let mut timings = Vec::new();
            let mut vertices = 0;
            for _ in 0..20 {
                let start = std::time::Instant::now();
                let mesh = prepare(&points).unwrap();
                vertices = mesh.fill.vertices.len() + mesh.stroke.vertices.len();
                std::hint::black_box(mesh);
                timings.push(start.elapsed());
            }
            timings.sort();
            eprintln!(
                "samples={count} vertices={vertices} median={:?} p95={:?}",
                timings[10], timings[18]
            );
        }
    }
}
