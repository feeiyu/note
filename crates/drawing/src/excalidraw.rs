//! Excalidraw JSON. Typed fields own edits; extension fields travel unchanged.
use std::{collections::HashMap, io::Write};

use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::{
    BoundElement, BoundElementKind, Element, ElementKind, Error, Geometry, Limits, Metadata,
    ReverseBindings, Scene, SceneSettings, Style, Text, validate,
};

pub const REFERENCE_VERSION: &str = "0.18.1";
/// Element schema baseline, independent of native editing capabilities.
pub const MODEL_REVISION: &str = "d732d4f3d50e6ac092ec6e86a4e04a40546a9395";
pub const CONTAINER_VERSION: u32 = 2;

/// Official element clipboard payload, transported as text/plain by browsers.
/// File decoding remains strict and does not accept clipboard envelopes.
pub fn decode_clipboard(bytes: &[u8], limits: Limits) -> Result<Scene, Error> {
    if bytes.len() > limits.file_bytes {
        return Err(Error::limit("file bytes", limits.file_bytes));
    }
    let mut value = crate::json::parse(bytes)?;
    // A clipboard has no reconciliation baseline: deleted records are not
    // part of the selection. Check identities and budgets before dropping them.
    crate::file_format::take_deleted_elements(&mut value, limits)?;
    if value.get("type").and_then(Value::as_str) == Some("excalidraw") {
        return decode_value(value, limits);
    }
    let mut clipboard = Fields::new(value, "$")?;
    let kind: String = clipboard.take("type")?;
    if kind != "excalidraw/clipboard" {
        return Err(Error::unsupported("$.type", kind));
    }
    let elements: Vec<Value> = clipboard.take("elements")?;
    if elements.len() > limits.elements {
        return Err(Error::limit("elements", limits.elements));
    }
    let files: Map<String, Value> = clipboard.optional("files")?.unwrap_or_default();
    // Transport-only metadata does not belong to the destination document.
    decode_value(
        json!({
            "type": "excalidraw",
            "version": CONTAINER_VERSION,
            "source": "https://excalidraw.com",
            "elements": elements,
            "files": files,
            "appState": {"viewBackgroundColor": "#ffffff"}
        }),
        limits,
    )
}

/// Export selected elements (including their resources) in the official envelope.
pub fn encode_clipboard(scene: &Scene, limits: Limits) -> Result<Vec<u8>, Error> {
    let mut value = encode_value(scene, limits)?;
    encode_json(
        &json!({
            "type": "excalidraw/clipboard",
            "elements": value["elements"].take(),
            "files": value["files"].take(),
        }),
        limits,
    )
}

pub fn decode(bytes: &[u8], limits: Limits) -> Result<Scene, Error> {
    if bytes.len() > limits.file_bytes {
        return Err(Error::limit("file bytes", limits.file_bytes));
    }
    decode_value(crate::json::parse(bytes)?, limits)
}

/// Parse the full model without granting permission to render or edit it.
pub fn decode_model(bytes: &[u8], limits: Limits) -> Result<Scene, Error> {
    if bytes.len() > limits.file_bytes {
        return Err(Error::limit("file bytes", limits.file_bytes));
    }
    decode_model_value(crate::json::parse(bytes)?, limits)
}

/// The byte boundary owns size/duplicate-key checks; container adapters can
/// normalize a parsed object without serializing it just to parse it again.
pub(crate) fn decode_value(mut value: Value, limits: Limits) -> Result<Scene, Error> {
    // Old transient selections are not scene objects and may lack geometry.
    if let Some(elements) = value.get_mut("elements").and_then(Value::as_array_mut) {
        if elements.len() > limits.elements {
            return Err(Error::limit("elements", limits.elements));
        }
        elements.retain(|e| e["type"] != "selection");
    }
    let mut scene = decode_model_value(value, limits)?;
    crate::restore::editable(&mut scene)?;
    validate(&scene, limits)?;
    Ok(scene)
}

