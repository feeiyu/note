use std::collections::HashSet;

use crate::{ElementKind, Error, Scene};

/// Editable numeric ranges, shared by scene validation and native controls.
pub const STROKE_WIDTH_RANGE: std::ops::RangeInclusive<f64> = 0.1..=32.;
pub const FONT_SIZE_RANGE: std::ops::RangeInclusive<f64> = 1. ..=512.;

/// Per-operation budgets. Tests can lower these without huge fixtures.
/// File I/O and the codec use the same budgets, on both input and output.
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
            file_bytes: 8 * 1024 * 1024,
            elements: 4096,
            text_bytes: 64 * 1024,
            total_text_bytes: 1024 * 1024,
        }
    }
}

/// Validate model data and the stricter native editing capability contract.
pub fn validate_editable(scene: &Scene, limits: Limits) -> Result<(), Error> {
    crate::validate_model(scene, limits)?;
    for (key, value) in &scene.extra_app_state {
        if key != "lockedMultiSelections" || !value.as_object().is_some_and(|v| v.is_empty()) {
            return Err(Error::unsupported(
                format!("appState.{key}"),
                "editor state",
            ));
        }
    }
    bounded_string(&scene.source, 1024, "source")?;
    if scene.elements.len() > limits.elements {
        return Err(Error::limit("elements", limits.elements));
    }
    color(
        &scene.settings.background_color,
        "appState.viewBackgroundColor",
    )?;
    for (name, value) in [
        ("gridSize", scene.settings.grid_size),
        ("gridStep", scene.settings.grid_step),
    ] {
        if value.is_some_and(|value| value == 0 || value > 1000) {
            return Err(Error::invalid(
                format!("appState.{name}"),
                "expected 1..=1000",
            ));
        }
    }
    if scene.settings.grid_mode_enabled == Some(true) {
        return Err(Error::unsupported(
            "appState.gridModeEnabled",
            "visible grid",
        ));
    }
    let mut ids = HashSet::new();
    let mut previous_index: Option<&str> = None;
    let mut indexed = false;
    let mut unindexed = false;
    let mut text_bytes = 0usize;
    for (position, element) in scene.elements.iter().enumerate() {
        let path = format!("elements[{position}]");
        validate_capabilities(element, &path)?;
        bounded_string(&element.id, 128, &format!("{path}.id"))?;
        if !ids.insert(&element.id) {
            return Err(Error::invalid(format!("{path}.id"), "duplicate element ID"));
        }
        finite_range(
            element.angle,
            0.,
            std::f64::consts::TAU,
            &format!("{path}.angle"),
        )?;
        if element.group_ids.len() > 32 {
            return Err(Error::limit(format!("{path}.groupIds"), 32));
        }
        let mut groups = HashSet::new();
        for group in &element.group_ids {
            bounded_string(group, 128, &format!("{path}.groupIds"))?;
            if !groups.insert(group) {
                return Err(Error::invalid(
                    format!("{path}.groupIds"),
                    "duplicate group",
                ));
            }
        }
        let geometry = &element.geometry;
        for (name, value) in [("x", geometry.x), ("y", geometry.y)] {
            finite_range(value, -1_000_000.0, 1_000_000.0, &format!("{path}.{name}"))?;
        }
        let linear = matches!(
            element.kind,
            ElementKind::Line { .. } | ElementKind::Arrow { .. } | ElementKind::FreeDraw(_)
        );
        for (name, value) in [("width", geometry.width), ("height", geometry.height)] {
            // Note's conservative geometry budget, not the file format's range.
            finite_range(value, 0.0, 75_000.0, &format!("{path}.{name}"))?;
            if !linear && value == 0.0 {
                return Err(Error::invalid(format!("{path}.{name}"), "must be positive"));
            }
        }
        if geometry.width == 0.0
            && geometry.height == 0.0
            && !matches!(element.kind, ElementKind::FreeDraw(_))
        {
            return Err(Error::invalid(&path, "zero-size element"));
        }
        color(&element.style.stroke_color, &format!("{path}.strokeColor"))?;
        color(
            &element.style.background_color,
            &format!("{path}.backgroundColor"),
        )?;
        finite_range(
            element.style.stroke_width,
            *STROKE_WIDTH_RANGE.start(),
            *STROKE_WIDTH_RANGE.end(),
            &format!("{path}.strokeWidth"),
        )?;
        if !(0. ..=100.).contains(&element.style.opacity) {
            return Err(Error::invalid(
                format!("{path}.opacity"),
                "expected 0..=100",
            ));
        }
        if let Some(roundness) = element.style.roundness {
            // Excalidraw can save roundness on ellipses when its current
            // corner style is round. Keep that metadata even though the
            // ellipse renderer does not use a corner radius.
            if !matches!(
                element.kind,
                ElementKind::Rectangle
                    | ElementKind::Embeddable
                    | ElementKind::StickyNote { .. }
                    | ElementKind::Image(_)
                    | ElementKind::Ellipse
                    | ElementKind::Diamond
                    | ElementKind::Line { .. }
                    | ElementKind::Arrow { .. }
            ) || !matches!(roundness.kind, 1..=3)
            {
                return Err(Error::unsupported(
                    format!("{path}.roundness"),
                    "radius algorithm or element type",
                ));
            }
            if let Some(value) = roundness.value {
                finite_range(value, 0., 75_000., &format!("{path}.roundness.value"))?;
                if roundness.kind != 3 {
                    return Err(Error::unsupported(
                        format!("{path}.roundness.value"),
                        "custom radius requires adaptive roundness",
                    ));
                }
            }
        }
        let metadata = &element.metadata;
        if metadata.version == 0 || metadata.version > i32::MAX as u32 {
            return Err(Error::invalid(
                format!("{path}.version"),
                "expected 1..=2147483647",
            ));
        }
        if metadata.seed > i32::MAX as u32 || metadata.version_nonce > i32::MAX as u32 {
            return Err(Error::invalid(
                &path,
                "seed/versionNonce exceeds signed 32-bit range",
            ));
        }
        for (field, value) in [
            ("updated", Some(metadata.updated)),
            ("created", metadata.created),
        ] {
            if value.is_some_and(|value| value > 9_007_199_254_740_991) {
                return Err(Error::invalid(
                    format!("{path}.{field}"),
                    "exceeds JavaScript safe integer",
                ));
            }
        }
        if let Some(index) = metadata.index.as_deref() {
            indexed = true;
            if !valid_index(index) || previous_index.is_some_and(|previous| previous >= index) {
                return Err(Error::invalid(
                    format!("{path}.index"),
                    "invalid or out-of-order fractional index",
                ));
            }
            previous_index = Some(index);
        } else {
            unindexed = true;
        }
        match &element.kind {
            ElementKind::StickyNote {
                base_height,
                empty_font,
            } => {
                finite_range(*base_height, 1., 75_000., &format!("{path}.baseHeight"))?;
                if let Some(font) = empty_font {
                    finite_range(
                        font.size,
                        *FONT_SIZE_RANGE.start(),
                        *FONT_SIZE_RANGE.end(),
                        &format!("{path}.noteEmptyFont.size"),
                    )?;
                }
            }
            ElementKind::FreeDraw(stroke) => {
                if stroke.points.is_empty() || stroke.points.len() > crate::freehand::MAX_POINTS {
                    return Err(Error::invalid(
                        format!("{path}.points"),
                        "expected 1..=16384 samples",
                    ));
                }
                for value in stroke.points.iter().flatten() {
                    finite_range(*value, -75_000., 75_000., &format!("{path}.points"))?;
                }
                let bounds = crate::linear::point_bounds(&stroke.points);
                if bounds.width != geometry.width || bounds.height != geometry.height {
                    return Err(Error::invalid(
                        format!("{path}.points"),
                        "width/height must equal sample bounds",
                    ));
                }
                if !stroke.pressures.is_empty() && stroke.pressures.len() != stroke.points.len() {
                    return Err(Error::invalid(
                        format!("{path}.pressures"),
                        "expected one pressure per sample",
                    ));
                }
                for pressure in &stroke.pressures {
                    finite_range(*pressure, 0., 1., &format!("{path}.pressures"))?;
                }
                finite_range(
                    stroke.stroke_options.streamline,
                    0.,
                    1.,
                    &format!("{path}.strokeOptions.streamline"),
                )?;
            }
            ElementKind::Text(text) => {
                if (text.options.base_font_size.is_some() || text.options.fixed_font_size)
                    && !text.container_id.as_ref().is_some_and(|id| {
                        scene.elements.iter().any(|e| {
                            e.id == *id && matches!(e.kind, ElementKind::StickyNote { .. })
                        })
                    })
                {
                    return Err(Error::unsupported(
                        format!("{path}.baseFontSize"),
                        "requires a sticky note container",
                    ));
                }
                if let Some(wrapped) = &text.wrapped_text {
                    if text.container_id.is_none() && text.options.auto_resize {
                        return Err(Error::unsupported(
                            format!("{path}.originalText"),
                            "auto-width standalone text cannot have soft wraps",
                        ));
                    }
                    if wrapped.len() > limits.text_bytes || wrapped.contains(['\r', '\t']) {
                        return Err(Error::invalid(
                            format!("{path}.text"),
                            "invalid wrapped text",
                        ));
                    }
                    text_bytes = text_bytes.saturating_add(wrapped.len());
                }
                if text.text.trim().is_empty() {
                    return Err(Error::invalid(
                        format!("{path}.text"),
                        "text must not be blank",
                    ));
                }
                if text.text.contains(['\r', '\t']) {
                    return Err(Error::unsupported(
                        format!("{path}.text"),
                        "use LF and spaces, not CR or tabs",
                    ));
                }
                if text.text.len() > limits.text_bytes {
                    return Err(Error::limit(format!("{path}.text"), limits.text_bytes));
                }
                text_bytes = text_bytes.saturating_add(text.text.len());
                if text_bytes > limits.total_text_bytes {
                    return Err(Error::limit("total text bytes", limits.total_text_bytes));
                }
                finite_range(
                    text.font_size,
                    *FONT_SIZE_RANGE.start(),
                    *FONT_SIZE_RANGE.end(),
                    &format!("{path}.fontSize"),
                )?;
                if let Some(position) = text.label_position {
                    finite_range(position, 0., 1., &format!("{path}.labelPosition"))?;
                    if !text.container_id.as_ref().is_some_and(|id| {
                        scene
                            .elements
                            .iter()
                            .any(|e| e.id == *id && matches!(e.kind, ElementKind::Arrow { .. }))
                    }) {
                        return Err(Error::invalid(
                            format!("{path}.labelPosition"),
                            "requires an arrow container",
                        ));
                    }
                }
            }
            ElementKind::Line { points, .. } | ElementKind::Arrow { points, .. } => {
                if element.angle != 0. {
                    return Err(Error::unsupported(
                        format!("{path}.angle"),
                        "linear points must be normalized to angle zero",
                    ));
                }
                let limit = crate::linear::point_limit(element);
                if !(2..=limit).contains(&points.len()) || points[0] != [0., 0.] {
                    return Err(Error::invalid(
                        format!("{path}.points"),
                        format!("expected 2..={limit} vertices starting at [0,0]"),
                    ));
                }
                let point_path = format!("{path}.points");
                for value in points.iter().flatten() {
                    finite_range(*value, -75_000.0, 75_000.0, &point_path)?;
                }
                let bounds = crate::linear::point_bounds(points);
                if bounds.width != geometry.width || bounds.height != geometry.height {
                    return Err(Error::invalid(
                        format!("{path}.points"),
                        "width/height must equal local point bounds",
                    ));
                }
                // Official arrows retain backgroundColor but never fill their path.
                if let ElementKind::Arrow {
                    elbow: Some(routing),
                    ..
                } = &element.kind
                {
                    if points.windows(2).any(|p| {
                        (p[0][0] - p[1][0]).abs() > 1e-8 && (p[0][1] - p[1][1]).abs() > 1e-8
                    }) {
                        return Err(Error::invalid(
                            format!("{path}.points"),
                            "elbow segments must be orthogonal",
                        ));
                    }
                    let mut previous = 1;
                    for segment in routing.fixed_segments.iter().flatten() {
                        if segment.index <= previous
                            || segment.index >= points.len() - 1
                            || segment.start != points[segment.index - 1]
                            || segment.end != points[segment.index]
                        {
                            return Err(Error::invalid(
                                format!("{path}.fixedSegments"),
                                "expected ordered interior segments matching points",
                            ));
                        }
                        previous = segment.index;
                    }
                }
            }
            _ => {}
        }
    }
    if indexed && unindexed {
        return Err(Error::invalid(
            "elements.index",
            "use ordered indices for all elements, or null for all",
        ));
    }
    validate_relations(scene)?;
    crate::excalidraw::check_reverse_bindings(scene)?;
    crate::images::validate(scene, limits)?;
    Ok(())
}

