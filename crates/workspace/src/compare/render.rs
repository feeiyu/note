//! Both columns share a single variable-height GPUI list. The taller side
//! determines each pair's height even when only one paragraph wraps.
use super::*;
use editor::markdown_layout as md;
use editor::markdown_paint::{MarkdownRenderer, ReadOnlyRow};
use language::{Projection, RichLine};
use std::ops::Range;

pub(super) struct Layout {
    pub selection: selection::Selection,
    pub owner: WeakEntity<ReadOnlyText>,
    pub widths: [Pixels; 2],
    pub markers: std::cell::RefCell<md::MarkerWidths>,
    pub tables: [std::cell::RefCell<std::collections::HashMap<usize, Vec<Pixels>>>; 2],
    pub snapshots: [text::Snapshot; 2],
    pub split: bool,
    pub single: bool,
    pub source: bool,
    pub current: usize,
    pub theme: theme::Theme,
    pub typography: Rc<settings::Typography>,
}

pub(super) fn ink(side: usize, theme: theme::Theme) -> Hsla {
    let colors = if theme.is_dark {
        [0xff8e98, 0x65d6a3]
    } else {
        [0xc13749, 0x148455]
    };
    rgb(colors[side]).into()
}

pub(super) fn project(line: &RichLine, source: bool, tab_size: usize) -> Projection {
    let mut p = if source {
        Projection::plain(&line.text, true)
    } else {
        let mut p = Projection::for_editor(&line.text, line.code, &line.block, false);
        md::hide_fence_info(&mut p, &line.block);
        p
    };
    p.expand_tabs(tab_size);
    if line.code && !p.fence && !source {
        p.apply_code_spans(&line.spans);
    }
    p
}

// Painting and off-screen copy must agree on the table's visible columns.
// A body row can contain fewer or more cells than its header.
pub(super) fn table_cells(
    line: &RichLine,
    source: bool,
) -> Option<(
    &language::TableInfo,
    impl Iterator<Item = (usize, Projection)> + '_,
)> {
    if source {
        return None;
    }
    let table = line.block.table.as_ref()?;
    let cells = language::table_cells(&line.text)?;
    let columns = (0..table.alignments.len()).map(move |col| {
        let range = cells.get(col).cloned().unwrap_or_default();
        (
            range.start,
            Projection::inline_with_definitions(&line.text[range], &line.block.definitions),
        )
    });
    Some((table, columns))
}

fn visible_marks(p: &Projection, marks: &[Range<usize>], offset: usize) -> Vec<Range<usize>> {
    marks
        .iter()
        .filter_map(|mark| {
            let start = p.source_to_display(mark.start.saturating_sub(offset));
            let end = p.source_to_display(mark.end.saturating_sub(offset));
            (start < end).then_some(start..end)
        })
        .collect()
}

impl Layout {
    pub fn item(
        &self,
        item: usize,
        diff: &Comparison,
        (index, side): (usize, Option<usize>),
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let mut row = div().w_full().flex().items_stretch();
        if self.split {
            for side in 0..2 {
                row = row.child(self.cell(item, diff, index, side, window, cx));
            }
        } else {
            row = row.child(self.cell(item, diff, index, side.unwrap_or(1), window, cx));
        }
        row.into_any_element()
    }

