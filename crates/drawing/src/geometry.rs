//! Geometry in scene units. Rendering and hit testing share the same outlines.
use crate::{Element, ElementKind, Geometry, StrokeStyle};

pub type Point = [f64; 2];

pub fn bounds(element: &Element) -> Geometry {
    if element.points().is_some() {
        return crate::linear::point_bounds(&crate::linear::flatten(element));
    }
    // Common case: viewport culling and selection must not tessellate every
    // offscreen ellipse just to recover its already-known unrotated bounds.
    if element.angle == 0. {
        return unrotated_bounds(element);
    }
    // Editing handles retain the unrounded control bounds.
    let vertices = outline_with_roundness(element, false);
    let min = vertices
        .iter()
        .fold([f64::INFINITY; 2], |a, p| [a[0].min(p[0]), a[1].min(p[1])]);
    let max = vertices.iter().fold([f64::NEG_INFINITY; 2], |a, p| {
        [a[0].max(p[0]), a[1].max(p[1])]
    });
    Geometry {
        x: min[0],
        y: min[1],
        width: max[0] - min[0],
        height: max[1] - min[1],
    }
}

pub fn unrotated_bounds(element: &Element) -> Geometry {
    let g = &element.geometry;
    if let ElementKind::FreeDraw(stroke) = &element.kind {
        let mut b = crate::linear::point_bounds(&stroke.points);
        b.x += g.x;
        b.y += g.y;
        return b;
    }
    match element.points() {
        Some(points) => {
            let b = crate::linear::point_bounds(points);
            Geometry {
                x: g.x + b.x,
                y: g.y + b.y,
                width: g.width,
                height: g.height,
            }
        }
        _ => g.clone(),
    }
}

pub fn center(element: &Element) -> Point {
    let g = unrotated_bounds(element);
    [g.x + g.width / 2., g.y + g.height / 2.]
}

pub fn rotate_point(p: Point, center: Point, angle: f64) -> Point {
    let (sin, cos) = angle.sin_cos();
    let d = [p[0] - center[0], p[1] - center[1]];
    [
        center[0] + d[0] * cos - d[1] * sin,
        center[1] + d[0] * sin + d[1] * cos,
    ]
}

pub fn rotate(element: &mut Element, pivot: Point, angle: f64) {
    let old = center(element);
    let new = rotate_point(old, pivot, angle);
    element.geometry.x += new[0] - old[0];
    element.geometry.y += new[1] - old[1];
    element.angle = (element.angle + angle).rem_euclid(std::f64::consts::TAU);
    // Linear geometry is always stored normalized to angle zero.
    if matches!(
        element.kind,
        ElementKind::Line { .. } | ElementKind::Arrow { .. }
    ) {
        let center = center(element);
        let points: Vec<_> = crate::linear::vertices(element)
            .into_iter()
            .map(|p| rotate_point(p, center, element.angle))
            .collect();
        crate::linear::set_vertices(element, &points);
        if let ElementKind::Arrow {
            elbow: Some(elbow), ..
        } = &mut element.kind
        {
            elbow.fixed_segments = None;
            crate::linear::route_elbow(
                element,
                [points[0], *points.last().unwrap()],
                [None, None],
                true,
            );
        }
    }
}

pub fn set_endpoints(element: &mut Element, start: Point, end: Point) {
    if crate::linear::endpoints(element) == Some([start, end]) {
        return;
    }
    let mut points = crate::linear::vertices(element);
    if points.len() >= 2 {
        points[0] = start;
        *points.last_mut().unwrap() = end;
        crate::linear::set_vertices(element, &points);
    }
}

pub fn contains(bounds: &Geometry, point: Point) -> bool {
    point[0] >= bounds.x
        && point[0] <= bounds.x + bounds.width
        && point[1] >= bounds.y
        && point[1] <= bounds.y + bounds.height
}

/// Inclusive so horizontal/vertical strokes and touching edges are candidates.
pub fn overlaps(a: &Geometry, b: &Geometry, padding: f64) -> bool {
    a.x <= b.x + b.width + padding
        && b.x <= a.x + a.width + padding
        && a.y <= b.y + b.height + padding
        && b.y <= a.y + a.height + padding
}

