//! Excalidraw container v2: pinned full element model and native subset I/O.
//!
//! Explicitly consume every element field. Unknown fields are an unsupported feature,
//! not data that may silently disappear when the scene is saved again.
use std::{
    collections::{HashMap, HashSet},
    io::Write,
};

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
    let value = crate::json::parse(bytes)?;
    if value.get("type").and_then(Value::as_str) == Some("excalidraw") {
        return decode_value(value, limits);
    }
    let mut clipboard = Fields::new(value, "$")?;
    let kind: String = clipboard.take("type")?;
    if kind != "excalidraw/clipboard" {
        return Err(Error::unsupported("$.type", kind));
    }
    let mut elements: Vec<Value> = clipboard.take("elements")?;
    if elements.len() > limits.elements {
        return Err(Error::limit("elements", limits.elements));
    }
    let files: Map<String, Value> = clipboard.optional("files")?.unwrap_or_default();
    clipboard.finish()?;
    // Official copies may retain references to elements outside the selection.
    // Detach only those references; internal relationship errors still fail.
    let ids: HashSet<String> = elements
        .iter()
        .filter_map(|e| e.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    for element in &mut elements {
        for field in ["frameId", "containerId"] {
            if element
                .get(field)
                .and_then(Value::as_str)
                .is_some_and(|id| !ids.contains(id))
            {
                element[field] = Value::Null;
                if field == "containerId" {
                    element["verticalAlign"] = json!("top");
                    element["labelPosition"] = Value::Null;
                    // Preserve the visible line breaks of a detached label.
                    if let Some(text) = element.get("text").cloned() {
                        element["originalText"] = text;
                    }
                }
            }
        }
        for field in ["startBinding", "endBinding"] {
            if element
                .get(field)
                .and_then(|b| b.get("elementId"))
                .and_then(Value::as_str)
                .is_some_and(|id| !ids.contains(id))
            {
                element[field] = Value::Null;
            }
        }
        if let Some(bound) = element
            .get_mut("boundElements")
            .and_then(Value::as_array_mut)
        {
            bound.retain(|b| {
                b.get("id")
                    .and_then(Value::as_str)
                    .is_none_or(|id| ids.contains(id))
            });
        }
    }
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
pub(crate) fn decode_value(value: Value, limits: Limits) -> Result<Scene, Error> {
    into_editable_scene(decode_model_value(value, limits)?, limits)
}

/// The file container keeps the original bytes. Repair only derived arrow
/// records on import, after parsing has checked the shape of `boundElements`.
pub(crate) fn decode_file_value(value: Value, limits: Limits) -> Result<Scene, Error> {
    let mut scene = decode_model_value(value, limits)?;
    rebuild_arrow_reverse_bindings(&mut scene);
    into_editable_scene(scene, limits)
}

fn into_editable_scene(mut scene: Scene, limits: Limits) -> Result<Scene, Error> {
    check_references(&scene)?;
    for element in &mut scene.elements {
        // A standalone label cannot auto-fit to a sticky note. A fixed base
        // size equal to its displayed size is redundant, not a layout feature.
        if let ElementKind::Text(text) = &mut element.kind
            && text.container_id.is_none()
            && text.options.fixed_font_size
            && text.options.base_font_size == Some(text.font_size)
        {
            text.options.base_font_size = None;
            text.options.fixed_font_size = false;
        }
    }
    validate(&scene, limits)?;
    for element in &mut scene.elements {
        element.attributes.bound_elements = ReverseBindings::Derived;
    }
    // This official default carries no editor state.
    scene.extra_app_state.remove("lockedMultiSelections");
    Ok(scene)
}

fn decode_model_value(value: Value, limits: Limits) -> Result<Scene, Error> {
    let mut file = Fields::new(value, "$")?;
    let file_type: String = file.take("type")?;
    if file_type != "excalidraw" {
        return Err(Error::unsupported("$.type", file_type));
    }
    let version: u32 = file.take("version")?;
    if version != CONTAINER_VERSION {
        return Err(Error::unsupported(
            "$.version",
            format!("container version {version}"),
        ));
    }
    let source = file.take("source")?;
    let elements: Vec<Value> = file.take("elements")?;
    if elements.len() > limits.elements {
        return Err(Error::limit("elements", limits.elements));
    }
    let files: Map<String, Value> = file.take("files")?;
    let mut app = Fields::new(file.take("appState")?, "appState")?;
    let settings = SceneSettings {
        background_color: app.take("viewBackgroundColor")?,
        grid_size: app.optional("gridSize")?,
        grid_step: app.optional("gridStep")?,
        grid_mode_enabled: app.optional("gridModeEnabled")?,
    };
    let extra_app_state = app.fields;
    file.finish()?;
    let scene = Scene {
        source,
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
    Ok(json!({
        "type": "excalidraw",
        "version": CONTAINER_VERSION,
        "source": scene.source,
        "elements": scene.elements.iter().map(|e| {
            encode_element(e, bindings.remove(e.id.as_str()).unwrap_or_default())
        }).collect::<Vec<_>>(),
        "appState": app,
        "files": scene.files,
    }))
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
    let id = fields.take("id")?;
    let geometry = Geometry {
        x: fields.take("x")?,
        y: fields.take("y")?,
        width: fields.take("width")?,
        height: fields.take("height")?,
    };
    let style = Style {
        stroke_color: fields.take("strokeColor")?,
        background_color: fields.take("backgroundColor")?,
        fill_style: fields.take("fillStyle")?,
        roughness: fields.take("roughness")?,
        stroke_width: fields.take("strokeWidth")?,
        stroke_style: fields.take("strokeStyle")?,
        roundness: fields.take("roundness")?,
        opacity: fields.take("opacity")?,
    };
    let metadata = Metadata {
        seed: fields.take("seed")?,
        version: fields.take("version")?,
        version_nonce: fields.take("versionNonce")?,
        updated: fields.take("updated")?,
        created: fields.optional("created")?,
        index: fields.optional("index")?,
        last_committed_point: if matches!(kind.as_str(), "line" | "arrow") {
            fields.optional("lastCommittedPoint")?
        } else {
            None
        },
    };
    let angle = fields.take("angle")?;
    let attributes = crate::ElementAttributes {
        is_deleted: fields.take("isDeleted")?,
        locked: fields.take("locked")?,
        frame_id: fields.optional("frameId")?,
        link: fields.optional("link")?,
        custom_data: fields.optional("customData")?,
        bound_elements: ReverseBindings::Explicit(fields.optional("boundElements")?),
    };
    let group_ids = fields.take("groupIds")?;
    let kind = match kind.as_str() {
        "rectangle" => ElementKind::Rectangle,
        "ellipse" => {
            // Current web exports include `arc: null` on ordinary ellipses.
            // A real arc must not silently turn into a full ellipse.
            if fields.optional::<Value>("arc")?.is_some() {
                return Err(Error::unsupported(fields.path("arc"), "ellipse arc"));
            }
            ElementKind::Ellipse
        }
        "diamond" => ElementKind::Diamond,
        "selection" => ElementKind::Selection,
        "stickynote" => ElementKind::StickyNote {
            base_height: fields.take("baseHeight")?,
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
            status: fields.take("status")?,
            scale: fields.take("scale")?,
            crop: fields.optional("crop")?,
        }),
        "freedraw" => ElementKind::FreeDraw(crate::FreeDraw {
            points: fields.take("points")?,
            pressures: fields.take("pressures")?,
            simulate_pressure: fields.take("simulatePressure")?,
            stroke_options: fields
                .optional("strokeOptions")?
                .unwrap_or(crate::StrokeOptions {
                    variability: crate::StrokeVariability::Variable,
                    streamline: 0.5,
                }),
        }),
        "text" => {
            let text: String = fields.take("text")?;
            let original: String = fields.take("originalText")?;
            let container_id: Option<String> = fields.optional("containerId")?;
            let font_family = crate::FontFamily::from_id(fields.take("fontFamily")?);
            let line_height: f64 = fields.take("lineHeight")?;
            let vertical_align = fields.take("verticalAlign")?;
            let auto_resize = fields.take("autoResize")?;
            let label_position = fields.optional("labelPosition")?;
            let base_font_size = fields.optional("baseFontSize")?;
            ElementKind::Text(Text {
                wrapped_text: (text != original).then_some(text),
                text: original,
                font_family,
                font_size: fields.take("fontSize")?,
                align: fields.take("textAlign")?,
                vertical_align,
                label_position,
                container_id,
                options: crate::TextOptions {
                    auto_resize,
                    base_font_size,
                    fixed_font_size: fields
                        .optional::<bool>("noteFixedFontSize")?
                        .unwrap_or(false),
                    line_height: (line_height != font_family.line_height()).then_some(line_height),
                },
            })
        }
        "line" | "arrow" => {
            let points: Vec<[f64; 2]> = fields.take("points")?;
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
                    Some(value) => serde_json::from_value(json!(value))
                        .map_err(|_| Error::unsupported(fields.path(key), "arrowhead type"))?,
                };
            }
            if kind == "arrow" {
                let elbowed = fields.optional::<bool>("elbowed")?.unwrap_or(false);
                let fixed_segments =
                    fields.optional::<Vec<crate::FixedSegment>>("fixedSegments")?;
                let start_is_special = fields.optional::<bool>("startIsSpecial")?;
                let end_is_special = fields.optional::<bool>("endIsSpecial")?;
                if !elbowed
                    && (fixed_segments.is_some()
                        || start_is_special.is_some()
                        || end_is_special.is_some())
                {
                    return Err(Error::invalid(
                        fields.path("elbowed"),
                        "routing data requires an elbow arrow",
                    ));
                }
                ElementKind::Arrow {
                    points,
                    heads: crate::Arrowheads {
                        start: heads[0],
                        end: heads[1],
                    },
                    start_binding,
                    end_binding,
                    elbow: elbowed.then_some(crate::ElbowRouting {
                        fixed_segments,
                        start_is_special,
                        end_is_special,
                    }),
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
    fields.finish()?;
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
                if !entries.contains(&value) {
                    entries.push(value);
                }
            }
        }
    }
    bindings
}

