//! Local image previews, loaded off the UI thread with bounded decoding/cache.
use super::*;
use crate::drawing::DrawingEmbed;
use ::media::{LoadedImage, PreviewControls, PreviewOpen};
use editor_layout::TextLayout;
use language::{Alignment, ImageEmbed, ImageSyntax, RichLine};

enum ImageContent {
    Raster(LoadedImage),
    Drawing(drawing_ui::Preview),
}

impl ImageContent {
    fn natural(&self) -> (u32, u32) {
        match self {
            Self::Raster(image) => image.natural,
            Self::Drawing(preview) => preview.natural_size(),
        }
    }
}

pub(crate) struct ImagePaint {
    pub bounds: Bounds<Pixels>,
    content_bounds: Bounds<Pixels>,
    image: Option<ImageContent>,
    syntax: ImageSyntax,
    drawing_path: Option<PathBuf>,
    message: Option<TextLayout>,
    failed: bool,
    pub collapsed: bool,
    ui_scale: f32,
}

impl ImagePaint {
    pub(super) fn title(&self) -> Option<&str> {
        match &self.syntax {
            ImageSyntax::Html { title, .. } if !title.is_empty() => Some(title),
            _ => None,
        }
    }

    pub(super) fn link_at(&self, pointer: Point<Pixels>) -> Option<&str> {
        let ImageSyntax::Linked { target } = &self.syntax else {
            return None;
        };
        self.content_bounds.contains(&pointer).then_some(target)
    }

    pub(super) fn hover_controls(&self) -> Option<PreviewControls> {
        (!matches!(self.syntax, ImageSyntax::Linked { .. })).then(|| self.controls())
    }

    pub(super) fn open_target(&self) -> Option<media::PreviewOpenTarget> {
        if let Some(path) = &self.drawing_path {
            Some(media::PreviewOpenTarget::Drawing(path.clone()))
        } else if let Some(ImageContent::Raster(image)) = &self.image {
            Some(media::PreviewOpenTarget::Image(image.clone()))
        } else {
            None
        }
    }

    pub fn controls(&self) -> PreviewControls {
        PreviewControls {
            bounds: if self.image.is_some() {
                self.content_bounds
            } else {
                self.bounds
            },
            open: if self.drawing_path.is_some() {
                PreviewOpen::Drawing
            } else if matches!(self.image, Some(ImageContent::Raster(_))) {
                PreviewOpen::Expand
            } else {
                PreviewOpen::Unavailable
            },
            backdrop: self.image.is_some(),
            ui_scale: self.ui_scale,
        }
    }

    pub fn paint(&self, selected: bool, theme: &theme::Theme, window: &mut Window, cx: &mut App) {
        self.paint_content(selected, theme, window, cx);
        if let Some(controls) = self.hover_controls() {
            controls.paint(
                controls.bounds.contains(&window.mouse_position()),
                window,
                cx,
            );
        }
    }

    fn paint_content(
        &self,
        selected: bool,
        theme: &theme::Theme,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.failed {
            window.paint_quad(
                fill(self.bounds, rgb(theme.code_block))
                    .corner_radii(crate::surface::block_corners(true, true))
                    .border_widths(if selected {
                        crate::surface::block_selection_border(true, true, true)
                    } else {
                        px(1.).into()
                    })
                    .border_color(rgb(if selected {
                        theme.accent
                    } else {
                        theme.warning
                    })),
            );
        }
        if let Some(ImageContent::Drawing(preview)) = &self.image {
            preview.paint(self.content_bounds, window, cx);
        } else if let Some(ImageContent::Raster(image)) = &self.image {
            window
                .paint_image(
                    self.content_bounds,
                    self.content_bounds,
                    Corners::default(),
                    image.image.clone(),
                    0,
                    false,
                )
                .ok();
        } else if let Some(message) = &self.message {
            message.paint(self.content_bounds.origin, window, cx);
        }
        if selected && !self.failed {
            // Selection outlines the image without introducing a background,
            // including through transparent image pixels.
            window.paint_quad(
                fill(self.content_bounds, rgba(0x00000000))
                    .border_widths(crate::surface::block_selection_border(true, true, true))
                    .border_color(rgb(theme.accent)),
            );
        }
    }
}

impl Editor {
    pub(crate) fn begin_image_frame(&mut self) {
        self.images.begin_frame();
        self.drawings.begin_frame();
    }

