//! Editor projection, painting and interaction for cached Mermaid previews.
use super::*;
pub(crate) use ::media::{DiagramImage, DiagramView};
use ::media::{PreviewControls, PreviewOpen};
use ::mermaid::Diagram;
use editor_layout::TextLayout;
use language::{Alignment, RichLine};

// A preview message is a panel, not a fixed number of document text lines.
const MESSAGE_INSET_Y: f32 = 34.;

pub(crate) struct DiagramPaint {
    pub bounds: Bounds<Pixels>,
    pub collapsed: bool,
    pub diagram: Diagram,
    view: DiagramView,
    ui_scale: f32,
}

impl DiagramPaint {
    fn new(
        view: DiagramView,
        origin: Point<Pixels>,
        width: Pixels,
        diagram: Diagram,
        collapsed: bool,
        ui_scale: f32,
    ) -> Self {
        let height = match &view {
            DiagramView::Image(image) | DiagramView::Updating(image) => {
                let scale = (f32::from(width - px(24.)) / image.width)
                    .min(480. / image.height)
                    .clamp(f32::EPSILON, 1.);
                image.height * scale + 24.
            }
            DiagramView::Message(_) => MESSAGE_INSET_Y * 3.,
        };
        Self {
            bounds: Bounds::new(origin, size(width, px(height))),
            diagram,
            collapsed,
            view,
            ui_scale,
        }
    }

    pub fn image(&self) -> Option<DiagramImage> {
        match &self.view {
            DiagramView::Image(image) | DiagramView::Updating(image) => Some(image.clone()),
            _ => None,
        }
    }

    pub fn controls(&self) -> PreviewControls {
        PreviewControls {
            bounds: self.bounds,
            open: if matches!(self.view, DiagramView::Image(_) | DiagramView::Updating(_)) {
                PreviewOpen::Expand
            } else {
                PreviewOpen::Unavailable
            },
            backdrop: false,
            ui_scale: self.ui_scale,
        }
    }

    fn image_bounds(&self) -> Option<Bounds<Pixels>> {
        let image = self.image()?;
        let height = self.bounds.size.height - px(24.);
        let width = height * (image.width / image.height);
        Some(Bounds::new(
            self.bounds.origin + point((self.bounds.size.width - width) / 2., px(12.)),
            size(width, height),
        ))
    }

    pub fn paint(
        &self,
        hovered: bool,
        selected: bool,
        theme: &theme::Theme,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(
            Some(ContentMask {
                bounds: self.bounds,
            }),
            |window| {
                self.paint_inner(hovered, selected, theme, window, cx);
            },
        );
    }

    fn background_quad(&self, selected: bool, theme: &theme::Theme) -> gpui::PaintQuad {
        fill(self.bounds, rgb(theme.code_block))
            .corner_radii(crate::surface::block_corners(true, true))
            .border_widths(crate::surface::block_selection_border(selected, true, true))
            .border_color(rgb(theme.accent))
    }

    fn paint_inner(
        &self,
        hovered: bool,
        selected: bool,
        theme: &theme::Theme,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.paint_quad(self.background_quad(selected, theme));
        if matches!(self.view, DiagramView::Updating(_)) && self.bounds.size.width > px(360.) {
            let label = TextLayout::new(
                &RichLine {
                    text: i18n::t!("media.updating").into(),
                    ..Default::default()
                },
                0,
                true,
                false,
                self.bounds.size.width - px(240.),
                Alignment::Left,
                window,
                theme,
            );
            label.paint(self.bounds.origin + point(px(122.), px(0.)), window, cx);
        }
        if let DiagramView::Message(error) = &self.view {
            let label = TextLayout::new(
                &RichLine {
                    text: error.replace(['\r', '\n'], " ").chars().take(180).collect(),
                    ..Default::default()
                },
                0,
                false,
                false,
                self.bounds.size.width - px(24.),
                Alignment::Left,
                window,
                theme,
            );
            label.paint(
                self.bounds.origin + point(px(12.), px(MESSAGE_INSET_Y)),
                window,
                cx,
            );
        }
        if let DiagramView::Image(image) | DiagramView::Updating(image) = &self.view {
            window
                .paint_image(
                    self.image_bounds().unwrap(),
                    self.image_bounds().unwrap(),
                    Corners::default(),
                    image.image.clone(),
                    0,
                    false,
                )
                .ok();
        }
        // Overlay last so the bitmap cannot cover the controls.
        self.controls().paint(hovered, window, cx);
    }
}

impl markdown_paint::MarkdownRenderer<'_> {
    pub fn diagram(
        &self,
        diagram: &Diagram,
        view: DiagramView,
        width: Pixels,
        selected: bool,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let theme = *self.theme;
        let mut preview = DiagramPaint::new(
            view,
            Point::default(),
            width,
            diagram.clone(),
            true,
            ui::scale(cx),
        );
        let height = preview.bounds.size.height;
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                preview.bounds.origin = bounds.origin;
                preview.paint(false, selected, &theme, window, cx);
            },
        )
        .w(width)
        .h(height)
    }
}