fn validate_capabilities(element: &crate::Element, path: &str) -> Result<(), Error> {
    let unsupported = |field: &str| {
        Error::unsupported(
            format!("{path}.{field}"),
            "valid model feature not supported by the native editor",
        )
    };
    let attributes = &element.attributes;
    for (field, present) in [
        ("isDeleted", attributes.is_deleted),
        ("locked", attributes.locked),
        ("customData", attributes.custom_data.is_some()),
        (
            "fillStyle",
            !matches!(element.kind, ElementKind::Image(_))
                && element.style.fill_style == crate::FillStyle::Zigzag,
        ),
        (
            "roughness",
            !matches!(element.kind, ElementKind::Image(_)) && element.style.roughness < 0.,
        ),
    ] {
        if present {
            return Err(unsupported(field));
        }
    }
    if let Some(link) = &attributes.link {
        if matches!(element.kind, ElementKind::Embeddable) {
            crate::links::web_url(link)?;
        } else {
            crate::links::validate(link)?;
        }
    }
    match &element.kind {
        ElementKind::Rectangle
        | ElementKind::Embeddable
        | ElementKind::StickyNote { .. }
        | ElementKind::Ellipse
        | ElementKind::Diamond
        | ElementKind::FreeDraw(_)
        | ElementKind::Arrow { .. } => {}
        ElementKind::Frame { name } => {
            if element.angle != 0. || element.frame_id().is_some() {
                return Err(unsupported("nested or rotated frame"));
            }
            if !element.group_ids.is_empty() {
                return Err(unsupported("grouped frame"));
            }
            if let Some(name) = name {
                if name.chars().any(char::is_control) {
                    return Err(Error::invalid(
                        format!("{path}.name"),
                        "expected a single line",
                    ));
                }
                if name.len() > crate::frames::NAME_BYTES {
                    return Err(Error::limit(
                        format!("{path}.name"),
                        crate::frames::NAME_BYTES,
                    ));
                }
            }
        }
        ElementKind::Image(image) => {
            if image
                .scale
                .iter()
                .any(|scale| *scale != 1. && *scale != -1.)
            {
                return Err(Error::invalid(format!("{path}.scale"), "expected +1 or -1"));
            }
            if let Some(crop) = &image.crop {
                for (name, value) in [
                    ("naturalWidth", crop.natural_width),
                    ("naturalHeight", crop.natural_height),
                ] {
                    finite_range(value, 1., 8192., &format!("{path}.crop.{name}"))?;
                }
                if crop.x < 0.
                    || crop.y < 0.
                    || crop.width <= 0.
                    || crop.height <= 0.
                    || crop.natural_width <= 0.
                    || crop.natural_height <= 0.
                    || crop.x + crop.width > crop.natural_width + 1e-6
                    || crop.y + crop.height > crop.natural_height + 1e-6
                {
                    return Err(Error::invalid(
                        format!("{path}.crop"),
                        "crop must lie inside the natural image",
                    ));
                }
            }
            if image.status != crate::ImageStatus::Saved {
                return Err(unsupported("status"));
            }
        }
        ElementKind::Text(text) => {
            if !matches!(
                text.font_family,
                crate::FontFamily::Helvetica
                    | crate::FontFamily::Cascadia
                    | crate::FontFamily::Excalifont
            ) {
                return Err(unsupported("fontFamily"));
            }
            if let Some(size) = text.options.base_font_size {
                finite_range(size, 1., 512., &format!("{path}.baseFontSize"))?;
                if text.container_id.is_none() {
                    return Err(unsupported("baseFontSize"));
                }
            }
            if text.line_height() <= 0. || text.line_height() * text.font_size > 75_000. {
                return Err(Error::invalid(
                    format!("{path}.lineHeight"),
                    "expected positive line spacing within the geometry budget",
                ));
            }
        }
        ElementKind::Line { properties, .. } => {
            if properties.polygon && !crate::linear::is_closed(element) {
                return Err(Error::invalid(
                    format!("{path}.polygon"),
                    "a polygon requires at least three vertices and a repeated first point",
                ));
            }
            if properties.start_binding.is_some() || properties.end_binding.is_some() {
                return Err(unsupported("startBinding"));
            }
            if properties.heads.start != crate::Arrowhead::None
                || properties.heads.end != crate::Arrowhead::None
            {
                return Err(unsupported("startArrowhead"));
            }
        }
        _ => return Err(unsupported("type")),
    }
    Ok(())
}

