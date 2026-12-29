use std::collections::{HashMap, HashSet};

use crate::{Element, ElementKind, Error, Scene};

/// Editable numeric ranges shared by native controls and geometry checks.
pub const STROKE_WIDTH_RANGE: std::ops::RangeInclusive<f64> = 0.1..=32.;
pub const FONT_SIZE_RANGE: std::ops::RangeInclusive<f64> = 1. ..=512.;

/// Optional budgets for callers with constrained storage or transport.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub file_bytes: usize,
    pub elements: usize,
    pub text_bytes: usize,
    pub total_text_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            file_bytes: usize::MAX,
            elements: usize::MAX,
            text_bytes: usize::MAX,
            total_text_bytes: usize::MAX,
        }
    }
}

/// Check invariants required by geometry and edits, not the presence of
/// optional features. Storing a link or extension never authorizes execution.
pub fn validate_editable(scene: &Scene, limits: Limits) -> Result<(), Error> {
    crate::validate_model(scene, limits)?;
    if crate::color::parse(&scene.settings.background_color).is_none() {
        return Err(Error::unsupported(
            "appState.viewBackgroundColor",
            "invalid canvas color",
        ));
    }
    if !crate::restore::ordered_indices(scene) {
        return Err(Error::invalid("elements.index", "inconsistent scene order"));
    }
    if scene.settings.grid_size == Some(0) || scene.settings.grid_step == Some(0) {
        return Err(Error::invalid(
            "appState.gridSize/gridStep",
            "expected positive grid spacing",
        ));
    }
    let elements: HashMap<_, _> = scene.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut labels = HashSet::new();
    let mut groups = HashMap::new();
    for (position, e) in scene.elements.iter().enumerate() {
        validate_element(e, position)?;
        // Each group has exactly one immediate parent; checking the next
        // ancestor is sufficient even for deeply nested groups.
        for (depth, group) in e.group_ids.iter().enumerate() {
            let parent = e.group_ids.get(depth + 1);
            if let Some((previous, last, owner)) =
                groups.insert(group, (parent, position, e.frame_id()))
                && (previous != parent || last + 1 != position || owner != e.frame_id())
            {
                return Err(Error::unsupported(
                    "groupIds",
                    "noncontiguous group or inconsistent group/frame parents",
                ));
            }
        }
        if let Some(id) = e.frame_id()
            && !elements.get(id).is_some_and(|frame| frame.is_frame())
        {
            return Err(Error::invalid("frameId", "expected a live frame"));
        }
        if let Some(id) = e.container_id() {
            let target = elements
                .get(id)
                .ok_or_else(|| Error::invalid("containerId", "missing container"))?;
            if !target.is_text_container() || !labels.insert(id) {
                return Err(Error::invalid(
                    "containerId",
                    "expected one label per container",
                ));
            }
            if (target.angle - e.angle).abs() > 1e-9
                || target.group_ids != e.group_ids
                || target.frame_id() != e.frame_id()
                || position == 0
                || scene.elements[position - 1].id != id
            {
                return Err(Error::invalid(
                    "containerId",
                    "label must follow and match its container",
                ));
            }
        }
        if let ElementKind::Arrow {
            start_binding,
            end_binding,
            ..
        } = &e.kind
        {
            for binding in start_binding.iter().chain(end_binding) {
                if !elements
                    .get(binding.element_id.as_str())
                    .is_some_and(|target| target.is_bindable())
                {
                    return Err(Error::invalid("elementId", "invalid arrow target"));
                }
            }
        }
    }
    crate::excalidraw::check_reverse_bindings(scene)?;
    crate::images::validate(scene, limits)
}

