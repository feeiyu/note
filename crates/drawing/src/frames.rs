//! Native frames use official element IDs and `frameId` membership. Geometry
//! changes update membership; simply opening or renaming a frame does not.
use crate::{Element, ElementKind, Geometry, Scene, geometry, relations::Selection};
use std::collections::HashMap;

pub fn new(id: String, bounds: Geometry) -> Element {
    let mut frame = Element::new(id, bounds, ElementKind::Frame { name: None });
    frame.style.stroke_color = "#bbb".into();
    frame
}

pub fn find<'a>(scene: &'a Scene, id: &str) -> Option<&'a Element> {
    scene.elements.iter().find(|e| e.id == id && e.is_frame())
}

pub fn index(scene: &Scene) -> HashMap<&str, &Element> {
    scene
        .elements
        .iter()
        .filter(|e| e.is_frame())
        .map(|e| (e.id.as_str(), e))
        .collect()
}

pub fn children<'a>(scene: &'a Scene, id: &'a str) -> impl Iterator<Item = &'a Element> {
    scene
        .elements
        .iter()
        .filter(move |e| e.frame_id() == Some(id))
}

// Groups and their bound labels belong to one frame or none.
fn units(scene: &Scene) -> Vec<Vec<&Element>> {
    let mut by_group = HashMap::new();
    let mut units: Vec<Vec<&Element>> = Vec::new();
    for element in &scene.elements {
        if element.is_frame() || element.container_id().is_some() {
            continue;
        }
        let index = match element.group_ids.last() {
            Some(group) => *by_group.entry(group).or_insert(units.len()),
            None => units.len(),
        };
        if index == units.len() {
            units.push(Vec::new());
        }
        units[index].push(element);
    }
    units
}

fn encloses(frame: &Geometry, bounds: &Geometry) -> bool {
    geometry::contains(frame, [bounds.x, bounds.y])
        && geometry::contains(frame, [bounds.x + bounds.width, bounds.y + bounds.height])
}

fn contains_center(frame: &Element, bounds: &Geometry) -> bool {
    geometry::contains(
        &frame.geometry,
        [bounds.x + bounds.width / 2., bounds.y + bounds.height / 2.],
    )
}

/// A fresh, independent shape belongs to the topmost frame under its center.
/// Put it above the other children, immediately before the frame, in both
/// the painted preview and the committed layer stack.
pub fn place_new(scene: &Scene, element: &mut Element) -> usize {
    if !element.is_frame() {
        let bounds = geometry::bounds(element);
        if let Some(index) = scene
            .elements
            .iter()
            .rposition(|e| e.is_frame() && contains_center(e, &bounds))
        {
            element.attributes.frame_id = Some(scene.elements[index].id.clone());
            return index;
        }
    }
    scene.elements.len()
}

pub fn set_members(scene: &mut Scene, elements: &Selection, frame: Option<&str>) {
    let assignments = elements
        .iter()
        .map(|id| (id.clone(), frame.map(str::to_owned)))
        .collect();
    apply(scene, assignments);
}

/// A newly drawn frame claims only fully enclosed objects that have no owner.
pub fn capture(scene: &mut Scene, id: &str) {
    let Some(frame) = find(scene, id) else {
        return;
    };
    let assignments = units(scene)
        .into_iter()
        .filter(|unit| {
            unit[0].frame_id().is_none()
                && !unit.iter().any(|e| e.attributes.locked)
                && unit
                    .iter()
                    .all(|e| encloses(&frame.geometry, &geometry::bounds(e)))
        })
        .flatten()
        .map(|e| (e.id.clone(), Some(id.to_owned())))
        .collect();
    apply(scene, assignments);
}

