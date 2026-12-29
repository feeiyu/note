//! Selection endpoints refer to displayed bytes, never to the line-number
//! gutter. Only visible cells retain hit-test geometry. Off-screen text is
//! projected again on copy, including unified rows in their displayed order.
use super::*;
use editor::Command;
use editor::markdown_paint::PaintedText;
use std::{cell::RefCell, ops::Range};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(super) struct Position {
    pub item: usize,
    pub column: usize,
    pub byte: usize,
}

pub(super) struct Hit {
    pub start: Position,
    pub side: usize,
    pub bounds: Bounds<Pixels>,
    pub content: PaintedText,
    pub objects: Vec<(Range<usize>, Bounds<Pixels>)>,
}

#[derive(Clone, Default)]
pub(super) struct Selection {
    pub hits: Rc<RefCell<Vec<Hit>>>,
    drag: Option<(usize, Range<Position>)>,
    side: Option<usize>,
    anchor: Position,
    head: Position,
}

impl Selection {
    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    pub fn clear(&mut self) {
        self.end_drag();
        self.anchor = self.head;
    }

    pub fn select_block(&mut self, item: usize, side: Option<usize>) {
        self.side = side;
        self.end_drag();
        self.anchor = Position {
            item,
            ..Default::default()
        };
        self.head = Position {
            byte: 1,
            ..self.anchor
        };
    }

    fn range(&self) -> Range<Position> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn bytes(&self, start: Position, side: usize, len: usize) -> Range<usize> {
        if self.side.is_some_and(|s| s != side) {
            return 0..0;
        }
        let clamp = |p: Position| {
            if p < start {
                0
            } else if p.item == start.item && p.column == start.column {
                p.byte.min(len)
            } else {
                len
            }
        };
        let range = self.range();
        clamp(range.start)..clamp(range.end)
    }

    fn hit(
        &self,
        point: Point<Pixels>,
        clicks: usize,
        drag: bool,
    ) -> Option<(Range<Position>, usize)> {
        let cells = self.hits.borrow();
        let cell = cells
            .iter()
            .filter(|cell| !drag || self.side.is_none_or(|side| side == cell.side))
            .min_by_key(|cell| {
                let b = cell.bounds;
                let dx = point.x - point.x.clamp(b.left(), b.right());
                let dy = point.y - point.y.clamp(b.top(), b.bottom());
                (dy.abs(), dx.abs())
            })?;
        if !drag && !cell.bounds.contains(&point) {
            return None;
        }
        let local = point - cell.content.origin;
        let at = |byte| Position { byte, ..cell.start };
        let range = match clicks {
            0 | 1 => {
                let caret = at(cell.content.layout.index_at(local));
                caret..caret
            }
            2 => {
                let word = cell
                    .objects
                    .iter()
                    .find(|(_, bounds)| bounds.contains(&local))
                    .map(|(range, _)| range.clone())
                    .unwrap_or_else(|| {
                        text::word_range(
                            &cell.content.text,
                            cell.content.layout.glyph_byte_at(local),
                        )
                    });
                at(word.start)..at(word.end)
            }
            // Each layout is one logical line or one table cell, including wraps.
            _ => at(0)..at(usize::MAX),
        };
        Some((range, cell.side))
    }
}

impl ReadOnlyText {
    pub(crate) fn supports(&self, command: Command) -> bool {
        !self.loading
            && match command {
                Command::SelectAll => self.index.len > 0,
                Command::Copy => !self.selection.range().is_empty(),
                _ => false,
            }
    }

