//! Semantic edit targets, independent of the host's display and undo system.
use crate::{Motion, Operator, line_bounds};
use std::ops::Range;
use text::{Rope, grapheme_boundary};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Object {
    Word { big: bool },
    Quote(char),
    Pair(char, char),
    Paragraph,
}

impl Object {
    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "w" => Self::Word { big: false },
            "W" => Self::Word { big: true },
            "\"" => Self::Quote('"'),
            "'" => Self::Quote('\''),
            "`" => Self::Quote('`'),
            "(" | ")" | "b" => Self::Pair('(', ')'),
            "[" | "]" => Self::Pair('[', ']'),
            "{" | "}" | "B" => Self::Pair('{', '}'),
            "<" | ">" => Self::Pair('<', '>'),
            "p" => Self::Paragraph,
            _ => return None,
        })
    }

    pub fn range(
        self,
        rope: &Rope,
        cursor: usize,
        around: bool,
        count: usize,
    ) -> Option<Range<usize>> {
        let len = rope.len_chars();
        if cursor >= len {
            return None;
        }
        let count = count.max(1);
        let next = |p| grapheme_boundary(rope, p, true);
        let prev = |p| grapheme_boundary(rope, p, false);
        let mut range = match self {
            Self::Word { big } => {
                let mut start = cursor;
                let class = kind(rope.char(cursor), big);
                while start > 0 && kind(rope.char(prev(start)), big) == class {
                    start = prev(start);
                }
                let mut end = next(cursor);
                for i in 0..count {
                    let class = if i == 0 {
                        class
                    } else {
                        kind(rope.char(end), big)
                    };
                    while end < len && kind(rope.char(end), big) == class {
                        end = next(end);
                    }
                    if i + 1 < count {
                        while end < len && rope.char(end).is_whitespace() {
                            end = next(end);
                        }
                        if end == len {
                            break;
                        }
                    }
                }
                if around && class == 0 && end < len {
                    let class = kind(rope.char(end), big);
                    while end < len && kind(rope.char(end), big) == class {
                        end = next(end);
                    }
                }
                start..end
            }
            Self::Quote(quote) => {
                let line = line_bounds(rope, rope.char_to_line(cursor));
                let mut quotes = Vec::new();
                let mut escaped = false;
                for p in line {
                    let ch = rope.char(p);
                    if ch == quote && !escaped {
                        quotes.push(p);
                    }
                    escaped = ch == '\\' && !escaped;
                }
                let (pairs, _) = quotes.as_chunks::<2>();
                let pair = pairs.iter().find(|pair| pair[1] >= cursor)?;
                return Some(if around {
                    pair[0]..pair[1] + 1
                } else {
                    pair[0] + 1..pair[1]
                });
            }
            Self::Pair(open, close) => {
                let mut stack = Vec::new();
                let mut enclosing = Vec::new();
                for p in 0..len {
                    let ch = rope.char(p);
                    if ch == open {
                        stack.push(p);
                    }
                    if ch == close
                        && let Some(start) = stack.pop()
                        && start <= cursor
                        && cursor <= p
                    {
                        enclosing.push(start..p + 1);
                    }
                }
                enclosing.sort_by_key(|range| range.end - range.start);
                let range = enclosing.get(count - 1)?.clone();
                return Some(if around {
                    range
                } else {
                    range.start + 1..range.end - 1
                });
            }
            Self::Paragraph => {
                let row = rope.char_to_line(cursor);
                let mut first = row;
                let mut last = row;
                let initial_blank = rope.line(row).chars().all(char::is_whitespace);
                let mut before = rope.lines_at(row);
                while let Some(line) = before.prev() {
                    if line.chars().all(char::is_whitespace) != initial_blank {
                        break;
                    }
                    first -= 1;
                }
                for line in rope.lines_at(row + 1) {
                    if line.chars().all(char::is_whitespace) != initial_blank {
                        break;
                    }
                    last += 1;
                }
                let blank = |row| rope.line(row).chars().all(char::is_whitespace);
                for _ in 1..count {
                    while last + 1 < rope.len_lines() && blank(last + 1) {
                        last += 1;
                    }
                    while last + 1 < rope.len_lines() && !blank(last + 1) {
                        last += 1;
                    }
                }
                if around {
                    let old = last;
                    while last + 1 < rope.len_lines() && blank(last + 1) {
                        last += 1;
                    }
                    if old == last {
                        while first > 0 && blank(first - 1) {
                            first -= 1;
                        }
                    }
                }
                return Some(rope.line_to_char(first)..rope.line_to_char(last + 1));
            }
        };
        if around {
            let end = range.end;
            while range.end < len && matches!(rope.char(range.end), ' ' | '\t') {
                range.end = next(range.end);
            }
            if end == range.end {
                while range.start > 0 && matches!(rope.char(prev(range.start)), ' ' | '\t') {
                    range.start = prev(range.start);
                }
            }
        }
        Some(range)
    }
}