    pub(crate) fn image_preview(
        &mut self,
        embed: &ImageEmbed,
        origin: Point<Pixels>,
        width: Pixels,
        window: &mut Window,
        theme: &theme::Theme,
        cx: &App,
    ) -> ImagePaint {
        let (result, drawing_path) = match DrawingEmbed::for_image(embed, self.path.as_deref()) {
            Some(_) if self.embedded.is_some() => {
                (Err(i18n::Message::new("drawing.markdown_nested")), None)
            }
            Some(Ok(drawing)) => {
                let path = drawing.path.clone();
                let preview = self
                    .drawing_preview(drawing, cx)
                    .map(|preview| preview.map(ImageContent::Drawing));
                // The drawing can be opened even when its frame preview is unavailable.
                (preview, Some(path))
            }
            Some(Err(error)) => (Err(error), None),
            None => (
                self.images
                    .request(
                        &embed.destination,
                        self.path.as_deref(),
                        &mut self.retired_images,
                    )
                    .map(|image| image.map(ImageContent::Raster)),
                None,
            ),
        };
        ImagePaint::layout(embed, result, drawing_path, origin, width, window, theme)
    }
}

impl ImagePaint {
    fn layout(
        embed: &ImageEmbed,
        result: Result<Option<ImageContent>, i18n::Message>,
        drawing_path: Option<PathBuf>,
        origin: Point<Pixels>,
        width: Pixels,
        window: &mut Window,
        theme: &theme::Theme,
    ) -> Self {
        let html = matches!(embed.syntax, ImageSyntax::Html { .. });
        let available = if html {
            width
        } else {
            (width - px(24.)).max(px(1.))
        };
        let left = |w: Pixels| {
            if matches!(
                embed.syntax,
                ImageSyntax::Html {
                    centered: false,
                    ..
                }
            ) {
                px(0.)
            } else {
                (width - w) / 2.
            }
        };
        match result {
            Ok(Some(image)) => {
                let (w, h) = embed.display_size(image.natural(), f32::from(available));
                ImagePaint {
                    ui_scale: f32::from(window.rem_size()) / 16.,
                    bounds: Bounds::new(origin, size(width, px(h + 24.))),
                    content_bounds: Bounds::new(
                        origin + point(left(px(w)), px(12.)),
                        size(px(w), px(h)),
                    ),
                    syntax: embed.syntax.clone(),
                    image: Some(image),
                    drawing_path,
                    message: None,
                    failed: false,
                    collapsed: true,
                }
            }
            result => {
                let failed = result.is_err();
                let message = match (&embed.syntax, result) {
                    (ImageSyntax::Html { alt, .. }, Err(_)) if !alt.is_empty() => alt.clone(),
                    (_, Err(error)) => error.to_string(),
                    _ => i18n::t!("media.loading").to_string(),
                };
                let (w, h) = match (html, embed.width, embed.height) {
                    (true, Some(w), Some(h)) => {
                        let (w, h) = embed.display_size((w, h), f32::from(available));
                        (px(w), px(h))
                    }
                    _ => (available, px(0.)),
                };
                let message = TextLayout::new(
                    &RichLine {
                        text: message,
                        ..Default::default()
                    },
                    0,
                    false,
                    false,
                    w,
                    if matches!(embed.syntax, ImageSyntax::Html { centered: true, .. }) {
                        Alignment::Center
                    } else {
                        Alignment::Left
                    },
                    window,
                    theme,
                );
                let h = h.max(message.height());
                ImagePaint {
                    syntax: embed.syntax.clone(),
                    ui_scale: f32::from(window.rem_size()) / 16.,
                    bounds: Bounds::new(origin, size(width, h + px(24.))),
                    content_bounds: Bounds::new(
                        origin + point(left(w), px(12.) + (h - message.height()) / 2.),
                        size(w, message.height()),
                    ),
                    image: None,
                    drawing_path,
                    message: Some(message),
                    failed,
                    collapsed: true,
                }
            }
        }
    }
}

impl markdown_paint::MarkdownRenderer<'_> {
    pub fn image(
        &self,
        embed: &ImageEmbed,
        result: Result<Option<LoadedImage>, i18n::Message>,
        width: Pixels,
        selected: bool,
        window: &mut Window,
    ) -> impl IntoElement + use<> {
        let theme = *self.theme;
        let mut image = ImagePaint::layout(
            embed,
            result.map(|value| value.map(ImageContent::Raster)),
            None,
            Point::default(),
            width,
            window,
            &theme,
        );
        let height = image.bounds.size.height;
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                image.bounds.origin = bounds.origin;
                image.content_bounds.origin += bounds.origin;
                image.paint_content(selected, &theme, window, cx);
            },
        )
        .w(width)
        .h(height)
    }
}

