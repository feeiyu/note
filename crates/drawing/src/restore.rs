//! One-time migrations for editable imports (files, clipboard and recovery).
//! Do not silently repair malformed in-memory edits when saving.
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::{
    BindingAnchor, BoundElementKind, ElementKind, Error, ReverseBindings, Scene, Text, geometry,
    linear,
};
use serde_json::json;

pub(crate) fn legacy_font(font: &str) -> (Option<f64>, Option<u32>) {
    let Some((size, family)) = font.trim().split_once("px") else {
        return (None, None);
    };
    use crate::FontFamily;
    let family = match family.trim().trim_matches(['"', '\'']) {
        "Virgil" => FontFamily::Virgil,
        "Helvetica" => FontFamily::Helvetica,
        "Cascadia" | "Cascadia Code" => FontFamily::Cascadia,
        "Nunito" => FontFamily::Nunito,
        "Lilita One" => FontFamily::LilitaOne,
        "Comic Shanns" => FontFamily::ComicShanns,
        "Liberation Sans" => FontFamily::LiberationSans,
        "Assistant" => FontFamily::Assistant,
        _ => FontFamily::Excalifont,
    };
    (size.parse().ok(), Some(family.id()))
}

pub(crate) fn editable(scene: &mut Scene) -> Result<(), Error> {
    scene.settings.grid_size = scene.settings.grid_size.filter(|n| *n > 0);
    scene.settings.grid_step = scene.settings.grid_step.filter(|n| *n > 0);
    for (id, resource) in &mut scene.files {
        if let Some(record) = resource.as_object_mut()
            && record.contains_key("dataURL")
            && record.get("id").is_none_or(serde_json::Value::is_null)
        {
            record.insert("id".into(), json!(id));
        }
    }
    for e in &mut scene.elements {
        let mut seen = HashSet::new();
        e.group_ids
            .retain(|id| !id.trim().is_empty() && seen.insert(id.clone()));
        let width = e.style.stroke_width;
        if !crate::STROKE_WIDTH_RANGE.contains(&width) {
            e.style.stroke_width = width.clamp(
                *crate::STROKE_WIDTH_RANGE.start(),
                *crate::STROKE_WIDTH_RANGE.end(),
            );
            e.attributes.extensions.fallback(
                "strokeWidth",
                json!(width),
                json!(e.style.stroke_width),
            );
        }
        if !(0. ..=std::f64::consts::TAU).contains(&e.angle) {
            e.angle = e.angle.rem_euclid(std::f64::consts::TAU);
        }
        match &mut e.kind {
            ElementKind::Line { points, .. } | ElementKind::Arrow { points, .. } => {
                if points.len() < 2 {
                    *points = vec![[0., 0.], [e.geometry.width, e.geometry.height]];
                }
                let bounds = linear::point_bounds(points);
                e.geometry.width = bounds.width;
                e.geometry.height = bounds.height;
                if e.angle != 0. {
                    // Rotate around the actual bounds, before shifting the
                    // origin. set_vertices also normalizes the angle to zero.
                    let pivot = geometry::center(e);
                    let mut vertices = linear::vertices(e);
                    for p in &mut vertices {
                        *p = geometry::rotate_point(*p, pivot, e.angle);
                    }
                    linear::set_vertices(e, &vertices);
                } else if points[0] != [0., 0.] {
                    linear::set_vertices(e, &linear::vertices(e));
                }
                let closed = linear::is_closed(e);
                if let ElementKind::Arrow {
                    points,
                    elbow: Some(routing),
                    ..
                } = &mut e.kind
                {
                    restore_elbow(points, routing, &mut e.attributes.extensions);
                } else if let ElementKind::Line { properties, .. } = &mut e.kind {
                    properties.polygon &= closed;
                    properties.start_binding = None;
                    properties.end_binding = None;
                }
            }
            ElementKind::FreeDraw(stroke) => {
                if stroke.points.is_empty() {
                    continue;
                }
                if !stroke.pressures.is_empty() {
                    stroke.pressures.resize(stroke.points.len(), 0.5);
                    for pressure in &mut stroke.pressures {
                        *pressure = pressure.clamp(0., 1.);
                    }
                }
                stroke.stroke_options.streamline = stroke.stroke_options.streamline.clamp(0., 1.);
                let bounds = linear::point_bounds(&stroke.points);
                e.geometry.width = bounds.width;
                e.geometry.height = bounds.height;
            }
            _ => {
                let g = &mut e.geometry;
                if g.width < 0. {
                    g.x += g.width;
                    g.width = -g.width;
                }
                if g.height < 0. {
                    g.y += g.height;
                    g.height = -g.height;
                }
            }
        }
        if let ElementKind::Image(image) = &mut e.kind
            && let Some(crop) = &mut image.crop
        {
            let w = crop.natural_width;
            let h = crop.natural_height;
            let right = (crop.x + crop.width).min(w);
            let bottom = (crop.y + crop.height).min(h);
            if w < 1. || h < 1. || right <= crop.x.max(0.) || bottom <= crop.y.max(0.) {
                image.crop = None;
            } else if crop.x < 0.
                || crop.y < 0.
                || crop.x + crop.width > w
                || crop.y + crop.height > h
            {
                crop.x = crop.x.max(0.);
                crop.y = crop.y.max(0.);
                crop.width = right - crop.x;
                crop.height = bottom - crop.y;
            }
        }
        if let ElementKind::StickyNote {
            base_height,
            empty_font,
        } = &mut e.kind
        {
            if !(1. ..=75_000.).contains(base_height) {
                *base_height = e.geometry.height;
            }
            if let Some(font) = empty_font
                && !crate::FONT_SIZE_RANGE.contains(&font.size)
            {
                font.size = crate::StickyNoteFont::DEFAULT_SIZE;
            }
        }
        if let ElementKind::Text(text) = &mut e.kind {
            let size = text.font_size;
            if !crate::FONT_SIZE_RANGE.contains(&size) {
                text.font_size = if size > 0. {
                    size.clamp(
                        *crate::FONT_SIZE_RANGE.start(),
                        *crate::FONT_SIZE_RANGE.end(),
                    )
                } else {
                    20.
                };
                if size > 0. {
                    e.attributes.extensions.fallback(
                        "fontSize",
                        json!(size),
                        json!(text.font_size),
                    );
                }
            }
            if text
                .options
                .base_font_size
                .is_some_and(|v| !crate::FONT_SIZE_RANGE.contains(&v))
            {
                text.options.base_font_size = Some(text.font_size);
            }
            if text.line_height() <= 0. || text.line_height() * text.font_size > 75_000. {
                text.options.line_height = None;
            }
            if !text.text.is_empty() {
                if e.geometry.width == 0. {
                    e.geometry.width = 1.;
                }
                if e.geometry.height == 0. {
                    e.geometry.height = text.font_size * text.line_height();
                }
            }
            for value in std::iter::once(&mut text.text).chain(&mut text.wrapped_text) {
                if let std::borrow::Cow::Owned(normalized) = Text::normalize_input(value) {
                    *value = normalized;
                }
            }
            if text.wrapped_text.as_ref() == Some(&text.text) {
                text.wrapped_text = None;
            }
            text.label_position = text.label_position.map(|v| v.clamp(0., 1.));
            // Older Note builds persisted redundant sticky defaults on standalone text.
            if text.container_id.is_none()
                && text.options.fixed_font_size
                && text.options.base_font_size == Some(text.font_size)
            {
                text.options.base_font_size = None;
                text.options.fixed_font_size = false;
            }
        }
        // A collapsed shape can still have a visible stroke. Keep it and
        // give the native handles a nonzero extent along the collapsed axis.
        if e.points().is_none() && !matches!(e.kind, ElementKind::FreeDraw(_)) {
            let g = &mut e.geometry;
            if g.width == 0. && g.height > 0. {
                g.width = 1.;
            }
            if g.height == 0. && g.width > 0. {
                g.height = 1.;
            }
        }
    }
    // File saves reconcile omitted invisible records as versioned tombstones.
    scene.elements.retain(|e| match &e.kind {
        ElementKind::FreeDraw(stroke) => !stroke.points.is_empty(),
        ElementKind::Line { .. } | ElementKind::Arrow { .. } => {
            e.geometry.width != 0. || e.geometry.height != 0.
        }
        ElementKind::Text(t) if t.text.is_empty() => false,
        _ => e.geometry.width != 0. && e.geometry.height != 0.,
    });
    restore_relations(scene)?;
    if !ordered_indices(scene) {
        for e in &mut scene.elements {
            e.metadata.index = None;
        }
    }
    Ok(())
}

