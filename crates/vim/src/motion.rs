use crate::operation::kind;
use std::ops::Range;
use text::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    Start,
    First,
    End,
    Word {
        backward: bool,
        end: bool,
        big: bool,
    },
    /// Zero-based logical line; out-of-range values select the last line.
    Line(usize),
    Find {
        character: char,
        backward: bool,
        till: bool,
        repeat: bool,
    },
    Matching,
    Percentage(usize),
    Paragraph {
        backward: bool,
    },
    Sentence {
        backward: bool,
    },
}

pub fn line_bounds(rope: &Rope, row: usize) -> Range<usize> {
    let start = rope.line_to_char(row);
    let line = rope.line(row);
    let mut len = line.len_chars();
    while len > 0 && matches!(line.char(len - 1), '\n' | '\r') {
        len -= 1;
    }
    start..start + len
}

pub fn normal_position(rope: &Rope, position: usize) -> usize {
    let position = position.min(rope.len_chars());
    let line = line_bounds(rope, rope.char_to_line(position));
    normal_position_in_line(rope, position, line)
}

fn normal_position_in_line(rope: &Rope, position: usize, line: Range<usize>) -> usize {
    if position >= line.end && !line.is_empty() {
        text::grapheme_boundary(rope, line.end, false)
    } else {
        position
    }
}

impl Motion {
    /// Evaluate against logical source lines. `goal` preserves the desired
    /// scalar column across vertical motions. Zero count means one motion.
    pub fn destination(
        self,
        rope: &Rope,
        position: usize,
        count: usize,
        goal: &mut Option<usize>,
    ) -> usize {
        let count = count.max(1);
        let position = position.min(rope.len_chars());
        let row = rope.char_to_line(position);
        let line = line_bounds(rope, row);
        let vertical = matches!(self, Self::Up | Self::Down);
        let column = if vertical {
            *goal.get_or_insert(position - line.start)
        } else {
            *goal = None;
            0
        };
        let mut p = position;
        match self {
            Self::Find { .. } | Self::Matching | Self::Paragraph { .. } | Self::Sentence { .. } => {
                p = self
                    .source_destination(rope, position, count)
                    .unwrap_or(position);
            }
            Self::Percentage(percent) => {
                if !(1..=100).contains(&percent) {
                    return position;
                }
                return Self::Line((rope.len_lines() * percent).div_ceil(100) - 1)
                    .destination(rope, position, 1, goal);
            }
            Self::Up | Self::Down => {
                let row = if matches!(self, Self::Down) {
                    row.saturating_add(count).min(rope.len_lines() - 1)
                } else {
                    row.saturating_sub(count)
                };
                let line = line_bounds(rope, row);
                p = (line.start + column).min(line.end);
                // Snap a saved scalar column to the beginning of its grapheme.
                if p < line.end {
                    p = text::grapheme_boundary(
                        rope,
                        text::grapheme_boundary(rope, p, true),
                        false,
                    );
                }
                return normal_position_in_line(rope, p, line);
            }
            Self::Start => p = line.start,
            Self::First | Self::Line(_) => {
                let line = if let Self::Line(row) = self {
                    line_bounds(rope, row.min(rope.len_lines() - 1))
                } else {
                    line
                };
                p = line.start;
                while p < line.end && rope.char(p).is_whitespace() {
                    p += 1;
                }
            }
            Self::End => {
                p = line_bounds(
                    rope,
                    row.saturating_add(count - 1).min(rope.len_lines() - 1),
                )
                .end
            }
            Self::Left | Self::Right => {
                for _ in 0..count {
                    let next = text::grapheme_boundary(rope, p, matches!(self, Self::Right));
                    if next < line.start || next >= line.end || next == p {
                        break;
                    }
                    p = next;
                }
                return normal_position_in_line(rope, p, line);
            }
            Self::Word { backward, end, big } => {
                let len = rope.len_chars();
                for _ in 0..count {
                    let old = p;
                    if backward {
                        if p == 0 {
                            break;
                        }
                        p = text::grapheme_boundary(rope, p, false);
                        while p > 0 && kind(rope.char(p), big) == 0 {
                            p = text::grapheme_boundary(rope, p, false);
                        }
                        while p > 0 {
                            let prev = text::grapheme_boundary(rope, p, false);
                            if kind(rope.char(prev), big) != kind(rope.char(p), big) {
                                break;
                            }
                            p = prev;
                        }
                    } else if p < len {
                        if end {
                            p = text::grapheme_boundary(rope, p, true);
                            while p < len && kind(rope.char(p), big) == 0 {
                                p = text::grapheme_boundary(rope, p, true);
                            }
                        }
                        if p < len {
                            let k = kind(rope.char(p), big);
                            loop {
                                let next = text::grapheme_boundary(rope, p, true);
                                if next == len || kind(rope.char(next), big) != k {
                                    if !end {
                                        p = next;
                                    }
                                    break;
                                }
                                p = next;
                            }
                        }
                        if !end {
                            while p < len && kind(rope.char(p), big) == 0 {
                                p = text::grapheme_boundary(rope, p, true);
                            }
                        }
                    }
                    if p == old || p == len {
                        break;
                    }
                }
            }
        }
        normal_position(rope, p)
    }
}
