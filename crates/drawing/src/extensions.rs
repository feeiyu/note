//! Data the native projection cannot express. Never overlay a typed edit
//! with a stale imported value or attach metadata to another relationship.
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};

type Fields = Map<String, Value>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ElementExtensions {
    pub(crate) nested: Fields,
    pub(crate) fallbacks: BTreeMap<&'static str, (Value, Value)>,
}

impl ElementExtensions {
    pub(crate) fn fallback(&mut self, key: &'static str, original: Value, displayed: Value) {
        self.fallbacks.insert(key, (original, displayed));
    }

    /// A user may explicitly choose the style already shown as a fallback.
    pub fn edited(&mut self, key: &str) {
        self.fallbacks.remove(key);
    }

    pub(crate) fn capture(fields: &mut Fields, kind: &str) -> Self {
        let mut result = Self::default();
        let mut object = |key: &str, known: &[&str]| {
            if let Some(value) = fields.get_mut(key) {
                let mut extra = take_extra(value, known);
                if !extra.is_empty() {
                    if matches!(key, "startBinding" | "endBinding")
                        && let Some(id) = value.get("elementId")
                    {
                        extra.insert("elementId".into(), id.clone());
                    }
                    result.nested.insert(key.into(), Value::Object(extra));
                }
            }
        };
        object("roundness", &["type", "value"]);
        match kind {
            "image" => object(
                "crop",
                &["x", "y", "width", "height", "naturalWidth", "naturalHeight"],
            ),
            "freedraw" => object("strokeOptions", &["variability", "streamline"]),
            "stickynote" => object("noteEmptyFont", &["size", "fixed"]),
            "arrow" | "line" | "draw" => {
                for key in ["startBinding", "endBinding"] {
                    object(key, &["elementId", "fixedPoint", "mode", "focus", "gap"]);
                }
            }
            _ => {}
        }
        for (key, known, identity) in [
            ("boundElements", &["id", "type"][..], &["id", "type"][..]),
            (
                "fixedSegments",
                &["index", "start", "end"][..],
                &["index"][..],
            ),
        ] {
            if key == "fixedSegments"
                && (kind != "arrow" || fields.get("elbowed") != Some(&Value::Bool(true)))
            {
                continue;
            }
            let Some(records) = fields.get_mut(key).and_then(Value::as_array_mut) else {
                continue;
            };
            let mut extras = Vec::new();
            for record in records {
                let mut extra = take_extra(record, known);
                if !extra.is_empty() {
                    for &id in identity {
                        extra.insert(id.into(), record[id].clone());
                    }
                    extras.push(Value::Object(extra));
                }
            }
            if !extras.is_empty() {
                result.nested.insert(key.into(), Value::Array(extras));
            }
        }
        result
    }

    pub(crate) fn remap_ids(&mut self, replace: impl Fn(&mut String)) {
        for (key, data) in &mut self.nested {
            match key.as_str() {
                "boundElements" => {
                    for reference in data.as_array_mut().unwrap() {
                        if let Value::String(id) = &mut reference["id"] {
                            replace(id);
                        }
                    }
                }
                "startBinding" | "endBinding" => {
                    if let Value::String(id) = &mut data["elementId"] {
                        replace(id);
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn reindex_segments(&mut self, indices: &BTreeMap<usize, usize>) {
        if let Some(records) = self
            .nested
            .get_mut("fixedSegments")
            .and_then(Value::as_array_mut)
        {
            records.retain_mut(|record| {
                let Some(old) = record["index"].as_u64() else {
                    return false;
                };
                let Some(&index) = indices.get(&(old as usize)) else {
                    return false;
                };
                record["index"] = json!(index);
                true
            });
        }
    }

    pub(crate) fn write(&self, value: &mut Value) {
        for (&key, (original, displayed)) in &self.fallbacks {
            if value.get(key) == Some(displayed) {
                value[key] = original.clone();
            }
        }
        for (key, extras) in &self.nested {
            let Some(field) = value.get_mut(key) else {
                continue;
            };
            match (field, extras) {
                (Value::Object(current), Value::Object(extra))
                    if !matches!(key.as_str(), "startBinding" | "endBinding")
                        || current.get("elementId") == extra.get("elementId") =>
                {
                    merge(current, extra)
                }
                (Value::Array(current), Value::Array(records)) => {
                    let by_identity: HashMap<_, _> = records
                        .iter()
                        .map(|record| (identity(key, record), record))
                        .collect();
                    for item in current {
                        if let Some(extra) = by_identity.get(&identity(key, item)).copied() {
                            merge(item.as_object_mut().unwrap(), extra.as_object().unwrap());
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn identity<'a>(field: &str, record: &'a Value) -> (&'a Value, &'a Value) {
    if field == "boundElements" {
        (&record["type"], &record["id"])
    } else {
        (&record["index"], &Value::Null)
    }
}

fn take_extra(value: &mut Value, known: &[&str]) -> Fields {
    let mut extra = Fields::new();
    if let Some(fields) = value.as_object_mut() {
        fields.retain(|key, value| {
            if known.contains(&key.as_str()) {
                return true;
            }
            extra.insert(key.to_owned(), value.take());
            false
        });
    }
    extra
}

fn merge(current: &mut Fields, extra: &Fields) {
    for (key, value) in extra {
        current.entry(key.clone()).or_insert_with(|| value.clone());
    }
}