impl Editor {
    pub(crate) fn image_at(&self, row: usize) -> Option<ImageEmbed> {
        let snapshot = self.buffer.snapshot();
        if self.editing_properties_at(row) {
            return None;
        }
        if snapshot.rope.line(row).len_chars() > language::ROW_CHARS {
            return None;
        }
        let source = language::line_window(&snapshot, row, 0);
        if !source.trim_start().starts_with(['!', '[', '<']) {
            return None;
        }
        if self.input_formula_at(&snapshot, row).is_some() {
            return None;
        }
        let context = self.edit_block_context(&snapshot, row);
        if context.unverified || context.in_fence {
            return None;
        }
        context.image_embed(&source)
    }

    pub(crate) fn in_image_preview(&self, position: usize) -> bool {
        let row = self.buffer.rope().char_to_line(position);
        !self.source_mode
            && self.preview_edit_mode_at(row).is_none()
            && self.image_at(row).is_some()
    }

    /// Images are atomic navigation targets. EOF on an image's source line
    /// is not an outside caret; only a following source line is.
    pub(crate) fn skip_image_previews(&self, mut position: usize, forward: bool) -> Option<usize> {
        let rope = self.buffer.rope();
        while self.in_image_preview(position) {
            let row = rope.char_to_line(position);
            let next = if forward {
                if row + 1 == rope.len_lines() {
                    return None;
                }
                rope.line_to_char(row + 1)
            } else {
                if row == 0 {
                    return None;
                }
                self.line_end(row - 1)
            };
            position = self.skip_block_separators(next, forward);
        }
        Some(position)
    }
}

