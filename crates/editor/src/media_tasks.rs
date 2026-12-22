//! Run admitted preview jobs and deliver each ticket back to its cache.
use super::*;
use ::media::PreviewQueue;

impl Editor {
    pub(super) fn poll_media(&mut self, cx: &mut Context<Self>) {
        if self.source_mode || self.loading {
            return;
        }
        self.poll_drawings(cx); // Native whiteboard reads have their own budget.
        self.poll_mermaid_detail(cx);
        PreviewQueue::poll(
            self,
            cx,
            |e| PreviewQueue {
                scheduler: &mut e.media_tasks,
                images: &mut e.images,
                mermaid: &mut e.mermaid,
                formulae: &mut e.formulae,
                retired: &mut e.retired_images,
            },
            |_, changed, cx| {
                if changed {
                    cx.notify();
                }
            },
        );
    }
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
