use super::*;
use std::collections::BTreeMap;

#[cfg(test)]
#[path = "scroll_test.rs"]
mod tests;

const HIT_HEIGHT: f32 = 12.;
const THUMB_HEIGHT: f32 = 6.;
const MIN_THUMB_WIDTH: f32 = 32.;
const HIDE_DELAY: Duration = Duration::from_millis(300);

fn overflow(width: Pixels, available: Pixels) -> Pixels {
    // Fitting and summing fractional column widths can leave a subpixel tail.
    let extra = width - available;
    if extra > px(0.5) { extra } else { px(0.) }
}

#[derive(Clone, Copy)]
struct Bar {
    header: usize,
    visible: Bounds<Pixels>,
    track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    max_offset: Pixels,
}

impl Bar {
    fn new(header: usize, table: Bounds<Pixels>, viewport: Bounds<Pixels>) -> Option<Self> {
        let visible = table.intersect(&viewport);
        let width = viewport.size.width;
        let max_offset = overflow(table.size.width, width);
        if max_offset == px(0.) || visible.is_empty() {
            return None;
        }
        let thumb_width = (width * (width / table.size.width))
            .max(px(MIN_THUMB_WIDTH))
            .min(width);
        let progress = ((viewport.left() - table.left()) / max_offset).clamp(0., 1.);
        let track = Bounds::new(
            point(viewport.left(), visible.bottom() - px(HIT_HEIGHT)),
            size(width, px(HIT_HEIGHT)),
        );
        let thumb = Bounds::new(
            point(track.left() + (width - thumb_width) * progress, track.top()),
            size(thumb_width, track.size.height),
        );
        Some(Self {
            header,
            visible,
            track,
            thumb,
            max_offset,
        })
    }

    fn thumb_bounds(self) -> Bounds<Pixels> {
        Bounds::new(
            point(
                self.thumb.left(),
                self.thumb.center().y - px(THUMB_HEIGHT / 2.),
            ),
            size(self.thumb.size.width, px(THUMB_HEIGHT)),
        )
    }

    fn offset_at(self, x: Pixels, grab: Pixels) -> Pixels {
        let travel = self.track.size.width - self.thumb.size.width;
        if travel <= px(0.) {
            return px(0.);
        }
        self.max_offset * ((x - self.track.left() - grab) / travel).clamp(0., 1.)
    }
}

#[derive(Clone, Copy)]
struct Drag {
    header: usize,
    grab: Pixels,
}

/// Only the current frame's geometry and transient pointer state live here.
/// Persistent offsets belong to the same table views as manual column widths.
#[derive(Default)]
pub(crate) struct Scroll {
    bars: Vec<Bar>,
    pointer: Option<Point<Pixels>>,
    drag: Option<Drag>,
    active: Option<usize>,
    over_track: bool,
    hiding: BTreeMap<usize, Task<()>>,
}

impl Scroll {
    pub(crate) fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(super) fn cancel_drag(&mut self) {
        self.drag = None;
    }

    pub(crate) fn invalidate(&mut self) {
        *self = Self {
            pointer: self.pointer,
            ..Default::default()
        };
    }

    fn at(&self, position: Point<Pixels>) -> Option<Bar> {
        self.bars
            .iter()
            .copied()
            .find(|bar| bar.visible.contains(&position))
    }

    pub(crate) fn cursor(&self, position: Point<Pixels>) -> Option<CursorStyle> {
        if self.drag.is_some() {
            return Some(CursorStyle::ClosedHand);
        }
        self.at(position)?
            .track
            .contains(&position)
            .then_some(CursorStyle::Arrow)
    }

    pub(crate) fn hover(&mut self, pointer: Option<Point<Pixels>>, cx: &mut Context<Editor>) {
        self.pointer = pointer;
        let hovered =
            pointer.and_then(|p| self.at(p).map(|bar| (bar.header, bar.track.contains(&p))));
        let active = self
            .drag
            .map(|drag| drag.header)
            .or_else(|| hovered.map(|(header, _)| header));
        let over_track = hovered.is_some_and(|(_, over_track)| over_track);
        if (active, over_track) == (self.active, self.over_track) {
            return;
        }
        if active != self.active {
            if let Some(header) = self.active {
                let task = cx.spawn(async move |editor, cx| {
                    cx.background_executor().timer(HIDE_DELAY).await;
                    editor
                        .update(cx, |editor, cx| {
                            editor.table_scroll.hiding.remove(&header);
                            cx.notify();
                        })
                        .ok();
                });
                self.hiding.insert(header, task);
            }
            if let Some(header) = active {
                // Dropping the previous task cancels its deadline on reentry.
                self.hiding.remove(&header);
            }
        }
        self.active = active;
        self.over_track = over_track;
        cx.notify();
    }

