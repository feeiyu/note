//! Editable path vertices, rendered curves and orthogonal routing.
//! All consumers (paint, hit testing, labels and endpoint controls) use this
//! geometry; tessellated curves are never persisted as editable vertices.
use crate::{ArrowType, Arrowhead, Element, ElementKind, FixedSegment, Geometry, geometry};
use std::{cmp::Reverse, collections::BinaryHeap};

mod marker_size;

/// Work budget for generating bucket regions, not for imported polygons.
pub const MAX_POLYGON_POINTS: usize = 1536;
pub type Point = [f64; 2];

pub fn is_polygon(element: &Element) -> bool {
    matches!(&element.kind, ElementKind::Line { properties, .. } if properties.polygon)
}

/// Legacy lines may form a loop without the newer polygon flag.
pub fn is_closed(element: &Element) -> bool {
    matches!(&element.kind, ElementKind::Line { points, .. }
        if points.len() >= 4 && points.first() == points.last())
}

/// Excalidraw's isPathALoop uses an eight-scene-unit tolerance for fills.
/// This is independent of polygon editing and never rewrites stored vertices.
pub fn is_loop(element: &Element) -> bool {
    matches!(&element.kind, ElementKind::Line { points, .. }
        if points_form_loop(points))
}

/// Shared by line and freehand fills; scene-space tolerance does not vary with zoom.
pub fn points_form_loop(points: &[Point]) -> bool {
    points.len() >= 3 && distance(points[0], *points.last().unwrap()) <= 8.
}

pub fn can_toggle_polygon(element: &Element) -> bool {
    matches!(&element.kind, ElementKind::Line { points, .. }
        if points.len() >= 3 && (points.len() > 3 || points.first() != points.last()))
}

/// Match Excalidraw's representation: the last point repeats the first.
/// Disabling polygon editing keeps the points, allowing the seam to be opened.
pub fn set_polygon(element: &mut Element, polygon: bool) {
    if !can_toggle_polygon(element) {
        return;
    }
    let mut points = vertices(element);
    if polygon {
        if points.len() < 4 || distance(points[0], *points.last().unwrap()) > 20. {
            points.push(points[0]);
        } else {
            *points.last_mut().unwrap() = points[0];
        }
    }
    if let ElementKind::Line { properties, .. } = &mut element.kind {
        properties.polygon = polygon;
    }
    set_vertices(element, &points);
}

/// Clip the shaft, not the scene background, behind an arrow's label. This
/// leaves unrelated overlapping objects and translucent strokes intact.
pub fn outside_label(paths: Vec<Vec<Point>>, label: &Geometry) -> Vec<Vec<Point>> {
    let min = [label.x - 4., label.y - 4.];
    let max = [label.x + label.width + 4., label.y + label.height + 4.];
    let mut result = Vec::new();
    for path in paths {
        let mut current = Vec::new();
        for pair in path.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            let d = [b[0] - a[0], b[1] - a[1]];
            let mut enter = 0_f64;
            let mut exit = 1_f64;
            for axis in 0..2 {
                if d[axis].abs() < 1e-12 {
                    if a[axis] < min[axis] || a[axis] > max[axis] {
                        enter = 2.;
                    }
                } else {
                    let t0 = (min[axis] - a[axis]) / d[axis];
                    let t1 = (max[axis] - a[axis]) / d[axis];
                    enter = enter.max(t0.min(t1));
                    exit = exit.min(t0.max(t1));
                }
            }
            if enter >= exit {
                if current.is_empty() {
                    current.push(a);
                }
                current.push(b);
            } else {
                if enter > 0. {
                    if current.is_empty() {
                        current.push(a);
                    }
                    current.push([a[0] + enter * d[0], a[1] + enter * d[1]]);
                }
                if current.len() > 1 {
                    result.push(std::mem::take(&mut current));
                }
                current.clear();
                if exit < 1. {
                    current.push([a[0] + exit * d[0], a[1] + exit * d[1]]);
                    current.push(b);
                }
            }
        }
        if current.len() > 1 {
            result.push(current);
        }
    }
    result
}

pub fn vertices(element: &Element) -> Vec<Point> {
    element
        .points()
        .unwrap_or_default()
        .iter()
        .map(|p| [element.geometry.x + p[0], element.geometry.y + p[1]])
        .collect()
}

