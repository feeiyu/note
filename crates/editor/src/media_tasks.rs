//! Run admitted preview jobs and deliver each ticket back to its cache.
use super::*;
use ::media::{PreviewJob, PreviewSlot};

impl Editor {
    pub(super) fn poll_media(&mut self, cx: &mut Context<Self>) {
        if self.source_mode || self.loading {
            return;
        }
        self.poll_drawings(cx); // Native whiteboard reads have their own budget.
        self.poll_mermaid_detail(cx);
        while let Some((slot, job)) =
            self.media_tasks
                .next_job(&mut self.images, &mut self.mermaid, &mut self.formulae)
        {
            match job {
                PreviewJob::Image(job) => {
                    let background = job.clone();
                    spawn(
                        slot,
                        cx,
                        move || background.run(),
                        move |e, result| e.images.finish(job, result, &mut e.retired_images),
                    );
                }
                PreviewJob::Mermaid(job) => {
                    let background = job.clone();
                    spawn(
                        slot,
                        cx,
                        move || background.run(),
                        move |e, result| e.mermaid.finish(job, result, &mut e.retired_images),
                    );
                }
                PreviewJob::Formula(job) => {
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
    slot: PreviewSlot,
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
    use super::Editor;
    use ::media::FormulaView;
    use gpui::{AppContext, TestAppContext, px};

    #[gpui::test]
    fn visible_formulae_finish_before_the_prefetch_refill(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::new(8, 8)
            .save(dir.path().join("next.png"))
            .unwrap();
        let document = dir.path().join("note.md");
        let editor = cx.new(Editor::empty);
        let image = |e: &mut Editor| {
            e.images
                .request("next.png", Some(&document), &mut e.retired_images)
                .unwrap()
        };
        let visible = ["a", "b", "c", "d"];
        editor.update(cx, |e, cx| {
            for source in visible {
                e.formulae.request(source, 16, 0);
            }
            e.prefetch_media(px(400.), cx);
            assert!(image(e).is_none());
            e.poll_media(cx);
        });
        cx.run_until_parked();
        editor.update(cx, |e, cx| {
            for source in visible {
                assert!(matches!(
                    e.formulae.request(source, 16, 0),
                    FormulaView::Ready(_)
                ));
            }
            assert!(image(e).is_none());
            e.poll_media(cx);
        });
        cx.run_until_parked();
        editor.update(cx, |e, _| assert!(image(e).is_some()));
    }
}
