//! Source motions inspired by Zed's motion.rs. Failed finds are distinct from
//! a successful zero-distance till motion, so operators never edit on failure.
use crate::{Motion, line_bounds};
use text::{Rope, grapheme_boundary};

impl Motion {
    pub(crate) fn source_destination(
        self,
        rope: &Rope,
        cursor: usize,
        count: usize,
    ) -> Option<usize> {
        match self {
            Self::Find {
                character,
                backward,
                till,
                repeat,
            } => {
                let line = line_bounds(rope, rope.char_to_line(cursor));
                let mut p = cursor;
                let mut remaining = count.max(1);
                loop {
                    let next = grapheme_boundary(rope, p, !backward);
                    if next == p || next < line.start || next >= line.end {
                        return None;
                    }
                    p = next;
                    if rope.char(p) != character {
                        continue;
                    }
                    let destination = if till {
                        grapheme_boundary(rope, p, backward)
                    } else {
                        p
                    };
                    // Repeating t/T must skip the adjacent match that would
                    // otherwise keep the cursor stationary.
                    if repeat && destination == cursor {
                        continue;
                    }
                    remaining -= 1;
                    if remaining == 0 {
                        return Some(destination);
                    }
                }
            }
            Self::Matching => {
                let line = line_bounds(rope, rope.char_to_line(cursor));
                let start = (cursor..line.end)
                    .find(|&p| matches!(rope.char(p), '(' | ')' | '[' | ']' | '{' | '}'))?;
                let (open, close, backward) = match rope.char(start) {
                    '(' => ('(', ')', false),
                    ')' => ('(', ')', true),
                    '[' => ('[', ']', false),
                    ']' => ('[', ']', true),
                    '{' => ('{', '}', false),
                    '}' => ('{', '}', true),
                    _ => unreachable!(),
                };
                let mut depth = 1usize;
                let mut p = start;
                loop {
                    p = if backward { p.checked_sub(1)? } else { p + 1 };
                    if p >= rope.len_chars() {
                        return None;
                    }
                    let ch = rope.char(p);
                    if ch == if backward { close } else { open } {
                        depth += 1;
                    } else if ch == if backward { open } else { close } {
                        depth -= 1;
                        if depth == 0 {
                            return Some(p);
                        }
                    }
                }
            }
            Self::Paragraph { backward } => {
                let mut row = rope.char_to_line(cursor);
                for _ in 0..count.max(1) {
                    let mut seen_text = !line_bounds(rope, row).is_empty();
                    loop {
                        if backward && row == 0 {
                            return Some(0);
                        }
                        if !backward && row + 1 == rope.len_lines() {
                            return Some(rope.len_chars());
                        }
                        row = if backward { row - 1 } else { row + 1 };
                        let empty = line_bounds(rope, row).is_empty();
                        if empty && seen_text {
                            break;
                        }
                        seen_text |= !empty;
                    }
                }
                Some(rope.line_to_char(row))
            }
            Self::Sentence { backward } => {
                let starts = sentence_starts(rope);
                if backward {
                    Some(
                        starts
                            .into_iter()
                            .rev()
                            .filter(|&p| p < cursor)
                            .nth(count.max(1) - 1)
                            .unwrap_or(0),
                    )
                } else {
                    Some(
                        starts
                            .into_iter()
                            .filter(|&p| p > cursor)
                            .nth(count.max(1) - 1)
                            .unwrap_or(rope.len_chars()),
                    )
                }
            }
            _ => None,
        }
    }
}

// Like Zed, a sentence ends at .!? followed by optional closing punctuation
// and whitespace, or at an empty source line. Whitespace-only lines are not
// paragraph boundaries. Work in char offsets, including CRLF and Unicode.
fn sentence_starts(rope: &Rope) -> Vec<usize> {
    let chars: Vec<char> = rope.chars().collect();
    let mut starts = vec![0];
    for (p, &ch) in chars.iter().enumerate() {
        if matches!(ch, '.' | '!' | '?') {
            let mut end = p + 1;
            while end < chars.len() && matches!(chars[end], ')' | ']' | '"' | '\'') {
                end += 1;
            }
            if end < chars.len() && chars[end].is_whitespace() {
                while end < chars.len() && chars[end].is_whitespace() {
                    end += 1;
                }
                starts.push(end);
            }
        }
    }
    for row in 0..rope.len_lines() {
        if line_bounds(rope, row).is_empty() {
            if row == 0 || !line_bounds(rope, row - 1).is_empty() {
                starts.push(rope.line_to_char(row));
            }
            if row + 1 < rope.len_lines() && !line_bounds(rope, row + 1).is_empty() {
                let line = line_bounds(rope, row + 1);
                starts.push(
                    line.clone()
                        .find(|&p| !rope.char(p).is_whitespace())
                        .unwrap_or(line.end),
                );
            }
        }
    }
    starts.sort_unstable();
    starts.dedup();
    starts
}
