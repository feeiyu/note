//! Text highlights can be unioned; hover targets must retain their thread identity.
use super::*;
use crate::surface::{PaintedRow, SCROLLBAR_TRACK_WIDTH};
use gpui::prelude::*;
use std::collections::BTreeMap;

const HIDE_DELAY: Duration = Duration::from_millis(500);
const BUBBLE_GAP: f32 = 3.;

#[derive(Default)]
pub(super) struct OpenAnchors {
    entries: Vec<Entry>,
    merged: Vec<Range<usize>>,
}

struct Entry {
    bytes: Range<usize>,
    thread: usize,
    max_end: usize,
}

impl OpenAnchors {
    pub(super) fn rebuild(&mut self, file: &Review, locations: &Locations) {
        self.entries.clear();
        self.merged.clear();
        for (index, t) in file.threads.iter().enumerate() {
            if t.status == Status::Open
                && let Some(Location::Attached(bytes)) = locations.get(&t.id)
            {
                self.entries.push(Entry {
                    bytes: bytes.clone(),
                    thread: index,
                    max_end: 0,
                });
            }
        }
        self.entries.sort_by_key(|e| (e.bytes.start, e.bytes.end));
        for entry in &mut self.entries {
            let bytes = &entry.bytes;
            if let Some(last) = self.merged.last_mut()
                && last.end >= bytes.start
            {
                last.end = last.end.max(bytes.end);
                entry.max_end = last.end;
            } else {
                self.merged.push(bytes.clone());
                entry.max_end = bytes.end;
            }
        }
    }

    pub(super) fn highlights(&self, bytes: Range<usize>) -> &[Range<usize>] {
        &self.merged[self.merged.partition_point(|r| r.end <= bytes.start)
            ..self.merged.partition_point(|r| r.start < bytes.end)]
    }

    /// Hit testing activates discussions, not particular paragraphs or wrap bands.
    fn hits_at(
        &self,
        pointer: Point<Pixels>,
        rows: &[PaintedRow],
        rope: &Rope,
        clip: Bounds<Pixels>,
    ) -> Vec<usize> {
        if self.entries.is_empty() || !clip.contains(&pointer) {
            return Vec::new();
        }
        let Some(row) = rows
            .iter()
            .find(|r| r.language.is_none() && r.bounds.contains(&pointer))
        else {
            return Vec::new();
        };
        let bytes = row.comment_bytes(rope);
        if bytes.is_empty() {
            return Vec::new();
        }
        let first = self.entries.partition_point(|e| e.max_end <= bytes.start);
        self.entries[first..]
            .iter()
            .take_while(|e| e.bytes.start < bytes.end)
            .filter(|e| {
                e.bytes.end > bytes.start
                    && row
                        .comment_rects(&e.bytes)
                        .iter()
                        .any(|b| b.contains(&pointer))
            })
            .map(|e| e.thread)
            .collect()
    }
}

impl PaintedRow {
    /// Half-open row coverage includes a selected line ending or collapsed
    /// preview, but not the next chunk/cell when they share a byte boundary.
    fn comment_bytes(&self, rope: &Rope) -> Range<usize> {
        let next_line = if let Some(d) = self.diagram.as_ref().filter(|p| p.collapsed) {
            Some(d.diagram.lines.end)
        } else if let Some(f) = self.formula.as_ref().filter(|p| p.collapsed()) {
            Some(f.lines.end)
        } else if matches!(rope.get_byte(self.source_end), Some(b'\r' | b'\n')) {
            Some(self.row + 1)
        } else {
            None
        };
        // A mouse move can precede the first paint after a deletion.
        self.source_byte..next_line.map_or(self.source_end, |line| {
            rope.try_line_to_byte(line).unwrap_or(0)
        })
    }

    fn comment_rects(&self, bytes: &Range<usize>) -> Vec<Bounds<Pixels>> {
        if self.is_preview() {
            return vec![
                self.image
                    .as_ref()
                    .map_or(self.bounds, |i| i.controls().bounds),
            ];
        }
        let mut rects = self.selection_background(bytes);
        if rects.is_empty() {
            // Even hidden inline delimiters have a projected caret position.
            rects.push(Bounds::new(
                self.position(bytes.end.min(self.source_end)),
                size(px(1.), px(self.layout.line_height())),
            ));
        }
        rects
    }

    fn comment_clip(&self, surface: Bounds<Pixels>) -> Bounds<Pixels> {
        // Cells clip their text; a selected line ending in ordinary prose
        // can extend past the wrap width into the document's inner margin.
        if self.table.is_some() {
            surface.intersect(&self.bounds)
        } else {
            surface
        }
    }
}