    fn opacity(&self, header: usize) -> Option<f32> {
        if self.active == Some(header) {
            Some(if self.over_track || self.drag.is_some() {
                0.85
            } else {
                0.5
            })
        } else {
            self.hiding.contains_key(&header).then_some(0.5)
        }
    }

    pub(crate) fn paint(
        &mut self,
        rows: &[surface::PaintedRow],
        viewport: Bounds<Pixels>,
        theme: &theme::Theme,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) {
        self.bars.clear();
        self.bars.extend(
            surface::visible_tables(rows)
                .filter_map(|(header, table)| Bar::new(header, table, viewport)),
        );
        if let Some(drag) = self.drag
            && !self.bars.iter().any(|bar| bar.header == drag.header)
        {
            self.drag = None;
        }
        // A vertical scroll or reflow can move a different table under a still pointer.
        self.hover(self.pointer, cx);
        for bar in &self.bars {
            let Some(opacity) = self.opacity(bar.header) else {
                continue;
            };
            let color = Hsla::from(rgb(theme.muted)).opacity(opacity);
            window.paint_quad(
                fill(bar.thumb_bounds().intersect(&bar.visible), color)
                    .corner_radii(px(THUMB_HEIGHT / 2.)),
            );
        }
    }
}

impl Editor {
    pub(crate) fn table_offset(&self, header: usize) -> Pixels {
        self.table_views
            .get(&header)
            .map_or(px(0.), |view| view.offset)
    }

    pub(crate) fn set_table_offset(&mut self, header: usize, offset: Pixels) {
        if offset != px(0.) {
            self.table_views.entry(header).or_default().offset = offset;
        } else if let Some(view) = self.table_views.get_mut(&header) {
            view.offset = offset;
        }
    }

    pub(crate) fn layout_table_offset(
        &mut self,
        header: usize,
        width: Pixels,
        available: Pixels,
    ) -> Pixels {
        let Some(view) = self.table_views.get_mut(&header) else {
            return px(0.);
        };
        view.offset = view.offset.clamp(px(0.), overflow(width, available));
        view.offset
    }

    pub(crate) fn scroll_document(
        &mut self,
        position: Point<Pixels>,
        delta: Point<Pixels>,
        shift: bool,
    ) {
        self.caret_reveal = None;
        let target = self.table_scroll.at(position);
        let horizontal = shift && delta.x == px(0.) && target.is_some();
        if !horizontal && delta.y != px(0.) {
            self.scroll_vertical(-f32::from(delta.y));
        }
        let dx = if horizontal { delta.y } else { delta.x };
        if let Some(bar) = target
            && dx != px(0.)
        {
            let offset = (self.table_offset(bar.header) - dx).clamp(px(0.), bar.max_offset);
            self.set_table_offset(bar.header, offset);
        }
    }

    pub(crate) fn begin_table_scroll(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        // A fresh press also ends a drag whose release was lost outside the window.
        self.table_scroll.drag = None;
        self.table_scroll.hover(Some(position), cx);
        let Some(bar) = self
            .table_scroll
            .at(position)
            .filter(|bar| bar.track.contains(&position))
        else {
            return false;
        };
        self.selection_drag = None;
        self.scrollbar_drag = None;
        self.cancel_table_pointer();
        self.context_menu = None;
        self.caret_reveal = None;
        let grab = if bar.thumb.contains(&position) {
            position.x - bar.thumb.left()
        } else {
            let grab = bar.thumb.size.width / 2.;
            self.set_table_offset(bar.header, bar.offset_at(position.x, grab));
            grab
        };
        self.table_scroll.drag = Some(Drag {
            header: bar.header,
            grab,
        });
        cx.notify();
        true
    }

    pub(crate) fn drag_table_scroll(
        &mut self,
        position: Point<Pixels>,
        pressed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(drag) = self.table_scroll.drag else {
            return false;
        };
        if pressed
            && let Some(bar) = self
                .table_scroll
                .bars
                .iter()
                .find(|bar| bar.header == drag.header)
        {
            self.set_table_offset(drag.header, bar.offset_at(position.x, drag.grab));
        } else {
            self.table_scroll.drag = None;
            self.table_scroll.hover(Some(position), cx);
        }
        cx.notify();
        true
    }
}