pub(crate) fn kind(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Motion(Motion),
    Lines,
    Object { object: Object, around: bool },
    Characters { backward: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditAction {
    Operator {
        operator: Operator,
        target: Target,
    },
    /// Search ranges are resolved by the host using its search engine.
    Search {
        operator: Operator,
        backward: bool,
    },
    Open {
        above: bool,
    },
    /// Shift the logical lines touched by a Visual selection.
    Indent {
        outdent: bool,
    },
    Replace(char),
    ReplaceMode,
    Join,
    Paste {
        before: bool,
    },
}

/// Returns an exclusive source range and its register kind. Operator motions
/// deliberately do not clip the endpoint like a Normal-mode cursor does.
pub fn operation_range(
    rope: &Rope,
    cursor: usize,
    operator: Operator,
    target: Target,
    count: usize,
) -> Option<(Range<usize>, bool)> {
    let count = count.max(1);
    let row = rope.char_to_line(cursor);
    let line = line_bounds(rope, row);
    let next = |p| grapheme_boundary(rope, p, true);
    let prev = |p| grapheme_boundary(rope, p, false);
    match target {
        Target::Lines => {
            let last = row.saturating_add(count - 1).min(rope.len_lines() - 1);
            Some((line.start..rope.line_to_char(last + 1), true))
        }
        Target::Object { object, around } => object
            .range(rope, cursor, around, count)
            .map(|r| (r, object == Object::Paragraph)),
        Target::Characters { backward } => {
            let mut p = cursor;
            for _ in 0..count {
                let q = if backward {
                    prev(p).max(line.start)
                } else {
                    next(p).min(line.end)
                };
                if p == q {
                    break;
                }
                p = q;
            }
            Some((cursor.min(p)..cursor.max(p), false))
        }
        Target::Motion(Motion::Percentage(percent)) if !(1..=100).contains(&percent) => None,
        Target::Motion(Motion::Up | Motion::Down | Motion::Line(_) | Motion::Percentage(_)) => {
            let Target::Motion(motion) = target else {
                unreachable!()
            };
            let p = motion.destination(rope, cursor, count, &mut None);
            let other = rope.char_to_line(p);
            Some((
                rope.line_to_char(row.min(other))..rope.line_to_char(row.max(other) + 1),
                true,
            ))
        }
        Target::Motion(Motion::Left | Motion::Right) => operation_range(
            rope,
            cursor,
            operator,
            Target::Characters {
                backward: target == Target::Motion(Motion::Left),
            },
            count,
        ),
        Target::Motion(Motion::End) => {
            let last = row.saturating_add(count - 1).min(rope.len_lines() - 1);
            Some((cursor..line_bounds(rope, last).end, false))
        }
        Target::Motion(Motion::Word {
            backward: false,
            end: false,
            big,
        }) if operator == Operator::Change
            && cursor < line.end
            && !rope.char(cursor).is_whitespace() =>
        {
            // Like Zed's expand_changed_word_selection: cw is ce, but does
            // not advance to the next word when already on this word's end.
            let mut end = cursor;
            for i in 0..count {
                if i > 0 {
                    while end < rope.len_chars() && rope.char(end).is_whitespace() {
                        end = next(end);
                    }
                }
                if end == rope.len_chars() {
                    break;
                }
                let class = kind(rope.char(end), big);
                end = next(end);
                while end < rope.len_chars() && kind(rope.char(end), big) == class {
                    end = next(end);
                }
            }
            Some((cursor..end, false))
        }
        Target::Motion(Motion::Word {
            backward: false,
            end: false,
            big,
        }) => {
            let mut end = cursor;
            for i in 0..count {
                if end >= rope.len_chars() {
                    break;
                }
                let bounds = line_bounds(rope, rope.char_to_line(end));
                let class = kind(rope.char(end), big);
                while end < rope.len_chars() && kind(rope.char(end), big) == class {
                    end = next(end);
                }
                while end < rope.len_chars() && rope.char(end).is_whitespace() {
                    end = next(end);
                }
                if i + 1 == count && class != 0 && end > bounds.end {
                    end = bounds.end;
                }
            }
            Some((cursor..end, false))
        }
        Target::Motion(motion) => {
            let p = if matches!(
                motion,
                Motion::Find { .. }
                    | Motion::Matching
                    | Motion::Paragraph { .. }
                    | Motion::Sentence { .. }
            ) {
                motion.source_destination(rope, cursor, count)?
            } else {
                motion.destination(rope, cursor, count, &mut None)
            };
            let mut range = cursor.min(p)..cursor.max(p);
            if matches!(
                motion,
                Motion::Word { end: true, .. }
                    | Motion::Matching
                    | Motion::Find {
                        backward: false,
                        ..
                    }
            ) {
                range.end = next(range.end);
            }
            Some((range, false))
        }
    }
}
