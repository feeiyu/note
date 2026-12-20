//! Snapshot-based Markdown line breaks and joins. The host supplies current
//! block contexts on demand; these rules never reparse the Markdown document.
use crate::{
    BlockContext, BlockPrefix, LineEdit, Projection, RowBoundary, blocks::newline_with_prefix,
    is_blank_row, is_container_blank, line_window,
};
use std::{borrow::Cow, cell::OnceCell, ops::Range};
use text::Snapshot;

impl BlockContext {
    fn verified_fence_lines(&self, snapshot: &Snapshot) -> Option<&Range<usize>> {
        let lines = self.fence_lines.as_ref()?;
        (!self.unverified
            && self.closed_fence
            && lines.len() >= 2
            && lines.end <= snapshot.rope.len_lines())
        .then_some(lines)
    }

    /// Source characters between the two delimiters, including body line endings.
    pub fn fence_body_range(&self, snapshot: &Snapshot) -> Option<Range<usize>> {
        let lines = self.verified_fence_lines(snapshot)?;
        Some(snapshot.rope.line_to_char(lines.start + 1)..snapshot.rope.line_to_char(lines.end - 1))
    }

    /// New code rows inherit only the opener's Markdown container. A body
    /// row may have missing padding, extra code indent, or literal `>`s.
    pub fn fence_prefix(&self, snapshot: &Snapshot) -> Option<String> {
        let lines = self.verified_fence_lines(snapshot)?;
        let opening = line_window(snapshot, lines.start, 0);
        Some(
            BlockPrefix::parse(&opening)
                .fence_continuation(&opening)
                .into_owned(),
        )
    }

    /// The first input between adjacent fences materializes a body just
    /// before the closer. The caret marks where to insert the payload.
    pub fn empty_fence_body(&self, snapshot: &Snapshot, row: usize) -> Option<LineEdit> {
        if self.fence != Some(crate::FenceRole::Open)
            || self.fence_lines.as_ref()? != &(row..row + 2)
        {
            return None;
        }
        let line = Cow::from(snapshot.rope.line(row));
        let mut text = self.fence_prefix(snapshot)?;
        let caret = text.len();
        text.push_str(if line.ends_with("\r\n") { "\r\n" } else { "\n" });
        Some(LineEdit {
            range: line.len()..line.len(),
            text,
            caret,
        })
    }

    /// Blank rows may omit list indentation or the space after a final `>`.
    /// Complete just the Markdown prefix before inserting the first content.
    pub fn blank_code_padding(&self, snapshot: &Snapshot, row: usize) -> Option<LineEdit> {
        if self.unverified
            || !self.closed_fence
            || !self.in_fence
            || self.fence.is_some()
            || (self.fence_indent == 0 && self.quote_depth == 0)
        {
            return None;
        }
        let line = Cow::from(snapshot.rope.line(row));
        let source = line.trim_end_matches(['\r', '\n']);
        let prefix = BlockPrefix::parse(source).in_quote(source, self.quote_depth);
        if prefix.code_body_start(source, self) != source.len() {
            return None;
        }
        let missing =
            self.fence_indent.saturating_sub(prefix.indent) + usize::from(source.ends_with('>'));
        (missing > 0).then(|| LineEdit::replace(source.len()..source.len(), " ".repeat(missing)))
    }

    /// Insert a paragraph next to a confirmed thematic rule. `rule` and
    /// the result are relative to the start of the rule's row, in bytes.
    pub fn rule_break(
        &self,
        snapshot: &Snapshot,
        row: usize,
        rule: Range<usize>,
        before: bool,
        eol: &str,
    ) -> LineEdit {
        let container = snapshot.rope.line(row).byte_slice(..rule.start);
        let newline = format!("{eol}{container}");
        let adjacent = if before {
            row.checked_sub(1)
        } else {
            (row + 1 < snapshot.rope.len_lines()).then_some(row + 1)
        };
        let gap = usize::from(
            adjacent.is_some_and(|r| !is_container_blank(snapshot, r, self.quote_depth)),
        );
        let at = if before { rule.start } else { rule.end };
        LineEdit {
            range: at..at,
            text: newline.repeat(2 + gap),
            caret: newline.len() * if before { gap } else { 2 },
        }
    }
}

