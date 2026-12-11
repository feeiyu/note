//! A rectangle in logical source lines and grapheme columns. Keep the two
//! corners independent of the clipped slices, so crossing a short row does
//! not change the selected columns on longer rows.
use crate::line_bounds;
use std::ops::Range;
use text::{Rope, grapheme_boundary};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockPoint {
    pub row: usize,
    pub column: usize,
}

impl BlockPoint {
    pub fn at(rope: &Rope, position: usize) -> Self {
        let row = rope.char_to_line(position);
        Self::in_span(rope, row, line_bounds(rope, row), position)
    }

    pub fn in_span(rope: &Rope, row: usize, line: Range<usize>, position: usize) -> Self {
        let mut p = line.start;
        let mut column = 0;
        while p < position.min(line.end) {
            p = grapheme_boundary(rope, p, true);
            column += 1;
        }
        Self { row, column }
    }

    pub fn offset(self, rope: &Rope) -> usize {
        let line = line_bounds(rope, self.row.min(rope.len_lines() - 1));
        self.offset_in(rope, line)
    }

    pub fn offset_in(self, rope: &Rope, line: Range<usize>) -> usize {
        advance(rope, line.start, line.end, self.column)
    }
}

fn advance(rope: &Rope, mut at: usize, end: usize, count: usize) -> usize {
    for _ in 0..count {
        if at == end {
            break;
        }
        at = grapheme_boundary(rope, at, true);
    }
    at
}

#[derive(Clone, Copy)]
pub struct VisualBlock {
    pub anchor: BlockPoint,
    pub head: BlockPoint,
}

impl VisualBlock {
    pub fn rows(self) -> Range<usize> {
        self.anchor.row.min(self.head.row)..self.anchor.row.max(self.head.row) + 1
    }

    pub fn width(self) -> usize {
        self.head.column.abs_diff(self.anchor.column) + 1
    }

    pub fn slice_in(self, rope: &Rope, line: Range<usize>) -> Range<usize> {
        let left = self.anchor.column.min(self.head.column);
        let start = advance(rope, line.start, line.end, left);
        start..advance(rope, start, line.end, self.width())
    }
}