/// Repair ownership and derive reverse references without running the layout
/// engine. A valid pasted route or label position must not change here.
fn restore_relations(scene: &mut Scene) -> Result<(), Error> {
    let occupied: HashSet<_> = scene
        .elements
        .iter()
        .filter_map(|e| e.container_id())
        .collect();
    let available: HashSet<_> = scene
        .elements
        .iter()
        .filter_map(|e| {
            (matches!(e.kind, ElementKind::Text(_)) && e.container_id().is_none())
                .then_some(e.id.as_str())
        })
        .collect();
    let mut inferred = HashMap::new();
    for owner in &scene.elements {
        if owner.is_text_container()
            && !occupied.contains(owner.id.as_str())
            && let ReverseBindings::Explicit(Some(bound)) = &owner.attributes.bound_elements
        {
            // Don't turn stale reverse records into a second live label.
            if let Some(item) = bound
                .iter()
                .find(|b| b.kind == BoundElementKind::Text && available.contains(b.id.as_str()))
            {
                inferred
                    .entry(item.id.clone())
                    .or_insert_with(|| owner.id.clone());
            }
        }
    }
    for e in &mut scene.elements {
        if let ElementKind::Text(text) = &mut e.kind
            && text.container_id.is_none()
        {
            text.container_id = inferred.remove(&e.id);
        }
        e.attributes.bound_elements = ReverseBindings::Derived;
    }
    crate::relations::detach_missing(scene);
    let mut labels = HashMap::new();
    let mut roots = Vec::new();
    for e in std::mem::take(&mut scene.elements) {
        if let Some(owner) = e.container_id() {
            if labels.insert(owner.to_owned(), e).is_some() {
                return Err(Error::invalid(
                    "containerId",
                    "multiple labels for one container",
                ));
            }
        } else {
            roots.push(e);
        }
    }
    for owner in roots {
        if let Some(mut label) = labels.remove(&owner.id) {
            label.angle = owner.angle;
            label.group_ids.clone_from(&owner.group_ids);
            label
                .attributes
                .frame_id
                .clone_from(&owner.attributes.frame_id);
            scene.elements.push(owner);
            scene.elements.push(label);
        } else {
            scene.elements.push(owner);
        }
    }
    if !labels.is_empty() {
        return Err(Error::invalid(
            "containerId",
            "cyclic or nested text ownership",
        ));
    }
    restore_anchors(scene);
    Ok(())
}

