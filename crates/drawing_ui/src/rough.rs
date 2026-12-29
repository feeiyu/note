//! Paint-only sketch contours in scene units. Editing, hit testing, and
//! bindings keep using the original geometry.
use drawing::{ArrowType, Element, ElementKind, StrokeStyle, geometry};
use lyon_geom::{CubicBezierSegment, euclid::point2};
use roughr::{
    PathSegment, Point2D,
    core::{OpSet, OpType, OptionsBuilder},
    renderer,
};
use std::borrow::Cow;

fn adjusted_roughness(element: &Element) -> f32 {
    let g = &element.geometry;
    let (minor, major) = (g.width.min(g.height), g.width.max(g.height));
    let roughness = element.style.roughness.min(4.);
    (if minor >= 20. && major >= 50.
        || minor >= 15. && element.style.roundness.is_some()
        || element.points().is_some() && major >= 50.
    {
        roughness
    } else {
        (roughness / if major < 10. { 3. } else { 2. }).min(2.5)
    }) as f32
}

fn stroke_ops(element: &Element) -> Option<OpSet<f64>> {
    let roughness = adjusted_roughness(element);
    if roughness <= 0. {
        return None;
    }
    let round = element.style.roundness;
    let linear = element.points();
    let continuous = (round.is_some()
        && matches!(
            element.kind,
            ElementKind::Rectangle
                | ElementKind::Embeddable
                | ElementKind::Iframe
                | ElementKind::Diamond
        ))
        || element.arrow_type() == ArrowType::Elbow;
    let dashed = element.style.stroke_style != StrokeStyle::Solid;
    let mut options = OptionsBuilder::default()
        // Rough.js treats zero as unseeded. Imported seed zero must still
        // produce stable ink in Note; use the default nonzero seed for paint.
        .seed(u64::from(element.metadata.seed.max(1)))
        .roughness(roughness)
        .bowing(1.)
        .disable_multi_stroke(dashed)
        .preserve_vertices(continuous || element.style.roughness < 2.)
        .build()
        .expect("rough stroke options have a seed");
    let g = &element.geometry;
    let (w, h) = (g.width, g.height);
    Some(match (&element.kind, round, linear) {
        (ElementKind::Ellipse, _, _) => {
            options.curve_fitting = Some(1.);
            renderer::ellipse(w / 2., h / 2., w, h, &mut options)
        }
        (ElementKind::Rectangle | ElementKind::Embeddable | ElementKind::Iframe, None, _) => {
            renderer::rectangle(0., 0., w, h, &mut options)
        }
        (
            ElementKind::Rectangle | ElementKind::Embeddable | ElementKind::Iframe,
            Some(round),
            _,
        ) => {
            let r = round.radius(w.min(h));
            let (right, bottom) = (w - r, h - r);
            renderer::svg_path(
                format!(
                    "M {r} 0 L {right} 0 Q {w} 0 {w} {r} L {w} {bottom} Q {w} {h} {right} {h} L {r} {h} Q 0 {h} 0 {bottom} L 0 {r} Q 0 0 {r} 0"
                ),
                &mut options,
            )
        }
        (ElementKind::Diamond, round, _) => {
            let (x, y) = (w / 2., h / 2.);
            if let Some(round) = round {
                let (dx, dy) = (round.radius(x), round.radius(y));
                let (cx0, cx1, cy0, cy1) = (x - dx, x + dx, y - dy, y + dy);
                let (right, bottom) = (w - dx, h - dy);
                renderer::svg_path(
                    format!(
                        "M {cx1} {dy} L {right} {cy0} C {w} {y} {w} {y} {right} {cy1} L {cx1} {bottom} C {x} {h} {x} {h} {cx0} {bottom} L {dx} {cy1} C 0 {y} 0 {y} {dx} {cy0} L {cx0} {dy} C {x} 0 {x} 0 {cx1} {dy}"
                    ),
                    &mut options,
                )
            } else {
                renderer::polygon(
                    &[[x, 0.], [w, y], [x, h], [0., y]].map(|[x, y]| Point2D::new(x, y)),
                    &mut options,
                )
            }
        }
        (_, round, Some(points)) if points.len() >= 2 => {
            if element.arrow_type() == ArrowType::Elbow {
                renderer::svg_segments(elbow_path(points), &mut options)
            } else {
                let points: Vec<_> = points.iter().map(|&[x, y]| Point2D::new(x, y)).collect();
                if round.is_some() && points.len() > 2 {
                    renderer::curve(&points, &mut options)
                } else {
                    renderer::linear_path(&points, false, &mut options)
                }
            }
        }
        _ => return None,
    })
}