#[cfg(test)]
mod tests {
    #[gpui::test]
    fn down_past_final_image_has_a_visible_caret_and_undoable_input_line(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::Editor;
        use gpui::{IntoElement, point, px, size};
        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            for image in ["![架构图](missing.png)", "![[missing.png|200]]"] {
                for existing_line in [false, true] {
                    let source =
                        format!("前面{eol}{image}{}", if existing_line { eol } else { "" });
                    let (editor, visual) = cx.add_window_view(|window, cx| {
                        let mut editor = Editor::with_contents(None, &source, cx);
                        editor.cursor = 2;
                        editor.anchor = 2;
                        window.focus(&editor.focus, cx);
                        editor
                    });
                    visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                        editor.clone().into_any_element()
                    });
                    visual.simulate_keystrokes("down");
                    visual.update(|_, cx| {
                        let e = editor.read(cx);
                        assert!(e.in_image_preview(e.cursor));
                        assert!(e.selection().is_empty());
                        assert_eq!(e.buffer.rope().to_string(), source);
                    });
                    visual.simulate_keystrokes("down");
                    visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                        editor.clone().into_any_element()
                    });
                    visual.update(|_, cx| {
                        let e = editor.read(cx);
                        assert!(!e.in_image_preview(e.cursor));
                        assert_eq!(e.buffer.rope().char_to_line(e.cursor), 2);
                        let row = e.painted.iter().find(|row| row.row == 2).unwrap();
                        assert!(row.contains(e.buffer.rope().char_to_byte(e.cursor)));
                        assert!(row.image.is_none());
                        assert_eq!(
                            e.buffer.rope().to_string(),
                            format!("前面{eol}{image}{eol}")
                        );
                    });
                    visual.simulate_input("after");
                    visual.update(|_, cx| {
                        assert_eq!(
                            editor.read(cx).buffer.rope().to_string(),
                            format!("前面{eol}{image}{eol}after")
                        );
                    });
                    for _ in "after".chars() {
                        visual.simulate_keystrokes("ctrl-z");
                    }
                    if !existing_line {
                        visual.simulate_keystrokes("ctrl-z");
                    }
                    visual.update(|_, cx| {
                        let e = editor.read(cx);
                        assert_eq!(e.buffer.rope().to_string(), source);
                        assert!(!e.in_image_preview(e.cursor));
                    });
                }
            }
        }
    }

    #[gpui::test]
    fn consecutive_image_navigation_and_eof_boundaries_do_not_hide_caret(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::Editor;
        use gpui::AppContext;
        for suffix in ["", "\nafter"] {
            let source = format!("before\n![[a.png]]\n![[b.png]]{suffix}");
            let editor = cx.new(|cx| Editor::with_contents(None, &source, cx));
            editor.update(cx, |e, cx| {
                e.cursor = 6;
                e.anchor = 6;
                e.move_cursor(e.visual_step(true), false, cx);
                assert_eq!(e.cursor, e.buffer.rope().line_to_char(1));
                e.move_cursor(e.visual_step(true), false, cx);
                assert_eq!(e.cursor, e.buffer.rope().line_to_char(2));
                if !suffix.is_empty() {
                    e.move_cursor(e.visual_step(true), false, cx);
                    assert_eq!(e.cursor, e.buffer.rope().line_to_char(3));
                    e.move_cursor(e.visual_step(false), false, cx);
                    assert_eq!(e.cursor, e.buffer.rope().line_to_char(2));
                }
                assert_eq!(e.buffer.rope().to_string(), source);
                // Shift navigation may select the entire trailing image, but
                // must never insert a newline or change the source.
                e.move_cursor(e.buffer.rope().len_chars(), true, cx);
                assert_eq!(e.selection().end, e.buffer.rope().len_chars());
                assert_eq!(e.buffer.rope().to_string(), source);
            });
        }
    }

    #[gpui::test]
    fn image_exit_preserves_source_mode_and_selection(cx: &mut gpui::TestAppContext) {
        use crate::Editor;
        use gpui::AppContext;
        let source = "before\n![[a.png]]";
        let editor = cx.new(|cx| Editor::with_contents(None, source, cx));
        editor.update(cx, |e, cx| {
            e.cursor = 6;
            e.anchor = 0;
            assert!(!e.exit_trailing_preview(cx));
            e.anchor = e.cursor;
            e.source_mode = true;
            assert!(!e.exit_trailing_preview(cx));
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }

    #[gpui::test]
    fn background_load_relayouts_preview_and_reuses_cache(cx: &mut gpui::TestAppContext) {
        use crate::Editor;
        use gpui::{IntoElement, Keystroke, MouseButton, MouseDownEvent, point, px, size};
        cx.update(theme::init);
        let directory = tempfile::tempdir().unwrap();
        image::RgbImage::new(800, 400)
            .save(directory.path().join("image.png"))
            .unwrap();
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, "![[image.png|200x100]]\nafter\n", cx);
            editor.path = Some(directory.path().join("note.md"));
            editor
        });
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.update(visual, |editor, cx| editor.poll_media(cx));
        visual.run_until_parked();
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            let row = &editor.painted[0];
            let preview = row.image.as_ref().unwrap();
            assert!(preview.image.is_some());
            assert_eq!(preview.content_bounds.size, size(px(200.), px(100.)));
            assert_eq!(preview.bounds.size.height, px(124.));
            assert_eq!(preview.content_bounds.top(), preview.bounds.top() + px(12.));
            assert_eq!(preview.controls().bounds, preview.content_bounds);
            assert_eq!(row.bounds, preview.bounds);
            assert_eq!(
                editor.painted[1].bounds.top() - preview.bounds.bottom(),
                px(f32::from(theme::LIGHT.markdown.image_margin))
            );
            assert_eq!(
                editor.buffer.rope().to_string(),
                "![[image.png|200x100]]\nafter\n"
            );
        });
        editor.update(visual, |editor, _| {
            // Drawing again reuses the completed cache entry, not another job.
            assert!(editor.images.next_job().is_none());
        });
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                let controls = editor.painted[0].image.as_ref().unwrap().controls();
                let position = controls
                    .button_bounds(::media::PreviewButton::Open)
                    .center();
                assert!(editor.media_mouse_down(
                    &MouseDownEvent {
                        button: MouseButton::Left,
                        position,
                        click_count: 1,
                        ..Default::default()
                    },
                    window,
                    cx,
                ));
                assert!(editor.mermaid_inspector.is_some());
                for key in ["+", "-", "0", "1", "a"] {
                    assert!(editor.inspector_key(&Keystroke::parse(key).unwrap(), cx));
                }
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    "![[image.png|200x100]]\nafter\n"
                );
                assert!(editor.inspector_key(&Keystroke::parse("escape").unwrap(), cx));
            });
        });
        visual.run_until_parked();
        visual.update(|_, cx| assert!(editor.read(cx).mermaid_inspector.is_none()));
    }
}