fn decode_model_value(value: Value, limits: Limits) -> Result<Scene, Error> {
    let mut file = Fields::new(value, "$")?;
    let file_type: String = file.take("type")?;
    if file_type != "excalidraw" {
        return Err(Error::unsupported("$.type", file_type));
    }
    let version = file.optional("version")?.unwrap_or(CONTAINER_VERSION);
    if version != CONTAINER_VERSION {
        return Err(Error::unsupported(
            "$.version",
            format!("container version {version}"),
        ));
    }
    let source = file
        .optional("source")?
        .unwrap_or_else(|| "https://excalidraw.com".into());
    let elements: Vec<Value> = file.take("elements")?;
    if elements.len() > limits.elements {
        return Err(Error::limit("elements", limits.elements));
    }
    let files = file.optional("files")?.unwrap_or_default();
    let mut app = Fields::new(
        file.optional("appState")?.unwrap_or_else(|| json!({})),
        "appState",
    )?;
    let settings = SceneSettings {
        background_color: app
            .optional("viewBackgroundColor")?
            .unwrap_or_else(|| "#ffffff".into()),
        grid_size: app.optional("gridSize")?,
        grid_step: app.optional("gridStep")?,
        grid_mode_enabled: app.optional("gridModeEnabled")?,
    };
    let extra_app_state = app.fields;
    let scene = Scene {
        source,
        extra_fields: file.fields,
        elements: elements
            .into_iter()
            .enumerate()
            .map(|(index, value)| decode_element(value, index))
            .collect::<Result<_, _>>()?,
        settings,
        files,
        extra_app_state,
    };
    crate::validate_model(&scene, limits)?;
    Ok(scene)
}

/// Validate before serialization; invalid in-memory edits cannot produce a file.
/// Output is bounded while writing, not only after allocating the entire JSON.
pub fn encode(scene: &Scene, limits: Limits) -> Result<Vec<u8>, Error> {
    encode_json(&encode_value(scene, limits)?, limits)
}

/// Serialize the full model, including features the editor cannot operate on.
pub fn encode_model(scene: &Scene, limits: Limits) -> Result<Vec<u8>, Error> {
    encode_json(&encode_model_value(scene, limits)?, limits)
}

pub(crate) fn encode_value(scene: &Scene, limits: Limits) -> Result<Value, Error> {
    validate(scene, limits)?;
    encode_model_value(scene, limits)
}

fn encode_model_value(scene: &Scene, limits: Limits) -> Result<Value, Error> {
    crate::validate_model(scene, limits)?;
    let mut app = Value::Object(scene.extra_app_state.clone());
    app["viewBackgroundColor"] = json!(scene.settings.background_color);
    app["gridSize"] = json!(scene.settings.grid_size);
    if let Some(step) = scene.settings.grid_step {
        app["gridStep"] = json!(step);
    }
    if let Some(enabled) = scene.settings.grid_mode_enabled {
        app["gridModeEnabled"] = json!(enabled);
    }
    let mut bindings = reverse_bindings(scene);
    let elements = scene
        .elements
        .iter()
        .map(|e| encode_element(e, bindings.remove(e.id.as_str()).unwrap_or_default()))
        .collect();
    let mut value = Value::Object(scene.extra_fields.clone());
    value["type"] = json!("excalidraw");
    value["version"] = json!(CONTAINER_VERSION);
    value["source"] = json!(scene.source);
    value["elements"] = Value::Array(elements);
    value["appState"] = app;
    value["files"] = Value::Object(scene.files.clone());
    Ok(value)
}

/// One bounded writer for native files and container-adapted JSON.
pub(crate) fn encode_json(file: &Value, limits: Limits) -> Result<Vec<u8>, Error> {
    let mut output = BoundedOutput {
        bytes: Vec::new(),
        maximum: limits.file_bytes,
        exceeded: false,
    };
    let result = serde_json::to_writer_pretty(&mut output, file);
    if output.exceeded {
        return Err(Error::limit("file bytes", limits.file_bytes));
    }
    result?;
    output
        .write_all(b"\n")
        .map_err(|_| Error::limit("file bytes", limits.file_bytes))?;
    Ok(output.bytes)
}

