//! Shared Markdown drawing. Hosts supply row geometry, clipping and interaction
//! state, and insert their own overlays between the background and text passes.
use super::*;
use crate::markdown_layout::{self as md, alert_style};
use crate::surface::{PaintedRow, block_corners, block_selection_border};
use crate::table::{CELL_PADDING_X, CELL_PADDING_Y, fit_columns, measure_columns};
use editor_layout::TextLayout;
use language::{Alignment, Projection, TableInfo};

pub struct MarkdownRenderer<'a> {
    pub(super) theme: &'a theme::Theme,
    typography: &'a settings::Typography,
}

#[derive(Default)]
pub(crate) struct BlockPaint {
    pub embedded: bool,
    pub tint: Option<Hsla>,
    pub code_selected: bool,
    pub code_first: bool,
    pub code_last: bool,
    pub active_rule: bool,
}

impl<'a> MarkdownRenderer<'a> {
    pub fn new(theme: &'a theme::Theme, typography: &'a settings::Typography) -> Self {
        Self { theme, typography }
    }

    /// Shape the text inside the available column after list markers,
    /// numbering and editor controls have taken their space.
    pub(crate) fn layout_text(
        &self,
        p: &Projection,
        source: bool,
        width: Pixels,
        window: &mut Window,
        pending: Option<(usize, &str)>,
    ) -> (Pixels, TextLayout) {
        let padding = if p.rich.code && !source {
            px(f32::from(self.typography.document.code_padding))
        } else {
            px(0.)
        };
        let mut inset = padding;
        if p.alert_title {
            inset += md::alert_icon_width(self.typography.buffer_font_size);
        }
        let layout = TextLayout::with_pending_input(
            &p.rich,
            p.heading,
            source,
            p.alert_title,
            (width - inset - padding).max(px(20.)),
            Alignment::Left,
            window,
            self.theme,
            self.typography,
            pending,
        );
        (inset, layout)
    }

    pub(crate) fn table_layout(
        &self,
        p: &Projection,
        header: bool,
        width: Pixels,
        alignment: Alignment,
        window: &mut Window,
        pending: Option<(usize, &str)>,
    ) -> TextLayout {
        let mut typography = self.typography.clone();
        if let Some(height) = typography.document.table_line_height {
            typography.document.line_height = height;
        }
        TextLayout::with_pending_input(
            &p.rich,
            0,
            false,
            header,
            width,
            alignment,
            window,
            self.theme,
            &typography,
            pending.map(|(byte, text)| (p.source_to_display(byte), text)),
        )
    }

    pub fn fit_table(
        &self,
        table: &TableInfo,
        snapshot: &text::Snapshot,
        definitions: &language::Definitions,
        width: Pixels,
        window: &mut Window,
    ) -> Vec<Pixels> {
        let (natural, minimum) = measure_columns(table, snapshot, |cell, header| {
            let text = snapshot.rope.byte_slice(cell.bytes.clone()).to_string();
            let p = Projection::inline_with_definitions(&text, definitions);
            self.table_layout(&p, header, px(f32::MAX), Alignment::Left, window, None)
                .unwrapped_width()
        });
        // A read-only column has no horizontal table scroller.
        let available = f32::from(width).max(1.);
        let widths = fit_columns(&natural, &minimum, available);
        let scale = (available / widths.iter().sum::<f32>()).min(1.);
        widths.into_iter().map(|v| px(v * scale)).collect()
    }

    pub(crate) fn paint_table(
        &self,
        item: &PaintedRow,
        style: &BlockPaint,
        window: &mut Window,
        cx: &App,
    ) {
        let Some((table, column)) = &item.table else {
            return;
        };
        let theme = self.theme;
        let header = item.row == table.lines.start;
        let vertical_borders = settings::get(cx).table_vertical_borders;
        if style.tint.is_none()
            && (vertical_borders || style.embedded)
            && (header || !style.embedded)
        {
            window.paint_quad(fill(
                item.bounds,
                rgb(if header {
                    theme.table_header
                } else if (item.row - table.lines.start - 1).is_multiple_of(2) {
                    theme.table_alternate
                } else {
                    theme.table_body
                }),
            ));
        }
        let color = rgb(theme.table_border);
        // Each shared edge is painted once, not on both adjacent cells.
        // In horizontal-only mode, omit the outer bottom edge,
        // including a header-only table with no body rows.
        let last = item.merged.map_or(item.row, |(rect, _)| rect.bottom) + 1 == table.lines.end
            || (header && table.lines.end == table.delimiter_row() + 1);
        if vertical_borders || !last {
            let thickness = px(if header && !vertical_borders { 2. } else { 1. });
            window.paint_quad(fill(
                Bounds::new(
                    point(item.bounds.left(), item.bounds.bottom() - thickness),
                    size(item.bounds.size.width, thickness),
                ),
                color,
            ));
        }
        if header && vertical_borders {
            window.paint_quad(fill(
                Bounds::new(item.bounds.origin, size(item.bounds.size.width, px(1.))),
                color,
            ));
        }
        if vertical_borders {
            if item.merged.map_or(*column, |(rect, _)| rect.left) == 0 {
                window.paint_quad(fill(
                    Bounds::new(item.bounds.origin, size(px(1.), item.bounds.size.height)),
                    color,
                ));
            }
            window.paint_quad(fill(
                Bounds::new(
                    point(item.bounds.right() - px(1.), item.bounds.top()),
                    size(px(1.), item.bounds.size.height),
                ),
                color,
            ));
        }
    }

