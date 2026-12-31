//! Shared Markdown row metrics and marker painting for editable and read-only surfaces.
pub use crate::block_spacing::RowSpacing;
pub use crate::code_block::hidden_fence;
use editor_layout::TextLayout;
use gpui::*;
use language::{AlertKind, Alignment, Projection, RichLine};

/// The language belongs in the block footer, including for an empty block
/// whose opening fence also supplies its only visible row.
pub fn hide_fence_info(projection: &mut Projection, context: &language::BlockContext) {
    if context.closed_fence && context.fence == Some(language::FenceRole::Open) {
        projection.rich.text.clear();
        projection.rich.spans.clear();
        projection.glyphs.clear();
        projection.placeholder = None;
    }
}

pub(crate) fn alert_style(kind: AlertKind, theme: &theme::Theme) -> (ui::Icon, u32) {
    match kind {
        AlertKind::Note => (ui::Icon::Info, theme.accent),
        AlertKind::Tip => (ui::Icon::Lightbulb, theme.tip),
        AlertKind::Important => (ui::Icon::MessageSquareWarning, theme.important),
        AlertKind::Warning => (ui::Icon::Warning, theme.warning),
        AlertKind::Caution => (ui::Icon::OctagonAlert, theme.caution),
    }
}

pub(crate) fn alert_icon_width(font_size: u8) -> Pixels {
    // One em for the icon and half an em before the title.
    px(f32::from(font_size) * 1.5)
}

#[derive(Clone, Copy)]
pub(crate) struct TaskCheckbox {
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) checked: bool,
}

impl TaskCheckbox {
    pub(crate) fn paint(self, outline: gpui::Rgba, window: &mut Window) {
        let bounds = self.bounds;
        let side = bounds.size.width;
        let origin = bounds.origin;
        if self.checked {
            window.paint_quad(fill(bounds, rgb(0x007aff)).corner_radii(side * 0.16));
            let at = |x, y| origin + point(side * x, side * y);
            let mut tick = PathBuilder::stroke(side * 0.14);
            tick.move_to(at(0.21, 0.50));
            tick.line_to(at(0.42, 0.71));
            tick.line_to(at(0.79, 0.26));
            if let Ok(path) = tick.build() {
                window.paint_path(path, rgb(0xffffff));
            }
        } else {
            window.paint_quad(
                fill(bounds, rgba(0))
                    .corner_radii(side * 0.16)
                    .border_widths(px(1.))
                    .border_color(outline),
            );
        }
    }
}

fn list_marker_layout(
    marker: &str,
    window: &mut Window,
    theme: &theme::Theme,
    typography: &settings::Typography,
) -> TextLayout {
    // As in a chain, the final byte is a gap with its own advance. It is
    // outside the marker's interactive bounds, even for a multi-digit label.
    let text = format!("{marker} ");
    TextLayout::with_typography(
        &RichLine {
            spans: vec![language::Span {
                bytes: 0..text.len(),
                style: language::Style::ListMarker,
            }],
            text,
            ..Default::default()
        },
        0,
        false,
        false,
        px(f32::MAX),
        Alignment::Left,
        window,
        theme,
        typography,
    )
}

pub(crate) fn task_checkbox(
    projection: &Projection,
    layout: &TextLayout,
    origin: Point<Pixels>,
    marker_cell: Option<Bounds<Pixels>>,
) -> Option<(usize, TaskCheckbox)> {
    let (range, checked) = projection.task.as_ref()?;
    let (stop, cell) = if projection.bullet.as_deref() == Some(Projection::TASK_CELL) {
        (projection.bullet_start?, marker_cell?)
    } else {
        // In a chain such as "- - [x] item", the checkbox is in the body,
        // not in the outer bullet's gutter.
        let glyph = projection.glyphs.iter().find(|g| &g.source == range)?;
        let cell = layout
            .selection(glyph.display.clone(), origin)
            .into_iter()
            .next()?;
        (range.start, cell)
    };
    let side = cell.size.width.min(cell.size.height);
    let origin = point(cell.left(), cell.center().y - side / 2.);
    Some((
        stop,
        TaskCheckbox {
            bounds: Bounds::new(origin, size(side, side)),
            checked: *checked,
        },
    ))
}

pub(crate) fn marker_text_origin(
    origin: Point<Pixels>,
    marker: &TextLayout,
    layout: &TextLayout,
) -> Point<Pixels> {
    // Shapes share the body's visual row center; numbers share its text
    // baseline. A fallback font in the body can change either metric.
    let offset = if marker.has_bullets() {
        px(layout.line_height() - marker.line_height()) / 2.
    } else {
        layout.first_baseline() - marker.first_baseline()
    };
    origin + point(px(0.), offset)
}

pub(crate) struct RowPrefix {
    pub marker: Option<Box<TextLayout>>,
    pub indent: Pixels,
    pub quote_inset: Pixels,
}

/// One cache per layout pass. The shared number column must accommodate all
/// digits even in proportional fonts, without reshaping ten samples per row.
#[derive(Default)]
pub struct MarkerWidths(std::collections::HashMap<(usize, char), Pixels>);