pub fn endpoints(element: &Element) -> Option<[Point; 2]> {
    let points = element.points()?;
    let first = points.first()?;
    let last = points.last()?;
    Some([first, last].map(|p| [element.geometry.x + p[0], element.geometry.y + p[1]]))
}

fn curve_segment(points: &[Point], index: usize) -> [Point; 4] {
    let a = points[index - 1];
    let b = points[index];
    let closed = points.len() >= 4 && points.first() == points.last();
    let prev = points[if closed && index == 1 {
        points.len() - 2
    } else {
        index.saturating_sub(2)
    }];
    let next = points[if closed && index == points.len() - 1 {
        1
    } else {
        (index + 1).min(points.len() - 1)
    }];
    [
        a,
        std::array::from_fn(|j| a[j] + (b[j] - prev[j]) / 6.),
        std::array::from_fn(|j| b[j] - (next[j] - a[j]) / 6.),
        b,
    ]
}

fn cubic_at([a, c, d, b]: [Point; 4], t: f64) -> Point {
    let s = 1. - t;
    std::array::from_fn(|j| {
        s.powi(3) * a[j] + 3. * s * s * t * c[j] + 3. * s * t * t * d[j] + t.powi(3) * b[j]
    })
}

/// The insertion handle lies on the rendered segment, including curved paths.
pub fn midpoint(element: &Element, index: usize) -> Point {
    // Work in local coordinates: editing shows one handle per segment.
    let points = element
        .points()
        .expect("midpoints require a linear element");
    let local = if element.arrow_type() == ArrowType::Curved {
        cubic_at(curve_segment(points, index), 0.5)
    } else {
        let a = points[index - 1];
        let b = points[index];
        [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]
    };
    [element.geometry.x + local[0], element.geometry.y + local[1]]
}

/// Normalize local coordinates without moving vertices or fixed segments.
pub fn set_vertices(element: &mut Element, world: &[Point]) {
    let Some(&origin) = world.first() else { return };
    let old = [element.geometry.x, element.geometry.y];
    let local: Vec<_> = world
        .iter()
        .map(|p| [p[0] - origin[0], p[1] - origin[1]])
        .collect();
    let b = point_bounds(&local);
    match &mut element.kind {
        ElementKind::Line { points, .. } | ElementKind::Arrow { points, .. } => *points = local,
        _ => return,
    }
    if let ElementKind::Arrow {
        elbow: Some(elbow), ..
    } = &mut element.kind
    {
        for segment in elbow.fixed_segments.iter_mut().flatten() {
            for p in [&mut segment.start, &mut segment.end] {
                p[0] += old[0] - origin[0];
                p[1] += old[1] - origin[1];
            }
        }
    }
    element.geometry = Geometry {
        x: origin[0],
        y: origin[1],
        width: b.width,
        height: b.height,
    };
    element.angle = 0.;
}

pub fn point_bounds(points: &[Point]) -> Geometry {
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for p in points {
        for axis in 0..2 {
            min[axis] = min[axis].min(p[axis]);
            max[axis] = max[axis].max(p[axis]);
        }
    }
    Geometry {
        x: min[0],
        y: min[1],
        width: max[0] - min[0],
        height: max[1] - min[1],
    }
}

pub fn flatten(element: &Element) -> Vec<Point> {
    let points = vertices(element);
    if points.len() < 3 {
        return points;
    }
    match element.arrow_type() {
        ArrowType::Straight => points,
        ArrowType::Curved => {
            let mut result = vec![points[0]];
            for i in 0..points.len() - 1 {
                let a = points[i];
                let b = points[i + 1];
                let segment = curve_segment(&points, i + 1);
                let steps = ((distance(a, b).sqrt() * 3.).ceil() as usize).clamp(12, 64);
                for n in 1..=steps {
                    result.push(cubic_at(segment, n as f64 / steps as f64));
                }
            }
            result
        }
        ArrowType::Elbow => {
            let points = elbow_stroke_points(&points);
            let mut result = vec![points[0]];
            for i in 1..points.len() - 1 {
                let [a, p, b] = elbow_corner(points[i - 1], points[i], points[i + 1]);
                result.push(a);
                for n in 1..=12 {
                    let t = n as f64 / 12.;
                    result.push(std::array::from_fn(|j| {
                        (1. - t).powi(2) * a[j] + 2. * (1. - t) * t * p[j] + t * t * b[j]
                    }));
                }
            }
            result.push(*points.last().unwrap());
            result
        }
    }
}