pub fn outline(element: &Element) -> Vec<Point> {
    outline_with_roundness(element, true)
}

/// Sticky paper uses a smaller proportional radius than ordinary rectangles.
pub fn sticky_note_corner_radius(element: &Element) -> f64 {
    if element.style.roundness.is_some() {
        (element.geometry.width.min(element.geometry.height) * 0.04).min(16.)
    } else {
        0.
    }
}

/// Clip scene-unit hatch strokes to the same rounded outline used for painting.
/// Scan in element-local coordinates so rotating a shape rotates its texture.
pub fn hatch_paths(element: &Element) -> Vec<Vec<Point>> {
    use crate::FillStyle;
    if crate::color::is_transparent(&element.style.background_color)
        || !matches!(
            element.style.fill_style,
            FillStyle::Hachure | FillStyle::CrossHatch | FillStyle::Zigzag
        )
        || !(element.is_shape()
            || element.is_embed()
            || crate::linear::is_loop(element)
            || crate::freehand::is_loop(element))
    {
        return Vec::new();
    }
    let pivot = center(element);
    let mut outline = if matches!(element.kind, ElementKind::FreeDraw(_)) {
        crate::freehand::fill_outline(element)
    } else {
        outline(element)
    };
    // Fill closes a near-loop without changing its editable points or stroke.
    if let Some(&first) = outline.first()
        && outline.last() != Some(&first)
    {
        outline.push(first);
    }
    let mut result = Vec::new();
    let directions = if element.style.fill_style == FillStyle::CrossHatch {
        2
    } else {
        1
    };
    for direction in 0..directions {
        let angle = element.angle + (-41_f64 + 90. * direction as f64).to_radians();
        let polygon: Vec<_> = outline
            .iter()
            .map(|&p| rotate_point(p, pivot, -angle))
            .collect();
        let min = polygon.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        let max = polygon
            .iter()
            .map(|p| p[1])
            .fold(f64::NEG_INFINITY, f64::max);
        // Rough.js's default fill weight is half the stroke width, with a
        // four-stroke-width gap. Bound work for very large imported shapes.
        let gap = (element.style.stroke_width * 4.)
            .max(0.1)
            .max((max - min) / 4096.);
        let count = ((max - min) / gap).ceil() as usize;
        for row in 0..count {
            let y = min + (row as f64 + 0.5) * gap;
            let mut intersections = Vec::new();
            for edge in polygon.windows(2) {
                let [a, b] = [edge[0], edge[1]];
                // Half-open edges count vertices only once.
                if (a[1] <= y && y < b[1]) || (b[1] <= y && y < a[1]) {
                    intersections.push(a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]));
                }
            }
            intersections.sort_by(f64::total_cmp);
            for pair in intersections.as_chunks::<2>().0 {
                if element.style.fill_style == FillStyle::Zigzag {
                    // Rough.js zigzag: two offset starts converge on each
                    // hatch endpoint. Bound the spread on very short chords.
                    let spread = (gap / 2.).min((pair[1] - pair[0]) / 2.);
                    let end = rotate_point([pair[1], y], pivot, angle);
                    for dy in [-spread, spread] {
                        result.push(vec![
                            rotate_point([pair[0] + spread, y + dy], pivot, angle),
                            end,
                        ]);
                    }
                    continue;
                }
                result.push(vec![
                    rotate_point([pair[0], y], pivot, angle),
                    rotate_point([pair[1], y], pivot, angle),
                ]);
            }
        }
    }
    result
}

