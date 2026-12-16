use super::*;
use crate::multi_cursor::CursorEdit;
use crate::vim_edit::InputKind;
use language::{BlockContext, BlockPrefix, Projection, Span, line_window, newline_edit};

pub(super) struct PlainEditBody {
    pub row: usize,
    pub range: Range<usize>,
}

impl PlainEditBody {
    fn contains(&self, range: &Range<usize>) -> bool {
        self.range.start <= range.start && range.end <= self.range.end
    }
}

pub(super) struct EditContextWindow {
    revision: u64,
    start: usize,
    rows: Vec<BlockContext>,
}

fn quote_continuation<'a>(
    snapshot: &text::Snapshot,
    source: &'a str,
    context: &BlockContext,
) -> std::borrow::Cow<'a, str> {
    let Some(level) = context.quote_depth.checked_sub(1) else {
        return "".into();
    };
    let prefix = BlockPrefix::parse(source);
    if let Some(marker) = prefix.quote_markers.get(level) {
        return source[..marker.end].into();
    }
    let Some(row) = context.flow.quote_start else {
        return "".into();
    };
    // A lazy continuation may omit the `>`; the new paragraph cannot.
    let mut opening = line_window(snapshot, row, 0);
    let prefix = BlockPrefix::parse(&opening);
    opening.truncate(
        prefix
            .quote_markers
            .get(level)
            .map_or(0, |marker| marker.end),
    );
    opening.into()
}

fn starts_block_after_prose(
    snapshot: &text::Snapshot,
    row: usize,
    block: &BlockContext,
    quote_depth: usize,
) -> bool {
    !block.unverified
        && block.flow.before.follows_paragraph(quote_depth)
        && !language::is_container_blank(snapshot, row, quote_depth)
}

impl Editor {
    pub(super) fn active_setext_underline(&self, snapshot: &text::Snapshot) -> Option<usize> {
        if self.source_mode || self.embedded_read_only() {
            return None;
        }
        let row = snapshot.rope.char_to_line(self.cursor);
        let analysis = self.display_analysis(snapshot)?;
        let context = &analysis.row(row)?.block;
        (context.heading_underline && self.editing_formula_at(row).is_none()).then_some(row)
    }

    pub(super) fn plain_edit_body(&self, row: usize) -> Option<PlainEditBody> {
        let rope = self.buffer.rope();
        let line = rope.line(row);
        if line.len_chars() > language::ROW_CHARS {
            return None;
        }
        let body = language::plain_text_body(&std::borrow::Cow::from(line))?;
        // The predicate only admits ASCII, so the offsets are also chars.
        let start = rope.line_to_char(row);
        Some(PlainEditBody {
            row,
            range: start + body.start..start + body.end,
        })
    }

