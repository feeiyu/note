//! Per-version editor semantics shared by display rows and the document outline.
use super::*;
use block_flow::{BlockFlowIndex, QuoteListItem, is_container_blank};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Document,
    Local,
}

pub(super) struct EffectiveStructure {
    key: (u64, usize, Scope),
    pub(super) normalized: Option<(Snapshot, Tree)>,
    pub(super) outline: Arc<Vec<Heading>>,
    pub(super) definitions: Arc<Definitions>,
    blocks: BlockIndex,
    item_bodies: ItemBodies,
}

/// Rows that share a rendered item's text column. Use the same explicit
/// prefixes as projection: e.g. `12) ` may be shown as a marker even when it
/// doesn't interrupt a CommonMark paragraph. No lookbehind during painting.
#[derive(Default)]
struct ItemBodies(Vec<(Range<usize>, usize, usize)>);

struct ItemLevel {
    row: usize,
    quotes: usize,
    body_indent: usize,
    depth: usize,
}

impl ItemBodies {
    /// Return the owning row, or None for a separator or another kind of block.
    fn observe(
        &mut self,
        ancestors: &mut Vec<ItemLevel>,
        row: usize,
        text: &str,
        prefix: &BlockPrefix,
        marker: Option<&blocks::ListItemPrefix<'_>>,
    ) -> Option<usize> {
        let quotes = prefix.quote_markers.len();
        let parent = ancestors
            .iter()
            .rposition(|level| level.quotes == quotes && level.body_indent <= prefix.indent);
        let item = if let Some(marker) = marker {
            ancestors.truncate(parent.map_or(0, |i| i + 1));
            let depth = ancestors.last().map_or(0, |level| level.depth)
                + 1
                + prefix.clone().nested_lists(text).len();
            ancestors.push(ItemLevel {
                row,
                quotes,
                body_indent: prefix.indent + marker.marker_columns(),
                depth,
            });
            row
        } else {
            let Some(i) = parent else {
                if ancestors.last().is_some_and(|level| quotes <= level.quotes)
                    && prefix.blank_quote_depth(text).is_none()
                {
                    ancestors.clear();
                }
                return None;
            };
            ancestors.truncate(i + 1);
            if prefix.heading.is_some()
                || (text[prefix.content_start..].starts_with(['`', '~'])
                    && FenceMarker::parse(text).is_some())
            {
                return None;
            }
            ancestors[i].row
        };
        self.push(row, item, ancestors.last().unwrap().depth);
        Some(item)
    }

    fn at(&self, row: usize) -> Option<(usize, usize)> {
        let (rows, item, depth) = self
            .0
            .get(self.0.partition_point(|(rows, _, _)| rows.end <= row))?;
        rows.contains(&row).then_some((*item, *depth))
    }

    fn push(&mut self, row: usize, item: usize, depth: usize) {
        if let Some((rows, owner, _)) = self.0.last_mut()
            && *owner == item
            && rows.end == row
        {
            rows.end += 1;
        } else {
            self.0.push((row..row + 1, item, depth));
        }
    }
}

#[derive(Default)]
struct BlockIndex {
    tables: std::collections::BTreeMap<usize, TableInfo>,
    ordered_list_digits: std::collections::HashMap<usize, usize>,
    display_math: DisplayMathIndex,
    flow: BlockFlowIndex,
}

