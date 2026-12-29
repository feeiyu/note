//! Scene operations preserve relationships as one document transaction.
//! Reverse bindings are derived at the file boundary, never a second authority.
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::{
    BindMode, BindingAnchor, Element, ElementKind, FixedAnchor, PointBinding, Scene, TextAlign,
    VerticalAlign, geometry, linear,
};

pub type Selection = HashSet<String>;

fn same_unit(a: &Element, b: &Element) -> bool {
    a.group_ids.last().is_some() && a.group_ids.last() == b.group_ids.last()
        || b.container_id() == Some(a.id.as_str())
}

/// Editable scenes store outermost groups contiguously and a bound label
/// immediately after its owner. Index whole units before viewport culling.
pub fn selection_units(scene: &Scene) -> impl Iterator<Item = Range<usize>> {
    let mut start = 0;
    scene.elements.chunk_by(same_unit).map(move |unit| {
        let range = start..start + unit.len();
        start = range.end;
        range
    })
}

/// A group or label pair must not be edited in part. Also protect a parent
/// frame whose move or erasure would otherwise include a locked member.
pub fn locked_units(scene: &Scene) -> HashSet<&str> {
    let mut locked = HashSet::new();
    if scene.elements.iter().any(|e| e.attributes.locked) {
        for range in selection_units(scene) {
            let unit = &scene.elements[range];
            if unit.iter().any(|e| e.attributes.locked) {
                locked.extend(unit.iter().map(|e| e.id.as_str()));
                locked.extend(unit[0].frame_id());
            }
        }
    }
    locked
}

/// Expand groups and label ownership, but not connected arrows or frames.
pub fn selection(scene: &Scene, selected: &Selection) -> Selection {
    let mut result = selected.clone();
    loop {
        let before = result.len();
        let groups: HashSet<_> = scene
            .elements
            .iter()
            .filter(|e| result.contains(&e.id))
            .filter_map(|e| e.group_ids.last().cloned())
            .collect();
        let owners: HashSet<_> = scene
            .elements
            .iter()
            .filter(|e| result.contains(&e.id))
            .filter_map(|e| e.container_id().map(str::to_owned))
            .collect();
        for e in &scene.elements {
            if owners.contains(&e.id)
                || e.group_ids.iter().any(|g| groups.contains(g))
                || e.container_id().is_some_and(|id| result.contains(id))
            {
                result.insert(e.id.clone());
            }
        }
        if result.len() == before {
            break;
        }
    }
    // Selecting a frame selects the frame itself. Move and copy explicitly
    // include members; resizing or removing the frame does not.
    let covered: Vec<_> = scene
        .elements
        .iter()
        .filter(|e| e.frame_id().is_some_and(|id| result.contains(id)))
        .map(|e| &e.id)
        .collect();
    for id in covered {
        result.remove(id);
    }
    result
}

fn with_frame_members(scene: &Scene, selected: &Selection) -> Selection {
    let mut selected = selection(scene, selected);
    let members: Vec<_> = scene
        .elements
        .iter()
        .filter(|e| e.frame_id().is_some_and(|id| selected.contains(id)))
        .map(|e| e.id.clone())
        .collect();
    selected.extend(members);
    selected
}

pub fn label<'a>(scene: &'a Scene, container: &str) -> Option<&'a Element> {
    scene
        .elements
        .iter()
        .find(|e| e.container_id() == Some(container))
}

/// Frame-local lookup for consumers visiting every container in a valid scene.
pub fn label_index(scene: &Scene) -> HashMap<&str, &Element> {
    scene
        .elements
        .iter()
        .filter_map(|e| e.container_id().map(|id| (id, e)))
        .collect()
}