    pub(crate) fn execute(&mut self, command: Command, cx: &mut Context<Self>) {
        if !self.supports(command) {
            return;
        }
        match command {
            Command::SelectAll => {
                self.selection.side = self.split.then_some(self.selection.side.unwrap_or(1));
                self.selection.anchor = Position::default();
                self.selection.head = Position {
                    item: self.index.len,
                    ..Default::default()
                };
                cx.notify();
            }
            Command::Copy => {
                let text = self.selected_text(settings::get(cx).tab_size as usize);
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            _ => {}
        }
    }

    fn selected_text(&self, tab: usize) -> String {
        let range = self.selection.range();
        if self.source
            && (self.split || self.single())
            && range.start == Position::default()
            && range.end.item == self.index.len
        {
            return self.inputs[self.selection.side.unwrap_or(1)]
                .snapshot
                .rope
                .to_string();
        }
        let mut lines = Vec::new();
        for item in range.start.item..=range.end.item.min(self.index.len.saturating_sub(1)) {
            let (index, unified) = self.index.item(item);
            let side = self.selection.side.or(unified).unwrap_or(1);
            let Some(row) = self.diff.pairs(self.source)[index].rows[side] else {
                continue;
            };
            let line = &self.diff.lines[side][row];
            if let Some(block) = self.diff.block(side, row, self.source) {
                lines.push(
                    self.diff.lines[side][block.lines.clone()]
                        .iter()
                        .map(|l| l.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
                continue;
            }
            let slice = |column: usize, text: &str| {
                let start = Position {
                    item,
                    column,
                    byte: 0,
                };
                let bytes = self.selection.bytes(start, side, text.len());
                text.get(bytes).unwrap_or_default().to_owned()
            };
            if let Some((_, cells)) = render::table_cells(line, self.source) {
                let values = cells
                    .enumerate()
                    .filter(|(column, _)| {
                        (item != range.start.item || *column >= range.start.column)
                            && (item != range.end.item || *column <= range.end.column)
                    })
                    .map(|(col, (_, p))| slice(col, &p.rich.text));
                lines.push(values.collect::<Vec<_>>().join("\t"));
            } else {
                let p = render::project(line, self.source, tab);
                if self.source {
                    let bytes = self.selection.bytes(
                        Position {
                            item,
                            ..Default::default()
                        },
                        side,
                        p.rich.text.len(),
                    );
                    let source = p.display_to_source(bytes.start)..p.display_to_source(bytes.end);
                    lines.push(line.text[source].to_owned());
                } else if !line.block.heading_underline
                    && !editor::markdown_layout::hidden_fence(&line.block)
                    && !(p.fence && p.rich.text.is_empty())
                {
                    let mut text = slice(0, &p.rich.text);
                    // A word starting at byte zero does not include the list marker.
                    let full_row = (item != range.start.item || range.start.byte == 0)
                        && (item != range.end.item || range.end.byte == usize::MAX);
                    if full_row && let Some(marker) = p.bullet {
                        let label = p
                            .task
                            .map_or(marker.as_str(), |(_, done)| if done { "☑" } else { "☐" });
                        text.insert_str(0, &format!("{label} "));
                    }
                    lines.push(text);
                }
            }
        }
        lines.join("\n")
    }

    pub(super) fn selectable_list(&self, list: List, cx: &Context<Self>) -> Div {
        let hits = self.selection.hits.clone();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                canvas(|_, _, _| (), move |_, _, _, _| hits.borrow_mut().clear())
                    .absolute()
                    .inset_0(),
            )
            .child(list)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.selection.clear();
                    if let Some((range, side)) =
                        this.selection.hit(e.position, e.click_count, false)
                    {
                        this.selection.side = this.split.then_some(side);
                        this.selection.anchor = range.start;
                        this.selection.head = range.end;
                        this.selection.drag = Some((e.click_count, range));
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let selection = &mut this.selection;
                if e.dragging()
                    && let Some((clicks, seed)) = &selection.drag
                    && let Some((target, _)) = selection.hit(e.position, *clicks, true)
                {
                    let ends = text::selection_endpoints(seed, &target);
                    if ends != (selection.anchor, selection.head) {
                        (selection.anchor, selection.head) = ends;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.selection.end_drag()),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.selection.end_drag()),
            )
    }
}