fn restore_anchors(scene: &mut Scene) {
    // Arrows are never targets. Borrow the two disjoint sets so a malformed
    // anchor can be recovered against its target without copying the scene.
    let mut targets = HashMap::new();
    let mut arrows = Vec::new();
    for e in &mut scene.elements {
        if e.is_bindable() {
            targets.insert(e.id.as_str(), &*e);
        } else if matches!(e.kind, ElementKind::Arrow { .. }) {
            arrows.push(e);
        }
    }
    for arrow in arrows {
        let Some(ends) = linear::endpoints(arrow) else {
            continue;
        };
        if let ElementKind::Arrow {
            start_binding,
            end_binding,
            ..
        } = &mut arrow.kind
        {
            for (binding, end) in [start_binding, end_binding].into_iter().zip(ends) {
                let Some(binding) = binding else { continue };
                let point = match &mut binding.anchor {
                    BindingAnchor::Legacy(a) => {
                        a.focus = a.focus.clamp(-1., 1.);
                        a.gap = a.gap.clamp(0., 75_000.);
                        a.fixed_point.as_mut()
                    }
                    BindingAnchor::Fixed(a) => Some(&mut a.fixed_point),
                };
                if let Some(p) = point
                    && p.iter().any(|v| v.abs() > 10.)
                    && let Some(target) = targets.get(binding.element_id.as_str())
                {
                    *p = crate::relations::local_ratio(target, end).map(|v| v.clamp(-10., 10.));
                }
            }
        }
    }
}