impl Editor {
    pub(crate) fn diagram_theme(&self, theme: &theme::Theme) -> theme::Theme {
        let mut theme = *theme;
        if self.embedded.is_some() {
            theme.code_block = theme.background;
        }
        theme
    }

    pub(crate) fn mermaid_at(&self, row: usize) -> Option<Diagram> {
        let snapshot = self.buffer.snapshot();
        let context = &self.display_markdown_row(&snapshot, row)?.block;
        if !context.closed_fence {
            return None;
        }
        let lines = context.fence_lines.as_ref()?;
        if self.formula_edit_overlaps(lines) {
            return None;
        }
        Diagram::from_lines(&snapshot, lines.clone())
    }

    pub(crate) fn diagram_paint(
        &mut self,
        diagram: &Diagram,
        origin: Point<Pixels>,
        width: Pixels,
        theme: &theme::Theme,
        ui_scale: f32,
        collapsed: bool,
    ) -> DiagramPaint {
        let theme = self.diagram_theme(theme);
        let view = self
            .mermaid
            .request(diagram, &theme, &mut self.retired_images);
        DiagramPaint::new(view, origin, width, diagram.clone(), collapsed, ui_scale)
    }
}

#[cfg(test)]
mod tests {
    use super::{DiagramImage, DiagramPaint, DiagramView};
    use ::media::PreviewButton;
    use ::mermaid::Diagram;
    use gpui::{point, px, rgb};
    fn picture() -> DiagramImage {
        DiagramImage::from_raster(
            ::mermaid::render(
                "flowchart LR\nA-->B",
                ::mermaid::Palette {
                    dark: true,
                    background: 0,
                    surface: 0,
                    container: 0,
                    warning: 0xffffff,
                    danger: 0xffffff,
                    text: 0xffffff,
                    border: 0xffffff,
                    accents: [0xffffff; 8],
                },
            )
            .unwrap(),
        )
    }