/// Older Note builds wrote the preference to the text and/or sticky paper.
/// Ignore it without discarding unrelated custom data.
pub(crate) fn strip_legacy_sticky_markdown(element: &mut Value) {
    let Some(object) = element.as_object_mut() else {
        return;
    };
    if object.get("type").and_then(Value::as_str) == Some("text") {
        object.remove("noteMarkdown");
    } else if object.get("type").and_then(Value::as_str) == Some("stickynote")
        && let Some(data) = object.get_mut("customData").and_then(Value::as_object_mut)
        && data.remove("noteMarkdown").is_some()
        && data.is_empty()
    {
        object.remove("customData");
    }
}

fn decode_element(mut value: Value, index: usize) -> Result<Element, Error> {
    strip_legacy_sticky_markdown(&mut value);
    let mut fields = Fields::new(value, &format!("elements[{index}]"))?;
    let kind: String = fields.take("type")?;
    let mut extensions = crate::ElementExtensions::capture(&mut fields.fields, &kind);
    if fields.fields.get("roundness").is_none_or(Value::is_null)
        && fields.fields.get("strokeSharpness").and_then(Value::as_str) == Some("round")
    {
        let algorithm = if matches!(
            kind.as_str(),
            "rectangle" | "image" | "embeddable" | "iframe" | "stickynote"
        ) {
            1
        } else {
            2
        };
        fields
            .fields
            .insert("roundness".into(), json!({"type":algorithm}));
    }
    if matches!(
        fields.fields.get("strokeSharpness").and_then(Value::as_str),
        Some("round" | "sharp")
    ) {
        fields.fields.remove("strokeSharpness");
    }
    if let Some(radius) = fields.fields.get_mut("roundness")
        && radius["type"]
            .as_number()
            .is_some_and(|n| (n.is_i64() || n.is_u64()) && !matches!(n.as_u64(), Some(1..=3)))
    {
        let original = radius.take();
        *radius = json!({"type":1});
        extensions.fallback("roundness", original, radius.clone());
    }
    let id = fields.take("id")?;
    let geometry = Geometry {
        x: fields.optional("x")?.unwrap_or_default(),
        y: fields.optional("y")?.unwrap_or_default(),
        width: fields.take("width")?,
        height: fields.take("height")?,
    };
    let style = Style {
        stroke_color: fields
            .optional("strokeColor")?
            .unwrap_or_else(|| "#1e1e1e".into()),
        background_color: fields
            .optional("backgroundColor")?
            .unwrap_or_else(|| "transparent".into()),
        fill_style: fields.style("fillStyle", &mut extensions)?,
        roughness: fields.optional("roughness")?.unwrap_or(1.),
        stroke_width: fields.optional("strokeWidth")?.unwrap_or(2.),
        stroke_style: fields.style("strokeStyle", &mut extensions)?,
        roundness: fields.optional("roundness")?,
        opacity: fields
            .optional::<f64>("opacity")?
            .unwrap_or(100.)
            .clamp(0., 100.),
    };
    let metadata = Metadata {
        seed: fields.optional("seed")?.unwrap_or(1),
        version: fields.optional::<u32>("version")?.unwrap_or(1).max(1),
        version_nonce: fields.optional("versionNonce")?.unwrap_or(0),
        updated: fields.optional("updated")?.unwrap_or(0),
        created: fields.optional("created")?,
        index: fields.optional("index")?,
        last_committed_point: if matches!(kind.as_str(), "line" | "draw" | "arrow") {
            fields.optional("lastCommittedPoint")?
        } else {
            None
        },
    };
    let angle = fields.optional("angle")?.unwrap_or(0.);
    let explicit = fields.optional("boundElements")?;
    let legacy = fields.optional::<Vec<String>>("boundElementIds")?;
    let mut attributes = crate::ElementAttributes {
        extra_fields: Default::default(),
        extensions,
        is_deleted: if fields.fields.contains_key("isDeleted") {
            fields.take("isDeleted")?
        } else {
            false
        },
        locked: fields.optional("locked")?.unwrap_or(false),
        frame_id: fields.optional("frameId")?,
        link: fields.optional("link")?,
        custom_data: fields.optional("customData")?,
        bound_elements: ReverseBindings::Explicit(explicit.or_else(|| {
            legacy.map(|ids| {
                ids.into_iter()
                    .map(|id| BoundElement {
                        id,
                        kind: BoundElementKind::Arrow,
                    })
                    .collect()
            })
        })),
    };
    let group_ids = fields.optional("groupIds")?.unwrap_or_default();
    let kind = match kind.as_str() {
        "rectangle" => ElementKind::Rectangle,
        "ellipse" => {
            if fields.optional::<Value>("arc")?.is_some() {
                return Err(Error::unsupported(fields.path("arc"), "ellipse arc"));
            }
            ElementKind::Ellipse
        }
        "diamond" => ElementKind::Diamond,
        "selection" => ElementKind::Selection,
        "stickynote" => ElementKind::StickyNote {
            base_height: fields
                .optional("baseHeight")?
                .or_else(|| fields.fields.get("maxHeight").and_then(Value::as_f64))
                .unwrap_or(geometry.height.abs()),
            empty_font: fields.optional("noteEmptyFont")?,
        },
        "frame" => ElementKind::Frame {
            name: fields.optional("name")?,
        },
        "magicframe" => ElementKind::MagicFrame {
            name: fields.optional("name")?,
        },
        "iframe" => ElementKind::Iframe,
        "embeddable" => ElementKind::Embeddable,
        "image" => ElementKind::Image(crate::Image {
            file_id: fields.optional("fileId")?,
            status: fields
                .optional("status")?
                .unwrap_or(crate::ImageStatus::Pending),
            scale: fields.optional("scale")?.unwrap_or([1., 1.]),
            crop: fields.optional("crop")?,
        }),
        "freedraw" => {
            let pressures: Vec<f64> = fields.optional("pressures")?.unwrap_or_default();
            ElementKind::FreeDraw(crate::FreeDraw {
                points: fields.take("points")?,
                simulate_pressure: fields
                    .optional("simulatePressure")?
                    .unwrap_or(pressures.is_empty()),
                pressures,
                stroke_options: fields
                    .optional("strokeOptions")?
                    .unwrap_or(crate::StrokeOptions {
                        variability: crate::StrokeVariability::Variable,
                        streamline: 0.5,
                    }),
            })
        }
        "text" => {
            let original = fields.optional::<String>("originalText")?;
            let text = fields
                .optional::<String>("text")?
                .or_else(|| original.clone())
                .ok_or_else(|| {
                    Error::invalid(fields.path("text"), "missing text and originalText")
                })?;
            let original = original
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| text.clone());
            let container_id: Option<String> = fields.optional("containerId")?;
            let legacy = fields.optional::<String>("font")?;
            let (size, family) = legacy
                .as_deref()
                .map(crate::restore::legacy_font)
                .unwrap_or_default();
            let font_family =
                crate::FontFamily::from_id(fields.optional("fontFamily")?.or(family).unwrap_or(5));
            let line_height = fields.optional("lineHeight")?;
            let vertical_align = fields
                .optional("verticalAlign")?
                .unwrap_or(crate::VerticalAlign::Top);
            let auto_resize = fields.optional("autoResize")?.unwrap_or(true);
            let label_position = fields.optional("labelPosition")?;
            let base_font_size = fields.optional("baseFontSize")?;
            ElementKind::Text(Text {
                wrapped_text: (text != original).then_some(text),
                text: original,
                font_family,
                font_size: fields.optional("fontSize")?.or(size).unwrap_or(20.),
                align: fields
                    .optional("textAlign")?
                    .unwrap_or(crate::TextAlign::Left),
                vertical_align,
                label_position,
                container_id,
                options: crate::TextOptions {
                    auto_resize,
                    base_font_size,
                    fixed_font_size: fields
                        .optional::<bool>("noteFixedFontSize")?
                        .unwrap_or(false),
                    line_height: line_height.filter(|v| *v != font_family.line_height()),
                },
            })
        }
        "line" | "draw" | "arrow" => {
            let points = fields
                .optional("points")?
                .unwrap_or_else(|| vec![[0., 0.], [geometry.width, geometry.height]]);
            let start_binding = fields.optional("startBinding")?;
            let end_binding = fields.optional("endBinding")?;
            let mut heads = [crate::Arrowhead::None; 2];
            for (i, key) in ["startArrowhead", "endArrowhead"].into_iter().enumerate() {
                let raw = fields.optional::<String>(key)?;
                let name = match raw.as_deref() {
                    Some("dot") => Some("circle"),
                    Some("crowfoot_one") => Some("cardinality_one"),
                    Some("crowfoot_many") => Some("cardinality_many"),
                    Some("crowfoot_one_or_many") => Some("cardinality_one_or_many"),
                    value => value,
                };
                heads[i] = match name {
                    None => crate::Arrowhead::None,
                    Some(value) => serde_json::from_value(json!(value)).unwrap_or_else(|_| {
                        attributes
                            .extensions
                            .fallback(key, json!(value), Value::Null);
                        crate::Arrowhead::None
                    }),
                };
            }
            if kind == "arrow" {
                let elbowed = fields.optional::<bool>("elbowed")?.unwrap_or(false);
                // Stale routing fields on ordinary arrows are inert extensions.
                let elbow = if elbowed {
                    Some(crate::ElbowRouting {
                        fixed_segments: fields.optional("fixedSegments")?,
                        start_is_special: fields.optional("startIsSpecial")?,
                        end_is_special: fields.optional("endIsSpecial")?,
                    })
                } else {
                    None
                };
                ElementKind::Arrow {
                    points,
                    heads: crate::Arrowheads {
                        start: heads[0],
                        end: heads[1],
                    },
                    start_binding,
                    end_binding,
                    elbow,
                }
            } else {
                ElementKind::Line {
                    points,
                    properties: crate::LineProperties {
                        polygon: fields.optional::<bool>("polygon")?.unwrap_or(false),
                        heads: crate::Arrowheads {
                            start: heads[0],
                            end: heads[1],
                        },
                        start_binding,
                        end_binding,
                    },
                }
            }
        }
        _ => return Err(Error::unsupported(fields.path("type"), kind)),
    };
    attributes.extra_fields = fields.fields;
    Ok(Element {
        id,
        geometry,
        angle,
        group_ids,
        style,
        metadata,
        kind,
        attributes,
    })
}

