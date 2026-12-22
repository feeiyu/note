//! Admission for Markdown preview jobs. Caches own identity and stale results;
//! all three types compete for the same editor and process slots.
use crate::{DiagramJob, FormulaCache, FormulaJob, ImageCache, ImageJob, MermaidCache};
use gpui::{AppContext, Context};
use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

const PER_EDITOR: usize = 4;
const PER_PROCESS: usize = 16;
static PROCESS: LazyLock<Arc<AtomicUsize>> = LazyLock::new(Default::default);

/// One scheduler per host, retained across frames and cache resets.
pub struct PreviewScheduler {
    local: Arc<AtomicUsize>,
    process: Arc<AtomicUsize>,
    visible: [usize; 3],
    next_kind: usize,
}

impl Default for PreviewScheduler {
    fn default() -> Self {
        Self {
            local: Default::default(),
            process: PROCESS.clone(),
            visible: [usize::MAX; 3],
            next_kind: 0,
        }
    }
}

/// Keep this alive through completion, including a cancelled or stale result.
#[must_use]
pub struct PreviewSlot {
    local: Arc<AtomicUsize>,
    process: Arc<AtomicUsize>,
}

impl PreviewScheduler {
    /// Reserve capacity for a separately driven inspector detail job.
    pub fn try_slot(&mut self) -> Option<PreviewSlot> {
        // Admission is exclusive to this host. Other threads may release
        // slots, including when a worker outlives its host.
        if self.local.load(Relaxed) >= PER_EDITOR {
            return None;
        }
        self.process
            .try_update(Relaxed, Relaxed, |n| (n < PER_PROCESS).then_some(n + 1))
            .ok()?;
        self.local.fetch_add(1, Relaxed);
        Some(PreviewSlot {
            local: self.local.clone(),
            process: self.process.clone(),
        })
    }
}

impl Drop for PreviewSlot {
    fn drop(&mut self) {
        self.local.fetch_sub(1, Relaxed);
        self.process.fetch_sub(1, Relaxed);
    }
}

pub enum PreviewJob {
    Image(ImageJob),
    Mermaid(DiagramJob),
    Formula(FormulaJob),
}

/// Borrow the caches for one document only while admitting or delivering jobs.
/// A comparison shares a scheduler but uses a different diagram cache per side.
pub struct PreviewQueue<'a> {
    pub scheduler: &'a mut PreviewScheduler,
    pub images: &'a mut ImageCache,
    pub mermaid: &'a mut MermaidCache,
    pub formulae: &'a mut FormulaCache,
    pub retired: &'a mut crate::RetiredImages,
}

enum Completed {
    Image(ImageJob, Result<crate::LoadedImage, i18n::Message>),
    Mermaid(DiagramJob, Result<crate::DiagramImage, i18n::Message>),
    Formula(FormulaJob, Option<crate::FormulaImage>),
}

impl PreviewQueue<'_> {
    pub fn poll<T: 'static>(
        host: &mut T,
        cx: &mut Context<T>,
        queue: impl Fn(&mut T) -> PreviewQueue<'_> + Copy + 'static,
        finished: fn(&mut T, bool, &mut Context<T>),
    ) {
        let q = queue(host);
        while let Some((slot, job)) = q.scheduler.next_job(q.images, q.mermaid, q.formulae) {
            let renderer = cx.svg_renderer();
            let task = cx.background_spawn(async move {
                let result = match job {
                    PreviewJob::Image(job) => {
                        let result = job.run();
                        Completed::Image(job, result)
                    }
                    PreviewJob::Mermaid(job) => {
                        let result = job.run();
                        Completed::Mermaid(job, result)
                    }
                    PreviewJob::Formula(job) => {
                        let result = job.run(&renderer);
                        Completed::Formula(job, result)
                    }
                };
                (slot, result)
            });
            cx.spawn(async move |owner, cx| {
                let (_slot, result) = task.await;
                owner
                    .update(cx, |host, cx| {
                        let q = queue(host);
                        let changed = match result {
                            Completed::Image(job, r) => q.images.finish(job, r, q.retired),
                            Completed::Mermaid(job, r) => q.mermaid.finish(job, r, q.retired),
                            Completed::Formula(job, r) => q.formulae.finish(job, r, q.retired),
                        };
                        finished(host, changed, cx);
                    })
                    .ok();
            })
            .detach();
        }
    }
}

impl PreviewScheduler {
    /// Call once after visible layout, before appending speculative requests.
    pub fn mark_visible(
        &mut self,
        images: &ImageCache,
        mermaid: &MermaidCache,
        formulae: &FormulaCache,
    ) {
        self.visible = [
            images.request_count(),
            mermaid.request_count(),
            formulae.request_count(),
        ];
    }