/// A bounded line and its parsed prefix, shared across one input command.
/// Ranges and cursor columns are UTF-8 bytes from the start of `row`. A
/// replacement can extend into the following row (e.g. to reuse a final EOL).
pub struct MarkdownLine<'a> {
    snapshot: &'a Snapshot,
    row: usize,
    source: String,
    prefix: BlockPrefix,
    eol: &'a str,
    // Splitting and reserving the following separator need the same neighbor.
    // Only ask for it when the current row can actually use it.
    next: OnceCell<BlockContext>,
}

impl<'a> MarkdownLine<'a> {
    pub fn new(snapshot: &'a Snapshot, row: usize, eol: &'a str) -> Self {
        let source = line_window(snapshot, row, 0);
        let prefix = BlockPrefix::parse(&source);
        Self {
            snapshot,
            row,
            source,
            prefix,
            eol,
            next: OnceCell::new(),
        }
    }

    fn next_block(&self, block_at: impl FnOnce(usize) -> BlockContext) -> &BlockContext {
        self.next.get_or_init(|| block_at(self.row + 1))
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// Before the first visible character, keep the hidden heading prefix
    /// intact and reserve the gaps on both sides of the new paragraph.
    pub fn before_heading(&self, projection: &Projection, block_spacing: bool) -> String {
        let block = &projection.rich.block;
        let lines = if block_spacing
            && projection.bullet.is_none()
            && block.list_depth == 0
            && block.quote_depth == 0
            && block.setext_underline_row.is_none()
            && matches!(block.flow.before, RowBoundary::BlockGap { .. })
        {
            2 + usize::from(
                block.flow.before.follows_paragraph(0)
                    && self.row > 0
                    && !is_blank_row(self.snapshot, self.row - 1),
            )
        } else {
            1
        };
        let line = self.snapshot.rope.line(self.row);
        let len = line.len_bytes();
        let crlf = len >= 2 && line.byte(len - 2) == b'\r' && line.byte(len - 1) == b'\n';
        if crlf { "\r\n" } else { "\n" }.repeat(lines)
    }

    fn quote_continuation(&self, block: &BlockContext) -> Cow<'_, str> {
        let Some(level) = block.quote_depth.checked_sub(1) else {
            return "".into();
        };
        if let Some(marker) = self.prefix.quote_markers.get(level) {
            return self.source[..marker.end].into();
        }
        let Some(row) = block.flow.quote_start else {
            return "".into();
        };
        // Lazy continuation text may omit `>`; a new paragraph cannot.
        let mut opening = line_window(self.snapshot, row, 0);
        let prefix = BlockPrefix::parse(&opening);
        opening.truncate(prefix.quote_markers.get(level).map_or(0, |m| m.end));
        opening.into()
    }

    pub fn selected_paragraph_break(&self, block: &BlockContext, start: usize) -> Option<String> {
        if !block.flow.paragraph || block.unverified {
            return None;
        }
        let prefix = self.quote_continuation(block);
        (start >= prefix.len()).then(|| format!("{}{prefix}", self.eol).repeat(2))
    }

    fn list_break(
        &self,
        block: &BlockContext,
        range: Range<usize>,
        sibling: bool,
    ) -> Option<LineEdit> {
        let item = block.list_item?;
        if block.unverified
            || block.in_fence
            || block.table.is_some()
            || (sibling && item == self.row)
            || range.start < self.prefix.content_start
        {
            return None;
        }
        let owner;
        let marker = if item == self.row {
            self.prefix.list_item(&self.source)?
        } else {
            owner = line_window(self.snapshot, item, 0);
            BlockPrefix::parse(&owner).list_item(&owner)?
        };
        let next = if sibling {
            marker.sibling()
        } else {
            marker.continuation()
        };
        if item != self.row
            && range.is_empty()
            && range.start == self.source.len()
            && self.prefix.blank_quote_depth(&self.source).is_some()
        {
            // Replace an empty continuation instead of stranding its spaces.
            if sibling {
                return Some(LineEdit::replace(0..range.end, next));
            }
            let quote = self.prefix.quote_prefix(&self.source);
            return Some(LineEdit::replace(
                quote.len()..range.end,
                format!("{}{next}", self.eol),
            ));
        }
        Some(LineEdit::replace(range, format!("{}{next}", self.eol)))
    }