/// Derive the reverse index in scene order, without storing a second live
/// relationship model or scanning all elements for each target.
fn reverse_bindings(scene: &Scene) -> HashMap<&str, Vec<BoundElement>> {
    let mut bindings: HashMap<&str, Vec<BoundElement>> = HashMap::new();
    for e in &scene.elements {
        if let Some(id) = e.container_id() {
            bindings.entry(id).or_default().push(BoundElement {
                id: e.id.clone(),
                kind: BoundElementKind::Text,
            });
        }
        let endpoints = match &e.kind {
            ElementKind::Arrow {
                start_binding,
                end_binding,
                ..
            } => Some((start_binding, end_binding)),
            ElementKind::Line { properties, .. } => {
                Some((&properties.start_binding, &properties.end_binding))
            }
            _ => None,
        };
        if let Some((start_binding, end_binding)) = endpoints {
            for binding in start_binding.iter().chain(end_binding) {
                let entries = bindings.entry(&binding.element_id).or_default();
                let value = BoundElement {
                    id: e.id.clone(),
                    kind: BoundElementKind::Arrow,
                };
                // Only the two endpoints of this element can add the same
                // reverse record. They are visited consecutively.
                if entries.last() != Some(&value) {
                    entries.push(value);
                }
            }
        }
    }
    bindings
}