    /// Validate the whole batch before touching text. A single edit per row
    /// ensures independent checks can't jointly empty a line or change its
    /// leading syntax. Structural edits keep the exact sequential rebase.
    pub(super) fn stable_text_batch<'a>(
        &self,
        edits: impl Iterator<Item = &'a CursorEdit>,
    ) -> bool {
        if self.code_language.is_some() || !self.folded_sections.is_empty() {
            return false;
        }
        let rope = self.buffer.rope();
        let snapshot = self.buffer.snapshot();
        let analysis = self.display_analysis(&snapshot);
        let mut previous_row = None;
        for edit in edits.filter(|e| !e.range.is_empty() || !e.text.is_empty()) {
            let row = edit
                .plain_body
                .as_ref()
                .map_or_else(|| rope.char_to_line(edit.range.start), |body| body.row);
            if previous_row == Some(row)
                || analysis
                    .and_then(|a| a.row(row))
                    .is_some_and(|r| r.code || r.block.table.is_some())
            {
                return false;
            }
            previous_row = Some(row);
            let owned;
            let body = if let Some(body) = &edit.plain_body {
                body
            } else {
                let Some(body) = self.plain_edit_body(row) else {
                    return false;
                };
                owned = body;
                &owned
            };
            if !body.contains(&edit.range)
                || !edit
                    .text
                    .bytes()
                    .all(|b| b == b' ' || b.is_ascii_alphanumeric())
            {
                return false;
            }
            let body = &body.range;
            if edit.range.start == body.start {
                let first = edit
                    .text
                    .chars()
                    .next()
                    .or_else(|| (edit.range.end < body.end).then(|| rope.char(edit.range.end)));
                if !first.is_some_and(|ch| ch.is_ascii_alphanumeric()) {
                    return false;
                }
            }
            if edit.range.end == body.end {
                let last = edit.text.chars().next_back().or_else(|| {
                    (edit.range.start > body.start).then(|| rope.char(edit.range.start - 1))
                });
                if !last.is_some_and(|ch| ch.is_ascii_alphanumeric()) {
                    return false;
                }
            }
        }
        true
    }

    /// Prefer the document-wide index. Before it is ready, nearby offscreen
    /// targets share one bounded fallback parse instead of one parse per caret.
    pub(super) fn edit_block_context(&self, snapshot: &text::Snapshot, row: usize) -> BlockContext {
        if self.input_formula_at(snapshot, row).is_some() {
            return BlockContext::default();
        }
        self.markdown_edit_context(snapshot, row)
    }

    fn markdown_edit_context(&self, snapshot: &text::Snapshot, row: usize) -> BlockContext {
        let Some(worker) = &self.worker else {
            return BlockContext::default();
        };
        let visible = self.display_analysis(snapshot);
        let visible = visible.and_then(|a| a.row(row).map(|rich| (a.provisional, rich)));
        let known = |rich: &language::RichLine| {
            !rich.block.unverified
                && (rich.block.in_fence
                    || rich.block.table.is_some()
                    || !line_window(snapshot, row, 0).contains('|'))
        };
        if let Some((false, rich)) = visible
            && known(rich)
        {
            return rich.block.clone();
        }
        if let Some(context) = worker.indexed_edit_context(snapshot, row) {
            return context;
        }
        if let Some((_, rich)) = visible
            && known(rich)
        {
            return rich.block.clone();
        }

        let mut cache = self.edit_contexts.borrow_mut();
        if let Some(window) = &*cache
            && window.revision == snapshot.revision
            && let Some(context) = row
                .checked_sub(window.start)
                .and_then(|i| window.rows.get(i))
        {
            return context.clone();
        }
        const WINDOW: usize = 128;
        let start = row / WINDOW * WINDOW;
        let end = (start + WINDOW).min(snapshot.rope.len_lines());
        let syntax = self.syntax_snapshot(snapshot);
        let rows = language::local_block_contexts(&syntax, start..end, 256);
        let context = rows[row - start].clone();
        *cache = Some(EditContextWindow {
            revision: snapshot.revision,
            start,
            rows,
        });
        context
    }

    /// Only OS typing calls this: paste, IME composition and commands remain literal.
    pub(crate) fn autoclose_input(
        &mut self,
        range: Range<usize>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_markdown()
            || self.code_language.is_some()
            || text.len() != 1
            || self.vim.mode() == Some(vim::Mode::Replace)
            || self.loading
            || self.in_media_preview(range.start)
            || self.cell_at(range.start).is_some()
        {
            return false;
        }
        let ch = text.chars().next().unwrap();
        let rope = self.buffer.rope();
        if self.autoclose.0 != self.buffer.snapshot().revision {
            self.autoclose.1.clear();
        }
        if range.is_empty()
            && let Some(index) = self
                .autoclose
                .1
                .iter()
                .position(|&(p, c)| p == range.start && c == ch)
            && rope.get_char(range.start) == Some(ch)
        {
            self.autoclose.1.remove(index);
            self.move_cursor(range.start + 1, false, cx);
            return true;
        }
        let Some(close) = language::closing_pair(ch) else {
            return false;
        };
        let row = rope.char_to_line(range.start);
        let prefix = rope.slice(rope.line_to_char(row)..range.start).to_string();
        // Completing a task marker hides its source bracket in rich mode.
        // Keep that structural Markdown input literal.
        if ch == '['
            && BlockPrefix::parse(&prefix).list.is_some()
            && prefix[BlockPrefix::parse(&prefix).content_start..].is_empty()
        {
            return false;
        }
        if range.is_empty()
            && self.empty_code_body(&range).is_none()
            && !language::should_autoclose(&prefix, rope.get_char(range.end), ch)
        {
            return false;
        }
        let selected = rope.slice(range.clone()).to_string();
        let replacement = format!("{ch}{selected}{close}");
        let caret = range.start + 1 + selected.chars().count();
        self.replace_input_at(range, &replacement, caret, cx);
        self.autoclose.1.push((self.cursor, close));
        true
    }

    pub(super) fn project_position(&self, position: usize) -> (usize, Projection) {
        self.project_position_with_caret(position, self.cursor)
    }

    fn project_position_with_caret(&self, position: usize, caret: usize) -> (usize, Projection) {
        if let Some((_, cell)) = self.cell_at(position) {
            let (start, _, projection) = self.project_cell_at(&cell, caret);
            return (start, projection);
        }
        let rope = self.buffer.rope();
        let row = rope.char_to_line(position);
        self.project_row_inner(
            row,
            self.edit_window_column(row, position),
            true,
            Some(caret),
        )
    }

    /// Keep the complete line when it fits. On long lines, resolve a target
    /// and repair its inline delimiters using the same bounded neighborhood.
    fn edit_window_column(&self, row: usize, position: usize) -> usize {
        let start = self.buffer.rope().line_to_char(row);
        (position - start)
            .saturating_sub(language::ROW_CHARS / 2)
            .min((self.line_end(row) - start).saturating_sub(language::ROW_CHARS))
    }

    pub(crate) fn project_row(&self, row: usize, column: usize) -> (usize, Projection) {
        self.project_row_inner(row, column, true, Some(self.cursor))
    }

    /// A block row's alignment must not depend on which end currently has focus.
    pub(super) fn project_block_row(&self, row: usize) -> (usize, Projection) {
        self.project_row_inner(row, 0, true, None)
    }

    pub(crate) fn project_display_row(&self, row: usize, column: usize) -> (usize, Projection) {
        self.project_row_inner(row, column, false, Some(self.cursor))
    }

    fn project_row_inner(
        &self,
        row: usize,
        column: usize,
        resolve_missing: bool,
        active_caret: Option<usize>,
    ) -> (usize, Projection) {
        let snapshot = self.buffer.snapshot();
        let source = line_window(&snapshot, row, column);
        let line = snapshot.rope.line(row);
        let start =
            snapshot.rope.line_to_byte(row) + line.char_to_byte(column.min(line.len_chars()));
        let formula_source = if resolve_missing {
            self.input_formula_at(&snapshot, row).is_some()
        } else {
            self.display_math_at(&snapshot, row).is_some()
        };
        if !self.is_markdown() || formula_source || self.editing_properties_at(row) {
            let mut projection = Projection::plain(&source, false);
            projection.expand_tabs(self.tab_width);
            return (start, projection);
        }
        let analysis = self.display_analysis(&snapshot);
        let rich = analysis.and_then(|a| a.row(row));
        let code = rich.is_some_and(|rich| rich.code);
        let mut context = if resolve_missing {
            self.markdown_edit_context(&snapshot, row)
        } else {
            rich.map(|r| r.block.clone()).unwrap_or_else(|| {
                // An expanded viewport can expose rows before the next
                // analysis arrives. Keep line-local styling (e.g. ATX
                // headings), but don't infer an enclosing block here.
                BlockContext::default()
            })
        };
        if !self.source_mode
            && column == 0
            && self.pending_fence == Some(snapshot.rope.line_to_char(row))
            && let Some(marker) = language::FenceMarker::parse(&source)
        {
            // Enter must pair this draft, not split it as part of the next
            // paragraph or use a delimiter from an existing block.
            context.fence = Some(language::FenceRole::Open);
            context.in_fence = true;
            context.closed_fence = false;
            context.fence_lines = None;
            return (
                start,
                Projection::container_text(&source, &context, Some(marker.start..marker.end)),
            );
        }
        if let Some(definitions) = analysis
            .and_then(|a| a.rows.first())
            .map(|r| &r.block.definitions)
        {
            context.definitions = definitions.clone();
            context.footnote_definition =
                definitions.footnote_definition_at(row).map(str::to_owned);
        }
        if !self.source_mode
            && context.setext_underline_row.is_some_and(|underline| {
                active_caret.is_some_and(|caret| underline == snapshot.rope.char_to_line(caret))
            })
        {
            context.heading = 0;
            context.heading_underline = false;
            if context.setext_underline_row == Some(row) {
                // An active "---" underline must not fall through to
                // thematic-break rendering while its source is being edited.
                return (start, Projection::container_text(&source, &context, None));
            }
        }
        // Editing the bounded info string cannot change the validated fence pair.
        // Keep its topology while a rebased analysis waits for the worker.
        if let Some(picker) = &self.code_language
            && picker.lines.contains(&row)
        {
            context.unverified = false;
            context.in_fence = true;
            context.closed_fence = true;
            context.fence_lines = Some(picker.lines.clone());
            context.fence = if row == picker.lines.start {
                Some(language::FenceRole::Open)
            } else if row + 1 == picker.lines.end {
                Some(language::FenceRole::Close)
            } else {
                None
            };
        }
        if context.unverified {
            let mut projection = Projection::plain(&source, false);
            projection.rich.block = context;
            return (start, projection);
        }
        // A possible opening delimiter is ordinary text until its third tick.
        // Keep the same source mapping/font instead of involving inline-code rendering.
        if !self.source_mode
            && !context.closed_fence
            && (context.in_fence
                || (source.ends_with('`') && {
                    let prefix = BlockPrefix::parse(&source);
                    matches!(&source[prefix.quote_prefix(&source).len()..], "`" | "``")
                })
                || language::FenceMarker::parse(&source).is_some())
        {
            return (start, Projection::container_text(&source, &context, None));
        }
        let code = code || (context.in_fence && context.closed_fence);
        let image_source = !code
            && !context.in_fence
            && column == 0
            && line.len_chars() <= language::ROW_CHARS
            && language::ImageEmbed::with_definitions(&source, &context.definitions).is_some();
        let mut projection = if self.source_mode
            || (self.preview_edit_mode_at(row).is_some() && !context.in_fence)
        {
            Projection::plain(&source, code)
        } else if image_source {
            Projection::plain("", false)
        } else {
            Projection::for_editor(
                &source,
                code,
                &context,
                !self.embedded_read_only()
                    && active_caret.is_some_and(|caret| snapshot.rope.char_to_line(caret) == row),
            )
        };
        if !self.source_mode
            && context.closed_fence
            && context.fence == Some(language::FenceRole::Open)
        {
            projection.rich.text.clear();
            projection.rich.spans.clear();
            projection.glyphs.clear();
            projection.placeholder = None;
        }
        if !self.source_mode
            && !self.embedded_read_only()
            && self.vim.mode() != Some(vim::Mode::Normal)
            && let Some(active_caret) = active_caret
        {
            let cursor = snapshot.rope.char_to_byte(active_caret);
            if cursor >= start && cursor <= start + source.len() {
                // Only an explicit empty bold draft may expose the interior
                // of a rule; ordinary navigation can't open its source.
                if projection.rule
                    && self.empty_bold == Some((snapshot.revision, active_caret))
                    && self.cursor == active_caret
                    && !self.vim.is_visual()
                {
                    projection = Projection::plain(&source, false);
                } else {
                    projection = projection.reveal_inline(&source, cursor - start);
                }
            }
        }
        if code && !projection.fence {
            projection.expand_tabs(self.tab_width);
        }
        if image_source {
            projection.rich.block = context;
        }
        if code
            && !projection.fence
            && analysis.is_some_and(|a| a.viewport.column == column)
            && let Some(rich) = rich
        {
            projection.rich.spans = rich
                .spans
                .iter()
                .filter_map(|span| {
                    let start = projection.source_to_display(span.bytes.start);
                    let end = projection.source_to_display(span.bytes.end);
                    (start < end).then_some(Span {
                        bytes: start..end,
                        style: span.style,
                    })
                })
                .collect();
        }
        (start, projection)
    }

    pub(crate) fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        if !self.is_markdown() {
            return;
        }
        self.clear_multi_cursor();
        self.finish_vim_change();
        self.code_language = None;
        self.fence_completion = None;
        self.source_mode = !self.source_mode;
        // Source mode parses literal Markdown. Merely inspecting it should
        // not commit the draft; a source edit creates a different revision.
        let draft = self.fence_history.back().and_then(|&(revision, start)| {
            (!self.source_mode && revision == self.buffer.snapshot().revision).then_some(start)
        });
        self.switch_fence_draft(draft);
        if self.source_mode {
            self.waiting_for_first_analysis = false;
        }
        self.reconcile_preview_edit();
        self.marked = None;
        self.painted.clear();
        self.scroll_heights.reset(self.buffer.rope().len_lines());
        self.scroll_heights
            .set_unit_height(self.line_height() as f64);
        self.sync_section_heights();
        self.scrollbar_drag = None;
        self.top_offset = 0.;
        self.pending_scroll = None;
        if !self.source_mode && self.selection().is_empty() {
            self.cursor = self.rendered_caret(self.cursor);
            self.anchor = self.cursor;
        }
        self.reveal_cursor();
        self.request_analysis(false);
        cx.notify();
    }

    /// Map to a visible caret, including the separate stop on a list marker.
    pub(crate) fn rendered_caret(&self, position: usize) -> usize {
        self.map_rendered_caret(position, false)
    }

    /// Vim's `0` and first-nonblank insertion start in the body, not on a list marker.
    pub(super) fn rendered_line_insert_start(&self, first_nonblank: usize) -> usize {
        self.map_rendered_caret(first_nonblank, true)
    }

    /// Character offsets of the atomic glyph, excluding any quote/list prefix.
    /// The projection, not a line beginning with `---`, decides whether this
    /// is a rule (rather than code, front matter, a table, or a Setext heading).
    fn rendered_rule(&self, position: usize) -> Option<Range<usize>> {
        if self.source_mode || !self.is_markdown() {
            return None;
        }
        let rope = self.buffer.rope();
        let row = rope.char_to_line(position);
        let end = self.line_end(row);
        if end == rope.line_to_char(row)
            || !matches!(rope.char(end - 1), '-' | '*' | '_' | ' ' | '\t')
            || self
                .collapsed_properties_at(&self.buffer.snapshot(), row)
                .is_some()
        {
            return None;
        }
        let (base, p) = self.project_position(position);
        let rule = p.rule_source()?;
        Some(rope.byte_to_char(base + rule.start)..rope.byte_to_char(base + rule.end))
    }

    /// Characterwise commands act on the glyph, not the insertion point after it.
    pub(super) fn rule_at(&self, at: usize) -> Option<Range<usize>> {
        self.rendered_rule(at).filter(|rule| rule.contains(&at))
    }

    fn map_rendered_caret(&self, position: usize, line_insert_start: bool) -> usize {
        if let Some(range) = self.code_language_range() {
            return position.clamp(range.start, range.end);
        }
        if self.source_mode {
            return position;
        }
        let position = self.skip_block_separators(position, true);
        if self.in_image_preview(position) {
            let outside = self
                .skip_image_previews(position, false)
                .or_else(|| self.skip_image_previews(position, true))
                .unwrap_or(position);
            let row = self.buffer.rope().char_to_line(outside);
            // Do not bounce from a preceding closing fence back into the
            // image. Its last body caret is the visible position before it.
            return if self.project_row(row, 0).1.rich.block.fence
                == Some(language::FenceRole::Close)
            {
                self.visual_edge(row.saturating_sub(1), true)
            } else {
                outside
            };
        }
        let rope = self.buffer.rope();
        let row = rope.char_to_line(position);
        if let Some(table) = self.table_at(row)
            && row == table.delimiter_row()
        {
            return table
                .cells(&self.buffer.snapshot(), table.lines.start)
                .and_then(|cells| cells.first().map(|c| rope.byte_to_char(c.bytes.start)))
                .unwrap_or(position);
        }
        let (start, projection) = self.project_position_with_caret(position, position);
        if projection.rich.block.fence == Some(language::FenceRole::Open)
            && crate::code_block::hidden_fence(&projection.rich.block)
        {
            return self.visual_edge(row + 1, false);
        }
        if projection.rich.block.fence == Some(language::FenceRole::Close) {
            // A closing fence has no painted row. At EOF use the last body
            // caret; otherwise place the caret in the following visible line.
            return if row + 1 < rope.len_lines() {
                self.map_rendered_caret(rope.line_to_char(row + 1), line_insert_start)
            } else {
                self.visual_edge(row.saturating_sub(1), true)
            };
        }
        let mut local = rope.char_to_byte(position).saturating_sub(start);
        if projection.bullet.is_some() {
            if line_insert_start {
                local = local.max(projection.prefix_end);
            } else if projection.bullet_start == Some(local) {
                return position;
            }
        }
        let mapped = rope.byte_to_char(start + projection.caret_source(local));
        // Text boundaries have left affinity: the end of ![alt](url) can
        // map back to the end of `alt`. A rendered object has its own caret
        // stops; don't move an outside caret back inside the preview.
        if mapped != position
            && let Some(range) = self.inline_preview_range(mapped)
        {
            return if position >= range.end {
                range.end
            } else {
                range.start
            };
        }
        mapped
    }

    /// An adjacent pair of fences paints a virtual body on the opening row.
    /// Its first insertion belongs before the closing fence, not in the info string.
    pub(super) fn empty_code_body(
        &self,
        range: &Range<usize>,
    ) -> Option<(usize, String, &'static str)> {
        if self.source_mode || self.code_language.is_some() || !range.is_empty() {
            return None;
        }
        let row = self.buffer.rope().char_to_line(range.start);
        let block = self.edit_block_context(&self.buffer.snapshot(), row);
        self.virtual_fence_body(row, &block)
    }

    fn virtual_fence_body(
        &self,
        row: usize,
        block: &BlockContext,
    ) -> Option<(usize, String, &'static str)> {
        if !block.closed_fence
            || block.fence != Some(language::FenceRole::Open)
            || block
                .fence_lines
                .as_ref()
                .is_none_or(|lines| lines.len() != 2)
        {
            return None;
        }
        let source = self.buffer.rope().line(row).to_string();
        let prefix = BlockPrefix::parse(&source);
        let end = prefix.quote_markers.last().map_or(0, |marker| marker.end);
        let mut container = source[..end].to_owned();
        let columns = BlockPrefix::parse(&container).indent;
        container.push_str(&" ".repeat(block.fence_indent.saturating_sub(columns)));
        let eol = if source.ends_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        Some((self.buffer.rope().line_to_char(row + 1), container, eol))
    }

    /// Markdown permits unindented blank lines inside a list's fenced code.
    /// Before they gain content, restore the container spaces hidden by layout.
    fn blank_code_padding(&self, row: usize, block: &BlockContext) -> Option<(usize, String)> {
        let rope = self.buffer.rope();
        if !block.closed_fence || !block.in_fence || block.fence.is_some() {
            return None;
        }
        let source = rope.line(row).to_string();
        let source = source.trim_end_matches(['\r', '\n']);
        let prefix = BlockPrefix::parse(source);
        if prefix.content_start != source.len() || prefix.indent >= block.fence_indent {
            return None;
        }
        Some((
            self.line_end(row),
            " ".repeat(block.fence_indent - prefix.indent),
        ))
    }

    pub(crate) fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.has_multi_cursor() {
            self.replace_cursors(text, cx);
        } else {
            self.replace_user(self.text_input_range(), text, cx);
        }
    }

    fn text_input_range(&self) -> Range<usize> {
        let mut range = self.selection();
        if range.is_empty()
            && !matches!(
                self.vim.mode(),
                Some(vim::Mode::Insert | vim::Mode::Replace)
            )
        {
            let position = self.rendered_caret(range.start);
            range = position..position;
        }
        range
    }

    /// Resolve virtual body input once, before the normal document transaction.
    /// Return the payload's source position for IME marked/selected ranges.
    pub(super) fn replace_input_at(
        &mut self,
        range: Range<usize>,
        text: &str,
        cursor: usize,
        cx: &mut Context<Self>,
    ) -> usize {
        if let Some((edit, start)) = self.plan_structural_input(
            &range,
            text,
            cursor.saturating_sub(range.start).min(text.chars().count()),
        ) {
            self.replace_at(
                edit.range.clone(),
                &edit.text,
                edit.range.start + edit.caret,
                cx,
            );
            return start;
        }
        let start = range.start;
        self.replace_at(range, text, cursor, cx);
        start
    }

    pub(super) fn plan_structural_input(
        &self,
        range: &Range<usize>,
        text: &str,
        caret: usize,
    ) -> Option<(crate::multi_cursor::CursorEdit, usize)> {
        if text.is_empty() || self.source_mode || self.code_language.is_some() || !range.is_empty()
        {
            return None;
        }
        let snapshot = self.buffer.snapshot();
        let row = snapshot.rope.char_to_line(range.start);
        let block = self.edit_block_context(&snapshot, row);
        // Only a paragraph break needs space around the rule. Ordinary text
        // is inserted at the source boundary, even when that unformats it.
        if matches!(text, "\n" | "\r\n")
            && text == self.vim_eol_at(range.start)
            && let Some(rule) = self.rendered_rule(range.start)
            && (range.start == rule.start || range.start == rule.end)
        {
            let rope = &snapshot.rope;
            let container = rope.slice(rope.line_to_char(row)..rule.start);
            let newline = format!("{text}{container}");
            let before = range.start == rule.start;
            let adjacent = if before {
                row.checked_sub(1)
            } else {
                (row + 1 < rope.len_lines()).then_some(row + 1)
            };
            let outer_gap = usize::from(adjacent.is_some_and(|row| {
                !language::is_container_blank(&snapshot, row, block.quote_depth)
            }));
            let offset = newline.chars().count() * if before { outer_gap } else { 2 };
            return Some((
                CursorEdit::with_caret(range.clone(), newline.repeat(2 + outer_gap), offset),
                range.start + offset,
            ));
        }
        let (at, prefix, suffix) = self.virtual_fence_body(row, &block).or_else(|| {
            self.blank_code_padding(row, &block)
                .map(|(at, prefix)| (at, prefix, ""))
        })?;
        let prefix_len = prefix.chars().count();
        Some((
            CursorEdit::with_caret(
                at..at,
                format!("{prefix}{text}{suffix}"),
                prefix_len + caret,
            ),
            at + prefix_len,
        ))
    }

    pub(crate) fn replace_user(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.replace_user_edit(
            CursorEdit::replace(range, text.to_owned()),
            InputKind::Edit,
            cx,
        );
    }

    fn replace_user_edit(&mut self, edit: CursorEdit, kind: InputKind, cx: &mut Context<Self>) {
        if self.vim.mode() == Some(vim::Mode::Replace) && !edit.text.is_empty() {
            self.vim_replace_input(vec![edit.range], &edit.text, false, cx);
            return;
        }
        let edit = self.plan_user_edit(edit, false, false);
        let cursor = edit.range.start + edit.caret;
        self.replace_at_recording(edit.range, &edit.text, cursor, kind, cx);
    }

    /// Resolve Markdown-specific edits before any ranges are changed. Both
    /// keyboard operators and native typing use the same projection rules.
    pub(super) fn plan_user_edit(
        &self,
        mut edit: CursorEdit,
        vim_command: bool,
        keep_empty_format: bool,
    ) -> CursorEdit {
        if self.code_language.is_some() {
            edit.range = self.language_clip(edit.range);
            edit.text = self.input_text(&edit.text).into_owned();
            edit.caret = edit.caret.min(edit.text.chars().count());
            return edit;
        }
        if self.source_mode {
            return edit;
        }
        let range = edit.range.clone();
        let row = self.buffer.rope().char_to_line(range.start);
        if let Some(body) = self.plain_edit_body(row)
            && body.contains(&range)
        {
            // No cell separator, inline delimiter, or blank/virtual code
            // body can be affected by changing this portion of the line.
            edit.plain_body = Some(body);
            return edit;
        }
        if let Some((range, text)) = self.plan_cell_text(range.clone(), &edit.text) {
            let caret = if edit.caret == edit.text.chars().count() {
                text.chars().count()
            } else {
                edit.caret.min(text.chars().count())
            };
            return CursorEdit::with_caret(range, text, caret);
        }
        let rope = self.buffer.rope();
        if !range.is_empty() && row == rope.char_to_line(range.end) {
            let column = self.edit_window_column(row, range.start);
            let source = line_window(&self.buffer.snapshot(), row, column);
            let (start, projection) =
                self.project_row_inner(row, column, true, (!vim_command).then_some(self.cursor));
            let bytes =
                rope.char_to_byte(range.start) - start..rope.char_to_byte(range.end) - start;
            if bytes.end <= source.len() && !projection.rich.code {
                let (bytes, replacement) =
                    projection.edit_inline(&source, bytes, &edit.text, keep_empty_format);
                edit.range =
                    rope.byte_to_char(start + bytes.start)..rope.byte_to_char(start + bytes.end);
                if edit.caret == edit.text.chars().count() {
                    edit.caret = replacement.chars().count();
                }
                edit.text = replacement;
                return edit;
            }
        }
        self.plan_structural_input(&range, &edit.text, edit.caret)
            .map_or(edit, |(edit, _)| edit)
    }

    pub(crate) fn visual_edge(&self, row: usize, end: bool) -> usize {
        self.visual_edge_from(self.cursor, row, end)
    }

    pub(super) fn visual_edge_from(&self, position: usize, row: usize, end: bool) -> usize {
        if let Some(range) = self.code_language_range() {
            return if end { range.end } else { range.start };
        }
        if let Some((_, cell)) = self.cell_at(position)
            && cell.row == row
        {
            return self.buffer.rope().byte_to_char(if end {
                cell.bytes.end
            } else {
                cell.bytes.start
            });
        }
        if self.source_mode {
            return if end {
                self.line_end(row)
            } else {
                self.buffer.rope().line_to_char(row)
            };
        }
        let rope = self.buffer.rope();
        let length = self.line_end(row) - rope.line_to_char(row);
        let column = if end { length.saturating_sub(1024) } else { 0 };
        let (start, p) = self.project_row_inner(row, column, true, Some(position));
        if !end
            && p.bullet.is_some()
            && let Some(marker) = p.bullet_start
        {
            return rope.byte_to_char(start + marker);
        }
        rope.byte_to_char(start + p.display_to_source(if end { p.rich.text.len() } else { 0 }))
    }

    pub(crate) fn visual_step(&self, forward: bool) -> usize {
        if let Some(range) = self.code_language_range() {
            return text::grapheme_boundary(self.buffer.rope(), self.cursor, forward)
                .clamp(range.start, range.end);
        }
        if !self.source_mode
            && let Some(position) = self.media_preview_step(forward)
        {
            return position;
        }
        self.visual_step_from(self.cursor, forward)
    }

    pub(super) fn visual_step_from(&self, position: usize, forward: bool) -> usize {
        let rope = self.buffer.rope();
        if self.source_mode {
            return text::grapheme_boundary(rope, position, forward);
        }
        let row = rope.char_to_line(position);
        let (start, p) = self.project_position_with_caret(position, position);
        if p.bullet.is_some()
            && let Some(marker) = p.bullet_start
        {
            let marker = rope.byte_to_char(start + marker);
            let body = rope.byte_to_char(start + p.display_to_source(0));
            if forward && position == marker {
                return body;
            }
            if !forward && position == body && marker < body {
                return marker;
            }
        }
        let current = p.source_to_display(rope.char_to_byte(position).saturating_sub(start));
        let rendered = Rope::from_str(&p.rich.text);
        let mut next = current;
        loop {
            let boundary = text::grapheme_boundary(&rendered, rendered.byte_to_char(next), forward);
            let boundary = rendered.char_to_byte(boundary);
            if boundary == next {
                break;
            }
            next = boundary;
            let target = rope.byte_to_char(start + p.display_to_source(next));
            // Expanded Tabs occupy several display columns but one source
            // character. Skip display-only stops rather than trapping the caret.
            if target != position {
                return target;
            }
        }
        if let Some((table, cell)) = self.cell_at(position) {
            return self
                .table_arrow_cell(&table, &cell, forward, false)
                .map(|next| {
                    let source = rope.byte_slice(next.bytes.clone()).to_string();
                    let projection = Projection::inline(&source);
                    rope.byte_to_char(
                        next.bytes.start
                            + projection.display_to_source(if forward {
                                0
                            } else {
                                projection.rich.text.len()
                            }),
                    )
                })
                .unwrap_or_else(|| self.table_exit_position(position, &table, forward, false));
        }
        self.adjacent_rendered_row(row, forward)
            .map_or(position, |row| {
                self.visual_edge_from(position, row, !forward)
            })
    }

    /// Row target when stepping off rendered text or out of a table.
    pub(super) fn adjacent_rendered_row(&self, mut row: usize, forward: bool) -> Option<usize> {
        let snapshot = self.buffer.snapshot();
        let step = if forward { 1 } else { -1 };
        loop {
            row = row.checked_add_signed(step)?;
            if row >= snapshot.rope.len_lines() {
                return None;
            }
            if self.hidden_block_separator(&snapshot, row) {
                continue;
            }
            let (_, projection) = self.project_row(row, 0);
            if !crate::code_block::hidden_fence(&projection.rich.block) {
                return Some(row);
            }
        }
    }

    /// Word operations use displayed text inside a row/cell. At a structural
    /// boundary, keep the existing arrow/delete behavior instead of consuming
    /// hidden fence markers, table separators, or whole media previews.
    fn projected_word_range(&self, at: usize, forward: bool) -> Option<Range<usize>> {
        let mut word = text::WordRun::default();
        self.projected_text_range(
            at,
            forward,
            self.project_position_with_caret(at, at),
            |window, current| word.advance(window, current, forward),
        )
    }

    /// Scan display windows within one physical row or cell. `advance` returns
    /// the next display character offset and whether the target is complete.
    pub(super) fn projected_text_range(
        &self,
        at: usize,
        forward: bool,
        first: (usize, Projection),
        mut advance: impl FnMut(&Rope, usize) -> (usize, bool),
    ) -> Option<Range<usize>> {
        let rope = self.buffer.rope();
        let row = rope.char_to_line(at);
        let cell = self.cell_at(at);
        let mut position = at;
        let mut result: Option<Range<usize>> = None;
        let (mut start, mut projection) = first;
        loop {
            let current =
                projection.source_to_display(rope.char_to_byte(position).saturating_sub(start));
            let rendered = Rope::from_str(&projection.rich.text);
            let more = cell.is_none()
                && if forward {
                    rope.byte_to_char(start) + language::ROW_CHARS < self.line_end(row)
                } else {
                    start > rope.line_to_byte(row)
                };
            // A window may cut through a grapheme. Leave its outer cluster for
            // the overlapping next window, where the complete cluster is known.
            let slice = if more && forward {
                0..text::grapheme_boundary(&rendered, rendered.len_chars(), false)
            } else if more {
                text::grapheme_boundary(&rendered, 0, true)..rendered.len_chars()
            } else {
                0..rendered.len_chars()
            };
            let current_char = rendered.byte_to_char(current);
            if !slice.contains(&current_char) && current_char != slice.end {
                break;
            }
            let window: Rope = rendered.slice(slice.clone()).into();
            let (next, finished) = advance(&window, current_char - slice.start);
            let next = rendered.char_to_byte(next + slice.start);
            if current == next {
                break;
            }
            let display = current.min(next)..current.max(next);
            let Some(bytes) = projection.source_range_for_display(display) else {
                break;
            };
            let range =
                rope.byte_to_char(start + bytes.start)..rope.byte_to_char(start + bytes.end);
            let next_position = if forward { range.end } else { range.start };
            if (forward && next_position <= position) || (!forward && next_position >= position) {
                break;
            }
            result = Some(match result {
                Some(previous) => previous.start.min(range.start)..previous.end.max(range.end),
                None => range,
            });
            if finished || !more {
                break;
            }
            position = next_position;
            (start, projection) = self.project_position_with_caret(position, at);
        }
        result
    }

    pub(super) fn word_position(&self, forward: bool) -> usize {
        if let Some(range) = self.code_language_range() {
            return text::word_boundary(self.buffer.rope(), self.cursor, forward)
                .clamp(range.start, range.end);
        }
        if self.source_mode {
            return text::word_boundary(self.buffer.rope(), self.cursor, forward);
        }
        if let Some(position) = self.media_preview_step(forward) {
            return position;
        }
        self.projected_word_range(self.cursor, forward)
            .map(|range| if forward { range.end } else { range.start })
            .unwrap_or_else(|| self.visual_step(forward))
    }

    pub(super) fn delete_word(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.delete_at_cursors(!forward, true, cx);
    }

    pub(crate) fn visual_delete(&mut self, backward: bool, cx: &mut Context<Self>) {
        self.delete_at_cursors(backward, false, cx);
    }

    pub(super) fn plan_cursor_deletion(
        &self,
        range: Range<usize>,
        backward: bool,
        word: bool,
    ) -> CursorEdit {
        let raw = |range| CursorEdit::replace(range, String::new());
        let planned = |range| self.plan_user_edit(raw(range), self.vim.is_visual(), false);
        if !range.is_empty() {
            return planned(range);
        }
        let at = range.start;
        let rope = self.buffer.rope();
        let snapshot = self.buffer.snapshot();
        let boundary = if word {
            text::word_boundary
        } else {
            text::grapheme_boundary
        };
        if !word
            && backward
            && at > 0
            && self.autoclose.0 == snapshot.revision
            && self.autoclose.1.iter().any(|&(p, close)| {
                p == at
                    && rope.get_char(p) == Some(close)
                    && rope.get_char(p - 1).and_then(language::closing_pair) == Some(close)
            })
        {
            return raw(self.language_clip(at - 1..at + 1));
        }
        if self.source_mode || self.code_language.is_some() {
            let to = boundary(rope, at, !backward);
            return raw(self.language_clip(at.min(to)..at.max(to)));
        }
        let row = rope.char_to_line(at);
        if let Some(body) = self.plain_edit_body(row)
            && body.contains(&range)
            && self.editable_cursor_block(&snapshot, row)
        {
            let to = if word {
                boundary(rope, at, !backward)
            } else if backward {
                at.saturating_sub(1)
            } else {
                at + 1
            };
            let range = at.min(to)..at.max(to);
            if !range.is_empty() && body.contains(&range) {
                let mut edit = raw(range);
                edit.plain_body = Some(body);
                return edit;
            }
        }
        if self.in_media_preview(at) {
            return raw(range);
        }
        if word && let Some(range) = self.projected_word_range(at, !backward) {
            return planned(range);
        }
        let (start, projection) = self.project_position_with_caret(at, at);
        let row_start = rope.line_to_char(row);
        let in_cell = self.cell_at(at).is_some();
        let edge = rope.byte_to_char(start + projection.display_to_source(0));
        if projection.bullet.is_some()
            && projection.bullet_start == Some(rope.char_to_byte(at).saturating_sub(start))
        {
            if backward {
                if row > 0 {
                    let mut edit = raw(self.line_end(row - 1)..row_start);
                    edit.selection_after = Some(at..at);
                    return edit;
                }
            } else if let Some(marker) = BlockPrefix::parse(&line_window(&snapshot, row, 0)).list {
                let base = rope.line_to_byte(row);
                return raw(rope.byte_to_char(base + marker.range.start)
                    ..rope.byte_to_char(base + marker.range.end));
            }
            return raw(range);
        }
        if backward
            && projection.heading > 0
            && at <= edge
            && !in_cell
            && let Some(heading) = BlockPrefix::parse(&line_window(&snapshot, row, 0)).heading
        {
            let base = rope.line_to_byte(row);
            let mut edit =
                raw(rope.byte_to_char(base + heading.start)..rope.byte_to_char(base + heading.end));
            edit.selection_after = Some(edge..edge);
            return edit;
        }
        let context = &projection.rich.block;
        if backward && row > 0 && at == edge && !in_cell {
            let previous = self.project_row(row - 1, 0).1.rich.block;
            let lines =
                if previous.closed_fence && previous.fence == Some(language::FenceRole::Close) {
                    previous.fence_lines
                } else if let Some(table) = self.table_at(row - 1) {
                    Some(table.lines)
                } else if self.in_image_preview(rope.line_to_char(row - 1)) {
                    Some(row - 1..row)
                } else {
                    None
                };
            if let Some(lines) = lines.filter(|lines| lines.end == row) {
                let mut edit = raw(range);
                edit.selection_after = Some(rope.line_to_char(lines.start)..row_start);
                return edit;
            }
        }
        if backward
            && let Some(lines) = &context.fence_lines
            && context.closed_fence
            && (row == lines.start || row == lines.start + 1)
            && at == edge
        {
            let mut edit = raw(range);
            edit.selection_after =
                Some(rope.line_to_char(lines.start)..rope.line_to_char(lines.end));
            return edit;
        }
        let current = projection.source_to_display(rope.char_to_byte(at).saturating_sub(start));
        let text = Rope::from_str(&projection.rich.text);
        let next = text::grapheme_boundary(&text, text.byte_to_char(current), !backward);
        let next = text.char_to_byte(next);
        if let Some(bytes) =
            projection.source_range_for_display(current.min(next)..current.max(next))
        {
            return planned(
                rope.byte_to_char(start + bytes.start)..rope.byte_to_char(start + bytes.end),
            );
        }
        if in_cell {
            return raw(range); // Never eat a separator at the edge of a cell.
        }
        if let Some(item) = context.list_item
            && (!backward || at == edge)
            && let Some(join) = self.list_continuation_join(&snapshot, row, item, backward)
        {
            return raw(join);
        }
        // Join two paragraphs across their hidden delimiter, but never
        // consume a list marker or jump across a quote boundary.
        let has_prefix = start == rope.line_to_byte(row) && projection.prefix_end > 0;
        let at_quote_body = context.quote_depth > 0 && at == edge;
        let neighbors = if backward && (!has_prefix || at_quote_body) {
            row.checked_sub(2).map(|previous| (previous, row))
        } else if !backward && row + 2 < rope.len_lines() {
            Some((row, row + 2))
        } else {
            None
        };
        if context.flow.paragraph
            && let Some((left, right)) = neighbors
            && self.hidden_block_separator(&snapshot, left + 1)
        {
            let other = self.edit_block_context(&snapshot, if backward { left } else { right });
            if other.flow.paragraph
                && other.flow.quote_start == context.flow.quote_start
                && other.quote_depth == context.quote_depth
            {
                let end = if !backward {
                    let source = line_window(&snapshot, right, 0);
                    let prefix = BlockPrefix::parse(&source).quote_prefix(&source);
                    rope.line_to_char(right) + prefix.chars().count()
                } else if at_quote_body {
                    rope.byte_to_char(start + projection.prefix_end)
                } else {
                    row_start
                };
                return raw(self.line_end(left)..end);
            }
        }
        if backward && has_prefix {
            let source = line_window(&snapshot, row, 0);
            let prefix = BlockPrefix::parse(&source);
            let marker_start = prefix.list.as_ref().map_or(0, |marker| marker.range.start);
            raw(rope.byte_to_char(start + marker_start)
                ..rope.byte_to_char(start + projection.prefix_end))
        } else if backward && row > 0 {
            raw(self.line_end(row - 1)..row_start)
        } else if !backward && row + 1 < rope.len_lines() {
            let next = row + 1;
            if self.hidden_block_separator(&snapshot, next)
                || self.editable_cursor_block(&snapshot, next)
            {
                raw(self.line_end(row)..rope.line_to_char(next))
            } else {
                raw(range)
            }
        } else {
            raw(range)
        }
    }

    fn list_continuation_join(
        &self,
        snapshot: &text::Snapshot,
        row: usize,
        item: usize,
        backward: bool,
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
        let mut block = self.edit_block_context(snapshot, other);
        if block.list_item.is_none()
            && language::is_container_blank(snapshot, other, block.quote_depth)
        {
            other = neighbor(other)?;
            block = self.edit_block_context(snapshot, other);
        }
        if block.list_item != Some(item)
            || block.unverified
            || block.in_fence
            || block.table.is_some()
        {
            return None;
        }
        let (left, right) = (row.min(other), row.max(other));
        let source = line_window(snapshot, right, 0);
        let prefix = BlockPrefix::parse(&source);
        Some(self.line_end(left)..snapshot.rope.line_to_char(right) + prefix.content_start)
    }

    /// Down at the last visual line of a trailing code block creates its
    /// missing outside insertion line. Other navigation remains read-only.
    pub(crate) fn exit_trailing_code_block(&mut self, cx: &mut Context<Self>) -> bool {
        if self.source_mode || !self.selection().is_empty() {
            return false;
        }
        let rope = self.buffer.rope();
        let row = rope.char_to_line(self.cursor);
        let context = self.project_row(row, 0).1.rich.block;
        let Some(lines) = context.fence_lines else {
            return false;
        };
        if !context.closed_fence
            || row + 2 != lines.end
            || lines.end != rope.len_lines()
            || self.vertical_position(true) != self.cursor
        {
            return false;
        }
        let end = rope.len_chars();
        let eol = if rope.line(row).to_string().ends_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        self.replace(end..end, eol, cx);
        true
    }

    pub(crate) fn insert_newline(&mut self, cx: &mut Context<Self>) {
        if self.has_multi_cursor() {
            self.replace_cursors(self.vim_eol(), cx);
        } else if !self.confirm_pending_fence(cx) {
            self.insert_newline_inner(cx);
        }
    }

    pub(super) fn insert_soft_break(&mut self, cx: &mut Context<Self>) {
        let range = self.text_input_range();
        let kind = if range.is_empty() {
            InputKind::SoftBreak
        } else {
            InputKind::Edit
        };
        self.replace_user_edit(self.plan_soft_break(range), kind, cx);
        self.advance_past_line_separator(cx);
    }

    pub(super) fn advance_past_line_separator(&mut self, cx: &mut Context<Self>) {
        if !self.has_multi_cursor() {
            let next = self.skip_block_separators(self.cursor, true);
            if next != self.cursor {
                self.move_cursor(next, false, cx);
            }
        }
    }

    pub(super) fn plan_soft_break(&self, range: Range<usize>) -> CursorEdit {
        let snapshot = self.buffer.snapshot();
        let start = range.start;
        let eol = self.vim_eol_at(start);
        let mut text = eol.to_owned();
        if self.uses_block_spacing() {
            let row = snapshot.rope.char_to_line(start);
            let context = self.edit_block_context(&snapshot, row);
            if let Some(edit) = self.list_break_edit(&snapshot, row, &context, range.clone(), false)
            {
                return edit;
            }
            let source = line_window(&snapshot, row, 0);
            let prefix = quote_continuation(&snapshot, &source, &context);
            if range.is_empty()
                || snapshot.rope.char_to_byte(start) - snapshot.rope.line_to_byte(row)
                    >= prefix.len()
            {
                text.push_str(&prefix);
            }
            if matches!(self.vim.mode(), None | Some(vim::Mode::Insert))
                && range.is_empty()
                && start == self.line_end(row)
            {
                if let Some(split) =
                    self.plan_split_before_next_prose_line(&snapshot, row, &context)
                {
                    return split;
                }
                return self.plan_open_prose_line(&snapshot, row, &context, start, text);
            }
        }
        CursorEdit::replace(range, text)
    }

    /// Split at the caret, or at the source line end for Vim `o`. Ordinary
    /// Enter on a continuation starts a sibling of its owning item instead.
    pub(super) fn list_break_edit(
        &self,
        snapshot: &text::Snapshot,
        row: usize,
        block: &BlockContext,
        range: Range<usize>,
        sibling: bool,
    ) -> Option<CursorEdit> {
        let item = block.list_item?;
        if block.unverified || block.in_fence || block.table.is_some() || (sibling && item == row) {
            return None;
        }
        let source = line_window(snapshot, row, 0);
        let prefix = BlockPrefix::parse(&source);
        let start = snapshot.rope.line_to_char(row);
        let column = snapshot.rope.char_to_byte(range.start) - snapshot.rope.line_to_byte(row);
        if column < prefix.content_start {
            return None;
        }
        let owner = line_window(snapshot, item, 0);
        let owner_prefix = BlockPrefix::parse(&owner).list_item(&owner)?;
        let indent = owner_prefix.continuation();
        let eol = self.vim_eol_at(range.start);
        let empty = item != row
            && range.is_empty()
            && column == source.len()
            && prefix.blank_quote_depth(&source).is_some();
        let next = if sibling {
            owner_prefix.sibling()
        } else {
            indent
        };
        if empty {
            // An empty continuation becomes either a sibling or a paragraph
            // break in the same item; do not strand its structural spaces.
            if sibling {
                return Some(CursorEdit::replace(start..range.end, next));
            }
            let quote = prefix.quote_prefix(&source);
            return Some(CursorEdit::replace(
                start + quote.len()..range.end,
                format!("{eol}{next}"),
            ));
        }
        Some(CursorEdit::replace(range, format!("{eol}{next}")))
    }

    pub(super) fn plan_split_before_next_prose_line(
        &self,
        snapshot: &text::Snapshot,
        row: usize,
        context: &BlockContext,
    ) -> Option<CursorEdit> {
        let ordinary_prose = |block: &BlockContext| {
            block.flow.paragraph
                && block.quote_depth == 0
                && block.list_depth == 0
                && block.table.is_none()
                && !block.in_fence
                && !block.unverified
        };
        let next = row + 1;
        let can_split = ordinary_prose(context)
            && next < snapshot.rope.len_lines()
            && !language::is_blank_row(snapshot, row)
            && !language::is_blank_row(snapshot, next)
            && {
                let next = self.edit_block_context(snapshot, next);
                ordinary_prose(&next) && next.flow.before == language::RowBoundary::None
            };
        can_split.then(|| {
            // Insert on the following line's side of the existing ending,
            // so the caret naturally ends up beyond the separator.
            let at = snapshot.rope.line_to_char(next);
            let ending = snapshot.rope.slice(self.line_end(row)..at).to_string();
            CursorEdit::replace(at..at, ending)
        })
    }

    /// An editable row must not replace the separator before the next block.
    /// Before an adjacent block or an existing leading spare blank, one
    /// newline alone would leave the newly opened row hidden.
    pub(super) fn plan_open_prose_line(
        &self,
        snapshot: &text::Snapshot,
        row: usize,
        context: &BlockContext,
        at: usize,
        newline: String,
    ) -> CursorEdit {
        let caret = newline.chars().count();
        let next = row + 1;
        let needs_separator = context.flow.paragraph
            && !context.in_fence
            && context.list_depth == 0
            && !context.unverified
            && next < snapshot.rope.len_lines()
            && !language::is_container_blank(snapshot, row, context.quote_depth)
            && {
                let block = self.edit_block_context(snapshot, next);
                let prose_line = !block.unverified
                    && block.flow.paragraph
                    && block.flow.before == language::RowBoundary::None
                    && block.flow.quote_start == context.flow.quote_start;
                prose_line || starts_block_after_prose(snapshot, next, &block, context.quote_depth)
            };
        let text = if needs_separator {
            newline.repeat(2)
        } else {
            newline
        };
        CursorEdit::with_caret(at..at, text, caret)
    }

    /// An empty quote paragraph exits just one level. If Enter created it,
    /// its hidden delimiter must move out of that level as well.
    pub(super) fn exit_empty_quote(&mut self, only_draft: bool, cx: &mut Context<Self>) -> bool {
        if !self.paragraph_break_on_enter()
            || self.loading
            || !self.selection().is_empty()
            || self.has_multi_cursor()
            || self.code_language.is_some()
        {
            return false;
        }
        let snapshot = self.buffer.snapshot();
        let row = snapshot.rope.char_to_line(self.cursor);
        let source = line_window(&snapshot, row, 0);
        if self.cursor != self.line_end(row)
            || snapshot.rope.line(row).len_chars() > language::ROW_CHARS
            || !source.contains('>')
        {
            return false;
        }
        let context = self.edit_block_context(&snapshot, row);
        let prefix = BlockPrefix::parse(&source).in_quote(&source, context.quote_depth);
        let Some(marker) = prefix.quote_markers.last() else {
            return false;
        };
        if prefix.blank_quote_depth(&source).is_none() {
            return false;
        }
        let depth = prefix.quote_markers.len();
        let Some(opening) = context.flow.quote_start else {
            return false;
        };
        if context.in_fence
            || context.unverified
            || context.list_item.is_some()
            || context.quote_depth != depth
        {
            return false;
        }
        let parent = &source[..marker.start];
        let start = snapshot.rope.line_to_char(row) + parent.chars().count();
        let eol = self.vim_eol_at(start);
        let (start, text) = if row > opening
            && language::is_container_blank(&snapshot, row - 1, depth)
            && self.hidden_block_separator(&snapshot, row - 1)
        {
            let previous = line_window(&snapshot, row - 1, 0);
            let prefix = BlockPrefix::parse(&previous).in_quote(&previous, depth);
            let marker = &prefix.quote_markers[depth - 1];
            (
                snapshot.rope.line_to_char(row - 1) + previous[..marker.start].chars().count(),
                format!("{eol}{parent}"),
            )
        } else if only_draft {
            return false;
        } else if row > opening {
            // With no delimiter to reuse, insert one so the next typed text
            // cannot be read as a lazy continuation of the quote.
            (start, format!("{eol}{parent}"))
        } else {
            (start, String::new())
        };
        self.replace_at(start..self.cursor, &text, start + text.chars().count(), cx);
        true
    }

    pub(super) fn insert_newline_inner(&mut self, cx: &mut Context<Self>) {
        if self.editing_properties_at(self.buffer.rope().char_to_line(self.cursor)) {
            self.replace(self.selection(), self.vim_eol(), cx);
            return;
        }
        if !self.is_markdown() {
            self.insert_text(self.vim_eol(), cx);
            return;
        }
        if self.table_navigate(false, true, cx) {
            return;
        }
        let selection = self.selection();
        if !selection.is_empty() {
            let snapshot = self.buffer.snapshot();
            let first = snapshot.rope.char_to_line(selection.start);
            let last = snapshot.rope.char_to_line(selection.end);
            let eol = self.vim_eol_at(selection.start);
            if self.paragraph_break_on_enter() && first == last {
                let context = self.edit_block_context(&snapshot, first);
                if context.flow.paragraph {
                    let source = line_window(&snapshot, first, 0);
                    let prefix = quote_continuation(&snapshot, &source, &context);
                    if snapshot.rope.char_to_byte(selection.start)
                        - snapshot.rope.line_to_byte(first)
                        >= prefix.len()
                    {
                        self.insert_text(&format!("{eol}{prefix}").repeat(2), cx);
                        return;
                    }
                }
            }
            self.insert_text(eol, cx);
            return;
        }
        if self.in_media_preview(self.cursor) {
            self.status = i18n::t!("status.preview").into();
            cx.notify();
            return;
        }
        if self.exit_empty_quote(false, cx) {
            return;
        }
        let row = self.buffer.rope().char_to_line(self.cursor);
        let projection = self.project_row(row, 0).1;
        if projection.rule {
            self.insert_text(self.vim_eol(), cx);
            return;
        }
        let snapshot = self.buffer.snapshot();
        let paragraph_on_enter = self.paragraph_break_on_enter();
        if paragraph_on_enter
            && let Some(edit) = self.list_break_edit(
                &snapshot,
                row,
                &projection.rich.block,
                self.selection(),
                true,
            )
        {
            self.replace(edit.range, &edit.text, cx);
            return;
        }
        if paragraph_on_enter
            && self.cursor == self.line_end(row)
            && let Some(split) =
                self.plan_split_before_next_prose_line(&snapshot, row, &projection.rich.block)
        {
            self.replace(split.range, &split.text, cx);
            return;
        }
        let top_level_heading = projection.heading > 0
            && projection.bullet.is_none()
            && projection.rich.block.list_depth == 0
            && projection.rich.block.quote_depth == 0
            && projection.rich.block.setext_underline_row.is_none();
        if !self.source_mode
            && projection.heading > 0
            && !projection.rich.text.is_empty()
            && self.cursor == self.visual_edge(row, false)
        {
            // Enter before the first visible character inserts a paragraph
            // before the heading, rather than splitting its hidden prefix.
            let start = self.buffer.rope().line_to_char(row);
            let eol = if self.buffer.rope().line(row).to_string().ends_with("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            let lines = if self.uses_block_spacing()
                && top_level_heading
                && matches!(
                    projection.rich.block.flow.before,
                    language::RowBoundary::BlockGap { .. }
                ) {
                // Without an existing separator, three blank rows are
                // needed for a paragraph with its own gap on both sides.
                2 + usize::from(
                    projection.rich.block.flow.before.follows_paragraph(0)
                        && row > 0
                        && !language::is_blank_row(&snapshot, row - 1),
                )
            } else {
                1
            };
            let text = eol.repeat(lines);
            self.replace_at(start..start, &text, self.cursor + text.chars().count(), cx);
            return;
        }
        let context = projection.rich.block;
        if !self.source_mode
            && context.fence == Some(language::FenceRole::Open)
            && context.closed_fence
        {
            if let Some((position, container, eol)) =
                self.empty_code_body(&(self.cursor..self.cursor))
            {
                self.replace_at(
                    position..position,
                    &format!("{container}{eol}"),
                    position + container.chars().count(),
                    cx,
                );
                self.reveal_cursor();
                cx.notify();
                return;
            }
            self.cursor = self.visual_edge(row + 1, false);
            self.anchor = self.cursor;
            self.reveal_cursor();
            cx.notify();
            return;
        }
        if !self.source_mode && self.cursor >= self.visual_edge(row, true) {
            self.cursor = self.line_end(row);
            self.anchor = self.cursor;
        }
        let source = line_window(&snapshot, row, 0);
        let start = snapshot.rope.line_to_byte(row);
        let cursor = snapshot.rope.char_to_byte(self.cursor) - start;
        // An unterminated final item inherits the preceding line's EOL.
        let eol_row = if row > 0 && row + 1 == snapshot.rope.len_lines() {
            row - 1
        } else {
            row
        };
        let line = snapshot.rope.line(eol_row);
        let eol = if line.len_chars() >= 2 && line.char(line.len_chars() - 2) == '\r' {
            "\r\n"
        } else {
            "\n"
        };
        if cursor > source.len() {
            self.replace(self.selection(), eol, cx);
            return;
        }
        if self.formula_newline(&snapshot, row, &source, cursor, eol, cx) {
            return;
        }
        let context = if self.pending_fence == Some(snapshot.rope.line_to_char(row)) {
            context
        } else {
            let mut context = self
                .display_analysis(&snapshot)
                .and_then(|a| a.row(row))
                .filter(|rich| !rich.block.unverified)
                .map(|r| r.block.clone())
                .unwrap_or_else(|| self.fence_input_context(&snapshot, row));
            if context.unverified {
                self.replace(self.selection(), eol, cx);
                self.reveal_cursor();
                return;
            }
            if !context.closed_fence {
                context.fence = None;
            }
            context
        };
        let code_edit = if context.in_fence && context.fence.is_none() {
            let info = context
                .fence_lines
                .as_ref()
                .map(|lines| {
                    let opening = line_window(&snapshot, lines.start, 0);
                    language::FenceMarker::parse(&opening)
                        .map(|fence| opening[fence.info].to_string())
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            // Never parse a truncated body as though it started outside a
            // multiline string. Oversized/unproven blocks use plain indentation.
            let body = context.fence_lines.as_ref().and_then(|lines| {
                if !context.closed_fence || row <= lines.start || row + 1 >= lines.end {
                    return None;
                }
                let begin = snapshot.rope.line_to_byte(lines.start + 1);
                let end = snapshot.rope.line_to_byte(lines.end - 1);
                (end.saturating_sub(begin) <= language::MAX_INDENT_BYTES).then(|| {
                    let mut body = String::new();
                    for previous in lines.start + 1..row {
                        let line = snapshot.rope.line(previous).to_string();
                        let prefix = BlockPrefix::parse(&line);
                        let skip = context
                            .quote_depth
                            .checked_sub(1)
                            .and_then(|i| prefix.quote_markers.get(i))
                            .map_or(0, |r| r.end);
                        body.push_str(&line[skip..]);
                    }
                    let offset = body.len();
                    body.push_str(&source);
                    // Include the remaining body for reliable recovery of
                    // incomplete statements and multiline literals.
                    let current_end = snapshot.rope.line_to_byte(row) + source.len();
                    let next = snapshot.rope.line_to_byte(row + 1);
                    body.push_str(&snapshot.rope.byte_slice(current_end..next).to_string());
                    for following in row + 1..lines.end - 1 {
                        let line = snapshot.rope.line(following).to_string();
                        let prefix = BlockPrefix::parse(&line);
                        let skip = context
                            .quote_depth
                            .checked_sub(1)
                            .and_then(|i| prefix.quote_markers.get(i))
                            .map_or(0, |r| r.end);
                        body.push_str(&line[skip..]);
                    }
                    (body, offset)
                })
            });
            let syntax_info = if body.is_some() { &info } else { "" };
            let (body, offset) = body.unwrap_or_else(|| (source.clone(), 0));
            let settings = settings::get(cx);
            let width = usize::from(settings.tab_size);
            let mut edit = language::code_newline_edit(
                &body,
                offset + cursor,
                syntax_info,
                context.quote_depth,
                width,
                &settings.code_indent_style.unit(width),
                eol,
            );
            edit.range.start -= offset;
            edit.range.end -= offset;
            Some(edit)
        } else {
            None
        };
        let mut edit = code_edit
            .or_else(|| {
                if !self.source_mode && !context.in_fence && cursor == source.len() {
                    language::table_from_header(&source, eol)
                } else {
                    None
                }
            })
            .or_else(|| {
                paragraph_on_enter
                    .then(|| self.plan_paragraph_newline(&snapshot, row, &context, cursor))
                    .flatten()
            })
            .unwrap_or_else(|| newline_edit(&source, cursor, &context, eol));
        let range = snapshot.rope.byte_to_char(start + edit.range.start)
            ..snapshot.rope.byte_to_char(start + edit.range.end);
        let caret = range.start + edit.text[..edit.caret].chars().count();
        if context.fence == Some(language::FenceRole::Open)
            && !context.closed_fence
            && range.end == snapshot.rope.len_chars()
        {
            edit.text.push_str(eol);
        }
        self.replace_at(range, &edit.text, caret, cx);
        if paragraph_on_enter {
            self.advance_past_line_separator(cx);
        }
        self.reveal_cursor();
        self.request_analysis(false);
    }

    /// Shared paragraph separators for Enter and Vim's open-line commands.
    /// Positions and caret are UTF-8 bytes, like `language::newline_edit`.
    pub(super) fn plan_paragraph_newline(
        &self,
        snapshot: &text::Snapshot,
        row: usize,
        context: &BlockContext,
        cursor: usize,
    ) -> Option<language::LineEdit> {
        let source = line_window(snapshot, row, 0);
        let block_prefix = BlockPrefix::parse(&source);
        let top_level_heading = (context.heading > 0 || block_prefix.heading.is_some())
            && block_prefix.list.is_none()
            && context.list_depth == 0
            && context.quote_depth == 0
            && context.setext_underline_row.is_none();
        let after_prose_newline = row > 0
            && context.flow.before == language::RowBoundary::None
            && language::is_blank_row(snapshot, row)
            && !language::is_blank_row(snapshot, row - 1)
            && {
                let previous = self.edit_block_context(snapshot, row - 1);
                previous.flow.paragraph && previous.quote_depth == 0
            };
        if context.in_fence
            || !((context.flow.paragraph && block_prefix.alert.is_none())
                || after_prose_newline
                || (top_level_heading && cursor == source.len()))
        {
            return None;
        }
        let prefix = quote_continuation(snapshot, &source, context);
        let reuse_final_line = (context.flow.paragraph || top_level_heading)
            && cursor == source.len()
            && !source.trim().is_empty()
            && row + 2 == snapshot.rope.len_lines()
            && (snapshot.rope.line(row + 1).len_chars() == 0
                || language::is_container_blank(snapshot, row + 1, context.quote_depth));
        let end = if reuse_final_line {
            snapshot.rope.len_bytes() - snapshot.rope.line_to_byte(row)
        } else {
            cursor
        };
        let before_caret = if after_prose_newline { 1 } else { 2 };
        let separator_after = cursor == source.len()
            && context.flow.paragraph
            && context.list_depth == 0
            && row + 1 < snapshot.rope.len_lines()
            && starts_block_after_prose(
                snapshot,
                row + 1,
                &self.edit_block_context(snapshot, row + 1),
                context.quote_depth,
            );
        let eol = self.vim_eol_at(snapshot.rope.line_to_char(row));
        let newline = format!("{eol}{prefix}");
        Some(language::LineEdit {
            range: cursor..end,
            caret: newline.len() * before_caret,
            text: newline.repeat(before_caret + usize::from(separator_after)),
        })
    }

    fn paragraph_break_on_enter(&self) -> bool {
        self.uses_block_spacing() && matches!(self.vim.mode(), None | Some(vim::Mode::Insert))
    }

    pub(crate) fn format_inline(&mut self, marker: &'static str, cx: &mut Context<Self>) {
        let range = self.inline_format_range();
        let edit = self.inline_marker_edit(&range, marker);
        let empty_bold = range.is_empty() && marker == "**" && edit.text == "****";
        self.apply_inline_marker_edit(edit, range.len(), false, cx);
        if empty_bold {
            self.empty_bold = Some((self.buffer.snapshot().revision, self.cursor));
        }
    }

    pub(super) fn inline_format_range(&self) -> Range<usize> {
        let mut range = self.selection();
        if range.is_empty() {
            let position = self.rendered_caret(range.start);
            range = position..position;
        }
        range
    }

    /// The caret offset marks the start of the content inside the replacement.
    pub(super) fn inline_marker_edit(&self, range: &Range<usize>, marker: &str) -> CursorEdit {
        let marker_len = marker.chars().count();
        let rope = self.buffer.rope();
        let text = rope.slice(range.clone()).to_string();
        if range.start >= marker_len
            && range.end + marker_len <= rope.len_chars()
            && rope.slice(range.start - marker_len..range.start) == marker
            && rope.slice(range.end..range.end + marker_len) == marker
        {
            CursorEdit::with_caret(range.start - marker_len..range.end + marker_len, text, 0)
        } else {
            CursorEdit::with_caret(range.clone(), format!("{marker}{text}{marker}"), marker_len)
        }
    }

    pub(super) fn apply_inline_marker_edit(
        &mut self,
        edit: CursorEdit,
        selection_len: usize,
        reversed: bool,
        cx: &mut Context<Self>,
    ) {
        let start = edit.range.start + edit.caret;
        self.replace(edit.range, &edit.text, cx);
        (self.anchor, self.cursor) = if reversed {
            (start + selection_len, start)
        } else {
            (start, start + selection_len)
        };
        self.adopt_host_selection();
        self.reveal_cursor();
        cx.notify();
    }

    pub(crate) fn set_heading(&mut self, level: usize, cx: &mut Context<Self>) {
        self.format_paragraph(crate::formatting::Paragraph::Heading(level), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::Editor;
    use gpui::TestAppContext;

    #[gpui::test]
    fn stored_four_star_rule_is_not_an_empty_bold_draft(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, "****", cx));
        visual.update(|_, cx| {
            editor.update(cx, |e, cx| {
                e.source_mode = true;
                (e.anchor, e.cursor) = (2, 2);
                e.toggle_mode(cx);
                assert_eq!(e.rendered_rule(e.cursor), Some(0..4));
                assert_eq!(e.cursor, 0);
            });
        });
    }

    #[gpui::test]
    fn empty_inline_formats_keep_caret_inside_and_accept_text(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            for marker in ["**", "*", "`"] {
                for prefix in ["", "正文 "] {
                    let (editor, visual) =
                        cx.add_window_view(|_, cx| Editor::with_contents(None, prefix, cx));
                    visual.update(|_, cx| {
                        editor.update(cx, |e, cx| {
                            e.source_mode = source_mode;
                            e.cursor = prefix.chars().count();
                            e.anchor = e.cursor;
                            e.format_inline(marker, cx);
                            assert_eq!(
                                e.buffer.rope().to_string(),
                                format!("{prefix}{marker}{marker}")
                            );
                            assert_eq!(e.cursor, prefix.chars().count() + marker.len());
                            assert!(e.selection().is_empty());
                            assert_eq!(e.rendered_caret(e.cursor), e.cursor);
                            assert!(!e.project_row(0, 0).1.rule);
                            // Toggling an empty pair off must not introduce text.
                            e.format_inline(marker, cx);
                            assert_eq!(e.buffer.rope().to_string(), prefix);
                            e.format_inline(marker, cx);
                            e.insert_text("中文", cx);
                            assert_eq!(
                                e.buffer.rope().to_string(),
                                format!("{prefix}{marker}中文{marker}")
                            );
                            e.anchor = prefix.chars().count() + marker.len();
                            e.cursor = e.anchor + 2;
                            e.format_inline(marker, cx);
                            assert_eq!(e.buffer.rope().to_string(), format!("{prefix}中文"));
                            e.format_inline(marker, cx);
                            assert_eq!(
                                e.buffer.rope().to_string(),
                                format!("{prefix}{marker}中文{marker}")
                            );
                        });
                    });
                    visual.update(|window, _| window.remove_window());
                }
            }
        }
    }

    #[gpui::test]
    fn inserted_table_has_empty_headers_and_accepts_text(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let (editor, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
            visual.update(|_, cx| {
                editor.update(cx, |e, cx| {
                    e.source_mode = source_mode;
                    e.insert_table(cx);
                    assert_eq!(
                        e.buffer.rope().to_string(),
                        "|  |  |\n| --- | --- |\n|  |  |\n"
                    );
                    assert!(e.selection().is_empty());
                    e.insert_text("标题", cx);
                    let expected = if source_mode {
                        "| 标题 |  |\n| --- | --- |\n|  |  |\n"
                    } else {
                        "|  标题|  |\n| --- | --- |\n|  |  |\n"
                    };
                    assert_eq!(e.buffer.rope().to_string(), expected);
                });
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn delete_at_list_marker_edits_the_marker_or_previous_newline(cx: &mut TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            for marker in ["- ", "* ", "1. ", "22) "] {
                for backward in [false, true] {
                    let source = format!("前文{eol}{marker}正文");
                    let (editor, visual) = cx.add_window_view(|window, cx| {
                        let mut e = Editor::with_contents(None, &source, cx);
                        e.cursor = e.buffer.rope().line_to_char(1);
                        e.anchor = e.cursor;
                        window.focus(&e.focus, cx);
                        e
                    });
                    visual.draw(
                        gpui::point(gpui::px(0.), gpui::px(0.)),
                        gpui::size(gpui::px(1000.), gpui::px(600.)),
                        |_, _| editor.clone().into_any_element(),
                    );
                    visual.simulate_keystrokes(if backward { "backspace" } else { "delete" });
                    visual.update(|_, cx| {
                        assert_eq!(
                            editor.read(cx).buffer.rope().to_string(),
                            if backward {
                                format!("前文{marker}正文")
                            } else {
                                format!("前文{eol}正文")
                            }
                        );
                    });
                    visual.simulate_keystrokes("ctrl-z");
                    visual.update(|_, cx| {
                        assert_eq!(editor.read(cx).buffer.rope().to_string(), source);
                    });
                }
            }
        }
    }

    #[gpui::test]
    fn headings_stay_rendered_and_backspace_removes_only_the_heading(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for level in 1..=6 {
            for container in ["", "> ", "- "] {
                for body in ["", "中文", "**中文**"] {
                    let source = format!("{container}{} {body}", "#".repeat(level));
                    let (editor, visual) =
                        cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
                    visual.update(|_, cx| {
                        editor.update(cx, |e, cx| {
                            e.vim.set_mode(Some(crate::vim::Mode::Normal));
                            e.cursor = e.visual_edge(0, false);
                            e.anchor = e.cursor;
                            let p = e.project_row(0, 0).1;
                            assert_eq!(p.rich.text, if body.is_empty() { "" } else { "中文" });
                            assert_eq!(e.rendered_caret(0), e.cursor);
                            if !body.is_empty() {
                                let first = e.cursor;
                                e.cursor = e.visual_step(true);
                                assert!(e.cursor > first);
                                assert_eq!(e.visual_step(false), first);
                                e.cursor = first;
                            }
                            // A list now has a separate stop before its marker.
                            // Heading deletion is tested at the heading body.
                            e.cursor = e.buffer.rope().byte_to_char(p.display_to_source(0));
                            e.anchor = e.cursor;
                            e.visual_delete(true, cx);
                            let expected = format!("{container}{body}");
                            assert_eq!(e.buffer.rope().to_string(), expected);
                            assert!(e.buffer.undo());
                            assert_eq!(e.buffer.rope().to_string(), source);
                            assert!(e.buffer.redo());
                            assert_eq!(e.buffer.rope().to_string(), expected);
                        });
                    });
                    visual.update(|window, _| window.remove_window());
                }
            }
        }
    }

    #[gpui::test]
    fn live_preview_is_hidden_only_in_vim_normal(cx: &mut TestAppContext) {
        use crate::vim::Mode;
        cx.update(theme::init);
        let source = "前 **bold** *emphasis* `code` [link](https://zed.dev)";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.update(|_, cx| {
            editor.update(cx, |e, _| {
                for mode in [
                    None,
                    Some(Mode::Normal),
                    Some(Mode::Insert),
                    Some(Mode::Visual),
                    Some(Mode::VisualLine),
                ] {
                    e.vim.set_mode(mode);
                    for fragment in [
                        "**bold**",
                        "*emphasis*",
                        "`code`",
                        "[link](https://zed.dev)",
                    ] {
                        let start = source.find(fragment).unwrap();
                        e.cursor = e.buffer.rope().byte_to_char(start + 2);
                        e.anchor = e.cursor;
                        let p = e.project_row(0, 0).1;
                        assert_eq!(p.rich.text.contains(fragment), mode != Some(Mode::Normal));
                    }
                    e.cursor = 0;
                    e.anchor = 0;
                    assert_eq!(
                        e.project_row(0, 0).1.rich.text,
                        "前 bold emphasis code link"
                    );
                }
                e.source_mode = true;
                assert_eq!(e.project_row(0, 0).1.rich.text, source);
            });
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn vim_transitions_reveal_and_hide_inline_source_without_editing(cx: &mut TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let source = "**bold** after";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
        for (keys, expected) in [
            ("", "**bold** after"),
            ("f6", "bold after"),
            ("i", "**bold** after"),
            ("escape", "bold after"),
            ("v", "**bold** after"),
            ("escape", "bold after"),
            ("f6", "**bold** after"),
            ("ctrl-end", "bold after"),
        ] {
            if !keys.is_empty() {
                visual.simulate_keystrokes(keys);
            }
            visual.draw(
                gpui::point(gpui::px(0.), gpui::px(0.)),
                gpui::size(gpui::px(1000.), gpui::px(600.)),
                |_, _| editor.clone().into_any_element(),
            );
            visual.update(|_, cx| {
                let e = editor.read(cx);
                assert_eq!(e.project_row(0, 0).1.rich.text, expected, "{keys}");
                assert_eq!(e.painted[0].projection.rich.text, expected, "{keys}");
                assert_eq!(e.buffer.rope().to_string(), source);
            });
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn typing_hashes_in_a_heading_keeps_content_and_caret_visible(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        visual.update(|_, cx| {
            editor.update(cx, |e, cx| {
                for (text, visible) in [
                    ("#", "#"),
                    (" ", ""),
                    ("#", "#"),
                    ("#", "##"),
                    (" ", "## "),
                    ("中", "## 中"),
                    (" ", "## 中 "),
                    ("#", "## 中 #"),
                ] {
                    e.insert_text(text, cx);
                    let p = e.project_row(0, 0).1;
                    assert_eq!(p.rich.text, visible);
                    assert_eq!(
                        p.display_to_source(visible.len()),
                        e.buffer.rope().char_to_byte(e.cursor)
                    );
                }
                assert_eq!(e.buffer.rope().to_string(), "# ## 中 #");
            });
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn heading_typing_enter_and_source_mode_keep_markdown(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        visual.update(|_, cx| {
            editor.update(cx, |e, cx| {
                for (text, visible) in [
                    ("#", "#"),
                    ("#", "##"),
                    (" ", ""),
                    ("中", "中"),
                    ("文", "中文"),
                ] {
                    e.insert_text(text, cx);
                    let p = e.project_row(0, 0).1;
                    assert_eq!(p.rich.text, visible);
                    assert_eq!(
                        p.display_to_source(visible.len()),
                        e.buffer.rope().char_to_byte(e.cursor)
                    );
                }
                assert_eq!(e.buffer.rope().to_string(), "## 中文");
                assert_eq!(e.project_row(0, 0).1.rich.text, "中文");
                e.visual_delete(true, cx);
                assert_eq!(e.buffer.rope().to_string(), "## 中");
                e.insert_text("文", cx);
                e.insert_newline(cx);
                e.insert_text("正文", cx);
                assert_eq!(e.buffer.rope().to_string(), "## 中文\n\n正文");
                e.cursor = 0;
                e.anchor = 0;
                e.toggle_mode(cx);
                assert_eq!(e.project_row(0, 0).1.rich.text, "## 中文");
                e.cursor = 3;
                e.anchor = 3;
                e.visual_delete(true, cx);
                assert_eq!(e.buffer.rope().to_string(), "##中文\n\n正文");
            });
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn enter_in_header_creates_missing_body_line(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            for fence in ["```", "~~~~"] {
                for after in ["", "\nafter"] {
                    let source = format!("{fence}rust{eol}{fence}{after}");
                    let (editor, visual) =
                        cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
                    visual.update(|_, cx| {
                        editor.update(cx, |e, cx| {
                            e.cursor = e.line_end(0);
                            e.anchor = e.cursor;
                            e.insert_newline(cx);
                            let expected = format!("{fence}rust{eol}{eol}{fence}{after}");
                            assert_eq!(e.buffer.rope().to_string(), expected);
                            assert_eq!(e.cursor, e.buffer.rope().line_to_char(1));
                            assert!(e.selection().is_empty());
                            // An existing empty body is entered, not duplicated.
                            e.cursor = e.line_end(0);
                            e.anchor = e.cursor;
                            e.insert_newline(cx);
                            assert_eq!(e.buffer.rope().to_string(), expected);
                            e.insert_text("X", cx);
                            assert_eq!(
                                e.buffer.rope().to_string(),
                                format!("{fence}rust{eol}X{eol}{fence}{after}")
                            );
                        })
                    });
                }
            }
        }
    }

    #[gpui::test]
    fn typed_fence_stays_source_until_enter(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, "", cx));
        visual.update(|_, cx| {
            editor.update(cx, |e, cx| {
                for _ in 0..3 {
                    e.insert_text("`", cx);
                }
                assert_eq!(e.buffer.rope().to_string(), "```");
                let projection = e.project_row(0, 0).1;
                assert_eq!(projection.placeholder, None);
                assert_eq!(projection.rich.text, "```");
                assert!(!projection.rich.code);
                assert_eq!(projection.rich.spans[0].style, language::Style::Comment);
                assert_eq!(projection.source_to_display(e.cursor), 3);
                assert_eq!(e.visual_edge(0, false), 0);
                assert_eq!(e.visual_edge(0, true), 3);
                assert_eq!(e.cursor, 3);
                e.insert_newline(cx);
                assert_eq!(e.buffer.rope().to_string(), "```\n\n```\n");
                assert_eq!(e.cursor, 4);
                e.insert_text("let x = 1;", cx);
                assert_eq!(e.buffer.rope().to_string(), "```\nlet x = 1;\n```\n");
                assert!(e.project_row(2, 0).1.rich.text.is_empty());
                let outside = e.visual_step(true);
                e.move_cursor(outside, false, cx);
                assert_eq!(e.cursor, e.buffer.rope().len_chars());
                e.insert_text("after", cx);
                assert_eq!(e.buffer.rope().to_string(), "```\nlet x = 1;\n```\nafter");
            })
        });
    }

    #[gpui::test]
    fn backspace_after_code_selects_then_replaces_block(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            for body in ["hello世界", ""] {
                for after in ["", "后续文字", "# heading"] {
                    let source = format!("```rust{eol}{body}{eol}```{eol}{after}");
                    let (editor, visual) =
                        cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
                    visual.update(|_, cx| {
                        editor.update(cx, |e, cx| {
                            e.cursor = e.buffer.rope().line_to_char(3);
                            e.cursor = e.visual_edge(3, false);
                            e.anchor = e.cursor;
                            let after = if after == "# heading" {
                                e.visual_delete(true, cx);
                                assert_eq!(
                                    e.buffer.rope().to_string(),
                                    format!("```rust{eol}{body}{eol}```{eol}heading")
                                );
                                "heading"
                            } else {
                                after
                            };
                            let before = e.buffer.rope().to_string();
                            e.visual_delete(true, cx);
                            assert_eq!(e.buffer.rope().to_string(), before);
                            assert_eq!(e.selection(), 0..e.buffer.rope().line_to_char(3));
                            e.insert_text("X", cx);
                            assert_eq!(e.buffer.rope().to_string(), format!("X{after}"));
                        })
                    });
                }
            }
        }
    }

    #[gpui::test]
    fn first_body_backspace_selects_then_deletes_or_replaces_block(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (replacement, backward) in [(None, false), (None, true), (Some("替换"), false)] {
            let (editor, visual) = cx.add_window_view(|_, cx| {
                Editor::with_contents(None, "```rust\nhello\n```\nafter", cx)
            });
            visual.update(|_, cx| {
                editor.update(cx, |e, cx| {
                    e.cursor = 8;
                    e.anchor = 8;
                    e.visual_delete(true, cx);
                    assert_eq!(e.selection(), 0..18);
                    assert_eq!(e.buffer.rope().to_string(), "```rust\nhello\n```\nafter");
                    if let Some(text) = replacement {
                        e.insert_text(text, cx);
                        assert_eq!(e.buffer.rope().to_string(), "替换after");
                    } else {
                        e.visual_delete(backward, cx);
                        assert_eq!(e.buffer.rope().to_string(), "after");
                    }
                })
            });
        }
    }

    #[gpui::test]
    fn backspace_selects_code_with_different_fences(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            for fence in ["```", "~~~~"] {
                for after in ["", "后面的文字🙂", "\nnext"] {
                    let source = format!("{fence}rust{eol}hello{eol}{fence}{eol}{after}");
                    let (editor, visual) =
                        cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
                    visual.update(|_, cx| {
                        editor.update(cx, |e, cx| {
                            e.cursor = e.buffer.rope().line_to_char(3);
                            e.anchor = e.cursor;
                            e.visual_delete(true, cx);
                            assert_eq!(e.buffer.rope().to_string(), source);
                            assert_eq!(e.selection(), 0..e.buffer.rope().line_to_char(3));
                            e.visual_delete(true, cx);
                            assert_eq!(e.buffer.rope().to_string(), after);
                        })
                    });
                }
            }
        }
    }

    #[gpui::test]
    fn backspace_after_atomic_blocks_selects_then_deletes(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for block in [
            "```rust\n世界\n```\n",
            "```mermaid\ngraph TD; A-->B\n```\n",
            "![图片](missing.png)\n",
            "| A | B |\n| --- | --- |\n| 一 | 二 |\n",
        ] {
            for eol in ["\n", "\r\n"] {
                for after in ["", "后续文字", "# heading"] {
                    let block = block.replace('\n', eol);
                    let prefix = format!("before{eol}");
                    let source = format!("{prefix}{block}{after}");
                    let (editor, visual) =
                        cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
                    visual.update(|_, cx| {
                        editor.update(cx, |e, cx| {
                            let end = prefix.chars().count() + block.chars().count();
                            e.cursor = end;
                            let row = e.buffer.rope().char_to_line(end);
                            e.cursor = e.visual_edge(row, false);
                            e.anchor = e.cursor;
                            let after = if after == "# heading" {
                                e.visual_delete(true, cx);
                                assert_eq!(
                                    e.buffer.rope().to_string(),
                                    format!("{prefix}{block}heading")
                                );
                                "heading"
                            } else {
                                after
                            };
                            let before = e.buffer.rope().to_string();
                            e.visual_delete(true, cx);
                            assert_eq!(e.buffer.rope().to_string(), before);
                            assert_eq!(e.selection(), prefix.chars().count()..end);
                            e.visual_delete(true, cx);
                            assert_eq!(e.buffer.rope().to_string(), format!("{prefix}{after}"));
                        });
                    });
                }
            }
        }
    }

    #[gpui::test]
    fn backspace_line_join_preserves_plain_text_and_source_mode(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (source, row, source_mode, expected) in [
            ("before\nafter", 1, false, "beforeafter"),
            (
                "```rust\nhello\n```\nafter",
                3,
                true,
                "```rust\nhello\n```after",
            ),
        ] {
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
            visual.update(|_, cx| {
                editor.update(cx, |e, cx| {
                    e.source_mode = source_mode;
                    e.cursor = e.buffer.rope().line_to_char(row);
                    e.anchor = e.cursor;
                    e.visual_delete(true, cx);
                    assert_eq!(e.buffer.rope().to_string(), expected);
                })
            });
        }
    }

    #[gpui::test]
    fn exiting_trailing_code_preserves_line_endings_and_source_mode(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            let source = format!("```rust{eol}hello{eol}```");
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
            visual.update(|_, cx| {
                editor.update(cx, |e, cx| {
                    e.cursor = e.line_end(1);
                    e.anchor = e.cursor;
                    e.source_mode = true;
                    assert!(!e.exit_trailing_code_block(cx));
                    e.source_mode = false;
                    e.anchor -= 1;
                    assert!(!e.exit_trailing_code_block(cx));
                    e.anchor = e.cursor;
                    assert!(e.exit_trailing_code_block(cx));
                    assert_eq!(e.buffer.rope().to_string(), format!("{source}{eol}"));
                    assert_eq!(e.cursor, e.buffer.rope().len_chars());
                    assert!(!e.exit_trailing_code_block(cx));
                })
            });
        }
    }

    #[gpui::test]
    fn pairing_preserves_crlf_and_source_mode(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) =
            cx.add_window_view(|_, cx| Editor::with_contents(None, "\r\nafter", cx));
        visual.update(|_, cx| {
            editor.update(cx, |e, cx| {
                e.insert_text("```", cx);
                assert_eq!(e.buffer.rope().to_string(), "```\r\nafter");
                e.insert_newline(cx);
                assert_eq!(e.buffer.rope().to_string(), "```\r\n\r\n```\r\nafter");
            })
        });
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, "", cx));
        visual.update(|_, cx| {
            editor.update(cx, |e, cx| {
                e.source_mode = true;
                e.insert_text("```", cx);
                assert_eq!(e.buffer.rope().to_string(), "```");
                assert_eq!(e.project_row(0, 0).1.rich.text, "```");
            })
        });
    }
}