    fn split_before_next_prose_line(
        &self,
        block: &BlockContext,
        block_at: impl FnOnce(usize) -> BlockContext,
    ) -> Option<LineEdit> {
        if !ordinary_prose(block)
            || self.row + 1 >= self.snapshot.rope.len_lines()
            || is_blank_row(self.snapshot, self.row)
            || is_blank_row(self.snapshot, self.row + 1)
        {
            return None;
        }
        let next = self.next_block(block_at);
        if !ordinary_prose(next) || next.flow.before != RowBoundary::None {
            return None;
        }
        // Insert on the far side of the existing EOL, keeping its exact
        // spelling even in a mixed-ending document.
        let rope = &self.snapshot.rope;
        let next = rope.line_to_byte(self.row + 1);
        let at = next - rope.line_to_byte(self.row);
        let end = line_end_byte(self.snapshot, self.row);
        Some(LineEdit::replace(
            at..at,
            rope.byte_slice(end..next).to_string(),
        ))
    }

    fn starts_block_after_prose(&self, next: &BlockContext, depth: usize) -> bool {
        !next.unverified
            && next.flow.before.follows_paragraph(depth)
            && !is_container_blank(self.snapshot, self.row + 1, depth)
    }

    /// A soft break aligns list bodies and continues quotes. When opening
    /// an editable row, reserve a separate, hidden delimiter if necessary.
    pub fn soft_break(
        &self,
        block: &BlockContext,
        range: Range<usize>,
        open_line: bool,
        block_at: impl Fn(usize) -> BlockContext,
    ) -> LineEdit {
        if block.unverified {
            return LineEdit::replace(range, self.eol.to_owned());
        }
        if let Some(edit) = self.list_break(block, range.clone(), false) {
            return edit;
        }
        if open_line
            && range.is_empty()
            && let Some(edit) = self.split_before_next_prose_line(block, &block_at)
        {
            return edit;
        }
        let prefix = self.quote_continuation(block);
        let mut text = self.eol.to_owned();
        if range.is_empty() || range.start >= prefix.len() {
            text.push_str(&prefix);
        }
        let caret = text.len();
        if open_line
            && range.is_empty()
            && block.flow.paragraph
            && !block.in_fence
            && block.list_depth == 0
            && self.row + 1 < self.snapshot.rope.len_lines()
            && !is_container_blank(self.snapshot, self.row, block.quote_depth)
        {
            let next = self.next_block(block_at);
            let prose = !next.unverified
                && next.flow.paragraph
                && next.flow.before == RowBoundary::None
                && next.flow.quote_start == block.flow.quote_start;
            if prose || self.starts_block_after_prose(next, block.quote_depth) {
                text.extend_from_within(..);
            }
        }
        LineEdit { range, text, caret }
    }

    /// Enter on a list continuation starts a sibling. Between adjacent
    /// prose rows it splits the paragraph, without inserting a third row.
    pub fn split(
        &self,
        block: &BlockContext,
        cursor: usize,
        at_end: bool,
        block_at: impl Fn(usize) -> BlockContext,
    ) -> Option<LineEdit> {
        if let Some(edit) = self.list_break(block, cursor..cursor, true) {
            return Some(edit);
        }
        if at_end {
            self.split_before_next_prose_line(block, block_at)
        } else {
            None
        }
    }