/// Text occupies an inscribed rectangle with the same padding convention as
/// the official editor. Text measurement and soft wrapping remain UI-owned.
pub fn text_area(container: &Element) -> crate::Geometry {
    if matches!(container.kind, ElementKind::Arrow { .. }) {
        let p = linear::point_at(container, 0.5);
        let width = linear::flatten(container)
            .windows(2)
            .map(|p| linear::distance(p[0], p[1]))
            .sum::<f64>()
            .clamp(40., 400.);
        return crate::Geometry {
            x: p[0] - width / 2.,
            y: p[1],
            width,
            height: 1.,
        };
    }
    let g = &container.geometry;
    if matches!(container.kind, ElementKind::StickyNote { .. }) {
        return crate::Geometry {
            x: g.x + 16.,
            y: g.y + 16.,
            width: (g.width - 32.).max(1.),
            height: (g.height - 52.).max(1.),
        };
    }
    let factor = match container.kind {
        ElementKind::Ellipse => std::f64::consts::FRAC_1_SQRT_2,
        ElementKind::Diamond => 0.5,
        _ => 1.,
    };
    crate::Geometry {
        x: g.x + g.width * (1. - factor) / 2. + 5.,
        y: g.y + g.height * (1. - factor) / 2. + 5.,
        width: (g.width * factor - 10.).max(1.),
        height: (g.height * factor - 10.).max(1.),
    }
}

/// Resolve connectors before their owned labels so every consumer sees the same layout.
pub fn sync(scene: &mut Scene) {
    sync_affected(scene, None);
}

/// Local edits must not re-layout unrelated imported connectors or labels.
pub fn sync_after(before: &Scene, scene: &mut Scene) {
    let old: HashMap<_, _> = before.elements.iter().map(|e| (&e.id, e)).collect();
    let changed = scene
        .elements
        .iter()
        .filter(|e| {
            old.get(&e.id).is_none_or(|prev| {
                prev.geometry != e.geometry
                    || prev.angle != e.angle
                    || prev.style.roundness != e.style.roundness
                    || prev.kind != e.kind
            })
        })
        .map(|e| e.id.clone())
        .collect();
    sync_affected(scene, Some(&changed));
}