fn validate_element(e: &Element, position: usize) -> Result<(), Error> {
    let invalid =
        |field: &str, reason: &str| Error::invalid(format!("elements[{position}].{field}"), reason);
    if e.attributes.is_deleted || matches!(e.kind, ElementKind::Selection) {
        return Err(Error::unsupported(
            format!("elements[{position}].type/isDeleted"),
            "not a live element",
        ));
    }
    if e.id.trim().is_empty() || e.id.chars().any(char::is_control) {
        return Err(invalid("id", "blank ID or control character"));
    }
    if !(0. ..=std::f64::consts::TAU).contains(&e.angle) {
        return Err(invalid("angle", "expected normalized rotation"));
    }
    for (key, color) in [
        ("strokeColor", &e.style.stroke_color),
        ("backgroundColor", &e.style.background_color),
    ] {
        if crate::color::parse(color).is_none() {
            return Err(Error::unsupported(
                format!("elements[{position}].{key}"),
                "invalid color",
            ));
        }
    }
    let mut groups = HashSet::new();
    if e.group_ids
        .iter()
        .any(|id| id.is_empty() || !groups.insert(id))
    {
        return Err(invalid("groupIds", "empty or duplicate group"));
    }
    let g = &e.geometry;
    // Keep extreme values out of native f32 rendering and path tessellation.
    for (key, v) in [("x", g.x), ("y", g.y)] {
        if v.abs() > 1_000_000. {
            return Err(invalid(key, "outside canvas range"));
        }
    }
    let stroke = matches!(e.kind, ElementKind::FreeDraw(_));
    for (key, v) in [("width", g.width), ("height", g.height)] {
        if !(0. ..=75_000.).contains(&v) || (v == 0. && !stroke && e.points().is_none()) {
            return Err(invalid(key, "invalid canvas dimension"));
        }
    }
    if !stroke && g.width == 0. && g.height == 0. {
        return Err(invalid("width", "zero-size element"));
    }
    if !STROKE_WIDTH_RANGE.contains(&e.style.stroke_width) {
        return Err(invalid("strokeWidth", "invalid stroke width"));
    }
    if let Some(r) = e.style.roundness
        && let Some(v) = r.value
        && r.kind == 3
        && !(0. ..=75_000.).contains(&v)
    {
        return Err(invalid("roundness.value", "invalid adaptive radius"));
    }
    if !(1..=i32::MAX as u32).contains(&e.metadata.version) {
        return Err(invalid(
            "version",
            "expected positive signed 32-bit version",
        ));
    }
    match &e.kind {
        ElementKind::StickyNote {
            base_height,
            empty_font,
        } => {
            if !(1. ..=75_000.).contains(base_height) {
                return Err(invalid("baseHeight", "invalid paper height"));
            }
            if empty_font
                .as_ref()
                .is_some_and(|font| !FONT_SIZE_RANGE.contains(&font.size))
            {
                return Err(invalid("noteEmptyFont.size", "invalid sticky font size"));
            }
        }
        ElementKind::FreeDraw(stroke) => {
            if stroke.points.is_empty() || stroke.points.iter().flatten().any(|v| v.abs() > 75_000.)
            {
                return Err(invalid("points", "invalid samples"));
            }
            let bounds = crate::linear::point_bounds(&stroke.points);
            if bounds.width != g.width || bounds.height != g.height {
                return Err(invalid("points", "width/height must equal sample bounds"));
            }
            if (!stroke.pressures.is_empty() && stroke.pressures.len() != stroke.points.len())
                || stroke.pressures.iter().any(|v| !(0. ..=1.).contains(v))
                || !(0. ..=1.).contains(&stroke.stroke_options.streamline)
            {
                return Err(invalid("pressures", "invalid pressure or streamline"));
            }
        }
        ElementKind::Text(text) => {
            if !FONT_SIZE_RANGE.contains(&text.font_size) {
                return Err(invalid("fontSize", "invalid font size"));
            }
            if text.text.is_empty() {
                return Err(invalid("text", "text must not be empty"));
            }
            if text
                .options
                .base_font_size
                .is_some_and(|size| !FONT_SIZE_RANGE.contains(&size))
            {
                return Err(invalid("baseFontSize", "invalid base font size"));
            }
            if text.line_height() <= 0. || text.line_height() * text.font_size > 75_000. {
                return Err(invalid("lineHeight", "invalid line spacing"));
            }
            if text
                .label_position
                .is_some_and(|v| !(0. ..=1.).contains(&v))
            {
                return Err(invalid("labelPosition", "expected 0..=1"));
            }
        }
        ElementKind::Line { points, .. } | ElementKind::Arrow { points, .. } => {
            if e.angle != 0. || points.len() < 2 || points[0] != [0., 0.] {
                return Err(invalid("points", "expected normalized vertices"));
            }
            let bounds = crate::linear::point_bounds(points);
            if bounds.width != g.width || bounds.height != g.height {
                return Err(invalid(
                    "points",
                    "width/height must equal local point bounds",
                ));
            }
            if crate::linear::is_polygon(e) && !crate::linear::is_closed(e) {
                return Err(invalid("polygon", "expected a closed polygon"));
            }
            if let ElementKind::Line { properties, .. } = &e.kind
                && (properties.start_binding.is_some() || properties.end_binding.is_some())
            {
                return Err(invalid(
                    "startBinding",
                    "line bindings must be detached on import",
                ));
            }
            if let ElementKind::Arrow {
                start_binding,
                end_binding,
                elbow,
                ..
            } = &e.kind
            {
                for binding in start_binding.iter().chain(end_binding) {
                    let fixed = match &binding.anchor {
                        crate::BindingAnchor::Legacy(anchor) => {
                            if !(-1. ..=1.).contains(&anchor.focus)
                                || !(0. ..=75_000.).contains(&anchor.gap)
                            {
                                return Err(invalid("focus/gap", "invalid anchor"));
                            }
                            anchor.fixed_point
                        }
                        crate::BindingAnchor::Fixed(anchor) => Some(anchor.fixed_point),
                    };
                    if fixed.is_some_and(|p| p.iter().any(|v| v.abs() > 10.)) {
                        return Err(invalid("fixedPoint", "invalid anchor"));
                    }
                }
                if let Some(routing) = elbow {
                    if !crate::linear::valid_elbow_points(points) {
                        return Err(invalid("points", "elbow segments must be orthogonal"));
                    }
                    let mut previous = 1;
                    for segment in routing.fixed_segments.iter().flatten() {
                        if segment.index <= previous
                            || segment.index >= points.len() - 1
                            || segment.start != points[segment.index - 1]
                            || segment.end != points[segment.index]
                        {
                            return Err(invalid(
                                "fixedSegments",
                                "expected ordered interior segments matching points",
                            ));
                        }
                        previous = segment.index;
                    }
                }
            }
        }
        ElementKind::Image(image) => {
            if image.scale.iter().any(|scale| scale.abs() != 1.) {
                return Err(invalid("scale", "expected +1 or -1"));
            }
            if let Some(crop) = &image.crop
                && (crop.x < 0.
                    || crop.y < 0.
                    || crop.width <= 0.
                    || crop.height <= 0.
                    || crop.natural_width < 1.
                    || crop.natural_height < 1.
                    || crop.x + crop.width > crop.natural_width + 1e-6
                    || crop.y + crop.height > crop.natural_height + 1e-6)
            {
                return Err(invalid("crop", "crop must lie inside the natural image"));
            }
        }
        ElementKind::Frame { .. } | ElementKind::MagicFrame { .. }
            if e.angle != 0. || e.frame_id().is_some() || !e.group_ids.is_empty() =>
        {
            return Err(invalid("frameId", "nested, rotated or grouped frame"));
        }
        _ => {}
    }
    Ok(())
}