    pub(crate) fn paint_block(
        &self,
        item: &PaintedRow,
        style: &BlockPaint,
        yank_bytes: Option<&Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let theme = self.theme;
        let projection = &item.projection;
        if projection.quote && !style.embedded && style.tint.is_none() {
            window.paint_quad(fill(item.quote_paint_bounds(0), rgb(theme.quote)));
        }
        if projection.rich.code {
            let background = rgb(theme.code_block);
            let background = style
                .tint
                .map_or(background, |tint| background.blend(tint.into()));
            let (first, last) = (style.code_first, style.code_last);
            window.paint_quad(
                fill(
                    item.code_background_bounds(&self.typography.document),
                    background,
                )
                .corner_radii(block_corners(first, last))
                .border_widths(block_selection_border(
                    style.code_selected || style.embedded,
                    first,
                    last,
                ))
                .border_color(rgb(if style.code_selected {
                    theme.accent
                } else {
                    theme.border
                })),
            );
        }
        {
            let alert = projection.alert.map(|kind| alert_style(kind, theme));
            let quote_color = rgb(alert.map_or(theme.quote_border, |(_, color)| color));
            for depth in 0..projection.quote_depth {
                window.paint_quad(fill(
                    item.quote_border_bounds(depth, &theme.markdown),
                    quote_color,
                ));
            }
            if projection.alert_title
                && let Some((icon, _)) = alert
            {
                window
                    .paint_svg(
                        item.alert_icon_bounds(self.typography.buffer_font_size),
                        icon.path().into(),
                        None,
                        TransformationMatrix::default(),
                        quote_color.into(),
                        cx,
                    )
                    .ok();
            }
            if projection.rule {
                let body = item.rule_body_bounds();
                let active = style.active_rule;
                window.paint_quad(fill(
                    Bounds::new(
                        point(body.left(), body.center().y),
                        size(body.size.width, px(if active { 3. } else { 1. })),
                    ),
                    rgb(if active { theme.accent } else { theme.rule }),
                ));
            }
            if matches!(projection.heading, 1 | 2) {
                window.paint_quad(fill(
                    Bounds::new(
                        point(
                            item.section_number_origin().x,
                            item.bounds.bottom() - px(1.),
                        ),
                        size(item.bounds.size.width, px(1.)),
                    ),
                    rgb(theme.rule),
                ));
            }
        }
        if let (Some(label), Some(text)) = (&item.marker, &projection.bullet) {
            let origin = item.marker_text_origin(label);
            let yanked_marker = projection.bullet_start.is_some_and(|marker| {
                yank_bytes.is_some_and(|bytes| bytes.contains(&(item.source_byte + marker)))
            });
            if yanked_marker {
                window.paint_quad(fill(item.marker_bounds(), rgba(theme.vim_yank_background)));
            }
            if text != Projection::TASK_CELL {
                if yanked_marker && let Some(color) = theme.vim_yank_foreground {
                    label.paint_highlighted_text(
                        origin,
                        0..text.len(),
                        rgb(color).into(),
                        window,
                        cx,
                    );
                } else {
                    label.paint(origin, window, cx);
                }
            }
        }
    }

    pub(crate) fn paint_inline(
        &self,
        item: &PaintedRow,
        selected: Range<usize>,
        window: &mut Window,
    ) {
        let theme = self.theme;
        let projection = &item.projection;
        item.layout
            .paint_inline_background(item.origin, selected, window);
        for span in projection
            .rich
            .spans
            .iter()
            .filter(|s| s.style == language::Style::Highlight)
        {
            for rect in item.layout.selection(span.bytes.clone(), item.origin) {
                window.paint_quad(fill(rect, Hsla::from(rgb(theme.warning)).opacity(0.38)));
            }
        }
    }