pub(crate) fn sync_affected(scene: &mut Scene, changed: Option<&Selection>) {
    if changed.is_some_and(Selection::is_empty) {
        return;
    }
    let changed = |id: &str| changed.is_none_or(|ids| ids.contains(id));
    let mut rerouted = HashSet::new();
    let targets: HashMap<_, _> = scene
        .elements
        .iter()
        .filter(|e| e.is_bindable())
        .map(|e| (e.id.clone(), e.clone()))
        .collect();
    for e in &mut scene.elements {
        if let ElementKind::Arrow {
            start_binding,
            end_binding,
            elbow,
            ..
        } = &e.kind
        {
            if !changed(&e.id)
                && !start_binding
                    .iter()
                    .chain(end_binding)
                    .any(|b| changed(&b.element_id))
            {
                continue;
            }
            rerouted.insert(e.id.clone());
            let Some(points) = linear::endpoints(e) else {
                continue;
            };
            let start_target = start_binding
                .as_ref()
                .and_then(|b| targets.get(&b.element_id));
            let end_target = end_binding
                .as_ref()
                .and_then(|b| targets.get(&b.element_id));
            let vertices = linear::vertices(e);
            let toward_start = if vertices.len() > 2 {
                vertices[1]
            } else {
                end_target.map_or(points[1], |t| {
                    anchor_focus(t, end_binding.as_ref().unwrap())
                })
            };
            let toward_end = if vertices.len() > 2 {
                vertices[vertices.len() - 2]
            } else {
                start_target.map_or(points[0], |t| {
                    anchor_focus(t, start_binding.as_ref().unwrap())
                })
            };
            let resolve = |t: &Element, b: &PointBinding, toward| {
                // Elbows have fixed exits. Letting their neighbouring routed
                // vertex determine the exit would feed routing back into binding.
                if elbow.is_some() {
                    match &b.anchor {
                        // Modern elbow ratios already include the outline gap.
                        BindingAnchor::Fixed(_) => return anchor_focus(t, b),
                        BindingAnchor::Legacy(a) if a.fixed_point.is_some() => {
                            return boundary(t, anchor_focus(t, b), a.gap);
                        }
                        _ => {}
                    }
                }
                binding_point(t, b, toward)
            };
            let start = start_target.map_or(points[0], |t| {
                resolve(t, start_binding.as_ref().unwrap(), toward_start)
            });
            let end = end_target.map_or(points[1], |t| {
                resolve(t, end_binding.as_ref().unwrap(), toward_end)
            });
            if elbow.is_some() {
                linear::route_elbow(e, [start, end], [start_target, end_target], false);
            } else {
                geometry::set_endpoints(e, start, end);
            }
        }
    }
    let targets: HashMap<_, _> = scene
        .elements
        .iter()
        .filter(|e| e.is_text_container())
        .map(|e| (e.id.clone(), e.clone()))
        .collect();
    for e in &mut scene.elements {
        if let ElementKind::Text(text) = &e.kind
            && let Some(container) = text.container_id.as_ref().and_then(|id| targets.get(id))
        {
            if !changed(&e.id) && !changed(&container.id) && !rerouted.contains(&container.id) {
                continue;
            }
            e.attributes
                .frame_id
                .clone_from(&container.attributes.frame_id);
            if matches!(container.kind, ElementKind::Arrow { .. }) {
                let center = linear::point_at(container, text.label_position.unwrap_or(0.5));
                e.geometry.x = center[0] - e.geometry.width / 2.;
                e.geometry.y = center[1] - e.geometry.height / 2.;
                e.angle = 0.;
                e.group_ids = container.group_ids.clone();
                continue;
            }
            let area = text_area(container);
            let x = area.x
                + match text.align {
                    TextAlign::Left => 0.,
                    TextAlign::Center => (area.width - e.geometry.width) / 2.,
                    TextAlign::Right => area.width - e.geometry.width,
                };
            let y = area.y
                + match text.vertical_align {
                    VerticalAlign::Top => 0.,
                    VerticalAlign::Middle => {
                        let middle = (area.height - e.geometry.height) / 2.;
                        if matches!(container.kind, ElementKind::StickyNote { .. }) {
                            (middle + 10.).min(area.height - e.geometry.height).max(0.)
                        } else {
                            middle
                        }
                    }
                    VerticalAlign::Bottom => area.height - e.geometry.height,
                };
            let center = geometry::rotate_point(
                [x + e.geometry.width / 2., y + e.geometry.height / 2.],
                geometry::center(container),
                container.angle,
            );
            e.geometry.x = center[0] - e.geometry.width / 2.;
            e.geometry.y = center[1] - e.geometry.height / 2.;
            e.angle = container.angle;
            e.group_ids = container.group_ids.clone();
        }
    }
    // Official bound text is adjacent to its container in stacking order.
    let labels: HashMap<_, _> = scene
        .elements
        .iter()
        .filter_map(|e| e.container_id().map(|id| (id.to_owned(), e.clone())))
        .collect();
    let mut ordered = Vec::with_capacity(scene.elements.len());
    for e in &scene.elements {
        if e.container_id().is_some_and(|id| targets.contains_key(id)) {
            continue;
        }
        ordered.push(e.clone());
        if let Some(label) = labels.get(&e.id) {
            ordered.push(label.clone());
        }
    }
    scene.elements = ordered;
}

/// Intersect a center ray with a shape in its local coordinates.
pub fn boundary(target: &Element, toward: [f64; 2], gap: f64) -> [f64; 2] {
    let center = geometry::center(target);
    let p = geometry::rotate_point(toward, center, -target.angle);
    let mut d = [p[0] - center[0], p[1] - center[1]];
    if d[0].hypot(d[1]) < 1e-8 {
        d = [1., 0.];
    }
    let a = target.geometry.width / 2.;
    let b = target.geometry.height / 2.;
    let divisor = match target.kind {
        ElementKind::Ellipse => (d[0] / a).hypot(d[1] / b),
        ElementKind::Diamond => d[0].abs() / a + d[1].abs() / b,
        _ => (d[0].abs() / a).max(d[1].abs() / b),
    };
    let length = d[0].hypot(d[1]);
    // Ellipses can carry roundness metadata without changing their outline.
    if target.style.roundness.is_some() && !matches!(target.kind, ElementKind::Ellipse) {
        let direction =
            geometry::rotate_point([center[0] + d[0], center[1] + d[1]], center, target.angle);
        let ray = [direction[0] - center[0], direction[1] - center[1]];
        let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
        for segment in geometry::outline(target).windows(2) {
            let edge = [segment[1][0] - segment[0][0], segment[1][1] - segment[0][1]];
            let offset = [segment[0][0] - center[0], segment[0][1] - center[1]];
            let divisor = cross(ray, edge);
            if divisor.abs() < 1e-12 {
                continue;
            }
            let t = cross(offset, edge) / divisor;
            let u = cross(offset, ray) / divisor;
            if t >= 0. && (0. ..=1.).contains(&u) {
                return [
                    center[0] + ray[0] * (t + gap / length),
                    center[1] + ray[1] * (t + gap / length),
                ];
            }
        }
    }
    geometry::rotate_point(
        [
            center[0] + d[0] / divisor + d[0] / length * gap,
            center[1] + d[1] / divisor + d[1] / length * gap,
        ],
        center,
        target.angle,
    )
}

