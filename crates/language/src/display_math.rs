//! Standalone display math in top-level Markdown paragraphs.
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::{borrow::Cow, ops::Range};
use text::Snapshot;

const MAX_FORMULA_BYTES: usize = 4 * 1024;
const MAX_PARAGRAPH_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayMath {
    pub lines: Range<usize>,
    // Relative to the first row's start and last row's end, respectively.
    // A plain-text edit in the body doesn't move either delimiter.
    leading: usize,
    trailing: usize,
}

/// Nonoverlapping formula ranges, sorted by source row. Shared by the
/// document index and the editor's bounded, edit-rebased display analysis.
#[derive(Default)]
pub struct DisplayMathIndex(Vec<DisplayMath>);

impl DisplayMathIndex {
    pub(super) fn in_viewport(&self, viewport: &crate::Viewport) -> Self {
        let mut result = Self::default();
        for range in viewport.ranges() {
            let first = self.0.partition_point(|math| math.lines.end <= range.start);
            let after = self.0.partition_point(|math| math.lines.start < range.end);
            result.0.extend_from_slice(&self.0[first..after]);
        }
        result.0.dedup_by_key(|math| math.lines.start);
        result
    }

    pub fn at(&self, row: usize) -> Option<&DisplayMath> {
        let after = self.0.partition_point(|math| math.lines.start <= row);
        self.0[..after]
            .last()
            .filter(|math| math.lines.contains(&row))
    }

    pub(super) fn insert(&mut self, math: DisplayMath) {
        let first = self
            .0
            .partition_point(|old| old.lines.end <= math.lines.start);
        let after = self
            .0
            .partition_point(|old| old.lines.start < math.lines.end);
        self.0.splice(first..after, [math]);
    }

    pub(super) fn rebase(&mut self, edit: &tree_sitter::InputEdit, keep_after_edit: bool) {
        self.0.retain_mut(|math| {
            if !keep_after_edit && edit.start_position.row < math.lines.start {
                return false;
            }
            let Some(rebased) = math.rebase_unchanged(edit) else {
                return false;
            };
            *math = rebased;
            true
        });
    }

    pub(super) fn retain(&mut self, keep: impl FnMut(&DisplayMath) -> bool) {
        self.0.retain(keep);
    }
}

fn opening_column(line: &str) -> Option<usize> {
    let column = line.bytes().take(4).take_while(|&b| b == b' ').count();
    (column <= 3 && line[column..].starts_with("$$")).then_some(column)
}

impl DisplayMath {
    pub(crate) fn possible_on_line(line: &str) -> bool {
        opening_column(line).is_some()
    }

    pub fn fence_column(line: &str) -> Option<usize> {
        let column = opening_column(line)?;
        (line[column..].trim_end_matches([' ', '\t', '\r', '\n']) == "$$").then_some(column)
    }

    /// Construct the edit range for a pair just inserted by the editor. The
    /// empty draft is not a pulldown-cmark math event until it has a body.
    pub fn from_fence_lines(snapshot: &Snapshot, lines: Range<usize>) -> Option<Self> {
        let rope = &snapshot.rope;
        if lines.len() < 2 || lines.end > rope.len_lines() {
            return None;
        }
        let opening = Cow::from(rope.line(lines.start));
        let closing = Cow::from(rope.line(lines.end - 1));
        Some(Self {
            leading: Self::fence_column(&opening)?,
            trailing: closing
                .len()
                .checked_sub(Self::fence_column(&closing)? + 2)?,
            lines,
        })
    }

    fn rebase_unchanged(&self, edit: &tree_sitter::InputEdit) -> Option<Self> {
        if edit.start_position.row >= self.lines.end {
            return Some(self.clone());
        }
        if edit.old_end_position.row >= self.lines.start {
            return None;
        }
        let delta = edit.new_end_position.row as isize - edit.old_end_position.row as isize;
        Some(Self {
            lines: self.lines.start.saturating_add_signed(delta)
                ..self.lines.end.saturating_add_signed(delta),
            ..self.clone()
        })
    }

    pub fn is_complete(&self, snapshot: &Snapshot) -> bool {
        Self::in_paragraph(snapshot, self.lines.clone()).contains(self)
    }