/// As in Excalidraw's generateElbowArrowShape, hide sub-unit jogs between
/// two long legs heading the same way. Keep U-turns and stored pins intact.
pub fn elbow_stroke_points(points: &[Point]) -> std::borrow::Cow<'_, [Point]> {
    let mut result = Vec::new();
    let mut start = 0;
    for (i, window) in points.windows(4).enumerate() {
        let [a, b, c, d] = [window[0], window[1], window[2], window[3]];
        if distance(b, c) < 1.
            && distance(a, b) >= 1.
            && distance(c, d) >= 1.
            && (b[0] - a[0]) * (d[0] - c[0]) + (b[1] - a[1]) * (d[1] - c[1]) > 0.
        {
            result.extend_from_slice(&points[start..i + 1]);
            start = i + 3;
        }
    }
    if start == 0 {
        points.into()
    } else {
        result.extend_from_slice(&points[start..]);
        result.into()
    }
}

fn elbow_radius(a: f64, b: f64) -> f64 {
    16_f64.min(a / 2.).min(b / 2.)
}

/// Start, control and end of the quadratic bend between two elbow segments.
pub fn elbow_corner(prev: Point, corner: Point, next: Point) -> [Point; 3] {
    let radius = elbow_radius(distance(prev, corner), distance(corner, next));
    [
        towards(corner, prev, radius),
        corner,
        towards(corner, next, radius),
    ]
}

pub fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn towards(a: Point, b: Point, length: f64) -> Point {
    let d = distance(a, b).max(1e-12);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * length / d)
}

/// Excalidraw stores labelPosition along the logical elbow polyline, not
/// the rounded stroke. Dragging a label must use the same metric as painting it.
fn label_path(element: &Element) -> Vec<Point> {
    if element.arrow_type() == ArrowType::Elbow {
        vertices(element)
    } else {
        flatten(element)
    }
}

pub fn point_at(element: &Element, fraction: f64) -> Point {
    let points = label_path(element);
    let mut remaining =
        points.windows(2).map(|s| distance(s[0], s[1])).sum::<f64>() * fraction.clamp(0., 1.);
    for pair in points.windows(2) {
        let length = distance(pair[0], pair[1]);
        if remaining <= length {
            return towards(pair[0], pair[1], remaining);
        }
        remaining -= length;
    }
    points
        .last()
        .copied()
        .unwrap_or([element.geometry.x, element.geometry.y])
}

pub fn nearest_fraction(element: &Element, p: Point) -> f64 {
    let points = label_path(element);
    let total = points.windows(2).map(|s| distance(s[0], s[1])).sum::<f64>();
    let mut travelled = 0.;
    let mut best = (f64::INFINITY, 0.);
    for s in points.windows(2) {
        let length = distance(s[0], s[1]);
        let t = (((p[0] - s[0][0]) * (s[1][0] - s[0][0]) + (p[1] - s[0][1]) * (s[1][1] - s[0][1]))
            / (length * length).max(1e-12))
        .clamp(0., 1.);
        let d = distance(p, towards(s[0], s[1], t * length));
        if d < best.0 {
            best = (d, travelled + t * length);
        }
        travelled += length;
    }
    best.1 / total.max(1e-12)
}

fn axis_heading(from: Point, to: Point) -> Point {
    let d = [to[0] - from[0], to[1] - from[1]];
    if d[0].abs() >= d[1].abs() {
        [if d[0] < 0. { -1. } else { 1. }, 0.]
    } else {
        [0., d[1].signum()]
    }
}