    /// Never take a ticket from a cache until there is capacity to run it.
    pub fn next_job(
        &mut self,
        images: &mut ImageCache,
        mermaid: &mut MermaidCache,
        formulae: &mut FormulaCache,
    ) -> Option<(PreviewSlot, PreviewJob)> {
        let slot = self.try_slot()?;
        // Try every kind's visible prefix before any kind's prefetch suffix.
        // Rotate the first kind so a long queue cannot monopolize refills.
        for prefetch in [false, true] {
            for offset in 0..self.visible.len() {
                let kind = (self.next_kind + offset) % self.visible.len();
                let boundary = self.visible[kind];
                let range = if prefetch {
                    boundary..usize::MAX
                } else {
                    0..boundary
                };
                let job = match kind {
                    0 => images.next_job_in(range).map(PreviewJob::Image),
                    1 => mermaid.next_job_in(range).map(PreviewJob::Mermaid),
                    _ => formulae.next_job_in(range).map(PreviewJob::Formula),
                };
                if let Some(job) = job {
                    self.next_kind = (kind + 1) % self.visible.len();
                    return Some((slot, job));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RetiredImages;

    #[derive(Default)]
    struct Host {
        scheduler: PreviewScheduler,
        images: ImageCache,
        mermaid: MermaidCache,
        formulae: FormulaCache,
        retired: RetiredImages,
    }

    impl Host {
        fn new(process: Arc<AtomicUsize>) -> Self {
            let mut host = Self::default();
            // Isolate this budget from other concurrently running tests.
            assert!(Arc::ptr_eq(&host.scheduler.process, &PROCESS));
            host.scheduler.process = process;
            host
        }

        fn request(&mut self, kind: usize, n: usize) {
            match kind {
                0 => {
                    self.images
                        .request(
                            &format!("image{n}.png"),
                            Some("note.md".as_ref()),
                            &mut self.retired,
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
                    self.mermaid
                        .request(&diagram, &theme::LIGHT, &mut self.retired);
                }
                _ => {
                    self.formulae.request(&n.to_string(), 16, 0);
                }
            }
        }

        fn next(&mut self) -> Option<(PreviewSlot, PreviewJob)> {
            self.scheduler
                .next_job(&mut self.images, &mut self.mermaid, &mut self.formulae)
        }
    }

    #[test]
    fn shared_slots_bound_single_kind_and_mixed_work_across_editors() {
        let process = Arc::new(AtomicUsize::new(0));
        let mut editors = Vec::new();
        let mut dispatched = Vec::new();
        for i in 0..5 {
            let mut host = Host::new(process.clone());
            for n in 0..5 {
                host.request(if i < 3 { i } else { n % 3 }, n);
            }
            for _ in 0..if i < 4 { 4 } else { 0 } {
                dispatched.push(host.next().expect("one of four editor slots"));
            }
            assert!(host.next().is_none());
            editors.push(host);
        }
        assert_eq!(dispatched.len(), 16);
        // Closing a document cannot free a slot still owned by its worker.
        drop(editors.remove(0));
        let fifth = editors.last_mut().unwrap();
        assert!(fifth.next().is_none());
        let (slot, _) = dispatched.remove(0);
        std::thread::spawn(move || drop(slot)).join().unwrap();
        let _replacement = fifth.next().unwrap();
        assert_eq!(process.load(Relaxed), 16);
    }

    #[test]
    fn visible_formula_beats_prefetched_image() {
        let mut host = Host::new(Default::default());
        host.request(2, 0);
        host.scheduler
            .mark_visible(&host.images, &host.mermaid, &host.formulae);
        host.request(0, 1);
        assert!(matches!(host.next(), Some((_, PreviewJob::Formula(_)))));
        assert!(matches!(host.next(), Some((_, PreviewJob::Image(_)))));
    }

    #[test]
    fn refills_rotate_across_kinds_and_share_capacity_with_detail_jobs() {
        let process = Arc::new(AtomicUsize::new(0));
        let mut host = Host::new(process.clone());
        for n in 0..6 {
            host.request(n % 3, n);
        }
        let details = [(); 3].map(|_| host.scheduler.try_slot().unwrap());
        for n in 0..6 {
            let (_slot, job) = host.next().unwrap();
            let kind = match job {
                PreviewJob::Image(_) => 0,
                PreviewJob::Mermaid(_) => 1,
                PreviewJob::Formula(_) => 2,
            };
            assert_eq!(kind, n % 3);
            assert!(host.next().is_none());
        }
        drop(details);
        assert!(host.next().is_none());
        assert_eq!(process.load(Relaxed), 0);
    }
}
