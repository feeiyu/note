use super::*;
use crate::layout::TextLayout;
use gpui::prelude::*;
use language::{AlertKind, Alignment, Projection, ROW_CHARS, RichLine, TableInfo};

const DIAGRAM_FOOTER_GAP: f32 = 8.;

// Every measured table row includes all its columns, even when clipped.
fn visible_tables(rows: &[PaintedRow]) -> impl Iterator<Item = Bounds<Pixels>> + '_ {
    rows.chunk_by(|a, b| {
        a.table.as_ref().map(|(t, _)| t.lines.start) == b.table.as_ref().map(|(t, _)| t.lines.start)
    })
    .filter_map(|group| {
        let first = group.first()?;
        first.table.as_ref()?;
        Some(first.bounds.union(&group.last()?.bounds))
    })
}

fn alert_style(kind: AlertKind, theme: &theme::Theme) -> (ui::Icon, u32) {
    match kind {
        AlertKind::Note => (ui::Icon::Info, theme.accent),
        AlertKind::Tip => (ui::Icon::Lightbulb, theme.tip),
        AlertKind::Important => (ui::Icon::MessageSquareWarning, theme.important),
        AlertKind::Warning => (ui::Icon::Warning, theme.warning),
        AlertKind::Caution => (ui::Icon::OctagonAlert, theme.caution),
    }
}

fn alert_icon_width(font_size: u8) -> Pixels {
    // One em for the icon and half an em before the title.
    px(f32::from(font_size) * 1.5)
}

fn formula_selection_outline(bounds: Bounds<Pixels>, theme: &theme::Theme) -> PaintQuad {
    outline(bounds, rgb(theme.accent), BorderStyle::Solid)
}

pub(crate) fn block_corners(first: bool, last: bool) -> gpui::Corners<Pixels> {
    gpui::Corners {
        top_left: px(if first { 8. } else { 0. }),
        top_right: px(if first { 8. } else { 0. }),
        bottom_left: px(if last { 8. } else { 0. }),
        bottom_right: px(if last { 8. } else { 0. }),
    }
}

pub(crate) fn block_selection_border(
    selected: bool,
    first: bool,
    last: bool,
) -> gpui::Edges<Pixels> {
    let width = if selected { 1. } else { 0. };
    gpui::Edges {
        top: px(if first { width } else { 0. }),
        right: px(width),
        bottom: px(if last { width } else { 0. }),
        left: px(width),
    }
}

impl Editor {
    /// Source byte range and replacement for the painted checkbox under the pointer.
    pub(crate) fn task_at(&self, pointer: Point<Pixels>) -> Option<(Range<usize>, &'static str)> {
        if self.source_mode || !self.bounds.is_some_and(|bounds| bounds.contains(&pointer)) {
            return None;
        }
        self.painted.iter().find_map(|item| {
            let (range, _) = item.projection.task.as_ref()?;
            let (_, checkbox) = item.task_checkbox(self.typography.buffer_font_size)?;
            checkbox.bounds.contains(&pointer).then_some((
                item.source_byte + range.start..item.source_byte + range.end,
                if checkbox.checked { "[ ]" } else { "[x]" },
            ))
        })
    }

    pub(super) fn link_at(&self, pointer: Point<Pixels>) -> Option<markdown_link::Target> {
        if self.source_mode || !self.bounds.is_some_and(|bounds| bounds.contains(&pointer)) {
            return None;
        }
        let destination = self
            .painted
            .iter()
            .find_map(|row| row.image.as_ref()?.link_at(pointer))
            .or_else(|| {
                self.displayed_link_at(pointer)
                    .map(|link| link.destination.as_str())
            })?;
        let target = markdown_link::Target::parse(destination)?;
        // Embedded sticky notes do not own a document tab or a relative file base.
        (!matches!(target, markdown_link::Target::Document(..)) || self.embedded.is_none())
            .then_some(target)
    }

    pub(crate) fn footnote_at(&self, pointer: Point<Pixels>) -> Option<usize> {
        // Rebased snapshots can retain old definition rows until the worker
        // finishes. Never navigate to an address from a different revision.
        self.analysis
            .as_ref()
            .filter(|a| !a.provisional && a.revision == self.buffer.snapshot().revision)?;
        self.displayed_link_at(pointer)?
            .source_row
            .filter(|&row| row < self.buffer.rope().len_lines())
    }

    fn displayed_link_at(&self, pointer: Point<Pixels>) -> Option<&language::Link> {
        if self.source_mode || !self.bounds.is_some_and(|bounds| bounds.contains(&pointer)) {
            return None;
        }
        self.painted.iter().find_map(|item| {
            if !item.bounds.contains(&pointer) {
                return None;
            }
            item.projection.links.iter().find(|link| {
                item.layout
                    .selection(link.display.clone(), item.origin)
                    .iter()
                    .any(|bounds| bounds.contains(&pointer))
            })
        })
    }

    fn code_block_selected(&self, block: &language::BlockContext) -> bool {
        block.closed_fence
            && block
                .fence_lines
                .as_ref()
                .is_some_and(|lines| self.fenced_lines_selected(lines))
    }

    fn fenced_lines_selected(&self, lines: &Range<usize>) -> bool {
        let selection = self.selection();
        !self.source_mode
            && !selection.is_empty()
            && !lines.is_empty()
            && selection.start <= self.buffer.rope().line_to_char(lines.start)
            && selection.end >= self.line_end(lines.end - 1)
    }
}

pub(crate) struct PaintedRow {
    pub layout: Arc<TextLayout>,
    pub projection: Arc<Projection>,
    /// Shaped list marker plus one space; shared by paint, caret and selection.
    pub(crate) marker: Option<Box<TextLayout>>,
    /// A visual heading prefix, separate from the editable text layout.
    pub(crate) section_number: Option<Box<TextLayout>>,
    pub origin: Point<Pixels>,
    pub bounds: Bounds<Pixels>,
    pub(super) leading_gap: Pixels,
    pub source_byte: usize,
    pub source_end: usize,
    pub row: usize,
    pub column: usize,
    pub table: Option<(TableInfo, usize)>,
    pub diagram: Option<crate::mermaid::DiagramPaint>,
    pub image: Option<crate::images::ImagePaint>,
    pub(super) toc: Option<Box<crate::toc::Toc>>,
    pub(super) properties: Option<Box<crate::front_matter::Card>>,
    pub formula: Option<Box<crate::display_math::FormulaPaint>>,
    /// This row was laid out as literal LaTeX, not as a Markdown block.
    pub formula_source: bool,
    /// Last visible chunk of a fenced code block.
    pub code_last: bool,
    /// A projected language label; only the active editor owns source carets.
    pub language: Option<bool>,
}

struct PreparedSurface {
    bounds: Bounds<Pixels>,
    rows: Vec<PaintedRow>,
    #[cfg(any(test, feature = "benchmarks"))]
    preparation_time: Duration,
}

impl PaintedRow {
    pub(super) fn flow_top(&self) -> Pixels {
        self.bounds.top() - self.leading_gap
    }

    fn section_number_text_origin(&self, number: &TextLayout) -> Point<Pixels> {
        self.section_number_origin()
            + point(
                px(0.),
                self.layout.first_baseline() - number.first_baseline(),
            )
    }

    fn section_number_origin(&self) -> Point<Pixels> {
        self.origin
            - point(
                self.section_number
                    .as_deref()
                    .map_or(px(0.), TextLayout::unwrapped_width),
                px(0.),
            )
    }

    fn marker_origin(&self) -> Point<Pixels> {
        self.section_number_origin() - point(self.marker_width(), px(0.))
    }

    pub(crate) fn marker_width(&self) -> Pixels {
        self.marker
            .as_deref()
            .map_or(px(0.), TextLayout::unwrapped_width)
    }

    fn marker_bounds(&self) -> Bounds<Pixels> {
        Bounds::new(
            self.marker_origin(),
            size(self.marker_width(), px(self.layout.line_height())),
        )
    }

    /// The marker's caret stop and the exact square used for paint and hit testing.
    fn task_checkbox(&self, font_size: u8) -> Option<(usize, TaskCheckbox)> {
        let (range, checked) = self.projection.task.as_ref()?;
        let (stop, cell) = if self.projection.bullet.as_deref() == Some(Projection::TASK_CELL) {
            self.marker.as_ref()?;
            (self.projection.bullet_start?, self.marker_bounds())
        } else {
            // In a chain such as "- - [x] item", the checkbox is in the body,
            // not in the outer bullet's gutter.
            let glyph = self.projection.glyphs.iter().find(|g| &g.source == range)?;
            let cell = self
                .layout
                .selection(glyph.display.clone(), self.origin)
                .into_iter()
                .next()?;
            (range.start, cell)
        };
        let side = px((f32::from(font_size) * 0.8).round())
            .min(cell.size.width)
            .min(cell.size.height);
        let origin = point(cell.left(), cell.center().y - side / 2.);
        Some((
            self.source_byte + stop,
            TaskCheckbox {
                bounds: Bounds::new(origin, size(side, side)),
                checked: *checked,
            },
        ))
    }

    fn marker_text_origin(&self, marker: &TextLayout) -> Point<Pixels> {
        // Shapes share the body's visual row center; numbers share its text
        // baseline. A fallback font in the body can change either metric.
        let offset = if marker.has_bullets() {
            px(self.layout.line_height() - marker.line_height()) / 2.
        } else {
            self.layout.first_baseline() - marker.first_baseline()
        };
        self.marker_origin() + point(px(0.), offset)
    }

    pub(super) fn alert_icon_bounds(&self, font_size: u8) -> Bounds<Pixels> {
        let side = px(f32::from(font_size));
        Bounds::new(
            self.origin
                + point(
                    -alert_icon_width(font_size),
                    (px(self.layout.line_height()) - side) / 2.,
                ),
            size(side, side),
        )
    }

    /// Only quote levels that continue across a paragraph gap paint into it.
    pub(super) fn quote_paint_bounds(&self, depth: usize) -> Bounds<Pixels> {
        let mut bounds = self.bounds;
        if let language::RowBoundary::BlockGap { quote_depth, .. } =
            self.projection.rich.block.flow.before
            && depth < quote_depth
        {
            bounds.origin.y -= self.leading_gap;
            bounds.size.height += self.leading_gap;
        }
        bounds
    }

    pub(crate) fn quote_border_bounds(
        &self,
        depth: usize,
        style: &theme::DocumentStyle,
    ) -> Bounds<Pixels> {
        let mut bounds = self.quote_paint_bounds(depth);
        bounds.origin.x += px(depth as f32 * style.quote_indent());
        bounds.size.width = px(f32::from(style.quote_border_width));
        bounds
    }

    pub(crate) fn code_background_bounds(&self, style: &theme::DocumentStyle) -> Bounds<Pixels> {
        if !self.projection.rich.code {
            let inset = px(self.projection.quote_depth as f32 * style.quote_indent());
            return Bounds::new(
                self.bounds.origin + point(inset, px(0.)),
                size(
                    (self.bounds.size.width - inset).max(px(0.)),
                    self.bounds.size.height,
                ),
            );
        }
        // External spacing might belong to another source row. Build the
        // painted box from its text and internal padding, never from a margin.
        let padding = px(f32::from(style.code_vertical_padding));
        let top = if self.code_first() { padding } else { px(0.) };
        let bottom = if self.code_last { padding } else { px(0.) };
        let x = self.origin.x - px(f32::from(style.code_padding));
        Bounds::new(
            point(x, self.origin.y - top),
            size(
                (self.bounds.right() - x).max(px(0.)),
                self.layout.height() + top + bottom,
            ),
        )
    }

    pub fn contains(&self, byte: usize) -> bool {
        self.language != Some(false) && byte >= self.source_byte && byte <= self.source_end
    }
    pub fn is_preview(&self) -> bool {
        self.formula
            .as_ref()
            .is_some_and(|formula| formula.collapsed())
            || self.image.as_ref().is_some_and(|image| image.collapsed)
            || self.toc.is_some()
            || self.properties.is_some()
            || self
                .diagram
                .as_ref()
                .is_some_and(|diagram| diagram.collapsed)
    }

    fn shows_text_caret(&self, block: bool) -> bool {
        !(self.is_preview() || block && self.projection.rule)
    }

    pub fn position(&self, byte: usize) -> Point<Pixels> {
        self.position_at_wrap(byte, false)
    }

    pub(super) fn position_at_wrap(&self, byte: usize, wrap_end: bool) -> Point<Pixels> {
        if let Some(rule) = self.projection.rule_source() {
            let body = self.rule_body_bounds();
            return point(
                if byte >= self.source_byte + rule.end {
                    body.right() - px(2.)
                } else {
                    body.left()
                },
                body.top(),
            );
        }
        if self.marker.is_some()
            && self.projection.bullet_start == byte.checked_sub(self.source_byte)
        {
            return self.marker_origin();
        }
        self.origin
            + self.layout.position_at_wrap(
                self.projection
                    .source_to_display(byte.saturating_sub(self.source_byte)),
                wrap_end,
            )
    }
    pub(super) fn selection_background(&self, selected: &Range<usize>) -> Vec<Bounds<Pixels>> {
        if selected.is_empty()
            || selected.end <= self.source_byte
            || selected.start > self.source_end
        {
            return Vec::new();
        }
        if self
            .formula
            .as_ref()
            .is_some_and(|formula| formula.collapsed())
        {
            return vec![self.bounds];
        }
        if self.is_preview() {
            return Vec::new();
        }
        let range = self
            .projection
            .source_to_display(selected.start.saturating_sub(self.source_byte))
            ..self
                .projection
                .source_to_display(selected.end.saturating_sub(self.source_byte));
        if self.projection.rule && !range.is_empty() {
            return vec![self.rule_body_bounds()];
        }
        let mut rects = self.layout.selection_background(
            range,
            self.origin,
            self.table.is_none() && selected.end > self.source_end,
        );
        if self.marker.is_some()
            && let Some(marker) = self.projection.bullet_start
            && selected.start <= self.source_byte + marker
            && selected.end > self.source_byte + marker
        {
            let marker = self.marker_bounds();
            if let Some(first) = rects.first_mut()
                && first.top() == marker.top()
                && first.left() == marker.right()
            {
                first.origin.x = marker.left();
                first.size.width += marker.size.width;
            } else {
                rects.insert(0, marker);
            }
        }
        rects
    }

    pub fn index_at(&self, point: Point<Pixels>) -> usize {
        self.cursor_index_at(point, false)
    }

    fn rule_body_bounds(&self) -> Bounds<Pixels> {
        Bounds::new(
            self.origin,
            size(
                (self.bounds.right() - self.origin.x).max(px(2.)),
                px(self.layout.line_height()),
            ),
        )
    }