    fn cell(
        &self,
        item: usize,
        diff: &Comparison,
        index: usize,
        side: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let pairs = diff.pairs(self.source);
        let pair = &pairs[index];
        let theme = self.theme;
        let border = px(3.);
        let margin = px(20.);
        let base = div()
            .w(self.widths[side])
            .flex_none()
            .min_w_0()
            .flex()
            .overflow_hidden();
        let Some(row) = pair.rows[side] else {
            return base
                .border_l(border)
                .border_color(transparent_black())
                .bg(rgb(theme.panel));
        };
        let line = &diff.lines[side][row];
        let changed = pair.hunk.is_some();
        let current = pair.hunk == Some(self.current);
        let color = ink(side, theme);
        let muted = rgb(theme.line_number);
        let tint = changed.then(|| color.opacity(if theme.is_dark { 0.14 } else { 0.085 }));
        let cell = base
            .border_l(border)
            .border_color(if current { color } else { transparent_black() })
            .when_some(tint, |el, bg| el.bg(bg));

        let preview = diff.block(side, row, self.source);
        let hidden = !self.source
            && preview.is_none()
            && (md::hidden_fence(&line.block)
                || line.block.heading_underline
                || line.block.block_separator());
        // Retain an anchor for hidden syntax without showing a placeholder row.
        if hidden && pair.languages.is_none() && (!changed || pair.endings.is_none()) {
            return cell.h(px(1.));
        }
        let show_numbers = !self.single || self.source;
        let both_numbers = !self.split && !self.single;
        let inset = if show_numbers {
            ui::scaled(if both_numbers { 100. } else { 64. }, cx)
        } else {
            margin - border
        };
        let width = (self.widths[side] - inset - border - margin).max(px(1.));
        let marks = &pair.marks[side];
        let mut body = div().flex_1().min_w_0().mr(margin).flex().flex_col();
        let renderer = MarkdownRenderer::new(&theme, &self.typography);
        let mut spacing = md::RowSpacing::default();
        let tab_size = settings::get(cx).tab_size as usize;
        let mut gutter_top = px(0.);
        if !self.source && !hidden {
            spacing = md::RowSpacing::resolve(
                &line.block,
                row,
                0,
                None,
                &self.typography.document,
                |start| diff.lines[side].get(start).map(|l| l.block.flow.before),
                |lines| diff.block(side, lines.start, self.source).is_some(),
                cx,
            );
            // The footer occupies the code block's outer margin.
            if pairs
                .get(index + 1)
                .is_some_and(|next| next.languages.is_some())
            {
                spacing.fence_joined_after = true;
            }
            gutter_top = spacing.leading + if item == 0 { px(8.) } else { px(0.) };
            body = body.pt(gutter_top);
        }
        if let Some(block) = preview {
            body = body.child(self.preview(item, side, block, width, window, cx));
        } else if let Some((table, cells)) = table_cells(line, self.source) {
            let mut tables = self.tables[side].borrow_mut();
            let widths = tables.entry(table.lines.start).or_insert_with(|| {
                renderer.fit_table(
                    table,
                    &self.snapshots[side],
                    &line.block.definitions,
                    width,
                    window,
                )
            });
            let mut grid = div().flex().w(widths.iter().copied().sum::<Pixels>());
            for (col, (&cell_width, (offset, p))) in widths.iter().zip(cells).enumerate() {
                let highlights = visible_marks(&p, marks, offset);
                let mut cell = renderer.read_only_cell(row, col, table, p, cell_width, window);
                cell.place_media(|p, layout| self.inline_media(side, p, layout, window, cx));
                grid = grid.child(
                    div()
                        .w(cell_width)
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(self.paint(item, side, Some(col), cell, highlights, tint)),
                );
            }
            body = body.child(grid);
        } else if !hidden {
            let p = project(line, self.source, tab_size);
            let highlights = visible_marks(&p, marks, 0);
            let mut text = renderer.read_only_row(
                row,
                p,
                width,
                self.source,
                &spacing,
                &mut self.markers.borrow_mut(),
                |item| diff.lines[side][item].text.clone(),
                window,
            );
            if show_numbers && !self.source && line.code {
                // Code padding belongs to the block, not to the first/last line number.
                let offset =
                    text.text_top() + (px(text.layout().line_height()) - ui::scaled(18., cx)) / 2.;
                gutter_top += offset;
            }
            text.place_media(|p, layout| self.inline_media(side, p, layout, window, cx));
            body = body.child(self.paint(item, side, None, text, highlights, tint));
        }
        if let Some(labels) = &pair.languages {
            let label = &labels[side];
            let mut footer = div().flex().items_center().py(px(2.));
            if let Some(endings) = pair.endings {
                footer = footer.child(
                    div()
                        .text_size(ui::u(11.))
                        .text_color(muted)
                        .child(endings[side]),
                );
            }
            body = body.child(
                footer.child(div().flex_1()).child(
                    div()
                        .debug_selector(move || format!("compare-language-{side}"))
                        .child(renderer.code_language(label, color, window, cx)),
                ),
            );
        } else if changed && let Some(endings) = pair.endings {
            body = body.child(
                div()
                    .text_size(ui::u(11.))
                    .text_color(color)
                    .child(endings[side]),
            );
        }
        if !show_numbers {
            return cell.pl(inset).child(body);
        }
        let sign = if changed { ["−", "+"][side] } else { "" };
        let mut gutter = div()
            .debug_selector(move || format!("compare-gutter-{side}-{row}"))
            .pt(gutter_top)
            .flex_none()
            .flex()
            .items_center()
            .when(!self.source && line.code, |el| el.items_start())
            .text_size(ui::u(12.))
            .line_height(ui::u(18.))
            .text_color(muted);
        for (i, number) in pair.rows.into_iter().enumerate() {
            if both_numbers || i == side {
                let number = number
                    .filter(|_| !changed || i == side)
                    .map(|n| (n + 1).to_string())
                    .unwrap_or_default();
                gutter = gutter.child(div().w(ui::u(36.)).text_right().child(number));
            }
        }
        gutter = gutter.child(
            div()
                .w(ui::u(28.))
                .text_center()
                .text_size(ui::u(16.))
                .text_color(color)
                .child(sign),
        );
        cell.child(gutter).child(body)
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &self,
        item: usize,
        side: usize,
        column: Option<usize>,
        row: ReadOnlyRow,
        mut marks: Vec<Range<usize>>,
        tint: Option<Hsla>,
    ) -> impl IntoElement + use<> {
        let color = ink(side, self.theme);
        let start = selection::Position {
            item,
            column: column.unwrap_or(0),
            byte: 0,
        };
        // A typeset expression occupies a single glyph. Painting just one
        // changed digit in its TeX would produce a zero-width highlight.
        let p = row.projection();
        let objects: Vec<_> = row
            .layout()
            .inline_preview_bounds(Point::default())
            .map(|(source, bounds)| {
                let display = p.source_to_display(source.start)..p.source_to_display(source.end);
                for mark in &mut marks {
                    if mark.start < display.end && display.start < mark.end {
                        mark.start = mark.start.min(display.start);
                        mark.end = mark.end.max(display.end);
                    }
                }
                (display, bounds)
            })
            .collect();
        if !objects.is_empty() {
            marks.dedup_by(|next, prev| {
                if next.start < prev.end {
                    prev.end = prev.end.max(next.end);
                    true
                } else {
                    false
                }
            });
        }
        let selected = self.selection.bytes(start, side, p.rich.text.len());
        let theme = self.theme;
        let typography = self.typography.clone();
        let hits = self.selection.hits.clone();
        let height = row.height();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let renderer = MarkdownRenderer::new(&theme, &typography);
                let content = row.paint(
                    bounds,
                    &renderer,
                    tint,
                    selected,
                    window,
                    cx,
                    |layout, origin, window| {
                        for mark in marks {
                            for rect in layout.selection(mark, origin) {
                                window.paint_quad(
                                    fill(rect, color.opacity(0.24)).corner_radii(px(3.)),
                                );
                            }
                        }
                    },
                );
                hits.borrow_mut().push(selection::Hit {
                    content,
                    objects,
                    start,
                    side,
                    bounds,
                });
            },
        )
        .w_full()
        .h(height)
        .when(column.is_some(), |cell| cell.flex_grow(1.))
        .cursor_text()
    }
}