fn elbow_path(points: &[geometry::Point]) -> Vec<PathSegment> {
    let points = drawing::linear::elbow_stroke_points(points);
    let [x, y] = points[0];
    let mut path = vec![PathSegment::MoveTo { abs: true, x, y }];
    for triple in points.windows(3) {
        let [[x, y], [x1, y1], end] =
            drawing::linear::elbow_corner(triple[0], triple[1], triple[2]);
        path.push(PathSegment::LineTo { abs: true, x, y });
        let [x, y] = end;
        path.push(PathSegment::Quadratic {
            abs: true,
            x1,
            y1,
            x,
            y,
        });
    }
    let [x, y] = points[points.len() - 1];
    path.push(PathSegment::LineTo { abs: true, x, y });
    path
}

/// Flatten Rough.js cubic commands once for the existing dash and arrow label
/// clipping pipeline. Retain pen lifts instead of drawing connecting lines.
pub(crate) fn stroke_paths(
    element: &Element,
    clean: &[geometry::Point],
) -> Vec<Vec<geometry::Point>> {
    let dash = |path: &[geometry::Point]| {
        geometry::stroke_paths(path, element.style.stroke_style, element.style.stroke_width)
    };
    let Some(ops) = stroke_ops(element) else {
        return dash(clean);
    };
    let g = &element.geometry;
    let center = geometry::center(element);
    let world =
        |[x, y]: geometry::Point| geometry::rotate_point([g.x + x, g.y + y], center, element.angle);
    flatten_ops(ops, world, dash)
}

/// Rough.js draws each open wing separately towards the tip, limiting
/// jitter to the artist preset even when the shaft is more irregular.
pub(crate) fn arrowhead_paths(
    element: &Element,
    head: [geometry::Point; 3],
) -> Vec<Vec<geometry::Point>> {
    let style = element.style.stroke_style;
    let width = element.style.stroke_width;
    let roughness = adjusted_roughness(element);
    if roughness <= 0. {
        return geometry::arrowhead_paths(head, style, width);
    }
    let [x, y] = head[1];
    let mut paths = Vec::new();
    for [wx, wy] in [head[0], head[2]] {
        let mut options = OptionsBuilder::default()
            .seed(u64::from(element.metadata.seed.max(1)))
            .roughness(roughness.min(1.))
            .disable_multi_stroke(style != StrokeStyle::Solid)
            .preserve_vertices(element.style.roughness < 2.)
            .build()
            .expect("arrowhead stroke options");
        let ops = renderer::line(wx - x, wy - y, 0., 0., &mut options);
        paths.extend(flatten_ops(
            ops,
            |[u, v]| [x + u, y + v],
            |wing| geometry::arrowhead_wing(wing, style, width),
        ));
    }
    paths
}

fn flatten_ops(
    ops: OpSet<f64>,
    world: impl Fn(geometry::Point) -> geometry::Point,
    dash: impl Fn(&[geometry::Point]) -> Vec<Vec<geometry::Point>>,
) -> Vec<Vec<geometry::Point>> {
    let mut paths = Vec::new();
    let mut path = Vec::new();
    for op in ops.ops {
        match (op.op, op.data.as_slice()) {
            (OpType::Move, &[x, y]) => {
                if path.len() > 1 {
                    paths.extend(dash(&path));
                }
                path.clear();
                path.push(world([x, y]));
            }
            (OpType::LineTo, &[x, y]) => path.push(world([x, y])),
            (OpType::BCurveTo, &[x1, y1, x2, y2, x, y]) => {
                let Some(&[sx, sy]) = path.last() else {
                    continue;
                };
                let [x1, y1] = world([x1, y1]);
                let [x2, y2] = world([x2, y2]);
                let [x, y] = world([x, y]);
                CubicBezierSegment {
                    from: point2(sx, sy),
                    ctrl1: point2(x1, y1),
                    ctrl2: point2(x2, y2),
                    to: point2(x, y),
                }
                .for_each_flattened(0.08, &mut |segment| path.push([segment.to.x, segment.to.y]));
            }
            _ => {}
        }
    }
    if path.len() > 1 {
        paths.extend(dash(&path));
    }
    paths
}

