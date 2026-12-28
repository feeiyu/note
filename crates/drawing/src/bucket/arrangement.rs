//! Split ideal strokes at their intersections and walk the faces of the
//! resulting planar graph. Everything here is in scene units, independent of
//! viewport resolution. Bound both input and intersection growth.
use super::{Boundary, Failure};
use crate::{
    geometry::{Point, polygon_contains, segment_distance},
    linear::{MAX_POLYGON_POINTS, distance},
};
use std::collections::{HashMap, HashSet};

pub(super) const MAX_SEGMENTS: usize = 2560;
const MAX_CUTS: usize = MAX_SEGMENTS * 8;
const GAP: f64 = 6.;
const MIN_AREA: f64 = 4.;

#[derive(Clone, Copy)]
struct Segment {
    a: Point,
    b: Point,
    source: usize,
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

impl Segment {
    fn at(self, t: f64) -> Point {
        std::array::from_fn(|i| self.a[i] + (self.b[i] - self.a[i]) * t)
    }

    fn projection(self, point: Point) -> f64 {
        let [x, y] = sub(self.b, self.a);
        let [dx, dy] = sub(point, self.a);
        (x * dx + y * dy) / (x * x + y * y)
    }

    fn intersect(self, other: Self, left: &mut Vec<f64>, right: &mut Vec<f64>) {
        let u = sub(self.b, self.a);
        let v = sub(other.b, other.a);
        let offset = sub(other.a, self.a);
        let det = cross(u, v);
        if det.abs() < 1e-9 {
            if cross(offset, u).abs() < 1e-8 {
                // Collinear overlap: keep both endpoints of the shared length.
                for (line, points, cuts) in [
                    (self, [other.a, other.b], left),
                    (other, [self.a, self.b], right),
                ] {
                    for p in points {
                        let t = line.projection(p);
                        if t > 0. && t < 1. {
                            cuts.push(t);
                        }
                    }
                }
            }
            return;
        }
        let t = cross(offset, v) / det;
        let s = cross(offset, u) / det;
        if (0. ..=1.).contains(&t) && (0. ..=1.).contains(&s) {
            left.push(t);
            right.push(s);
        }
    }
}

/// Add short connectors rather than dragging the corners of a shape to meet
/// a nearby stroke. Project onto the edge, not just its endpoints.
fn bridge(segments: &mut Vec<Segment>, boundaries: &[Boundary]) -> Result<(), Failure> {
    let mut ends = Vec::new();
    for (source, line) in boundaries.iter().enumerate() {
        if !line.stroke || line.path.first() == line.path.last() {
            continue;
        }
        for a in [line.path[0], *line.path.last().unwrap()] {
            ends.push((source, a));
        }
    }
    if ends.is_empty() {
        return Ok(());
    }
    // Only project ends within GAP of an edge. Visit edges in scene order
    // so ties still choose the last edge, and emit bridges in input order.
    let mut order: Vec<_> = (0..ends.len()).collect();
    order.sort_unstable_by(|&i, &j| ends[i].1[0].total_cmp(&ends[j].1[0]));
    let mut nearest = vec![None; ends.len()];
    for &edge in segments.iter().filter(|e| boundaries[e.source].stroke) {
        let left = edge.a[0].min(edge.b[0]) - GAP;
        let right = edge.a[0].max(edge.b[0]) + GAP;
        let start = order.partition_point(|&i| ends[i].1[0] < left);
        for &i in &order[start..] {
            let (source, a) = ends[i];
            if a[0] > right {
                break;
            }
            if (edge.source == source && (edge.a == a || edge.b == a))
                || a[1] < edge.a[1].min(edge.b[1]) - GAP
                || a[1] > edge.a[1].max(edge.b[1]) + GAP
            {
                continue;
            }
            let b = edge.at(edge.projection(a).clamp(0., 1.));
            let d = distance(a, b);
            if d <= nearest[i].map_or(GAP, |(best, _)| best) {
                nearest[i] = Some((d, b));
            }
        }
    }
    for ((source, a), target) in ends.into_iter().zip(nearest) {
        if let Some((d, b)) = target
            && d > 1e-6
        {
            segments.push(Segment { a, b, source });
            if segments.len() > MAX_SEGMENTS * 2 {
                return Err(Failure::TooComplex);
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Graph {
    ids: HashMap<[i64; 2], usize>,
    vertices: Vec<Point>,
    neighbors: Vec<Vec<usize>>,
    sources: HashMap<(usize, usize), usize>,
}

impl Graph {
    fn id(&mut self, p: Point) -> usize {
        // The two projections of an intersection may straddle a cell edge.
        // Neighboring cells must be considered even when roundoff is tiny.
        let [x, y] = p.map(|v| (v * 2.).floor() as i64);
        for i in x - 1..=x + 1 {
            for j in y - 1..=y + 1 {
                if let Some(&id) = self.ids.get(&[i, j])
                    && (self.vertices[id][0] - p[0]).abs() <= 0.5
                    && (self.vertices[id][1] - p[1]).abs() <= 0.5
                {
                    return id;
                }
            }
        }
        let id = self.vertices.len();
        self.ids.insert([x, y], id);
        self.vertices.push(p);
        self.neighbors.push(Vec::new());
        id
    }

    fn connect(&mut self, a: Point, b: Point, source: usize) {
        let a = self.id(a);
        let b = self.id(b);
        if a == b {
            return;
        }
        for (from, to) in [(a, b), (b, a)] {
            if self.sources.insert((from, to), source).is_none() {
                self.neighbors[from].push(to);
            }
        }
    }

    fn faces(mut self) -> Vec<Face> {
        // Remove dangling strokes; they don't subdivide a region.
        let mut ends: Vec<_> = (0..self.vertices.len())
            .filter(|&v| self.neighbors[v].len() == 1)
            .collect();
        while let Some(v) = ends.pop() {
            if let Some(w) = self.neighbors[v].pop() {
                self.neighbors[w].retain(|&u| u != v);
                if self.neighbors[w].len() == 1 {
                    ends.push(w);
                }
            }
        }

        // Keep the same face to the right of each directed edge. At its end
        // take the neighbor immediately preceding the reverse edge in angle
        // order. This permutation visits each half-edge exactly once.
        let mut next = HashMap::new();
        for (v, adjacent) in self.neighbors.iter_mut().enumerate() {
            let angle = |w| {
                let [x, y] = sub(self.vertices[w], self.vertices[v]);
                y.atan2(x)
            };
            adjacent.sort_by(|&a, &b| angle(a).total_cmp(&angle(b)));
            for (i, &u) in adjacent.iter().enumerate() {
                next.insert((u, v), adjacent[(i + adjacent.len() - 1) % adjacent.len()]);
            }
        }
        let mut faces = Vec::new();
        for (v, adjacent) in self.neighbors.iter().enumerate() {
            for &w in adjacent {
                let mut edge = (v, w);
                let mut path = Vec::new();
                let mut sources = HashSet::new();
                while let Some(to) = next.remove(&edge) {
                    path.push(self.vertices[edge.0]);
                    sources.insert(self.sources[&edge]);
                    edge = (edge.1, to);
                }
                if path.len() >= 3 {
                    path.push(path[0]);
                    let area = area(&path);
                    if area.abs() >= MIN_AREA {
                        faces.push(Face {
                            path,
                            sources,
                            area,
                        });
                    }
                }
            }
        }
        faces
    }
}

pub(super) fn area(path: &[Point]) -> f64 {
    path.windows(2).map(|p| cross(p[0], p[1])).sum::<f64>() / 2.
}

pub(super) struct Face {
    pub path: Vec<Point>,
    pub sources: HashSet<usize>,
    area: f64,
}

/// Iterative Douglas–Peucker. Keep holes intact by simplifying before adding
/// the two coincident edges that link each island to the outer contour.
fn simplify(path: &[Point], tolerance: f64) -> Vec<Point> {
    let mut stack = vec![(0, path.len() - 1)];
    let mut result = vec![path[0]];
    while let Some((first, last)) = stack.pop() {
        let mut best = tolerance;
        let mut split = None;
        for i in first + 1..last {
            let d = segment_distance(path[i], path[first], path[last]);
            if d > best {
                best = d;
                split = Some(i);
            }
        }
        if let Some(mid) = split {
            stack.push((mid, last));
            stack.push((first, mid));
        } else {
            result.push(path[last]);
        }
    }
    result
}

fn select(mut faces: Vec<Face>, point: Point) -> Result<Face, Failure> {
    let index = faces
        .iter()
        .enumerate()
        .filter(|(_, f)| f.area > 0. && polygon_contains(&f.path, point))
        .min_by(|(_, a), (_, b)| a.area.total_cmp(&b.area))
        .map(|(index, _)| index)
        .ok_or(Failure::Open)?;
    let mut chosen = faces.swap_remove(index);
    // Negative rings are the exterior walks of disconnected components.
    faces.retain(|f| {
        f.area < 0.
            && !polygon_contains(&f.path, point)
            && polygon_contains(&chosen.path, f.path[0])
    });
    faces.sort_by(|a, b| a.area.total_cmp(&b.area));
    let mut holes: Vec<Face> = Vec::new();
    for f in faces {
        if !holes
            .iter()
            .any(|outer| polygon_contains(&outer.path, f.path[0]))
        {
            holes.push(f);
        }
    }
    'simplify: for tolerance in [0.05, 0.25, 0.5, 1., 2.] {
        let mut path = simplify(&chosen.path, tolerance);
        if path.len() > MAX_POLYGON_POINTS {
            continue;
        }
        for hole in &holes {
            let ring = simplify(&hole.path, tolerance);
            if path.len() + 1 + ring.len() > MAX_POLYGON_POINTS {
                continue 'simplify;
            }
            let index = (0..path.len() - 1)
                .min_by(|&a, &b| distance(path[a], ring[0]).total_cmp(&distance(path[b], ring[0])))
                .unwrap();
            let join = path[index];
            path.splice(index..index, std::iter::once(join).chain(ring));
        }
        if area(&path) >= MIN_AREA && polygon_contains(&path, point) {
            chosen.path = path;
            for hole in holes {
                chosen.sources.extend(hole.sources);
            }
            return Ok(chosen);
        }
    }
    Err(Failure::TooComplex)
}

// Sweep an index rather than the segments themselves. Graph construction
// needs the original layer order for coincident edges and adjacent faces.
fn intersection_cuts(segments: &[Segment]) -> Result<Vec<Vec<f64>>, Failure> {
    let mut order: Vec<_> = segments
        .iter()
        .enumerate()
        .map(|(i, s)| (s.a[0].min(s.b[0]), i))
        .collect();
    order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut cuts = vec![vec![0., 1.]; segments.len()];
    let mut count = 0;
    for (pos, &(_, i)) in order.iter().enumerate() {
        let edge = segments[i];
        let right = edge.a[0].max(edge.b[0]);
        let top = edge.a[1].min(edge.b[1]);
        let bottom = edge.a[1].max(edge.b[1]);
        for &(left, j) in &order[pos + 1..] {
            // Equal coordinates matter for vertical edges and T-junctions.
            if left > right {
                break;
            }
            let other = segments[j];
            if other.a[1].min(other.b[1]) > bottom || other.a[1].max(other.b[1]) < top {
                continue;
            }
            // Keep the original operand order for floating-point projections.
            let (hi, lo) = (i.max(j), i.min(j));
            let (before, after) = cuts.split_at_mut(hi);
            let start = after[0].len() + before[lo].len();
            segments[hi].intersect(segments[lo], &mut after[0], &mut before[lo]);
            count += after[0].len() + before[lo].len() - start;
            if count > MAX_CUTS {
                return Err(Failure::TooComplex);
            }
        }
    }
    Ok(cuts)
}

pub(super) fn region(boundaries: &[Boundary], point: Point) -> Result<Face, Failure> {
    let mut segments = Vec::new();
    for (source, line) in boundaries.iter().enumerate() {
        for edge in line.path.windows(2) {
            if distance(edge[0], edge[1]) > 1e-6 {
                segments.push(Segment {
                    a: edge[0],
                    b: edge[1],
                    source,
                });
            }
        }
    }
    bridge(&mut segments, boundaries)?;
    let cuts = intersection_cuts(&segments)?;
    let mut graph = Graph::default();
    let mut visibility_budget = 8_000_000usize;
    for (edge, mut cuts) in segments.into_iter().zip(cuts) {
        let line = &boundaries[edge.source];
        if !line.stroke {
            continue;
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        for interval in cuts.windows(2) {
            let mid = edge.at((interval[0] + interval[1]) / 2.);
            let mut hidden = false;
            // Cuts include opaque paint edges. Test visibility only between
            // cuts and preserve outlines that still show along a paint edge.
            for upper in boundaries[edge.source + 1..].iter().filter(|b| b.opaque) {
                visibility_budget = visibility_budget
                    .checked_sub(upper.path.len())
                    .ok_or(Failure::TooComplex)?;
                if polygon_contains(&upper.path, mid)
                    && upper
                        .path
                        .windows(2)
                        .all(|p| segment_distance(mid, p[0], p[1]) > line.margin)
                {
                    hidden = true;
                    break;
                }
            }
            if !hidden {
                graph.connect(edge.at(interval[0]), edge.at(interval[1]), line.index);
            }
        }
    }
    select(graph.faces(), point)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_matches_pairwise_cuts_in_input_order() {
        let mut segments = Vec::new();
        // Mixed directions, equal X starts, collinear overlap, a T-junction,
        // and pairs sharing only their right/left endpoint.
        for (a, b) in [
            ([8., 2.], [-3., 2.]),
            ([0., 8.], [0., 2.]),
            ([0., 5.], [0., 10.]),
            ([8., 2.], [13., -1.]),
            ([4., 2.], [2., 2.]),
            ([-1., 4.], [9., 0.]),
        ] {
            segments.push(Segment { a, b, source: 0 });
        }
        let mut actual = intersection_cuts(&segments).unwrap();
        let mut expected = vec![vec![0., 1.]; segments.len()];
        for (i, &edge) in segments.iter().enumerate() {
            let (before, after) = expected.split_at_mut(i);
            for (j, &other) in segments[..i].iter().enumerate() {
                edge.intersect(other, &mut after[0], &mut before[j]);
            }
        }
        for cuts in actual.iter_mut().chain(&mut expected) {
            cuts.sort_by(f64::total_cmp);
        }
        assert_eq!(actual, expected);
    }
}