/// Preserve the original vertices, including both endpoints. A new corner
/// combines existing coordinates so it cannot change the path bounds.
fn restore_elbow(
    points: &mut Vec<linear::Point>,
    routing: &mut crate::ElbowRouting,
    extensions: &mut crate::ElementExtensions,
) {
    if routing.fixed_segments.as_ref().is_none_or(Vec::is_empty)
        && linear::valid_elbow_points(points)
    {
        return;
    }
    // Pins identify interior legs by the index of their second vertex.
    // Rebuild their cached coordinates after origin/angle normalization and
    // drop stale indices or pins on a leg which has to be split.
    let mut pinned = HashSet::new();
    if let Some(segments) = &mut routing.fixed_segments {
        pinned.extend(segments.drain(..).map(|s| s.index));
    }
    let mut restored = Vec::with_capacity(points.len());
    let mut indices = BTreeMap::new();
    restored.push(points[0]);
    for i in 1..points.len() {
        let (a, b) = (points[i - 1], points[i]);
        if linear::elbow_axis(a, b).is_none() {
            // Turn from the preceding leg, or enter the next bend at a
            // right angle when repairing the first segment.
            let axis = if restored.len() > 1 {
                linear::elbow_axis(restored[restored.len() - 2], a).map(|axis| 1 - axis)
            } else {
                points
                    .get(i + 1)
                    .and_then(|&next| linear::elbow_axis(b, next))
            };
            let mut corner = b;
            let axis = axis.unwrap_or(1);
            corner[axis] = a[axis];
            restored.push(corner);
            if i == 1 {
                routing.start_is_special = None;
            }
            if i + 1 == points.len() {
                routing.end_is_special = None;
            }
        } else if i > 1
            && i + 1 < points.len()
            && pinned.contains(&i)
            && let Some(segments) = &mut routing.fixed_segments
        {
            indices.insert(i, restored.len());
            segments.push(crate::FixedSegment {
                index: restored.len(),
                start: a,
                end: b,
            });
        }
        restored.push(b);
    }
    extensions.reindex_segments(&indices);
    *points = restored;
}

/// Array order is authoritative. Like Document::commit, clear the entire
/// sequence when Excalidraw needs to regenerate fractional indices.
pub(crate) fn ordered_indices(scene: &Scene) -> bool {
    let mut previous = None;
    for (i, e) in scene.elements.iter().enumerate() {
        let index = e.metadata.index.as_deref();
        if i > 0 && (previous.is_some() != index.is_some() || index.is_some() && previous >= index)
        {
            return false;
        }
        if index.is_some_and(|v| !valid_index(v)) {
            return false;
        }
        previous = index;
    }
    true
}

fn valid_index(index: &str) -> bool {
    let bytes = index.as_bytes();
    let Some(&head) = bytes.first() else {
        return false;
    };
    if !bytes.iter().all(u8::is_ascii_alphanumeric) {
        return false;
    }
    let integer_len = match head {
        b'a'..=b'z' => (head - b'a') as usize + 2,
        b'A'..=b'Z' => (b'Z' - head) as usize + 2,
        _ => return false,
    };
    if bytes.len() < integer_len || head == b'A' && bytes[1..].iter().all(|b| *b == b'0') {
        return false;
    }
    bytes.len() == integer_len || bytes.last() != Some(&b'0')
}
