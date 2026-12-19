//! Queue media from the next estimated screen without laying out that screen.
use super::*;
use crate::drawing::DrawingEmbed;

#[derive(Default)]
pub(super) struct ScrollDirection {
    previous: Option<(usize, usize, f32)>,
    upward: bool,
}

impl ScrollDirection {
    fn update(&mut self, position: ScrollPosition) -> bool {
        let anchor = (position.row, position.column, position.offset);
        if let Some(previous) = self.previous.replace(anchor)
            && anchor != previous
        {
            self.upward = anchor < previous;
        }
        self.upward
    }
}

impl Editor {
    /// Called after the final visible layout pass: cache request order is
    /// dispatch priority, and speculative requests may use only spare slots.
    pub(super) fn prefetch_media(&mut self, height: Pixels, cx: &App) {
        self.media_tasks
            .mark_visible(&self.images, &self.mermaid, &self.formulae);
        if self.source_mode || !self.is_markdown() {
            return;
        }
        let position = self.recovery_scroll();
        let upward = self.media_prefetch.update(position);
        let offset = self.scroll_offset_at(position);
        let page = f64::from(f32::from(height));
        let locate = |y| self.scroll_heights.locate(y).0;
        let mut range = if upward {
            locate(offset - page)..self.top
        } else {
            locate(offset + page)..locate(offset + 2. * page) + 1
        };
        let snapshot = self.buffer.snapshot();
        let Some(analysis) = self.display_analysis(&snapshot).filter(|a| !a.provisional) else {
            return;
        };
        range.start = range.start.max(analysis.viewport.lines.start);
        range.end = range.end.min(analysis.viewport.lines.end);
        let theme = self.diagram_theme(&self.document_theme(cx));
        // One bounded pass, closest first. Jump over folds and fenced bodies
        // rather than walking arbitrarily many zero-height source rows.
        for _ in 0..self.visible_rows {
            let Some(row) = (if upward {
                range.next_back()
            } else {
                range.next()
            }) else {
                break;
            };
            let skip = |range: &mut Range<usize>, lines: Range<usize>| {
                if upward {
                    range.end = range.end.min(lines.start);
                } else {
                    range.start = range.start.max(lines.end);
                }
            };
            if let Some(hidden) = self.hidden_section(row) {
                skip(&mut range, hidden);
                continue;
            }
            if let Some(formula) = self.display_math_at(&snapshot, row) {
                skip(&mut range, formula.lines.clone());
                if self.preview_edit_mode_at(formula.lines.start)
                    != Some(settings::PreviewEditMode::SourceOnly)
                    && let Some((source, _)) = formula.source(&snapshot)
                    && !source.is_empty()
                {
                    self.formulae.request(
                        &source,
                        self.typography.buffer_font_size,
                        theme.editor_text,
                    );
                }
                continue;
            }
            let Some(rich) = self.display_markdown_row(&snapshot, row) else {
                continue;
            };
            if rich.block.unverified {
                continue;
            }
            if let Some(lines) = rich
                .block
                .fence_lines
                .clone()
                .filter(|_| rich.block.closed_fence)
            {
                skip(&mut range, lines.clone());
                if self.preview_edit_mode_at(lines.start)
                    != Some(settings::PreviewEditMode::SourceOnly)
                    && let Some(diagram) = self.mermaid_at(row)
                {
                    self.mermaid
                        .prefetch(&diagram, &theme, &mut self.retired_images);
                }
                continue;
            }
            // Geometry-only analysis can have empty text; a long-line
            // viewport can also have text starting at a nonzero column.
            // Inspect the actual start without allocating ordinary prose.
            let line = snapshot.rope.line(row);
            if line.len_chars() > language::ROW_CHARS
                || rich.code
                || rich.block.in_fence
                || rich.block.indented_code
                || self.collapsed_properties_at(&snapshot, row).is_some()
                || self.editing_properties_at(row)
                || self.preview_edit_mode_at(row) == Some(settings::PreviewEditMode::SourceOnly)
            {
                continue;
            }
            let embed = (rich.block.table.is_none()
                && (rich.block.flow.image
                    || line.chars().find(|c| !c.is_whitespace()) == Some('!')))
            .then(|| rich.block.image_embed(&line.to_string()))
            .flatten();
            if embed.is_none() && line.chunks().any(|s| s.contains('$')) {
                if let Some(table) = &rich.block.table {
                    for cell in table.cells(&snapshot, row).into_iter().flatten() {
                        if snapshot
                            .rope
                            .byte_slice(cell.bytes.clone())
                            .chunks()
                            .any(|s| s.contains('$'))
                        {
                            let (base, _, projection) = self.project_cell(&cell);
                            self.prefetch_inline_math(base, projection, theme.editor_text);
                        }
                    }
                } else {
                    let (base, projection) = self.project_display_row(row, 0);
                    self.prefetch_inline_math(base, projection, theme.editor_text);
                }
            }
            let Some(embed) = embed else {
                continue;
            };
            match DrawingEmbed::for_image(&embed, self.path.as_deref()) {
                Some(Ok(drawing)) if self.embedded.is_none() => {
                    let _ = self.drawings.request(drawing.path, cx);
                }
                None => {
                    let _ = self.images.request(
                        &embed.destination,
                        self.path.as_deref(),
                        &mut self.retired_images,
                    );
                }
                Some(_) => {}
            }
        }
    }

    fn prefetch_inline_math(&mut self, base: usize, projection: language::Projection, ink: u32) {
        let editing = self.inline_edit_start(base);
        let font = self.typography.font_size(false, projection.heading).round() as u8;
        for (span, _, tex) in projection.inline_formulae() {
            if Some(span.start) != editing {
                self.formulae.request_inline(tex, font, ink);
            }
        }
    }
}