fn heading(target: Option<&Element>, p: Point, other: Point) -> Point {
    let Some(target) = target else {
        return axis_heading(p, other);
    };
    let center = geometry::center(target);
    let local = geometry::rotate_point(p, center, -target.angle);
    // Compare fractions of the two sides. A point near the bottom-right of
    // a wide node can be farther from the center in x while exiting below.
    let normal = axis_heading(
        [0., 0.],
        [
            (local[0] - center[0]) / target.geometry.width,
            (local[1] - center[1]) / target.geometry.height,
        ],
    );
    axis_heading(
        [0., 0.],
        geometry::rotate_point(normal, [0., 0.], target.angle),
    )
}

fn orthogonal(a: Point, b: Point) -> bool {
    (a[0] - b[0]).abs() < 1e-8 || (a[1] - b[1]).abs() < 1e-8
}

/// The coordinate held constant by an elbow segment (x for vertical).
/// Excalidraw's validateElbowPoints tolerates drift below one scene unit.
/// This is not the epsilon for simplifying or merging routing grid points.
pub(crate) fn elbow_axis(a: Point, b: Point) -> Option<usize> {
    let dx = (a[0] - b[0]).abs();
    let dy = (a[1] - b[1]).abs();
    (dx.min(dy) < 1.).then_some(usize::from(dx > dy))
}

pub(crate) fn valid_elbow_points(points: &[Point]) -> bool {
    points.windows(2).all(|p| elbow_axis(p[0], p[1]).is_some())
}

/// A rectilinear visibility grid around the two bound nodes. Like the official
/// elbow router, exits are cardinal and turns are penalized; unrelated objects
/// are not obstacles. State includes direction so turn cost is well-defined.
fn route_between(a: Point, b: Point, obstacles: &[Geometry]) -> Vec<Point> {
    if distance(a, b) < 1e-8 {
        return vec![a];
    }
    let obstacles: Vec<_> = obstacles
        .iter()
        .filter(|r| !inside(r, a) && !inside(r, b))
        .collect();
    let mut xs = vec![a[0], b[0], (a[0] + b[0]) / 2.];
    let mut ys = vec![a[1], b[1], (a[1] + b[1]) / 2.];
    for r in &obstacles {
        xs.extend([r.x - 40., r.x, r.x + r.width, r.x + r.width + 40.]);
        ys.extend([r.y - 40., r.y, r.y + r.height, r.y + r.height + 40.]);
    }
    for values in [&mut xs, &mut ys] {
        values.sort_by(f64::total_cmp);
        values.dedup_by(|a, b| (*a - *b).abs() < 1e-8);
    }
    let nodes: Vec<_> = ys
        .iter()
        .flat_map(|y| xs.iter().map(move |x| [*x, *y]))
        .collect();
    let start = nodes.iter().position(|p| distance(*p, a) < 1e-8).unwrap();
    let end = nodes.iter().position(|p| distance(*p, b) < 1e-8).unwrap();
    let mut costs = vec![f64::INFINITY; nodes.len() * 3];
    let mut previous = vec![usize::MAX; costs.len()];
    let mut queue = BinaryHeap::new();
    costs[start * 3 + 2] = 0.;
    queue.push(Reverse((0_u64, start * 3 + 2)));
    let bend = (a[0] - b[0]).abs() + (a[1] - b[1]).abs();
    let mut found = None;
    while let Some(Reverse((cost, state))) = queue.pop() {
        let cost = f64::from_bits(cost);
        if cost > costs[state] {
            continue;
        }
        let n = state / 3;
        if n == end {
            found = Some(state);
            break;
        }
        let x = n % xs.len();
        let y = n / xs.len();
        let adjacent = [
            x.checked_sub(1).map(|x| (y * xs.len() + x, 0)),
            (x + 1 < xs.len()).then_some((n + 1, 0)),
            y.checked_sub(1).map(|y| (y * xs.len() + x, 1)),
            (y + 1 < ys.len()).then_some((n + xs.len(), 1)),
        ];
        for (next, direction) in adjacent.into_iter().flatten() {
            if obstacles.iter().any(|r| crosses(r, nodes[n], nodes[next])) {
                continue;
            }
            let next_state = next * 3 + direction;
            let next_cost = cost
                + distance(nodes[n], nodes[next])
                + if state % 3 < 2 && state % 3 != direction {
                    bend
                } else {
                    0.
                };
            if next_cost < costs[next_state] {
                costs[next_state] = next_cost;
                previous[next_state] = state;
                queue.push(Reverse((next_cost.to_bits(), next_state)));
            }
        }
    }
    let Some(mut state) = found else {
        // Overlapping nodes or user-fixed segments inside a node: preserve
        // orthogonality rather than returning an empty or partially valid path.
        return vec![a, [b[0], a[1]], b];
    };
    let mut path = Vec::new();
    loop {
        path.push(nodes[state / 3]);
        if previous[state] == usize::MAX {
            break;
        }
        state = previous[state];
    }
    path.reverse();
    simplify(&mut path);
    path
}