fn outline_with_roundness(element: &Element, rounded: bool) -> Vec<Point> {
    if matches!(element.kind, ElementKind::FreeDraw(_)) {
        return crate::freehand::outline(element);
    }
    if element.points().is_some() {
        return if rounded {
            crate::linear::flatten(element)
        } else {
            crate::linear::vertices(element)
        };
    }
    let g = &element.geometry;
    let mut local = match element.kind {
        ElementKind::Diamond => vec![
            [g.width / 2., 0.],
            [g.width, g.height / 2.],
            [g.width / 2., g.height],
            [0., g.height / 2.],
            [g.width / 2., 0.],
        ],
        ElementKind::Ellipse => {
            let mut points: Vec<_> = (0..64)
                .map(|i| {
                    let angle = i as f64 * std::f64::consts::TAU / 64.;
                    [
                        g.width * (1. + angle.cos()) / 2.,
                        g.height * (1. + angle.sin()) / 2.,
                    ]
                })
                .collect();
            // sin(TAU) is not exactly zero. Reuse the first point so stroke
            // tessellation recognizes a closed contour instead of two caps.
            points.push(points[0]);
            points
        }
        _ => vec![
            [0., 0.],
            [g.width, 0.],
            [g.width, g.height],
            [0., g.height],
            [0., 0.],
        ],
    };
    if rounded
        && let Some(radius) = element.style.roundness
        && matches!(
            element.kind,
            ElementKind::Rectangle
                | ElementKind::Embeddable
                | ElementKind::Iframe
                | ElementKind::Diamond
                | ElementKind::StickyNote { .. }
                | ElementKind::Image(_)
        )
    {
        let diamond = matches!(element.kind, ElementKind::Diamond);
        let distance = if matches!(element.kind, ElementKind::StickyNote { .. }) {
            sticky_note_corner_radius(element)
        } else {
            radius.radius(g.width.min(g.height))
        };
        // The official rectangle uses quadratic corners. Diamond corners use
        // cubic curves whose two controls coincide at the original vertex.
        let steps = ((distance.sqrt() * 2.).ceil() as usize).clamp(8, 64);
        let vertices = &local[..local.len() - 1];
        let mut points = Vec::with_capacity(vertices.len() * (steps + 2) + 1);
        for (i, &corner) in vertices.iter().enumerate() {
            let prev = vertices[(i + vertices.len() - 1) % vertices.len()];
            let next = vertices[(i + 1) % vertices.len()];
            let tangent = |other: Point| {
                if diamond {
                    let dx = radius.radius(g.width / 2.);
                    let dy = radius.radius(g.height / 2.);
                    [
                        corner[0] + (other[0] - corner[0]).signum() * dx,
                        corner[1] + (other[1] - corner[1]).signum() * dy,
                    ]
                } else {
                    let d = (other[0] - corner[0]).hypot(other[1] - corner[1]);
                    let fraction = distance / d.max(1e-12);
                    [
                        corner[0] + (other[0] - corner[0]) * fraction,
                        corner[1] + (other[1] - corner[1]) * fraction,
                    ]
                }
            };
            let a = tangent(prev);
            let b = tangent(next);
            for step in 0..=steps {
                let t = step as f64 / steps as f64;
                let s = 1. - t;
                points.push(std::array::from_fn(|axis| {
                    if diamond {
                        s.powi(3) * a[axis] + 3. * s * t * corner[axis] + t.powi(3) * b[axis]
                    } else {
                        s * s * a[axis] + 2. * s * t * corner[axis] + t * t * b[axis]
                    }
                }));
            }
        }
        points.push(points[0]);
        local = points;
    }
    local
        .into_iter()
        .map(|p| rotate_point([p[0] + g.x, p[1] + g.y], center(element), element.angle))
        .collect()
}

/// Dash phase continues across corners/curve segments, in scene units. The
/// caller batches these subpaths into one stroke rather than one draw per dash.
pub fn stroke_paths(vertices: &[Point], style: StrokeStyle, width: f64) -> Vec<Vec<Point>> {
    let pattern = match style {
        StrokeStyle::Solid => return vec![vertices.to_vec()],
        StrokeStyle::Dashed => [8., 8. + width],
        StrokeStyle::Dotted => [1.5, 6. + width],
    };
    dashed_paths(vertices, pattern)
}

/// Open arrowheads keep solid wings on dashed shafts. Dotted wings restart
/// their (denser) dash pattern at each outer endpoint, as the official renderer
/// draws each wing separately towards the tip.
pub fn arrowhead_paths(head: [Point; 3], style: StrokeStyle, width: f64) -> Vec<Vec<Point>> {
    [head[0], head[2]]
        .into_iter()
        .flat_map(|outer| arrowhead_wing(&[outer, head[1]], style, width))
        .collect()
}