/// Prefer the nearest eligible contour among visible targets, using layer order
/// to break ties. Hollow and translucent interiors do not block lower layers.
pub fn target_at(scene: &Scene, p: [f64; 2], tolerance: f64) -> Option<&Element> {
    let mut best = None;
    let mut nearest = f64::INFINITY;
    let frames = crate::frames::index(scene);
    for e in scene.elements.iter().rev() {
        if !e.is_bindable()
            || e.frame_id()
                .and_then(|id| frames.get(id))
                .is_some_and(|frame| !geometry::contains(&frame.geometry, p))
        {
            continue;
        }
        let Some((distance, inside)) = geometry::binding_hit(e, p, tolerance) else {
            continue;
        };
        if distance < nearest {
            nearest = distance;
            best = Some(e);
        }
        if inside && has_opaque_binding_interior(e) {
            break;
        }
    }
    best
}

fn has_opaque_binding_interior(e: &Element) -> bool {
    if e.style.opacity < 100. {
        return false;
    }
    let alpha = crate::color::parse(&e.style.background_color).map(|rgba| rgba[3]);
    match e.kind {
        ElementKind::Image(_) | ElementKind::Embeddable | ElementKind::Iframe => true,
        // A transparent sticky-note color is rendered with its default fill.
        ElementKind::StickyNote { .. } => matches!(alpha, Some(0 | 255)),
        _ => e.is_shape() && e.style.fill_style == crate::FillStyle::Solid && alpha == Some(255),
    }
}

pub fn bind_at(scene: &Scene, p: [f64; 2], tolerance: f64) -> Option<PointBinding> {
    target_at(scene, p, tolerance).map(|e| bind_to(e, p))
}

/// Preserve the chosen target when a UI snaps the pointer to one of its anchors.
pub fn bind_to(target: &Element, p: [f64; 2]) -> PointBinding {
    let mut fixed_point = local_ratio(target, p);
    for coordinate in &mut fixed_point {
        *coordinate = coordinate.clamp(0., 1.);
    }
    PointBinding {
        element_id: target.id.clone(),
        anchor: BindingAnchor::Fixed(FixedAnchor {
            fixed_point,
            mode: BindMode::Orbit,
        }),
    }
}

/// Project only when the user picks a new exit. Persist that point, not the
/// focus used to find it, so a later edit doesn't apply the gap a second time.
pub fn bind_elbow_to(target: &Element, p: [f64; 2]) -> PointBinding {
    let exit = boundary(target, p, 5.);
    PointBinding {
        element_id: target.id.clone(),
        anchor: BindingAnchor::Fixed(FixedAnchor {
            fixed_point: local_ratio(target, exit),
            mode: BindMode::Orbit,
        }),
    }
}

pub(crate) fn local_ratio(target: &Element, p: [f64; 2]) -> [f64; 2] {
    let local = geometry::rotate_point(p, geometry::center(target), -target.angle);
    [
        (local[0] - target.geometry.x) / target.geometry.width,
        (local[1] - target.geometry.y) / target.geometry.height,
    ]
}

fn anchor_focus(target: &Element, binding: &PointBinding) -> [f64; 2] {
    let point = match &binding.anchor {
        BindingAnchor::Fixed(a) => a.fixed_point,
        BindingAnchor::Legacy(a) => a.fixed_point.unwrap_or([0.5, 0.5]),
    };
    geometry::rotate_point(
        [
            target.geometry.x + target.geometry.width * point[0],
            target.geometry.y + target.geometry.height * point[1],
        ],
        geometry::center(target),
        target.angle,
    )
}

