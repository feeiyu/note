//! Content history is independent of asynchronous save completion and UI gestures.
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

use crate::{Error, Limits, Scene, validate};

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub scene: Arc<Scene>,
    pub state: u64,
}

pub struct Document {
    current: Snapshot,
    saved: u64,
    next: u64,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
}

impl Document {
    pub fn new(scene: Scene) -> Self {
        Self {
            current: Snapshot {
                scene: Arc::new(scene),
                state: 0,
            },
            saved: 0,
            next: 1,
            undo: VecDeque::new(),
            redo: Vec::new(),
        }
    }

    pub fn scene(&self) -> &Scene {
        &self.current.scene
    }

    pub fn snapshot(&self) -> Snapshot {
        self.current.clone()
    }

    pub fn is_dirty(&self) -> bool {
        self.current.state != self.saved
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// A late successful save acknowledges only the snapshot it actually wrote.
    pub fn mark_saved(&mut self, snapshot: &Snapshot) {
        self.saved = snapshot.state;
    }

    /// A restored draft or a deleted disk file must remain unsaved even if empty.
    pub fn mark_dirty(&mut self) {
        self.saved = u64::MAX;
    }

    pub fn commit(&mut self, scene: Scene) -> Result<bool, Error> {
        self.commit_scene(scene, false)
    }

    /// A history restore must be reversible even when the previous scene alone
    /// exceeds the normal memory budget. The next edit applies the usual limit.
    pub fn restore(&mut self, scene: Scene) -> Result<bool, Error> {
        self.commit_scene(scene, true)
    }

    fn commit_scene(&mut self, mut scene: Scene, restore: bool) -> Result<bool, Error> {
        if scene == *self.current.scene {
            return Ok(false);
        }
        // Array order is authoritative. Mixing imported indices with new elements
        // is invalid; let Excalidraw regenerate the entire index sequence.
        let previous: HashMap<_, _> = self
            .scene()
            .elements
            .iter()
            .map(|element| (element.id.as_str(), element))
            .collect();
        for element in &mut scene.elements {
            element.metadata.index = None;
            if let Some(old) = previous.get(element.id.as_str())
                && (old.geometry != element.geometry
                    || old.kind != element.kind
                    || old.style != element.style
                    || old.attributes.extensions != element.attributes.extensions
                    || old.attributes.link != element.attributes.link
                    || old.attributes.frame_id != element.attributes.frame_id
                    || old.angle != element.angle
                    || old.group_ids != element.group_ids)
            {
                element.metadata.version = old.metadata.version.saturating_add(1);
                element.metadata.version_nonce = (self.next % i32::MAX as u64) as u32;
                element.metadata.updated = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
            }
        }
        validate(&scene, Limits::default())?;
        self.undo.push_back(self.current.clone());
        self.redo.clear();
        self.current = Snapshot {
            scene: Arc::new(scene),
            state: self.next,
        };
        self.next += 1;
        // Bounded full snapshots for scene history. No history entry per
        // pointer movement; callers commit the complete gesture exactly once.
        while self.undo.len() > 64
            || (self.undo.len() > usize::from(restore)
                && self.undo.iter().map(snapshot_size).sum::<usize>() > 32 * 1024 * 1024)
        {
            self.undo.pop_front();
        }
        Ok(true)
    }

    pub fn undo(&mut self) {
        if let Some(previous) = self.undo.pop_back() {
            self.redo
                .push(std::mem::replace(&mut self.current, previous));
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo
                .push_back(std::mem::replace(&mut self.current, next));
        }
    }
}

fn snapshot_size(snapshot: &Snapshot) -> usize {
    // Count large file/extension strings without serializing every previous
    // snapshot again whenever an edit is committed.
    fn value_bytes(value: &serde_json::Value) -> usize {
        use serde_json::Value;
        std::mem::size_of_val(value)
            + match value {
                Value::Object(fields) => field_bytes(fields),
                Value::Array(values) => values.iter().map(value_bytes).sum(),
                Value::String(text) => text.len(),
                _ => 0,
            }
    }
    fn field_bytes(fields: &serde_json::Map<String, serde_json::Value>) -> usize {
        fields.iter().map(|(k, v)| k.len() + value_bytes(v)).sum()
    }
    let scene = &snapshot.scene;
    scene.source.len()
        + field_bytes(&scene.files)
        + field_bytes(&scene.extra_fields)
        + field_bytes(&scene.extra_app_state)
        + snapshot
            .scene
            .elements
            .iter()
            .map(|element| {
                std::mem::size_of_val(element)
                    + element.id.len()
                    + element.style.stroke_color.len()
                    + element.style.background_color.len()
                    + element.metadata.index.as_ref().map_or(0, String::len)
                    + element.attributes.link.as_ref().map_or(0, String::len)
                    + field_bytes(&element.attributes.extra_fields)
                    + field_bytes(&element.attributes.extensions.nested)
                    + element
                        .attributes
                        .extensions
                        .fallbacks
                        .values()
                        .map(|(source, display)| value_bytes(source) + value_bytes(display))
                        .sum::<usize>()
                    + element
                        .attributes
                        .custom_data
                        .as_ref()
                        .map_or(0, field_bytes)
                    + element.frame_id().map_or(0, str::len)
                    + element.group_ids.iter().map(String::len).sum::<usize>()
                    + match &element.kind {
                        crate::ElementKind::Frame { name }
                        | crate::ElementKind::MagicFrame { name } => {
                            name.as_ref().map_or(0, String::len)
                        }
                        crate::ElementKind::FreeDraw(stroke) => {
                            stroke.points.len() * std::mem::size_of::<[f64; 2]>()
                                + stroke.pressures.len() * std::mem::size_of::<f64>()
                        }
                        crate::ElementKind::Text(text) => {
                            text.text.len()
                                + text.wrapped_text.as_ref().map_or(0, String::len)
                                + text.container_id.as_ref().map_or(0, String::len)
                        }
                        crate::ElementKind::Arrow {
                            points,
                            elbow,
                            start_binding,
                            end_binding,
                            ..
                        } => {
                            points.len() * std::mem::size_of::<[f64; 2]>()
                                + elbow.as_ref().map_or(0, |e| {
                                    e.fixed_segments.as_ref().map_or(0, Vec::len)
                                        * std::mem::size_of::<crate::FixedSegment>()
                                })
                                + start_binding
                                    .iter()
                                    .chain(end_binding)
                                    .map(|b| b.element_id.len())
                                    .sum::<usize>()
                        }
                        crate::ElementKind::Line { points, .. } => {
                            points.len() * std::mem::size_of::<[f64; 2]>()
                        }
                        _ => 0,
                    }
            })
            .sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Element, ElementKind, Geometry};

