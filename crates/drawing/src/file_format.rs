//! File containers are independent of the editable scene and its undo history.
//! Markdown is patched by byte ranges, never reserialized as an entire note.
use std::{collections::HashMap, ops::Range, path::Path, sync::Arc};

use serde_json::{Map, Value};

use crate::{ElementKind, Error, Limits, Scene, excalidraw};

// Bound expansion of untrusted LZ-String independently of ordinary JSON I/O.
const MAX_EXPANDED_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Container {
    #[default]
    Json,
    /// Original JSON document, shared with the disk baseline. Like Markdown,
    /// it retains deletion records outside the editable element list.
    JsonSource(Arc<Vec<u8>>),
    /// Complete original note, also retained when the source is deleted.
    Obsidian(Arc<Vec<u8>>),
}

impl Container {
    /// Use the same allocation for the source template and the disk baseline.
    /// Call after successful decoding or encoding, not for unvalidated input.
    pub fn from_source(path: &Path, source: Arc<Vec<u8>>) -> Self {
        if is_markdown(path) {
            Self::Obsidian(source)
        } else {
            Self::JsonSource(source)
        }
    }

    fn scene_json(&self, limits: Limits) -> Result<Value, Error> {
        match self {
            Self::Json => Ok(serde_json::json!({"elements": []})),
            Self::JsonSource(source) | Self::Obsidian(source) => {
                if source.len() > limits.file_bytes {
                    return Err(Error::limit("file bytes", limits.file_bytes));
                }
                if matches!(self, Self::JsonSource(_)) {
                    Ok(crate::json::parse(source)?)
                } else {
                    let source = std::str::from_utf8(source)
                        .map_err(|_| Error::invalid("Markdown", "expected UTF-8"))?;
                    Parts::parse(source)?.scene_json(source, limits)
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct Loaded {
    pub scene: Scene,
    pub container: Container,
}

pub fn is_markdown(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".excalidraw.md"))
}

pub fn is_drawing(path: &Path) -> bool {
    is_markdown(path)
        || path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("excalidraw"))
}

pub fn decode(path: &Path, bytes: &[u8], limits: Limits) -> Result<Loaded, Error> {
    if bytes.len() > limits.file_bytes {
        return Err(Error::limit("file bytes", limits.file_bytes));
    }
    decode_shared(path, Arc::new(bytes.to_vec()), limits)
}

/// File hosts keep these same bytes for optimistic conflict checks.
pub fn decode_shared(path: &Path, bytes: Arc<Vec<u8>>, limits: Limits) -> Result<Loaded, Error> {
    if bytes.len() > limits.file_bytes {
        return Err(Error::limit("file bytes", limits.file_bytes));
    }
    let container = Container::from_source(path, bytes.clone());
    let mut value = container.scene_json(limits)?;
    // Both containers carry the same scene records. Separate tombstones before
    // capability checks, but retain their exact source in the document baseline.
    let deleted = take_deleted_elements(&mut value, limits)?;
    if !is_markdown(path) {
        return Ok(Loaded {
            scene: excalidraw::decode_value(value, limits)?,
            container,
        });
    }
    let source =
        std::str::from_utf8(&bytes).map_err(|_| Error::invalid("Markdown", "expected UTF-8"))?;
    let parts = Parts::parse(source)?;
    // The original container retains these settings for saving. They describe
    // Obsidian's editor, not the elements that our scene decoder validates.
    take_editor_state(&mut value);
    let texts = parts.texts(source)?;
    let elements = value
        .get_mut("elements")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| Error::invalid("elements", "expected array"))?;
    let mut used = deleted
        .iter()
        .filter(|(_, e)| {
            e["type"] == "text" && e["id"].as_str().is_some_and(|id| texts.contains_key(id))
        })
        .count();
    for element in elements {
        take_element_extensions(element);
        if element["type"] != "text" {
            continue;
        }
        let id = element["id"].as_str().unwrap_or_default().to_owned();
        let object = element.as_object_mut().unwrap();
        let raw = object.remove("rawText");
        let raw = match raw {
            Some(Value::String(s)) => Some(s),
            None => None,
            _ => return Err(Error::invalid("rawText", "expected string")),
        };
        let text = texts.get(id.as_str()).copied().or(raw.as_deref());
        if texts.contains_key(id.as_str()) {
            used += 1;
        }
        if let Some(text) = text {
            // These are label sources, not Obsidian commands or element links.
            let text = text.replace("\r\n", "\n");
            if object.get("originalText").and_then(Value::as_str) != Some(text.as_str()) {
                // Never keep a stale soft-wrap projection of externally edited text.
                object.insert("text".into(), Value::String(text.clone()));
                object.insert("originalText".into(), Value::String(text));
            }
        }
    }
    if used != texts.len() {
        return Err(Error::invalid(
            "Text Elements",
            "orphan or non-text block reference",
        ));
    }
    let scene = excalidraw::decode_value(value, limits)?;
    Ok(Loaded { scene, container })
}

/// The target extension selects the output format; the source container supplies
/// the note body, not the destination file of a Save As operation.
pub fn encode(
    path: &Path,
    scene: &Scene,
    container: &Container,
    limits: Limits,
) -> Result<Vec<u8>, Error> {
    let mut original = container.scene_json(limits)?;
    let baseline = original.get("elements").cloned().unwrap_or(Value::Null);
    take_deleted_elements(&mut original, limits)?;
    if !is_markdown(path) {
        let mut value = excalidraw::encode_value(scene, limits)?;
        merge_saved_elements(&mut value, &baseline, &HashMap::new(), limits)?;
        return excalidraw::encode_json(&value, limits);
    }
    crate::validate(scene, limits)?;
    const EMPTY: &str = "---\nexcalidraw-plugin: raw\n---\n\n# Excalidraw Data\n\n## Text Elements\n\n%%\n## Drawing\n```json\n{}\n```\n%%\n";
    let source = match container {
        Container::Json | Container::JsonSource(_) => EMPTY,
        Container::Obsidian(source) => {
            std::str::from_utf8(source).map_err(|_| Error::invalid("Markdown", "expected UTF-8"))?
        }
    };
    if source.len() > limits.file_bytes {
        return Err(Error::limit("file bytes", limits.file_bytes));
    }
    let parts = Parts::parse(source)?;
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    // Obsidian's text index requires eight-character block IDs. Remap only on
    // export, deterministically, so the live scene and undo IDs remain stable.
    let mut scene = scene.clone();
    let mut occupied: std::collections::HashSet<String> =
        scene.elements.iter().map(|e| e.id.clone()).collect();
    let mut remap = HashMap::new();
    for element in &scene.elements {
        if matches!(element.kind, ElementKind::Text(_)) && !block_id(&element.id) {
            let mut hash = 2166136261u32;
            for b in element.id.bytes() {
                hash = (hash ^ u32::from(b)).wrapping_mul(16777619);
            }
            loop {
                let id = format!("{hash:08x}");
                if occupied.insert(id.clone()) {
                    remap.insert(element.id.clone(), id);
                    break;
                }
                hash = hash.wrapping_add(1);
            }
        }
    }
    let replace = |id: &mut String| {
        if let Some(new) = remap.get(id) {
            *id = new.clone();
        }
    };
    let mut index = String::new();
    let mut json_only = std::collections::HashSet::new();
    for element in &mut scene.elements {
        replace(&mut element.id);
        element.attributes.extensions.remap_ids(replace);
        match &mut element.kind {
            ElementKind::Text(text) => {
                if let Some(id) = &mut text.container_id {
                    replace(id);
                }
                // Drawing JSON already contains the complete label. Omit the
                // index copy when Obsidian could mistake it for structure.
                if !can_index_text(&text.text, index.is_empty()) {
                    json_only.insert(element.id.clone());
                    continue;
                }
                index.push_str(&text.text.replace('\n', newline));
                index.push_str(&format!(" ^{}{newline}{newline}", element.id));
            }
            ElementKind::Arrow {
                start_binding,
                end_binding,
                ..
            } => {
                for binding in start_binding.iter_mut().chain(end_binding) {
                    replace(&mut binding.element_id);
                }
            }
            _ => {}
        }
    }
    // Check only the projection that can lose information (separator newlines
    // in the text index), rather than compressing and decoding the entire file.
    let indexed = Parts::indexed_texts(&index)?;
    for element in &scene.elements {
        if let ElementKind::Text(text) = &element.kind
            && !json_only.contains(&element.id)
            && indexed
                .get(element.id.as_str())
                .map(|s| s.replace("\r\n", "\n"))
                .as_deref()
                != Some(text.text.as_str())
        {
            return Err(Error::unsupported(
                "Text Elements",
                "text cannot round-trip through the Markdown index",
            ));
        }
    }
    let mut value = excalidraw::encode_value(&scene, limits)?;
    // Restore only known plugin extensions on the same element ID and type.
    // Frame colors must not be transferred to a different element kind.
    // rawText is a text projection, never stale metadata.
    let mut extensions = HashMap::new();
    if let Some(elements) = original.get_mut("elements").and_then(Value::as_array_mut) {
        for element in elements {
            let mut id = element["id"].as_str().unwrap_or_default().to_owned();
            replace(&mut id);
            let raw_text = element.get("rawText").is_some();
            let extra = take_element_extensions(element);
            extensions.insert(id, (element["type"].as_str(), extra, raw_text));
        }
    }
    for element in value["elements"].as_array_mut().unwrap() {
        if let Some((source_type, extra, raw_text)) =
            extensions.remove(element["id"].as_str().unwrap_or_default())
            && source_type == element["type"].as_str()
        {
            if raw_text
                && element["type"] == "text"
                && !json_only.contains(element["id"].as_str().unwrap_or_default())
            {
                element["rawText"] = element["originalText"].clone();
            }
            element.as_object_mut().unwrap().extend(extra);
        }
    }
    merge_saved_elements(&mut value, &baseline, &remap, limits)?;
    let editor_state = take_editor_state(&mut original);
    value["appState"]
        .as_object_mut()
        .expect("scene encoder emits appState")
        .extend(editor_state);
    let json = String::from_utf8(excalidraw::encode_json(&value, limits)?)
        .expect("JSON encoder emits UTF-8");
    let drawing = if parts.compressed {
        if json.len() > MAX_EXPANDED_BYTES {
            return Err(Error::limit("decompressed bytes", MAX_EXPANDED_BYTES));
        }
        let compressed = lz_str::compress_to_base64(&json);
        let chunks: Vec<_> = compressed
            .as_bytes()
            .chunks(256)
            .map(|chunk| std::str::from_utf8(chunk).unwrap())
            .collect();
        format!("{}{newline}", chunks.join(&format!("{newline}{newline}")))
    } else {
        json.replace('\n', newline)
    };
    let mut replacements = vec![(parts.drawing.clone(), drawing)];
    if let Some(range) = parts.text {
        // Upstream starts the first text immediately after the heading's
        // newline. An extra blank line becomes part of that text in Obsidian.
        replacements.push((range, index));
    } else {
        replacements.push((
            parts.text_insertion..parts.text_insertion,
            format!("## Text Elements{newline}{index}"),
        ));
    }
    replacements.sort_by_key(|(range, _)| range.start);
    let size = source.len() - replacements.iter().map(|(r, _)| r.len()).sum::<usize>()
        + replacements.iter().map(|(_, s)| s.len()).sum::<usize>();
    if size > limits.file_bytes {
        return Err(Error::limit("file bytes", limits.file_bytes));
    }
    let mut result = String::with_capacity(size);
    let mut position = 0;
    for (range, replacement) in replacements {
        result.push_str(&source[position..range.start]);
        result.push_str(&replacement);
        position = range.end;
    }
    result.push_str(&source[position..]);
    Ok(result.into_bytes())
}

/// Shared document save semantics, independent of the destination container.
/// Absence is not a deletion during upstream reconciliation: emit tombstones,
/// and publish undo/restoration with a version newer than the saved record.
fn merge_saved_elements(
    value: &mut Value,
    baseline: &Value,
    remap: &HashMap<String, String>,
    limits: Limits,
) -> Result<(), Error> {
    let elements = value["elements"].as_array_mut().unwrap();
    let live: HashMap<_, _> = elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e["id"].as_str().unwrap().to_owned(), i))
        .collect();
    let mut tombstones = Vec::new();
    for (position, old) in baseline.as_array().into_iter().flatten().enumerate() {
        if old["type"] == "selection" && old["isDeleted"] != true {
            continue;
        }
        let id = old["id"].as_str().unwrap();
        let id = remap.get(id).map_or(id, String::as_str);
        if let Some(&i) = live.get(id) {
            let element = &mut elements[i];
            if old["isDeleted"] == true || old["version"].as_u64() > element["version"].as_u64() {
                let mut before = old.clone();
                let mut after = element.clone();
                for key in ["version", "versionNonce", "updated", "index"] {
                    before.as_object_mut().unwrap().remove(key);
                    after.as_object_mut().unwrap().remove(key);
                }
                if before == after {
                    for key in ["version", "versionNonce", "updated"] {
                        element[key] = old[key].clone();
                    }
                } else {
                    advance_saved_version(element, old)?;
                }
            }
        } else {
            let mut tombstone = old.clone();
            excalidraw::strip_legacy_sticky_markdown(&mut tombstone);
            if old["isDeleted"] != true {
                tombstone["isDeleted"] = true.into();
                advance_saved_version(&mut tombstone, old)?;
            }
            tombstones.push((position, tombstone));
        }
    }
    if elements.len().saturating_add(tombstones.len()) > limits.elements {
        return Err(Error::limit("elements", limits.elements));
    }
    for (position, element) in tombstones {
        elements.insert(position.min(elements.len()), element);
    }
    Ok(())
}

