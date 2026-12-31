//! Block boundaries in source rows, independent of theme and viewport.
use crate::{BlockPrefix, ROW_CHARS, blocks::is_blank_byte};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;
use text::Snapshot;
use tree_sitter::Node;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Text,
    Heading,
    Setext {
        underline: usize,
    },
    List,
    Quote,
    Table,
    Code,
    /// An opening fence still rendered as literal text.
    UnclosedFence,
    /// A closed fence; the renderer can distinguish diagram previews from code.
    Fence {
        start: usize,
        end: usize,
    },
    Rule,
    Properties,
    Formula,
    Image,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowBoundary {
    #[default]
    None,
    /// A Markdown separator, not an editable empty rendered line.
    Separator,
    BlockGap {
        left: BlockKind,
        right: BlockKind,
        /// Quote borders that continue through the gap.
        quote_depth: usize,
    },
    /// The gap belongs to the list item, not to a block inside it.
    ListGap { quote_depth: usize },
}

impl RowBoundary {
    /// An edge from prose to a recognized block in the same quote container.
    pub fn follows_paragraph(self, depth: usize) -> bool {
        matches!(
            self,
            Self::BlockGap {
                left: BlockKind::Paragraph,
                right,
                quote_depth,
            } if quote_depth == depth && right.allows_separator()
        )
    }
}

/// The list body column that contains a quote, even if the marker is offscreen.
/// This is a layout anchor, not a list continuation for editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuoteListItem {
    pub row: usize,
    pub depth: usize,
    pub ordered_list_digits: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlockFlow {
    pub before: RowBoundary,
    /// Start of the innermost quote, also for unmarked continuation lines.
    pub quote_start: Option<usize>,
    /// The list enclosing the outermost border, independent of lists inside it.
    pub quote_list_item: Option<QuoteListItem>,
    pub paragraph: bool,
    pub image: bool,
    /// The bottom margin of a closed fence is already owned by a boundary.
    pub fence_joined_after: bool,
}

impl BlockFlow {
    pub(super) fn shift_rows(&mut self, start: usize) {
        if let Some(row) = &mut self.quote_start {
            *row += start;
        }
        if let Some(item) = &mut self.quote_list_item {
            item.row += start;
        }
        if let RowBoundary::BlockGap { left, right, .. } = &mut self.before {
            left.shift_rows(start);
            right.shift_rows(start);
        }
    }
}

impl BlockKind {
    fn allows_separator(self) -> bool {
        self != Self::Text
    }

    fn uses_prose_spacing(self) -> bool {
        matches!(self, Self::Paragraph | Self::List)
    }

    fn shift_rows(&mut self, by: usize) {
        match self {
            Self::Fence { start, end } => {
                *start += by;
                *end += by;
            }
            Self::Setext { underline } => *underline += by,
            _ => {}
        }
    }
}

#[derive(Default)]
pub(super) struct BlockFlowIndex {
    root: FlowRows,
    /// Nonoverlapping quote scopes at each visible nesting depth.
    quotes: Vec<Vec<QuoteFlow>>,
}

struct QuoteFlow {
    lines: Range<usize>,
    list_item: Option<QuoteListItem>,
    follows_list_content: bool,
    rows: FlowRows,
}

#[derive(Default)]
pub(super) struct FlowRows {
    blocks: Vec<BlockSpan>,
    /// Each nonfirst item and the start of the run of blanks before it.
    list_items: BTreeMap<usize, usize>,
    /// Unindented text displayed as prose despite being parsed inside a list item.
    list_prose: Vec<Range<usize>>,
}

struct BlockSpan {
    lines: Range<usize>,
    kind: BlockKind,
}

impl BlockFlowIndex {
    pub(super) fn open_quote(
        &mut self,
        depth: usize,
        lines: Range<usize>,
        list_item: Option<QuoteListItem>,
        follows_list_content: bool,
    ) {
        self.quotes
            .resize_with(self.quotes.len().max(depth), Vec::new);
        self.quotes[depth - 1].push(QuoteFlow {
            lines,
            list_item,
            follows_list_content,
            rows: FlowRows::default(),
        });
    }