    pub(crate) fn paint_text(
        &self,
        item: &PaintedRow,
        yank_bytes: Option<&Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let theme = self.theme;
        let projection = &item.projection;
        if let Some(number) = &item.section_number {
            number.paint_text(item.section_number_text_origin(number), window, cx);
        }
        if let Some(bytes) = yank_bytes
            && let Some(color) = theme.vim_yank_foreground
        {
            let range = projection.source_to_display(bytes.start.saturating_sub(item.source_byte))
                ..projection.source_to_display(bytes.end.saturating_sub(item.source_byte));
            item.layout
                .paint_highlighted_text(item.origin, range, rgb(color).into(), window, cx);
        } else {
            item.layout.paint_text(item.origin, window, cx);
        }
    }

    pub(crate) fn paint_checkbox(&self, item: &PaintedRow, window: &mut Window) {
        let theme = self.theme;
        if let Some((_, checkbox)) = item.task_checkbox(self.typography.buffer_font_size) {
            checkbox.paint(rgb(theme.muted), window);
        }
    }
}

/// A measured row waiting for its final origin and (for tables) the height
/// of the tallest cell. No editing state or document handle is needed.
pub struct ReadOnlyRow {
    item: PaintedRow,
    source: bool,
}

/// Keep only text and hit-test geometry after a virtual row has been drawn.
pub struct PaintedText {
    pub origin: Point<Pixels>,
    pub layout: Arc<TextLayout>,
    pub text: String,
}

impl MarkdownRenderer<'_> {
    #[allow(clippy::too_many_arguments)]
    pub fn read_only_row(
        &self,
        row: usize,
        p: Projection,
        width: Pixels,
        source: bool,
        spacing: &md::RowSpacing,
        markers: &mut md::MarkerWidths,
        line: impl FnOnce(usize) -> String,
        window: &mut Window,
    ) -> ReadOnlyRow {
        let mut typography = self.typography.clone();
        let prefix = markers.layout(
            &p,
            row,
            0,
            source,
            width,
            &mut typography,
            line,
            window,
            self.theme,
        );
        let theme = md::row_theme(&p, self.theme, self.theme);
        let (inset, layout) = MarkdownRenderer::new(&theme, &typography).layout_text(
            &p,
            source,
            width - prefix.indent,
            window,
            None,
        );
        let (top, bottom, last) = spacing.padding(&p, row, 0, source, true, &typography.document);
        let height = layout.height() + top + bottom;
        let mut item = PaintedRow::text(row, Arc::new(p), Arc::new(layout));
        item.marker = prefix.marker;
        item.origin = point(prefix.indent + inset, top);
        item.bounds = Bounds::new(
            point(prefix.quote_inset, px(0.)),
            size(width - prefix.quote_inset, height),
        );
        item.leading_gap = spacing.leading;
        item.code_last = last;
        ReadOnlyRow { item, source }
    }

    pub fn read_only_cell(
        &self,
        row: usize,
        column: usize,
        table: &TableInfo,
        p: Projection,
        width: Pixels,
        window: &mut Window,
    ) -> ReadOnlyRow {
        let layout = self.table_layout(
            &p,
            row == table.lines.start,
            (width - px(2. * CELL_PADDING_X)).max(px(1.)),
            table.alignments[column],
            window,
            None,
        );
        ReadOnlyRow {
            item: PaintedRow::cell(row, column, table, Arc::new(p), Arc::new(layout), width),
            source: false,
        }
    }
}

impl PaintedRow {
    pub(crate) fn cell(
        row: usize,
        column: usize,
        table: &TableInfo,
        projection: Arc<Projection>,
        layout: Arc<TextLayout>,
        width: Pixels,
    ) -> Self {
        let height = layout.height() + px(2. * CELL_PADDING_Y);
        Self {
            origin: point(px(CELL_PADDING_X), px(CELL_PADDING_Y)),
            bounds: Bounds::new(Point::default(), size(width, height)),
            table: Some((table.clone(), column)),
            ..Self::text(row, projection, layout)
        }
    }

