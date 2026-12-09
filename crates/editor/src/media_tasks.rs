//! Admission for Markdown preview jobs. Caches own identity and stale results;
//! all three types compete for the same editor and process slots.
use super::*;
use ::media::{DiagramJob, FormulaJob, ImageJob};
use std::sync::{
    LazyLock,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

const PER_EDITOR: usize = 4;
const PER_PROCESS: usize = 16;
static PROCESS: LazyLock<Arc<AtomicUsize>> = LazyLock::new(Default::default);

pub(super) struct Tasks {
    local: Arc<AtomicUsize>,
    process: Arc<AtomicUsize>,
    visible: [usize; 3],
    next_kind: usize,
}

impl Default for Tasks {
    fn default() -> Self {
        Self {
            local: Default::default(),
            process: PROCESS.clone(),
            visible: [usize::MAX; 3],
            next_kind: 0,
        }
    }
}

pub(super) struct Slot {
    local: Arc<AtomicUsize>,
    process: Arc<AtomicUsize>,
}

impl Tasks {
    pub(super) fn try_slot(&mut self) -> Option<Slot> {
        // Only this editor's UI thread admits its jobs. Other threads may
        // release them, including when a worker outlives its editor.
        if self.local.load(Relaxed) >= PER_EDITOR {
            return None;
        }
        self.process
            .fetch_update(Relaxed, Relaxed, |n| (n < PER_PROCESS).then_some(n + 1))
            .ok()?;
        self.local.fetch_add(1, Relaxed);
        Some(Slot {
            local: self.local.clone(),
            process: self.process.clone(),
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.local.fetch_sub(1, Relaxed);
        self.process.fetch_sub(1, Relaxed);
    }
}

enum Job {
    Image(ImageJob),
    Mermaid(DiagramJob),
    Formula(FormulaJob),
}

impl Editor {
    pub(super) fn mark_visible_media(&mut self) {
        self.media_tasks.visible = [
            self.images.request_count(),
            self.mermaid.request_count(),
            self.formulae.request_count(),
        ];
    }

    fn admit_preview(&mut self) -> Option<(Slot, Job)> {
        let slot = self.media_tasks.try_slot()?;
        // Try every kind's visible prefix before any kind's prefetch suffix.
        // Rotate the first kind so a long queue cannot monopolize refills.
        for prefetch in [false, true] {
            for offset in 0..3 {
                let kind = (self.media_tasks.next_kind + offset) % 3;
                let boundary = self.media_tasks.visible[kind];
                let range = if prefetch {
                    boundary..usize::MAX
                } else {
                    0..boundary
                };
                let job = match kind {
                    0 => self.images.next_job_in(range).map(Job::Image),
                    1 => self.mermaid.next_job_in(range).map(Job::Mermaid),
                    _ => self.formulae.next_job_in(range).map(Job::Formula),
                };
                if let Some(job) = job {
                    self.media_tasks.next_kind = (kind + 1) % 3;
                    return Some((slot, job));
                }
            }
        }
        None
    }

    pub(super) fn poll_media(&mut self, cx: &mut Context<Self>) {
        if self.source_mode || self.loading {
            return;
        }
        self.poll_drawings(cx); // Native whiteboard reads have their own budget.
        self.poll_mermaid_detail(cx);
        while let Some((slot, job)) = self.admit_preview() {
            match job {
                Job::Image(job) => {
                    let background = job.clone();
                    spawn(
                        slot,
                        cx,
                        move || background.run(),
                        move |e, result| e.images.finish(job, result, &mut e.retired_images),
                    );
                }
                Job::Mermaid(job) => {
                    let background = job.clone();
                    spawn(
                        slot,
                        cx,
                        move || background.run(),
                        move |e, result| e.mermaid.finish(job, result, &mut e.retired_images),
                    );
                }
                Job::Formula(job) => {
                    let renderer = cx.svg_renderer();
                    let background = job.clone();
                    spawn(
                        slot,
                        cx,
                        move || background.run(&renderer),
                        move |e, result| e.formulae.finish(job, result, &mut e.retired_images),
                    );
                }
            }
        }
    }
}

fn spawn<T: Send + 'static>(
    slot: Slot,
    cx: &mut Context<Editor>,
    run: impl FnOnce() -> T + Send + 'static,
    finish: impl FnOnce(&mut Editor, T) -> bool + 'static,
) {
    let task = cx.background_spawn(async move { (slot, run()) });
    cx.spawn(async move |editor, cx| {
        let (_slot, result) = task.await;
        editor
            .update(cx, |editor, cx| {
                if finish(editor, result) {
                    cx.notify();
                }
            })
            .ok();
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::{Editor, Job, PROCESS};
    use gpui::{AppContext, TestAppContext};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    };

    #[gpui::test]
    fn shared_slots_bound_single_kind_and_mixed_work_across_editors(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let process = Arc::new(AtomicUsize::new(0));
        let mut editors = Vec::new();
        let mut dispatched = Vec::new();
        for i in 0..5 {
            let editor = cx.new(Editor::empty);
            editor.update(cx, |e, _| {
                // Isolate this process budget from other concurrently running tests.
                assert!(Arc::ptr_eq(&e.media_tasks.process, &PROCESS));
                e.media_tasks.process = process.clone();
                for n in 0..5 {
                    let kind = if i < 3 { i } else { n % 3 };
                    match kind {
                        0 => {
                            e.images
                                .request(
                                    &format!("image{n}.png"),
                                    Some("note.md".as_ref()),
                                    &mut e.retired_images,
                                )
                                .unwrap();
                        }
                        1 => {
                            let diagram = ::mermaid::Diagram {
                                lines: 0..3,
                                bytes: 0..20,
                                content_start: 0,
                                source: format!("graph LR\nA-->B{n}").into(),
                            };
                            e.mermaid
                                .request(&diagram, &theme::LIGHT, &mut e.retired_images);
                        }
                        _ => {
                            e.formulae.request(&n.to_string(), 16, 0);
                        }
                    }
                }
                for _ in 0..if i < 4 { 4 } else { 0 } {
                    dispatched.push(e.admit_preview().expect("one of four editor slots"));
                }
                assert!(e.admit_preview().is_none());
            });
            editors.push(editor);
        }
        assert_eq!(dispatched.len(), 16);
        // Closing a document cannot free a slot still owned by its worker.
        drop(editors.remove(0));
        let fifth = editors.last().unwrap();
        assert!(fifth.update(cx, |e, _| e.admit_preview()).is_none());
        drop(dispatched.remove(0));
        let _replacement = fifth.update(cx, |e, _| e.admit_preview()).unwrap();
        assert_eq!(process.load(Relaxed), 16);
    }

    #[gpui::test]
    fn visible_formula_beats_prefetched_image(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let editor = cx.new(Editor::empty);
        editor.update(cx, |e, _| {
            e.media_tasks.process = Default::default();
            e.formulae.request("x", 16, 0);
            e.mark_visible_media();
            e.images
                .request("next.png", Some("note.md".as_ref()), &mut e.retired_images)
                .unwrap();
            assert!(matches!(e.admit_preview(), Some((_, Job::Formula(_)))));
            assert!(matches!(e.admit_preview(), Some((_, Job::Image(_)))));
        });
    }
}
