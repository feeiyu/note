//! Apply the active theme to semantic block boundaries, not to text lines.
use super::*;
use language::{BlockContext, BlockKind, RowBoundary};
use theme::BlockMargin;

#[derive(Default)]
pub struct RowSpacing {
    pub leading: Pixels,
    pub list_item: Pixels,
    pub joined_before: bool,
    pub fence_joined_after: bool,
}

impl Editor {
    pub(super) fn uses_block_spacing(&self) -> bool {
        !self.source_mode && self.is_markdown()
    }

    /// The editor's one visibility rule, independent of how a caller
    /// obtained the row's block context.
    pub(super) fn hides_block_separator(&self, row: usize, context: &BlockContext) -> bool {
        context.block_separator()
            && self.uses_block_spacing()
            && self.editing_formula_at(row).is_none()
            && !self.editing_properties_at(row)
    }

    pub(super) fn cached_separator(&self, snapshot: &text::Snapshot, row: usize) -> Option<bool> {
        let rich = self.display_analysis(snapshot)?.row(row)?;
        (!rich.block.unverified).then(|| self.hides_block_separator(row, &rich.block))
    }

    pub(super) fn hidden_block_separator(&self, snapshot: &text::Snapshot, row: usize) -> bool {
        self.uses_block_spacing()
            && self.cached_separator(snapshot, row).unwrap_or_else(|| {
                language::blank_row_depth(snapshot, row).is_some()
                    && self.hides_block_separator(row, &self.edit_block_context(snapshot, row))
            })
    }

    pub(super) fn skip_block_separators(&self, mut position: usize, forward: bool) -> usize {
        if !self.uses_block_spacing() {
            return position;
        }
        let snapshot = self.buffer.snapshot();
        let rope = &snapshot.rope;
        loop {
            let row = rope.char_to_line(position);
            if !self.hidden_block_separator(&snapshot, row) {
                return position;
            }
            position = if forward {
                rope.line_to_char(row + 1)
            } else {
                self.line_end(row - 1)
            };
        }
    }

    /// None means a hidden separator. Layout only consumes cached contexts.
    pub(super) fn block_spacing(
        &self,
        snapshot: &text::Snapshot,
        row: usize,
        column: usize,
        active_setext: Option<usize>,
        cx: &App,
    ) -> Option<RowSpacing> {
        if !self.uses_block_spacing() {
            return Some(RowSpacing::default());
        }
        let Some(analysis) = self.display_analysis(snapshot) else {
            return Some(RowSpacing::default());
        };
        let Some(context) = analysis.row(row).map(|r| &r.block) else {
            return Some(RowSpacing::default());
        };
        if self.hides_block_separator(row, context) {
            return None;
        }
        Some(RowSpacing::resolve(
            context,
            row,
            column,
            active_setext,
            &self.typography.document,
            |start| analysis.row(start).map(|r| r.block.flow.before),
            |range| ::mermaid::Diagram::is_preview(snapshot, range),
            cx,
        ))
    }
}

impl RowSpacing {
    #[allow(clippy::too_many_arguments)]
    pub fn resolve(
        context: &BlockContext,
        row: usize,
        column: usize,
        active_setext: Option<usize>,
        style: &theme::DocumentStyle,
        boundary: impl FnOnce(usize) -> Option<RowBoundary>,
        diagram: impl Fn(Range<usize>) -> bool,
        cx: &App,
    ) -> Self {
        let flow = context.flow;
        let mut spacing = RowSpacing {
            fence_joined_after: flow.fence_joined_after,
            ..RowSpacing::default()
        };
        if column == 0 {
            // A nonempty code block hides its opener. Carry along the gap
            // before a list item that starts with that opener.
            let mut before = flow.before;
            if before == RowBoundary::None
                && context.closed_fence
                && let Some(lines) = &context.fence_lines
                && lines.len() > 2
                && row == lines.start + 1
                && let Some(opening) = boundary(lines.start)
                && matches!(opening, RowBoundary::ListGap { .. })
            {
                before = opening;
            }
            match before {
                RowBoundary::BlockGap {
                    left,
                    right,
                    quote_depth,
                } => {
                    spacing.joined_before = true;
                    let visible_kind = |kind| match kind {
                        BlockKind::Setext { underline } if active_setext == Some(underline) => {
                            BlockKind::Paragraph
                        }
                        _ => kind,
                    };
                    spacing.leading = Self::boundary_height(
                        style,
                        diagram,
                        visible_kind(left),
                        visible_kind(right),
                        quote_depth,
                        cx,
                    );
                }
                RowBoundary::ListGap { quote_depth } => {
                    spacing.list_item = Self::prose_gap(style, quote_depth);
                }
                _ => {}
            }
        }
        spacing
    }

    fn prose_gap(style: &theme::DocumentStyle, quote_depth: usize) -> Pixels {
        px(f32::from(if quote_depth == 0 {
            style.paragraph_margin
        } else {
            style.quote_paragraph_margin
        }))
    }

    fn boundary_height(
        style: &theme::DocumentStyle,
        diagram: impl Fn(Range<usize>) -> bool,
        left: BlockKind,
        right: BlockKind,
        quote_depth: usize,
        cx: &App,
    ) -> Pixels {
        let block_margin = |kind| match kind {
            BlockKind::Paragraph
            | BlockKind::Text
            | BlockKind::List
            | BlockKind::Properties
            | BlockKind::UnclosedFence => BlockMargin::Paragraph,
            BlockKind::Heading | BlockKind::Setext { .. } => BlockMargin::Heading,
            BlockKind::Quote => BlockMargin::Quote,
            BlockKind::Table => BlockMargin::Table,
            BlockKind::Fence { start, end } if diagram(start..end) => BlockMargin::Mermaid,
            BlockKind::Code | BlockKind::Fence { .. } => BlockMargin::Code,
            BlockKind::Rule => BlockMargin::Rule,
            BlockKind::Formula => BlockMargin::Formula,
            BlockKind::Image => BlockMargin::Image,
        };
        let (left, right) = (block_margin(left), block_margin(right));
        if left == BlockMargin::Paragraph && right == BlockMargin::Paragraph {
            return Self::prose_gap(style, quote_depth);
        }
        // Prose and lists use one spacing rule. A specialized block owns
        // its edge against either, even with a zero override.
        let margin = px(f32::from(match (left, right) {
            (BlockMargin::Paragraph, other) | (other, BlockMargin::Paragraph) => other.get(style),
            (left, right) => left.get(style).max(right.get(style)),
        }));
        if right == BlockMargin::Table {
            // The column grip uses the gap; it does not add another one.
            margin.max(ui::scaled(crate::interaction::TABLE_HANDLE_HEIGHT, cx))
        } else {
            margin
        }
    }
}