    fn text(row: usize, projection: Arc<Projection>, layout: Arc<TextLayout>) -> Self {
        Self {
            layout,
            projection,
            row,
            marker: None,
            section_number: None,
            origin: Point::default(),
            bounds: Bounds::default(),
            leading_gap: px(0.),
            source_byte: 0,
            source_end: 0,
            column: 0,
            table: None,
            merged: None,
            diagram: None,
            image: None,
            toc: None,
            properties: None,
            formula: None,
            formula_source: false,
            code_last: false,
            language: None,
        }
    }
}

impl ReadOnlyRow {
    pub fn height(&self) -> Pixels {
        self.item.bounds.size.height
    }
    pub fn text_top(&self) -> Pixels {
        self.item.origin.y
    }
    pub fn projection(&self) -> &Projection {
        &self.item.projection
    }
    pub fn layout(&self) -> &TextLayout {
        &self.item.layout
    }

    pub fn place_media(&mut self, place: impl FnOnce(&Projection, &mut TextLayout)) {
        let layout = Arc::get_mut(&mut self.item.layout).expect("freshly shaped row");
        let before = layout.height();
        place(&self.item.projection, layout);
        self.item.bounds.size.height += layout.height() - before;
    }

    /// The host may supply a row background and draw its highlights beneath
    /// the glyphs, without having to reproduce Markdown decorations.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        self,
        bounds: Bounds<Pixels>,
        renderer: &MarkdownRenderer<'_>,
        tint: Option<Hsla>,
        selected: Range<usize>,
        window: &mut Window,
        cx: &mut App,
        highlights: impl FnOnce(&TextLayout, Point<Pixels>, &mut Window),
    ) -> PaintedText {
        let mut item = self.item;
        item.bounds.origin += bounds.origin;
        item.origin += bounds.origin;
        item.bounds.size.height = bounds.size.height;
        let style = BlockPaint {
            tint,
            code_first: item.code_first(),
            code_last: item.code_last,
            ..Default::default()
        };
        if item.table.is_some() {
            renderer.paint_table(&item, &style, window, cx);
        } else if !self.source {
            renderer.paint_block(&item, &style, None, window, cx);
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            renderer.paint_inline(&item, selected.clone(), window);
            highlights(&item.layout, item.origin, window);
            for rect in item
                .layout
                .selection_background(selected, item.origin, false)
            {
                window.paint_quad(fill(rect, rgba(renderer.theme.selection)));
            }
            renderer.paint_text(&item, None, window, cx);
            if !self.source {
                renderer.paint_checkbox(&item, window);
            }
        });
        PaintedText {
            origin: item.origin,
            layout: item.layout,
            text: Arc::unwrap_or_clone(item.projection).rich.text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, MarkdownRenderer, md};
    use gpui::{IntoElement, Point, TestAppContext, px, size};

    #[gpui::test]
    fn read_only_and_editable_markdown_share_geometry(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let text = "正文\n\n# 部署\n\n1. **构建**\n2. 测试\n\n- [x] 发布\n\n> [!TIP]\n> 监控\n\n| 参数 | 值 |\n| --- | ---: |\n| 数量 | 20 |\n\n~~~rust\nlet n = 20;\n~~~";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, text, cx));
        visual.draw(Point::default(), size(px(800.), px(900.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|window, cx| {
            let e = editor.read(cx);
            let snapshot = e.buffer.snapshot();
            let theme = theme::theme(cx);
            let renderer = MarkdownRenderer::new(&theme, &e.typography);
            let mut markers = md::MarkerWidths::default();
            for row in [2, 4, 5, 7, 9, 10, 12, 14, 17] {
                let mut cells = e.painted.iter().filter(|item| item.row == row).peekable();
                assert!(cells.peek().is_some(), "missing Markdown row {row}");
                for item in cells {
                    let p = (*item.projection).clone();
                    let width = item.bounds.size.width;
                    let measured = if let Some((table, col)) = &item.table {
                        renderer.read_only_cell(row, *col, table, p, width, window)
                    } else {
                        let spacing = e.block_spacing(&snapshot, row, 0, None, cx).unwrap();
                        renderer.read_only_row(
                            row,
                            p,
                            width,
                            false,
                            &spacing,
                            &mut markers,
                            |n| language::line_window(&snapshot, n, 0),
                            window,
                        )
                    };
                    let actual = measured.item;
                    assert_eq!(actual.origin + item.bounds.origin, item.origin, "row {row}");
                    assert_eq!(actual.bounds.size, item.bounds.size, "row {row}");
                    assert_eq!(actual.marker_width(), item.marker_width(), "row {row}");
                    assert_eq!(
                        actual.layout.first_baseline(),
                        item.layout.first_baseline(),
                        "row {row}"
                    );
                }
            }
        });
    }
}