    pub fn paragraph_newline(
        &self,
        block: &BlockContext,
        cursor: usize,
        block_at: impl Fn(usize) -> BlockContext,
    ) -> Option<LineEdit> {
        if block.in_fence || block.unverified {
            return None;
        }
        let row = self.row;
        let snapshot = self.snapshot;
        let at_end = cursor == self.source.len();
        let heading = (block.heading > 0 || self.prefix.heading.is_some())
            && self.prefix.list.is_none()
            && block.list_depth == 0
            && block.quote_depth == 0
            && block.setext_underline_row.is_none();
        let after_prose = row > 0
            && block.flow.before == RowBoundary::None
            && is_blank_row(snapshot, row)
            && !is_blank_row(snapshot, row - 1)
            && {
                let previous = block_at(row - 1);
                !previous.unverified && previous.flow.paragraph && previous.quote_depth == 0
            };
        if !((block.flow.paragraph && self.prefix.alert.is_none())
            || after_prose
            || (heading && at_end))
        {
            return None;
        }
        let reuse_final_line = (block.flow.paragraph || heading)
            && at_end
            && !self.source.trim().is_empty()
            && row + 2 == snapshot.rope.len_lines()
            && (snapshot.rope.line(row + 1).len_chars() == 0
                || is_container_blank(snapshot, row + 1, block.quote_depth));
        let end = if reuse_final_line {
            snapshot.rope.len_bytes() - snapshot.rope.line_to_byte(row)
        } else {
            cursor
        };
        let before_caret = if after_prose { 1 } else { 2 };
        let separator_after = at_end
            && block.flow.paragraph
            && block.list_depth == 0
            && row + 1 < snapshot.rope.len_lines()
            && self.starts_block_after_prose(self.next_block(block_at), block.quote_depth);
        let newline = format!("{}{}", self.eol, self.quote_continuation(block));
        Some(LineEdit {
            range: cursor..end,
            caret: newline.len() * before_caret,
            text: newline.repeat(before_caret + usize::from(separator_after)),
        })
    }

    /// Open a Markdown line above or below the current source row.
    pub fn open_line(
        self,
        block: &BlockContext,
        above: bool,
        block_at: impl Fn(usize) -> BlockContext,
    ) -> Option<LineEdit> {
        if block.in_fence {
            if block.fence.is_some() {
                return block.empty_fence_body(self.snapshot, self.row);
            }
            let mut indent = block.fence_prefix(self.snapshot)?;
            let start = self.prefix.code_body_start(&self.source, block);
            indent.extend(
                self.source[start..]
                    .chars()
                    .take_while(|c| matches!(c, ' ' | '\t')),
            );
            if above {
                let caret = indent.len();
                indent.push_str(self.eol);
                return Some(LineEdit {
                    range: 0..0,
                    text: indent,
                    caret,
                });
            }
            let end =
                line_end_byte(self.snapshot, self.row) - self.snapshot.rope.line_to_byte(self.row);
            return Some(LineEdit::replace(end..end, format!("{}{indent}", self.eol)));
        }
        if block.unverified || block.table.is_some() {
            return None;
        }
        if !above {
            let cursor = self.source.len();
            let eol = self.eol;
            let edit = self
                .split(block, cursor, true, &block_at)
                .or_else(|| self.paragraph_newline(block, cursor, block_at))
                .unwrap_or_else(|| self.newline(cursor, block, eol));
            return Some(edit);
        }
        let quote = self.prefix.quote_prefix(&self.source);
        let mut text = if self.prefix.list.is_some() {
            self.source[..self.prefix.content_start].to_owned()
        } else {
            quote.to_owned()
        };
        if let Some((task, _)) = &self.prefix.task {
            text.replace_range(task.clone(), "[ ]");
        }
        let mut caret = text.len();
        text.push_str(self.eol);
        if block.flow.paragraph || block.heading > 0 || self.prefix.heading.is_some() {
            let separator = format!("{quote}{}", self.eol);
            if self.row > 0 && !is_container_blank(self.snapshot, self.row - 1, block.quote_depth) {
                caret += separator.len();
                text.insert_str(0, &separator);
            }
            text.push_str(&separator);
        }
        Some(LineEdit {
            range: 0..0,
            text,
            caret,
        })
    }