fn validate_relations(scene: &Scene) -> Result<(), Error> {
    use std::collections::HashMap;
    let elements: HashMap<_, _> = scene.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut labels = HashSet::new();
    let mut groups: HashMap<&str, (&[String], usize, Option<&str>)> = HashMap::new();
    for (position, e) in scene.elements.iter().enumerate() {
        if let Some(id) = e.frame_id()
            && !elements.get(id).is_some_and(|frame| frame.is_frame())
        {
            return Err(Error::invalid("frameId", "expected a live frame"));
        }
        for (depth, group) in e.group_ids.iter().enumerate() {
            let parents = &e.group_ids[depth + 1..];
            if let Some((previous, last, owner)) = groups.get(group.as_str())
                && (*previous != parents || *last + 1 != position || *owner != e.frame_id())
            {
                return Err(Error::unsupported(
                    "groupIds",
                    "noncontiguous group or inconsistent group/frame parents",
                ));
            }
            groups.insert(group, (parents, position, e.frame_id()));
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
            {
                return Err(Error::invalid(
                    "containerId",
                    "label angle, groups and frame must match its container",
                ));
            }
            if position == 0 || scene.elements[position - 1].id != id {
                return Err(Error::invalid(
                    "containerId",
                    "label must immediately follow its container",
                ));
            }
        }
        if let ElementKind::Arrow {
            start_binding,
            end_binding,
            ..
        } = &e.kind
        {
            for b in start_binding.iter().chain(end_binding) {
                let target = elements
                    .get(b.element_id.as_str())
                    .ok_or_else(|| Error::invalid("elementId", "missing arrow target"))?;
                if !target.is_bindable() {
                    return Err(Error::unsupported(
                        "elementId",
                        "only shapes and independent text can bind arrows",
                    ));
                }
                let point = match &b.anchor {
                    crate::BindingAnchor::Legacy(anchor) => {
                        finite_range(anchor.focus, -1., 1., "focus")?;
                        finite_range(anchor.gap, 0., 75_000., "gap")?;
                        anchor.fixed_point
                    }
                    crate::BindingAnchor::Fixed(anchor) => Some(anchor.fixed_point),
                };
                if let Some(point) = point {
                    for coordinate in point {
                        finite_range(coordinate, -10., 10., "fixedPoint")?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn bounded_string(value: &str, max: usize, path: &str) -> Result<(), Error> {
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return Err(Error::invalid(path, "empty string or control character"));
    }
    if value.len() > max {
        return Err(Error::limit(path, max));
    }
    Ok(())
}

fn finite_range(value: f64, min: f64, max: f64, path: &str) -> Result<(), Error> {
    if !value.is_finite() || value < min || value > max {
        return Err(Error::invalid(
            path,
            format!("expected finite number in {min}..={max}"),
        ));
    }
    Ok(())
}

fn color(value: &str, path: &str) -> Result<(), Error> {
    if crate::color::parse(value).is_some() {
        Ok(())
    } else {
        Err(Error::unsupported(
            path,
            "expected transparent, #RGB, #RGBA, #RRGGBB or #RRGGBBAA color",
        ))
    }
}

/// Base-62 fractional-indexing grammar used by the fixed official release.
/// This validates existing order, it does not invent an ordering algorithm.
fn valid_index(index: &str) -> bool {
    let bytes = index.as_bytes();
    let Some(&head) = bytes.first() else {
        return false;
    };
    if bytes.len() > 128 || !bytes.iter().all(u8::is_ascii_alphanumeric) {
        return false;
    }
    let integer_len = match head {
        b'a'..=b'z' => (head - b'a') as usize + 2,
        b'A'..=b'Z' => (b'Z' - head) as usize + 2,
        _ => return false,
    };
    if bytes.len() < integer_len {
        return false;
    }
    if head == b'A'
        && bytes.len() == integer_len
        && bytes[1..integer_len].iter().all(|byte| *byte == b'0')
    {
        return false;
    }
    bytes.len() == integer_len || bytes.last() != Some(&b'0')
}
