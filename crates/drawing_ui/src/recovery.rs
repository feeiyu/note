//! Recovery stores content snapshots, never undo history or GPU/UI resources.
use super::*;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct RecoverySnapshot {
    pub path: Option<PathBuf>,
    pub contents: Option<Arc<Scene>>,
    pub container: drawing::file_format::Container,
    pub baseline: Option<Arc<Vec<u8>>>,
    pub dirty: bool,
    pub viewport: Viewport,
}

impl DrawingEditor {
    // Include pending text without applying gesture previews or ending an edit.
    fn draft_scene(&self, window: &Window) -> Result<Arc<Scene>, i18n::Message> {
        let source = self.document.scene();
        if let Some(edit) = self.text.as_ref().filter(|edit| edit.changed(source)) {
            let scene = edit.committed_scene(source, window);
            drawing::validate(&scene, Limits::default()).map_err(|e| e.to_string())?;
            Ok(Arc::new(scene))
        } else {
            Ok(self.document.snapshot().scene)
        }
    }

    pub fn recovery_pending(&self) -> bool {
        self.is_busy()
    }

    pub fn recovery_snapshot(&self, window: &Window) -> Result<RecoverySnapshot, i18n::Message> {
        if self.recovery_pending() {
            return Err(i18n::Message::new("session.busy"));
        }
        let dirty = self.is_dirty();
        let contents = (dirty || self.path.is_none())
            .then(|| self.draft_scene(window))
            .transpose()?;
        Ok(RecoverySnapshot {
            path: self.path.clone(),
            contents,
            container: if dirty {
                self.container.clone()
            } else {
                Default::default()
            },
            baseline: dirty.then(|| self.external.baseline.clone()).flatten(),
            dirty,
            viewport: self.viewport,
        })
    }

    /// Construct with new(None) first so no initial asynchronous load can replace
    /// the restored local draft. Clean path-only entries use normal new(path).
    pub fn restore_recovery(&mut self, state: RecoverySnapshot, cx: &mut Context<Self>) {
        self.path = state.path;
        self.container = state.container;
        if let Some(scene) = state.contents {
            self.document = Document::new((*scene).clone());
        }
        if state.dirty {
            self.document.mark_dirty();
        }
        self.external.baseline = state.baseline;
        self.restore_viewport(state.viewport);
        self.refresh_from_disk(cx);
        cx.notify();
    }

    pub fn restore_viewport(&mut self, viewport: Viewport) {
        if viewport.zoom.is_finite() && viewport.offset.iter().all(|n| n.is_finite()) {
            self.viewport = viewport;
            self.viewport.zoom = self.viewport.zoom.clamp(0.1, 8.);
        }
    }
}

/// Immutable input for background encoding and the subsequent restore check.
pub struct HistorySnapshot {
    scene: Arc<Scene>,
    container: drawing::file_format::Container,
    baseline: Option<Arc<Vec<u8>>>,
    generation: u64,
    editing_text: bool,
    dirty: bool,
}

impl HistorySnapshot {
    pub fn encode(&self, path: &Path) -> std::io::Result<String> {
        if !self.dirty
            && let Some(bytes) = &self.baseline
        {
            return String::from_utf8(bytes.as_ref().clone()).map_err(std::io::Error::other);
        }
        let bytes =
            drawing::file_format::encode(path, &self.scene, &self.container, Limits::default())
                .map_err(std::io::Error::other)?;
        String::from_utf8(bytes).map_err(std::io::Error::other)
    }
}

impl DrawingEditor {
    pub fn history_available(&self) -> bool {
        self.path.is_some() && !self.loading && !self.load_failed
    }

    fn can_restore_history(&self, cx: &App) -> bool {
        self.history_available()
            && !self.is_busy()
            && self.external.pending.is_none()
            && self.text.as_ref().is_none_or(|text| !text.composing(cx))
            && self.gesture.is_none()
            && self.popup.is_none()
            && self.opacity.is_none()
            && self.preview_scene().is_none()
    }

    pub fn history_snapshot(
        &self,
        restore: bool,
        window: &Window,
        cx: &App,
    ) -> Result<HistorySnapshot, i18n::Message> {
        if !self.history_available() || self.is_busy() || (restore && !self.can_restore_history(cx))
        {
            return Err(i18n::Message::new("files.busy"));
        }
        Ok(HistorySnapshot {
            scene: self.draft_scene(window)?,
            container: self.container.clone(),
            baseline: self.external.baseline.clone(),
            generation: self.external.generation,
            editing_text: self.text.is_some(),
            dirty: self.is_dirty(),
        })
    }

    /// Only replace the editable scene. Keep the acknowledged disk baseline,
    /// deletion records and any surrounding Obsidian note at their current version.
    pub fn restore_history(
        &mut self,
        before: HistorySnapshot,
        scene: Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_restore_history(cx)
            || before.editing_text != self.text.is_some()
            || before.generation != self.external.generation
            || !match (&before.baseline, &self.external.baseline) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        {
            return false;
        }
        // A hidden owner may still have an active text draft. Only end the
        // edit once its exact contents have been backed up, so undo restores it.
        let Ok(current) = self.draft_scene(window) else {
            return false;
        };
        if !Arc::ptr_eq(&before.scene, &current)
            && (!before.editing_text || before.scene != current)
        {
            return false;
        }
        self.finish_text(window, cx);
        if self.text.is_some() {
            return false;
        }
        if let Err(error) = self.document.restore(scene) {
            self.error = Some(error.to_string());
            cx.notify();
            return false;
        }
        self.cancel_gesture();
        self.path_edit = None;
        self.crop_edit = None;
        self.sticky_carets.clear();
        self.set_selection(HashSet::new());
        self.error = None;
        cx.notify();
        true
    }
}