    pub fn newline(self, cursor: usize, block: &BlockContext, eol: &str) -> LineEdit {
        newline_with_prefix(&self.source, self.prefix, cursor, block, eol)
    }

    /// Use the full fenced body for syntax-sensitive indentation. A partial
    /// body could start inside a literal, so fall back to plain indentation.
    pub fn code_newline(
        &self,
        block: &BlockContext,
        cursor: usize,
        tab_size: usize,
        indent_unit: &str,
        eol: &str,
    ) -> LineEdit {
        let rope = &self.snapshot.rope;
        let lines = block.fence_lines.as_ref().filter(|lines| {
            block.closed_fence
                && !block.unverified
                && lines.start < self.row
                && self.row + 1 < lines.end
                && lines.end <= rope.len_lines()
                && rope.line_to_byte(lines.end - 1) - rope.line_to_byte(lines.start + 1)
                    <= crate::MAX_INDENT_BYTES
        });
        let Some(lines) = lines else {
            return crate::code_newline_edit(
                &self.source,
                cursor,
                "",
                block.quote_depth,
                tab_size,
                indent_unit,
                eol,
            );
        };
        let opening = line_window(self.snapshot, lines.start, 0);
        let info = crate::FenceMarker::parse(&opening)
            .map(|fence| &opening[fence.info])
            .unwrap_or_default();
        let mut body = String::new();
        let mut offset = 0;
        for row in lines.start + 1..lines.end - 1 {
            let line = Cow::from(rope.line(row));
            if row == self.row {
                // code_newline_edit handles the caret line's container itself.
                offset = body.len();
                body.push_str(&line);
            } else {
                let skip = block.quote_depth.checked_sub(1).map_or(0, |level| {
                    BlockPrefix::parse(&line)
                        .quote_markers
                        .get(level)
                        .map_or(0, |r| r.end)
                });
                body.push_str(&line[skip..]);
            }
        }
        let mut edit = crate::code_newline_edit(
            &body,
            offset + cursor,
            info,
            block.quote_depth,
            tab_size,
            indent_unit,
            eol,
        );
        edit.range.start -= offset;
        edit.range.end -= offset;
        edit
    }

    /// Exit just one quote level. When Enter created a hidden delimiter,
    /// remove its marker too. The returned row is the base of the edit.
    pub fn exit_empty_quote(
        self,
        block: &BlockContext,
        only_draft: bool,
        hidden: impl FnOnce(usize) -> bool,
    ) -> Option<(usize, LineEdit)> {
        let opening = block.flow.quote_start?;
        let depth = block.quote_depth;
        if block.in_fence
            || block.unverified
            || block.list_item.is_some()
            || self.snapshot.rope.line(self.row).len_chars() > crate::ROW_CHARS
        {
            return None;
        }
        let prefix = self.prefix.in_quote(&self.source, depth);
        if prefix.blank_quote_depth(&self.source)? != depth {
            return None;
        }
        let parent = &self.source[..prefix.quote_markers.last()?.start];
        let mut row = self.row;
        let mut range = parent.len()..self.source.len();
        if row > opening && is_container_blank(self.snapshot, row - 1, depth) && hidden(row - 1) {
            row -= 1;
            let previous = line_window(self.snapshot, row, 0);
            let prefix = BlockPrefix::parse(&previous).in_quote(&previous, depth);
            range.start = prefix.quote_markers.get(depth - 1)?.start;
            range.end += self.snapshot.rope.line(row).len_bytes();
        } else if only_draft {
            return None;
        }
        // Without a delimiter, typed text could become a lazy continuation.
        let text = if self.row > opening {
            format!("{}{parent}", self.eol)
        } else {
            String::new()
        };
        Some((row, LineEdit::replace(range, text)))
    }
}