    /// Editing can temporarily make TeX invalid without changing its two
    /// delimiters. Keep the editing surface in that case; never do this for a
    /// preview that isn't currently being edited.
    pub fn rebase_editing(
        &self,
        before: &Snapshot,
        after: &Snapshot,
        edit: &tree_sitter::InputEdit,
    ) -> Option<Self> {
        if let Some(unchanged) = self.rebase_unchanged(edit) {
            return Some(unchanged);
        }
        let start = before.rope.line_to_byte(self.lines.start) + self.leading + 2;
        let end = before
            .rope
            .line_to_byte(self.lines.end)
            .checked_sub(self.trailing + 2)?;
        if edit.start_byte < start || edit.old_end_byte > end {
            return None;
        }
        let delta = edit.new_end_position.row as isize - edit.old_end_position.row as isize;
        let math = Self {
            lines: self.lines.start..self.lines.end.saturating_add_signed(delta),
            ..self.clone()
        };
        math.source(after).map(|_| math)
    }

    /// Use the block tree to exclude code, HTML, links in definitions, and
    /// nested containers. Scan candidate paragraphs for standalone blocks;
    /// ordinary inline expressions are handled by the row/cell projection.
    pub fn in_paragraph(snapshot: &Snapshot, lines: Range<usize>) -> Vec<Self> {
        let rope = &snapshot.rope;
        let base = rope.line_to_byte(lines.start);
        let end = rope.line_to_byte(lines.end);
        if end - base > MAX_PARAGRAPH_BYTES {
            return Vec::new();
        }
        let source = Cow::from(rope.byte_slice(base..end));
        let mut depth = 0usize;
        let mut paragraph = false;
        Parser::new_ext(&source, Options::ENABLE_MATH)
            .into_offset_iter()
            .filter_map(|(event, range)| {
                match event {
                    Event::Start(tag) => {
                        if depth == 0 {
                            paragraph = matches!(tag, Tag::Paragraph);
                        }
                        depth += 1;
                        return None;
                    }
                    Event::End(_) => {
                        depth -= 1;
                        return None;
                    }
                    Event::DisplayMath(latex)
                        if paragraph
                            && depth == 1
                            && (!latex.trim().is_empty() || latex.contains('\n')) => {}
                    _ => return None,
                }
                let start = rope.byte_to_line(base + range.start);
                let last = rope.byte_to_line(base + range.end - 1);
                let line_start = rope.line_to_byte(start) - base;
                let line_end = rope.line_to_byte(last + 1) - base;
                let leading = range.start - line_start;
                if line_end - line_start > MAX_FORMULA_BYTES
                    || opening_column(&source[line_start..]) != Some(leading)
                    || !source[range.end..line_end]
                        .bytes()
                        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
                {
                    return None;
                }
                Some(Self {
                    lines: start..last + 1,
                    leading,
                    trailing: line_end - range.end,
                })
            })
            .collect()
    }

    /// Original TeX bytes (nothing unescaped) and the first editable byte.
    /// Recheck the delimiters before using edit-rebased geometry.
    pub fn source<'a>(&self, snapshot: &'a Snapshot) -> Option<(Cow<'a, str>, usize)> {
        let rope = &snapshot.rope;
        if self.lines.end > rope.len_lines() {
            return None;
        }
        let start = rope.line_to_byte(self.lines.start);
        let end = rope.line_to_byte(self.lines.end);
        if end - start > MAX_FORMULA_BYTES {
            return None;
        }
        let slice = rope.byte_slice(start..end);
        let source = Cow::from(slice);
        if opening_column(&source) != Some(self.leading) {
            return None;
        }
        let body_start = self.leading + 2;
        let body_end = source.len().checked_sub(self.trailing + 2)?;
        if source.get(body_end..body_end + 2)? != "$$"
            || !source[body_end + 2..]
                .bytes()
                .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        {
            return None;
        }
        let body = source.get(body_start..body_end)?;
        let trimmed = body.trim();
        let offset = if trimmed.is_empty() {
            body_start
        } else {
            body_start + body.len() - body.trim_start().len()
        };
        let len = trimmed.len();
        let tex = match source {
            Cow::Borrowed(source) => Cow::Borrowed(&source[offset..offset + len]),
            Cow::Owned(source) => Cow::Owned(source[offset..offset + len].to_owned()),
        };
        Some((tex, start + offset))
    }
}