    pub(super) fn rows_mut(&mut self, depth: usize) -> &mut FlowRows {
        if depth == 0 {
            &mut self.root
        } else {
            &mut self.quotes[depth - 1].last_mut().unwrap().rows
        }
    }

    pub(super) fn restore_window(
        &mut self,
        start: usize,
        fences: impl IntoIterator<Item = Range<usize>>,
    ) {
        if start != 0 {
            self.root.shift_rows(start);
            for quote in self.quotes.iter_mut().flatten() {
                quote.lines.start += start;
                quote.lines.end += start;
                if let Some(item) = &mut quote.list_item {
                    item.row += start;
                }
                quote.rows.shift_rows(start);
            }
        }
        for lines in fences {
            self.root.restore_fence(lines);
        }
    }

    pub(super) fn at(&self, snapshot: &Snapshot, row: usize, quote_depth: usize) -> BlockFlow {
        let mut flow = self.root.at(snapshot, row, 0, snapshot.rope.len_lines());
        for (parent_depth, quotes) in self.quotes.iter().take(quote_depth).enumerate() {
            let Some(quote) = quotes
                .get(quotes.partition_point(|quote| quote.lines.end <= row))
                .filter(|quote| quote.lines.contains(&row))
            else {
                break;
            };
            let depth = parent_depth + 1;
            let end = quote.lines.end.min(snapshot.rope.len_lines());
            let mut inside = quote.rows.at(snapshot, row, depth, end);
            inside.quote_start = Some(quote.lines.start);
            inside.quote_list_item = quote.list_item.or(flow.quote_list_item);
            if row == quote.lines.start {
                // The parent owns the opening margin. A list is indexed as
                // one block, so its internal quote edge isn't in rows.blocks.
                if quote.follows_list_content {
                    flow.before = RowBoundary::BlockGap {
                        left: BlockKind::List,
                        right: BlockKind::Quote,
                        quote_depth: parent_depth,
                    };
                }
                flow.paragraph = inside.paragraph;
                flow.quote_start = inside.quote_start;
                flow.quote_list_item = inside.quote_list_item;
            } else {
                flow = inside;
            }
        }
        flow
    }
}

impl FlowRows {
    fn shift_rows(&mut self, start: usize) {
        for block in &mut self.blocks {
            block.lines.start += start;
            block.lines.end += start;
            block.kind.shift_rows(start);
        }
        self.list_items = std::mem::take(&mut self.list_items)
            .into_iter()
            .map(|(item, blanks)| (item + start, blanks + start))
            .collect();
        for lines in &mut self.list_prose {
            lines.start += start;
            lines.end += start;
        }
    }

    fn restore_fence(&mut self, lines: Range<usize>) {
        // A bounded parse may miss a proven fence's opener or closer.
        let first = self
            .blocks
            .partition_point(|span| span.lines.end <= lines.start);
        let after = self
            .blocks
            .partition_point(|span| span.lines.start < lines.end);
        let kind = BlockKind::Fence {
            start: lines.start,
            end: lines.end,
        };
        if first + 1 == after
            && self.blocks[first].lines == lines
            && self.blocks[first].kind == kind
        {
            return;
        }
        let overlap = &self.blocks[first..after];
        let before = overlap
            .first()
            .filter(|s| s.lines.start < lines.start)
            .map(|s| BlockSpan {
                lines: s.lines.start..lines.start,
                kind: s.kind,
            });
        let after_span = overlap
            .last()
            .filter(|s| s.lines.end > lines.end)
            .map(|s| BlockSpan {
                lines: lines.end..s.lines.end,
                kind: s.kind,
            });
        self.blocks.splice(
            first..after,
            before
                .into_iter()
                .chain([BlockSpan { lines, kind }])
                .chain(after_span),
        );
    }

    pub(super) fn push(&mut self, mut lines: Range<usize>, kind: BlockKind) {
        if let Some(previous) = self.blocks.last() {
            // Recovered table rows can extend past the parser's table node.
            lines.start = lines.start.max(previous.lines.end);
        }
        if !lines.is_empty() {
            self.blocks.push(BlockSpan { lines, kind });
        }
    }

