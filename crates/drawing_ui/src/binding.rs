//! Transient arrow affordances. Hover and committed endpoints use one resolver;
//! none of the highlight geometry or colors is stored in the document.
use super::*;
use drawing::{ArrowType, PointBinding, geometry, linear, relations};

pub(crate) struct Suggestion<'a> {
    pub target: &'a Element,
    pub midpoints: Vec<[f64; 2]>,
    pub active: Option<[f64; 2]>,
    pointer: [f64; 2],
    elbow: bool,
    mode: drawing::BindMode,
}

impl Suggestion<'_> {
    pub fn binding(&self) -> PointBinding {
        let point = self.active.unwrap_or(self.pointer);
        if self.elbow {
            return relations::bind_elbow_to(self.target, point);
        }
        let mut binding = relations::bind_to(self.target, point);
        if let drawing::BindingAnchor::Fixed(anchor) = &mut binding.anchor {
            anchor.mode = self.mode;
        }
        binding
    }
}

/// Cardinal points follow the actual rounded/rotated contour, not its AABB.
pub(crate) fn midpoints(target: &Element) -> [[f64; 2]; 4] {
    let g = &target.geometry;
    [
        [g.x + g.width / 2., g.y],
        [g.x + g.width, g.y + g.height / 2.],
        [g.x + g.width / 2., g.y + g.height],
        [g.x, g.y + g.height / 2.],
    ]
    .map(|p| {
        relations::boundary(
            target,
            geometry::rotate_point(p, geometry::center(target), target.angle),
            0.,
        )
    })
}

pub(crate) fn suggest(
    scene: &Scene,
    pointer: [f64; 2],
    zoom: f64,
    arrow_type: ArrowType,
    modifiers: Modifiers,
) -> Option<Suggestion<'_>> {
    if modifiers.control || modifiers.platform {
        return None;
    }
    let tolerance = 10. / zoom;
    let target = relations::target_at(scene, pointer, tolerance)?;
    let elbow = arrow_type == ArrowType::Elbow;
    // Only points clearly inside the contour use interior binding. The border
    // band stays orbit-bound, independent of fill and viewport scale.
    let inside = geometry::hit_with_interior(target, pointer, 0., true)
        && geometry::outline(target)
            .windows(2)
            .all(|edge| geometry::segment_distance(pointer, edge[0], edge[1]) > tolerance);
    let mode = if !elbow && (modifiers.alt || inside) {
        drawing::BindMode::Inside
    } else {
        drawing::BindMode::Orbit
    };
    let mut suggestion = Suggestion {
        target,
        midpoints: Vec::new(),
        active: None,
        pointer,
        elbow,
        mode,
    };
    if modifiers.shift || modifiers.alt {
        return Some(suggestion);
    }
    let points = midpoints(target);
    // Discoverability depends on hovering the target, not on snap distance.
    // Keep all anchors visible even when none is currently eligible to snap.
    suggestion.midpoints = points.to_vec();
    if !elbow && geometry::hit_with_interior(target, pointer, 0., true) {
        return Some(suggestion);
    }
    let closest = *points
        .iter()
        .min_by(|a, b| linear::distance(**a, pointer).total_cmp(&linear::distance(**b, pointer)))
        .unwrap();
    let distance = linear::distance(closest, pointer);
    if distance <= tolerance {
        suggestion.active = Some(closest);
    }
    Some(suggestion)
}

impl DrawingEditor {
    pub(crate) fn binding_suggestion(
        &self,
        position: Point<Pixels>,
        modifiers: Modifiers,
    ) -> Option<Suggestion<'_>> {
        if !self.editable() || self.space_pan || self.text.is_some() || self.popup.is_some() {
            return None;
        }
        let point = self.viewport.to_scene(position, self.bounds);
        let (point, arrow_type) = match &self.gesture {
            None if self.tool == Tool::Arrow => (point, self.arrow_type),
            Some(Gesture::CreatePath { start, .. }) if self.tool == Tool::Arrow => (
                interaction::path_tip(*start, point, modifiers),
                self.arrow_type,
            ),
            Some(Gesture::Path(draft)) if self.tool == Tool::Arrow => {
                (draft.tip(), self.arrow_type)
            }
            Some(Gesture::Endpoint { id, start }) => {
                let arrow = self
                    .document
                    .scene()
                    .elements
                    .iter()
                    .find(|e| e.id == *id)?;
                if !matches!(arrow.kind, ElementKind::Arrow { .. }) {
                    return None;
                }
                let ends = linear::endpoints(arrow)?;
                (
                    interaction::path_tip(ends[usize::from(*start)], point, modifiers),
                    arrow.arrow_type(),
                )
            }
            _ => return None,
        };
        suggest(
            self.document.scene(),
            point,
            self.viewport.zoom,
            arrow_type,
            modifiers,
        )
    }
}