struct Bubble {
    thread: usize,
    bounds: Bounds<Pixels>,
}

#[derive(Default)]
pub(super) struct Hover {
    pointer: Option<Point<Pixels>>,
    clip: Bounds<Pixels>,
    /// Dropping the task on reentry cancels only this discussion's pending hide.
    visible: BTreeMap<usize, Option<Task<()>>>,
    buttons: Vec<Bubble>,
}

impl Hover {
    pub(super) fn invalidate(&mut self) {
        self.visible.clear();
        self.buttons.clear();
    }

    fn targets(
        &self,
        open: &OpenAnchors,
        rows: &[PaintedRow],
        rope: &Rope,
        gap: Pixels,
    ) -> Vec<usize> {
        let Some(p) = self.pointer else {
            return Vec::new();
        };
        // Keep a strip of adjacent buttons stable while choosing one; unrelated
        // bubbles elsewhere still disappear on their own deadlines.
        for strip in self.buttons.chunk_by(|a, b| {
            a.bounds.top() == b.bounds.top() && b.bounds.left() <= a.bounds.right() + gap
        }) {
            if strip.iter().any(|b| b.bounds.contains(&p)) {
                return strip.iter().map(|b| b.thread).collect();
            }
        }
        open.hits_at(p, rows, rope, self.clip)
    }

    fn track(&mut self, mut targets: Vec<usize>, cx: &mut Context<Editor>) -> bool {
        targets.sort_unstable();
        for (&thread, hide) in &mut self.visible {
            if targets.binary_search(&thread).is_ok() {
                *hide = None;
            } else if hide.is_none() {
                let delay = cx.background_executor().timer(HIDE_DELAY);
                *hide = Some(cx.spawn(async move |editor, cx| {
                    delay.await;
                    editor
                        .update(cx, |editor, cx| {
                            let hover = &mut editor.comments.hover;
                            hover.visible.remove(&thread);
                            hover.buttons.retain(|b| b.thread != thread);
                            cx.notify();
                        })
                        .ok();
                }));
            }
        }
        let before = self.visible.len();
        for thread in targets {
            self.visible.entry(thread).or_default();
        }
        self.visible.len() != before
    }
}

/// Find the last selected glyph on the row that owns the exclusive end. A
/// clipped/offscreen tail must not turn an earlier visible fragment into a tail.
fn visible_tail(
    bytes: &Range<usize>,
    rows: &[PaintedRow],
    rope: &Rope,
    clip: Bounds<Pixels>,
) -> Option<Bounds<Pixels>> {
    let last_byte = bytes.end.checked_sub(1)?;
    let end_line = rope.try_byte_to_line(last_byte).ok()?;
    let row = rows
        .iter()
        .rev()
        .filter(|r| r.language.is_none())
        .find(|r| {
            if r.table.is_some() {
                // Cell padding and pipes are not displayed. If the range ends in
                // a separator, use its last selected cell on that same source row.
                r.row == end_line
                    && r.source_byte <= last_byte
                    && r.source_end > bytes.start
                    && r.source_byte < r.source_end
            } else {
                r.row <= end_line && r.comment_bytes(rope).contains(&last_byte)
            }
        })?;
    let tail = row.comment_rects(bytes).pop()?;
    let visible = tail.intersect(&row.comment_clip(clip));
    (!visible.is_empty() && tail.right() == visible.right()).then_some(visible)
}

impl Comments {
    fn layout_bubbles(
        &self,
        rows: &[PaintedRow],
        rope: &Rope,
        side: Pixels,
        gap: Pixels,
    ) -> Vec<Bubble> {
        let clip = self.hover.clip;
        let mut tails: Vec<_> = self
            .hover
            .visible
            .keys()
            .filter_map(|&thread| {
                let Location::Attached(bytes) = self
                    .session
                    .locations()
                    .get(&self.session.review().threads[thread].id)?
                else {
                    return None;
                };
                Some((thread, visible_tail(bytes, rows, rope, clip)?))
            })
            .collect();
        if tails.is_empty() {
            return Vec::new();
        }
        tails.sort_by_key(|(index, tail)| (tail.top(), tail.right(), *index));

        // Buttons may cover ordinary text, but not any discussion's highlight.
        let mut occupied = Vec::new();
        for row in rows
            .iter()
            .filter(|r| r.language.is_none() && r.bounds.intersects(&clip))
        {
            let row_clip = row.comment_clip(clip);
            let bytes = row.comment_bytes(rope);
            if !bytes.is_empty() {
                for range in self.open.highlights(bytes) {
                    occupied.extend(
                        row.comment_rects(range)
                            .into_iter()
                            .map(|r| r.intersect(&row_clip))
                            .filter(|r| !r.is_empty()),
                    );
                }
            }
        }
        let mut buttons: Vec<_> = tails
            .into_iter()
            .filter_map(|(thread, tail)| {
                let bounds = bubble_bounds(tail, clip, side, gap, &occupied)?;
                occupied.push(bounds);
                Some(Bubble { thread, bounds })
            })
            .collect();
        buttons.sort_by_key(|b| (b.bounds.top(), b.bounds.left()));
        buttons
    }
}

