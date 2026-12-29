//! Use the editor's media caches and job budget. Mermaid keeps a per-location
//! fallback, so the two files require separate Mermaid caches.
use super::*;
use editor_layout::TextLayout;
use language::Projection;
use media::{
    DiagramView, FormulaCache, FormulaView, ImageCache, MermaidCache, PreviewQueue,
    PreviewScheduler, RetiredImages,
};
use model::Preview;

#[derive(Default)]
pub(super) struct Previews {
    diagrams: [MermaidCache; 2],
    images: ImageCache,
    formulae: FormulaCache,
    retired: RetiredImages,
    scheduler: PreviewScheduler,
}

impl Previews {
    pub fn begin_frame(&mut self, typography: &settings::Typography, cx: &mut App) {
        for cache in &mut self.diagrams {
            cache.set_font_family(typography.mermaid_family(), &mut self.retired);
            cache.begin_frame();
        }
        self.images
            .set_svg_font(typography.svg_family(), &mut self.retired);
        self.images.begin_frame();
        self.formulae.begin_frame();
        self.retired.collect(cx);
    }

    pub fn clear(&mut self, cx: &mut App) {
        for cache in &mut self.diagrams {
            cache.clear(&mut self.retired);
        }
        self.images.clear(&mut self.retired);
        self.formulae.clear(&mut self.retired);
        self.retired.collect(cx);
    }
}

impl ReadOnlyText {
    fn poll_previews(&mut self, side: usize, cx: &mut Context<ReadOnlyText>) {
        PreviewQueue::poll(
            self,
            cx,
            move |this| {
                let p = &mut this.previews;
                PreviewQueue {
                    scheduler: &mut p.scheduler,
                    images: &mut p.images,
                    mermaid: &mut p.diagrams[side],
                    formulae: &mut p.formulae,
                    retired: &mut p.retired,
                }
            },
            |this, changed, cx| {
                if changed {
                    this.list.remeasure();
                }
                cx.notify();
            },
        );
    }
}

impl render::Layout {
    pub(super) fn inline_media(
        &self,
        side: usize,
        p: &Projection,
        layout: &mut TextLayout,
        window: &Window,
        cx: &mut App,
    ) {
        if self.source || (p.inline_math.is_empty() && p.cell_images.is_empty()) {
            return;
        }
        self.owner
            .update(cx, |this, cx| {
                let previews = &mut this.previews;
                let path = &this.inputs[side].path;
                layout.place_inline_media(
                    p,
                    &mut previews.formulae,
                    self.theme.editor_text,
                    None,
                    |dest| {
                        previews
                            .images
                            .request(dest, Some(path), &mut previews.retired)
                            .ok()
                            .flatten()
                    },
                    window,
                );
                this.poll_previews(side, cx);
            })
            .ok();
    }

    pub(super) fn preview(
        &self,
        item: usize,
        side: usize,
        block: &model::Block,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let owner = self.owner.clone();
        let selected = !self
            .selection
            .bytes(
                selection::Position {
                    item,
                    ..Default::default()
                },
                side,
                1,
            )
            .is_empty();
        let panel = div()
            .id((
                if side == 0 {
                    "old-preview"
                } else {
                    "new-preview"
                },
                item,
            ))
            .on_click(move |_, _, cx| {
                owner
                    .update(cx, |this, cx| {
                        this.selection
                            .select_block(item, this.split.then_some(side));
                        cx.notify();
                    })
                    .ok();
            })
            .w_full()
            .text_color(rgb(self.theme.muted));
        let renderer = editor::markdown_paint::MarkdownRenderer::new(&self.theme, &self.typography);
        self.owner
            .update(cx, |this, cx| {
                let caches = &mut this.previews;
                let panel = match &block.preview {
                    Preview::Mermaid(diagram) => {
                        let view = caches.diagrams[side].request(
                            diagram,
                            &self.theme,
                            &mut caches.retired,
                        );
                        let ready = !matches!(view, DiagramView::Message(_));
                        panel
                            .when(ready, |el| {
                                el.debug_selector(move || format!("compare-diagram-{side}"))
                            })
                            .child(renderer.diagram(diagram, view, width, selected, cx))
                    }
                    Preview::Image(embed) => {
                        let result = caches.images.request(
                            &embed.destination,
                            Some(&this.inputs[side].path),
                            &mut caches.retired,
                        );
                        panel
                            .when(matches!(result, Ok(Some(_))), |el| {
                                el.debug_selector(move || format!("compare-image-{side}"))
                            })
                            .child(renderer.image(embed, result, width, selected, window))
                    }
                    Preview::Formula(source) => {
                        match caches.formulae.request(
                            source,
                            self.typography.buffer_font_size,
                            self.theme.editor_text,
                        ) {
                            FormulaView::Ready(image) => panel
                                .debug_selector(move || format!("compare-formula-{side}"))
                                .child(renderer.formula(
                                    block.lines.clone(),
                                    image,
                                    width,
                                    selected,
                                )),
                            FormulaView::Pending => panel.child(t!("media.loading")),
                            FormulaView::Failed | FormulaView::Unavailable => {
                                panel.child(source.clone())
                            }
                        }
                    }
                };
                this.poll_previews(side, cx);
                panel
            })
            .unwrap_or_else(|_| div().id("missing-preview"))
    }
}