    pub(super) fn push_list_item(
        &mut self,
        snapshot: &Snapshot,
        quote_depth: usize,
        first_item: usize,
        item: usize,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<()> {
        if let std::collections::btree_map::Entry::Vacant(entry) = self.list_items.entry(item) {
            let mut start = item;
            while start > first_item + 1 && is_container_blank(snapshot, start - 1, quote_depth) {
                if cancelled() {
                    return None;
                }
                start -= 1;
            }
            entry.insert(start);
        }
        Some(())
    }

    pub(super) fn push_list_prose(&mut self, lines: Range<usize>) {
        self.list_prose.push(lines);
    }

    fn list_prose_at(&self, row: usize) -> Option<&Range<usize>> {
        self.list_prose
            .get(self.list_prose.partition_point(|lines| lines.end <= row))
            .filter(|lines| lines.contains(&row))
    }

    fn at(&self, snapshot: &Snapshot, row: usize, quote_depth: usize, end: usize) -> BlockFlow {
        let blank = |row| is_container_blank(snapshot, row, quote_depth);
        let block_gap = |left, right| RowBoundary::BlockGap {
            left,
            right,
            quote_depth,
        };
        let mut flow = BlockFlow {
            before: self.list_boundary(row, quote_depth, blank),
            ..BlockFlow::default()
        };
        let after = self
            .blocks
            .partition_point(|block| block.lines.start <= row);
        let Some(index) = after.checked_sub(1) else {
            return flow;
        };
        let block = &self.blocks[index];
        let next = self.blocks.get(after);
        if !block.lines.contains(&row) {
            if next.map_or_else(
                || block.kind.allows_separator(),
                |next| has_block_separator(block, next, blank),
            ) && blank(row)
            {
                let extra = next.map_or(0, |next| leading_prose_blank(block, next));
                let Some(offset) = (row - block.lines.end).checked_sub(extra) else {
                    flow.before = RowBoundary::None;
                    flow.paragraph = true;
                    return flow;
                };
                let left = if offset == 1 {
                    block.kind
                } else {
                    BlockKind::Paragraph
                };
                // A closed block owns its margin even when its insertion row
                // immediately follows it. Longer runs use the same separators
                // as they will once the final row contains prose.
                if offset == 0
                    && next.is_none()
                    && row + 1 == end
                    && !matches!(
                        block.kind,
                        BlockKind::Paragraph | BlockKind::List | BlockKind::Quote
                    )
                {
                    flow.before = block_gap(block.kind, BlockKind::Paragraph);
                    return flow;
                }
                // The last empty row is a caret stop even at the end of a quote.
                // If it starts outside a list, give it the same boundary as
                // the flush-left prose that will occupy it.
                if offset == 0
                    && next.is_none()
                    && row + 1 == end
                    && block.kind == BlockKind::List
                    && self.list_prose_at(block.lines.end - 1).is_none()
                    && is_unindented_blank(snapshot, row, quote_depth)
                {
                    // Reserve geometry only; Enter still uses the existing
                    // newline rule while this row has no paragraph content.
                    flow.before = block_gap(BlockKind::List, BlockKind::Paragraph);
                    return flow;
                }
                flow.before =
                    blank_boundary(offset, row + 1 < end, block_gap(left, BlockKind::Paragraph));
                flow.paragraph = matches!(flow.before, RowBoundary::BlockGap { .. });
            } else if next.is_none() && trailing_draft_row(block, blank) == Some(row) {
                flow.before = block_gap(block.kind, BlockKind::Paragraph);
            }
            return flow;
        }

        let at_start = row == block.lines.start
            // The opening fence is visible for a preview or empty block; a
            // nonempty code block puts that same boundary on its first body row.
            || matches!(block.kind, BlockKind::Fence { start, end }
                if end - start > 2 && row == start + 1);
        if at_start && index > 0 {
            let previous = &self.blocks[index - 1];
            let start = block.lines.start;
            let blanks = if has_block_separator(previous, block, blank) {
                start - previous.lines.end - leading_prose_blank(previous, block)
            } else {
                0
            };
            let unclosed = block.kind == BlockKind::UnclosedFence;
            let soft_break = unclosed
                && start == previous.lines.end
                && (previous.kind == BlockKind::Paragraph
                    || (previous.kind == BlockKind::List
                        && self.list_prose_at(start - 1).is_some()));
            // A literal draft opener keeps its paragraph's geometry until
            // there is a closed fence. An editable blank before prose (or a
            // draft opener) already owns the gap.
            let inherits_gap =
                (block.kind.uses_prose_spacing() || unclosed) && !needs_gap_after_blanks(blanks);
            if !soft_break && !inherits_gap {
                let left = if blanks >= 2 {
                    BlockKind::Paragraph
                } else {
                    previous.kind
                };
                flow.before = block_gap(left, block.kind);
            }
        }
        flow.paragraph = block.kind == BlockKind::Paragraph;
        flow.image = block.kind == BlockKind::Image;
        if block.kind == BlockKind::List
            && let Some(prose) = self.list_prose_at(row)
        {
            flow.paragraph = true;
            if row == prose.start {
                flow.before = block_gap(BlockKind::List, BlockKind::Paragraph);
            }
        }
        flow.fence_joined_after = matches!(block.kind, BlockKind::Fence { end, .. } if row + 2 == end)
            && (next.is_some()
                || trailing_draft_row(block, |row| row < end && blank(row)).is_some());
        flow
    }

    fn list_boundary(
        &self,
        row: usize,
        quote_depth: usize,
        blank: impl Fn(usize) -> bool,
    ) -> RowBoundary {
        let Some((&item, &start)) = self.list_items.range(row..).next() else {
            return RowBoundary::None;
        };
        let gap = RowBoundary::ListGap { quote_depth };
        if row < start {
            RowBoundary::None
        } else if row == item {
            if needs_gap_after_blanks(row - start) {
                gap
            } else {
                RowBoundary::None
            }
        } else if blank(row) {
            blank_boundary(row - start, true, gap)
        } else {
            RowBoundary::None
        }
    }
}

// In a confirmed separator run, reserve the separator and pair any empty
// paragraphs with their own separators. A spare blank stays with the preceding
// prose, regardless of the next block's kind.
fn leading_prose_blank(left: &BlockSpan, right: &BlockSpan) -> usize {
    let blanks = right.lines.start - left.lines.end;
    usize::from(left.kind == BlockKind::Paragraph && blanks.is_multiple_of(2))
}

fn separator_offset(offset: usize) -> bool {
    offset.is_multiple_of(2)
}

fn blank_boundary(offset: usize, has_next_row: bool, gap: RowBoundary) -> RowBoundary {
    if !separator_offset(offset) {
        gap
    } else if has_next_row {
        RowBoundary::Separator
    } else {
        RowBoundary::None
    }
}

fn needs_gap_after_blanks(count: usize) -> bool {
    count.checked_sub(1).is_none_or(separator_offset)
}

fn has_block_separator(left: &BlockSpan, right: &BlockSpan, blank: impl Fn(usize) -> bool) -> bool {
    // Don't collapse whitespace next to raw/unrecognized syntax. An unclosed
    // fence is known to render as literal text and does keep its separator.
    left.kind.allows_separator()
        && right.kind.allows_separator()
        && left.lines.end < right.lines.start
        && blank(left.lines.end)
        && blank(right.lines.start - 1)
}

fn trailing_draft_row(left: &BlockSpan, blank: impl Fn(usize) -> bool) -> Option<usize> {
    // At EOF there is nothing to separate from. Keep the insertion row;
    // a closed block can reserve spacing even after a single newline.
    let end = left.lines.end;
    let draft = end
        + usize::from(matches!(
            left.kind,
            BlockKind::Paragraph | BlockKind::Text | BlockKind::List | BlockKind::Quote
        ));
    (blank(end) && (draft == end || blank(draft))).then_some(draft)
}

// The caller already verified this is a blank in the given container.
fn is_unindented_blank(snapshot: &Snapshot, row: usize, quote_depth: usize) -> bool {
    let line = snapshot.rope.line(row);
    if quote_depth == 0 {
        return line.bytes().all(|byte| matches!(byte, b'\r' | b'\n'));
    }
    let line = Cow::from(line);
    let source = line.trim_end_matches(['\r', '\n']);
    let prefix = BlockPrefix::parse(source).in_quote(source, quote_depth);
    prefix.quote_prefix(source).len() == source.len()
}

pub fn is_container_blank(snapshot: &Snapshot, row: usize, quote_depth: usize) -> bool {
    if quote_depth == 0 {
        is_blank_row(snapshot, row)
    } else {
        blank_row_depth(snapshot, row) == Some(quote_depth)
    }
}

/// A bounded source-only check before asking for the enclosing block context.
pub fn blank_row_depth(snapshot: &Snapshot, row: usize) -> Option<usize> {
    let line = snapshot.rope.get_line(row)?;
    if line.len_chars() > ROW_CHARS {
        return None;
    }
    match line.bytes().find(|&byte| !is_blank_byte(byte)) {
        None => Some(0),
        Some(b'>') => {
            let source = Cow::from(line);
            let source = source.trim_end_matches(['\r', '\n']);
            let prefix = BlockPrefix::parse(source);
            if prefix.ends_in_bare_quote(source) {
                Some(prefix.quote_markers.len() + 1)
            } else {
                prefix.blank_quote_depth(source)
            }
        }
        _ => None,
    }
}

pub fn is_blank_row(snapshot: &Snapshot, row: usize) -> bool {
    snapshot
        .rope
        .get_line(row)
        .is_some_and(|line| line.len_chars() <= ROW_CHARS && line.bytes().all(is_blank_byte))
}

pub(super) fn top_level(node: Node<'_>) -> bool {
    std::iter::successors(node.parent(), |node| node.parent())
        .all(|parent| matches!(parent.kind(), "document" | "section"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BlockContext, Scope, block_context_raw, markdown_parser, parse,
        structure::EffectiveStructure,
    };

    #[test]
    fn quoted_blank_rows_have_no_syntax_after_the_quote_prefix() {
        let source = "\t \r\n> \n> > \t\n> - \n> - [ ]\n> 1. \n> # \n>\n> 　 \n";
        let snapshot = Snapshot {
            rope: text::Rope::from_str(source),
            revision: 0,
        };
        let expected = [
            Some(0),
            Some(1),
            Some(2),
            None,
            None,
            None,
            None,
            Some(1),
            None,
            Some(0),
        ];
        for (row, depth) in expected.into_iter().enumerate() {
            assert_eq!(blank_row_depth(&snapshot, row), depth, "row {row}");
        }
        assert_eq!(blank_row_depth(&snapshot, expected.len()), None);
    }

    #[test]
    fn empty_list_items_still_get_each_item_gap_inside_a_quote() {
        let snapshot = Snapshot {
            rope: text::Rope::from_str("> - A\n> - \n> - [ ]\n> - B"),
            revision: 0,
        };
        for (row, context) in crate::local_block_contexts(&snapshot, 0..4, 16)
            .iter()
            .enumerate()
        {
            assert!(!context.block_separator());
            let before = if row == 0 {
                RowBoundary::None
            } else {
                RowBoundary::ListGap { quote_depth: 1 }
            };
            assert_eq!(context.flow.before, before, "row {row}");
        }
    }

    #[test]
    fn a_quote_after_list_content_keeps_only_the_outer_quote_open() {
        let snapshot = Snapshot {
            rope: text::Rope::from_str(
                "> - item\n>   continued\n>   > quote\n>   > body\n> - next",
            ),
            revision: 0,
        };
        let rows = crate::local_block_contexts(&snapshot, 0..5, 16);
        assert_eq!(rows[1].flow.before, RowBoundary::None);
        assert_eq!(
            rows[2].flow.before,
            RowBoundary::BlockGap {
                left: BlockKind::List,
                right: BlockKind::Quote,
                quote_depth: 1,
            }
        );
        assert_eq!(rows[3].flow.before, RowBoundary::None);
        assert_eq!(rows[4].flow.before, RowBoundary::ListGap { quote_depth: 1 });
    }

    #[test]
    fn only_the_first_unindented_continuation_gets_a_gap_in_a_list_paragraph() {
        let snapshot = Snapshot {
            rope: text::Rope::from_str(
                "- Item\n  - Nested\n    Nested continuation\nBody\nMore body\n- > Quote\nLazy quote",
            ),
            revision: 0,
        };
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let structure =
            EffectiveStructure::build(&snapshot, &tree, Scope::Document, &mut || false).unwrap();
        let local = crate::local_block_contexts(&snapshot, 0..7, 16);
        for (row, context) in local.iter().enumerate() {
            let flow = structure.flow_at(&snapshot, row, context.quote_depth);
            assert_eq!(flow, context.flow, "row {row}");
            assert_eq!(flow.paragraph, matches!(row, 3 | 4), "row {row}");
            let before = match row {
                1 | 5 => RowBoundary::ListGap { quote_depth: 0 },
                3 => RowBoundary::BlockGap {
                    left: BlockKind::List,
                    right: BlockKind::Paragraph,
                    quote_depth: 0,
                },
                _ => RowBoundary::None,
            };
            assert_eq!(flow.before, before, "row {row}");
        }
    }

    #[test]
    fn unclosed_fence_keeps_the_separator_before_it_but_not_inside_it() {
        for eol in ["\n", "\r\n"] {
            for marker in ["```", "~~~"] {
                let snapshot = Snapshot {
                    rope: text::Rope::from_str(&format!(
                        "Body{eol}{eol}{marker}{eol}{eol}Literal text"
                    )),
                    revision: 0,
                };
                let tree = parse(&mut markdown_parser(), &snapshot, None);
                let structure =
                    EffectiveStructure::build(&snapshot, &tree, Scope::Document, &mut || false)
                        .unwrap();
                let local = crate::local_block_contexts(&snapshot, 0..5, 16);
                for (row, local) in local.iter().enumerate() {
                    let mut block = block_context_raw(&tree, &snapshot, row).0;
                    structure.apply(&snapshot, row, &mut block);
                    assert_eq!(block.flow, local.flow, "{eol:?}, {marker}, row {row}");
                    assert_eq!(block.block_separator(), row == 1);
                    assert_eq!(local.block_separator(), row == 1);
                    let before = match row {
                        1 => RowBoundary::Separator,
                        2 => RowBoundary::BlockGap {
                            left: BlockKind::Paragraph,
                            right: BlockKind::UnclosedFence,
                            quote_depth: 0,
                        },
                        _ => RowBoundary::None,
                    };
                    assert_eq!(block.flow.before, before);
                }
            }
        }
    }

    #[test]
    fn prose_and_lists_alternate_delimiters_and_editable_empty_rows() {
        for (depth, prefix) in [(0, ""), (1, "> "), (2, "> > ")] {
            for (left, right) in [
                ("Alpha", "Beta"),
                ("Alpha", "- Beta"),
                ("- Alpha", "Beta"),
                ("- Alpha", "- Beta"),
            ] {
                for blanks in 1..=5 {
                    let source = format!(
                        "{prefix}{left}{}{right}",
                        format!("\n{prefix}").repeat(blanks + 1)
                    );
                    let snapshot = Snapshot {
                        rope: text::Rope::from_str(&source),
                        revision: 0,
                    };
                    let tree = parse(&mut markdown_parser(), &snapshot, None);
                    let structure =
                        EffectiveStructure::build(&snapshot, &tree, Scope::Document, &mut || false)
                            .unwrap();
                    let contexts = crate::local_block_contexts(&snapshot, 0..blanks + 2, 16);
                    let context = |row| {
                        let mut block = block_context_raw(&tree, &snapshot, row).0;
                        structure.apply(&snapshot, row, &mut block);
                        block
                    };
                    let spare = left == "Alpha" && blanks.is_multiple_of(2);
                    for (row, local) in contexts.iter().enumerate().skip(1).take(blanks) {
                        let block = context(row);
                        let leading = spare && row == 1;
                        let editable = leading || (row - usize::from(spare)).is_multiple_of(2);
                        assert_eq!(block.flow, local.flow, "{source:?}, row {row}");
                        assert_eq!(block.quote_depth, depth, "{source:?}, row {row}");
                        assert_eq!(block.block_separator(), !editable, "{source:?}, row {row}");
                        assert_eq!(
                            block.flow.before,
                            if leading {
                                RowBoundary::None
                            } else if !editable {
                                RowBoundary::Separator
                            } else if left.starts_with('-') && right.starts_with('-') {
                                RowBoundary::ListGap { quote_depth: depth }
                            } else {
                                RowBoundary::BlockGap {
                                    left: if row == 2 && left.starts_with('-') {
                                        BlockKind::List
                                    } else {
                                        BlockKind::Paragraph
                                    },
                                    right: BlockKind::Paragraph,
                                    quote_depth: depth,
                                }
                            },
                            "{source:?}, row {row}"
                        );
                    }
                    let last = context(blanks + 1).flow;
                    assert_eq!(
                        matches!(
                            last.before,
                            RowBoundary::BlockGap { .. } | RowBoundary::ListGap { .. }
                        ),
                        spare || !blanks.is_multiple_of(2),
                        "{source:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn trailing_blanks_after_closed_blocks_match_the_boundaries_before_prose() {
        for block in [
            "# Heading",
            "Heading\n===",
            "```text\ncode\n```",
            "***",
            "| A | B |\n| --- | --- |\n| c | d |",
            "$$\nx+y\n$$",
            "![alt](missing.png)",
        ] {
            for eol in ["\n", "\r\n"] {
                for newlines in 1..=6 {
                    let source = format!("{block}{}", "\n".repeat(newlines)).replace('\n', eol);
                    let contexts = |source: &str| {
                        let snapshot = Snapshot {
                            rope: text::Rope::from_str(source),
                            revision: 0,
                        };
                        let tree = parse(&mut markdown_parser(), &snapshot, None);
                        let structure = EffectiveStructure::build(
                            &snapshot,
                            &tree,
                            Scope::Document,
                            &mut || false,
                        )
                        .unwrap();
                        let local = crate::local_block_contexts(
                            &snapshot,
                            0..snapshot.rope.len_lines(),
                            32,
                        );
                        for (row, context) in local.iter().enumerate() {
                            assert_eq!(
                                structure.flow_at(&snapshot, row, context.quote_depth),
                                context.flow,
                                "{source:?}, row {row}",
                            );
                        }
                        local
                    };
                    let empty = contexts(&source);
                    let typed = contexts(&format!("{source}Body"));
                    for row in block.lines().count()..empty.len() {
                        assert_eq!(
                            empty[row].flow.before, typed[row].flow.before,
                            "{source:?}, row {row}",
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_window_after_a_long_fence_retains_its_boundary_and_source_rows() {
        let closing = 2201;
        let end = closing + 1;
        let source = format!(
            "```text\n{}```\n\n# Next\nBody\n",
            "code\n".repeat(closing - 1)
        );
        let snapshot = Snapshot {
            rope: text::Rope::from_str(&source),
            revision: 0,
        };
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let structure =
            EffectiveStructure::build(&snapshot, &tree, Scope::Document, &mut || false).unwrap();
        let mut known = block_context_raw(&tree, &snapshot, closing - 1).0;
        structure.apply(&snapshot, closing - 1, &mut known);
        assert!(known.flow.fence_joined_after);
        let rows = end..end + 3;
        let local = crate::local_block_contexts_with_fences(
            &snapshot,
            rows.clone(),
            16,
            [&known].into_iter(),
        );
        let expected = [
            RowBoundary::Separator,
            RowBoundary::BlockGap {
                left: BlockKind::Fence { start: 0, end },
                right: BlockKind::Heading,
                quote_depth: 0,
            },
            RowBoundary::BlockGap {
                left: BlockKind::Heading,
                right: BlockKind::Paragraph,
                quote_depth: 0,
            },
        ];
        for ((row, expected), local) in rows.zip(expected).zip(local) {
            let mut context = BlockContext::default();
            structure.apply(&snapshot, row, &mut context);
            assert_eq!(context.block_separator(), row == end);
            assert_eq!(context.flow.before, expected);
            assert_eq!(local.flow, context.flow);
        }
    }
}