/// Prefer the superscript beside the tail. Move past other highlights and
/// buttons, not into them; at the right edge use space above or below instead.
fn bubble_bounds(
    tail: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    side: Pixels,
    gap: Pixels,
    occupied: &[Bounds<Pixels>],
) -> Option<Bounds<Pixels>> {
    if clip.size.width < side || clip.size.height < side {
        return None;
    }
    let right = tail.right() + gap;
    let max_x = clip.right() - side;
    let clamp_y = |y: Pixels| y.clamp(clip.top(), clip.bottom() - side);
    let edge = (tail.right() - side).clamp(clip.left(), max_x);
    let on_band = |mut x: Pixels, y: Pixels| {
        if y < clip.top() || y + side > clip.bottom() {
            return None;
        }
        while x <= max_x {
            let bounds = Bounds::new(point(x, y), size(side, side));
            if let Some(end) = occupied
                .iter()
                .filter(|r| r.intersects(&bounds))
                .map(Bounds::right)
                .max()
            {
                x = end + gap;
            } else {
                return Some(bounds);
            }
        }
        None
    };
    // A preceding wrap band can be wider than the final one. Lower the icon
    // beside the tail rather than pushing it to the previous line's end.
    [clamp_y(tail.top() - side * 0.5), clamp_y(tail.top())]
        .into_iter()
        .filter_map(|y| on_band(right, y))
        .min_by_key(Bounds::left)
        .or_else(|| on_band(edge, tail.top() - side - gap))
        .or_else(|| on_band(edge, tail.bottom() + gap))
}

/// The live state owns its cancellable highlight timer; the comparable state
/// used for layout has the same variants with a unit payload.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum CardReveal<T = ()> {
    #[default]
    Idle,
    /// A draft or newly posted thread only needs to be scrolled into view.
    ScrollTo(Uuid),
    /// A bubble click also highlights the card after scrolling.
    Emphasize(Uuid),
    Highlighted {
        thread: Uuid,
        _timer: T,
    },
}

impl<T> CardReveal<T> {
    pub(super) fn state(&self) -> CardReveal {
        match self {
            Self::Idle => CardReveal::Idle,
            Self::ScrollTo(id) => CardReveal::ScrollTo(*id),
            Self::Emphasize(id) => CardReveal::Emphasize(*id),
            Self::Highlighted { thread, .. } => CardReveal::Highlighted {
                thread: *thread,
                _timer: (),
            },
        }
    }
}

impl CardReveal {
    pub(super) fn needs_layout(self) -> bool {
        matches!(self, Self::ScrollTo(_) | Self::Emphasize(_))
    }
}

impl Editor {
    pub(crate) fn dismiss_comment_navigation(&mut self) {
        self.comments.reveal = CardReveal::Idle;
        self.comments.hover = Default::default();
    }

    fn request_comment_card(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.comments.reveal = CardReveal::Emphasize(id);
        cx.emit(EditorEvent::ShowComments { focus_draft: false });
        cx.notify();
    }