pub fn binding_point(target: &Element, binding: &PointBinding, toward: [f64; 2]) -> [f64; 2] {
    let (fixed, gap, mode, focus) = match &binding.anchor {
        BindingAnchor::Fixed(a) => (Some(a.fixed_point), 5., a.mode, 0.),
        BindingAnchor::Legacy(a) => (a.fixed_point, a.gap, BindMode::Orbit, a.focus),
    };
    if let Some(point) = fixed {
        let p = geometry::rotate_point(
            [
                target.geometry.x + target.geometry.width * point[0],
                target.geometry.y + target.geometry.height * point[1],
            ],
            geometry::center(target),
            target.angle,
        );
        if mode == BindMode::Inside {
            return p;
        }
        return intersect_binding(target, p, toward, gap);
    }
    if focus == 0. {
        return if gap == 0. {
            geometry::center(target)
        } else {
            boundary(target, toward, gap)
        };
    }
    let center = geometry::center(target);
    let local = geometry::rotate_point(toward, center, -target.angle);
    let p = [local[0] - center[0], local[1] - center[1]];
    let a = focus.abs() * target.geometry.width / 2.;
    let b = focus.abs() * target.geometry.height / 2.;
    // The legacy focus is a tangent point on a scaled copy of the shape.
    let relative = if matches!(target.kind, ElementKind::Ellipse) {
        let py = if p[1] == 0. { 0.0001 } else { p[1] };
        let squares = p[0].powi(2) * b.powi(2) + py.powi(2) * a.powi(2);
        let m = (-p[0] * b.powi(2)
            + focus.signum() * py * (squares - a.powi(2) * b.powi(2)).max(0.).sqrt())
            / squares.max(1e-20);
        let mut n = (-m * p[0] - 1.) / py;
        if n == 0. {
            n = 0.01_f64.copysign(n);
        }
        let x = -a.powi(2) * m / (n.powi(2) * b.powi(2) + m.powi(2) * a.powi(2)).max(1e-20);
        [x, (-m * x - 1.) / n]
    } else {
        let corners = if matches!(target.kind, ElementKind::Diamond) {
            [[0., b], [a, 0.], [0., -b], [-a, 0.]]
        } else {
            [[a, b], [a, -b], [-a, -b], [-a, b]]
        };
        let score = |q: [f64; 2]| {
            focus.signum() * (p[0] * q[1] - p[1] * q[0]) / linear::distance(p, q).max(1e-12)
        };
        corners
            .into_iter()
            .max_by(|a, b| score(*a).total_cmp(&score(*b)))
            .unwrap()
    };
    let point = geometry::rotate_point(
        [center[0] + relative[0], center[1] + relative[1]],
        center,
        target.angle,
    );
    if gap == 0. {
        point
    } else {
        intersect_binding(target, point, toward, gap)
    }
}

fn intersect_binding(target: &Element, focus: [f64; 2], toward: [f64; 2], gap: f64) -> [f64; 2] {
    let mut inflated = target.clone();
    inflated.geometry.x -= gap;
    inflated.geometry.y -= gap;
    inflated.geometry.width += gap * 2.;
    inflated.geometry.height += gap * 2.;
    let direction = [toward[0] - focus[0], toward[1] - focus[1]];
    let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
    geometry::outline(&inflated)
        .windows(2)
        .filter_map(|s| {
            let edge = [s[1][0] - s[0][0], s[1][1] - s[0][1]];
            let offset = [s[0][0] - focus[0], s[0][1] - focus[1]];
            let divisor = cross(direction, edge);
            if divisor.abs() < 1e-12 {
                return None;
            }
            let t = cross(offset, edge) / divisor;
            let u = cross(offset, direction) / divisor;
            ((0. ..=1.).contains(&u))
                .then_some([focus[0] + t * direction[0], focus[1] + t * direction[1]])
        })
        .min_by(|a, b| linear::distance(*a, toward).total_cmp(&linear::distance(*b, toward)))
        .unwrap_or(focus)
}

/// Removing a shape removes its owned label but retains and unbinds arrows.
/// Removing a frame leaves its members in place and releases their membership.
pub fn remove(scene: &mut Scene, selected: &Selection) {
    let selected = selection(scene, selected);
    remove_where(scene, |e| selected.contains(&e.id));
}