    #[gpui::test]
    fn expanded_diagram_uses_the_workspace_overlay_when_hosted(cx: &mut gpui::TestAppContext) {
        use crate::Editor;
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor =
                Editor::with_contents(None, "```mermaid\nflowchart LR\nA-->B\n```\n", cx);
            let diagram = Diagram::from_lines(&editor.buffer.snapshot(), 0..4).unwrap();
            editor.open_mermaid_inspector(diagram, picture(), window, cx);
            editor
        });
        visual.update(|window, cx| {
            editor.update(cx, |editor, _| {
                assert!(editor.workspace_media_overlay().is_none());
                let viewer = editor.local_inspector_view().unwrap();

                editor.manage_chrome();

                assert!(editor.local_inspector_view().is_none());
                assert!(
                    editor
                        .workspace_media_overlay()
                        .is_some_and(|view| view == viewer)
                );
            });
            window.remove_window();
        });
    }

    #[test]
    fn selection_outlines_the_diagram_in_both_modes() {
        let diagram = Diagram {
            lines: 0..4,
            bytes: 0..20,
            content_start: 3,
            source: "flowchart LR\nA-->B".into(),
        };
        let mut paint = DiagramPaint::new(
            DiagramView::Message("loading".into()),
            point(px(100.), px(100.)),
            px(400.),
            diagram,
            false,
            1.,
        );
        for theme in [&theme::DARK, &theme::LIGHT] {
            for collapsed in [false, true] {
                paint.collapsed = collapsed;
                let quad = paint.background_quad(true, theme);
                assert_eq!(quad.border_widths.top, px(1.));
                assert_eq!(quad.border_widths.left, px(1.));
                assert_eq!(quad.border_widths.right, px(1.));
                assert_eq!(quad.border_widths.bottom, px(1.));
                assert_eq!(quad.border_color, rgb(theme.accent).into());
                assert_eq!(
                    paint.background_quad(false, theme).border_widths,
                    gpui::Edges::default()
                );
            }
        }
    }

    #[gpui::test]
    fn preview_edges_match_body_and_code_block(cx: &mut gpui::TestAppContext) {
        use crate::Editor;
        use gpui::{IntoElement, size};
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            Editor::with_contents(
                None,
                "body\n```mermaid\nflowchart LR\nA-->B\n```\n```rust\nlet x = 1;\n```\n",
                cx,
            )
        });
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(1000.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            let body = &editor.painted[0];
            let diagram = editor
                .painted
                .iter()
                .find_map(|row| row.diagram.as_ref())
                .unwrap();
            let code = editor
                .painted
                .iter()
                .find(|row| row.row == 6)
                .unwrap()
                .code_background_bounds(&editor.typography.document);
            assert_eq!(diagram.bounds.left(), body.bounds.left());
            assert_eq!(diagram.bounds.right(), body.bounds.right());
            assert_eq!(diagram.bounds.left(), code.left());
            assert_eq!(diagram.bounds.right(), code.right());
        });
    }

    #[test]
    fn compact_controls_have_separate_hit_targets() {
        let diagram = Diagram {
            lines: 0..4,
            bytes: 0..20,
            content_start: 3,
            source: "flowchart LR\nA-->B".into(),
        };
        let paint = DiagramPaint::new(
            DiagramView::Image(picture()),
            point(px(100.), px(100.)),
            px(400.),
            diagram,
            true,
            1.,
        );
        let controls = paint.controls();
        for button in [PreviewButton::Edit, PreviewButton::Open] {
            let bounds = controls.button_bounds(button);
            assert_eq!(
                controls.button_at(bounds.origin + point(px(15.), px(14.))),
                Some(button)
            );
        }
        let edit = controls.button_bounds(PreviewButton::Edit);
        let expand = controls.button_bounds(PreviewButton::Open);
        let image_bounds = paint.image_bounds().unwrap();
        assert!(!paint.controls().backdrop);
        assert_eq!(paint.controls().bounds, paint.bounds);
        assert_eq!(paint.bounds.size.height, image_bounds.size.height + px(24.));
        assert_eq!(image_bounds.top(), paint.bounds.top() + px(12.));
        assert_eq!(edit.size.width, px(20.));
        assert_eq!(edit.size.height, px(20.));
        assert!(edit.right() < expand.left());
        assert_eq!(
            paint.bounds.right() - expand.right(),
            expand.top() - paint.bounds.top()
        );
        assert!(controls.button_at(point(px(110.), px(160.))).is_none());
    }

    #[gpui::test]
    fn folding_a_long_section_displays_the_following_diagrams_without_scrolling(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::Editor;
        use std::time::{Duration, Instant};

        let source = format!(
            "## 7. LaTeX\n{}## 8. Mermaid\n\n### 8.1 流程图\n\n```mermaid\ngraph TD\nA[开始] --> B[完成]\n```\n\n### 8.2 时序图\n\n```mermaid\nsequenceDiagram\nUser->>API: 登录\n```\n",
            "hidden text\n".repeat(600)
        );
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
        visual.simulate_resize(gpui::size(px(1000.), px(1000.)));
        editor.update(visual, |editor, cx| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while editor.outline_revision.is_none() {
                editor.poll_analysis(cx);
                assert!(Instant::now() < deadline, "initial document index");
                std::thread::sleep(Duration::from_millis(1));
            }
            editor.toggle_section(0, cx);
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let ready = editor.update(visual, |editor, cx| {
                editor.poll_analysis(cx);
                editor.poll_media(cx);
                assert_eq!(editor.top, 0);
                let images = editor
                    .painted
                    .iter()
                    .filter_map(|r| r.diagram.as_ref()?.image());
                images.count() == 2
            });
            if ready {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "both visible diagrams should be images"
            );
            visual.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn long_preview_keeps_following_heading_in_analysis(cx: &mut gpui::TestAppContext) {
        use crate::Editor;
        use gpui::AppContext;
        use language::{Analysis, RichLine};
        use std::{sync::Arc, time::Duration};

        cx.update(theme::init);
        let source = format!(
            "### 4.1 Diagram\n```mermaid\nflowchart LR\n{}```\n\n#### 4.1.1 Responsibilities\n\n```cpp\nint value;\n```\n{}",
            "%% padding\n".repeat(134),
            "following text\n".repeat(80),
        );
        let editor = cx.new(|cx| Editor::with_contents(None, &source, cx));
        editor.update(cx, |editor, cx| {
            editor.visible_rows = 20;
            let snapshot = editor.buffer.snapshot();
            let viewport = editor.viewport();
            assert_eq!(viewport.lines, 0..20);
            editor.analysis = Some(Analysis {
                revision: snapshot.revision,
                display_revision: snapshot.revision,
                viewport: viewport.clone(),
                provisional: false,
                outline: Arc::new(Vec::new()),
                formulae: Default::default(),
                rows: language::local_block_contexts(&snapshot, viewport.lines.clone(), 256)
                    .into_iter()
                    .map(|block| RichLine {
                        code: block.in_fence && block.closed_fence,
                        block,
                        ..RichLine::default()
                    })
                    .collect(),
                elapsed: Duration::ZERO,
            });
            let diagram = editor.mermaid_at(1).unwrap();
            let heading = diagram.lines.end + 1;
            assert!(editor.viewport().lines.contains(&heading));
            // Before the expanded result arrives, painting must neither
            // reparse from the middle of the long fence nor swallow prose.
            let projection = editor.project_display_row(heading, 0).1;
            assert_eq!(projection.heading, 4);
            assert!(!projection.rich.code);
            assert!(!projection.rich.block.in_fence);

            editor.install_preview_edit(crate::media::PreviewBlock::Mermaid(diagram.lines), cx);
            assert_eq!(editor.viewport().lines, 0..20);
            editor.source_mode = true;
            assert_eq!(editor.viewport().lines, 0..20);
        });
    }
}