pub fn arrowhead_wing(wing: &[Point], style: StrokeStyle, width: f64) -> Vec<Vec<Point>> {
    if style == StrokeStyle::Dotted {
        dashed_paths(wing, [1.5, 4. + width])
    } else {
        vec![wing.to_vec()]
    }
}

fn dashed_paths(vertices: &[Point], pattern: [f64; 2]) -> Vec<Vec<Point>> {
    let mut output = Vec::new();
    let mut current = Vec::new();
    let mut paint = true;
    let mut remaining = pattern[0];
    for pair in vertices.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let length = (b[0] - a[0]).hypot(b[1] - a[1]);
        let mut offset = 0.;
        while offset < length {
            let count = remaining.min(length - offset);
            let at = |distance: f64| {
                [
                    a[0] + (b[0] - a[0]) * distance / length,
                    a[1] + (b[1] - a[1]) * distance / length,
                ]
            };
            if paint {
                if current.is_empty() {
                    current.push(at(offset));
                }
                current.push(at(offset + count));
            }
            offset += count;
            remaining -= count;
            if remaining < 1e-9 {
                if paint && !current.is_empty() {
                    output.push(std::mem::take(&mut current));
                }
                paint = !paint;
                remaining = pattern[usize::from(!paint)];
            }
        }
    }
    if !current.is_empty() {
        output.push(current);
    }
    if vertices.first() == vertices.last()
        && output.len() > 1
        && output.first().and_then(|p| p.first()) == output.last().and_then(|p| p.last())
    {
        // One painted dash straddles the contour seam: join it rather than
        // painting two overlapping round caps at the same vertex.
        let mut joined = output.pop().unwrap();
        joined.extend_from_slice(&output[0][1..]);
        output[0] = joined;
    }
    output
}

pub fn arrowhead(element: &Element) -> Option<[Point; 3]> {
    arrowhead_at(element, false)
}

pub fn arrowhead_at(element: &Element, start: bool) -> Option<[Point; 3]> {
    let heads = element.heads()?;
    if (if start { heads.start } else { heads.end }) != crate::Arrowhead::Arrow {
        return None;
    }
    crate::linear::markers(element, start)
        .into_iter()
        .next()?
        .points
        .try_into()
        .ok()
}

pub fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1])
        / (d[0] * d[0] + d[1] * d[1]).max(1e-12))
    .clamp(0., 1.);
    (p[0] - a[0] - t * d[0]).hypot(p[1] - a[1] - t * d[1])
}

/// Return distance to the actual contour and whether the pointer is inside it.
pub(crate) fn binding_hit(element: &Element, point: Point, tolerance: f64) -> Option<(f64, bool)> {
    let text = matches!(element.kind, ElementKind::Text(_));
    let reach = tolerance
        + if text {
            0.
        } else {
            element.style.stroke_width / 2.
        };
    let [x, y] = rotate_point(point, center(element), -element.angle);
    let g = &element.geometry;
    if x < g.x - reach || x > g.x + g.width + reach || y < g.y - reach || y > g.y + g.height + reach
    {
        return None;
    }
    let vertices = outline(element);
    let distance = vertices
        .windows(2)
        .map(|edge| segment_distance(point, edge[0], edge[1]))
        .fold(f64::INFINITY, f64::min);
    let inside = polygon_contains(&vertices, point);
    // Text retains its rectangular tolerance, including the corners.
    (inside || distance <= reach || text).then_some((distance, inside))
}

pub fn hit(element: &Element, point: Point, tolerance: f64) -> bool {
    hit_with_interior(element, point, tolerance, false)
}