fn advance_saved_version(element: &mut Value, old: &Value) -> Result<(), Error> {
    let version = old["version"]
        .as_u64()
        .unwrap_or(0)
        .max(element["version"].as_u64().unwrap_or(0));
    let version = i32::try_from(version)
        .ok()
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| Error::invalid("version", "cannot advance saved element version"))?;
    element["version"] = version.into();
    element["versionNonce"] =
        (old["versionNonce"].as_u64().unwrap_or(0).wrapping_add(1) % (i32::MAX as u64 + 1)).into();
    element["updated"] = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64)
        .into();
    Ok(())
}

/// Excalidraw persists deleted elements for reconciliation. Validate identities
/// and the total budget before excluding them from native capability checks.
/// Only the exact boolean true is a tombstone; malformed flags still fail.
pub(crate) fn take_deleted_elements(
    value: &mut Value,
    limits: Limits,
) -> Result<Vec<(usize, Value)>, Error> {
    let Some(elements) = value.get_mut("elements").and_then(Value::as_array_mut) else {
        return Ok(Vec::new());
    };
    if elements.len() > limits.elements {
        return Err(Error::limit("elements", limits.elements));
    }
    let mut ids = std::collections::HashSet::new();
    for element in elements.iter() {
        if element["type"] == "selection" && element["isDeleted"] != true {
            continue;
        }
        let id = element["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| Error::invalid("elements.id", "missing or empty ID"))?;
        if !ids.insert(id) {
            return Err(Error::invalid("elements.id", "duplicate element ID"));
        }
    }
    let mut deleted = Vec::new();
    let mut position = 0;
    elements.retain(|element| {
        let keep = element["isDeleted"] != true;
        if !keep {
            deleted.push((position, element.clone()));
        }
        position += 1;
        keep
    });
    Ok(deleted)
}

/// Only frame palettes are tied to the original element type. Other plugin
/// fields live on the element and travel with it on copy and export.
fn take_element_extensions(element: &mut Value) -> Map<String, Value> {
    excalidraw::strip_legacy_sticky_markdown(element);
    let mut retained = Map::new();
    let Some(object) = element.as_object_mut() else {
        return retained;
    };
    let is_frame = object.get("type").and_then(Value::as_str) == Some("frame");
    if let Some(data) = object.get("customData").and_then(Value::as_object)
        && data.contains_key("frameColor")
        && data.iter().all(|(key, value)| match key.as_str() {
            "legacyTextWrap" => value.is_boolean(),
            "frameColor" => is_frame && is_plugin_frame_palette(value),
            _ => false,
        })
    {
        retained.insert("customData".into(), object.remove("customData").unwrap());
    }
    retained
}

fn is_plugin_frame_palette(value: &Value) -> bool {
    // Obsidian stores this palette separately from the frame's normal style.
    // Preserve its exact colors without applying them in Note.
    value.as_object().is_some_and(|palette| {
        palette.len() == 3
            && ["stroke", "fill", "nameColor"].iter().all(|&key| {
                palette
                    .get(key)
                    .and_then(Value::as_str)
                    .and_then(crate::color::parse)
                    .is_some()
            })
    })
}

/// Obsidian-only preferences round-trip through the source Markdown container.
/// Additional keys stay in Scene::extra_app_state.
///
/// Grid appearance and frame visibility are viewer preferences; actual grid
/// geometry stays in SceneSettings and frame membership stays on elements.
fn take_editor_state(value: &mut Value) -> Map<String, Value> {
    const KEYS: &[&str] = &[
        "theme",
        "currentItemStrokeColor",
        "currentItemBackgroundColor",
        "currentItemFillStyle",
        "currentItemStrokeWidth",
        "currentItemStrokeStyle",
        "currentItemRoughness",
        "currentItemOpacity",
        "currentItemFontFamily",
        "currentItemFontSize",
        "currentItemTextAlign",
        "currentItemStartArrowhead",
        "currentItemEndArrowhead",
        "currentItemArrowType",
        "currentItemFrameRole",
        "currentItemRoundness",
        "currentStrokeOptions",
        "scrollX",
        "scrollY",
        "zoom",
        "gridColor",
        "frameRendering",
        "objectsSnapModeEnabled",
        "activeTool",
        "disableContextMenu",
        "bindingPreference",
        "isBindingEnabled",
        "isMidpointSnappingEnabled",
    ];
    let mut retained = Map::new();
    if let Some(app) = value.get_mut("appState").and_then(Value::as_object_mut) {
        for &key in KEYS {
            if let Some(value) = app.remove(key) {
                retained.insert(key.into(), value);
            }
        }
    }
    retained
}

fn block_id(id: &str) -> bool {
    id.len() == 8
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn block_suffix(line: &str) -> Option<&str> {
    line.rsplit_once(" ^")
        .map(|(_, id)| id)
        .filter(|id| block_id(id))
}

fn section_boundary(line: &str) -> bool {
    matches!(
        line,
        "# Excalidraw Data"
            | "# Text Elements"
            | "## Text Elements"
            | "# Drawing"
            | "## Drawing"
            | "# Element Links"
            | "## Element Links"
            | "# Embedded files"
            | "## Embedded Files"
            | "%%"
    )
}

fn can_index_text(text: &str, first: bool) -> bool {
    !text.trim().is_empty()
        && !text.contains('\r')
        && (first || !text.starts_with('\n'))
        && !text.lines().any(|line| {
            section_boundary(line)
                || line.starts_with("```")
                || line.starts_with("~~~")
                || block_suffix(line).is_some()
        })
}

struct Parts {
    text_insertion: usize,
    drawing: Range<usize>,
    compressed: bool,
    text: Option<Range<usize>>,
}

impl Parts {
    fn scene_json(&self, source: &str, limits: Limits) -> Result<Value, Error> {
        let json = &source[self.drawing.clone()];
        if self.compressed {
            Ok(crate::json::parse(
                crate::lz::decompress(json, limits.file_bytes.min(MAX_EXPANDED_BYTES))?.as_bytes(),
            )?)
        } else {
            Ok(crate::json::parse(json.as_bytes())?)
        }
    }

    fn parse(source: &str) -> Result<Self, Error> {
        let invalid = || {
            Error::invalid(
                "Excalidraw Markdown",
                "missing, ambiguous or malformed Drawing section",
            )
        };
        let mut lines = Vec::new();
        let mut offset = 0;
        for line in source.split_inclusive('\n') {
            lines.push((
                offset,
                line.trim_end_matches(['\r', '\n']),
                offset + line.len(),
            ));
            offset += line.len();
        }
        let mut fence: Option<&str> = None;
        let mut drawing = None;
        let mut text_start = None;
        let mut text = None;
        let mut data_end = None;
        let mut index = 0;
        while index < lines.len() {
            let (start, line, end) = lines[index];
            // A text block can end on its closing fence (``` ^abcdefgh).
            // The block ID, not the Markdown fence, defines that boundary.
            if text_start.is_some() && block_suffix(line).is_some() {
                fence = None;
                index += 1;
                continue;
            }
            if let Some(marker) = fence {
                if line == marker {
                    fence = None;
                }
                index += 1;
                continue;
            }
            if line.starts_with("```") || line.starts_with("~~~") {
                fence = Some(if line.starts_with("```") {
                    "```"
                } else {
                    "~~~"
                });
                index += 1;
                continue;
            }
            if line == "# Excalidraw Data" {
                if data_end.is_some() || drawing.is_some() {
                    return Err(invalid());
                }
                data_end = Some(
                    lines
                        .get(index + 1)
                        .filter(|line| line.1.is_empty())
                        .map_or(end, |line| line.2),
                );
            }
            if section_boundary(line) && line != "# Excalidraw Data" {
                if let Some(begin) = text_start.take() {
                    text = Some(begin..start);
                }
                if matches!(line, "# Text Elements" | "## Text Elements") {
                    if text.is_some() || drawing.is_some() {
                        return Err(invalid());
                    }
                    text_start = Some(end);
                }
            }
            if matches!(
                line,
                "# Element Links" | "## Element Links" | "# Embedded files" | "## Embedded Files"
            ) {
                let mut next = index + 1;
                while next < lines.len() && lines[next].1.is_empty() {
                    next += 1;
                }
                if next < lines.len() && !lines[next].1.starts_with('#') && lines[next].1 != "%%" {
                    return Err(Error::unsupported(
                        line,
                        "Obsidian links or embedded resources",
                    ));
                }
            }
            if matches!(line, "# Drawing" | "## Drawing") {
                if drawing.is_some() {
                    return Err(invalid());
                }
                let mut opening = index + 1;
                while opening < lines.len() && lines[opening].1.is_empty() {
                    opening += 1;
                }
                let &(_, marker, content_start) = lines.get(opening).ok_or_else(invalid)?;
                let compressed = match marker {
                    "```json" => false,
                    "```compressed-json" => true,
                    _ => return Err(invalid()),
                };
                let closing = (opening + 1..lines.len())
                    .find(|&i| lines[i].1 == "```")
                    .ok_or_else(invalid)?;
                drawing = Some((start, content_start..lines[closing].0, compressed));
                index = closing;
            }
            index += 1;
        }
        let (heading, drawing, compressed) = drawing.ok_or_else(invalid)?;
        if text_start.is_some() || text.as_ref().is_some_and(|r| r.end > heading) {
            return Err(invalid());
        }
        Ok(Self {
            text_insertion: data_end.unwrap_or(heading),
            drawing,
            compressed,
            text,
        })
    }

    fn texts<'a>(&self, source: &'a str) -> Result<HashMap<&'a str, &'a str>, Error> {
        let Some(range) = &self.text else {
            return Ok(HashMap::new());
        };
        Self::indexed_texts(&source[range.clone()])
    }

    fn indexed_texts(body: &str) -> Result<HashMap<&str, &str>, Error> {
        let mut result = HashMap::new();
        let mut start = 0;
        let mut offset = 0;
        for line in body.split_inclusive('\n') {
            let content = line.trim_end_matches(['\r', '\n']);
            if let Some(id) = block_suffix(content) {
                let end = offset + content.len() - id.len() - 2;
                let text = if result.is_empty() {
                    &body[start..end]
                } else {
                    // Upstream's block marker consumes all following newlines.
                    body[start..end].trim_start_matches(['\r', '\n'])
                };
                if result.insert(id, text).is_some() {
                    return Err(Error::invalid("Text Elements", "duplicate block ID"));
                }
                start = offset + line.len();
            }
            offset += line.len();
        }
        if !body[start..].trim().is_empty() {
            return Err(Error::invalid(
                "Text Elements",
                "text without an eight-character block ID",
            ));
        }
        Ok(result)
    }
}