    pub(super) fn cursor_index_at(&self, point: Point<Pixels>, block: bool) -> usize {
        if let Some(rule) = self.projection.rule_source() {
            let after = !block && point.x >= self.rule_body_bounds().center().x;
            return self.source_byte + if after { rule.end } else { rule.start };
        }
        if let Some((range, bounds)) = self
            .layout
            .inline_preview_bounds(self.origin)
            .find(|(_, b)| b.contains(&point))
        {
            return self.source_byte
                + if block || point.x < bounds.center().x {
                    range.start
                } else {
                    range.end
                };
        }
        if let Some(formula) = &self.formula
            && (formula.collapsed() || formula.bounds.contains(&point))
        {
            return formula.edit_byte;
        }
        if self.marker.is_some()
            && let Some(marker) = self.projection.bullet_start
            && point.x < self.section_number_origin().x
            && point.y < self.origin.y + px(self.layout.line_height())
        {
            return self.source_byte + marker;
        }
        if self.section_number.is_some()
            && point.x < self.origin.x
            && point.y < self.origin.y + px(self.layout.line_height())
        {
            return self.source_byte + self.projection.display_to_source(0);
        }
        if self.image.as_ref().is_some_and(|image| image.collapsed) {
            return self.source_byte;
        }
        if let Some(diagram) = &self.diagram
            && diagram.bounds.contains(&point)
        {
            return diagram.diagram.bytes.end;
        }
        self.source_byte
            + self
                .projection
                .display_to_source(self.layout.cursor_index_at(point - self.origin, block))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TaskCheckbox {
    bounds: Bounds<Pixels>,
    checked: bool,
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
    TextLayout::with_typography(
        &RichLine {
            text: format!("{marker} "),
            spans: vec![language::Span {
                bytes: 0..marker.len(),
                style: language::Style::ListMarker,
            }],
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

pub(crate) struct ScrollbarDrag {
    last_pointer: Pixels,
}

/// Shared geometry keeps pointer mapping aligned with the painted thumb.
struct Scrollbar {
    track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    max_offset: f64,
}

pub(crate) const SCROLLBAR_TRACK_WIDTH: f32 = 12.;

impl Scrollbar {
    fn new(bounds: Bounds<Pixels>, offset: f64, max_offset: f64) -> Self {
        let height = bounds.size.height.max(px(0.));
        let content_height = max_offset + f64::from(f32::from(height));
        let fraction = if content_height > 0. {
            f64::from(f32::from(height)) / content_height
        } else {
            1.
        };
        let thumb_height = (height * fraction as f32).max(px(25.)).min(height);
        let progress = if max_offset > 0. {
            (offset / max_offset).clamp(0., 1.) as f32
        } else {
            0.
        };
        let track = Bounds::new(
            point(bounds.right() - px(SCROLLBAR_TRACK_WIDTH), bounds.top()),
            size(px(SCROLLBAR_TRACK_WIDTH), height),
        );
        let thumb = Bounds::new(
            point(
                track.left(),
                track.top() + (height - thumb_height) * progress.clamp(0., 1.),
            ),
            size(track.size.width, thumb_height),
        );
        Self {
            track,
            thumb,
            max_offset,
        }
    }

    fn progress(&self, pointer: Pixels, grab_offset: Pixels) -> f32 {
        let travel = self.track.size.height - self.thumb.size.height;
        if travel <= px(0.) {
            return 0.;
        }
        ((pointer - self.track.top() - grab_offset) / travel).clamp(0., 1.)
    }

    fn scrollable(&self) -> bool {
        self.max_offset > 0. && self.track.size.height > self.thumb.size.height
    }
}

impl Editor {
    fn scrollbar_visible(&self) -> bool {
        self.scrollbar_visibility.recent
            || self.scrollbar_visibility.hovered
            || self.scrollbar_drag.is_some()
    }

    fn show_scrollbar(&mut self, cx: &mut Context<Self>) {
        self.scrollbar_visibility.recent = true;
        // Replacing the task cancels the previous deadline. Idle editors do not
        // need a continuous repaint loop just to hide their scrollbar.
        self.scrollbar_visibility.hide_task = Some(cx.spawn(async move |editor, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            editor
                .update(cx, |editor, cx| {
                    editor.scrollbar_visibility.recent = false;
                    cx.notify();
                })
                .ok();
        }));
        cx.notify();
    }

    fn hover_scrollbar(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if self.scrollbar_visibility.hovered != hovered {
            self.scrollbar_visibility.hovered = hovered;
            self.show_scrollbar(cx);
        }
    }

    fn scrollbar(&self, bounds: Bounds<Pixels>) -> Scrollbar {
        // The text keeps its top padding for block controls, but the scrollbar
        // starts at the viewport edge immediately below the tab/search strip.
        let padding = if self.embedded.is_some() {
            px(0.)
        } else {
            self.panes.vertical_padding()
        };
        let track_bounds = Bounds::new(
            bounds.origin - point(px(0.), padding),
            size(bounds.size.width, bounds.size.height + padding),
        );
        let leading = self.leading_space(bounds.size.height);
        Scrollbar::new(
            track_bounds,
            self.scroll_offset() + leading,
            self.max_scroll_offset(bounds.size.height) + leading,
        )
    }

    fn scroll_offset(&self) -> f64 {
        self.scroll_offset_at(self.scroll_position())
    }

    fn scroll_to_offset(&mut self, offset: f64, cx: &mut Context<Self>) {
        self.set_scroll_offset(offset);
        self.pending_scroll = None;
        self.caret_reveal = None;
        self.request_analysis(false);
        cx.notify();
    }

    fn record_height(&mut self, row: usize, column: usize, height: f32, chunks: usize) {
        self.scroll_heights
            .record(row, column / ROW_CHARS, height as f64, chunks);
    }

    fn scroll_from_pointer(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(drag), Some(bounds)) = (&mut self.scrollbar_drag, self.bounds) else {
            return;
        };
        let delta = position.y - drag.last_pointer;
        drag.last_pointer = position.y;
        let scrollbar = self.scrollbar(bounds);
        if delta != px(0.) && scrollbar.scrollable() {
            let travel = scrollbar.track.size.height - scrollbar.thumb.size.height;
            let offset = self.scroll_offset() + f64::from(delta / travel) * scrollbar.max_offset;
            self.scroll_to_offset(offset, cx);
        }
    }

    fn pointer_drag_events(&self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity().downgrade();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            entity
                .update(cx, |editor, cx| {
                    if editor.scrollbar_drag.is_none() {
                        // A text drag continues outside the surface hitbox.
                        if editor.dragging && event.pressed_button == Some(MouseButton::Left) {
                            editor.drag_mouse_selection(event.position, window, cx);
                        }
                        return;
                    }
                    editor.scrollbar_visibility.hovered = editor.bounds.is_some_and(|bounds| {
                        editor.scrollbar(bounds).track.contains(&event.position)
                    });
                    if event.pressed_button == Some(MouseButton::Left) {
                        editor.scroll_from_pointer(event.position, cx);
                    } else {
                        editor.scrollbar_drag = None;
                        editor.show_scrollbar(cx);
                    }
                    cx.stop_propagation();
                })
                .ok();
        });
        let entity = cx.entity().downgrade();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                return;
            }
            entity
                .update(cx, |editor, cx| {
                    if editor.scrollbar_drag.take().is_some() {
                        editor.scrollbar_visibility.hovered = editor.bounds.is_some_and(|bounds| {
                            editor.scrollbar(bounds).track.contains(&event.position)
                        });
                        editor.show_scrollbar(cx);
                        cx.stop_propagation();
                    }
                })
                .ok();
        });
    }

    pub(crate) fn content_inset(&self, width: Pixels) -> Pixels {
        if self.embedded.is_some() && !self.source_mode {
            px(0.)
        } else if self.source_mode {
            self.source_gutter
        } else {
            let margin = px(32.).min(width / 4.);
            self.markdown_content_width_limit.map_or(margin, |limit| {
                margin.max((width - px(f32::from(limit))) / 2.)
            })
        }
    }

    fn content_width(&self, pane_width: Pixels) -> Pixels {
        let left = self.content_inset(pane_width);
        // The sticky note host already excludes the paper's right margin.
        let right = if self.embedded.is_some() {
            px(0.)
        } else {
            left
        };
        (pane_width - left - right).max(px(40.))
    }

    pub(super) fn table_viewport(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            point(
                bounds.left() + self.content_inset(bounds.size.width),
                bounds.top(),
            ),
            size(self.content_width(bounds.size.width), bounds.size.height),
        )
    }

    fn scroll_document(&mut self, delta: Point<Pixels>, shift: bool) {
        self.caret_reveal = None;
        if !shift && delta.x == px(0.) {
            self.scroll_vertical(-f32::from(delta.y));
            return;
        }
        let width = self
            .bounds
            .map(|b| self.content_width(b.size.width))
            .unwrap_or_default();
        // Layout retains offscreen cells. Use their measured span, not the
        // number of columns times a guessed minimum width.
        let max = visible_tables(&self.painted)
            .map(|table| table.size.width - width)
            .fold(px(0.), Pixels::max);
        let horizontal = shift && delta.x == px(0.) && max > px(0.);
        if !horizontal {
            self.scroll_vertical(-f32::from(delta.y));
        }
        let dx = if horizontal { delta.y } else { delta.x };
        if dx != px(0.) {
            self.table_horizontal =
                (self.table_horizontal - f32::from(dx)).clamp(0., f32::from(max));
        }
    }

    fn viewport_row_budget(&self, height: Pixels) -> usize {
        let style = &self.typography.document;
        let minimum = if self.source_mode {
            style.code_line_height
        } else {
            [
                Some(style.line_height),
                Some(style.code_line_height),
                style.heading_line_height,
                style.list_line_height,
                style.quote_line_height,
                style.table_line_height,
            ]
            .into_iter()
            .flatten()
            .min()
            .unwrap()
        };
        // Scroll estimates can be taller than shaped text. Use the configured
        // floor for coverage and allow a source separator between text rows.
        (height / px(f32::from(minimum))).ceil() as usize * 2 + 4
    }

    fn measure_surface(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &App,
    ) -> Vec<PaintedRow> {
        #[cfg(any(test, feature = "benchmarks"))]
        if let Some(frame) = &mut self.performance
            && frame.finished.is_none()
        {
            frame.measure_passes += 1;
        }
        let theme = &self.document_theme(cx);
        let line_height = self.line_height();
        let code_theme = self.code_theme(cx);
        let snapshot = self.buffer.snapshot();
        #[cfg(any(test, feature = "benchmarks"))]
        let context_started = std::time::Instant::now();
        if self.is_markdown() && self.analysis.is_none() {
            // Bootstrap a new document once, in a batch, so its first frame
            // already has code/table geometry. Scrolling uses worker results,
            // never one synchronous parse per newly exposed row.
            let viewport = self.viewport();
            let syntax = self.syntax_snapshot(&snapshot);
            let rows = viewport
                .ranges()
                .flat_map(|range| language::local_block_contexts(&syntax, range, 256))
                .map(|block| RichLine {
                    code: block.in_fence && block.closed_fence,
                    block,
                    ..RichLine::default()
                })
                .collect();
            self.analysis = Some(Analysis {
                revision: snapshot.revision,
                display_revision: snapshot.revision,
                viewport,
                provisional: true,
                outline: Arc::new(Vec::new()),
                formulae: Default::default(),
                rows,
                elapsed: Duration::ZERO,
            });
        }
        if let Some(worker) = &self.worker
            && self
                .analysis
                .as_ref()
                .is_none_or(|a| a.provisional || !self.analysis_covers_viewport(a))
        {
            let viewport = self.analysis_viewport();
            if let Some((revision, contexts, formulae)) =
                worker.display_contexts(&snapshot, &viewport)
            {
                let previous = self.analysis.take();
                let rows = viewport
                    .ranges()
                    .flatten()
                    .zip(contexts)
                    .map(|(number, block)| {
                        let code = block.in_fence && block.closed_fence;
                        let mut rich = previous
                            .as_ref()
                            .filter(|a| {
                                a.display_revision == snapshot.revision
                                    && a.viewport.column == viewport.column
                            })
                            .and_then(|a| a.row(number))
                            .filter(|row| {
                                code && row.code && row.block.fence_lines == block.fence_lines
                            })
                            .cloned()
                            .unwrap_or_default();
                        // Rebased/preview rows still own valid source-byte
                        // colors. Refresh geometry without erasing those colors
                        // or letting an old context override the parsed block.
                        rich.code = code;
                        rich.block = block;
                        rich
                    })
                    .collect();
                // Block geometry is authoritative. Token highlighting still
                // arrives asynchronously; keep existing highlighted rows.
                self.analysis = Some(Analysis {
                    revision,
                    display_revision: snapshot.revision,
                    viewport,
                    provisional: false,
                    outline: self.outline.clone(),
                    rows,
                    formulae,
                    elapsed: Duration::ZERO,
                });
            }
        }
        #[cfg(any(test, feature = "benchmarks"))]
        if let Some(frame) = &mut self.performance
            && frame.finished.is_none()
        {
            frame.context_ms += context_started.elapsed().as_secs_f64() * 1000.;
        }
        let left = self.content_inset(bounds.size.width);
        let width = self.content_width(bounds.size.width);
        let mut result = Vec::new();
        let mut row = self.top;
        let mut column = self.column;
        let mut y = bounds.top() - px(self.top_offset);
        let mut ordered_marker_widths = std::collections::HashMap::new();
        let mut table: Option<TableInfo> = None;
        let mut table_widths = Vec::new();
        let mut mermaid: Option<::mermaid::Diagram> = None;
        let mut checked_formula_until = 0;
        let mut formula_footer = None;
        self.mermaid.begin_frame();
        self.formulae.begin_frame();
        self.begin_image_frame();
        let mut budget = self.visible_rows + 4;
        let caret_row = snapshot.rope.char_to_line(self.cursor);
        let active_setext = self.active_setext_underline(&snapshot);
        // A tall block can end below the overscan boundary. Include the
        // immediately following caret row when revealing it, so navigation
        // scrolls by its actual geometry instead of guessing from source lines.
        while row < snapshot.rope.len_lines()
            && (y < bounds.bottom() + px(line_height)
                || (self.caret_reveal.is_some() && row == caret_row && column == 0))
            && budget > 0
        {
            if let Some(hidden) = self.hidden_section(row) {
                row = hidden.end;
                column = 0;
                continue;
            }
            budget -= 1;
            let formula = self.display_math_at(&snapshot, row);
            let formula_source = formula.is_some();
            let properties = self.collapsed_properties_at(&snapshot, row);
            let yaml_source = self.editing_properties_at(row);
            let spacing = if properties.is_some()
                || yaml_source
                || formula.is_some_and(|f| row > f.lines.start)
            {
                Some(Default::default())
            } else {
                self.block_spacing(&snapshot, row, column, active_setext, cx)
            };
            let Some(spacing) = spacing else {
                self.record_height(row, 0, 0., 1);
                row += 1;
                column = 0;
                continue;
            };
            if !self.source_mode {
                let origin = point(bounds.left() + left, y + spacing.leading);
                let card = properties.map(|p| {
                    Box::new(crate::front_matter::Card::layout(
                        p,
                        origin,
                        width,
                        self.property_draft.as_ref().map(|d| d.target),
                        theme,
                        window,
                        cx,
                    ))
                });
                let mut formula_preview = if card.is_none()
                    && !yaml_source
                    && row >= checked_formula_until
                    && let Some(formula) = formula.cloned()
                {
                    checked_formula_until = formula.lines.end;
                    self.formula_paint(formula, &snapshot, origin, width, theme)
                } else {
                    None
                };
                if formula_preview
                    .as_ref()
                    .is_some_and(|preview| !preview.collapsed())
                {
                    formula_footer = formula_preview.take();
                }
                if formula_source || yaml_source || card.is_some() {
                    mermaid = None;
                } else if !mermaid
                    .as_ref()
                    .is_some_and(|diagram| diagram.lines.contains(&row))
                {
                    mermaid = self.mermaid_at(row);
                }
                let diagram_preview = mermaid
                    .as_ref()
                    .filter(|diagram| self.preview_edit_mode_at(diagram.lines.start).is_none())
                    .map(|diagram| {
                        let leading = if row == diagram.lines.start && column == 0 {
                            spacing.leading
                        } else {
                            self.block_spacing(&snapshot, diagram.lines.start, 0, active_setext, cx)
                                .map_or(px(0.), |spacing| spacing.leading)
                        };
                        self.diagram_paint(
                            diagram,
                            point(origin.x, y + leading),
                            width,
                            theme,
                            ui::scale(cx),
                            true,
                        )
                    });
                let collapsed = diagram_preview
                    .as_ref()
                    .map(|preview| (preview.diagram.lines.clone(), preview.bounds))
                    .or_else(|| {
                        formula_preview
                            .as_ref()
                            .map(|preview| (preview.lines.clone(), preview.bounds))
                    })
                    .or_else(|| {
                        card.as_ref()
                            .map(|c| (c.properties.lines.clone(), c.bounds))
                    });
                if let Some((lines, bounds)) = collapsed {
                    let height = bounds.size.height;
                    let leading_gap = bounds.top() - y;
                    let projection = Projection::plain("", false);
                    let layout = TextLayout::with_typography(
                        &projection.rich,
                        0,
                        false,
                        false,
                        width,
                        Alignment::Left,
                        window,
                        theme,
                        &self.typography,
                    );
                    if lines.contains(&self.top) {
                        self.top = lines.start;
                        self.column = 0;
                    }
                    for hidden in lines.start + 1..lines.end {
                        self.record_height(hidden, 0, 0., 1);
                    }
                    self.record_height(lines.start, 0, f32::from(height + leading_gap), 1);
                    result.push(PaintedRow {
                        layout: Arc::new(layout),
                        projection: Arc::new(projection),
                        marker: None,
                        section_number: None,
                        origin: bounds.origin,
                        bounds,
                        leading_gap,
                        source_byte: snapshot.rope.line_to_byte(lines.start),
                        source_end: diagram_preview.as_ref().map_or_else(
                            || snapshot.rope.char_to_byte(self.line_end(lines.end - 1)),
                            |preview| preview.diagram.bytes.end.saturating_sub(1),
                        ),
                        row: lines.start,
                        column: 0,
                        table: None,
                        diagram: diagram_preview,
                        image: None,
                        toc: None,
                        properties: card,
                        formula: formula_preview.map(Box::new),
                        formula_source: false,
                        code_last: false,
                        language: None,
                    });
                    y += leading_gap + height;
                    row = lines.end;
                    column = 0;
                    continue;
                }
                if !table.as_ref().is_some_and(|t| t.lines.contains(&row)) {
                    #[cfg(any(test, feature = "benchmarks"))]
                    let width_started = std::time::Instant::now();
                    table = self.display_table_at(&snapshot, row).cloned();
                    table_widths = table
                        .as_ref()
                        .map(|info| self.table_column_widths(info, width, window, theme))
                        .unwrap_or_default();
                    #[cfg(any(test, feature = "benchmarks"))]
                    if let Some(frame) = &mut self.performance
                        && frame.finished.is_none()
                    {
                        frame.table_width_ms += width_started.elapsed().as_secs_f64() * 1000.;
                    }
                    // A spreadsheet paste usually ends on the line after the table.
                    if let Some(info) = &table
                        && let Some(CaretReveal::Paste { start }) = self.caret_reveal
                        && start <= snapshot.rope.line_to_char(info.lines.start)
                        && caret_row >= info.lines.end
                    {
                        self.table_horizontal = 0.;
                    }
                }
                if let Some(info) = table.as_ref().filter(|_| !formula_source && !yaml_source) {
                    if row == info.delimiter_row() {
                        self.record_height(row, 0, 0., 1);
                        row += 1;
                        column = 0;
                        continue;
                    }
                    #[cfg(any(test, feature = "benchmarks"))]
                    let cells_started = std::time::Instant::now();
                    if let Some(cells) = info.cells(&snapshot, row) {
                        // Only the handle needs layout space; the toolbar is an overlay.
                        let controls_height = if row == info.lines.start && !spacing.joined_before {
                            ui::scaled(crate::interaction::TABLE_HANDLE_HEIGHT, cx)
                        } else {
                            px(0.)
                        };
                        let leading_gap = spacing.leading + controls_height;
                        y += leading_gap;
                        let total_width: Pixels = table_widths.iter().copied().sum();
                        let horizontal =
                            px(self.table_horizontal).min((total_width - width).max(px(0.)));
                        let mut x = bounds.left() + left - horizontal;
                        let mut items = Vec::new();
                        let mut height = px(8.);
                        for (index, &cell_width) in table_widths.iter().enumerate() {
                            let (source, projection, layout) = self.layout_table_cell(
                                cells.get(index),
                                (row, index),
                                info,
                                cell_width - px(2. * crate::table::CELL_PADDING_X),
                                window,
                                theme,
                            );
                            height = height.max(layout.height() + px(8.));
                            items.push(PaintedRow {
                                layout,
                                projection,
                                marker: None,
                                section_number: None,
                                origin: point(x + px(crate::table::CELL_PADDING_X), y + px(4.)),
                                bounds: Bounds::new(point(x, y), size(cell_width, px(0.))),
                                leading_gap,
                                source_byte: source.start,
                                source_end: source.end,
                                row,
                                column: 0,
                                table: Some((info.clone(), index)),
                                diagram: None,
                                image: None,
                                toc: None,
                                properties: None,
                                formula: None,
                                formula_source: false,
                                code_last: false,
                                language: None,
                            });
                            x += cell_width;
                        }
                        for mut item in items {
                            item.bounds.size.height = height;
                            result.push(item);
                        }
                        self.record_height(row, 0, f32::from(height + leading_gap), 1);
                        #[cfg(any(test, feature = "benchmarks"))]
                        if let Some(frame) = &mut self.performance
                            && frame.finished.is_none()
                        {
                            frame.table_layout_ms += cells_started.elapsed().as_secs_f64() * 1000.;
                        }
                        y += height;
                        row += 1;
                        column = 0;
                        continue;
                    }
                }
            }
            let (source_byte, projection) = self.project_display_row(row, column);
            let source = language::line_window(&snapshot, row, column);
            let embed = if !self.source_mode
                && column == 0
                && !projection.rich.code
                && !projection.rich.block.unverified
                && !projection.rich.block.in_fence
                && !formula_source
                && !yaml_source
                && snapshot.rope.line(row).len_chars() <= ROW_CHARS
            {
                projection.rich.block.image_embed(&source)
            } else {
                None
            };
            if !self.source_mode
                && (crate::code_block::hidden_fence(&projection.rich.block)
                    || (projection.rich.block.heading_underline && row != caret_row))
            {
                self.record_height(row, 0, 0., 1);
                row += 1;
                column = 0;
                continue;
            }
            y += spacing.leading;
            let source_end = source_byte + language::line_window(&snapshot, row, column).len();
            let mut row_typography = self.typography.clone();
            let style = self.typography.document;
            if formula_source || yaml_source {
                row_typography.buffer_font_family = self.typography.code_family().to_owned();
                row_typography.buffer_font_size = self.typography.code_font_size;
            }
            let hanging = projection
                .rich
                .block
                .list_item
                .filter(|&item| item < row && !self.source_mode)
                .map(|item| {
                    language::Projection::list_markers(
                        &language::line_window(&snapshot, item, 0),
                        &projection.rich.block,
                    )
                });
            let item_prefix = hanging.as_ref().unwrap_or(&projection);
            let marker_text = item_prefix
                .bullet
                .as_deref()
                .filter(|_| !self.source_mode && column == 0);
            row_typography.document.line_height = if self.source_mode || projection.heading > 0 {
                style.line_height
            } else if marker_text.is_some() {
                style.list_line_height.unwrap_or(style.line_height)
            } else if projection.quote_depth > 0 {
                style.quote_line_height.unwrap_or(style.line_height)
            } else {
                style.line_height
            };
            let marker = marker_text
                .map(|text| Box::new(list_marker_layout(text, window, theme, &row_typography)));
            let mut marker_column = marker
                .as_deref()
                .map_or(px(0.), TextLayout::unwrapped_width);
            let digits = projection.rich.block.ordered_list_digits;
            if digits > 0
                && let Some(text) = marker_text
                && let Some(delimiter) = text.chars().last().filter(|c| matches!(c, '.' | ')'))
            {
                marker_column = *ordered_marker_widths
                    .entry((digits, delimiter))
                    .or_insert_with(|| {
                        // Size the shared column once per digit count and delimiter.
                        // Proportional fonts need not give every digit the same width.
                        ('0'..='9')
                            .map(|digit| {
                                let mut sample = digit.to_string().repeat(digits);
                                sample.push(delimiter);
                                list_marker_layout(&sample, window, theme, &row_typography)
                                    .unwrapped_width()
                            })
                            .fold(px(0.), Pixels::max)
                    });
            }
            if let Some(chain) = hanging.as_ref().filter(|p| !p.rich.text.is_empty()) {
                marker_column += TextLayout::with_typography(
                    &chain.rich,
                    0,
                    false,
                    false,
                    px(f32::MAX),
                    Alignment::Left,
                    window,
                    theme,
                    &row_typography,
                )
                .unwrapped_width();
            }
            let (indent, quote_inset) = if self.source_mode {
                (px(0.), px(0.))
            } else {
                let column_width = px(f32::from(self.typography.buffer_font_size) / 2.);
                let quote_width = px(projection.quote_depth as f32 * style.quote_indent());
                // Shift the whole list by one indentation character once
                // its separator is typed. The marker adds only one space.
                let columns = item_prefix.indent + usize::from(marker.is_some());
                let indent =
                    (quote_width + column_width * columns as f32 + marker_column).min(width / 2.);
                // The text already includes the outer indent. Move only the
                // quote box, keeping room for its borders on narrow surfaces.
                let quote_inset = (column_width * projection.outer_quote_indent as f32)
                    .min((indent - quote_width).max(px(0.)));
                (indent, quote_inset)
            };
            let code_padding = if !self.source_mode && projection.rich.code {
                px(f32::from(self.typography.document.code_padding))
            } else if formula_source {
                px(8.)
            } else {
                px(0.)
            };
            let caret_byte = snapshot.rope.char_to_byte(self.cursor);
            let caret = (row == caret_row
                && caret_byte >= source_byte
                && (caret_byte < source_end
                    || (caret_byte == source_end
                        && source_end == snapshot.rope.char_to_byte(self.line_end(row)))))
            .then(|| projection.source_to_display(caret_byte - source_byte));
            let pending = caret.and_then(|_| self.vim_pending_input(window));
            let title_theme;
            let row_theme = if let Some(kind) = projection.alert.filter(|_| projection.alert_title)
            {
                title_theme = theme::Theme {
                    editor_text: alert_style(kind, theme).1,
                    ..*theme
                };
                &title_theme
            } else if projection.rich.code {
                &code_theme
            } else {
                theme
            };
            let section_number = if !self.source_mode && column == 0 && projection.heading > 0 {
                self.section_number(row).map(|number| {
                    Box::new(TextLayout::with_typography(
                        &RichLine {
                            text: format!("{number} "),
                            ..Default::default()
                        },
                        projection.heading,
                        false,
                        false,
                        px(10000.),
                        Alignment::Left,
                        window,
                        row_theme,
                        &row_typography,
                    ))
                })
            } else {
                None
            };
            let mut prefix_width = section_number
                .as_deref()
                .map_or(px(0.), TextLayout::unwrapped_width);
            if projection.alert_title {
                prefix_width += alert_icon_width(row_typography.buffer_font_size);
            }
            let mut layout = TextLayout::with_pending_input(
                &projection.rich,
                projection.heading,
                self.source_mode,
                projection.alert_title,
                (width
                    - indent
                    - prefix_width
                    - code_padding * 2.
                    - px(if !self.source_mode && self.section_folded(row) {
                        crate::folding::PLACEHOLDER_SPACE
                    } else {
                        0.
                    }))
                .max(px(20.)),
                Alignment::Left,
                window,
                row_theme,
                &row_typography,
                caret.zip(pending.as_deref()),
            );
            if pending.is_none()
                && let Some(byte) = caret
                && let Some(text) = self.math_prediction(window, cx)
            {
                layout = layout.with_prediction(
                    &projection.rich,
                    byte,
                    &text,
                    projection.heading,
                    self.source_mode,
                    window,
                    theme,
                    &row_typography,
                    &settings::get(cx).math_prediction,
                );
            }
            let editing = self.inline_edit_start(source_byte);
            layout.place_inline_media(
                &projection,
                &mut self.formulae,
                row_theme.editor_text,
                editing,
                |_| None,
                window,
            );
            let edit_mode = self.preview_edit_mode_at(row);
            let image_collapsed = embed.is_some() && edit_mode.is_none();
            let toc = self.layout_toc(
                row,
                &source,
                &projection.rich.block,
                point(bounds.left() + left, y),
                width,
                px(layout.line_height()),
            );
            let text_height = if image_collapsed || toc.is_some() {
                px(0.)
            } else {
                layout.height()
            };
            // The preview box already has its own padding. Only the separation
            // from its open source is internal to a top-level image block.
            let image_outer = if projection.quote_depth > 0 || projection.rich.block.list_depth > 0
            {
                px(8.)
            } else {
                px(0.)
            };
            let image_before = if image_collapsed { image_outer } else { px(8.) };
            let image = embed
                .as_ref()
                .filter(|_| edit_mode != Some(settings::PreviewEditMode::SourceOnly))
                .map(|embed| {
                    let mut image = self.image_preview(
                        embed,
                        point(
                            bounds.left() + left + indent,
                            y + spacing.list_item + text_height + image_before,
                        ),
                        width - indent,
                        window,
                        theme,
                        cx,
                    );
                    image.collapsed = image_collapsed;
                    image
                });
            let code_lines = projection.rich.block.fence_lines.as_ref();
            let code_first = !self.source_mode
                && projection.rich.code
                && column == 0
                && code_lines
                    .is_some_and(|lines| row == lines.start + usize::from(lines.len() > 2));
            let code_last = !self.source_mode
                && projection.rich.code
                && projection.rich.block.closed_fence
                && source_end >= snapshot.rope.char_to_byte(self.line_end(row))
                && code_lines.is_some_and(|lines| row + 2 == lines.end);
            let code_edge = |joined: bool| {
                px(f32::from(style.code_vertical_padding)
                    + if joined {
                        0.
                    } else {
                        f32::from(style.code_margin)
                    })
            };
            let top_padding = spacing.list_item
                + if code_first {
                    code_edge(spacing.joined_before)
                } else {
                    px(0.)
                };
            let code_bottom_padding = if code_last {
                code_edge(spacing.fence_joined_after)
            } else {
                px(0.)
            };
            let mut height = text_height
                + toc.as_ref().map_or(px(0.), |toc| toc.bounds.size.height)
                + top_padding
                + code_bottom_padding
                + image.as_ref().map_or(px(0.), |image| {
                    image.bounds.size.height + image_before + image_outer
                });
            let diagram = mermaid
                .as_ref()
                .filter(|diagram| {
                    code_last
                        && row + 2 == diagram.lines.end
                        && edit_mode == Some(settings::PreviewEditMode::SourceAbove)
                })
                .map(|diagram| {
                    let preview = self.diagram_paint(
                        diagram,
                        point(bounds.left() + left, y + height + px(DIAGRAM_FOOTER_GAP)),
                        width,
                        theme,
                        ui::scale(cx),
                        false,
                    );
                    height += preview.bounds.size.height + px(DIAGRAM_FOOTER_GAP);
                    preview
                });
            let formula = if formula_footer
                .as_ref()
                .is_some_and(|preview| preview.lines.end == row + 1)
                && source_end >= snapshot.rope.char_to_byte(self.line_end(row))
            {
                let mut preview = formula_footer.take().unwrap();
                preview.move_to(point(bounds.left() + left, y + height));
                height += preview.bounds.size.height;
                Some(Box::new(preview))
            } else {
                None
            };
            if row + 1 == snapshot.rope.len_lines() {
                self.scroll_heights
                    .set_last_line_height(layout.line_height() as f64);
            }
            result.push(PaintedRow {
                layout: Arc::new(layout),
                projection: Arc::new(projection),
                marker: marker.filter(|_| hanging.is_none()),
                section_number,
                origin: point(
                    bounds.left() + left + indent + prefix_width + code_padding,
                    y + top_padding,
                ),
                bounds: Bounds::new(
                    point(bounds.left() + left + quote_inset, y),
                    size(width - quote_inset, height),
                ),
                leading_gap: spacing.leading,
                source_byte,
                source_end,
                row,
                column,
                table: None,
                diagram,
                image,
                toc,
                properties: None,
                formula,
                formula_source,
                code_last,
                language: None,
            });
            let length = self.line_end(row) - snapshot.rope.line_to_char(row);
            self.record_height(
                row,
                column,
                f32::from(height + spacing.leading),
                length.div_ceil(ROW_CHARS).max(1),
            );
            y += height;
            if column + ROW_CHARS < length {
                column += ROW_CHARS;
            } else {
                row += 1;
                column = 0;
            }
        }
        result
    }

    pub(crate) fn layout_surface(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &App,
    ) -> Vec<PaintedRow> {
        let width = self.content_width(bounds.size.width);
        let previous_width = self.layout_width.replace(width);
        let pending = self.pending_scroll.take();
        let mut target = pending.unwrap_or(self.scroll_position());
        let reflow = previous_width != Some(width);
        if reflow {
            self.scroll_heights.reset(self.buffer.rope().len_lines());
            self.sync_section_heights();
            self.scrollbar_drag = None;
        }
        // Refine the same content anchor as estimates become measurements.
        // Reaching the pass limit still leaves a valid position, never a
        // negative, partially consumed wheel delta for the next event.
        let mut painted = self.measure_surface(bounds, window, cx);
        if pending.is_none() && target.offset > 0. {
            let height = self
                .scroll_heights
                .chunk_height(target.row, target.column / ROW_CHARS);
            // A width change, a collapsed link or a new parse can shorten
            // the anchor. Its old offset must not spill into unrelated rows.
            if f64::from(target.offset) >= height {
                target.offset = (height - f64::from(self.line_height())).max(0.) as f32;
            }
        }
        for _ in 0..3 {
            let old = (self.top, self.column, self.top_offset);
            self.resolve_scroll(target);
            if old == (self.top, self.column, self.top_offset) {
                break;
            }
            painted = self.measure_surface(bounds, window, cx);
        }
        if let Some(label) = self.layout_code_language(&painted, window, cx) {
            painted.push(label);
        }
        for toc in painted.iter_mut().filter_map(|row| row.toc.as_mut()) {
            toc.layout_labels(self, bounds, window, cx);
        }
        painted
    }

    pub(crate) fn paint_surface(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(surface) = self.prepare_surface(bounds, window, cx) {
            self.paint_prepared_surface(surface, window, cx);
        }
    }

    /// If markup just became structural, the previous source offset may not
    /// belong to any painted row. Never rewrite a selection, preedit or object
    /// just because it has no text caret.
    fn repair_hidden_caret(&mut self) -> bool {
        if self.source_mode
            || self.code_language.is_some()
            || self.marked.is_some()
            || self.has_multi_cursor()
            || self.anchor != self.cursor
        {
            return false;
        }
        let snapshot = self.buffer.snapshot();
        let row = snapshot.rope.char_to_line(self.cursor);
        let hidden = self.cached_separator(&snapshot, row) == Some(true)
            || self
                .display_markdown_row(&snapshot, row)
                .is_some_and(|rich| {
                    crate::code_block::hidden_fence(&rich.block) || rich.block.table.is_some()
                });
        if !hidden || self.in_media_preview(self.cursor) {
            return false;
        }
        let position = self.rendered_caret(self.cursor);
        if position == self.cursor {
            return false;
        }
        self.cursor = position;
        self.anchor = position;
        true
    }

    /// Seek by source once, then use measured geometry for both axes. A
    /// second layout can change the estimated heights above the target, so
    /// verify the result rather than considering a scroll request a success.
    fn layout_with_caret(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PaintedRow> {
        if let Some(CaretReveal::Paste { start }) = self.caret_reveal
            && !self.source_mode
            && !self.has_multi_cursor()
            && self.selection().is_empty()
        {
            self.place_pasted_table_caret(start, self.content_width(bounds.size.width), window, cx);
        }
        let mut painted = self.layout_surface(bounds, window, cx);
        let Some(reveal) = self.caret_reveal else {
            return painted;
        };
        let paste = matches!(reveal, CaretReveal::Paste { .. });
        let mut seek = false;
        let mut policy = reveal;
        let mut follow = None;
        // Allow for normalization, two seeks (context, exact row) and
        // measured corrections. Bound the work even for an unpaintable target.
        for _ in 0..6 {
            let cursor = self.code_language_caret().unwrap_or(self.cursor);
            let rope = self.buffer.rope();
            let byte = rope.char_to_byte(cursor);
            let Some(index) = painted.iter().rposition(|item| item.contains(byte)) else {
                if self.repair_hidden_caret() {
                    painted = self.layout_surface(bounds, window, cx);
                    continue;
                }
                let context = if seek || paste {
                    0
                } else {
                    ((bounds.size.height / px(self.line_height())) as usize).saturating_sub(1)
                };
                if !self.seek_caret(cursor, context) {
                    break;
                }
                seek = true;
                painted = self.layout_surface(bounds, window, cx);
                continue;
            };
            let item = &painted[index];
            if item.is_preview() && matches!(reveal, CaretReveal::KeepVisible { .. }) {
                break;
            }
            let position = self
                .code_language
                .as_ref()
                .and_then(|_| {
                    item.code_language_bounds(&self.typography.document, self.code_language_scale())
                })
                .map_or_else(|| self.caret_position(item, byte), |bounds| bounds.origin);
            let height = item.layout.line_height();
            let dy = if self.writing_enabled(WritingMode::Typewriter)
                && !self.dragging
                && !item.is_preview()
            {
                f32::from(position.y - bounds.top())
                    - ((f32::from(bounds.size.height) - height) / 2.).max(0.)
            } else {
                policy.vertical_delta(position.y, bounds, height, seek)
            };
            let horizontal = self.table_caret_scroll(&painted, index, bounds, position.x, policy);
            policy = CaretReveal::KeepVisible {
                wrap_end: reveal.wrap_end(),
            };
            if dy.abs() <= 0.01 && horizontal == self.table_horizontal {
                if self.code_language.is_none() && self.anchor == self.cursor && !item.is_preview()
                {
                    follow = Some(policy);
                }
                break;
            }
            self.table_horizontal = horizontal;
            if dy.abs() > 0.01 {
                self.scroll_vertical(dy);
            }
            seek = false;
            painted = self.layout_surface(bounds, window, cx);
        }
        self.caret_reveal = follow;
        if self.code_language.is_some() {
            // The footer may have been offscreen when the input view was built.
            cx.notify();
        }
        painted
    }

    fn prepare_surface(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PreparedSurface> {
        #[cfg(any(test, feature = "benchmarks"))]
        let started = std::time::Instant::now();
        let limit = settings::get(cx).markdown_content_width;
        if (self.bounds != Some(bounds) || self.markdown_content_width_limit != limit)
            && self.code_language.is_some()
        {
            // The menu is built before this canvas lays out. Reanchor it to
            // these new bounds on the next frame.
            cx.notify();
        }
        self.bounds = Some(bounds);
        self.markdown_content_width_limit = limit;
        if self.loading || self.waiting_for_first_analysis {
            self.visible_rows = self.viewport_row_budget(bounds.size.height);
            if self.waiting_for_first_analysis {
                self.request_analysis(false);
            }
            return None;
        }
        if self.source_mode {
            self.source_gutter = self.measure_source_gutter(window, &self.document_theme(cx));
        }
        self.visible_rows = self.viewport_row_budget(bounds.size.height);
        self.top = self
            .top
            .min(self.buffer.rope().len_lines().saturating_sub(1));
        // Age cached shapes once per paint, not during caret/scroll remeasurement.
        self.table_widths.begin_frame();
        self.place_embedded_caret(bounds, window, cx);
        let painted = self.layout_with_caret(bounds, window, cx);
        self.prefetch_media(bounds.size.height, cx);
        self.request_analysis(false);
        Some(PreparedSurface {
            bounds,
            rows: painted,
            #[cfg(any(test, feature = "benchmarks"))]
            preparation_time: started.elapsed(),
        })
    }

    fn paint_prepared_surface(
        &mut self,
        surface: PreparedSurface,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(any(test, feature = "benchmarks"))]
        let started = std::time::Instant::now();
        let bounds = surface.bounds;
        let painted = surface.rows;
        let theme = &self.document_theme(cx);
        let line_height = self.line_height();
        let caret_byte = self.buffer.rope().char_to_byte(self.cursor);
        let rope = self.buffer.rope();
        let selection = self.selection();
        let selected_bytes = rope.char_to_byte(selection.start)..rope.char_to_byte(selection.end);
        let marked = self
            .marked
            .as_ref()
            .map(|r| rope.char_to_byte(r.start)..rope.char_to_byte(r.end));
        let caret_item = painted.iter().rposition(|item| item.contains(caret_byte));
        let viewport = bounds.intersect(&window.content_mask().bounds);
        let table_viewport = self.table_viewport(bounds);
        let block = !self.vim.accepts_text();
        let shape_block = |item: &PaintedRow, caret_byte: usize, window: &mut Window| {
            use crate::cursor::BlockContent;
            if !self.source_mode
                && let Some((stop, checkbox)) = item.task_checkbox(self.typography.buffer_font_size)
                && stop == caret_byte
            {
                return (
                    checkbox.bounds.size.width,
                    BlockContent::Checkbox(checkbox, rgb(theme.background)),
                );
            }
            if let Some(marker) = &item.marker
                && item.projection.bullet_start == caret_byte.checked_sub(item.source_byte)
            {
                let (width, text) = marker.block_cursor(0, rgb(theme.background).into(), window);
                // The cursor paints using the body's line height, not the label's.
                let offset = item.layout.first_baseline() - marker.first_baseline()
                    + px(marker.line_height() - item.layout.line_height()) / 2.;
                return (
                    width,
                    BlockContent::Text(text.offset_baseline(offset).into()),
                );
            }
            let display = item
                .projection
                .source_to_display(caret_byte - item.source_byte);
            let (width, text) = item.layout.block_cursor(
                display,
                rgb(if item.language.is_some() {
                    theme.code_block
                } else {
                    theme.background
                })
                .into(),
                window,
            );
            (width, BlockContent::Text(text.into()))
        };
        let caret_geometry = |item: &PaintedRow, byte, window: &mut Window| {
            if item.inline_preview_at_byte(byte).is_some() {
                return None;
            }
            let clip = if item.table.is_some() {
                viewport.intersect(&table_viewport).intersect(&item.bounds)
            } else if item.language.is_some() {
                viewport.intersect(&item.bounds)
            } else {
                viewport
            };
            let origin = self.caret_position(item, byte);
            let height = px(item.layout.line_height());
            // Check x only after locating the cluster: a caret inside a
            // ligature can map to its right edge while its ink is visible.
            if clip.is_empty() || origin.y + height <= clip.top() || origin.y >= clip.bottom() {
                return None;
            }
            let (width, block_content) = if block {
                let (width, content) = shape_block(item, byte, window);
                (width, Some(content))
            } else {
                (px(2.), None)
            };
            let origin = if let Some(crate::cursor::BlockContent::Text(text)) = &block_content {
                origin + point(text.origin_adjustment, px(0.))
            } else {
                origin
            };
            let bounds = Bounds::new(origin, size(width, height));
            bounds
                .intersects(&clip)
                .then_some((bounds, clip, block_content))
        };
        let (position, caret_clip, caret_size, block_content) = caret_item
            .map(|index| &painted[index])
            .filter(|item| item.shows_text_caret(block))
            .filter(|_| self.selected_code_block().is_none())
            .and_then(|item| caret_geometry(item, caret_byte, window))
            .map_or(
                (None, viewport, size(px(2.), px(line_height)), None),
                |(bounds, clip, text)| (Some(bounds.origin), clip, bounds.size, text),
            );
        let mut carets = Vec::new();
        if self.has_multi_cursor() && self.visual_block().is_none() {
            for (index, item) in painted.iter().enumerate().rev() {
                if !item.shows_text_caret(block) || item.language.is_some() {
                    continue;
                }
                let start = rope.byte_to_char(item.source_byte);
                let end = rope.byte_to_char(item.source_end);
                for entry in self.secondary_on_row(item.row, start, end) {
                    let byte = rope.char_to_byte(entry.head);
                    if !item.contains(byte)
                        || (byte == item.source_end
                            && painted[index + 1..].iter().any(|row| row.contains(byte)))
                    {
                        continue;
                    }
                    let Some((bounds, clip, block_content)) = caret_geometry(item, byte, window)
                    else {
                        continue;
                    };
                    carets.push(crate::cursor::Caret {
                        id: entry.id,
                        head: entry.head,
                        bounds,
                        clip,
                        block_content,
                    });
                }
            }
        }
        self.cursor_targets.publish(crate::cursor::Target {
            focus: self.focus.clone(),
            position,
            block_content,
            additional: carets.into(),
            activity: crate::cursor::Activity {
                owner: crate::cursor::Owner::Document,
                revision: self.buffer.snapshot().revision,
                cursor: self.cursor,
                anchor: self.anchor,
                primary_id: self.primary_cursor_id(),
                cursor_set_epoch: self.cursor_set_epoch(),
                composing: self.marked.is_some(),
            },
            viewport: crate::cursor::Viewport {
                bounds: viewport,
                clip: caret_clip,
                scroll: point(px(self.table_horizontal), px(self.scroll_offset() as f32)),
                caret_size,
                source_mode: self.source_mode,
            },
        });
        let selection_rects: Vec<_> = painted
            .iter()
            .map(|item| item.selection_background(&selected_bytes))
            .collect();
        let yank_bytes = self
            .vim_yank
            .as_ref()
            .map(|highlight| highlight.bytes.clone());
        let yank_bytes = yank_bytes.as_ref();
        let yank_rects: Vec<_> = painted
            .iter()
            .map(|item| yank_bytes.map_or_else(Vec::new, |bytes| item.selection_background(bytes)))
            .collect();
        // Compact carets never contain rules or nonempty selections.
        let additional = self.explicit_cursors();
        let additional_marks = self.additional_marks();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (index, item) in painted.iter().enumerate() {
                // Offscreen columns still determine row height and navigation,
                // but need no paint commands. Wide tables can have 64 columns.
                if item.table.is_some()
                    && (item.bounds.right() <= table_viewport.left()
                        || item.bounds.left() >= table_viewport.right()
                        || item.bounds.bottom() <= bounds.top()
                        || item.bounds.top() >= bounds.bottom())
                {
                    continue;
                }
                if item.language.is_some() {
                    window
                        .paint_quad(fill(item.bounds, rgb(theme.code_block)).corner_radii(px(4.)));
                }
                if let Some(card) = &item.properties {
                    card.paint(
                        self.media_preview_selected(
                            0,
                            self.line_end(card.properties.lines.end - 1),
                        ),
                        theme,
                        window,
                        cx,
                    );
                    continue;
                }
                if let Some(toc) = &item.toc {
                    toc.paint(
                        if selected_bytes.is_empty() {
                            caret_item == Some(index)
                        } else {
                            selected_bytes.start < item.source_end
                                && item.source_byte < selected_bytes.end
                        },
                        theme,
                        window,
                        cx,
                    );
                    continue;
                }
                if let Some(diagram) = &item.diagram
                    && diagram.collapsed
                {
                    diagram.paint(
                        diagram.bounds.contains(&window.mouse_position()),
                        self.media_preview_selected(
                            rope.byte_to_char(diagram.diagram.bytes.start),
                            self.line_end(diagram.diagram.lines.end - 1),
                        ),
                        &self.diagram_theme(theme),
                        window,
                        cx,
                    );
                    continue;
                }
                if let Some(formula) = &item.formula
                    && formula.collapsed()
                {
                    for rect in &selection_rects[index] {
                        window.paint_quad(fill(*rect, rgba(theme.selection)));
                    }
                    for rect in &yank_rects[index] {
                        window.paint_quad(fill(*rect, rgba(theme.vim_yank_background)));
                    }
                    formula.paint(theme, window);
                    if selected_bytes.is_empty() && caret_item == Some(index) {
                        window.paint_quad(
                            formula_selection_outline(item.bounds, theme)
                                .corner_radii(block_corners(true, true)),
                        );
                    }
                    continue;
                }
                let projection = &item.projection;
                if item.formula_source {
                    window.paint_quad(fill(
                        Bounds::new(
                            item.bounds.origin,
                            size(item.bounds.size.width, item.layout.height()),
                        ),
                        rgb(theme.code_block),
                    ));
                }
                if let Some((table, column)) = &item.table {
                    window.with_content_mask(
                        Some(ContentMask {
                            bounds: table_viewport,
                        }),
                        |window| {
                            let header = item.row == table.lines.start;
                            let vertical_borders = settings::get(cx).table_vertical_borders;
                            if (vertical_borders || self.embedded.is_some())
                                && (header || self.embedded.is_none())
                            {
                                window.paint_quad(fill(
                                    item.bounds,
                                    rgb(if header {
                                        theme.table_header
                                    } else if (item.row - table.lines.start - 1) % 2 == 0 {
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
                            let last = item.row + 1 == table.lines.end
                                || (header && table.lines.end == table.delimiter_row() + 1);
                            if vertical_borders || !last {
                                let thickness =
                                    px(if header && !vertical_borders { 2. } else { 1. });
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
                                    Bounds::new(
                                        item.bounds.origin,
                                        size(item.bounds.size.width, px(1.)),
                                    ),
                                    color,
                                ));
                            }
                            if vertical_borders {
                                if *column == 0 {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            item.bounds.origin,
                                            size(px(1.), item.bounds.size.height),
                                        ),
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
                        },
                    );
                } else {
                    if projection.quote && !self.source_mode && self.embedded.is_none() {
                        window.paint_quad(fill(item.quote_paint_bounds(0), rgb(theme.quote)));
                    }
                    if projection.rich.code && !self.source_mode {
                        let role = projection.rich.block.fence;
                        let first = item.column == 0
                            && (item.code_first()
                                || item.row == 0
                                || self
                                    .analysis
                                    .as_ref()
                                    .and_then(|analysis| analysis.row(item.row - 1))
                                    .is_some_and(|rich| !rich.code));
                        let last_chunk =
                            item.source_end >= rope.char_to_byte(self.line_end(item.row));
                        let last = last_chunk
                            && (role == Some(language::FenceRole::Close)
                                // The closing fence has no painted row in WYSIWYG.
                                || projection
                                    .rich
                                    .block
                                    .fence_lines
                                    .as_ref()
                                    .is_some_and(|lines| item.row + 2 == lines.end)
                                || item.row + 1 == rope.len_lines()
                                || self
                                    .analysis
                                    .as_ref()
                                    .and_then(|analysis| analysis.row(item.row + 1))
                                    .is_some_and(|rich| !rich.code));
                        window.paint_quad(
                            fill(
                                item.code_background_bounds(&self.typography.document),
                                rgb(theme.code_block),
                            )
                            .corner_radii(block_corners(first, last))
                            .border_widths(block_selection_border(
                                self.code_block_selected(&projection.rich.block)
                                    || self.embedded.is_some(),
                                first,
                                last,
                            ))
                            .border_color(rgb(
                                if self.code_block_selected(&projection.rich.block) {
                                    theme.accent
                                } else {
                                    theme.border
                                },
                            )),
                        );
                    }
                    if !self.source_mode {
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
                            let active = self.vim.mode() == Some(vim::Mode::Normal)
                                && self.focus.is_focused(window)
                                && (Some(index) == caret_item || {
                                    let start = rope.byte_to_char(item.source_byte);
                                    let i =
                                        additional.partition_point(|c| c.endpoints.head < start);
                                    additional.get(i).is_some_and(|c| {
                                        item.contains(rope.char_to_byte(c.endpoints.head))
                                    })
                                });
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
                    if self.source_mode {
                        let (label, origin) =
                            self.source_line_number(item, bounds.left(), window, theme);
                        label.paint(origin, window, cx);
                    } else if let (Some(label), Some(text)) = (&item.marker, &projection.bullet) {
                        let origin = item.marker_text_origin(label);
                        let yanked_marker = projection.bullet_start.is_some_and(|marker| {
                            yank_bytes
                                .is_some_and(|bytes| bytes.contains(&(item.source_byte + marker)))
                        });
                        if yanked_marker {
                            window.paint_quad(fill(
                                item.marker_bounds(),
                                rgba(theme.vim_yank_background),
                            ));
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
                let text_bounds = if item.table.is_some() {
                    item.bounds.intersect(&table_viewport)
                } else if item.language.is_some() {
                    item.bounds
                } else if projection.rich.code && !self.source_mode {
                    item.code_background_bounds(&self.typography.document)
                } else {
                    bounds
                };
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: text_bounds,
                    }),
                    |window| {
                        let row_source = (!additional.is_empty() || !additional_marks.is_empty())
                            .then(|| {
                                rope.byte_to_char(item.source_byte)
                                    ..rope.byte_to_char(item.source_end)
                            });
                        let selections = row_source.as_ref().map_or(&[][..], |source| {
                            &additional[additional
                                .partition_point(|cursor| cursor.range.end < source.start)
                                ..additional
                                    .partition_point(|cursor| cursor.range.start <= source.end)]
                        });
                        if let Some((table, column)) = &item.table
                            && self.table_cell_selected(table, item.row, *column)
                        {
                            window.paint_quad(fill(item.bounds, rgba(theme.selection)));
                        }
                        let selected = projection.source_to_display(
                            selected_bytes.start.saturating_sub(item.source_byte),
                        )
                            ..projection.source_to_display(
                                selected_bytes.end.saturating_sub(item.source_byte),
                            );
                        item.layout
                            .paint_inline_background(item.origin, selected, window);
                        for span in projection
                            .rich
                            .spans
                            .iter()
                            .filter(|s| s.style == language::Style::Highlight)
                        {
                            for rect in item.layout.selection(span.bytes.clone(), item.origin) {
                                window.paint_quad(fill(
                                    rect,
                                    Hsla::from(rgb(theme.warning)).opacity(0.38),
                                ));
                            }
                        }
                        for range in self.comments.highlights(item.source_byte..item.source_end) {
                            for bounds in item.selection_background(range) {
                                window.paint_quad(fill(
                                    bounds,
                                    Hsla::from(rgb(theme.warning)).opacity(0.25),
                                ));
                            }
                        }
                        for matched in self.search_highlights(item.source_byte..item.source_end) {
                            for bounds in item.selection_background(matched) {
                                window.paint_quad(fill(bounds, rgba(theme.selection)));
                            }
                        }
                        for selection in selections
                            .iter()
                            .map(|cursor| &cursor.range)
                            .filter(|r| !r.is_empty())
                        {
                            let bytes = rope.char_to_byte(selection.start)
                                ..rope.char_to_byte(selection.end);
                            for rect in item.selection_background(&bytes) {
                                window.paint_quad(fill(rect, rgba(theme.selection)));
                            }
                        }
                        let neighbor =
                            |rects: &[Vec<Bounds<Pixels>>], neighbor: usize, last: bool| {
                                if item.table.is_some()
                                    || painted[neighbor].table.is_some()
                                    || item.language.is_some()
                                    || painted[neighbor].language.is_some()
                                {
                                    return None;
                                }
                                if last {
                                    rects[neighbor].last().copied()
                                } else {
                                    rects[neighbor].first().copied()
                                }
                            };
                        crate::selection_background::paint_row(
                            &selection_rects[index],
                            index
                                .checked_sub(1)
                                .and_then(|i| neighbor(&selection_rects, i, true)),
                            (index + 1 < painted.len())
                                .then(|| neighbor(&selection_rects, index + 1, false))
                                .flatten(),
                            text_bounds,
                            rgba(theme.selection).into(),
                            window,
                        );
                        // Markers are painted above; keep this pass to the body
                        // to avoid blending their translucent background twice.
                        let body_bounds = Bounds::from_corners(
                            point(item.origin.x.max(text_bounds.left()), text_bounds.top()),
                            text_bounds.bottom_right(),
                        );
                        crate::selection_background::paint_row(
                            &yank_rects[index],
                            index
                                .checked_sub(1)
                                .and_then(|i| neighbor(&yank_rects, i, true)),
                            (index + 1 < painted.len())
                                .then(|| neighbor(&yank_rects, index + 1, false))
                                .flatten(),
                            body_bounds,
                            rgba(theme.vim_yank_background).into(),
                            window,
                        );
                        if let Some(number) = &item.section_number {
                            number.paint_text(item.section_number_text_origin(number), window, cx);
                        }
                        if let Some(bytes) = yank_bytes
                            && let Some(color) = theme.vim_yank_foreground
                            && !yank_rects[index].is_empty()
                        {
                            let range = projection
                                .source_to_display(bytes.start.saturating_sub(item.source_byte))
                                ..projection
                                    .source_to_display(bytes.end.saturating_sub(item.source_byte));
                            item.layout.paint_highlighted_text(
                                item.origin,
                                range,
                                rgb(color).into(),
                                window,
                                cx,
                            );
                        } else {
                            item.layout.paint_text(item.origin, window, cx);
                        }
                        if selection.is_empty()
                            && Some(index) == caret_item
                            && let Some((_, bounds)) = item.inline_preview_at_byte(caret_byte)
                        {
                            window.paint_quad(
                                formula_selection_outline(bounds, theme).corner_radii(px(2.)),
                            );
                        }
                        if !self.source_mode
                            && let Some((_, checkbox)) =
                                item.task_checkbox(self.typography.buffer_font_size)
                        {
                            checkbox.paint(rgb(theme.muted), window);
                        }
                        if let Some(placeholder) = projection.placeholder {
                            let placeholder = if placeholder == "Text" {
                                i18n::t!("editor.text_placeholder")
                            } else {
                                placeholder
                            };
                            let mut hint = RichLine {
                                text: placeholder.into(),
                                code: true,
                                ..RichLine::default()
                            };
                            hint.spans.push(language::Span {
                                bytes: 0..placeholder.len(),
                                style: language::Style::Comment,
                            });
                            TextLayout::with_typography(
                                &hint,
                                0,
                                true,
                                false,
                                item.bounds.size.width,
                                Alignment::Left,
                                window,
                                theme,
                                &self.typography,
                            )
                            .paint(item.origin, window, cx);
                        }
                        let marks = row_source.as_ref().map_or(&[][..], |source| {
                            &additional_marks[additional_marks
                                .partition_point(|r| r.end < source.start)
                                ..additional_marks.partition_point(|r| r.start <= source.end)]
                        });
                        for marked in marked
                            .iter()
                            .cloned()
                            .chain(
                                marks
                                    .iter()
                                    .map(|r| rope.char_to_byte(r.start)..rope.char_to_byte(r.end)),
                            )
                            .filter(|r| r.start <= item.source_end && r.end >= item.source_byte)
                        {
                            let range = projection
                                .source_to_display(marked.start.saturating_sub(item.source_byte))
                                ..projection
                                    .source_to_display(marked.end.saturating_sub(item.source_byte));
                            for rect in item.layout.selection(range, item.origin) {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(rect.left(), rect.bottom() - px(3.)),
                                        size(rect.size.width, px(1.)),
                                    ),
                                    rgb(theme.accent),
                                ));
                            }
                        }
                    },
                );
                if let Some(image) = &item.image {
                    image.paint(
                        self.media_preview_selected(
                            rope.byte_to_char(item.source_byte),
                            rope.byte_to_char(item.source_end),
                        ),
                        theme,
                        window,
                        cx,
                    );
                }
                if let Some(formula) = &item.formula {
                    formula.paint(theme, window);
                }
                if let Some(diagram) = &item.diagram {
                    diagram.paint(
                        diagram.bounds.contains(&window.mouse_position()),
                        self.fenced_lines_selected(&diagram.diagram.lines),
                        &self.diagram_theme(theme),
                        window,
                        cx,
                    );
                }
            }
            self.paint_focus(&painted, bounds, theme.background, window);
            for table in visible_tables(&painted) {
                let width = table_viewport.size.width;
                if table.size.width <= width + px(0.5) {
                    continue;
                }
                let scale = width / table.size.width;
                let x = table_viewport.left() + (table_viewport.left() - table.left()) * scale;
                let y = table.bottom().min(bounds.bottom()) - px(3.);
                if y >= table.top().max(bounds.top()) {
                    window.paint_quad(
                        fill(
                            Bounds::new(point(x, y), size(width * scale, px(3.))),
                            rgb(theme.muted),
                        )
                        .corner_radii(px(1.5)),
                    );
                }
            }
            if let (Some(index), Some(origin)) = (caret_item, position) {
                self.paint_empty_document_hint(
                    Bounds::new(origin, caret_size),
                    painted[index].bounds.right(),
                    window,
                    cx,
                );
            }
            // Overlay controls must remain above all body rows at compact line heights.
            for item in &painted {
                self.paint_code_copy(item, &painted, window, cx);
            }
        });
        self.painted = painted;
        self.refresh_format_toolbar(window, cx);
        self.paint_section_controls(bounds, window, cx);
        let anchor = (self.top, self.column, self.top_offset);
        if self.scrollbar_visibility.anchor != Some(anchor) {
            self.scrollbar_visibility.anchor = Some(anchor);
            self.show_scrollbar(cx);
        }
        self.pointer_drag_events(window, cx);
        #[cfg(any(test, feature = "benchmarks"))]
        crate::performance::record_frame(self, surface.preparation_time + started.elapsed());
    }

    fn document_canvas(cx: &Context<Self>) -> impl IntoElement + use<> {
        let entity = cx.entity();
        let layout_entity = entity.clone();
        canvas(
            move |bounds, window, cx| {
                let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                // All controls use this frame's final row geometry, including
                // the first frame after scrolling or opening a dock.
                let (surface, controls) = layout_entity.update(cx, |editor, cx| {
                    let surface = editor.prepare_surface(bounds, window, cx);
                    let controls = surface.as_ref().map_or_else(Vec::new, |surface| {
                        let mut controls =
                            editor.prepaint_media_tooltips(&surface.rows, bounds, window, cx);
                        controls.extend(editor.prepaint_comment_bubbles(
                            &surface.rows,
                            bounds,
                            window,
                            cx,
                        ));
                        controls.extend(editor.prepaint_property_draft(
                            &surface.rows,
                            bounds,
                            window,
                            cx,
                        ));
                        controls
                    });
                    (surface, controls)
                });
                (hitbox, surface, controls)
            },
            move |bounds, (hitbox, surface, controls), window, cx| {
                let focus = entity.read(cx).focus.clone();
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                entity.update(cx, |editor, cx| {
                    if let Some(surface) = surface {
                        editor.paint_prepared_surface(surface, window, cx);
                    }
                    if editor.table_drag.is_some()
                        && let Some((_, indicator)) = editor.table_drop
                    {
                        window.paint_quad(fill(indicator, rgb(editor.document_theme(cx).accent)));
                    }
                    // Publish coordinates only after layout/scrolling has
                    // updated the rows used by bounds_for_range.
                    if focus.is_focused(window) {
                        window.invalidate_character_coordinates();
                    }
                    window
                        .set_cursor_style(editor.surface_cursor(window.mouse_position()), &hitbox);
                });
                for mut target in controls {
                    target.paint(window, cx);
                }
            },
        )
        .size_full()
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_lines(cx);
        if self.property_draft.take().is_some() {
            cx.notify();
        }
        self.dragging = false;
        self.selection_drag = None;
        self.scrollbar_drag = None;
        if self.begin_table_drag(event.position, cx) {
            window.focus(&self.focus, cx);
            cx.stop_propagation();
            return;
        }
        if let Some(index) = self.section_control_at(event.position) {
            self.toggle_section(index, cx);
            window.focus(&self.focus, cx);
            cx.stop_propagation();
            return;
        }
        if let Some(bounds) = self.bounds {
            let scrollbar = self.scrollbar(bounds);
            if scrollbar.scrollable() && scrollbar.track.contains(&event.position) {
                let on_thumb = scrollbar.thumb.contains(&event.position);
                self.scrollbar_drag = Some(ScrollbarDrag {
                    last_pointer: event.position.y,
                });
                self.show_scrollbar(cx);
                self.context_menu = None;
                self.table_hover = None;
                self.caret_reveal = None;
                window.focus(&self.focus, cx);
                if !on_thumb {
                    let progress =
                        scrollbar.progress(event.position.y, scrollbar.thumb.size.height / 2.);
                    self.scroll_to_offset(
                        progress as f64 * scrollbar.max_offset
                            - self.leading_space(bounds.size.height),
                        cx,
                    );
                }
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }
        // Edits/undo invalidate source coordinates before the next GPU frame.
        // Rebuild the bounded hit-test layout if an input arrives in that gap.
        if self.painted.is_empty()
            && let Some(bounds) = self.bounds
        {
            self.painted = self.layout_surface(bounds, window, cx);
        }
        if let Some(lines) = self.code_copy_at(event.position) {
            self.copy_code(lines, cx);
            cx.stop_propagation();
            return;
        }
        if let Some(row) = self.code_language_at(event.position) {
            if self.code_language.is_none() {
                self.open_code_language(row, window, cx);
            } else if event.click_count >= 2
                && self.multi_click(event.position, event.click_count, event.modifiers.shift, cx)
            {
            } else if let Some(hit) = self.mouse_hit(event.position) {
                self.begin_mouse_selection(hit, event.modifiers.shift, cx);
            }
            cx.stop_propagation();
            return;
        }
        self.finish_vim_change();
        if self.code_language.take().is_some() {
            self.reset_search_results();
        }
        if self.properties_mouse_down(event, window, cx)
            || self.media_mouse_down(event, window, cx)
            || self.formula_mouse_down(event, window, cx)
            || self.inline_preview_mouse_down(event, window, cx)
        {
            return;
        }
        self.context_menu = None;
        self.table_hover = None;
        window.focus(&self.focus, cx);
        if event.modifiers.alt
            && event.modifiers.shift
            && event.modifiers.number_of_modifiers() == 2
            && event.click_count == 1
        {
            self.begin_column_selection(event.position);
            cx.stop_propagation();
            return;
        }
        if event.modifiers.alt
            && event.modifiers.number_of_modifiers() == 1
            && event.click_count == 1
            && !self.vim.is_visual()
            && let Some(hit) = self.mouse_hit(event.position)
        {
            self.add_cursor(hit.caret, cx);
            cx.stop_propagation();
            return;
        }
        if let Some((bytes, marker)) = self.task_at(event.position) {
            let rope = self.buffer.rope();
            let range = rope.byte_to_char(bytes.start)..rope.byte_to_char(bytes.end);
            self.replace(range, marker, cx);
            cx.stop_propagation();
            return;
        }
        if event.modifiers.number_of_modifiers() == 0
            && let Some(hit) = self.toc_hit(event.position)
        {
            self.click_toc(hit, event.click_count, window, cx);
            cx.stop_propagation();
            return;
        }
        if !event.modifiers.shift
            && (event.modifiers.control || event.modifiers.platform)
            && event.click_count == 1
            && let Some(row) = self.footnote_at(event.position)
        {
            self.move_cursor(self.buffer.rope().line_to_char(row), false, cx);
            cx.stop_propagation();
            return;
        }
        if !event.modifiers.shift
            && (event.modifiers.control || event.modifiers.platform)
            && event.click_count == 1
            && let Some(target) = self.link_at(event.position)
        {
            self.follow_link(target, cx);
            cx.stop_propagation();
            return;
        }
        if self.bounds.is_some()
            && let Some(item) = self
                .painted
                .iter()
                .find(|p| p.bounds.contains(&event.position))
            && let Some((table, column)) = &item.table
        {
            let table = table.clone();
            let column = *column;
            let row = item.row;
            if table
                .cells(&self.buffer.snapshot(), row)
                .is_none_or(|cells| column >= cells.len())
            {
                self.select_cell(&table, row, column, false, cx);
                return;
            }
        }
        if event.click_count >= 2
            && self.multi_click(event.position, event.click_count, event.modifiers.shift, cx)
        {
            return;
        }
        if let Some(hit) = self.mouse_hit(event.position) {
            self.begin_mouse_selection(hit, event.modifiers.shift, cx);
        }
    }
}

impl Editor {
    fn surface_popups(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        [
            self.format_toolbar_view(window, cx),
            self.table_controls_view(cx),
            self.code_language_view(window, cx),
            self.context_menu_view(cx),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

fn canvas_popup_layer(pane: Bounds<Pixels>, popups: Vec<AnyElement>) -> impl IntoElement {
    canvas(
        move |_, window, cx| {
            if popups.is_empty() || pane.is_empty() {
                return;
            }
            let mut layer = div()
                .size_full()
                .relative()
                .overflow_hidden()
                .children(popups)
                .into_any_element();
            layer.layout_as_root(pane.size.into(), window, cx);
            // Escape the paper's clip without leaving the editor's focus
            // tree: shortcuts and focus-loss commit still work as usual.
            window.defer_draw(layer, pane.origin, 0, Some(ContentMask { bounds: pane }));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.vim_pending_input_subscription.is_none() {
            self.vim_pending_input_subscription =
                Some(cx.observe_pending_input(window, |editor, window, cx| {
                    let pending = editor.vim_pending_input(window);
                    if pending != editor.vim_pending_text {
                        editor.vim_pending_text = pending;
                        editor.painted.clear();
                        cx.notify();
                    }
                }));
        }
        ui::configure(window, cx);
        if self.panes.set_layout(ui::scale(cx), ui::panel_padding(cx)) {
            self.table_hover = None;
            self.context_menu = None;
        }
        self.sync_typography(cx);
        self.sync_section_number_depth(cx);
        self.reconcile_preview_edit();
        let theme = self.document_theme(cx);
        self.refresh_inspector_preview(&theme, cx);
        self.refresh_search(cx);
        let cursor_overlay = cx.entity();
        let scrollbar_entity = cx.entity();
        let outline_width = self.panes.width(window.viewport_size().width);
        let search_bar = self.search_bar(
            window.viewport_size().width
                - if self.panes.outline_visible && !self.panes.workspace_managed {
                    outline_width + ui::scaled(panes::DIVIDER, cx)
                } else {
                    px(0.)
                }
                - ui::scaled(2. * ui::panel_padding(cx), cx)
                - px(2.),
            cx,
        );
        let status = self.status_summary();
        let popups = self.surface_popups(window, cx);
        let (local_popups, canvas_popups) = if let Some(pane) = self.embedded_canvas_bounds() {
            (
                Vec::new(),
                (!popups.is_empty()).then(|| canvas_popup_layer(pane, popups)),
            )
        } else {
            (popups, None)
        };
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .when(!self.panes.workspace_managed, |root| {
                root.bg(rgb(ui::workspace_background(&theme, cx)))
            })
            .text_color(rgb(theme.text))
            .font(ui::font(cx))
            .text_size(ui::u(13.))
            .track_focus(&self.focus)
            .key_context(self.key_context(window))
            .on_action(cx.listener(Self::normal_before))
            .on_action(cx.listener(Self::run_shortcut))
            .on_action(cx.listener(Self::zoom_document))
            .on_key_down(cx.listener(Self::key_down))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .p(ui::u(ui::panel_padding(cx)))
                    .when(self.panes.workspace_managed, |row| row.p_0())
                    .child(self.pane_observer(cx))
                    .when(
                        self.panes.outline_visible && !self.panes.workspace_managed,
                        |row| {
                            row.child(self.outline_panel(outline_width, cx))
                                .child(self.pane_divider(outline_width, cx))
                        },
                    )
                    .child(
                        ui::panel(&theme, theme.background, cx)
                            .when(self.panes.workspace_managed, |panel| {
                                panel
                                    .rounded_none()
                                    .border_0()
                                    .when(ui::card_layout(cx), |panel| panel.rounded_b(ui::u(7.)))
                            })
                            .when(self.embedded.is_some(), |panel| {
                                panel.bg(transparent_black())
                            })
                            .id("editor-card")
                            .debug_selector(|| "editor-card".into())
                            .pb(ui::u(panes::EDITOR_VERTICAL_PADDING))
                            .when(self.embedded.is_some(), |panel| panel.pb_0())
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .children(search_bar)
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .id("document-surface")
                                            .debug_selector(|| "document-surface".into())
                                            .mt(ui::u(panes::EDITOR_VERTICAL_PADDING))
                                            .when(self.embedded.is_some(), |surface| surface.mt_0())
                                            .relative()
                                            .flex_1()
                                            .min_h_0()
                                            .overflow_hidden()
                                            .when(self.is_markdown(), |surface| {
                                                surface
                                                    .on_drop(cx.listener(Self::drop_external_paths))
                                                    .on_drop(cx.listener(|editor, entry: &DraggedEntry, window, cx| {
                                                        editor.drop_image(std::slice::from_ref(&entry.0), window, cx);
                                                    }))
                                            })
                                            .cursor(if self.table_drag.is_some() {
                                                CursorStyle::ClosedHand
                                            } else if self.table_hover.is_some() {
                                                CursorStyle::OpenHand
                                            } else {
                                                CursorStyle::IBeam
                                            })
                                            .on_hover(cx.listener(
                                                |editor, hovered: &bool, window, cx| {
                                                    if !hovered
                                                        && !editor.over_table_toolbar(
                                                            window.mouse_position(),
                                                        )
                                                        && editor.table_hover.take().is_some()
                                                    {
                                                        cx.notify();
                                                    }
                                                    editor.update_comment_hover(
                                                        hovered.then(|| window.mouse_position()),
                                                        cx,
                                                    );
                                                    if !editor.outline.is_empty()
                                                        || editor.painted.iter().any(|row| {
                                                            row.properties.is_some()
                                                                || row.diagram.is_some()
                                                                || row.image.is_some()
                                                                || row.projection.rich.code
                                                        })
                                                    {
                                                        cx.notify();
                                                    }
                                                },
                                            ))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(Self::mouse_down),
                                            )
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(
                                                    |editor, event: &MouseDownEvent, window, cx| {
                                                        editor.open_menu(
                                                            event.position,
                                                            window,
                                                            cx,
                                                        );
                                                        cx.stop_propagation();
                                                    },
                                                ),
                                            )
                                            .on_mouse_move(cx.listener(
                                                |editor, event: &MouseMoveEvent, _, cx| {
                                                    if editor.dragging {
                                                        return;
                                                    }
                                                    if editor.table_drag.is_some() {
                                                        editor
                                                            .update_table_drag(event.position, cx);
                                                        return;
                                                    }
                                                    // Canvas overlays follow the pointer without changing text layout.
                                                    editor.update_comment_hover(
                                                        Some(event.position),
                                                        cx,
                                                    );
                                                    if !editor.outline.is_empty()
                                                        || editor.painted.iter().any(|row| {
                                                            row.properties.is_some()
                                                                || row.diagram.is_some()
                                                                || row.image.is_some()
                                                                || row
                                                                    .code_copy_bounds(
                                                                        &editor.typography.document,
                                                                    )
                                                                    .is_some()
                                                        })
                                                    {
                                                        cx.notify();
                                                    }
                                                    editor.hover_table(event.position, cx);
                                                },
                                            ))
                                            .on_mouse_up(
                                                MouseButton::Left,
                                                cx.listener(
                                                    |editor, event: &MouseUpEvent, _, cx| {
                                                        if editor.dragging && matches!(editor.selection_drag, Some(selection::SelectionDrag::Column(_))) {
                                                            editor.update_column_selection(event.position, true, cx);
                                                            cx.notify();
                                                        }
                                                        if editor.dragging && editor.writing_enabled(WritingMode::Typewriter) {
                                                            // Defer centering until the pointer stops anchoring a selection.
                                                            editor.caret_reveal.get_or_insert(CaretReveal::KeepVisible { wrap_end: false });
                                                            cx.notify();
                                                        }
                                                        editor.dragging = false;
                                                        editor.selection_drag = None;
                                                        editor
                                                            .finish_table_drag(event.position, cx);
                                                    },
                                                ),
                                            )
                                            .on_mouse_up_out(
                                                MouseButton::Left,
                                                cx.listener(|editor, _, _, cx| {
                                                    editor.dragging = false;
                                                    editor.selection_drag = None;
                                                    editor.table_drag = None;
                                                    cx.notify();
                                                }),
                                            )
                                            .on_scroll(cx.listener(
                                                |editor, event: &ScrollEvent, _, cx| {
                                                    let delta = event
                                                        .delta
                                                        .pixel_delta(px(editor.line_height()));
                                                    editor.show_scrollbar(cx);
                                                    editor.context_menu = None;
                                                    editor.table_hover = None;
                                                    editor.table_drag = None;
                                                    editor.scroll_document(delta, event.modifiers.shift);
                                                    editor.request_analysis(false);
                                                    cx.notify();
                                                },
                                            ))
                                            .child(Self::document_canvas(cx))
                                            .when(self.is_markdown() && cx.has_active_drag(), |surface| {
                                                surface.child(Self::image_drop_guide(cx))
                                            })
                                            .when(
                                                self.loading || self.waiting_for_first_analysis,
                                                |surface| {
                                                    surface.child(
                                                        div()
                                                            .absolute()
                                                            .top_0()
                                                            .left_0()
                                                            .size_full()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(i18n::t!("common.loading")),
                                                    )
                                                },
                                            )
                                            .children(self.table_grip_view(cx))
                                            .children(local_popups),
                                    )
                                    .child(
                                        div()
                                            .id("editor-scrollbar-track")
                                            .debug_selector(|| "editor-scrollbar-track".into())
                                            .absolute()
                                            .right_0()
                                            .top_0()
                                            .bottom_0()
                                            .w(px(SCROLLBAR_TRACK_WIDTH))
                                            .cursor(CursorStyle::Arrow)
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(Self::mouse_down),
                                            )
                                            .on_hover(cx.listener(
                                                |editor, hovered: &bool, _, cx| {
                                                    editor.hover_scrollbar(*hovered, cx);
                                                },
                                            ))
                                            .child(
                                                canvas(
                                                    |_, _, _| (),
                                                    move |_, _, window, cx| {
                                                        let editor = scrollbar_entity.read(cx);
                                                        if let Some(bounds) = editor.bounds {
                                                            let scrollbar =
                                                                editor.scrollbar(bounds);
                                                            if scrollbar.scrollable()
                                                                && editor.scrollbar_visible()
                                                            {
                                                                window.paint_quad(fill(
                                                                    Bounds::new(
                                                                        point(
                                                                            bounds.right() - px(6.),
                                                                            scrollbar.thumb.top(),
                                                                        ),
                                                                        size(
                                                                            px(4.),
                                                                            scrollbar
                                                                                .thumb
                                                                                .size
                                                                                .height,
                                                                        ),
                                                                    ),
                                                                    rgba(
                                                                        editor
                                                                            .document_theme(cx)
                                                                            .scrollbar,
                                                                    ),
                                                                ));
                                                            }
                                                        }
                                                    },
                                                )
                                                .size_full(),
                                            ),
                                    ),
                            ),
                    ),
            )
            .when(!self.panes.workspace_managed, |root| {
                root.child(
                    div()
                        .id("status-bar")
                        .debug_selector(|| "status-bar".into())
                        .h(ui::u(30.))
                        .flex_none()
                        .px_4()
                        .flex()
                        .items_center()
                        .text_size(ui::u(11.))
                        .overflow_hidden()
                        .bg(rgb(ui::workspace_background(&theme, cx)))
                        .text_color(rgb(theme.muted))
                        .gap_2()
                        .child(
                            ui::icon_button(
                                "toggle-outline-panel",
                                ui::Icon::ListTree,
                                if self.panes.outline_visible {
                                    i18n::t!("workspace.close_outline")
                                } else {
                                    i18n::t!("workspace.show_outline")
                                },
                                self.panes.outline_visible,
                                false,
                                &theme,
                            )
                            .on_click(cx.listener(
                                |editor, _, _, cx| {
                                    editor.toggle_outline_panel(cx);
                                },
                            )),
                        )
                        .child(div().min_w_0().truncate().child(status)),
                )
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        cursor_overlay.update(cx, |editor, cx| {
                            editor.paint_cursor_overlay(bounds, window, cx);
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .children(canvas_popups)
            .children(self.local_inspector_view())
    }
}

#[cfg(test)]
mod tests {
    use super::Editor;
    use gpui::{Bounds, TestAppContext, point, px, size};
    use language::{Analysis, RichLine, Viewport};

    #[gpui::test]
    fn media_prefetch_warms_the_next_screen_before_it_is_laid_out(cx: &mut TestAppContext) {
        use gpui::AppContext;
        use std::time::{Duration, Instant};

        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::new(8, 8)
            .save(dir.path().join("image.png"))
            .unwrap();
        std::fs::write(
            dir.path().join("board.excalidraw"),
            include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        )
        .unwrap();
        let source = format!(
            "{}![[image.png]]\n![[board.excalidraw]]\n```mermaid\nflowchart LR\nA-->B\n```\n\n$$x^2$$\n\n# Heading $y$\n\n| Header |\n| --- |\n| $z$ |\n{}![[far.excalidraw]]",
            "body\n".repeat(22),
            "body\n".repeat(50)
        );
        // A separate host keeps automatic window redraws from accidentally
        // warming the test document with a larger viewport.
        let (_, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        let e = visual.new(|cx| {
            let mut e = Editor::with_contents(None, &source, cx);
            e.path = Some(dir.path().join("note.md"));
            e
        });
        visual.update(|window, cx| {
            e.update(cx, |e, cx| {
                let bounds = Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(900.), px(19. * e.line_height())),
                );
                let deadline = Instant::now() + Duration::from_secs(5);
                while e.outline_revision.is_none() {
                    e.poll_analysis(cx);
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(1));
                }
                let rows = e.prepare_surface(bounds, window, cx).unwrap().rows;
                assert!(
                    rows.iter()
                        .all(|r| r.row < 22 && r.image.is_none() && r.diagram.is_none())
                );
                assert_eq!(
                    e.drawing_dependencies(),
                    [dir.path().join("board.excalidraw")]
                );
                assert_eq!(
                    e.formulae.request_count(),
                    3,
                    "block, heading, and table-cell math"
                );
                e.poll_media(cx);
            })
        });
        visual.run_until_parked();
        // Five mixed jobs need two dispatches. No layout between them.
        e.update(visual, |e, cx| e.poll_media(cx));
        visual.run_until_parked();
        visual.update(|window, cx| {
            e.update(cx, |e, cx| {
                for top in [22, 23, 24, 29, 31, 35] {
                    e.restore_scroll(
                        crate::ScrollPosition {
                            row: top,
                            column: 0,
                            offset: 0.,
                        },
                        cx,
                    );
                    let rows = e
                        .prepare_surface(e.bounds.unwrap(), window, cx)
                        .unwrap()
                        .rows;
                    let first = rows.iter().find(|r| r.row == top).unwrap();
                    match top {
                        22 | 23 => assert!(first.image.as_ref().unwrap().controls().backdrop),
                        24 => assert!(first.diagram.as_ref().unwrap().image().is_some()),
                        29 => assert!(first.formula.is_some()),
                        _ => assert_eq!(first.layout.inline_preview_count(), 1),
                    }
                }
            })
        });
    }

    #[gpui::test]
    fn follow_window_uses_spare_width_before_wrapping_prose_and_cells(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let prefix = "说明： ";
        let cell_text = "longer description ".repeat(6);
        let source = format!(
            "{prefix}{}\n\n| ID | 说明 |\n| --- | --- |\n| A | {cell_text}|\n",
            "long_identifier_".repeat(32),
        );
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
        for (limit, window_width, cell_fits) in [
            (Some(400), 2200., false),
            (None, 2200., true),
            (None, 1100., false),
            (None, 2200., true),
        ] {
            visual.update(|_, cx| settings::update(cx, |s| s.markdown_content_width = limit));
            visual.simulate_resize(size(px(window_width), px(800.)));
            visual.run_until_parked();
            editor.read_with(visual, |e, _| {
                let prose = &e.painted[0];
                assert!(prose.layout.unwrapped_width() > prose.bounds.size.width);
                // The identifier must split even on a fresh line. Its first
                // characters should use the space still available after the prefix.
                let byte = prefix.len() + 8;
                let position = prose.position(byte);
                assert_eq!(position.y, prose.origin.y);
                assert_eq!(prose.index_at(position), byte);

                let cells: Vec<_> = e.painted.iter().filter(|p| p.row == 4).collect();
                assert_eq!(cells.len(), 2);
                let description = &cells[1];
                let table_width = description.bounds.right() - cells[0].bounds.left();
                let natural = description.layout.unwrapped_width();
                assert!(natural > px(600.));
                if cell_fits {
                    assert!(description.bounds.size.width >= natural + px(20.));
                    assert_eq!(
                        description.layout.height(),
                        px(description.layout.line_height())
                    );
                    assert!(table_width < prose.bounds.size.width);
                } else {
                    assert_eq!(table_width, prose.bounds.size.width);
                    assert!(description.layout.height() > px(description.layout.line_height()));
                }
                assert_eq!(e.buffer.rope().to_string(), source);
            });
        }
    }

    #[gpui::test]
    fn markdown_content_width_reflows_open_document_without_moving_the_caret(
        cx: &mut TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let source = format!(
            "opening\n{}\n{}",
            "soft wrapped words ".repeat(90),
            "later paragraph\n".repeat(50)
        );
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
        visual.simulate_resize(size(px(2300.), px(500.)));
        let (wide, track) = editor.read_with(visual, |e, _| {
            let pane = e.bounds.unwrap();
            assert!(pane.size.width > px(1800.));
            let body = e.painted[0].bounds;
            assert_eq!(body.size.width, px(900.));
            assert_eq!(body.left() - pane.left(), pane.right() - body.right());
            (
                e.painted[1].layout.height(),
                e.scrollbar(pane).track.right(),
            )
        });
        visual.update(|_, cx| settings::update(cx, |s| s.markdown_content_width = Some(400)));
        visual.run_until_parked();
        let before = editor.update(visual, |e, cx| {
            let row = &e.painted[1];
            assert_eq!(row.bounds.size.width, px(400.));
            assert!(row.layout.height() > wide);
            let before = crate::ScrollPosition {
                row: 1,
                column: 0,
                offset: f32::from(row.layout.height()) * 0.75,
            };
            // The caret and its selection are in the scrolled-off first row.
            e.cursor = 2;
            e.restore_scroll(before, cx);
            before
        });
        visual.run_until_parked();
        assert_eq!(editor.read_with(visual, |e, _| e.recovery_scroll()), before);

        visual.update(|_, cx| settings::update(cx, |s| s.markdown_content_width = None));
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            let pane = e.bounds.unwrap();
            let row = &e.painted[0];
            assert_eq!(row.row, before.row);
            assert_eq!(row.bounds.size.width, pane.size.width - px(64.));
            assert!(row.layout.height() < px(before.offset));
            assert!(px(e.top_offset) < row.layout.height());
            assert_eq!(e.selection(), 0..2);
            assert_eq!(e.scrollbar(pane).track.right(), track);
            assert_eq!(e.buffer.rope().to_string(), source);
            assert!(!e.is_dirty());
        });

        visual.update(|_, cx| settings::update(cx, |s| s.markdown_content_width = Some(900)));
        visual.simulate_resize(size(px(640.), px(500.)));
        editor.read_with(visual, |e, _| {
            let pane = e.bounds.unwrap();
            assert!(pane.size.width < px(500.), "the outline takes panel space");
            let body = e.painted[0].bounds;
            assert_eq!(body.size.width, pane.size.width - px(64.));
            assert_eq!(body.left() - pane.left(), px(32.));
        });

        editor.update(visual, |e, cx| e.toggle_mode(cx));
        visual.run_until_parked();
        let source_layout = editor.read_with(visual, |e, _| e.painted[0].bounds);
        visual.update(|_, cx| settings::update(cx, |s| s.markdown_content_width = Some(320)));
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            assert!(e.source_mode);
            assert_eq!(e.painted[0].bounds, source_layout);
            assert_eq!(
                source_layout.left() - e.bounds.unwrap().left(),
                e.source_gutter
            );
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn mouse_selection_scrolls_only_outside_the_viewport(cx: &mut TestAppContext) {
        use gpui::{MouseButton, MouseDownEvent, MouseUpEvent};

        cx.update(theme::init);
        let source = "**alpha** beta gamma\n".repeat(120);
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
        visual.simulate_resize(size(px(900.), px(320.)));
        editor.update(visual, |editor, cx| {
            editor.restore_scroll(
                crate::ScrollPosition {
                    row: 40,
                    column: 0,
                    offset: 0.,
                },
                cx,
            );
        });
        let (before, start, inside, outside) = editor.read_with(visual, |editor, _| {
            let bounds = editor.bounds.unwrap();
            let first = editor.painted.first().unwrap();
            let row = editor.painted.iter().find(|row| row.row == 45).unwrap();
            (
                editor.recovery_scroll(),
                row.origin + point(px(20.), px(6.)),
                point(first.origin.x + px(20.), bounds.top() + px(2.)),
                point(first.origin.x + px(20.), bounds.top() - px(100.)),
            )
        });
        for clicks in 1..=3 {
            editor.update(visual, |editor, cx| editor.restore_scroll(before, cx));
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position: start,
                click_count: clicks,
                modifiers: Default::default(),
                first_mouse: false,
            });
            visual.simulate_mouse_move(inside, Some(MouseButton::Left), Default::default());
            let selected = editor.read_with(visual, |editor, _| {
                assert_eq!(editor.recovery_scroll(), before);
                let selection = editor.selection();
                assert!(!selection.is_empty());
                assert_eq!(editor.buffer.rope().char_to_line(selection.start), 40);
                selection
            });
            visual.simulate_mouse_move(outside, Some(MouseButton::Left), Default::default());
            let after = editor.read_with(visual, |editor, _| {
                assert!(editor.top < before.row);
                assert!(editor.selection().start < selected.start);
                editor.recovery_scroll()
            });
            visual.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position: outside,
                click_count: clicks,
                modifiers: Default::default(),
            });
            visual.simulate_mouse_move(outside, None, Default::default());
            editor.read_with(visual, |editor, _| {
                assert!(!editor.dragging);
                assert_eq!(editor.recovery_scroll(), after);
            });
        }
    }

    #[gpui::test]
    fn wide_table_paste_starts_left_and_scrolls_to_measured_end(cx: &mut TestAppContext) {
        use super::visible_tables;
        use gpui::IntoElement;

        cx.update(theme::init);
        let prefix = "before\n\n";
        let table = format!(
            "{}|\n{}|\n{}|",
            "| ID ".repeat(8),
            "| --- ".repeat(8),
            "| 这是一段较长的说明文字 ".repeat(8),
        );
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, prefix, |e| {
            e.cursor = prefix.len();
            e.anchor = e.cursor;
        });
        let draw = |visual: &mut gpui::VisualTestContext| {
            visual.draw(point(px(0.), px(0.)), size(px(650.), px(500.)), |_, _| {
                editor.clone().into_any_element()
            });
        };
        draw(visual);
        editor.update(visual, |e, cx| {
            e.table_horizontal = 100.;
            e.paste_text(&table, cx);
            e.analysis = None;
        });
        draw(visual);
        editor.update(visual, |e, _| {
            let viewport = e.table_viewport(e.bounds.unwrap());
            let span = visible_tables(&e.painted).next().unwrap();
            assert_eq!(span.left(), viewport.left());
            assert!(span.size.width > px(8. * 80.));
            assert_eq!(e.buffer.rope().to_string(), format!("{prefix}{table}"));
            let byte = e.buffer.rope().char_to_byte(e.cursor);
            let cell = e.painted.iter().find(|p| p.contains(byte)).unwrap();
            assert_eq!((cell.row, cell.table.as_ref().unwrap().1), (4, 0));
            assert!(viewport.contains(&cell.position(byte)));
            let before = e.recovery_scroll();
            e.scroll_document(point(px(0.), px(-2000.)), true);
            assert_eq!(e.recovery_scroll(), before);
        });
        draw(visual);
        editor.update(visual, |e, cx| {
            let viewport = e.table_viewport(e.bounds.unwrap());
            let span = visible_tables(&e.painted).next().unwrap();
            assert_eq!(span.right(), viewport.right());
            // Scrolling alone must not move the insertion point. Explicitly
            // enter the last cell before testing an in-cell paste.
            let last = e.painted.last().unwrap();
            assert!(!last.contains(e.buffer.rope().char_to_byte(e.cursor)));
            e.move_cursor(e.buffer.rope().byte_to_char(last.source_end), false, cx);
            e.paste_text("!", cx);
            e.analysis = None;
        });
        draw(visual);
        editor.read_with(visual, |e, _| {
            assert!(
                e.table_horizontal > 0.,
                "cell paste must not reset the table"
            );
        });
        visual.simulate_keystrokes("ctrl-home");
        editor.read_with(visual, |e, _| assert_eq!(e.table_horizontal, 0.));
    }

    #[gpui::test]
    fn pasted_table_reveals_last_cell_without_losing_context(cx: &mut TestAppContext) {
        use gpui::IntoElement;

        cx.update(theme::init);
        let prefix = "before\n".repeat(60);
        let table = "| 模块 | 状态 |\n| --- | --- |\n| 甲 | 完成 |\n| 乙 | 待办 |";
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, &prefix, |e| {
            e.cursor = prefix.len();
            e.anchor = e.cursor;
        });
        visual.simulate_resize(size(px(700.), px(320.)));
        editor.update(visual, |e, cx| {
            e.paste_text(table, cx);
            // Exercise the frame where table geometry is already available.
            e.analysis = None;
        });
        visual.draw(point(px(0.), px(0.)), size(px(700.), px(320.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.read_with(visual, |e, _| {
            let rope = e.buffer.rope();
            assert_eq!(rope.to_string(), format!("{prefix}{table}"));
            let bounds = e.bounds.unwrap();
            let byte = rope.char_to_byte(e.cursor);
            let cell = e
                .painted
                .iter()
                .find(|r| r.contains(byte))
                .expect("visible caret");
            assert_eq!(cell.row, 63);
            assert_eq!(cell.table.as_ref().unwrap().1, 1);
            assert!(bounds.contains(&cell.position(byte)));
            assert!(
                e.painted
                    .iter()
                    .any(|r| r.row == 60 && r.bounds.top() >= bounds.top())
            );
        });
    }

    #[gpui::test]
    fn clipboard_paste_reveals_the_caret_with_tail_context(cx: &mut TestAppContext) {
        use crate::basic_shortcut_tests::focused_editor;
        use gpui::ClipboardItem;

        cx.update(theme::init);
        let prefix = "before\n".repeat(60);
        let source = format!("{prefix}replace me");
        for (payload, long) in [
            ("new text".to_owned(), false),
            (
                format!("# Pasted heading\n\n{}", "more content\n".repeat(120)),
                true,
            ),
            (format!("{}\nlast", "wrapped prose ".repeat(100)), true),
            ("wrapped prose ".repeat(500), true),
        ] {
            let (editor, visual) = focused_editor(cx, &source, |editor| {
                editor.cursor = prefix.len();
                editor.anchor = source.len();
            });
            visual.simulate_resize(size(px(700.), px(320.)));
            let before = crate::ScrollPosition {
                row: 53,
                column: 0,
                offset: 0.,
            };
            editor.update(visual, |editor, cx| editor.restore_scroll(before, cx));
            visual
                .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(payload.clone())));
            visual.simulate_keystrokes("ctrl-v");
            editor.read_with(visual, |editor, _| {
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    format!("{prefix}{payload}")
                );
                assert_eq!(editor.cursor, prefix.len() + payload.len());
                assert!(editor.selection().is_empty());
                let bounds = editor.bounds.unwrap();
                let (caret, line_height) = editor
                    .painted
                    .iter()
                    .rev()
                    .find(|row| row.contains(editor.cursor))
                    .map(|row| (row.position(editor.cursor), px(row.layout.line_height())))
                    .expect("paste must lay out the caret at the end");
                assert!(bounds.contains(&caret));
                assert!(caret.y + line_height <= bounds.bottom() + px(0.01));
                if long {
                    assert!(
                        caret.y + px(0.01) >= bounds.top() + bounds.size.height / 2.,
                        "less than half a viewport before the pasted end: {caret:?}, {bounds:?}"
                    );
                    assert!(editor.painted.first().unwrap().source_byte >= prefix.len());
                } else {
                    assert_eq!(editor.recovery_scroll(), before);
                }
            });
            visual.simulate_input("!");
            editor.read_with(visual, |editor, _| {
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    format!("{prefix}{payload}!")
                );
                let cursor = editor.buffer.rope().char_to_byte(editor.cursor);
                assert!(editor.painted.iter().any(|row| {
                    row.contains(cursor) && editor.bounds.unwrap().contains(&row.position(cursor))
                }));
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn yank_paint_preserves_wrapped_markdown_and_table_geometry(cx: &mut TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let source = concat!(
            "- **中文🙂** and `code` with enough words to wrap across several visual lines ",
            "more prose and more prose and more prose and more prose and more prose ",
            "more prose and more prose and more prose and more prose and more prose ",
            "more prose and more prose and more prose and more prose and more prose\n",
            "\n",
            "| Center | Right |\n",
            "| :---: | ---: |\n",
            "| 中文 and **wrapped text with more words** | `code` |\n"
        );
        for mode in [theme::ThemeMode::Dark, theme::ThemeMode::Light] {
            for source_mode in [false, true] {
                for foreground in [None, Some("#ff00aa")] {
                    cx.update(|cx| {
                        theme::set_mode(mode, cx);
                        let name = theme::theme(cx).name;
                        let overrides = serde_json::from_value(serde_json::json!({
                            (name): {
                                "vim_yank_background": "#abcdef80",
                                "vim_yank_foreground": foreground
                            }
                        }))
                        .unwrap();
                        theme::set_overrides(overrides, cx);
                        assert_eq!(
                            theme::theme(cx).vim_yank_foreground,
                            foreground.map(|_| 0xff00aa)
                        );
                    });
                    let (editor, visual) = cx.add_window_view(|window, cx| {
                        let mut editor = Editor::with_contents(None, source, cx);
                        editor.source_mode = source_mode;
                        editor.vim.set_mode(Some(crate::vim::Mode::Normal));
                        window.focus(&editor.focus, cx);
                        editor
                    });
                    let draw = |visual: &mut gpui::VisualTestContext| {
                        visual.draw(point(px(0.), px(0.)), size(px(500.), px(800.)), |_, _| {
                            editor.clone().into_any_element()
                        });
                    };
                    draw(visual);
                    let geometry = |editor: &Editor| {
                        editor
                            .painted
                            .iter()
                            .map(|row| {
                                (
                                    row.row,
                                    row.column,
                                    row.origin,
                                    row.layout.height(),
                                    row.layout.position(row.projection.rich.text.len()),
                                )
                            })
                            .collect::<Vec<_>>()
                    };
                    let before = visual.update(|_, cx| geometry(editor.read(cx)));
                    editor.update(visual, |editor, cx| {
                        let end = editor.buffer.rope().len_chars();
                        editor.operate_vim_cursors(
                            ::vim::Operator::Yank,
                            vec![Some((0..end, true))],
                            cx,
                        );
                    });
                    draw(visual);
                    visual.update(|_, cx| {
                        let editor = editor.read(cx);
                        let bytes = &editor.vim_yank.as_ref().unwrap().bytes;
                        assert_eq!(*bytes, 0..source.len());
                        assert_eq!(geometry(editor), before);
                        assert!(editor.selection().is_empty());
                        assert!(
                            editor
                                .painted
                                .iter()
                                .any(|row| row.layout.height() > px(row.layout.line_height()))
                        );
                        let blank = editor.painted.iter().find(|row| row.row == 1);
                        if source_mode {
                            assert!(!blank.unwrap().selection_background(bytes).is_empty());
                        } else {
                            assert!(blank.is_none());
                        }
                        if !source_mode {
                            assert!(editor.painted.iter().any(|row| row.table.is_some()));
                            for row in editor.painted.iter().filter(|row| row.table.is_some()) {
                                assert!(!row.selection_background(bytes).is_empty());
                            }
                        }
                    });
                    visual
                        .executor()
                        .advance_clock(std::time::Duration::from_millis(200));
                    visual.run_until_parked();
                    draw(visual);
                    visual.update(|_, cx| {
                        assert!(editor.read(cx).vim_yank.is_none());
                        assert_eq!(geometry(editor.read(cx)), before);
                    });
                    visual.update(|window, _| window.remove_window());
                }
            }
        }
    }

    #[gpui::test]
    fn table_remeasure_reuses_shapes_but_recomputes_screen_coordinates(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = format!(
            "| a | b |\n|---|---|\n{}",
            "| unique 中文 **long content that wraps inside the cell** | second |\n".repeat(20)
        );
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.caret_reveal = None;
                let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(600.)));
                editor.table_widths.begin_frame();
                let first = editor.measure_surface(bounds, window, cx);
                editor.top_offset = 10.;
                editor.table_widths.begin_frame();
                let second = editor.measure_surface(bounds, window, cx);
                let a = first.iter().find(|row| row.row == 2).unwrap();
                let b = second.iter().find(|row| row.row == 2).unwrap();
                assert!(std::sync::Arc::ptr_eq(&a.layout, &b.layout));
                assert!(std::sync::Arc::ptr_eq(&a.projection, &b.projection));
                assert_eq!(a.origin.y - b.origin.y, px(10.));
                // A visible ASCII caret stop, not the hidden closing "**".
                let caret = b.source_byte + 1;
                assert_eq!(b.index_at(b.position(caret)), caret);

                let narrow = Bounds::new(bounds.origin, size(px(400.), px(600.)));
                let cached = editor.measure_surface(narrow, window, cx);
                editor.table_widths = Default::default();
                let fresh = editor.measure_surface(narrow, window, cx);
                let c = cached.iter().find(|row| row.row == 2).unwrap();
                assert!(!std::sync::Arc::ptr_eq(&b.layout, &c.layout));
                assert_eq!(cached.len(), fresh.len());
                for (cached, fresh) in cached.iter().zip(&fresh) {
                    assert_eq!(cached.bounds, fresh.bounds);
                    assert_eq!(cached.source_byte, fresh.source_byte);
                    assert_eq!(cached.projection.rich.text, fresh.projection.rich.text);
                }
            });
        });
    }

    #[gpui::test]
    fn bare_separator_in_a_quote_renders_like_a_spaced_separator(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let measure = |cx: &mut TestAppContext, separator| {
            let source = format!("> **hello**\n{separator}\n> - item");
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
            visual.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(400.)));
                    editor
                        .measure_surface(bounds, window, cx)
                        .into_iter()
                        .map(|r| {
                            (
                                r.row,
                                r.projection.rich.text.clone(),
                                r.projection.quote_depth,
                                r.origin,
                            )
                        })
                        .collect::<Vec<_>>()
                })
            })
        };
        assert_eq!(measure(cx, ">"), measure(cx, "> "));
    }

    #[gpui::test]
    fn empty_quote_rows_keep_borders_caret_and_enter_exit(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "> first\n> \n> \n> \n> > nested\n> >\n> >\n> > \n> > last\n";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(900.)));
                let rows = editor.measure_surface(bounds, window, cx);
                for (number, depth) in [(2, 1), (6, 2)] {
                    assert!(rows.iter().all(|row| row.row != number - 1));
                    let row = rows.iter().find(|row| row.row == number).unwrap();
                    assert!(row.projection.rich.text.is_empty());
                    assert_eq!(row.projection.quote_depth, depth);
                    assert!(row.bounds.size.height > px(0.));
                    assert_eq!(row.index_at(row.position(row.source_end)), row.source_end);
                    let previous = rows.iter().find(|row| row.row == number - 2).unwrap();
                    for level in 0..depth {
                        assert_eq!(
                            row.quote_border_bounds(level, &editor.typography.document)
                                .left(),
                            previous
                                .quote_border_bounds(level, &editor.typography.document)
                                .left(),
                        );
                    }
                }
                editor.source_mode = true;
                let raw = editor.measure_surface(bounds, window, cx);
                assert_eq!(
                    raw.iter()
                        .find(|row| row.row == 1)
                        .unwrap()
                        .projection
                        .rich
                        .text,
                    "> "
                );
                assert_eq!(
                    raw.iter()
                        .find(|row| row.row == 5)
                        .unwrap()
                        .projection
                        .rich
                        .text,
                    "> >"
                );
                editor.source_mode = false;
                let end = editor.line_end(6);
                editor.move_cursor(end, false, cx);
                let active = editor.measure_surface(bounds, window, cx);
                assert!(
                    active
                        .iter()
                        .find(|row| row.row == 6)
                        .unwrap()
                        .projection
                        .rich
                        .text
                        .is_empty()
                );
                editor.insert_newline(cx);
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    "> first\n> \n> \n> \n> > nested\n> \n> \n> > \n> > last\n"
                );
                editor.execute(crate::interaction::Command::Undo, cx);
                assert_eq!(editor.buffer.rope().to_string(), source);
            });
        });
    }

    #[gpui::test]
    fn empty_table_tail_does_not_split_the_following_code_block(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "| Feature | Status | Shortcut |\n| :--- | :---: | ---: |\n| Soft wrapping | Ready | Automatic |\n| Editable tables | Ready | Ctrl/Cmd+T |\n| New table row | Ready | Ctrl/Cmd+Enter |\n|  |  |  |\n\n\n```\n\n```";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(900.)));
                let rows = editor.measure_surface(bounds, window, cx);
                assert_eq!(
                    rows.iter()
                        .filter(|row| row.row == 5 && row.table.is_some())
                        .count(),
                    3
                );
                let code: Vec<_> = rows.iter().filter(|row| row.projection.rich.code).collect();
                assert_eq!(code.len(), 1, "only the empty body row is visible");
                assert_eq!(code[0].row, 9);
                assert_eq!(code[0].projection.placeholder, None);
                assert!(
                    !rows.iter().any(|row| row.row == 10),
                    "closing fence must stay hidden"
                );
                for row in code {
                    assert_eq!(row.projection.rich.block.fence_lines, Some(8..11));
                    assert_eq!(row.index_at(row.position(row.source_end)), row.source_end);
                }
                editor.source_mode = true;
                let rows = editor.measure_surface(bounds, window, cx);
                assert!(rows.iter().all(|row| row.table.is_none()));
                assert_eq!(rows.iter().filter(|row| row.row == 10).count(), 1);
                assert_eq!(editor.buffer.rope().to_string(), source);
                assert!(!editor.is_dirty());
            });
        });
    }

    #[gpui::test]
    fn rendered_lists_shift_one_character_without_changing_source(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "1.\n1. \n*\n* \n-\n- ";
        let (editor, cx) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        for source_mode in [false, true] {
            cx.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.source_mode = source_mode;
                    let rows = editor.measure_surface(
                        Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(600.))),
                        window,
                        cx,
                    );
                    for row in [0, 2, 4] {
                        let bare = rows.iter().find(|r| r.row == row).unwrap();
                        let list = rows.iter().find(|r| r.row == row + 1).unwrap();
                        if source_mode {
                            assert_eq!(list.origin.x, bare.origin.x);
                        } else {
                            let shift = list.origin.x - list.marker_width() - bare.origin.x;
                            assert!((f32::from(shift) - 8.).abs() < 0.001);
                            assert!(list.marker_width() > px(0.));
                            let end = list.source_end;
                            assert_eq!(list.index_at(list.position(end)), end);
                        }
                    }
                    assert_eq!(editor.buffer.rope().to_string(), source);
                });
            });
        }
    }

    #[gpui::test]
    fn code_copy_click_preserves_selection_and_does_not_start_drag(cx: &mut TestAppContext) {
        use gpui::{IntoElement, MouseButton, MouseDownEvent};
        cx.update(theme::init);
        let source = "```rust\nlet x = 1;\n```\n";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                let position = editor.painted[0]
                    .code_copy_bounds(&editor.typography.document)
                    .unwrap()
                    .center();
                let selection = editor.selection();
                editor.mouse_down(
                    &MouseDownEvent {
                        position,
                        button: MouseButton::Left,
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().unwrap(),
                    "let x = 1;\n"
                );
                assert_eq!(editor.selection(), selection);
                assert!(!editor.dragging);
                assert!(!editor.is_dirty());
            });
        });
    }

    #[gpui::test]
    fn footnote_navigation_and_inline_breaks_use_painted_coordinates(cx: &mut TestAppContext) {
        use gpui::{CursorStyle, IntoElement, MouseDownEvent};
        use std::time::Duration;
        cx.update(theme::init);
        let source = "A<br>B[^n].\n\n[^n]: **note**\n\nEND";
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            let snapshot = editor.buffer.snapshot();
            let viewport = Viewport::new(0..snapshot.rope.len_lines(), 0);
            let contexts = language::local_block_contexts(&snapshot, viewport.lines.clone(), 256);
            editor.analysis = Some(Analysis {
                revision: snapshot.revision,
                display_revision: snapshot.revision,
                viewport,
                provisional: false,
                outline: Default::default(),
                formulae: Default::default(),
                rows: contexts
                    .into_iter()
                    .map(|block| RichLine {
                        block,
                        ..Default::default()
                    })
                    .collect(),
                elapsed: Duration::ZERO,
            });
            editor.cursor = snapshot.rope.len_chars();
            editor.anchor = editor.cursor;
            editor
        });
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        for (from, to) in [(0, 2), (2, 0)] {
            visual.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    let row = editor.painted.iter().find(|row| row.row == from).unwrap();
                    let target = row
                        .layout
                        .selection(row.projection.links[0].display.clone(), row.origin)[0]
                        .center();
                    assert_eq!(editor.footnote_at(target), Some(to));
                    assert_eq!(editor.surface_cursor(target), CursorStyle::PointingHand);
                    if from == 0 {
                        assert!(row.layout.height() >= px(row.layout.line_height() * 2.));
                        assert_eq!(row.projection.rich.text, "A\nB¹.");
                    }
                    editor.mouse_down(
                        &MouseDownEvent {
                            position: target,
                            click_count: 1,
                            modifiers: gpui::Modifiers {
                                control: true,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                        window,
                        cx,
                    );
                    assert_eq!(editor.cursor, editor.buffer.rope().line_to_char(to));
                    assert_eq!(editor.buffer.rope().to_string(), source);
                    assert!(!editor.is_dirty());
                });
            });
        }
        visual.update(|_, cx| {
            editor.update(cx, |editor, _| {
                editor.source_mode = true;
                assert!(editor.footnote_at(point(px(0.), px(0.))).is_none());
            });
        });
    }

    #[gpui::test]
    fn links_and_tasks_share_click_and_hover_targets(cx: &mut TestAppContext) {
        use gpui::{CursorStyle, IntoElement, MouseDownEvent};
        cx.update(theme::init);
        let source =
            "Try **bold**, *emphasis*, `inline code`, and [a link](https://zed.dev).\n- [ ] done";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                let row = e.painted.iter().find(|row| row.row == 0).unwrap();
                let link = &row.projection.links[0];
                let target = row.layout.selection(link.display.clone(), row.origin)[0].center();
                assert_eq!(e.surface_cursor(target), CursorStyle::PointingHand);
                assert_eq!(
                    e.link_at(target),
                    Some(crate::markdown_link::Target::External(
                        "https://zed.dev".into()
                    ))
                );
                let outside = row.origin + point(row.bounds.size.width, px(10.));
                assert!(e.link_at(outside).is_none());
                e.mouse_down(
                    &MouseDownEvent {
                        position: target,
                        click_count: 1,
                        modifiers: gpui::Modifiers {
                            control: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                assert_eq!(e.buffer.rope().to_string(), source);
                e.source_mode = true;
                assert!(e.link_at(target).is_none());
                e.source_mode = false;

                let row = e.painted.iter().find(|row| row.row == 1).unwrap();
                let (_, checkbox) = row.task_checkbox(e.typography.buffer_font_size).unwrap();
                let target = checkbox.bounds.center();
                assert_eq!(e.surface_cursor(target), CursorStyle::PointingHand);
                assert!(
                    e.task_at(target + point(px(0.), px(super::LINE_HEIGHT)))
                        .is_none()
                );
                e.source_mode = true;
                assert!(e.task_at(target).is_none());
                e.source_mode = false;
                e.mouse_down(
                    &MouseDownEvent {
                        position: target,
                        click_count: 1,
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                assert!(e.buffer.rope().to_string().ends_with("- [x] done"));
                // A second click before repaint must rebuild the stale layout.
                e.mouse_down(
                    &MouseDownEvent {
                        position: target,
                        click_count: 1,
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                assert_eq!(e.buffer.rope().to_string(), source);
            });
        });
        assert_eq!(visual.opened_url().as_deref(), Some("https://zed.dev"));
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn html_images_keep_controls_and_linked_images_use_the_entire_preview(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseDownEvent, VisualTestContext};
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::new(800, 450)
            .save(dir.path().join("photo.png"))
            .unwrap();
        let source = r#"<img src="photo.png" alt="照片" width="480" height="270" title="HTML img 标签测试">
<img src="photo.png" alt="响应式图片" style="max-width: 100%; height: auto; display: block; margin: 0 auto;">
[![链接图片测试](photo.png)](https://example.com)"#;
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.path = Some(dir.path().join("note.md"));
            editor.markdown_content_width_limit = None;
            window.focus(&editor.focus, cx);
            editor
        });
        let draw = |visual: &mut VisualTestContext, w| {
            visual.simulate_resize(size(px(w), px(1800.)));
            visual.update(|window, cx| window.draw(cx).clear(cx));
        };
        draw(visual, 1200.);
        editor.update(visual, |e, cx| e.poll_media(cx));
        visual.run_until_parked();
        draw(visual, 1200.);
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                let previews: Vec<_> = e
                    .painted
                    .iter()
                    .filter_map(|row| row.image.as_ref())
                    .collect();
                assert_eq!(previews.len(), 3);
                assert_eq!(previews[0].controls().bounds.size, size(px(480.), px(270.)));
                assert_eq!(previews[0].title(), Some("HTML img 标签测试"));
                assert_eq!(previews[1].controls().bounds.size, size(px(800.), px(450.)));
                assert_eq!(
                    previews[1].controls().bounds.center().x,
                    previews[1].bounds.center().x
                );
                let linked = previews[2].controls();
                assert!(previews[2].hover_controls().is_none());
                for button in [::media::PreviewButton::Edit, ::media::PreviewButton::Open] {
                    let point = linked.button_bounds(button).center();
                    assert!(e.media_button_at(point).is_none());
                    assert_eq!(
                        e.link_at(point),
                        Some(crate::markdown_link::Target::External(
                            "https://example.com".into()
                        ))
                    );
                    for image in &previews[..2] {
                        let point = image.controls().button_bounds(button).center();
                        assert_eq!(e.media_button_at(point).map(|(_, b)| b), Some(button));
                    }
                }
                assert!(e.link_at(previews[0].controls().bounds.center()).is_none());
                let position = linked.button_bounds(::media::PreviewButton::Open).center();
                e.mouse_down(
                    &MouseDownEvent {
                        position,
                        click_count: 1,
                        modifiers: Modifiers {
                            control: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                assert_eq!(e.buffer.rope().to_string(), source);
            })
        });
        assert_eq!(visual.opened_url().as_deref(), Some("https://example.com"));
        draw(visual, 460.);
        editor.update(visual, |e, cx| {
            let responsive = e.painted[1].image.as_ref().unwrap();
            let size = responsive.controls().bounds.size;
            assert_eq!(size.width, responsive.bounds.size.width);
            assert_eq!(size.height, size.width * (450. / 800.));
            let start = e.buffer.rope().line_to_char(2);
            e.place_preview_caret(start, false, cx);
            assert!(e.edit_preview_at_caret(settings::PreviewEditTrigger::Enter, cx));
            assert_eq!(
                e.project_row(2, 0).1.rich.text,
                source.lines().nth(2).unwrap()
            );
            e.finish_preview_edit();
            e.source_mode = true;
        });
        draw(visual, 460.);
        editor.update(visual, |e, _| {
            assert!(e.painted.iter().all(|row| row.image.is_none()));
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }

    #[gpui::test]
    fn image_previews_preserve_source_mapping_and_skip_code_and_source_mode(
        cx: &mut TestAppContext,
    ) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for source_mode in [false, true] {
            let source = "![架构图](./a.png)\n![[a.png|200x100]]\n```\n![[a.png]]\n```\n";
            let (editor, visual) = cx.add_window_view(|_, cx| {
                let mut editor = Editor::with_contents(None, source, cx);
                editor.source_mode = source_mode;
                editor
            });
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|_, cx| {
                let editor = editor.read(cx);
                assert_eq!(
                    editor
                        .painted
                        .iter()
                        .filter(|row| row.image.is_some())
                        .count(),
                    if source_mode { 0 } else { 2 }
                );
                for row in editor.painted.iter().filter(|row| row.image.is_some()) {
                    let (_, navigation) = editor.project_row(row.row, 0);
                    assert_eq!(row.projection.rich.text, navigation.rich.text);
                    assert!(row.bounds.size.height > row.layout.height());
                    assert!(row.image.as_ref().unwrap().collapsed);
                    assert!(row.projection.rich.text.is_empty());
                    for offset in row
                        .projection
                        .rich
                        .text
                        .char_indices()
                        .map(|(offset, _)| offset)
                    {
                        assert_eq!(row.projection.source_to_display(offset), offset);
                    }
                }
            });
        }
    }

    #[gpui::test]
    fn table_margin_clicks_stay_on_the_clicked_row(cx: &mut TestAppContext) {
        use gpui::{IntoElement, MouseDownEvent};
        cx.update(theme::init);
        let source = "| Feature | Status | Shortcut |\n| :--- | :---: | ---: |\n| Soft wrapping | Ready | Automatic |\n| Editable tables | Ready | Ctrl/Cmd+T |\n| New table row | Ready | Ctrl/Cmd+Enter |\n\nAfter table";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let e = Editor::with_contents(None, source, cx);
            window.focus(&e.focus, cx);
            e
        });
        visual.draw(point(px(0.), px(0.)), size(px(1400.), px(800.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                for row in [0, 2, 3, 4] {
                    for right in [false, true] {
                        let column = if right { 2 } else { 0 };
                        let cell = e
                            .painted
                            .iter()
                            .find(|item| {
                                item.row == row
                                    && item.table.as_ref().is_some_and(|(_, col)| *col == column)
                            })
                            .unwrap();
                        let position = point(
                            if right {
                                cell.bounds.right() + px(20.)
                            } else {
                                cell.bounds.left() - px(20.)
                            },
                            cell.bounds.top() + px(5.),
                        );
                        let expected = e.buffer.rope().byte_to_char(if right {
                            cell.source_end
                        } else {
                            cell.source_byte
                        });
                        e.mouse_down(
                            &MouseDownEvent {
                                position,
                                click_count: 1,
                                ..Default::default()
                            },
                            window,
                            cx,
                        );
                        assert_eq!(e.cursor, expected, "row={row}, right={right}");
                        assert_eq!(e.buffer.rope().char_to_line(e.cursor), row);
                    }
                }
                assert_eq!(e.buffer.rope().to_string(), source);
            });
        });
    }

    #[gpui::test]
    fn vim_block_on_task_repaints_the_visible_checkbox(cx: &mut TestAppContext) {
        use crate::cursor::BlockContent;
        use gpui::IntoElement;
        cx.update(theme::init);
        for (source, stop, checked) in [
            ("- [x] done", 0, true),
            ("- [ ] next", 0, false),
            ("- - [x] done", 4, true),
            ("- - [ ] next", 4, false),
        ] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut e = Editor::with_contents(None, source, cx);
                e.cursor = stop;
                e.anchor = stop;
                e.vim.set_mode(Some(crate::vim::Mode::Normal));
                window.focus(&e.focus, cx);
                e
            });
            visual.draw(point(px(0.), px(0.)), size(px(600.), px(300.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|window, cx| {
                let e = editor.read(cx);
                let target = e.cursor_targets.focused(window).unwrap();
                let Some(BlockContent::Checkbox(checkbox, _)) = target.block_content else {
                    panic!("expected checkbox under the block cursor: {source}");
                };
                assert_eq!(checkbox.checked, checked);
                assert_eq!(checkbox.bounds.left(), target.position.unwrap().x);
                assert_eq!(checkbox.bounds.size.width, target.viewport.caret_size.width);
                assert!(e.task_at(checkbox.bounds.center()).is_some());
                window.remove_window();
            });
        }
    }

    #[gpui::test]
    fn chained_bullets_paint_comparable_shapes_on_one_centerline(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        for font_size in [16, 24] {
            cx.update(|cx| settings::update(cx, |s| s.typography.buffer_font_size = font_size));
            // The literal symbols in the body must still be painted as text.
            let (editor, visual) = cx.add_window_view(|_, cx| {
                Editor::with_contents(None, "- - - item • ◦ ▪\n- 水果\n  - 苹果\n    - 红香蕉", cx)
            });
            visual.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    let rows = editor.measure_surface(
                        Bounds::new(point(px(0.), px(0.)), size(px(600.), px(400.))),
                        window,
                        cx,
                    );
                    let row = &rows[0];
                    let label = row.marker.as_ref().unwrap();
                    let marks: Vec<_> = label
                        .bullet_quads(row.marker_text_origin(label), None)
                        .chain(row.layout.bullet_quads(row.origin, None))
                        .collect();
                    let [disc, ring, square] = marks.as_slice() else {
                        panic!("expected only the three list markers");
                    };
                    assert!(disc.corner_radii.top_left > px(0.));
                    assert!(ring.corner_radii.top_left > px(0.) && ring.border_widths.top > px(0.));
                    assert_eq!(square.corner_radii.top_left, px(0.));
                    let em = px(f32::from(font_size));
                    let side = disc.bounds.size.width;
                    assert!((em * 0.34..=em * 0.46).contains(&side));
                    let check_mark = |mark: &gpui::PaintQuad, row: &super::PaintedRow| {
                        let text_center = row.origin.y + px(row.layout.line_height()) / 2.;
                        assert!((mark.bounds.center().y - text_center).abs() < px(0.01));
                        assert_eq!(mark.bounds.size, size(side, side));
                    };
                    for mark in &marks {
                        check_mark(mark, row);
                    }
                    assert_eq!(rows.len(), 4);
                    for row in &rows[1..] {
                        let label = row.marker.as_ref().unwrap();
                        let mark = label
                            .bullet_quads(row.marker_text_origin(label), None)
                            .next()
                            .unwrap();
                        check_mark(&mark, row);
                    }
                });
                window.remove_window();
            });
        }
    }

    #[gpui::test]
    fn ordered_list_aligns_marker_and_body_across_digit_counts(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "9. 校验请求。\n10. 获取 `MemoryKvStore` 写锁。\n11. # 锁定";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.typography.document.list_line_height = Some(36);
                let rows = editor.measure_surface(
                    Bounds::new(point(px(0.), px(0.)), size(px(600.), px(400.))),
                    window,
                    cx,
                );
                assert_eq!(rows.len(), 3);
                assert_eq!(rows[0].origin.x, rows[1].origin.x);
                assert!(rows[0].marker_origin().x > rows[1].marker_origin().x);
                assert_eq!(rows[1].layout.line_height(), 36.);
                for row in &rows {
                    let marker = row.marker.as_ref().unwrap();
                    let origin = row.marker_text_origin(marker);
                    let baseline = row.origin.y + row.layout.first_baseline();
                    assert!(
                        (f32::from(origin.y + marker.first_baseline() - baseline)).abs() < 0.01
                    );
                    let source_marker = row.source_byte + row.projection.bullet_start.unwrap();
                    assert_eq!(row.index_at(row.position(source_marker)), source_marker);
                    let source_body = row.source_byte + row.projection.display_to_source(0);
                    assert_eq!(row.index_at(row.position(source_body)), source_body);
                }
                assert_ne!(
                    rows[2]
                        .marker_text_origin(rows[2].marker.as_ref().unwrap())
                        .y,
                    rows[2].origin.y
                );
                assert_eq!(editor.buffer.rope().to_string(), source);
            });
        });
    }

    #[gpui::test]
    fn list_markers_stay_in_place_when_typing_and_erasing_the_first_character(
        cx: &mut TestAppContext,
    ) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for (source, bullet) in [
            ("- ", "•"),
            ("1. ", "1."),
            ("- [ ] ", language::Projection::TASK_CELL),
            ("- [x] ", language::Projection::TASK_CELL),
            ("- parent\n  - ", "◦"),
        ] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, source, cx);
                editor.cursor = source.len();
                editor.anchor = editor.cursor;
                window.focus(&editor.focus, cx);
                editor
            });
            let geometry = |visual: &mut gpui::VisualTestContext, body: &str| {
                visual.draw(point(px(0.), px(0.)), size(px(800.), px(400.)), |_, _| {
                    editor.clone().into_any_element()
                });
                visual.update(|_, cx| {
                    let editor = editor.read(cx);
                    assert_eq!(editor.buffer.rope().to_string(), format!("{source}{body}"));
                    let row = editor.painted.last().unwrap();
                    assert_eq!(row.projection.bullet.as_deref(), Some(bullet));
                    assert_eq!(row.projection.rich.text, body);
                    let marker = row.marker.as_ref().unwrap();
                    let body_start = row.source_byte + row.projection.display_to_source(0);
                    assert_eq!(body_start, source.len());
                    assert_eq!(row.index_at(row.position(body_start)), body_start);
                    (row.marker_text_origin(marker), row.origin)
                })
            };
            let empty = geometry(visual, "");
            visual.simulate_input("a");
            assert_eq!(geometry(visual, "a"), empty, "{source:?}");
            visual.simulate_keystrokes("backspace");
            assert_eq!(geometry(visual, ""), empty, "{source:?}");
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn list_markers_are_caret_stops_before_the_body(cx: &mut TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for source in [
            "- item", "* item", "1. item", "22) item", "  - item", "> - item",
        ] {
            for vim in [false, true] {
                let prefix = language::BlockPrefix::parse(source);
                let marker = prefix.list.unwrap().range.start;
                let body = prefix.content_start;
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, source, cx);
                    editor.cursor = body;
                    editor.anchor = body;
                    if vim {
                        editor.vim.set_mode(Some(crate::vim::Mode::Normal));
                    }
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                visual.simulate_keystrokes(if vim { "h" } else { "left" });
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                visual.update(|_, cx| {
                    let e = editor.read(cx);
                    assert_eq!(e.cursor, marker, "{source}, vim={vim}");
                    let row = &e.painted[0];
                    let position = row.origin - point(row.marker_width(), px(0.));
                    assert_eq!(row.position(marker), position);
                    assert_eq!(row.index_at(position), marker);
                });
                visual.simulate_keystrokes(if vim { "l" } else { "right" });
                visual.update(|_, cx| {
                    assert_eq!(editor.read(cx).cursor, body);
                    assert_eq!(editor.read(cx).buffer.rope().to_string(), source);
                });
                if !vim {
                    visual.simulate_keystrokes("left shift-right");
                    visual.update(|_, cx| {
                        let e = editor.read(cx);
                        assert_eq!(e.selection(), marker..body);
                        let row = &e.painted[0];
                        let rects = row.selection_background(&(marker..body));
                        assert_eq!(rects.len(), 1);
                        assert_eq!(rects[0].left(), row.origin.x - row.marker_width());
                        assert_eq!(rects[0].right(), row.origin.x);
                    });
                    visual.simulate_keystrokes("delete");
                    visual.update(|_, cx| {
                        assert_eq!(
                            editor.read(cx).buffer.rope().to_string(),
                            format!("{}{}", &source[..marker], &source[body..])
                        );
                    });
                }
            }
        }
    }

    #[gpui::test]
    fn media_previews_select_on_click_and_keyboard_entry(cx: &mut TestAppContext) {
        use gpui::{IntoElement, MouseDownEvent};
        cx.update(theme::init);
        for media in [
            "![[missing.png|200x100]]",
            "```mermaid\nflowchart LR\nA-->B\n```",
        ] {
            let source = format!("Before\n{media}\nAfter\n");
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let editor = Editor::with_contents(None, &source, cx);
                window.focus(&editor.focus, cx);
                editor
            });
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|window, cx| {
                editor.update(cx, |e, cx| {
                    let row = e.painted.iter().find(|row| row.row == 1).unwrap();
                    let bounds = if let Some(image) = &row.image {
                        image.controls().bounds
                    } else {
                        row.diagram.as_ref().unwrap().bounds
                    };
                    let start = e.buffer.rope().line_to_char(1);
                    let end = start + media.chars().count();
                    e.mouse_down(
                        &MouseDownEvent {
                            position: bounds.origin + point(px(5.), px(5.)),
                            click_count: 1,
                            ..Default::default()
                        },
                        window,
                        cx,
                    );
                    assert!(e.media_preview_selected(start, end));
                    assert!(e.selection().is_empty());
                    e.move_cursor(e.vertical_position(false), false, cx);
                    assert!(!e.media_preview_selected(start, end));
                    e.move_cursor(e.vertical_position(true), false, cx);
                    assert!(e.media_preview_selected(start, end));
                    e.move_cursor(e.vertical_position(true), false, cx);
                    assert!(!e.media_preview_selected(start, end));
                    e.move_cursor(e.vertical_position(false), false, cx);
                    assert!(e.media_preview_selected(start, end));
                    assert_eq!(e.buffer.rope().to_string(), source);
                });
            });
        }
    }

    #[gpui::test]
    fn media_edit_buttons_reveal_source_until_caret_leaves(cx: &mut TestAppContext) {
        use ::media::{PreviewButton, PreviewOpen};
        use gpui::{CursorStyle, IntoElement, MouseButton, MouseDownEvent};
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| {
                s.preview_edit.triggers = settings::PreviewEditTriggers {
                    caret: false,
                    vim_i: false,
                    enter: false,
                    double_click: false,
                }
            });
        });
        for (source, is_diagram) in [
            ("Before\n![[missing.png|200x100]]\nAfter\n", false),
            (
                "Before\n```mermaid\nflowchart LR\nA-->B\n```\nAfter\n",
                true,
            ),
        ] {
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    let row = editor.painted.iter().find(|row| row.row == 1).unwrap();
                    assert!(row.projection.rich.text.is_empty());
                    let controls = if is_diagram {
                        row.diagram.as_ref().unwrap().controls()
                    } else {
                        row.image.as_ref().unwrap().controls()
                    };
                    let position = controls.button_bounds(PreviewButton::Edit).center();
                    assert_eq!(editor.surface_cursor(position), CursorStyle::PointingHand);
                    let expand = controls.button_bounds(PreviewButton::Open).center();
                    assert_eq!(
                        editor.surface_cursor(expand),
                        if controls.open != PreviewOpen::Unavailable {
                            CursorStyle::PointingHand
                        } else {
                            editor.section_cursor(expand)
                        }
                    );
                    assert_eq!(
                        editor.surface_cursor(controls.bounds.center()),
                        editor.section_cursor(controls.bounds.center())
                    );
                    editor.mouse_down(
                        &MouseDownEvent {
                            button: MouseButton::Left,
                            position,
                            click_count: 1,
                            ..Default::default()
                        },
                        window,
                        cx,
                    );
                    assert!(editor.preview_edit_mode_at(1).is_some());
                });
            });
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|_, cx| {
                editor.update(cx, |editor, cx| {
                    if is_diagram {
                        assert!(editor.painted.iter().all(|row| row.diagram.is_none()));
                        let row = editor.painted.iter().find(|row| row.row == 2).unwrap();
                        assert!(row.projection.rich.code);
                        assert_eq!(row.projection.rich.text, "flowchart LR");
                    } else {
                        let row = editor.painted.iter().find(|row| row.row == 1).unwrap();
                        assert_eq!(row.projection.rich.text, "![[missing.png|200x100]]");
                        let image = row.image.as_ref().unwrap();
                        assert!(!image.collapsed);
                        assert!(image.bounds.top() >= row.origin.y + row.layout.height());
                        assert_eq!(
                            editor.vertical_position(true),
                            editor.buffer.rope().line_to_char(2)
                        );
                    }
                    let after = editor
                        .buffer
                        .rope()
                        .line_to_char(if is_diagram { 5 } else { 2 });
                    editor.move_cursor(after, false, cx);
                    assert!(editor.preview_edit_mode_at(1).is_none());
                });
            });
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|_, cx| {
                let editor = editor.read(cx);
                let row = editor.painted.iter().find(|row| row.row == 1).unwrap();
                assert!(row.projection.rich.text.is_empty());
                assert_eq!(editor.buffer.rope().to_string(), source);
                assert!(if is_diagram {
                    row.diagram.is_some()
                } else {
                    row.image.as_ref().unwrap().collapsed
                });
            });
        }
    }

    #[gpui::test]
    fn selection_includes_empty_lines_but_not_the_end_row(cx: &mut TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            for source_mode in [false, true] {
                let source = format!("first{eol}{eol}{eol}last{eol}");
                let (editor, visual) = cx.add_window_view(|_, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.source_mode = source_mode;
                    editor.anchor = 0;
                    editor.cursor = editor.buffer.rope().len_chars();
                    editor
                });
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                visual.update(|_, cx| {
                    let editor = editor.read(cx);
                    let rows = &editor.painted;
                    let expected: &[usize] = if source_mode {
                        &[0, 1, 2, 3, 4]
                    } else {
                        &[0, 1, 3, 4]
                    };
                    assert_eq!(rows.iter().map(|row| row.row).collect::<Vec<_>>(), expected);
                    let rects: Vec<_> = rows
                        .iter()
                        .map(|row| row.selection_background(&(0..source.len())))
                        .collect();
                    let (end_rects, occupied) = rects.split_last().unwrap();
                    for rects in occupied {
                        assert_eq!(rects.len(), 1);
                    }
                    assert!(end_rects.is_empty(), "unselected final empty line");
                    for (i, pair) in occupied.windows(2).enumerate() {
                        assert_eq!(
                            pair[0][0].bottom() + rows[i + 1].leading_gap,
                            pair[1][0].top()
                        );
                        assert_eq!(pair[0][0].left(), pair[1][0].left());
                    }
                    for (i, row) in rows
                        .iter()
                        .enumerate()
                        .filter(|(_, row)| matches!(row.row, 1 | 2))
                    {
                        assert_eq!(rects[i][0].size.width, px(row.layout.line_height() * 0.3));
                    }

                    // Ending at column zero must not highlight that row.
                    let last = &rows[rows.len() - 2];
                    let end = last.source_byte;
                    assert!(last.selection_background(&(0..end)).is_empty());
                    assert!(
                        !rows[rows.len() - 3]
                            .selection_background(&(0..end))
                            .is_empty()
                    );
                    // A newline-only selection starts at the end of the text.
                    let newline = rows[0].source_end..editor.buffer.rope().line_to_byte(1);
                    let rect = rows[0].selection_background(&newline);
                    assert_eq!(rect.len(), 1);
                    assert!(
                        (rect[0].size.width - px(rows[0].layout.line_height() * 0.3)).abs()
                            < px(0.001)
                    );
                    assert!(rows[0].selection_background(&(0..0)).is_empty());
                });
            }
        }
    }

    #[test]
    fn selected_block_border_has_no_internal_horizontal_edges() {
        for selected in [false, true] {
            for (first, last) in [(true, true), (true, false), (false, false), (false, true)] {
                let edges = super::block_selection_border(selected, first, last);
                assert_eq!(edges.left, px(if selected { 1. } else { 0. }));
                assert_eq!(edges.right, edges.left);
                assert_eq!(edges.top, px(if selected && first { 1. } else { 0. }));
                assert_eq!(edges.bottom, px(if selected && last { 1. } else { 0. }));
            }
        }
    }

    #[gpui::test]
    fn second_select_all_in_mermaid_preview_selects_its_outer_border(cx: &mut TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor =
                Editor::with_contents(None, "```mermaid\nflowchart LR\nA-->B\n```\n", cx);
            let snapshot = editor.buffer.snapshot();
            editor.analysis = Some(Analysis {
                revision: snapshot.revision,
                display_revision: snapshot.revision,
                viewport: Viewport::new(0..snapshot.rope.len_lines(), 0),
                provisional: false,
                outline: std::sync::Arc::new(Vec::new()),
                formulae: Default::default(),
                rows: (0..snapshot.rope.len_lines())
                    .map(|row| RichLine {
                        block: language::local_block_context(&snapshot, row),
                        ..RichLine::default()
                    })
                    .collect(),
                elapsed: std::time::Duration::ZERO,
            });
            editor
        });
        visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
        visual.update(|_, cx| crate::selection::wait_for_selection_index(editor.read(cx)));
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_keystrokes("ctrl-a");
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|_, cx| {
            editor.update(cx, |e, _| {
                let row = e.painted.iter().find(|r| r.diagram.is_some()).unwrap();
                let diagram = row.diagram.as_ref().unwrap();
                assert!(diagram.collapsed);
                // Preview rows have no text block context; use diagram metadata.
                assert!(row.projection.rich.block.fence_lines.is_none());
                let lines = diagram.diagram.lines.clone();
                assert!(e.fenced_lines_selected(&lines));
                e.anchor = e.cursor;
                assert!(!e.fenced_lines_selected(&lines));
                e.anchor = e.buffer.rope().line_to_char(1);
                assert!(!e.fenced_lines_selected(&lines));
            });
        });
    }

    #[gpui::test]
    fn backspace_selects_whole_code_border_but_partial_text_does_not(cx: &mut TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for body in ["", "hello\nworld"] {
            let source = format!("```rust\n{body}\n```\nafter");
            let (editor, visual) = cx.add_window_view(|_, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.cursor = editor.buffer.rope().line_to_char(1);
                editor.anchor = editor.cursor;
                editor
            });
            visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
            visual.simulate_keystrokes("backspace");
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|_, cx| {
                editor.update(cx, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), source);
                    let rows: Vec<_> = e
                        .painted
                        .iter()
                        .filter(|r| r.projection.rich.code)
                        .collect();
                    assert!(!rows.is_empty());
                    for row in rows {
                        assert!(e.code_block_selected(&row.projection.rich.block));
                    }
                    let block = e.project_row(1, 0).1.rich.block;
                    let selected = e.selection();
                    e.anchor = e.buffer.rope().line_to_char(1);
                    assert!(!e.code_block_selected(&block));
                    e.anchor = selected.start;
                    e.source_mode = true;
                    assert!(!e.code_block_selected(&block));
                    e.source_mode = false;
                });
            });
            visual.simulate_keystrokes("backspace");
            visual.update(|_, cx| {
                assert_eq!(editor.read(cx).buffer.rope().to_string(), "after");
            });
        }
    }

    #[test]
    fn block_rounds_only_outer_corners() {
        for (first, last) in [(true, true), (true, false), (false, false), (false, true)] {
            let corners = super::block_corners(first, last);
            assert_eq!(corners.top_left, px(if first { 8. } else { 0. }));
            assert_eq!(corners.top_right, corners.top_left);
            assert_eq!(corners.bottom_left, px(if last { 8. } else { 0. }));
            assert_eq!(corners.bottom_right, corners.bottom_left);
        }
    }

    #[gpui::test]
    fn backspace_selects_code_and_down_returns_to_outside_line(cx: &mut TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let source = format!("{}```rust\nhello\n```\n", "paragraph\n".repeat(80));
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, &source, cx);
            editor.cursor = editor.buffer.rope().len_chars();
            editor.anchor = editor.cursor;
            editor
        });
        visual.simulate_resize(size(px(1000.), px(600.)));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
        visual.simulate_keystrokes("backspace");
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!(e.buffer.rope().to_string(), source);
            assert_eq!(
                e.selection(),
                e.buffer.rope().line_to_char(80)..e.buffer.rope().len_chars()
            );
        });
        visual.simulate_keystrokes("right");
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert!(e.selection().is_empty());
            assert_eq!(e.cursor, e.buffer.rope().len_chars());
            assert!(
                e.painted
                    .iter()
                    .any(|row| { row.contains(e.buffer.rope().char_to_byte(e.cursor)) })
            );
        });
        for _ in 0..2 {
            visual.simulate_keystrokes("down");
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|_, cx| {
                let e = editor.read(cx);
                assert_eq!(e.buffer.rope().to_string(), source);
                assert_eq!(e.cursor, e.buffer.rope().len_chars());
                let outside = e.painted.iter().find(|row| row.row == 83).unwrap();
                assert!(!outside.projection.rich.code);
                assert!(outside.contains(e.buffer.rope().char_to_byte(e.cursor)));
                assert!(outside.bounds.top() >= e.bounds.unwrap().top());
                assert!(outside.bounds.bottom() <= e.bounds.unwrap().bottom());
            });
        }
        visual.simulate_input("X");
        visual.update(|_, cx| {
            assert_eq!(
                editor.read(cx).buffer.rope().to_string(),
                format!("{source}X")
            );
        });
    }

    #[gpui::test]
    fn enter_after_typing_language_reveals_the_outside_caret(cx: &mut TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let prefix = include_str!("../../../tests/fixtures/welcome.md");
        let body_row = prefix.lines().count() + 1;
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, prefix, cx);
            editor.cursor = prefix.chars().count();
            editor.anchor = editor.cursor;
            editor
        });
        visual.simulate_resize(size(px(1000.), px(600.)));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
        for text in ["`", "`", "`"] {
            visual.simulate_input(text);
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
        }
        visual.simulate_input("rust");
        visual.simulate_keystrokes("enter");
        visual.simulate_keystrokes("down enter");
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!(
                e.buffer.rope().to_string(),
                format!("{prefix}```rust\n\n```\n\n")
            );
            assert_eq!(e.cursor, e.buffer.rope().len_chars());
            let outside = e
                .painted
                .iter()
                .find(|row| row.row == body_row + 3)
                .unwrap();
            assert!(!outside.projection.rich.code);
            assert!(outside.contains(e.buffer.rope().char_to_byte(e.cursor)));
        });
        visual.simulate_input("after");
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!(
                e.buffer.rope().to_string(),
                format!("{prefix}```rust\n\n```\n\nafter")
            );
            let outside = e
                .painted
                .iter()
                .find(|row| row.row == body_row + 3)
                .unwrap();
            assert!(!outside.projection.rich.code);
            assert!(outside.contains(e.buffer.rope().char_to_byte(e.cursor)));
        });
    }

    #[gpui::test]
    fn scrollbar_hides_after_idle_but_stays_for_hover_and_drag(cx: &mut TestAppContext) {
        use gpui::{IntoElement, MouseButton};
        use std::time::Duration;
        cx.update(theme::init);
        let (editor, visual) =
            cx.add_window_view(|_, cx| Editor::with_contents(None, &"line\n".repeat(100), cx));
        visual.simulate_resize(size(px(1000.), px(600.)));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        let card = visual.debug_bounds("editor-card").unwrap();
        let track = visual.update(|_, cx| {
            let e = editor.read(cx);
            assert!(e.scrollbar_visible());
            let scrollbar = e.scrollbar(e.bounds.unwrap());
            assert_eq!(e.scroll_offset(), 0.);
            assert_eq!(scrollbar.track.top(), card.top() + px(1.));
            assert_eq!(scrollbar.thumb.top(), scrollbar.track.top());
            scrollbar.track
        });
        visual.executor().run_until_parked();
        visual.executor().advance_clock(Duration::from_millis(1100));
        visual.update(|_, cx| assert!(!editor.read(cx).scrollbar_visible()));

        // Repeated activity extends the deadline; the old task cannot hide it.
        visual.update(|_, cx| editor.update(cx, |e, cx| e.show_scrollbar(cx)));
        visual.executor().run_until_parked();
        visual.executor().advance_clock(Duration::from_millis(700));
        visual.update(|_, cx| editor.update(cx, |e, cx| e.show_scrollbar(cx)));
        visual.executor().run_until_parked();
        visual.executor().advance_clock(Duration::from_millis(700));
        visual.update(|_, cx| assert!(editor.read(cx).scrollbar_visible()));
        visual.executor().advance_clock(Duration::from_millis(400));
        visual.update(|_, cx| assert!(!editor.read(cx).scrollbar_visible()));

        let inside = track.origin + point(px(6.), px(10.));
        let outside = track.origin - point(px(100.), px(0.));
        visual.simulate_mouse_move(inside, None, Default::default());
        visual.executor().advance_clock(Duration::from_secs(2));
        visual.update(|_, cx| assert!(editor.read(cx).scrollbar_visible()));
        visual.simulate_mouse_down(inside, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(outside, MouseButton::Left, Default::default());
        visual.executor().advance_clock(Duration::from_secs(2));
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert!(e.scrollbar_drag.is_some());
            assert!(e.scrollbar_visible());
        });
        visual.simulate_mouse_up(outside, MouseButton::Left, Default::default());
        visual.executor().run_until_parked();
        visual.executor().advance_clock(Duration::from_millis(1100));
        visual.update(|_, cx| assert!(!editor.read(cx).scrollbar_visible()));

        // A keyboard-driven reading-position change also reveals the thumb.
        visual.update(|_, cx| {
            editor.update(cx, |e, _| {
                e.caret_reveal = None;
                e.scroll_vertical(34.);
            })
        });
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|_, cx| assert!(editor.read(cx).scrollbar_visible()));
    }

    #[gpui::test]
    fn down_at_trailing_preview_reveals_only_needed_distance(cx: &mut TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor =
                Editor::with_contents(None, include_str!("../../../tests/fixtures/welcome.md"), cx);
            let snapshot = editor.buffer.snapshot();
            editor.analysis = Some(Analysis {
                revision: snapshot.revision,
                display_revision: snapshot.revision,
                viewport: Viewport::new(0..snapshot.rope.len_lines(), 0),
                provisional: false,
                outline: std::sync::Arc::new(Vec::new()),
                formulae: Default::default(),
                rows: (0..snapshot.rope.len_lines())
                    .map(|row| RichLine {
                        text: language::line_window(&snapshot, row, 0),
                        block: language::local_block_context(&snapshot, row),
                        ..RichLine::default()
                    })
                    .collect(),
                elapsed: std::time::Duration::ZERO,
            });
            editor
        });
        visual.simulate_resize(size(px(1000.), px(600.)));
        for _ in 0..100 {
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|window, cx| {
                let focus = editor.read(cx).focus.clone();
                window.focus(&focus, cx);
            });
            visual.simulate_keystrokes("down");
            if editor.read_with(visual, |editor, _| editor.code_language.is_some()) {
                visual.simulate_keystrokes("enter");
            }
        }
        let before = visual.update(|_, cx| {
            let e = editor.read(cx);
            let byte = e.buffer.rope().char_to_byte(e.cursor);
            assert_eq!(e.cursor, e.buffer.rope().len_chars());
            let caret = e
                .painted
                .iter()
                .rev()
                .find(|item| item.contains(byte))
                .unwrap();
            let bounds = e.bounds.unwrap();
            // Crossing the preview must reveal EOF at the bottom, not jump
            // farther than necessary based on the diagram's source line count.
            assert!(
                (f32::from(
                    caret.position(byte).y
                        + gpui::px(
                            caret.layout.line_height()
                                + crate::navigation::scroll_margin(
                                    f32::from(bounds.size.height),
                                    caret.layout.line_height()
                                )
                        )
                        - bounds.bottom()
                ))
                .abs()
                    < 0.1
            );
            (e.top, e.top_offset, e.scrollbar(bounds).thumb.top())
        });
        visual.simulate_keystrokes("down");
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!(
                before,
                (
                    e.top,
                    e.top_offset,
                    e.scrollbar(e.bounds.unwrap()).thumb.top()
                )
            );
        });
        // EOF caret visibility is not the one-page overscroll endpoint.
        visual.update(|_, cx| {
            editor.update(cx, |e, cx| {
                assert!(e.scroll_offset() < e.scroll_heights.max_offset());
                e.scroll_to_offset(e.scroll_heights.max_offset(), cx);
            });
        });
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|_, cx| {
            let e = editor.read(cx);
            let bar = e.scrollbar(e.bounds.unwrap());
            assert!((f32::from(bar.thumb.bottom() - bar.track.bottom())).abs() < 0.1);
        });
    }

    #[gpui::test]
    fn wrapped_single_line_scrolls_continuously_to_the_thumb_endpoint(cx: &mut TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            Editor::with_contents(None, &"wrapped words ".repeat(100), cx)
        });
        let draw = |visual: &mut gpui::VisualTestContext| {
            visual.draw(point(px(0.), px(0.)), size(px(800.), px(500.)), |_, _| {
                editor.clone().into_any_element()
            });
        };
        visual.simulate_resize(size(px(800.), px(500.)));
        draw(visual);
        let before = visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!(e.buffer.rope().len_lines(), 1);
            assert!(e.scrollbar(e.bounds.unwrap()).scrollable());
            e.scrollbar(e.bounds.unwrap()).thumb.top()
        });
        visual.update(|_, cx| {
            editor.update(cx, |e, _| {
                e.caret_reveal = None;
                e.scroll_vertical(10.);
            });
        });
        draw(visual);
        visual.update(|_, cx| {
            editor.update(cx, |e, _| {
                assert_eq!(e.top, 0);
                assert_eq!(e.top_offset, 10.);
                assert!(e.scrollbar(e.bounds.unwrap()).thumb.top() > before);
                // Same end position for the wheel and pointer coordinate maps.
                e.scroll_vertical(1_000_000.);
            });
        });
        draw(visual);
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert!((e.scroll_offset() - e.scroll_heights.max_offset()).abs() < 0.1);
            let bar = e.scrollbar(e.bounds.unwrap());
            assert!((f32::from(bar.thumb.bottom() - bar.track.bottom())).abs() < 0.1);
        });
    }

    #[test]
    fn scrollbar_geometry_round_trips_and_clamps() {
        for height in [0., 12., 25., 600.] {
            for progress in [0., 0.25, 0.5, 1.] {
                let bounds = Bounds::new(point(px(20.), px(40.)), size(px(800.), px(height)));
                let bar = super::Scrollbar::new(bounds, progress as f64 * 3000., 3000.);
                assert!(bar.thumb.bottom() <= bounds.bottom());
                let grab = bar.thumb.size.height / 3.;
                let actual = bar.progress(bar.thumb.top() + grab, grab);
                assert!((actual - if height > 25. { progress } else { 0. }).abs() < 0.0001);
                assert_eq!(bar.progress(px(-1000.), grab), 0.);
                assert_eq!(
                    bar.progress(px(2000.), grab),
                    if height > 25. { 1. } else { 0. }
                );
            }
        }
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
        let short = super::Scrollbar::new(bounds, 0., 600.);
        let long = super::Scrollbar::new(bounds, 0., 60_000.);
        assert_eq!(short.thumb.size.height, px(300.));
        assert_eq!(long.thumb.size.height, px(25.));
        assert!(!super::Scrollbar::new(bounds, 0., 0.).scrollable());
    }

    #[gpui::test]
    fn scrollbar_drag_preserves_selection_and_releases_outside(cx: &mut TestAppContext) {
        use gpui::{IntoElement, MouseButton};
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, &"body text\n".repeat(1000), cx);
            editor.top = 200;
            editor.top_offset = 5.;
            editor.anchor = 2;
            editor.cursor = 7;
            editor.caret_reveal = None;
            editor
        });
        visual.simulate_resize(size(px(1000.), px(600.)));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        let (start, bounds) = visual.update(|_, cx| {
            let editor = editor.read(cx);
            let bounds = editor.bounds.unwrap();
            let bar = editor.scrollbar(bounds);
            (
                point(bounds.right() - px(4.), bar.thumb.top() + px(5.)),
                bounds,
            )
        });
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(start, MouseButton::Left, Default::default());
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            assert_eq!((editor.top, editor.top_offset), (200, 5.));
            assert!(editor.scrollbar_drag.is_some());
            assert!(!editor.dragging);
        });
        // Capture must continue across the outline, outside the document surface.
        let outside = point(bounds.left() - px(100.), bounds.bottom() + px(100.));
        visual.simulate_mouse_move(outside, MouseButton::Left, Default::default());
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            assert_eq!(editor.top, 1000);
            assert_eq!((editor.anchor, editor.cursor), (2, 7));
        });
        visual.simulate_mouse_up(outside, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(start, None, Default::default());
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            assert!(editor.scrollbar_drag.is_none());
            assert_eq!(editor.top, 1000);
        });
        // Clicking the track centers the thumb and starts another drag.
        let middle = visual.update(|_, cx| editor.read(cx).scrollbar(bounds).track.center());
        visual.simulate_mouse_down(middle, MouseButton::Left, Default::default());
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            assert_eq!(editor.top, 500);
            assert!(editor.scrollbar_drag.is_some());
        });
        visual.simulate_mouse_move(
            point(outside.x, bounds.top() - px(100.)),
            MouseButton::Left,
            Default::default(),
        );
        visual.update(|_, cx| assert_eq!(editor.read(cx).top, 0));
        visual.simulate_mouse_up(start, MouseButton::Left, Default::default());
        visual.update(|_, cx| assert!(editor.read(cx).scrollbar_drag.is_none()));
    }

    #[gpui::test]
    fn geometry_refresh_keeps_rebased_code_highlights(cx: &mut TestAppContext) {
        use gpui::{App, Window};
        use std::time::{Duration, Instant};

        fn wait_for_analysis(editor: &Editor) -> Analysis {
            let started = Instant::now();
            loop {
                if let Some(result) = editor.worker.as_ref().unwrap().take_result()
                    && result.revision == editor.buffer.snapshot().revision
                {
                    return result;
                }
                assert!(started.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        cx.update(theme::init);
        for source in [
            "```c\nstruct Demo {}\n```\n\n",
            "```rust\nfn main() {}\n```\n\n",
        ] {
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
            // Keep the UI poller out of this turn: exercise the frame after
            // syntax geometry is ready but before highlighted rows are accepted.
            visual.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.request_analysis(true);
                    let initial = wait_for_analysis(editor);
                    assert!(editor.accept_display_analysis(initial));
                    editor.waiting_for_first_analysis = false;
                    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(600.)));
                    let code_frame = |editor: &mut Editor, window: &mut Window, cx: &App| {
                        let rows = editor.measure_surface(bounds, window, cx);
                        let code = rows.iter().find(|row| row.row == 1).unwrap();
                        assert!(code.projection.rich.code);
                        (
                            code.code_background_bounds(&editor.typography.document),
                            code.origin,
                            code.projection.rich.text.clone(),
                            code.projection
                                .rich
                                .spans
                                .iter()
                                .map(|span| (span.bytes.clone(), span.style))
                                .collect::<Vec<_>>(),
                        )
                    };
                    let expected = code_frame(editor, window, cx);
                    assert!(!expected.3.is_empty());
                    for input in ["-", " ", "item", "\n", "-"] {
                        let end = editor.buffer.rope().len_chars();
                        editor.replace(end..end, input, cx);
                        // Rebasing already retained the unchanged code colors.
                        assert_eq!(
                            editor.project_display_row(1, 0).1.rich.spans.len(),
                            expected.3.len()
                        );
                        let result = wait_for_analysis(editor);
                        assert_eq!(code_frame(editor, window, cx), expected, "{input:?}");
                        assert!(editor.accept_display_analysis(result));
                        assert_eq!(code_frame(editor, window, cx), expected, "{input:?}");
                    }
                    // Retention must not keep code styling after the user
                    // removes the closing delimiter.
                    let closing = editor.buffer.rope().line_to_char(2);
                    editor.replace(closing..closing + 3, "", cx);
                    let result = wait_for_analysis(editor);
                    for final_result in [None, Some(result)] {
                        if let Some(result) = final_result {
                            assert!(editor.accept_display_analysis(result));
                        }
                        let rows = editor.measure_surface(bounds, window, cx);
                        let body = rows.iter().find(|row| row.row == 1).unwrap();
                        assert!(!body.projection.rich.code);
                        assert!(
                            body.projection
                                .rich
                                .spans
                                .iter()
                                .all(|span| span.style == language::Style::Text)
                        );
                    }
                });
                window.remove_window();
            });
        }
    }

    #[gpui::test]
    fn list_code_background_retains_container_indentation(cx: &mut TestAppContext) {
        let source = "- dsaf\n- fdsf\n  - dsafs\n  ```\n  fdsf\n  ```\n  - fdsf\n";
        cx.update(theme::init);
        let (editor, cx) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            let snapshot = editor.buffer.snapshot();
            let rows = source
                .lines()
                .enumerate()
                .map(|(row, text)| {
                    let block = language::local_block_context(&snapshot, row);
                    RichLine {
                        text: text.into(),
                        code: block.closed_fence,
                        block,
                        ..Default::default()
                    }
                })
                .collect();
            editor.analysis = Some(Analysis {
                revision: snapshot.revision,
                display_revision: snapshot.revision,
                viewport: Viewport::new(0..8, 0),
                provisional: true,
                outline: Default::default(),
                formulae: Default::default(),
                rows,
                elapsed: Default::default(),
            });
            editor
        });
        for width in [1000., 320.] {
            cx.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    let rows = editor.measure_surface(
                        Bounds::new(point(px(0.), px(0.)), size(px(width), px(600.))),
                        window,
                        cx,
                    );
                    let code = rows.iter().find(|r| r.row == 4).unwrap();
                    let style = &editor.typography.document;
                    let background = code.code_background_bounds(style);
                    let inset = px(f32::from(editor.typography.buffer_font_size));
                    assert_eq!(code.projection.rich.text, "fdsf");
                    assert_eq!(background.left(), editor.content_inset(px(width)) + inset);
                    assert_eq!(
                        code.origin.x,
                        background.left() + px(f32::from(style.code_padding))
                    );
                    assert_eq!(editor.buffer.rope().to_string(), source);
                });
            });
        }
        cx.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn code_indentation_uses_only_shaped_spaces(cx: &mut TestAppContext) {
        let source = "```rust\nfn main() {\n    let message = \"Hello, Markdown!\";\n    println!(\"{message}\");\n}\n```";
        cx.update(theme::init);
        let (editor, cx) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            let snapshot = editor.buffer.snapshot();
            // Use real bounded block analysis without racing the background worker.
            let rows = source
                .lines()
                .enumerate()
                .map(|(row, text)| RichLine {
                    text: text.into(),
                    code: true,
                    block: language::local_block_context(&snapshot, row),
                    ..Default::default()
                })
                .collect();
            editor.analysis = Some(Analysis {
                revision: snapshot.revision,
                display_revision: snapshot.revision,
                viewport: Viewport::new(0..6, 0),
                provisional: true,
                outline: Default::default(),
                formulae: Default::default(),
                rows,
                elapsed: Default::default(),
            });
            editor
        });
        for source_mode in [false, true] {
            for width in [1000., 320.] {
                editor.update(cx, |editor, cx| {
                    editor.source_mode = source_mode;
                    cx.notify();
                });
                cx.update(|window, cx| {
                    editor.update(cx, |editor, cx| {
                        let rows = editor.measure_surface(
                            Bounds::new(point(px(0.), px(0.)), size(px(width), px(600.))),
                            window,
                            cx,
                        );
                        let first = rows.iter().find(|r| r.row == 1).unwrap();
                        for row in rows.iter().filter(|r| r.row == 2 || r.row == 3) {
                            assert_eq!(row.origin.x, first.origin.x);
                            let start = row.source_byte;
                            let space = row.position(start + 1).x - row.position(start).x;
                            assert!(space > px(0.));
                            let indent =
                                row.position(start + 4).x - first.position(first.source_byte).x;
                            assert!((f32::from(indent - space * 4.)).abs() < 0.01);
                            for offset in 0..=4 {
                                let position = row.position(start + offset);
                                assert_eq!(row.index_at(position), start + offset);
                            }
                        }
                        assert_eq!(editor.buffer.rope().to_string(), source);
                    });
                });
            }
        }
        cx.update(|window, _| window.remove_window());
    }
}