/// Selection may treat a hollow basic shape or frame as filled.
/// Keep the actual outline (including rotation and roundness), not its bounds.
pub fn hit_with_interior(
    element: &Element,
    point: Point,
    tolerance: f64,
    include_interior: bool,
) -> bool {
    if matches!(element.kind, ElementKind::Text(_)) {
        return contains(
            &element.geometry,
            rotate_point(point, center(element), -element.angle),
        );
    }
    // Canvas hover tests front-to-back. Reject distant basic shapes before
    // allocating their contours; paths and markers can extend beyond the box.
    if element.angle == 0. && element.is_shape() {
        let g = &element.geometry;
        let reach = tolerance + element.style.stroke_width / 2.;
        if point[0] < g.x - reach
            || point[0] > g.x + g.width + reach
            || point[1] < g.y - reach
            || point[1] > g.y + g.height + reach
        {
            return false;
        }
    }
    let vertices = outline(element);
    if matches!(element.kind, ElementKind::FreeDraw(_)) {
        if !crate::color::is_transparent(&element.style.background_color) {
            let fill = crate::freehand::fill_outline(element);
            if polygon_contains(&fill, point)
                || fill
                    .windows(2)
                    .any(|p| segment_distance(point, p[0], p[1]) <= tolerance.max(1e-9))
            {
                return true;
            }
        }
        return polygon_contains(&vertices, point)
            || vertices
                .windows(2)
                .any(|p| segment_distance(point, p[0], p[1]) <= tolerance);
    }
    let edge = |vertices: &[Point]| {
        vertices.windows(2).any(|p| {
            segment_distance(point, p[0], p[1]) <= tolerance + element.style.stroke_width / 2.
        })
    };
    if edge(&vertices)
        || [false, true].into_iter().any(|start| {
            crate::linear::markers(element, start)
                .iter()
                .any(|p| edge(&p.points) || (p.filled && polygon_contains(&p.points, point)))
        })
    {
        return true;
    }
    if element.is_frame() {
        return include_interior && contains(&element.geometry, point);
    }
    if element.points().is_some() && !crate::linear::is_loop(element) {
        return false;
    }
    if crate::color::is_transparent(&element.style.background_color)
        && !matches!(
            element.kind,
            ElementKind::Image(_)
                | ElementKind::Embeddable
                | ElementKind::Iframe
                | ElementKind::StickyNote { .. }
        )
        && !(include_interior && (element.is_shape() || crate::linear::is_loop(element)))
    {
        return false;
    }
    // Even-odd polygon containment also matches the tessellated ellipse.
    polygon_contains(&vertices, point)
}

