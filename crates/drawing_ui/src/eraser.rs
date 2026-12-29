//! Excalidraw eraser/index.ts: test the raw pointer segment, not the
//! streamlined trail. Only the ids change until the button is released.
use crate::frame;
use drawing::{
    Element, ElementKind, Geometry, Scene, frames, geometry, geometry::Point, linear, relations,
};
use lyon_geom::LineSegment;
use std::{ops::Range, sync::Arc};

type Segment = LineSegment<f64>;

fn segment(a: Point, b: Point) -> Segment {
    Segment {
        from: a.into(),
        to: b.into(),
    }
}

fn clip(path: Segment, b: &Geometry) -> Option<Segment> {
    path.clipped_x(b.x..b.x + b.width)?
        .clipped_y(b.y..b.y + b.height)
}

fn touches(path: &Segment, edge: Segment, tolerance: f64) -> bool {
    let squared = tolerance * tolerance;
    path.intersects(&edge)
        || edge.square_distance_to_point(path.from) <= squared
        || edge.square_distance_to_point(path.to) <= squared
        || path.square_distance_to_point(edge.from) <= squared
        || path.square_distance_to_point(edge.to) <= squared
}

fn reach(element: &Element, zoom: f64) -> f64 {
    let width = element.style.stroke_width;
    match element.kind {
        ElementKind::FreeDraw(_) => (5. / zoom).max(2.25),
        ElementKind::Arrow { .. } | ElementKind::Line { .. } if !linear::is_polygon(element) => {
            width.max(2. * width / zoom)
        }
        _ => width / 2.,
    }
}

fn swept(element: &Element, path: &Segment, labeled: bool, reach: f64) -> bool {
    // A short stroke may start and end entirely inside a filled shape,
    // text, image or labeled container. Hollow shapes require an edge hit.
    geometry::hit_with_interior(element, path.from.into(), 0., labeled)
        || geometry::outline(element)
            .windows(2)
            .any(|pair| touches(path, segment(pair[0], pair[1]), reach))
}

struct Candidate {
    index: usize,
    unit: Range<usize>,
    bounds: Geometry,
    frame: Option<Geometry>,
    reach: f64,
    labeled: bool,
}

/// A gesture owns its immutable source. Only visible elements need hit
/// tests, but hitting a group still affects its offscreen members.
pub(super) struct Sweep {
    scene: Arc<Scene>,
    visible: Geometry,
    zoom: f64,
    candidates: Vec<Candidate>,
}

impl Sweep {
    pub(super) fn new(scene: Arc<Scene>, visible: Geometry, zoom: f64) -> Self {
        let frames = frames::index(&scene);
        let locked = relations::locked_units(&scene);
        let mut candidates = Vec::new();
        for unit in relations::selection_units(&scene) {
            for index in unit.clone() {
                let element = &scene.elements[index];
                if locked.contains(element.id.as_str()) {
                    continue;
                }
                let frame = element
                    .frame_id()
                    .and_then(|id| frames.get(id))
                    .map(|f| &f.geometry);
                if frame.is_some_and(|f| !geometry::overlaps(f, &visible, 0.)) {
                    continue;
                }
                let reach = reach(element, zoom);
                let margin = reach + element.style.stroke_width;
                let mut bounds = geometry::bounds(element);
                bounds.x -= margin;
                bounds.y -= margin;
                bounds.width += 2. * margin;
                bounds.height += 2. * margin;
                if !geometry::overlaps(&bounds, &visible, 0.)
                    || frame.is_some_and(|f| !geometry::overlaps(f, &bounds, 0.))
                {
                    continue;
                }
                let labeled = scene
                    .elements
                    .get(index + 1)
                    .and_then(Element::container_id)
                    == Some(element.id.as_str());
                candidates.push(Candidate {
                    index,
                    unit: unit.clone(),
                    bounds,
                    frame: frame.cloned(),
                    reach,
                    labeled,
                });
            }
        }
        Self {
            scene,
            visible,
            zoom,
            candidates,
        }
    }

    pub(super) fn is_current(&self, scene: &Scene) -> bool {
        std::ptr::eq(self.scene.as_ref(), scene)
    }

    pub(super) fn update_view(&mut self, visible: Geometry, zoom: f64) {
        if self.visible != visible || self.zoom != zoom {
            *self = Self::new(self.scene.clone(), visible, zoom);
        }
    }

    pub(super) fn apply(
        &self,
        pending: &mut relations::Selection,
        start: Point,
        end: Point,
        restore: bool,
    ) {
        // Mouse-up can be outside the canvas; never sweep past its edge.
        let Some(path) = clip(segment(start, end), &self.visible) else {
            return;
        };
        let area = crate::interaction::rectangle(path.from.into(), path.to.into());
        for target in &self.candidates {
            if !geometry::overlaps(&target.bounds, &area, 0.) {
                continue;
            }
            let element = &self.scene.elements[target.index];
            if pending.contains(&element.id) != restore {
                continue;
            }
            let path = if let Some(frame) = &target.frame {
                let Some(clipped) = clip(path, frame) else {
                    continue;
                };
                clipped
            } else {
                path
            };
            if swept(element, &path, target.labeled, target.reach) {
                for e in &self.scene.elements[target.unit.clone()] {
                    if restore {
                        pending.remove(&e.id);
                    } else {
                        pending.insert(e.id.clone());
                    }
                }
            }
        }
    }
}

/// App.getElementsAtPosition on a stationary click hits all layers, not
/// just the top one. It does not expand the hit to the rest of a group.
pub(super) fn click(scene: &Scene, point: Point, zoom: f64) -> relations::Selection {
    let frames = frames::index(scene);
    let labels = relations::label_index(scene);
    let locked = relations::locked_units(scene);
    scene
        .elements
        .iter()
        .filter(|e| {
            if locked.contains(e.id.as_str())
                || e.container_id().is_some()
                || e.frame_id()
                    .and_then(|id| frames.get(id))
                    .is_some_and(|frame| !geometry::contains(&frame.geometry, point))
            {
                return false;
            }
            let label = labels.get(e.id.as_str());
            // App.getElementHitThreshold: 85% of the 8px collision radius.
            // geometry::hit already adds half a stroke to its tolerance.
            let tolerance = (6.8 / zoom - e.style.stroke_width / 2.).max(0.1);
            (e.is_frame() && frame::title_hit(e, point, zoom))
                || label.is_some_and(|label| geometry::hit(label, point, tolerance))
                || geometry::hit_with_interior(e, point, tolerance, label.is_some())
        })
        .map(|e| e.id.clone())
        .collect()
}