pub(crate) fn is_top_level_paragraph(node: tree_sitter::Node<'_>) -> bool {
    node.kind() == "paragraph" && crate::block_flow::top_level(node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::{EffectiveStructure, Scope};
    use text::{Buffer, Rope};

    fn math_blocks(snapshot: &Snapshot) -> Vec<DisplayMath> {
        let tree = crate::parse(&mut crate::markdown_parser(), snapshot, None);
        let structure =
            EffectiveStructure::build(snapshot, &tree, Scope::Document, &mut || false).unwrap();
        structure.formulae().0.clone()
    }

    #[test]
    fn only_document_structure_indexes_formulas_and_viewports_keep_whole_blocks() {
        let snapshot = Buffer::new(Rope::from_str("$$a$$\n\n$$\nb\n$$\n\n$$c$$\n")).snapshot();
        let tree = crate::parse(&mut crate::markdown_parser(), &snapshot, None);
        let local =
            EffectiveStructure::build(&snapshot, &tree, Scope::Local, &mut || false).unwrap();
        assert!(local.formulae().0.is_empty());
        let document =
            EffectiveStructure::build(&snapshot, &tree, Scope::Document, &mut || false).unwrap();
        let viewport = document
            .formulae()
            .in_viewport(&crate::Viewport::new(3..4, 0));
        assert_eq!(viewport.0.len(), 1);
        assert_eq!(viewport.at(3).unwrap().lines, 2..5);
        assert!(viewport.at(0).is_none() && viewport.at(6).is_none());
    }

    #[test]
    fn display_math_resolves_original_bytes_including_crlf_and_eof() {
        let input =
            "中文\r\n$$E = mc^2$$ \t\r\n\r\n   $$\r\n  \\text{中文\\_x} = \\frac{1}{2}\r\n$$";
        let snapshot = Buffer::new(Rope::from_str(input)).snapshot();
        let blocks = math_blocks(&snapshot);
        assert_eq!(blocks.len(), 2);
        for (math, (lines, expected)) in blocks
            .into_iter()
            .zip([(1..2, "E = mc^2"), (3..6, r"\text{中文\_x} = \frac{1}{2}")])
        {
            assert_eq!(math.lines, lines);
            let (source, start) = math.source(&snapshot).unwrap();
            assert_eq!(source, expected);
            assert_eq!(&input[start..start + source.len()], expected);
        }
    }

    #[test]
    fn display_math_leaves_non_standalone_dollars_and_other_blocks_alone() {
        for input in [
            "Paid $5, then $10; see [link](https://example.org/$state)",
            r"\$$ x $$",
            "text $x$ or $$y$$ here",
            "$$x$$ after",
            "$$x\n",
            "$$\n \n$$",
            "$$$$",
            "$$ $$",
            "`code\n$$x$$\ncode`",
            "**text\n$$x$$\ntext**",
            "[label\n$$x$$\nlabel](/link)",
            "```md\n$$x$$\n```\n",
            "    $$x$$\n",
            "<pre>\n$$x$$\n</pre>\n",
            "> $$x$$\n",
            "- item\n  $$x$$\n",
            "| Formula |\n| --- |\n| $$x$$ |\n",
        ] {
            let snapshot = Buffer::new(Rope::from_str(input)).snapshot();
            assert_eq!(math_blocks(&snapshot), [], "{input:?}");
        }
    }

    #[test]
    fn display_math_keeps_geometry_through_plain_body_edits_and_checks_delimiters() {
        let mut buffer = Buffer::new(Rope::from_str("$$\nx\n$$\n"));
        let original = math_blocks(&buffer.snapshot()).pop().unwrap();
        buffer.replace(3..4, "xy");
        assert_eq!(original.source(&buffer.snapshot()).unwrap().0, "xy");
        buffer.replace(6..7, "");
        assert!(original.source(&buffer.snapshot()).is_none());
        assert!(math_blocks(&buffer.snapshot()).is_empty());

        let oversized = format!("$${}$$", "x".repeat(MAX_FORMULA_BYTES));
        let snapshot = Buffer::new(Rope::from_str(&oversized)).snapshot();
        assert!(math_blocks(&snapshot).is_empty());
    }
}