pub(crate) fn polygon_contains(vertices: &[Point], point: Point) -> bool {
    let mut inside = false;
    for pair in vertices.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if (a[1] > point[1]) != (b[1] > point[1])
            && point[0] < (b[0] - a[0]) * (point[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

pub fn union<'a>(elements: impl Iterator<Item = &'a Element>) -> Option<Geometry> {
    elements.map(bounds).reduce(|a, b| {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        Geometry {
            x,
            y,
            width: (a.x + a.width).max(b.x + b.width) - x,
            height: (a.y + a.height).max(b.y + b.height) - y,
        }
    })
}

/// Moving a whole object does not change local vertices or layout metrics.
pub fn translate(element: &mut Element, offset: Point) {
    element.geometry.x += offset[0];
    element.geometry.y += offset[1];
}

/// Positive scale about the selection bounds. Linear endpoint signs are retained.
pub fn transform(element: &mut Element, origin: Point, scale: Point, offset: Point) {
    let scale = if matches!(element.kind, ElementKind::StickyNote { .. }) && scale != [1., 1.] {
        [
            scale[0].max(75. / element.geometry.width),
            scale[1].max(75. / element.geometry.height),
        ]
    } else {
        scale
    };
    let g = &mut element.geometry;
    g.x = origin[0] + (g.x - origin[0]) * scale[0] + offset[0];
    g.y = origin[1] + (g.y - origin[1]) * scale[1] + offset[1];
    g.width *= scale[0];
    g.height *= scale[1];
    match &mut element.kind {
        ElementKind::StickyNote { base_height, .. } if scale[1] != 1. => {
            *base_height = g.height;
        }
        ElementKind::FreeDraw(stroke) => {
            for p in &mut stroke.points {
                p[0] *= scale[0];
                p[1] *= scale[1];
            }
            let b = crate::linear::point_bounds(&stroke.points);
            g.width = b.width;
            g.height = b.height;
        }
        ElementKind::Line { points, .. } | ElementKind::Arrow { points, .. } => {
            for p in points.iter_mut() {
                p[0] *= scale[0];
                p[1] *= scale[1];
            }
            let b = crate::linear::point_bounds(points);
            g.width = b.width;
            g.height = b.height;
        }
        ElementKind::Text(text) => {
            text.font_size *= scale[0];
        }
        _ => {}
    }
    if let ElementKind::Arrow {
        elbow: Some(elbow), ..
    } = &mut element.kind
    {
        for segment in elbow.fixed_segments.iter_mut().flatten() {
            for p in [&mut segment.start, &mut segment.end] {
                p[0] *= scale[0];
                p[1] *= scale[1];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hatch_texture_is_clipped_rotates_and_keeps_filled_hit_area() {
        for kind in [
            ElementKind::Rectangle,
            ElementKind::Ellipse,
            ElementKind::Diamond,
        ] {
            let mut e = Element::new(
                "hatch",
                Geometry {
                    x: 10.,
                    y: 20.,
                    width: 100.,
                    height: 80.,
                },
                kind,
            );
            e.style.background_color = "#b2f2bb".into();
            e.style.roundness = crate::Roundness::for_kind(&e.kind);
            e.style.fill_style = crate::FillStyle::Hachure;
            let paths = hatch_paths(&e);
            assert!(!paths.is_empty());
            for segment in &paths {
                for p in segment {
                    assert!(hit(&e, *p, 0.001));
                }
            }
            assert!(hit(&e, center(&e), 0.));
            e.angle = 0.7;
            let rotated = hatch_paths(&e);
            assert_eq!(paths.len(), rotated.len());
            for (a, b) in paths.iter().flatten().zip(rotated.iter().flatten()) {
                let expected = rotate_point(*a, center(&e), e.angle);
                assert!((expected[0] - b[0]).abs() < 1e-8);
                assert!((expected[1] - b[1]).abs() < 1e-8);
            }
            e.style.fill_style = crate::FillStyle::CrossHatch;
            assert!(hatch_paths(&e).len() > paths.len());
            e.style.background_color = "transparent".into();
            assert!(hatch_paths(&e).is_empty());
            e.style.background_color = "#b2f2bb".into();
            e.style.fill_style = crate::FillStyle::Solid;
            assert!(hatch_paths(&e).is_empty());
        }
    }

    #[test]
    fn hollow_and_filled_shapes_have_different_hits() {
        let mut e = Element::new(
            "a",
            Geometry {
                x: 10.,
                y: 20.,
                width: 100.,
                height: 80.,
            },
            ElementKind::Ellipse,
        );
        assert!(!hit(&e, [60., 60.], 2.));
        assert!(hit(&e, [110., 60.], 2.));
        // The fast rejection box must include both half the stroke and tolerance.
        assert!(hit(&e, [113., 60.], 2.));
        assert!(!hit(&e, [113.1, 60.], 2.));
        e.style.background_color = "#ffffff".into();
        assert!(hit(&e, [60., 60.], 2.));
        assert!(!hit(&e, [10., 20.], 2.));
        e.angle = std::f64::consts::FRAC_PI_2;
        assert!(hit(&e, [60., 110.], 0.));
    }
    #[test]
    fn negative_endpoint_bounds_and_transform() {
        let mut e = Element::new(
            "a",
            Geometry {
                x: 100.,
                y: 50.,
                width: 80.,
                height: 40.,
            },
            ElementKind::Arrow {
                points: vec![[0., 0.], [-80., -40.]],
                elbow: None,
                heads: Default::default(),
                start_binding: None,
                end_binding: None,
            },
        );
        assert_eq!(bounds(&e).x, 20.);
        assert!(hit(&e, [60., 30.], 2.));
        transform(&mut e, [20., 10.], [2., 2.], [5., 5.]);
        assert_eq!(
            bounds(&e),
            Geometry {
                x: 25.,
                y: 15.,
                width: 160.,
                height: 80.
            }
        );
    }
}