impl EffectiveStructure {
    pub(super) fn build(
        snapshot: &Snapshot,
        tree: &Tree,
        scope: Scope,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<Self> {
        let mut source = None;
        let mut math_rows = Vec::new();
        let mut image_rows = Vec::new();
        let definitions = Arc::new(Definitions::from_rope(&snapshot.rope));
        let mut item_bodies = ItemBodies::default();
        let mut items = Vec::new();
        for (row, line) in snapshot.rope.lines().enumerate() {
            if cancelled() {
                return None;
            }
            let line_chars = line.len_chars();
            let line = line.to_string();
            let text = line.trim_end_matches(['\r', '\n']);
            if DisplayMath::possible_on_line(text) {
                math_rows.push(row);
            }
            if line_chars <= ROW_CHARS && ImageEmbed::with_definitions(text, &definitions).is_some()
            {
                image_rows.push(row);
            }
            let prefix = BlockPrefix::parse(text);
            let marker = prefix.list_item(text);
            let owner = item_bodies.observe(&mut items, row, text, &prefix, marker.as_ref());
            // The grammar counts extra spaces after a marker as required
            // indentation for child blocks. Note treats them as editable text:
            // keep them in the buffer, but not in the structural parse.
            let padding = marker
                .as_ref()
                .map(blocks::ListItemPrefix::body_padding)
                .filter(|range| {
                    !range.is_empty() && !block_context_raw(tree, snapshot, row).0.in_fence
                });
            let empty_item =
                marker.is_some_and(|item| text[item.content_start..].trim().is_empty());
            // A draft body must occupy the same column and row when empty as
            // after the first keystroke, even between siblings or at EOF.
            let empty_continuation = owner.is_some_and(|item| {
                item != row
                    && prefix.blank_quote_depth(text).is_some()
                    && !block_context_raw(tree, snapshot, item).0.in_fence
                    && !block_context_raw(tree, snapshot, row).0.in_fence
                    // A blank that drops a quote marker ends the quote. Adding
                    // text here would turn it into a lazy continuation instead.
                    && block_context_raw(tree, snapshot, row - 1).0.quote_depth
                        <= prefix.quote_markers.len()
            });
            let unterminated = row + 1 == snapshot.rope.len_lines()
                && !text.is_empty()
                && !line.ends_with(['\r', '\n']);
            if (padding.is_some() || empty_item || empty_continuation || unterminated)
                && source.is_none()
            {
                source = Some(
                    snapshot
                        .rope
                        .slice(..snapshot.rope.line_to_char(row))
                        .to_string(),
                );
            }
            if let Some(source) = &mut source {
                if let Some(padding) = padding {
                    source.push_str(&text[..padding.start]);
                    source.push_str(&text[padding.end..]);
                } else {
                    source.push_str(text);
                }
                if empty_item || empty_continuation {
                    source.push('x');
                }
                source.push('\n');
            }
        }
        let normalized = if let Some(source) = source {
            let probe = Snapshot {
                rope: text::Rope::from_str(&source),
                revision: snapshot.revision,
            };
            let tree = parse_markdown(&mut markdown_parser(), &probe, None, cancelled)?;
            Some((probe, tree))
        } else {
            None
        };
        let (outline_source, outline_tree) = normalized
            .as_ref()
            .map_or((snapshot, tree), |(source, tree)| (source, tree));
        if cancelled() {
            return None;
        }
        let outline = Arc::new(collect_outline_with_definitions(
            outline_tree,
            outline_source,
            &definitions,
        ));
        if cancelled() {
            return None;
        }
        let blocks = BlockIndex::build(
            snapshot,
            outline_source,
            outline_tree,
            scope,
            &item_bodies,
            &math_rows,
            &image_rows,
            cancelled,
        )?;
        Some(Self {
            key: (snapshot.revision, tree.root_node().id(), scope),
            normalized,
            outline,
            definitions,
            blocks,
            item_bodies,
        })
    }

    pub(super) fn apply(&self, snapshot: &Snapshot, row: usize, block: &mut BlockContext) {
        self.apply_block_context(row, block);
        block.flow = self.flow_at(snapshot, row, block.quote_depth);
    }

    pub(super) fn flow_at(&self, snapshot: &Snapshot, row: usize, quote_depth: usize) -> BlockFlow {
        self.blocks.flow.at(snapshot, row, quote_depth)
    }

    pub(super) fn restore_flow_window(
        &mut self,
        start: usize,
        fences: impl IntoIterator<Item = Range<usize>>,
    ) {
        self.blocks.flow.restore_window(start, fences);
    }

    pub(super) fn apply_block_context(&self, row: usize, block: &mut BlockContext) {
        if let Some((source, tree)) = &self.normalized {
            // Synthetic byte offsets never escape: only row-based semantic
            // fields are copied. Code highlighting and source mapping stay raw.
            let effective = block_context_raw(tree, source, row).0;
            // On a prefix-only final row the raw content position is EOF,
            // outside the quote. The normalized newline keeps it inside.
            block.quote_depth = effective.quote_depth;
            block.alert = effective.alert;
            // Body padding can push a quote and its trailing separator out
            // of the raw list, making both look like indented code.
            if block.indented_code && !effective.in_fence {
                block.indented_code = false;
                block.in_fence = false;
                block.closed_fence = false;
            }
            block.list_depth = effective.list_depth;
            block.heading = effective.heading;
            block.heading_underline = effective.heading_underline;
            block.setext_underline_row = effective.setext_underline_row;
        }
        block.definitions = self.definitions.clone();
        block.footnote_definition = self.definitions.footnote_rows.get(&row).cloned();
        if !block.in_fence {
            block.table = self
                .blocks
                .tables
                .range(..=row)
                .next_back()
                .map(|(_, table)| table)
                .filter(|table| table.lines.contains(&row))
                .cloned();
        }
        let item = self
            .item_bodies
            .at(row)
            .filter(|_| !block.in_fence && block.table.is_none());
        block.list_item = item.map(|(row, _)| row);
        if let Some((_, depth)) = item {
            // Body padding is visible text, not a wider nesting requirement.
            block.list_depth = depth;
        }
        block.ordered_list_digits = self
            .blocks
            .ordered_list_digits
            .get(&block.list_item.unwrap_or(row))
            .copied()
            .unwrap_or(0);
    }

    pub(super) fn formulae(&self) -> &DisplayMathIndex {
        &self.blocks.display_math
    }

    pub(super) fn literal_context(&self, snapshot: &Snapshot, row: usize) -> BlockContext {
        // The viewport's first row may be literal while links and footnotes
        // elsewhere in the same viewport still need the document definitions.
        BlockContext {
            flow: self.flow_at(snapshot, row, 0),
            definitions: self.definitions.clone(),
            ..BlockContext::default()
        }
    }
}

impl BlockIndex {
    // Index geometry that depends on non-visible rows once per document version.
    // Cancellation keeps superseded documents interruptible.
    #[allow(clippy::too_many_arguments)]
    fn build(
        source: &Snapshot,
        flow_source: &Snapshot,
        tree: &Tree,
        scope: Scope,
        item_bodies: &ItemBodies,
        math_rows: &[usize],
        image_rows: &[usize],
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<Self> {
        let mut index = Self::default();
        let mut cursor = tree.walk();
        // Use the parser's containers, but only index quote levels that
        // the editor renders (each marker has a following space).
        let mut quotes: Vec<(usize, Option<usize>)> = Vec::new();
        loop {
            if cancelled() {
                return None;
            }
            let node = cursor.node();
            let kind = node.kind();
            let quote_depth = quotes.last().map_or(Some(0), |(_, depth)| *depth);
            let container = matches!(
                kind,
                "document" | "section" | "block_quote" | "list" | "list_item"
            );
            if kind == "list" {
                index.index_list(flow_source, node, quote_depth, cancelled)?;
            } else if kind == "pipe_table" {
                // Unlike structural edits, read-only layout need not cap table length.
                let start = node.start_position().row;
                let mut end = start;
                while end < source.rope.len_lines() {
                    if cancelled() {
                        return None;
                    }
                    if table_line(source, end).is_none_or(|line| table_cells(&line).is_none()) {
                        break;
                    }
                    end += 1;
                }
                if let Some(table) = TableInfo::from_lines(source, start..end) {
                    index.tables.insert(start, table);
                }
            }

            // Heading sections group blocks without introducing a Markdown
            // container; their children still belong to the enclosing quote.
            let parent = std::iter::successors(node.parent(), |node| node.parent())
                .find(|node| node.kind() != "section");
            let parent_kind = parent.map(|node| node.kind());
            if let Some(depth) = quote_depth
                && node.is_named()
                && !matches!(
                    kind,
                    "document" | "section" | "block_quote_marker" | "block_continuation"
                )
                && matches!(parent_kind, Some("document" | "block_quote"))
            {
                let lines = block_lines(source, node, depth);
                if depth == 0 && kind == "html_block" {
                    // CommonMark groups adjacent <img> tags and following
                    // Markdown until a blank line. Only split a leading run of
                    // complete image lines, never descend into raw containers.
                    let mut start = lines.start;
                    let first = image_rows.partition_point(|&row| row < start);
                    for &row in &image_rows[first..] {
                        if row != start || row >= lines.end {
                            break;
                        }
                        index.flow.rows_mut(0).push(row..row + 1, BlockKind::Image);
                        start += 1;
                    }
                    index
                        .flow
                        .rows_mut(0)
                        .push(start..lines.end, BlockKind::Text);
                } else if kind == "paragraph" {
                    if depth == 0 {
                        index.index_paragraph(source, lines, scope, math_rows, image_rows);
                    } else {
                        index.flow.rows_mut(depth).push(lines, BlockKind::Paragraph);
                    }
                } else if kind == "minus_metadata"
                    && crate::front_matter::Properties::block_lines(source) == Some(lines.clone())
                {
                    // The properties card is one rendered block. Its separator
                    // must not also be laid out as a full editable blank row.
                    index
                        .flow
                        .rows_mut(depth)
                        .push(lines, BlockKind::Properties);
                } else {
                    index.index_outer_block(flow_source, tree, node, lines, depth, cancelled)?;
                }
            } else if kind == "paragraph"
                && parent_kind == Some("list_item")
                && let Some(depth) = quote_depth
            {
                index.index_list_prose(source, node, depth, cancelled)?;
            }
            if container && cursor.goto_first_child() {
                if kind == "block_quote" {
                    let depth = quote_depth.and_then(|parent| {
                        let start = node.start_position();
                        let source_line = line_window(source, start.row, 0);
                        let depth =
                            BlockPrefix::parse(&source_line).quote_depth_at(start.column)?;
                        (depth == parent + 1).then_some(depth)
                    });
                    if let Some(depth) = depth {
                        let lines = block_lines(source, node, depth - 1);
                        let item = parent
                            .filter(|node| node.kind() == "list_item")
                            .map(|node| node.start_position().row)
                            .filter(|&row| row < lines.start);
                        let follows_list_content = item.is_some()
                            && !is_container_blank(source, lines.start - 1, depth - 1);
                        let anchor = item.filter(|_| depth == 1).and_then(|row| {
                            let (_, depth) = item_bodies.at(row)?;
                            Some(QuoteListItem {
                                row,
                                depth,
                                ordered_list_digits: index
                                    .ordered_list_digits
                                    .get(&row)
                                    .copied()
                                    .unwrap_or(0),
                            })
                        });
                        index
                            .flow
                            .open_quote(depth, lines, anchor, follows_list_content);
                    }
                    quotes.push((node.id(), depth));
                }
                continue;
            }
            loop {
                if quotes
                    .last()
                    .is_some_and(|&(id, _)| id == cursor.node().id())
                {
                    quotes.pop();
                }
                if cursor.goto_next_sibling() {
                    break;
                }
                if !cursor.goto_parent() {
                    return Some(index);
                }
            }
        }
    }

    fn index_paragraph(
        &mut self,
        source: &Snapshot,
        lines: Range<usize>,
        scope: Scope,
        math_rows: &[usize],
        image_rows: &[usize],
    ) {
        let mut media = Vec::new();
        let first = math_rows.partition_point(|&row| row < lines.start);
        if math_rows.get(first).is_some_and(|row| lines.contains(row)) {
            for math in DisplayMath::in_paragraph(source, lines.clone()) {
                media.push((math.lines.clone(), BlockKind::Formula));
                if scope == Scope::Document {
                    self.display_math.insert(math);
                }
            }
        }
        let first = image_rows.partition_point(|&row| row < lines.start);
        for &row in image_rows[first..]
            .iter()
            .take_while(|&&row| row < lines.end)
        {
            media.push((row..row + 1, BlockKind::Image));
        }
        media.sort_unstable_by_key(|(lines, _)| lines.start);
        let mut start = lines.start;
        for (media_lines, kind) in media {
            if media_lines.start < start {
                continue;
            }
            self.flow
                .rows_mut(0)
                .push(start..media_lines.start, BlockKind::Paragraph);
            start = media_lines.end;
            self.flow.rows_mut(0).push(media_lines, kind);
        }
        self.flow
            .rows_mut(0)
            .push(start..lines.end, BlockKind::Paragraph);
    }

    fn index_outer_block(
        &mut self,
        snapshot: &Snapshot,
        tree: &Tree,
        node: tree_sitter::Node<'_>,
        mut lines: Range<usize>,
        depth: usize,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<()> {
        let flow = self.flow.rows_mut(depth);
        let kind = match node.kind() {
            "atx_heading" => BlockKind::Heading,
            "setext_heading" => {
                setext_underline(node).map_or(BlockKind::Heading, |underline| BlockKind::Setext {
                    underline: underline.start_position().row,
                })
            }
            "list" => BlockKind::List,
            "block_quote" => BlockKind::Quote,
            "thematic_break" => BlockKind::Rule,
            "indented_code_block" => BlockKind::Code,
            "pipe_table" if self.tables.contains_key(&lines.start) => {
                let table = &self.tables[&lines.start];
                flow.push(table.lines.clone(), BlockKind::Table);
                // Note renders a pipe-less lazy table row as prose.
                flow.push(table.lines.end..lines.end, BlockKind::Paragraph);
                return Some(());
            }
            "fenced_code_block" => {
                let block = block_context_raw(tree, snapshot, lines.start).0;
                if let Some(fence) = block.fence_lines.filter(|_| block.closed_fence) {
                    lines = fence;
                    BlockKind::Fence {
                        start: lines.start,
                        end: lines.end,
                    }
                } else {
                    BlockKind::UnclosedFence
                }
            }
            _ => BlockKind::Text,
        };
        // Trim only trailing blanks: interior list and code rows are not gaps.
        while matches!(kind, BlockKind::List | BlockKind::Code)
            && !lines.is_empty()
            && is_container_blank(snapshot, lines.end - 1, depth)
        {
            if cancelled() {
                return None;
            }
            lines.end -= 1;
        }
        flow.push(lines, kind);
        Some(())
    }

    fn index_list_prose(
        &mut self,
        source: &Snapshot,
        paragraph: tree_sitter::Node<'_>,
        depth: usize,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<()> {
        let Some(inline) = paragraph
            .named_child(0)
            .filter(|node| node.kind() == "inline")
        else {
            return Some(());
        };
        let start = inline.start_position().row + 1;
        let end = inline.end_position();
        let end = (end.row + usize::from(end.column > 0)).min(source.rope.len_lines());
        for row in start..end {
            if cancelled() {
                return None;
            }
            if depth == 0
                && source
                    .rope
                    .line(row)
                    .bytes()
                    .next()
                    .is_none_or(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'>'))
            {
                continue;
            }
            // CommonMark allows a paragraph to continue a list item without
            // indent. Note paints such text as body; index its first line as
            // a visual boundary without changing the parsed list or source.
            let line = line_window(source, row, 0);
            let prefix = BlockPrefix::parse(&line);
            let body = &line[prefix.quote_prefix(&line).len()..];
            if prefix.quote_markers.len() <= depth
                && prefix.list.is_none()
                && body
                    .as_bytes()
                    .first()
                    .is_some_and(|b| !matches!(b, b' ' | b'\t' | b'>'))
            {
                self.flow.rows_mut(depth).push_list_prose(row..end);
                break;
            }
        }
        Some(())
    }

    fn index_list(
        &mut self,
        source: &Snapshot,
        list: tree_sitter::Node<'_>,
        quote_depth: Option<usize>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<()> {
        let mut cursor = list.walk();
        let mut rows = Vec::new();
        let mut digits = 0;
        let first_row = std::iter::successors(Some(list), |node| node.parent())
            .take_while(|node| node.kind() != "block_quote")
            .filter(|node| node.kind() == "list")
            .last()
            .unwrap()
            .start_position()
            .row;
        for item in list.named_children(&mut cursor) {
            if cancelled() {
                return None;
            }
            if item.kind() != "list_item" {
                continue;
            }
            let row = item.start_position().row;
            // A separate marked row, including a nested item, follows
            // content in this list. Chained markers on one row add only once.
            if row > first_row
                && let Some(depth) = quote_depth
            {
                self.flow
                    .rows_mut(depth)
                    .push_list_item(source, depth, first_row, row, cancelled)?;
            }
            let Some(marker) = item.named_child(0).filter(|marker| {
                matches!(marker.kind(), "list_marker_dot" | "list_marker_parenthesis")
            }) else {
                continue;
            };
            let start = marker.start_position();
            let number = source
                .rope
                .line(start.row)
                .byte_slice(start.column..)
                .bytes()
                .take_while(u8::is_ascii_digit)
                .skip_while(|&digit| digit == b'0')
                .count()
                .max(1);
            rows.push(start.row);
            digits = digits.max(number);
        }
        if rows.len() == 1 {
            digits = 0;
        }
        for row in rows {
            // Chained items on one line paint only the outer marker separately.
            // Visit parents first so a nested marker cannot override it.
            self.ordered_list_digits.entry(row).or_insert(digits);
        }
        Some(())
    }
}

pub(super) fn block_lines(
    snapshot: &Snapshot,
    node: tree_sitter::Node<'_>,
    quote_depth: usize,
) -> Range<usize> {
    let end = node.end_position();
    // A block can end after the next row's indentation and enclosing quote
    // markers. It owns that row only if it reaches some content beyond them.
    let has_content = end.column > 0
        && snapshot.rope.get_line(end.row).is_some_and(|line| {
            let quote_end = if quote_depth == 0 {
                0
            } else {
                let source = line_window(snapshot, end.row, 0);
                BlockPrefix::parse(&source)
                    .in_quote(&source, quote_depth)
                    .quote_markers
                    .iter()
                    .take(quote_depth)
                    .next_back()
                    .map_or(0, |marker| marker.end)
            };
            line.bytes()
                .take(end.column)
                .skip(quote_end)
                .any(|byte| !blocks::is_blank_byte(byte))
        });
    node.start_position().row..(end.row + usize::from(has_content)).min(snapshot.rope.len_lines())
}

impl Highlighter {
    pub(super) fn structure(
        &mut self,
        snapshot: &Snapshot,
        tree: &Tree,
        scope: Scope,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<Arc<EffectiveStructure>> {
        let key = (snapshot.revision, tree.root_node().id(), scope);
        if self
            .structure
            .as_ref()
            .is_none_or(|structure| structure.key != key)
        {
            self.structure = Some(Arc::new(EffectiveStructure::build(
                snapshot, tree, scope, cancelled,
            )?));
        }
        self.structure.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(source: &str) -> Snapshot {
        text::Buffer::new(text::Rope::from_str(source)).snapshot()
    }

    #[test]
    fn ordered_marker_width_uses_only_siblings_in_the_full_document() {
        let s = snapshot(
            "9. outer\n   1) inner\n   100) inner\n10. outer\n\n\
             > 2. quoted\n> 3. quoted\n\n\
             0001. new list\n02. sibling\n\n\
             99) empty follows\n100) ",
        );
        let tree = parse(&mut markdown_parser(), &s, None);
        let structure =
            EffectiveStructure::build(&s, &tree, Scope::Document, &mut || false).unwrap();
        for (row, digits) in [
            (0, 2),
            (1, 3),
            (2, 3),
            (3, 2),
            (4, 0),
            (5, 1),
            (6, 1),
            (8, 1),
            (9, 1),
            (11, 3),
            (12, 3),
        ] {
            let mut context = BlockContext::default();
            structure.apply(&s, row, &mut context);
            assert_eq!(context.ordered_list_digits, digits, "row {row}");
        }
    }

    #[test]
    fn effective_outline_and_display_agree() {
        for (source, headings) in [
            ("hello\n=", vec![(0, 1)]),
            ("hello\n=\n", vec![(0, 1)]),
            ("- hello\n  - \n", vec![]),
            ("- hello\n  - child\n  - ", vec![]),
            ("# first\n\nhello\n=", vec![(0, 1), (2, 1)]),
        ] {
            let s = snapshot(source);
            let tree = parse(&mut markdown_parser(), &s, None);
            let mut highlighter = Highlighter::new();
            let effective = highlighter
                .structure(&s, &tree, Scope::Document, &mut || false)
                .unwrap();
            assert_eq!(
                effective
                    .outline
                    .iter()
                    .map(|h| (h.line, h.level))
                    .collect::<Vec<_>>(),
                headings
            );
            let rows = render_rows(
                &tree,
                &s,
                &Viewport::new(0..s.rope.len_lines(), 0),
                &mut highlighter,
            );
            for heading in effective.outline.iter() {
                let projection = Projection::for_editor(
                    &line_window(&s, heading.line, 0),
                    rows[heading.line].code,
                    &rows[heading.line].block,
                    false,
                );
                assert_eq!(projection.heading, heading.level as u8);
            }
            if source == "# first\n\nhello\n=" {
                let selected = expanded_selection(&tree, &effective.outline, &s, 9..9);
                assert_eq!(selected, 9..s.rope.len_chars());
            }
        }
    }

    #[test]
    fn cache_includes_negative_results_and_cancellation_never_publishes_partial_state() {
        for source in ["plain\n", "- hello\n  - ", "hello\n="] {
            let mut buffer = text::Buffer::new(text::Rope::from_str(source));
            let s = buffer.snapshot();
            let tree = parse(&mut markdown_parser(), &s, None);
            let mut highlighter = Highlighter::new();
            let first = highlighter
                .structure(&s, &tree, Scope::Document, &mut || false)
                .unwrap();
            let cached = highlighter
                .structure(&s, &tree, Scope::Document, &mut || {
                    panic!("same version must not rebuild")
                })
                .unwrap();
            assert!(Arc::ptr_eq(&first, &cached));
            buffer.replace(0..0, "new\n");
            let after = buffer.snapshot();
            let next = parse(&mut markdown_parser(), &after, None);
            assert!(
                highlighter
                    .structure(&after, &next, Scope::Document, &mut || true)
                    .is_none()
            );
            assert!(Arc::ptr_eq(highlighter.structure.as_ref().unwrap(), &first));
            let rebuilt = highlighter
                .structure(&after, &next, Scope::Document, &mut || false)
                .unwrap();
            assert!(!Arc::ptr_eq(&first, &rebuilt));
        }
        let s = snapshot(&"- \n".repeat(10_000));
        let tree = parse(&mut markdown_parser(), &s, None);
        let mut polls = 0;
        assert!(
            EffectiveStructure::build(&s, &tree, Scope::Document, &mut || {
                polls += 1;
                polls == 32
            })
            .is_none()
        );
        assert_eq!(polls, 32);
    }

    #[test]
    #[ignore = "manual large-document viewport benchmark"]
    fn benchmark_cached_viewports() {
        for source in [
            "paragraph\n".repeat(50_000),
            "- item\n".repeat(50_000) + "- ",
        ] {
            let s = snapshot(&source);
            let tree = parse(&mut markdown_parser(), &s, None);
            let mut highlighter = Highlighter::new();
            let started = Instant::now();
            let effective = highlighter
                .structure(&s, &tree, Scope::Document, &mut || false)
                .unwrap();
            let build = started.elapsed();
            let started = Instant::now();
            for row in (0..10_000).step_by(100) {
                render_rows(
                    &tree,
                    &s,
                    &Viewport::new(row..row + 30, 0),
                    &mut highlighter,
                );
                assert!(Arc::ptr_eq(
                    &effective,
                    highlighter.structure.as_ref().unwrap()
                ));
            }
            eprintln!(
                "bytes={} structure={build:?}, 100 cached viewports={:?}",
                source.len(),
                started.elapsed()
            );
        }
    }

    #[test]
    #[ignore = "stage profile: set NOTE_BENCH_FIXTURE to a generated Markdown file"]
    fn benchmark_document_stages() {
        let path = std::env::var_os("NOTE_BENCH_FIXTURE").expect("fixture path");
        let started = Instant::now();
        let snapshot = text::Buffer::open(std::path::Path::new(&path))
            .unwrap()
            .snapshot();
        let open = started.elapsed();
        let started = Instant::now();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let parse_time = started.elapsed();
        let memory = || {
            std::fs::read_to_string("/proc/self/status")
                .unwrap_or_default()
                .lines()
                .filter(|l| l.starts_with("VmRSS:") || l.starts_with("VmHWM:"))
                .collect::<Vec<_>>()
                .join("; ")
        };
        eprintln!(
            "bytes={} open={open:?} parse={parse_time:?} {}",
            snapshot.rope.len_bytes(),
            memory()
        );
        let started = Instant::now();
        let structure =
            EffectiveStructure::build(&snapshot, &tree, Scope::Document, &mut || false).unwrap();
        eprintln!(
            "structure={:?} tables={} normalized={} {}",
            started.elapsed(),
            structure.blocks.tables.len(),
            structure.normalized.is_some(),
            memory()
        );
        let mut counts = std::collections::BTreeMap::new();
        let mut cursor = tree.walk();
        loop {
            *counts.entry(cursor.node().kind()).or_insert(0usize) += 1;
            if cursor.goto_first_child() {
                continue;
            }
            loop {
                if cursor.goto_next_sibling() {
                    break;
                }
                if !cursor.goto_parent() {
                    eprintln!("node_counts={counts:?}");
                    return;
                }
            }
        }
    }
}