/// Moving an object changes its owner when it moves into another frame or
/// entirely leaves the current one. Resizing a frame changes the crop and
/// picks up newly enclosed objects, without scaling its children.
pub fn reconcile(before: &Scene, scene: &mut Scene) {
    let frames: Vec<_> = scene
        .elements
        .iter()
        .rev()
        .filter(|e| e.is_frame())
        .collect();
    if frames.is_empty() {
        return;
    }
    let old: HashMap<_, _> = before.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let by_id: HashMap<_, _> = frames.iter().map(|e| (e.id.as_str(), *e)).collect();
    let resized: Vec<_> = frames
        .iter()
        .copied()
        .filter(|e| {
            old.get(e.id.as_str()).is_some_and(|old| {
                old.geometry.width != e.geometry.width || old.geometry.height != e.geometry.height
            })
        })
        .collect();
    let mut assignments = HashMap::new();
    for unit in units(scene) {
        if unit.iter().any(|e| e.attributes.locked) {
            continue;
        }
        let owner = unit[0].frame_id().and_then(|id| by_id.get(id).copied());
        if unit.iter().any(|e| {
            old.get(e.id.as_str())
                .is_some_and(|old| old.frame_id() != e.frame_id())
        }) {
            // Wrapping, unframing and grouping can explicitly reassign members.
            continue;
        }
        let keep = |frame: &Element| {
            unit.iter()
                .any(|e| geometry::overlaps(&frame.geometry, &geometry::bounds(e), 0.))
        };
        let next = if let Some(frame) = owner.filter(|frame| {
            old.get(frame.id.as_str())
                .is_none_or(|old| old.geometry != frame.geometry)
        }) {
            if !resized.iter().any(|resized| resized.id == frame.id) {
                continue; // The parent and its children moved/duplicated together.
            }
            keep(frame).then_some(frame)
        } else if unit.iter().any(|e| {
            old.get(e.id.as_str()).is_none_or(|old| {
                old.geometry != e.geometry || old.angle != e.angle || old.points() != e.points()
            })
        }) {
            let bounds = geometry::union(unit.iter().copied()).unwrap();
            frames
                .iter()
                .copied()
                .find(|frame| contains_center(frame, &bounds) && keep(frame))
                .or_else(|| owner.filter(|frame| keep(frame)))
        } else if owner.is_none() {
            resized.iter().copied().find(|frame| {
                unit.iter()
                    .all(|e| encloses(&frame.geometry, &geometry::bounds(e)))
            })
        } else {
            continue;
        };
        let next = next.map(|e| e.id.as_str());
        if next != unit[0].frame_id() {
            for e in unit {
                assignments.insert(e.id.clone(), next.map(str::to_owned));
            }
        }
    }
    apply(scene, assignments);
}

fn apply(scene: &mut Scene, mut assignments: HashMap<String, Option<String>>) {
    if assignments.is_empty() {
        return;
    }
    let labels: Vec<_> = scene
        .elements
        .iter()
        .filter_map(|e| {
            assignments
                .get(e.container_id()?)
                .map(|owner| (e.id.clone(), owner.clone()))
        })
        .collect();
    assignments.extend(labels);
    for element in &mut scene.elements {
        if !element.is_frame()
            && let Some(owner) = assignments.remove(&element.id)
        {
            element.attributes.frame_id = owner;
        }
    }
    map_layers(scene, |_| {});
}

/// A frame is one layer in the root stack; its children are a separate stack.
/// Serialize children immediately before their owner (the official order).
pub(crate) fn map_layers(scene: &mut Scene, mut reorder: impl FnMut(&mut Vec<Element>)) {
    let mut members: HashMap<String, Vec<Element>> = HashMap::new();
    let mut roots = Vec::new();
    for element in std::mem::take(&mut scene.elements) {
        if let Some(id) = element.frame_id() {
            members.entry(id.to_owned()).or_default().push(element);
        } else {
            roots.push(element);
        }
    }
    reorder(&mut roots);
    for root in roots {
        if let Some(mut children) = members.remove(&root.id) {
            reorder(&mut children);
            scene.elements.append(&mut children);
        }
        scene.elements.push(root);
    }
    // Invalid dangling membership is diagnosed by validation, not erased.
    for (_, mut children) in members {
        scene.elements.append(&mut children);
    }
}