fn inside(r: &Geometry, p: Point) -> bool {
    p[0] > r.x + 1e-8
        && p[0] < r.x + r.width - 1e-8
        && p[1] > r.y + 1e-8
        && p[1] < r.y + r.height - 1e-8
}

fn crosses(r: &Geometry, a: Point, b: Point) -> bool {
    inside(r, a)
        || inside(r, b)
        || if (a[0] - b[0]).abs() < 1e-8 {
            a[0] > r.x
                && a[0] < r.x + r.width
                && a[1].min(b[1]) < r.y + r.height
                && a[1].max(b[1]) > r.y
        } else {
            a[1] > r.y
                && a[1] < r.y + r.height
                && a[0].min(b[0]) < r.x + r.width
                && a[0].max(b[0]) > r.x
        }
}

fn simplify(points: &mut Vec<Point>) {
    points.dedup_by(|a, b| distance(*a, *b) < 1e-8);
    let mut i = 1;
    while i + 1 < points.len() {
        let a = points[i - 1];
        let b = points[i];
        let c = points[i + 1];
        if orthogonal(a, c) && (distance(a, b) + distance(b, c) - distance(a, c)).abs() < 1e-8 {
            points.remove(i);
        } else {
            i += 1;
        }
    }
}

/// Re-route free portions only; pinned segments remain at their scene positions.
/// Imported routes/flags remain intact until endpoints or bound obstacles change.
pub fn route_elbow(
    element: &mut Element,
    ends: [Point; 2],
    targets: [Option<&Element>; 2],
    force: bool,
) {
    let ElementKind::Arrow {
        elbow: Some(elbow),
        points,
        ..
    } = &element.kind
    else {
        return;
    };
    let old = vertices(element);
    let obstructed = old.windows(2).enumerate().any(|(i, pair)| {
        i > 0
            && i + 2 < old.len()
            && targets
                .iter()
                .flatten()
                .any(|target| crosses(&geometry::bounds(target), pair[0], pair[1]))
    });
    if !force
        && !obstructed
        && valid_elbow_points(points)
        && endpoints(element).is_some_and(|previous| {
            distance(previous[0], ends[0]) < 1e-8 && distance(previous[1], ends[1]) < 1e-8
        })
    {
        return;
    }
    let origin = [element.geometry.x, element.geometry.y];
    let fixed: Vec<_> = elbow
        .fixed_segments
        .iter()
        .flatten()
        .map(|s| {
            (
                s.index,
                [s.start, s.end].map(|p| [p[0] + origin[0], p[1] + origin[1]]),
            )
        })
        .collect();
    let obstacles: Vec<_> = targets
        .iter()
        .flatten()
        .map(|e| {
            let mut r = geometry::bounds(e);
            r.x -= 5.;
            r.y -= 5.;
            r.width += 10.;
            r.height += 10.;
            r
        })
        .collect();
    let headings = [
        heading(targets[0], ends[0], ends[1]),
        heading(targets[1], ends[1], ends[0]),
    ];
    let portals: [Point; 2] = std::array::from_fn(|i| {
        if let Some(target) = targets[i] {
            let r = geometry::bounds(target);
            let h = headings[i];
            // A fixed bend can be much closer than the automatic 40-unit
            // clearance. Never go past it only to double back to the pin.
            let pin = if i == 0 {
                fixed.first().map(|(_, segment)| segment[0])
            } else {
                fixed.last().map(|(_, segment)| segment[1])
            };
            if let Some(pin) = pin {
                let axis = usize::from(h[0] == 0.);
                let ahead = (pin[axis] - ends[i][axis]) * h[axis];
                if ahead > 0.
                    && (pin[1 - axis] - ends[i][1 - axis]).abs() < 1.
                    && !obstacles.iter().any(|r| crosses(r, ends[i], pin))
                {
                    return pin;
                }
                if ahead > 0. && ahead < 80. {
                    return [
                        ends[i][0] + h[0] * ahead / 2.,
                        ends[i][1] + h[1] * ahead / 2.,
                    ];
                }
            }
            if h[0] < 0. {
                [r.x - 40., ends[i][1]]
            } else if h[0] > 0. {
                [r.x + r.width + 40., ends[i][1]]
            } else if h[1] < 0. {
                [ends[i][0], r.y - 40.]
            } else {
                [ends[i][0], r.y + r.height + 40.]
            }
        } else {
            ends[i]
        }
    });
    let mut path = vec![ends[0]];
    if distance(ends[0], portals[0]) > 1e-8 {
        path.push(portals[0]);
    }
    let mut pinned = std::collections::BTreeMap::new();
    for (index, segment) in fixed {
        let connector = route_between(*path.last().unwrap(), segment[0], &obstacles);
        path.extend_from_slice(&connector[1..]);
        if distance(*path.last().unwrap(), segment[0]) > 1e-8 {
            path.push(segment[0]);
        }
        path.push(segment[1]);
        pinned.insert(index, path.len() - 1);
    }
    let connector = route_between(*path.last().unwrap(), portals[1], &obstacles);
    path.extend_from_slice(&connector[1..]);
    if distance(*path.last().unwrap(), ends[1]) > 1e-8 {
        path.push(ends[1]);
    }
    if pinned.is_empty() {
        simplify(&mut path);
    }
    if path.len() < 2 {
        // Coincident free endpoints are not a valid newly created element.
        return;
    }
    set_vertices(element, &path);
    let points = element.points().unwrap().to_vec();
    element.attributes.extensions.reindex_segments(&pinned);
    if let ElementKind::Arrow {
        elbow: Some(elbow), ..
    } = &mut element.kind
    {
        elbow.fixed_segments = Some(
            pinned
                .into_values()
                .filter(|&index| index > 1 && index + 1 < points.len())
                .map(|index| FixedSegment {
                    index,
                    start: points[index - 1],
                    end: points[index],
                })
                .collect(),
        );
        elbow.start_is_special = Some(false);
        elbow.end_is_special = Some(false);
    }
}