    fn changed(document: &Document, x: f64) -> Scene {
        let mut scene = document.scene().clone();
        if scene.elements.is_empty() {
            scene.elements.push(Element::new(
                "a",
                Geometry {
                    x,
                    y: 0.,
                    width: 100.,
                    height: 50.,
                },
                ElementKind::Rectangle,
            ));
        } else {
            scene.elements[0].geometry.x = x;
        }
        scene
    }

    #[test]
    fn saves_history_and_branches_have_distinct_states() {
        let mut document = Document::new(Scene::default());
        document.commit(changed(&document, 10.)).unwrap();
        let saving = document.snapshot();
        document.commit(changed(&document, 20.)).unwrap();
        document.mark_saved(&saving);
        assert!(document.is_dirty());
        document.undo();
        assert!(!document.is_dirty());
        document.redo();
        assert!(document.is_dirty());
        document.undo();
        document.commit(changed(&document, 30.)).unwrap();
        document.redo();
        assert_eq!(document.scene().elements[0].geometry.x, 30.);
        assert!(document.is_dirty());
    }

    #[test]
    fn noops_and_invalid_edits_do_not_enter_history() {
        let mut document = Document::new(Scene::default());
        assert!(!document.commit(document.scene().clone()).unwrap());
        assert!(document.commit(changed(&document, f64::NAN)).is_err());
        assert!(!document.is_dirty());
        assert!(document.scene().elements.is_empty());
    }

    #[test]
    fn version_lookup_follows_identity_across_reordering_and_new_elements() {
        let mut document = Document::new(Scene::default());
        let mut scene = changed(&document, 10.);
        let mut second = scene.elements[0].clone();
        second.id = "b".into();
        second.metadata.version = 7;
        scene.elements.push(second);
        document = Document::new(scene);
        let mut changed = document.scene().clone();
        changed.elements.reverse();
        changed.elements[0].geometry.x += 1.;
        let mut new = changed.elements[0].clone();
        new.id = "c".into();
        new.metadata.version = 1;
        changed.elements.push(new);
        document.commit(changed).unwrap();
        let elements = &document.scene().elements;
        assert_eq!(
            elements.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["b", "a", "c"]
        );
        assert_eq!(
            elements
                .iter()
                .map(|e| e.metadata.version)
                .collect::<Vec<_>>(),
            [8, 1, 1]
        );
    }

    #[test]
    fn restore_keeps_one_oversized_undo_step() {
        let oversized = Scene {
            source: "x".repeat(32 * 1024 * 1024 + 1),
            ..Default::default()
        };
        let mut document = Document::new(oversized);
        let original = document.snapshot();
        assert!(document.restore(Scene::default()).unwrap());
        document.undo();
        assert!(Arc::ptr_eq(&original.scene, &document.snapshot().scene));
        assert!(!document.is_dirty());
        document.redo();
        assert!(document.is_dirty());
        document.commit(changed(&document, 12.)).unwrap();
        assert_eq!(document.undo.len(), 1);
    }

    #[test]
    fn history_evicts_by_count_and_bytes_and_releases_abandoned_branches() {
        for large in [false, true] {
            let mut scene = Scene::default();
            let mut element = Element::new(
                "a",
                Geometry {
                    x: 0.,
                    y: 0.,
                    width: 100.,
                    height: 50.,
                },
                ElementKind::Rectangle,
            );
            if large {
                element.kind = crate::ElementKind::Text(crate::Text {
                    text: "a".repeat(64 * 1024),
                    font_family: Default::default(),
                    font_size: 20.,
                    align: crate::TextAlign::Left,
                    vertical_align: crate::VerticalAlign::Top,
                    label_position: None,
                    container_id: None,
                    wrapped_text: None,
                    options: Default::default(),
                });
            }
            for i in 0..if large { 16 } else { 1 } {
                let mut copy = element.clone();
                copy.id = format!("item-{i}");
                scene.elements.push(copy);
            }
            let mut document = Document::new(scene);
            let initial = Arc::downgrade(&document.snapshot().scene);
            for x in 1..=80 {
                document.commit(changed(&document, x as f64)).unwrap();
                assert!(document.undo.len() <= 64);
                assert!(document.undo.iter().map(snapshot_size).sum::<usize>() <= 32 * 1024 * 1024);
            }
            assert!(initial.upgrade().is_none());
            if large {
                assert!(document.undo.len() < 32);
            } else {
                assert_eq!(document.undo.len(), 64);
            }
            let branch = Arc::downgrade(&document.snapshot().scene);
            document.undo();
            assert!(branch.upgrade().is_some());
            document.commit(changed(&document, 100.)).unwrap();
            assert!(branch.upgrade().is_none());
            assert!(!document.can_redo());
        }
    }
}
