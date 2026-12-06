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
    pub fn recovery_pending(&self) -> bool {
        self.is_busy()
    }

    pub fn recovery_snapshot(&self, window: &Window) -> Result<RecoverySnapshot, i18n::Message> {
        if self.recovery_pending() {
            return Err(i18n::Message::new("session.busy"));
        }
        let source = self.document.scene();
        let dirty = self.is_dirty();
        let contents = if dirty || self.path.is_none() {
            // Include in-progress text without committing its editing session.
            // Gesture previews are intentionally excluded: a drag is committed
            // only on release. Its previous committed scene is still recoverable.
            let draft = self.text.as_ref().filter(|edit| edit.changed(source));
            Some(match draft {
                Some(edit) => {
                    let scene = edit.committed_scene(source, window);
                    drawing::validate(&scene, Limits::default()).map_err(|e| e.to_string())?;
                    Arc::new(scene)
                }
                None => self.document.snapshot().scene,
            })
        } else {
            None
        };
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