pub fn move_segment(element: &mut Element, index: usize, point: Point) {
    let mut points = vertices(element);
    if index == 0 || index >= points.len() {
        return;
    }
    let a = points[index - 1];
    let b = points[index];
    let Some(axis) = elbow_axis(a, b) else { return };
    // Keep endpoint positions; insert short free connectors for end segments.
    let mut moved_index = index;
    if index == points.len() - 1 {
        points.push(b);
    }
    if index == 1 {
        points.insert(0, a);
        moved_index += 1;
    }
    points[moved_index - 1][axis] = point[axis];
    points[moved_index][axis] = point[axis];
    set_vertices(element, &points);
    let local = element.points().unwrap().to_vec();
    if let ElementKind::Arrow {
        elbow: Some(elbow), ..
    } = &mut element.kind
    {
        let segments = elbow.fixed_segments.get_or_insert_with(Vec::new);
        if index == 1 {
            let mut remap = std::collections::BTreeMap::new();
            for fixed in segments.iter_mut() {
                remap.insert(fixed.index, fixed.index + 1);
                fixed.index += 1;
            }
            element.attributes.extensions.reindex_segments(&remap);
        }
        if !segments.iter().any(|s| s.index == moved_index) {
            segments.push(FixedSegment {
                index: moved_index,
                start: [0.; 2],
                end: [0.; 2],
            });
        }
        segments.sort_by_key(|s| s.index);
        for fixed in segments {
            fixed.start = local[fixed.index - 1];
            fixed.end = local[fixed.index];
        }
        elbow.start_is_special = Some(false);
        elbow.end_is_special = Some(false);
    }
}

pub struct Marker {
    pub points: Vec<Point>,
    pub filled: bool,
}

