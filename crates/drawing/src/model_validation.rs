//! Structural model validation, independent of native rendering/editing limits.
//! Relationships may reference tombstones or elements outside an imported subset.
use std::collections::HashSet;

use crate::{ElementKind, Error, Limits, Scene};

pub fn validate_model(scene: &Scene, limits: Limits) -> Result<(), Error> {
    if scene.elements.len() > limits.elements {
        return Err(Error::limit("elements", limits.elements));
    }
    for key in [
        "viewBackgroundColor",
        "gridSize",
        "gridStep",
        "gridModeEnabled",
    ] {
        if scene.extra_app_state.contains_key(key) {
            return Err(Error::invalid(
                format!("appState.{key}"),
                "use SceneSettings for known fields",
            ));
        }
    }
    let mut ids = HashSet::new();
    let mut text_bytes = 0usize;
    for (index, element) in scene.elements.iter().enumerate() {
        let path = format!("elements[{index}]");
        if element.id.is_empty() || !ids.insert(&element.id) {
            return Err(Error::invalid(
                format!("{path}.id"),
                "empty or duplicate ID",
            ));
        }
        for (field, value) in [
            ("updated", Some(element.metadata.updated)),
            ("created", element.metadata.created),
        ] {
            if value.is_some_and(|value| value > 9_007_199_254_740_991) {
                return Err(Error::invalid(
                    format!("{path}.{field}"),
                    "exceeds JavaScript safe integer",
                ));
            }
        }
        let finite = |field: &str, value: f64| {
            if value.is_finite() {
                Ok(())
            } else {
                Err(Error::invalid(
                    format!("{path}.{field}"),
                    "expected finite number",
                ))
            }
        };
        if let Some(point) = element.metadata.last_committed_point {
            if !matches!(
                element.kind,
                ElementKind::Line { .. } | ElementKind::Arrow { .. }
            ) {
                return Err(Error::invalid(
                    format!("{path}.lastCommittedPoint"),
                    "creation state requires a line or arrow",
                ));
            }
            for coordinate in point {
                finite("lastCommittedPoint", coordinate)?;
            }
        }
        for (name, value) in [
            ("x", element.geometry.x),
            ("y", element.geometry.y),
            ("width", element.geometry.width),
            ("height", element.geometry.height),
            ("angle", element.angle),
            ("strokeWidth", element.style.stroke_width),
            ("roughness", element.style.roughness),
            ("opacity", element.style.opacity),
        ] {
            finite(name, value)?;
        }
        if !(0. ..=100.).contains(&element.style.opacity) {
            return Err(Error::invalid(
                format!("{path}.opacity"),
                "expected 0..=100",
            ));
        }
        if let Some(roundness) = element.style.roundness {
            if !(1..=3).contains(&roundness.kind) {
                return Err(Error::unsupported(
                    format!("{path}.roundness.type"),
                    "expected 1, 2 or 3",
                ));
            }
            if let Some(value) = roundness.value {
                finite("roundness.value", value)?;
            }
        }
        let points = |points: &[[f64; 2]]| {
            for point in points {
                for value in point {
                    finite("points", *value)?;
                }
            }
            Ok::<_, Error>(())
        };
        let binding = |binding: &Option<crate::PointBinding>| {
            if let Some(binding) = binding {
                if binding.element_id.is_empty() {
                    return Err(Error::invalid(
                        format!("{path}.elementId"),
                        "empty reference",
                    ));
                }
                let point = match &binding.anchor {
                    crate::BindingAnchor::Fixed(anchor) => Some(anchor.fixed_point),
                    crate::BindingAnchor::Legacy(anchor) => {
                        finite("focus", anchor.focus)?;
                        finite("gap", anchor.gap)?;
                        anchor.fixed_point
                    }
                };
                if let Some(point) = point {
                    for value in point {
                        finite("fixedPoint", value)?;
                    }
                }
            }
            Ok::<_, Error>(())
        };
        match &element.kind {
            ElementKind::Text(text) => {
                finite("fontSize", text.font_size)?;
                if let Some(value) = text.options.line_height {
                    finite("lineHeight", value)?;
                }
                if let Some(value) = text.options.base_font_size {
                    finite("baseFontSize", value)?;
                }
                if let Some(value) = text.label_position {
                    finite("labelPosition", value)?;
                }
                for value in std::iter::once(&text.text).chain(text.wrapped_text.iter()) {
                    if value.len() > limits.text_bytes {
                        return Err(Error::limit(format!("{path}.text"), limits.text_bytes));
                    }
                    text_bytes = text_bytes.saturating_add(value.len());
                }
            }
            ElementKind::Line {
                points: p,
                properties,
            } => {
                points(p)?;
                binding(&properties.start_binding)?;
                binding(&properties.end_binding)?;
            }
            ElementKind::Arrow {
                points: p,
                start_binding,
                end_binding,
                elbow,
                ..
            } => {
                points(p)?;
                binding(start_binding)?;
                binding(end_binding)?;
                if let Some(elbow) = elbow {
                    for segment in elbow.fixed_segments.iter().flatten() {
                        points(&[segment.start, segment.end])?;
                    }
                }
            }
            ElementKind::StickyNote {
                base_height,
                empty_font,
            } => {
                finite("baseHeight", *base_height)?;
                if let Some(font) = empty_font {
                    finite("noteEmptyFont.size", font.size)?;
                }
            }
            ElementKind::Image(image) => {
                for value in image.scale {
                    finite("scale", value)?;
                }
                if let Some(crop) = &image.crop {
                    for value in [
                        crop.x,
                        crop.y,
                        crop.width,
                        crop.height,
                        crop.natural_width,
                        crop.natural_height,
                    ] {
                        finite("crop", value)?;
                    }
                }
            }
            ElementKind::FreeDraw(stroke) => {
                points(&stroke.points)?;
                for value in &stroke.pressures {
                    finite("pressures", *value)?;
                }
                finite("strokeOptions.streamline", stroke.stroke_options.streamline)?;
            }
            _ => {}
        }
    }
    if text_bytes > limits.total_text_bytes {
        return Err(Error::limit("total text bytes", limits.total_text_bytes));
    }
    Ok(())
}