    /// The dock may not have been mounted when the bubble was clicked. Scroll
    /// only once its handle knows its viewport; don't refocus a draft or jump
    /// the document caret. Dropping the old task restarts the emphasis timer.
    pub(super) fn finish_comment_reveal(
        &mut self,
        reveal: CardReveal,
        row: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.comments.reveal.state() != reveal {
            return;
        }
        self.comments.reveal = CardReveal::Idle;
        if let Some(row) = row {
            self.comments.scroll.scroll_to_item(row);
        }
        if let (Some(_), CardReveal::Emphasize(id)) = (row, reveal) {
            let timer = cx.spawn(async move |editor, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1200))
                    .await;
                editor
                    .update(cx, |e, cx| {
                        e.comments.reveal = CardReveal::Idle;
                        cx.notify();
                    })
                    .ok();
            });
            self.comments.reveal = CardReveal::Highlighted {
                thread: id,
                _timer: timer,
            };
        }
        cx.notify();
    }

    /// Invalidate only when crossing a quote boundary, not on each pixel of movement.
    pub(crate) fn update_comment_hover(
        &mut self,
        pointer: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let hover = &mut self.comments.hover;
        if hover.pointer == pointer {
            return;
        }
        hover.pointer = pointer;
        let targets = hover.targets(
            &self.comments.open,
            &self.painted,
            self.buffer.rope(),
            ui::scaled(BUBBLE_GAP, cx),
        );
        if hover.track(targets, cx) {
            cx.notify();
        }
    }

    pub(crate) fn prepaint_comment_bubbles(
        &mut self,
        rows: &[PaintedRow],
        mut surface: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hover = &mut self.comments.hover;
        surface.size.width = (surface.size.width - px(SCROLLBAR_TRACK_WIDTH)).max(px(0.));
        let clip = surface.intersect(&window.content_mask().bounds);
        hover.clip = clip;
        if self.comments.open.entries.is_empty()
            || self.embedded.is_some()
            || self.selection_drag.is_some()
            || self.table_scroll.is_dragging()
            || self.table_resize.is_dragging()
            || self.table_interaction.is_dragging()
            || self.context_menu.is_some()
            || self.mermaid_inspector.is_some()
        {
            hover.invalidate();
            return Vec::new();
        }
        // Recompute geometry even during the grace period. Scrolling or a
        // dock resize must never leave an old button floating over new text.
        let side = ui::scaled(18., cx);
        let gap = ui::scaled(BUBBLE_GAP, cx);
        let rope = self.buffer.rope();
        self.comments.hover.buttons = self.comments.layout_bubbles(rows, rope, side, gap);
        let hover = &mut self.comments.hover;
        let targets = hover.targets(&self.comments.open, rows, rope, gap);
        if hover.track(targets, cx) {
            self.comments.hover.buttons = self.comments.layout_bubbles(rows, rope, side, gap);
        }
        if self.comments.hover.buttons.is_empty() {
            return Vec::new();
        }

        let revision = self.buffer.snapshot().revision;
        let theme = self.document_theme(cx);
        self.comments
            .hover
            .buttons
            .iter()
            .map(|button| {
                let index = button.thread;
                let file = self.comments.session.review().clone();
                let id = file.threads[index].id;
                let tooltip_file = file.clone();
                let mut bubble = div()
                    .id(format!("comment-bubble-{id}"))
                    .debug_selector(move || format!("comment-bubble-{index}"))
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(ui::u(4.))
                    .cursor_pointer()
                    .bg(rgb(theme.background))
                    .hover(move |s| s.bg(rgb(theme.hover)))
                    .child(
                        ui::Icon::MessageCircle
                            .element(rgb(theme.accent).into())
                            .size(ui::u(15.)),
                    )
                    .tooltip(move |_, cx| {
                        let root = &tooltip_file.threads[index].comments[0];
                        ui::text_tooltip(
                            i18n::t!("comments.open_discussion", comment = excerpt(&root.body)),
                            cx,
                        )
                    })
                    .on_mouse_down(MouseButton::Left, |_, w, cx| {
                        w.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |e, _, _, cx| {
                        cx.stop_propagation();
                        if e.buffer.snapshot().revision == revision
                            && Arc::ptr_eq(&file, e.comments.session.review())
                        {
                            e.request_comment_card(id, cx);
                        }
                    }))
                    .into_any_element();
                bubble.prepaint_as_root(
                    button.bounds.origin,
                    button.bounds.size.into(),
                    window,
                    cx,
                );
                bubble
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::bubble_bounds;
    use gpui::{Bounds, point, px, size};

    #[test]
    fn short_final_band_and_right_edge_keep_the_highlight_clear() {
        let rect = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let clip = rect(0., 0., 300., 140.);
        let previous = rect(6., 30., 260., 24.);
        let tail = rect(6., 54., 50., 24.);
        let b = bubble_bounds(tail, clip, px(18.), px(3.), &[previous, tail]).unwrap();
        assert_eq!(b.left(), tail.right() + px(3.));
        assert!(!b.intersects(&previous) && !b.intersects(&tail));
        let edge = rect(50., 60., 245., 24.);
        let b = bubble_bounds(edge, clip, px(18.), px(3.), &[edge]).unwrap();
        assert!(b.right() <= clip.right() && b.bottom() < edge.top());
        assert!(!b.intersects(&edge));
    }
}