pub fn markers(element: &Element, start: bool) -> Vec<Marker> {
    let Some(heads) = element.heads() else {
        return vec![];
    };
    let head = if start { heads.start } else { heads.end };
    if head == Arrowhead::None {
        return vec![];
    }
    let mut path = flatten(element);
    if start {
        path.reverse();
    }
    let Some(&tip) = path.last() else {
        return vec![];
    };
    let Some(&prev) = path.iter().rev().find(|p| distance(**p, tip) > 1e-8) else {
        return vec![];
    };
    if head == Arrowhead::Arrow && distance(prev, tip) < 0.001 {
        return vec![];
    }
    // The rendered tangent controls direction, but size depends on the
    // original vertices, not the sampling density of the rounded stroke.
    let size = marker_size::at_end(element, start, head);
    let length = size.length;
    if length == 0. {
        return vec![];
    }
    let u = [
        (tip[0] - prev[0]) / distance(tip, prev),
        (tip[1] - prev[1]) / distance(tip, prev),
    ];
    let map = |p: Point| {
        [
            tip[0] - p[0] * u[0] - p[1] * u[1],
            tip[1] - p[0] * u[1] + p[1] * u[0],
        ]
    };
    let stroke = |points: Vec<Point>, filled| Marker {
        points: points.into_iter().map(map).collect(),
        filled,
    };
    let circle = |x: f64, diameter: f64, filled| {
        let radius = diameter.max(0.) / 2.;
        stroke(
            (0..=32)
                .map(|i| {
                    let a = i as f64 * std::f64::consts::TAU / 32.;
                    [x + radius * a.cos(), radius * a.sin()]
                })
                .collect(),
            filled,
        )
    };
    let bar = |x, half: f64| stroke(vec![[x, -half], [x, half]], false);
    let angle = marker_size::angle(head, length);
    let wings = vec![
        [length * angle.cos(), length * angle.sin()],
        [0., 0.],
        [length * angle.cos(), -length * angle.sin()],
    ];
    match head {
        Arrowhead::None => vec![],
        Arrowhead::Arrow => vec![stroke(wings, false)],
        Arrowhead::Bar => vec![bar(0., length)],
        Arrowhead::Circle | Arrowhead::CircleOutline => {
            vec![circle(
                0.,
                length + element.style.stroke_width - 2.,
                head == Arrowhead::Circle,
            )]
        }
        Arrowhead::Triangle | Arrowhead::TriangleOutline => {
            let mut p = wings;
            p.push(p[0]);
            vec![stroke(p, head == Arrowhead::Triangle)]
        }
        Arrowhead::Diamond | Arrowhead::DiamondOutline => vec![stroke(
            vec![
                [0., 0.],
                [length * angle.cos(), length * angle.sin()],
                [length * 2., 0.],
                [length * angle.cos(), -length * angle.sin()],
                [0., 0.],
            ],
            head == Arrowhead::Diamond,
        )],
        _ => {
            let mut result = Vec::new();
            let crossbar =
                |offset: f64| bar(size.bar * (angle.cos() + offset), size.bar * angle.sin());
            if matches!(
                head,
                Arrowhead::CardinalityMany
                    | Arrowhead::CardinalityOneOrMany
                    | Arrowhead::CardinalityZeroOrMany
            ) {
                let x = length * (1. - angle.cos());
                let y = length * angle.sin();
                result.push(stroke(vec![[x, -y], [length, 0.], [x, y]], false));
            } else if head != Arrowhead::CardinalityZeroOrOne {
                result.push(crossbar(0.));
            }
            if matches!(
                head,
                Arrowhead::CardinalityZeroOrOne | Arrowhead::CardinalityZeroOrMany
            ) {
                result.push(circle(
                    marker_size::CIRCLE_OFFSET * size.circle,
                    marker_size::CIRCLE_SCALE * (size.circle + element.style.stroke_width - 2.),
                    false,
                ));
            }
            match head {
                Arrowhead::CardinalityExactlyOne | Arrowhead::CardinalityZeroOrOne => {
                    result.push(crossbar(marker_size::INNER_BAR_OFFSET));
                }
                Arrowhead::CardinalityOneOrMany => {
                    result.push(crossbar(marker_size::MANY_BAR_OFFSET))
                }
                _ => {}
            }
            result
        }
    }
}