/// Preview and commit share the same ownership rules. Unlike ordinary
/// deletion, erasing a frame erases its contents too.
pub fn pending_erasure(e: &Element, pending: &Selection) -> bool {
    pending.contains(&e.id)
        || e.frame_id().is_some_and(|id| pending.contains(id))
        || e.container_id().is_some_and(|id| pending.contains(id))
}

/// The eraser already resolved groups during the sweep. A click only
/// removes the actual hits and their dependents.
pub fn erase(scene: &mut Scene, pending: &Selection) {
    remove_where(scene, |e| pending_erasure(e, pending));
}

fn remove_where(scene: &mut Scene, remove: impl Fn(&Element) -> bool) {
    // Do not purge unrelated plugin resources just because an element was deleted.
    let mut removed = HashSet::new();
    scene.elements.retain(|e| {
        if !remove(e) {
            return true;
        }
        if let ElementKind::Image(image) = &e.kind
            && let Some(id) = &image.file_id
        {
            removed.insert(id.clone());
        }
        false
    });
    detach_missing(scene);
    for e in &scene.elements {
        if let ElementKind::Image(image) = &e.kind
            && let Some(id) = &image.file_id
        {
            removed.remove(id);
        }
    }
    for id in removed {
        scene.files.remove(&id);
    }
}

pub(crate) fn detach_missing(scene: &mut Scene) {
    let ids: HashSet<_> = scene.elements.iter().map(|e| e.id.clone()).collect();
    for e in &mut scene.elements {
        if e.frame_id().is_some_and(|id| !ids.contains(id)) {
            e.attributes.frame_id = None;
        }
        match &mut e.kind {
            ElementKind::Arrow {
                start_binding,
                end_binding,
                ..
            } => {
                for binding in [start_binding, end_binding] {
                    if binding
                        .as_ref()
                        .is_some_and(|b| !ids.contains(&b.element_id))
                    {
                        *binding = None;
                    }
                }
            }
            ElementKind::Text(text)
                if text
                    .container_id
                    .as_ref()
                    .is_some_and(|id| !ids.contains(id)) =>
            {
                text.container_id = None;
                text.options.base_font_size = None;
                if text.wrapped_text.is_some() {
                    text.options.auto_resize = false;
                }
                text.vertical_align = VerticalAlign::Top;
                text.label_position = None;
            }
            _ => {}
        }
    }
}

pub fn extract(scene: &Scene, selected: &Selection) -> Scene {
    extract_elements(scene, &with_frame_members(scene, selected))
}

/// Cut copies only the elements that `remove` will take out of the scene.
pub fn extract_for_cut(scene: &Scene, selected: &Selection) -> Scene {
    extract_elements(scene, &selection(scene, selected))
}

fn extract_elements(scene: &Scene, selected: &Selection) -> Scene {
    let mut result = Scene {
        elements: scene
            .elements
            .iter()
            .filter(|e| selected.contains(&e.id))
            .cloned()
            .collect(),
        ..Scene::default()
    };
    detach_missing(&mut result);
    for element in &result.elements {
        if let ElementKind::Image(image) = &element.kind
            && let Some(id) = &image.file_id
            && let Some(resource) = scene.files.get(id)
        {
            result.files.insert(id.clone(), resource.clone());
        }
    }
    for e in &mut result.elements {
        e.metadata.index = None;
    }
    result
}

/// Remap every identity, including nested groups and references, before inserting.
pub fn duplicate(source: &Scene, id: impl FnMut() -> String) -> Scene {
    duplicate_with_offset(source, [20., 20.], id)
}