/// Native scenes derive reverse references. Explicit imported lists must never
/// be silently replaced on edit/save. Editable imports already use Derived.
pub(crate) fn check_reverse_bindings(scene: &Scene) -> Result<(), Error> {
    if scene
        .elements
        .iter()
        .all(|e| e.attributes.bound_elements == ReverseBindings::Derived)
    {
        return Ok(());
    }
    let mut bindings = reverse_bindings(scene);
    for element in &scene.elements {
        let ReverseBindings::Explicit(explicit) = &element.attributes.bound_elements else {
            continue;
        };
        let actual = explicit.as_deref().unwrap_or_default();
        let expected = bindings.remove(element.id.as_str()).unwrap_or_default();
        if actual.len() != expected.len()
            || actual.iter().any(|v| {
                actual.iter().filter(|other| *other == v).count() != 1 || !expected.contains(v)
            })
        {
            return Err(Error::invalid(
                "boundElements",
                format!("inconsistent reverse bindings for {}", element.id),
            ));
        }
    }
    Ok(())
}

fn encode_element(element: &Element, derived_bindings: Vec<BoundElement>) -> Value {
    let geometry = &element.geometry;
    let style = &element.style;
    let metadata = &element.metadata;
    let mut value = json!({
        "id": element.id,
        "x": geometry.x, "y": geometry.y,
        "width": geometry.width, "height": geometry.height,
        "angle": element.angle,
        "strokeColor": style.stroke_color,
        "backgroundColor": style.background_color,
        "strokeWidth": style.stroke_width,
        "opacity": style.opacity,
        "fillStyle": style.fill_style, "strokeStyle": style.stroke_style, "roughness": style.roughness,
        "roundness": style.roundness,
        "seed": metadata.seed,
        "version": metadata.version,
        "versionNonce": metadata.version_nonce,
        "updated": metadata.updated,
        "created": metadata.created,
        "index": metadata.index,
        "isDeleted": element.attributes.is_deleted, "locked": element.attributes.locked,
        "groupIds": element.group_ids,
        "boundElements": match &element.attributes.bound_elements {
            ReverseBindings::Derived => json!(derived_bindings),
            ReverseBindings::Explicit(bindings) => json!(bindings),
        },
        "frameId": element.attributes.frame_id, "link": element.attributes.link,
    });
    if let Some(data) = &element.attributes.custom_data {
        value["customData"] = json!(data);
    }
    value["type"] = json!(match element.kind {
        ElementKind::Rectangle => "rectangle",
        ElementKind::Ellipse => "ellipse",
        ElementKind::Diamond => "diamond",
        ElementKind::Selection => "selection",
        ElementKind::StickyNote { .. } => "stickynote",
        ElementKind::Image(_) => "image",
        ElementKind::FreeDraw(_) => "freedraw",
        ElementKind::Frame { .. } => "frame",
        ElementKind::MagicFrame { .. } => "magicframe",
        ElementKind::Iframe => "iframe",
        ElementKind::Embeddable => "embeddable",
        ElementKind::Text(_) => "text",
        ElementKind::Line { .. } => "line",
        ElementKind::Arrow { .. } => "arrow",
    });
    match &element.kind {
        ElementKind::StickyNote {
            base_height,
            empty_font,
        } => {
            value["baseHeight"] = json!(base_height);
            if let Some(font) = empty_font {
                value["noteEmptyFont"] = json!(font);
            }
        }
        ElementKind::Frame { name } | ElementKind::MagicFrame { name } => {
            value["name"] = json!(name);
        }
        ElementKind::Image(image) => {
            value.as_object_mut().unwrap().extend(
                serde_json::to_value(image)
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .clone(),
            );
        }
        ElementKind::FreeDraw(stroke) => {
            value.as_object_mut().unwrap().extend(
                serde_json::to_value(stroke)
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .clone(),
            );
        }
        ElementKind::Text(text) => {
            value["text"] = json!(text.displayed());
            value["originalText"] = json!(text.text);
            value["fontFamily"] = json!(text.font_family.id());
            value["fontSize"] = json!(text.font_size);
            value["lineHeight"] = json!(text.line_height());
            value["baseFontSize"] = json!(text.options.base_font_size);
            if text.options.fixed_font_size {
                value["noteFixedFontSize"] = json!(true);
            }
            value["textAlign"] = json!(text.align);
            value["verticalAlign"] = json!(text.vertical_align);
            value["labelPosition"] = json!(text.label_position);
            value["autoResize"] = json!(text.options.auto_resize);
            value["containerId"] = json!(text.container_id);
        }
        ElementKind::Line { points, .. } | ElementKind::Arrow { points, .. } => {
            value["points"] = json!(points);
            value["lastCommittedPoint"] = json!(metadata.last_committed_point);
            value["startBinding"] = Value::Null;
            value["endBinding"] = Value::Null;
            value["startArrowhead"] = Value::Null;
            value["endArrowhead"] = Value::Null;
            if let ElementKind::Line { properties, .. } = &element.kind {
                value["polygon"] = json!(properties.polygon);
                value["startBinding"] = json!(properties.start_binding);
                value["endBinding"] = json!(properties.end_binding);
                value["startArrowhead"] = json!(
                    (properties.heads.start != crate::Arrowhead::None)
                        .then_some(properties.heads.start)
                );
                value["endArrowhead"] = json!(
                    (properties.heads.end != crate::Arrowhead::None)
                        .then_some(properties.heads.end)
                );
            }
            if let ElementKind::Arrow {
                heads,
                start_binding,
                end_binding,
                elbow,
                ..
            } = &element.kind
            {
                value["startBinding"] = json!(start_binding);
                value["endBinding"] = json!(end_binding);
                value["startArrowhead"] =
                    json!((heads.start != crate::Arrowhead::None).then_some(heads.start));
                value["endArrowhead"] =
                    json!((heads.end != crate::Arrowhead::None).then_some(heads.end));
                value["elbowed"] = json!(elbow.is_some());
                if let Some(elbow) = elbow {
                    value["fixedSegments"] = json!(elbow.fixed_segments);
                    value["startIsSpecial"] = json!(elbow.start_is_special);
                    value["endIsSpecial"] = json!(elbow.end_is_special);
                }
            }
        }
        _ => {}
    }
    element.attributes.extensions.write(&mut value);
    for (key, extra) in &element.attributes.extra_fields {
        value
            .as_object_mut()
            .unwrap()
            .entry(key.clone())
            .or_insert_with(|| extra.clone());
    }
    value
}