/// Sticky paper is not an ink stroke. Like Excalidraw's direct paper painter,
/// perturb its four corners and bend one inward at the strongest preset.
pub(crate) fn paper_contour<'a>(
    note: &Element,
    clean: &'a [geometry::Point],
) -> Cow<'a, [geometry::Point]> {
    let g = &note.geometry;
    let side = g.width.min(g.height);
    let roughness = note.style.roughness.clamp(0., 2.);
    if roughness == 0. || side <= 0. {
        return Cow::Borrowed(clean);
    }
    // Interpolate the presets for fractional values imported from files.
    let amount = (1.5 * roughness + 5. * (roughness - 1.).max(0.)).min(side * 0.012);
    let seed = note.metadata.seed;
    let corners = [[0., 0.], [g.width, 0.], [g.width, g.height], [0., g.height]];
    let corners = corners.map(|[x, y]| [x + g.x, y + g.y]);
    let corners: [geometry::Point; 4] = std::array::from_fn(|i| {
        std::array::from_fn(|axis| {
            corners[i][axis] + amount * paper_noise(seed, (i * 2 + axis) as u32)
        })
    });
    let radius = geometry::sticky_note_corner_radius(note);
    let lift = (side * 0.02).min(5.) * (roughness - 1.).max(0.);
    let lifted_corner = (seed ^ (seed >> 16)) as usize % corners.len();
    let mut contour = Vec::new();
    for (i, &corner) in corners.iter().enumerate() {
        let prev = corners[(i + 3) % 4];
        let next = corners[(i + 1) % 4];
        if i == lifted_corner && lift > 0. {
            let reach = (side * 0.18).min(40.);
            let tip = [
                corner[0] + if i == 1 || i == 2 { -lift } else { lift },
                corner[1] + if i >= 2 { -lift } else { lift },
            ];
            let start = point_toward(corner, prev, reach);
            let end = point_toward(corner, next, reach);
            contour.push(start);
            append_quadratic(
                &mut contour,
                point_toward(corner, prev, reach / 2.),
                point_toward(tip, start, radius),
            );
            if radius > 0. {
                append_quadratic(&mut contour, tip, point_toward(tip, end, radius));
            }
            append_quadratic(&mut contour, point_toward(corner, next, reach / 2.), end);
        } else if radius > 0. {
            contour.push(point_toward(corner, prev, radius));
            append_quadratic(&mut contour, corner, point_toward(corner, next, radius));
        } else {
            contour.push(corner);
        }
    }
    let center = geometry::center(note);
    for p in &mut contour {
        *p = geometry::rotate_point(*p, center, note.angle);
    }
    contour.push(contour[0]);
    Cow::Owned(contour)
}

fn point_toward(from: geometry::Point, to: geometry::Point, distance: f64) -> geometry::Point {
    let [dx, dy] = [to[0] - from[0], to[1] - from[1]];
    let t = (distance / dx.hypot(dy).max(f64::EPSILON)).min(1.);
    [from[0] + dx * t, from[1] + dy * t]
}

fn append_quadratic(
    contour: &mut Vec<geometry::Point>,
    control: geometry::Point,
    end: geometry::Point,
) {
    let start = *contour.last().unwrap();
    contour.extend((1..=8).map(|i| {
        let t = f64::from(i) / 8.;
        let s = 1. - t;
        std::array::from_fn(|axis| {
            s * s * start[axis] + 2. * s * t * control[axis] + t * t * end[axis]
        })
    }));
}

/// Stable corner offsets for the independent sticky-note paper painter.
fn paper_noise(seed: u32, index: u32) -> f64 {
    let mut value = seed.wrapping_add(index.wrapping_mul(0x9e37_79b9));
    value = (value ^ (value >> 16)).wrapping_mul(0x7feb_352d);
    value = (value ^ (value >> 15)).wrapping_mul(0x846c_a68b);
    f64::from(value ^ (value >> 16)) * (2. / f64::from(u32::MAX)) - 1.
}

#[cfg(test)]
mod tests {
    use super::*;
    use drawing::Geometry;