/// Duplicate a selection with a caller-specified translation.
pub fn duplicate_with_offset(
    source: &Scene,
    offset: [f64; 2],
    mut id: impl FnMut() -> String,
) -> Scene {
    let ids: HashMap<_, _> = source
        .elements
        .iter()
        .map(|e| (e.id.clone(), id()))
        .collect();
    let mut groups = HashMap::new();
    let mut result = source.clone();
    // Resource IDs are independent of element IDs. Remap them as well so a
    // paste from another document cannot overwrite an existing image.
    let mut files = HashMap::new();
    result.files.clear();
    for (old, resource) in &source.files {
        let new = id();
        let mut resource = resource.clone();
        if let Some(record) = resource.as_object_mut() {
            record.insert("id".into(), serde_json::json!(new));
        }
        result.files.insert(new.clone(), resource);
        files.insert(old, new);
    }
    for e in &mut result.elements {
        e.id = ids[&e.id].clone();
        e.attributes.extensions.remap_ids(|id| {
            if let Some(new) = ids.get(id) {
                id.clone_from(new);
            }
        });
        e.attributes.frame_id = e.frame_id().and_then(|id| ids.get(id).cloned());
        // The seed controls visible ink, not document identity.
        e.metadata = crate::Metadata {
            seed: e.metadata.seed,
            created: e.metadata.created,
            ..Default::default()
        };
        if let ElementKind::Image(image) = &mut e.kind {
            image.file_id = image.file_id.as_ref().and_then(|id| files.get(id).cloned());
        }
        for group in &mut e.group_ids {
            *group = groups.entry(group.clone()).or_insert_with(&mut id).clone();
        }
        if let ElementKind::Text(text) = &mut e.kind {
            text.container_id = text
                .container_id
                .as_ref()
                .and_then(|id| ids.get(id).cloned());
        }
        if let ElementKind::Arrow {
            start_binding,
            end_binding,
            ..
        } = &mut e.kind
        {
            for binding in [start_binding, end_binding] {
                *binding = binding.as_ref().and_then(|b| {
                    ids.get(&b.element_id).map(|id| PointBinding {
                        element_id: id.clone(),
                        ..b.clone()
                    })
                });
            }
        }
        geometry::translate(e, offset);
    }
    result
}

/// Translate labels with their owners, or re-layout them after scaling.
/// An independently moved arrow detaches from stationary targets.
pub fn transform(
    scene: &mut Scene,
    selected: &Selection,
    origin: [f64; 2],
    scale: [f64; 2],
    offset: [f64; 2],
) {
    if scale == [1., 1.] {
        translate_selection(scene, selected, offset);
        return;
    }
    transform_roots(scene, selected, origin, scale, offset);
    sync_affected(scene, Some(&selection(scene, selected)));
}

/// Move complete subgraphs verbatim, including their labels. Only stationary
/// connectors attached to moving nodes need new endpoints and label positions.
fn translate_selection(scene: &mut Scene, selected: &Selection, offset: [f64; 2]) {
    if offset == [0., 0.] {
        return;
    }
    let moved = with_frame_members(scene, selected);
    let mut affected = Selection::new();
    for element in &mut scene.elements {
        let moving = moved.contains(&element.id);
        if let ElementKind::Arrow {
            start_binding,
            end_binding,
            ..
        } = &mut element.kind
        {
            for binding in [start_binding, end_binding] {
                if let Some(target) = binding
                    && moved.contains(&target.element_id) != moving
                {
                    if moving {
                        *binding = None;
                    } else {
                        affected.insert(element.id.clone());
                    }
                }
            }
        }
        if moving {
            geometry::translate(element, offset);
        }
    }
    sync_affected(scene, Some(&affected));
}

/// Transform roots without updating dependents. Callers composing this with
/// label reflow call `sync_after` once after all geometry changes are complete.
pub fn transform_roots(
    scene: &mut Scene,
    selected: &Selection,
    origin: [f64; 2],
    scale: [f64; 2],
    offset: [f64; 2],
) {
    let selected = if scale == [1., 1.] {
        with_frame_members(scene, selected)
    } else {
        selection(scene, selected)
    };
    if scale[0] == scale[1] && scale[0] != 1. {
        let notes: HashSet<_> = scene
            .elements
            .iter()
            .filter(|e| {
                selected.contains(&e.id) && matches!(e.kind, ElementKind::StickyNote { .. })
            })
            .map(|e| e.id.clone())
            .collect();
        for e in &mut scene.elements {
            if let ElementKind::Text(text) = &mut e.kind
                && text
                    .container_id
                    .as_ref()
                    .is_some_and(|id| notes.contains(id))
            {
                text.options.base_font_size = Some(
                    (text.options.base_font_size.unwrap_or(text.font_size) * scale[0])
                        .clamp(1., 512.),
                );
                e.geometry.height *= scale[1];
            }
        }
    }
    for e in &mut scene.elements {
        if !selected.contains(&e.id) || e.container_id().is_some() {
            continue;
        }
        if let ElementKind::Arrow {
            start_binding,
            end_binding,
            ..
        } = &mut e.kind
        {
            for binding in [start_binding, end_binding] {
                if binding
                    .as_ref()
                    .is_some_and(|b| !selected.contains(&b.element_id))
                {
                    *binding = None;
                }
            }
        }
        geometry::transform(e, origin, scale, offset);
    }
}