impl MarkerWidths {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn layout(
        &mut self,
        projection: &Projection,
        row: usize,
        column: usize,
        source_mode: bool,
        width: Pixels,
        row_typography: &mut settings::Typography,
        source: impl Fn(usize) -> String,
        window: &mut Window,
        theme: &theme::Theme,
    ) -> RowPrefix {
        let style = row_typography.document;
        if source_mode {
            return RowPrefix {
                marker: None,
                indent: px(0.),
                quote_inset: px(0.),
            };
        }
        let block = &projection.rich.block;
        let anchor = block.flow.quote_list_item.filter(|_| projection.quote);
        let hanging = block
            .list_item
            .filter(|&item| item < row && anchor.is_none_or(|outer| item > outer.row))
            .map(|item| Projection::list_markers(&source(item), block.list_depth, true));
        let item_prefix = hanging.as_ref().unwrap_or(projection);
        row_typography.document.line_height = if projection.heading > 0 {
            style.line_height
        } else if item_prefix.bullet.is_some() && column == 0 {
            style.list_line_height.unwrap_or(style.line_height)
        } else if projection.quote_depth > 0 {
            style.quote_line_height.unwrap_or(style.line_height)
        } else {
            style.line_height
        };
        let (marker, marker_width) = if column == 0 {
            self.marker_column(
                item_prefix,
                block.ordered_list_digits,
                hanging.is_some(),
                row_typography,
                window,
                theme,
            )
        } else {
            (None, px(0.))
        };
        let column_width = px(f32::from(row_typography.buffer_font_size) / 2.);
        let quote_width = px(projection.quote_depth as f32 * style.quote_indent());
        let outer_columns = item_prefix.outer_quote_indent;
        // The quote follows the marker column, not editable body spaces.
        // Indentation inside the quote still belongs to its content.
        let outer = if let Some(item) = anchor {
            let parent = Projection::list_markers(&source(item.row), item.depth, false);
            let (_, advance) = self.marker_column(
                &parent,
                item.ordered_list_digits,
                true,
                row_typography,
                window,
                theme,
            );
            column_width * parent.indent as f32 + advance
        } else {
            column_width * outer_columns as f32
        };
        let inner = column_width * item_prefix.indent.saturating_sub(outer_columns) as f32;
        let indent = (outer + quote_width + inner + marker_width).min(width / 2.);
        RowPrefix {
            marker,
            indent,
            quote_inset: outer.min((indent - quote_width).max(px(0.))),
        }
    }

    /// A continuation or a quote uses exactly the marker column of the owning
    /// list item, including inline marker chains, without painting another bullet.
    fn marker_column(
        &mut self,
        prefix: &Projection,
        digits: usize,
        hanging: bool,
        typography: &settings::Typography,
        window: &mut Window,
        theme: &theme::Theme,
    ) -> (Option<Box<TextLayout>>, Pixels) {
        let Some(text) = prefix.bullet.as_deref() else {
            return (None, px(0.));
        };
        let marker = list_marker_layout(text, window, theme, typography);
        let mut marker_column = marker.unwrapped_width();
        if digits > 0
            && let Some(delimiter) = text.chars().last().filter(|c| matches!(c, '.' | ')'))
        {
            marker_column = *self.0.entry((digits, delimiter)).or_insert_with(|| {
                // Size the shared column once per digit count and delimiter.
                // Proportional fonts need not give every digit the same width.
                ('0'..='9')
                    .map(|digit| {
                        let mut sample = digit.to_string().repeat(digits);
                        sample.push(delimiter);
                        list_marker_layout(&sample, window, theme, typography).unwrapped_width()
                    })
                    .fold(px(0.), Pixels::max)
            });
        }
        if hanging && !prefix.rich.text.is_empty() {
            marker_column += TextLayout::with_typography(
                &prefix.rich,
                0,
                false,
                false,
                px(f32::MAX),
                Alignment::Left,
                window,
                theme,
                typography,
            )
            .unwrapped_width();
        }
        // The whole list shifts by one indentation character once the
        // separator is typed. The marker column already includes its gap.
        marker_column += px(f32::from(typography.buffer_font_size) / 2.);
        ((!hanging).then(|| Box::new(marker)), marker_column)
    }
}

pub(crate) fn row_theme(p: &Projection, theme: &theme::Theme, code: &theme::Theme) -> theme::Theme {
    if let Some(kind) = p.alert.filter(|_| p.alert_title) {
        theme::Theme {
            editor_text: alert_style(kind, theme).1,
            ..*theme
        }
    } else if p.rich.code {
        *code
    } else {
        *theme
    }
}

impl RowSpacing {
    /// Padding belongs to a code block. Paragraph margins can be shared with
    /// neighbours, and only the last wrapped chunk receives bottom padding.
    pub(crate) fn padding(
        &self,
        p: &Projection,
        row: usize,
        column: usize,
        source: bool,
        last_chunk: bool,
        style: &theme::DocumentStyle,
    ) -> (Pixels, Pixels, bool) {
        let mut top = self.list_item;
        let mut bottom = px(0.);
        let mut last = false;
        if !source
            && p.rich.code
            && let Some(lines) = &p.rich.block.fence_lines
        {
            let edge = |joined: bool| {
                px(f32::from(style.code_vertical_padding)
                    + if joined {
                        0.
                    } else {
                        f32::from(style.code_margin)
                    })
            };
            if column == 0 && row == lines.start + usize::from(lines.len() > 2) {
                top += edge(self.joined_before);
            }
            last = last_chunk && p.rich.block.closed_fence && row + 2 == lines.end;
            if last {
                bottom = edge(self.fence_joined_after);
            }
        }
        (top, bottom, last)
    }
}