#[cfg(test)]
mod tests {
    use super::{Comparison, project, visible_marks};

    #[test]
    fn markdown_and_source_project_the_same_change_once() {
        let diff = Comparison::new(["12", "19"].map(|v| {
            let text = format!(
                "# **中文**\n- [x] 已完成\n> 计划 **{v}** 日\n[说明](https://example.org/{v})\n\n| 版本 | 时间 |\n|---|---|\n| v1 | {v} |\n\n```rust\nlet x = {v};\n```\n"
            );
            text::Buffer::new(text::Rope::from_str(&text)).snapshot()
        }));
        for side in 0..2 {
            let lines = &diff.lines[side];
            let rendered = |i: usize| project(&lines[i], false, 4);
            assert_eq!(rendered(0).heading, 1);
            assert_eq!(rendered(0).rich.text, "中文");
            assert_eq!(project(&lines[0], true, 4).rich.text, "# **中文**");
            assert!(rendered(1).task.unwrap().1);
            assert!(rendered(2).quote);
            assert!(
                rendered(2)
                    .rich
                    .spans
                    .iter()
                    .any(|s| s.style == language::Style::Bold)
            );
            let marks = &diff.pairs(false)[2].marks[side];
            let p = rendered(2);
            assert_eq!(
                &p.rich.text[visible_marks(&p, marks, 0)[0].clone()],
                ["2", "9"][side]
            );
            let url = &diff.pairs(false)[3].marks[side];
            assert!(visible_marks(&rendered(3), url, 0).is_empty());
            assert_eq!(visible_marks(&project(&lines[3], true, 4), url, 0), *url);
            assert!(lines[7].block.table.is_some());
            assert!(rendered(10).rich.code);
            assert!(!rendered(10).rich.spans.is_empty());
        }
    }
}