    fn element(kind: ElementKind) -> Element {
        Element::new(
            "sample",
            Geometry {
                x: 0.,
                y: 0.,
                width: 180.,
                height: 100.,
            },
            kind,
        )
    }

    #[test]
    fn open_heads_keep_seeded_wings_and_dashed_shafts_use_one_pass() {
        let mut arrow = element(ElementKind::Arrow {
            points: vec![[0., 0.], [180., 100.]],
            heads: Default::default(),
            start_binding: None,
            end_binding: None,
            elbow: None,
        });
        let head = geometry::arrowhead(&arrow).unwrap();
        arrow.style.roughness = 1.;
        let solid = arrowhead_paths(&arrow, head);
        assert_eq!(solid.len(), 4);
        assert_eq!(solid, arrowhead_paths(&arrow, head));
        arrow.style.roughness = 2.;
        arrow.style.stroke_style = StrokeStyle::Dashed;
        let dashed = arrowhead_paths(&arrow, head);
        assert_eq!(dashed.len(), 2);
        arrow.metadata.seed += 1;
        assert_ne!(dashed, arrowhead_paths(&arrow, head));
    }

    #[test]
    fn seed_and_roughness_change_ink_without_changing_the_editable_outline() {
        let mut rect = element(ElementKind::Rectangle);
        rect.style.roundness = drawing::Roundness::for_kind(&rect.kind);
        let outline = geometry::outline(&rect);
        assert_eq!(stroke_paths(&rect, &outline), vec![outline.clone()]);
        rect.style.roughness = 1.;
        let artist = stroke_paths(&rect, &outline);
        assert!(!artist.is_empty());
        assert_ne!(artist, vec![outline.clone()]);
        assert_eq!(artist, stroke_paths(&rect, &outline));
        rect.style.roughness = 2.;
        let cartoonist = stroke_paths(&rect, &outline);
        assert_ne!(cartoonist, artist);
        rect.metadata.seed += 1;
        assert_ne!(stroke_paths(&rect, &outline), cartoonist);
        assert_eq!(geometry::outline(&rect), outline);
    }

    #[test]
    fn seeded_line_matches_roughjs_4_6_4_and_dashes_use_one_pass() {
        let mut line = element(ElementKind::Line {
            points: vec![[0., 0.], [180., 0.]],
            properties: Default::default(),
        });
        line.style.roughness = 1.;
        line.geometry.height = 0.;
        let solid = stroke_ops(&line).unwrap().ops;
        // rough.generator().line(0, 0, 180, 0,
        //   { seed: 1, roughness: 1, preserveVertices: true }).sets[0].ops
        assert_eq!(solid.len(), 4);
        for (op, expected) in [
            (
                &solid[1],
                [
                    36.85807265341282,
                    0.5991031615063547,
                    71.6818645875901,
                    0.7983896819874643,
                    180.,
                    0.,
                ],
            ),
            (
                &solid[3],
                [
                    49.15505462978036,
                    -0.07224589064717302,
                    97.68948827963324,
                    1.145950948446989,
                    180.,
                    0.,
                ],
            ),
        ] {
            assert_eq!(op.op, OpType::BCurveTo);
            for (actual, expected) in op.data.iter().zip(expected) {
                // The Rust port uses single precision for some constants.
                assert!((actual - expected).abs() < 1e-5, "{actual} != {expected}");
            }
        }
        line.style.stroke_style = StrokeStyle::Dashed;
        assert_eq!(stroke_ops(&line).unwrap().ops, solid[..2]);
    }

    #[test]
    fn paper_perturbs_corners_and_the_strongest_style_bends_a_corner() {
        let mut note = element(ElementKind::sticky_note(100.));
        let edge = geometry::outline(&note);
        assert_eq!(&*paper_contour(&note, &edge), &edge);
        note.style.roughness = 1.;
        let artist = paper_contour(&note, &edge);
        assert_ne!(&*artist, &edge);
        assert_eq!(artist.len(), edge.len());
        note.style.roughness = 2.;
        let cartoonist = paper_contour(&note, &edge);
        assert!(cartoonist.len() > artist.len());
        assert_eq!(cartoonist.first(), cartoonist.last());
        assert_eq!(cartoonist, paper_contour(&note, &edge));
        assert_eq!(geometry::outline(&note), edge);
    }
}