struct Fields {
    fields: Map<String, Value>,
    location: String,
}

impl Fields {
    fn new(value: Value, location: &str) -> Result<Self, Error> {
        match value {
            Value::Object(fields) => Ok(Self {
                fields,
                location: location.into(),
            }),
            _ => Err(Error::invalid(location, "expected object")),
        }
    }

    fn path(&self, key: &str) -> String {
        format!("{}.{key}", self.location)
    }

    fn take<T: DeserializeOwned>(&mut self, key: &str) -> Result<T, Error> {
        let value = self
            .fields
            .remove(key)
            .ok_or_else(|| Error::invalid(self.path(key), "missing field"))?;
        serde_json::from_value(value)
            .map_err(|error| Error::invalid(self.path(key), error.to_string()))
    }

    fn optional<T: DeserializeOwned>(&mut self, key: &str) -> Result<Option<T>, Error> {
        if self.fields.contains_key(key) {
            self.take(key)
        } else {
            Ok(None)
        }
    }

    fn style<T: DeserializeOwned + Default + serde::Serialize>(
        &mut self,
        key: &'static str,
        extensions: &mut crate::ElementExtensions,
    ) -> Result<T, Error> {
        let Some(raw) = self.fields.remove(key).filter(|v| !v.is_null()) else {
            return Ok(T::default());
        };
        if !raw.is_string() {
            return Err(Error::invalid(self.path(key), "expected style name"));
        }
        Ok(serde_json::from_value(raw.clone()).unwrap_or_else(|_| {
            let fallback = T::default();
            extensions.fallback(key, raw, json!(fallback));
            fallback
        }))
    }
}

struct BoundedOutput {
    bytes: Vec<u8>,
    maximum: usize,
    exceeded: bool,
}

impl Write for BoundedOutput {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.maximum.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(std::io::Error::other("drawing output limit"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
