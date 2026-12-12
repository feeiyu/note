//! Independent visual/selection workers, each with one in-flight computation
//! and latest-input coalescing. Dense scenes must not delay the pointer trail.
//! No worker owns the editor; cancellation drops the handle and old results
//! additionally check the gesture ID before changing selection.
use super::{DrawingEditor, Gesture, Viewport};
use gpui::{Bounds, Context, Pixels, Task};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, PartialEq)]
struct VisualKey {
    revision: u64,
    view: Viewport,
    bounds: Bounds<Pixels>,
}

struct VisualCache {
    key: VisualKey,
    // Remember a failed preparation too, so a repaint does not retry forever.
    mesh: Option<crate::lasso_visual::Mesh>,
}

#[derive(Clone, Copy, PartialEq)]
struct SelectionKey {
    revision: u64,
    scene: u64,
}

pub(crate) struct Work {
    id: u64,
    revision: u64,
    finished: bool,
    visual: Option<VisualCache>,
    visual_task: Option<Task<()>>,
    #[cfg(test)]
    pub(crate) visual_jobs: usize,
    selection_completed: Option<SelectionKey>,
    selection_task: Option<Task<()>>,
}

impl Default for Work {
    fn default() -> Self {
        // Transient gesture identity, not a serialized scene-element ID.
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            revision: 0,
            finished: false,
            visual: None,
            visual_task: None,
            #[cfg(test)]
            visual_jobs: 0,
            selection_completed: None,
            selection_task: None,
        }
    }
}

impl Work {
    fn needs_visual(&self, key: VisualKey) -> bool {
        !self.finished
            && self.visual_task.is_none()
            && self.visual.as_ref().is_none_or(|cache| cache.key != key)
    }

    pub(crate) fn mesh(
        &self,
        view: Viewport,
        bounds: Bounds<Pixels>,
    ) -> Option<&crate::lasso_visual::Mesh> {
        let cache = self.visual.as_ref()?;
        if self.finished || cache.key.view != view || cache.key.bounds != bounds {
            return None;
        }
        cache.mesh.as_ref()
    }

    pub(crate) fn invalidate(&mut self) {
        self.revision += 1;
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.finished
    }

    pub(crate) fn finish(&mut self) {
        self.finished = true;
        // Release needs only the final selection, not another invisible mesh.
        self.visual_task = None;
        self.visual = None;
    }
}

impl DrawingEditor {
    pub(crate) fn schedule_lasso(&mut self, cx: &mut Context<Self>) {
        self.schedule_lasso_selection(cx);
        self.schedule_lasso_visual(cx);
    }

    fn schedule_lasso_visual(&mut self, cx: &mut Context<Self>) {
        let Some(Gesture::Lasso { points, work, .. }) = &mut self.gesture else {
            return;
        };
        let key = VisualKey {
            revision: work.revision,
            view: self.viewport,
            bounds: self.bounds,
        };
        if !work.needs_visual(key) {
            return;
        }
        #[cfg(test)]
        {
            work.visual_jobs += 1;
        }
        let id = work.id;
        let points = points.clone();
        let task = cx.background_executor().spawn(async move {
            let screen: Vec<_> = points
                .iter()
                .map(|&p| {
                    let p = key.view.to_screen(p, key.bounds);
                    [f32::from(p.x) as f64, f32::from(p.y) as f64]
                })
                .collect();
            crate::lasso_visual::prepare(&screen)
        });
        work.visual_task = Some(cx.spawn(async move |entity, cx| {
            let mesh = task.await;
            let _ = entity.update(cx, |this, cx| {
                let Some(Gesture::Lasso { work, .. }) = &mut this.gesture else {
                    return;
                };
                if work.id != id {
                    return;
                }
                work.visual_task = None;
                let mesh = match mesh {
                    Ok(mesh) => Some(mesh),
                    Err(error) => {
                        this.error = Some(error);
                        None
                    }
                };
                work.visual = Some(VisualCache { key, mesh });
                this.schedule_lasso_visual(cx);
                cx.notify();
            });
        }));
    }

    fn schedule_lasso_selection(&mut self, cx: &mut Context<Self>) {
        let Some(Gesture::Lasso { points, work, .. }) = &mut self.gesture else {
            return;
        };
        let snapshot = self.document.snapshot();
        let key = SelectionKey {
            revision: work.revision,
            scene: snapshot.state,
        };
        if work.selection_task.is_some() || work.selection_completed == Some(key) {
            return;
        }
        let id = work.id;
        let points = points.clone();
        let task = cx
            .background_executor()
            .spawn(async move { crate::lasso::selection(&snapshot.scene, &points) });
        work.selection_task = Some(cx.spawn(async move |entity, cx| {
            let mut selected = task.await;
            let _ = entity.update(cx, |this, cx| {
                let Some(Gesture::Lasso {
                    original,
                    additive,
                    work,
                    ..
                }) = &mut this.gesture
                else {
                    return;
                };
                if work.id != id {
                    return;
                }
                work.selection_task = None;
                work.selection_completed = Some(key);
                let same_scene = key.scene == this.document.snapshot().state;
                let current = key.revision == work.revision && same_scene;
                let finished = work.finished;
                let mut changed = false;
                // While dragging show the newest completed result, even if
                // input has advanced. Otherwise a busy pointer could starve
                // previews forever. Release only accepts the exact final input.
                if same_scene && (!finished || current) {
                    if *additive {
                        selected.extend(original.iter().cloned());
                    }
                    if selected != this.selected {
                        this.set_selection(selected);
                        changed = true;
                    }
                }
                if finished && current {
                    this.gesture = None;
                } else {
                    this.schedule_lasso_selection(cx);
                }
                if changed || (finished && current) {
                    cx.notify();
                }
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::{SelectionKey, VisualCache, VisualKey, Work};
    use crate::Viewport;
    use gpui::Bounds;

    #[test]
    fn visual_cache_binds_key_to_result_and_release_drops_it() {
        let mut work = Work::default();
        let key = VisualKey {
            revision: 0,
            view: Viewport::default(),
            bounds: Bounds::default(),
        };
        assert!(work.needs_visual(key));
        // Failures are cached too: unrelated repaints must not retry them.
        work.visual = Some(VisualCache { key, mesh: None });
        assert!(!work.needs_visual(key));
        assert!(work.mesh(key.view, key.bounds).is_none());

        work.visual = Some(VisualCache {
            key,
            mesh: Some(crate::lasso_visual::prepare(&[[0., 0.], [10., 0.], [0., 10.]]).unwrap()),
        });
        assert!(work.mesh(key.view, key.bounds).is_some());
        work.invalidate();
        let latest = VisualKey {
            revision: work.revision,
            ..key
        };
        assert!(work.needs_visual(latest));
        // Keep the last completed frame until the new input has a mesh.
        assert!(work.mesh(key.view, key.bounds).is_some());
        let moved = Viewport {
            zoom: 2.,
            ..key.view
        };
        assert!(work.mesh(moved, key.bounds).is_none());
        work.selection_completed = Some(SelectionKey {
            revision: 0,
            scene: 1,
        });
        work.finish();
        assert!(work.is_finished());
        assert!(work.visual.is_none());
        assert!(!work.needs_visual(latest));
        assert!(
            work.selection_completed.is_some(),
            "release retains selection progress"
        );
    }
}