fn rebuild_arrow_reverse_bindings(scene: &mut Scene) {
    let mut bindings = reverse_bindings(scene);
    let derived: Vec<_> = scene
        .elements
        .iter()
        .map(|element| bindings.remove(element.id.as_str()).unwrap_or_default())
        .collect();
    for (element, derived) in scene.elements.iter_mut().zip(derived) {
        let ReverseBindings::Explicit(explicit) = &mut element.attributes.bound_elements else {
            continue;
        };
        // Leave supplied text references alone: the normal validation still
        // rejects missing or inconsistent label relationships.
        let explicit = explicit.get_or_insert_with(Vec::new);
        explicit.retain(|reference| reference.kind != BoundElementKind::Arrow);
        explicit.extend(
            derived
                .into_iter()
                .filter(|reference| reference.kind == BoundElementKind::Arrow),
        );
    }
}

/// Native scenes derive reverse references. Explicit imported lists must never
/// be silently replaced on edit/save; imports also check absent/null lists.
pub(crate) fn check_reverse_bindings(scene: &Scene) -> Result<(), Error> {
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
    value
}

/// Check dangling references before reporting bindings
/// as unsupported. A caller can distinguish broken files from future features.
fn check_references(scene: &Scene) -> Result<(), Error> {
    let ids: HashSet<_> = scene.elements.iter().map(|e| e.id.as_str()).collect();
    for (index, element) in scene.elements.iter().enumerate() {
        let check = |id: &str, field: &str| {
            let path = format!("elements[{index}].{field}");
            if !ids.contains(id) {
                return Err(Error::invalid(
                    path,
                    format!("missing referenced element {id:?}"),
                ));
            }
            Ok(())
        };
        for (field, id) in [
            ("frameId", element.attributes.frame_id.as_deref()),
            ("containerId", element.container_id()),
        ] {
            if let Some(id) = id {
                check(id, field)?;
            }
        }
        let bindings = match &element.kind {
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
        if let Some((start, end)) = bindings {
            for (field, binding) in [("startBinding", start), ("endBinding", end)] {
                if let Some(binding) = binding {
                    check(&binding.element_id, &format!("{field}.elementId"))?;
                }
            }
        }
        if let ReverseBindings::Explicit(bound) = &element.attributes.bound_elements {
            for (binding, reference) in bound.iter().flatten().enumerate() {
                check(&reference.id, &format!("boundElements[{binding}].id"))?;
            }
        }
    }
    Ok(())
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

    fn finish(self) -> Result<(), Error> {
        if let Some(key) = self.fields.keys().next() {
            return Err(Error::unsupported(
                self.path(key),
                "unrecognized field; refusing lossy import",
            ));
        }
        Ok(())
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