fn ordinary_prose(b: &BlockContext) -> bool {
    b.flow.paragraph
        && b.quote_depth == 0
        && b.list_depth == 0
        && b.table.is_none()
        && !b.in_fence
        && !b.unverified
}

fn line_end_byte(snapshot: &Snapshot, row: usize) -> usize {
    let line = snapshot.rope.line(row);
    let mut end = line.len_bytes();
    while end > 0 && matches!(line.byte(end - 1), b'\n' | b'\r') {
        end -= 1;
    }
    snapshot.rope.line_to_byte(row) + end
}

impl Projection {
    /// Join within a list item or a paragraph container, or remove the
    /// hidden prefix on Backspace. `base`, `at` and the result are absolute
    /// document bytes. Only the host knows which separators it actually hid.
    pub fn edge_deletion(
        &self,
        snapshot: &Snapshot,
        base: usize,
        at: usize,
        backward: bool,
        block_at: impl Fn(usize) -> BlockContext,
        hidden: impl Fn(usize) -> bool,
    ) -> Option<Range<usize>> {
        let block = &self.rich.block;
        if block.unverified {
            return None;
        }
        let rope = &snapshot.rope;
        let row = rope.byte_to_line(at);
        let at_edge = at == base + self.display_to_source(0);
        if let Some(item) = block.list_item
            && (!backward || at_edge)
            && let Some(join) = list_continuation_join(snapshot, row, item, backward, &block_at)
        {
            return Some(join);
        }
        // Never consume a list marker or jump across a quote boundary.
        let has_prefix = base == rope.line_to_byte(row) && self.prefix_end > 0;
        let at_quote_body = block.quote_depth > 0 && at_edge;
        let neighbors = if backward && (!has_prefix || at_quote_body) {
            row.checked_sub(2).map(|previous| (previous, row))
        } else if !backward && row + 2 < rope.len_lines() {
            Some((row, row + 2))
        } else {
            None
        };
        if block.flow.paragraph
            && let Some((left, right)) = neighbors
            && hidden(left + 1)
        {
            let other = block_at(if backward { left } else { right });
            if !other.unverified
                && other.flow.paragraph
                && other.flow.quote_start == block.flow.quote_start
                && other.quote_depth == block.quote_depth
            {
                let end = if !backward {
                    let source = line_window(snapshot, right, 0);
                    let quote = BlockPrefix::parse(&source).quote_prefix(&source);
                    rope.line_to_byte(right) + quote.len()
                } else if at_quote_body {
                    base + self.prefix_end
                } else {
                    rope.line_to_byte(row)
                };
                return Some(line_end_byte(snapshot, left)..end);
            }
        }
        (backward && has_prefix).then(|| {
            let prefix = BlockPrefix::parse(&line_window(snapshot, row, 0));
            let start = prefix.list.map_or(0, |marker| marker.range.start);
            base + start..base + self.prefix_end
        })
    }
}

fn list_continuation_join(
    snapshot: &Snapshot,
    row: usize,
    item: usize,
    backward: bool,
    block_at: impl Fn(usize) -> BlockContext,
) -> Option<Range<usize>> {
    let neighbor = |row: usize| {
        let row = if backward {
            row.checked_sub(1)?
        } else {
            row + 1
        };
        (row >= item && row < snapshot.rope.len_lines()).then_some(row)
    };
    let mut other = neighbor(row)?;
    let mut block = block_at(other);
    if block.list_item.is_none()
        && !block.unverified
        && is_container_blank(snapshot, other, block.quote_depth)
    {
        other = neighbor(other)?;
        block = block_at(other);
    }
    if block.list_item != Some(item) || block.unverified || block.in_fence || block.table.is_some()
    {
        return None;
    }
    let (left, right) = (row.min(other), row.max(other));
    let prefix = BlockPrefix::parse(&line_window(snapshot, right, 0));
    Some(line_end_byte(snapshot, left)..snapshot.rope.line_to_byte(right) + prefix.content_start)
}

#[cfg(test)]
mod tests;