pub fn rotate(scene: &mut Scene, selected: &Selection, angle: f64) {
    let selected = selection(scene, selected);
    let Some(bounds) = geometry::union(scene.elements.iter().filter(|e| selected.contains(&e.id)))
    else {
        return;
    };
    let pivot = [bounds.x + bounds.width / 2., bounds.y + bounds.height / 2.];
    rotate_roots(scene, &selected, pivot, angle);
    sync_affected(scene, Some(&selected));
}

/// Rotation previews use their initial selection pivot, then synchronize once.
pub fn rotate_roots(scene: &mut Scene, selected: &Selection, pivot: [f64; 2], angle: f64) {
    let selected = selection(scene, selected);
    if scene
        .elements
        .iter()
        .any(|e| e.is_frame() && selected.contains(&e.id))
    {
        return;
    }
    for e in &mut scene.elements {
        if selected.contains(&e.id) && e.container_id().is_none() {
            if let ElementKind::Arrow {
                start_binding,
                end_binding,
                ..
            } = &mut e.kind
            {
                for b in [start_binding, end_binding] {
                    if b.as_ref()
                        .is_some_and(|b| !selected.contains(&b.element_id))
                    {
                        *b = None;
                    }
                }
            }
            geometry::rotate(e, pivot, angle);
        }
    }
}

pub fn group(scene: &mut Scene, selected: &Selection, id: String) {
    let selected = selection(scene, selected);
    let mut roots = scene
        .elements
        .iter()
        .filter(|e| selected.contains(&e.id) && e.container_id().is_none());
    let Some(first) = roots.next() else {
        return;
    };
    if roots.clone().next().is_none() || first.is_frame() || roots.clone().any(Element::is_frame) {
        return;
    }
    if roots.any(|e| e.frame_id() != first.frame_id()) {
        crate::frames::set_members(scene, &selected, None);
    }
    // Put the new group at the front, preserving internal order.
    layer(scene, &selected, true);
    for e in &mut scene.elements {
        if selected.contains(&e.id) {
            e.group_ids.push(id.clone());
        }
    }
}

pub fn ungroup(scene: &mut Scene, selected: &Selection) {
    let selected = selection(scene, selected);
    for e in &mut scene.elements {
        if selected.contains(&e.id) {
            e.group_ids.pop();
        }
    }
}

/// Move complete selected groups/containers to front or back, preserving order.
pub fn layer(scene: &mut Scene, selected: &Selection, front: bool) {
    let selected = selection(scene, selected);
    crate::frames::map_layers(scene, |stack| {
        stack.sort_by_key(|e| selected.contains(&e.id) == front);
    });
}

/// Step over one neighboring logical unit (a whole group or container+label).
/// A run of selected units moves together, preserving selected/unselected order.
pub fn layer_step(scene: &mut Scene, selected: &Selection, front: bool) {
    let selected = selection(scene, selected);
    crate::frames::map_layers(scene, |stack| step_in_stack(stack, &selected, front));
}

fn step_in_stack(stack: &mut Vec<Element>, selected: &Selection, front: bool) {
    let mut blocks: Vec<Vec<Element>> = Vec::new();
    for element in std::mem::take(stack) {
        if blocks
            .last()
            .is_some_and(|block| same_unit(&block[0], &element))
        {
            blocks.last_mut().unwrap().push(element);
        } else {
            blocks.push(vec![element]);
        }
    }
    if front {
        for i in (0..blocks.len().saturating_sub(1)).rev() {
            if selected.contains(&blocks[i][0].id) && !selected.contains(&blocks[i + 1][0].id) {
                blocks.swap(i, i + 1);
            }
        }
    } else {
        for i in 1..blocks.len() {
            if selected.contains(&blocks[i][0].id) && !selected.contains(&blocks[i - 1][0].id) {
                blocks.swap(i, i - 1);
            }
        }
    }
    *stack = blocks.into_iter().flatten().collect();
}
