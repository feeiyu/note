//! Compact fenced-code controls and a language picker independent of body layout.
use super::*;
use crate::surface::PaintedRow;
use gpui::prelude::*;

// The copy control overlays the block without reserving text layout space.
const COPY_MARGIN: f32 = 6.;
const LANGUAGE_WIDTH: f32 = 112.;
const LANGUAGE_HEIGHT: f32 = 20.;

fn language_choices(query: &str) -> Vec<&'static str> {
    let query = query.to_ascii_lowercase();
    let mut choices = language::code_language_choices(&query);
    if !query.is_empty() && "mermaid".contains(&query) {
        choices.push("mermaid");
    }
    choices.sort_by_key(|s| (*s != query, !s.starts_with(&query)));
    choices
}

pub(crate) struct LanguagePicker {
    pub(super) lines: Range<usize>,
    range: Range<usize>,
    return_cursor: usize,
    return_anchor: usize,
    selected: Option<usize>,
    scroll: ScrollHandle,
}

/// Adjacent fences retain one blank editable row; otherwise only the body is visible.
pub fn hidden_fence(block: &language::BlockContext) -> bool {
    block.closed_fence
        && match (&block.fence, &block.fence_lines) {
            (Some(language::FenceRole::Close), _) => true,
            (Some(language::FenceRole::Open), Some(lines)) => lines.len() > 2,
            _ => false,
        }
}

impl PaintedRow {
    pub(crate) fn code_first(&self) -> bool {
        let block = &self.projection.rich.block;
        self.column == 0
            && block.closed_fence
            && block
                .fence_lines
                .as_ref()
                .is_some_and(|lines| self.row == lines.start + usize::from(lines.len() > 2))
    }

    pub(crate) fn code_copy_bounds(&self, style: &theme::DocumentStyle) -> Option<Bounds<Pixels>> {
        if !self.code_first() {
            return None;
        }
        let bounds = self.code_background_bounds(style);
        let margin = px(COPY_MARGIN);
        // The first visible row anchors the block's top edge; its text height must
        // not size or clip a control that belongs to the whole block.
        let side = px(20.).min((bounds.size.width - margin * 2.).max(px(0.)));
        Some(Bounds::new(
            point(bounds.right() - margin - side, bounds.top() + margin),
            size(side, side),
        ))
    }

    pub(crate) fn code_language_bounds(
        &self,
        style: &theme::DocumentStyle,
        scale: f32,
    ) -> Option<Bounds<Pixels>> {
        if !self.code_last {
            return None;
        }
        let block = self.code_background_bounds(style);
        // The external overlay never contributes to the block's measured spacing.
        let width = px(LANGUAGE_WIDTH * scale).min(block.size.width);
        Some(Bounds::new(
            point(block.right() - width, block.bottom() + px(2. * scale)),
            size(width, px(LANGUAGE_HEIGHT * scale)),
        ))
    }
}

fn language_label(
    value: &str,
    scale: f32,
    pending: Option<(usize, &str)>,
    theme: &theme::Theme,
    window: &mut Window,
    cx: &App,
) -> editor_layout::TextLayout {
    let display = if value.is_empty() && pending.is_none() {
        i18n::t!("editor.code_plain_text")
    } else {
        value
    };
    editor_layout::TextLayout::label(
        display,
        px(LANGUAGE_HEIGHT * scale),
        scale,
        pending,
        theme,
        window,
        cx,
    )
}

impl markdown_paint::MarkdownRenderer<'_> {
    /// The read-only footer uses the editor label without the language picker.
    pub fn code_language(
        &self,
        value: &str,
        color: Hsla,
        window: &mut Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let mut theme = *self.theme;
        theme.muted = u32::from(Rgba::from(color)) >> 8;
        let label = language_label(value, 1., None, &theme, window, cx);
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let x = ((bounds.size.width - label.unwrapped_width()) / 2.).max(px(4.));
                window.paint_quad(
                    fill(
                        bounds,
                        rgb(theme.code_block).blend(color.opacity(0.15).into()),
                    )
                    .corner_radii(px(4.)),
                );
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    label.paint_text(bounds.origin + point(x, px(0.)), window, cx);
                });
            },
        )
        .w(px(LANGUAGE_WIDTH))
        .h(px(LANGUAGE_HEIGHT))
    }
}

impl Editor {
    pub(crate) fn code_language_scale(&self) -> f32 {
        self.embedded_zoom() as f32
    }

    /// A whole object selection may include its trailing newline, but no
    /// characters belonging to the next block.
    pub(crate) fn selected_code_block(&self) -> Option<Range<usize>> {
        let selection = self.selection();
        if self.source_mode || selection.is_empty() {
            return None;
        }
        let rope = self.buffer.rope();
        let row = rope.char_to_line(selection.start);
        let block = self.project_row(row, 0).1.rich.block;
        let lines = block.fence_lines?;
        let end = if lines.end < rope.len_lines() {
            rope.line_to_char(lines.end)
        } else {
            rope.len_chars()
        };
        (block.closed_fence
            && selection.start == rope.line_to_char(lines.start)
            && selection.end >= self.line_end(lines.end - 1)
            && selection.end <= end)
            .then_some(lines)
    }

    /// The footer is a view of this source range, never a second text buffer.
    pub(crate) fn code_language_range(&self) -> Option<Range<usize>> {
        self.code_language
            .as_ref()
            .map(|picker| picker.range.clone())
    }

    pub(crate) fn rebase_code_language(&mut self, before: &text::Snapshot, edit: &text::InputEdit) {
        let Some(picker) = &mut self.code_language else {
            return;
        };
        let start = before.rope.byte_to_char(edit.start_byte);
        let old_end = before.rope.byte_to_char(edit.old_end_byte);
        let new_end = self.buffer.rope().byte_to_char(edit.new_end_byte);
        if start < picker.range.start
            || old_end > picker.range.end
            || edit.new_end_position.row != edit.start_position.row
        {
            self.code_language = None;
            return;
        }
        picker.range.end = new_end + (picker.range.end - old_end);
        for position in [&mut picker.return_cursor, &mut picker.return_anchor] {
            if *position >= old_end {
                *position = new_end + (*position - old_end);
            }
        }
        picker.selected = None;
    }

    pub(crate) fn language_clip(&self, range: Range<usize>) -> Range<usize> {
        self.code_language_range().map_or(range.clone(), |field| {
            range.start.clamp(field.start, field.end)..range.end.clamp(field.start, field.end)
        })
    }

    pub(super) fn syntax_snapshot(&self, source: &text::Snapshot) -> text::Snapshot {
        let mut syntax = source.clone();
        self.mask_pending_fence(&mut syntax);
        syntax
    }

    /// A draft is editable text, not an opener that can consume a later
    /// block's closing delimiter. Break the run in the syntax snapshot only;
    /// one ASCII substitution preserves every byte, character and row offset.
    pub(super) fn mask_pending_fence(
        &self,
        snapshot: &mut text::Snapshot,
    ) -> Option<text::InputEdit> {
        let start = self.pending_fence?;
        let row = snapshot.rope.try_char_to_line(start).ok()?;
        if snapshot.rope.line_to_char(row) != start {
            return None;
        }
        let source = language::line_window(snapshot, row, 0);
        let marker = language::FenceMarker::parse(&source)?;
        let start_byte = snapshot.rope.line_to_byte(row) + marker.start;
        let at = snapshot.rope.byte_to_char(start_byte);
        snapshot.rope.remove(at..at + 1);
        snapshot.rope.insert(at, "x");
        let end = text::point(&snapshot.rope, start_byte + 1);
        Some(text::InputEdit {
            start_byte,
            start_position: text::point(&snapshot.rope, start_byte),
            old_end_byte: start_byte + 1,
            old_end_position: end,
            new_end_byte: start_byte + 1,
            new_end_position: end,
        })
    }

    fn pending_fence_input(&self) -> Option<Range<usize>> {
        if self.source_mode || !self.selection().is_empty() {
            return None;
        }
        let rope = self.buffer.rope();
        let row = rope.char_to_line(self.cursor);
        let start = rope.line_to_char(row);
        if self.cursor != self.line_end(row) || rope.line(row).len_chars() > language::ROW_CHARS {
            return None;
        }
        let snapshot = self.buffer.snapshot();
        let source = language::line_window(&snapshot, row, 0);
        let marker = language::FenceMarker::parse(&source)?;
        if self.input_formula_at(&snapshot, row).is_some() {
            return None;
        }
        if self.pending_fence != Some(start) {
            let block = self.fence_input_context(&snapshot, row);
            if block.closed_fence || block.fence != Some(language::FenceRole::Open) {
                return None;
            }
        }
        Some(
            start + source[..marker.info.start].chars().count()
                ..start + source[..marker.info.end].chars().count(),
        )
    }

    fn language_completion(&self) -> Option<(Range<usize>, Vec<&'static str>, Option<usize>)> {
        let range = self
            .code_language_range()
            .or_else(|| self.pending_fence_input())?;
        let choices = if self.vim.mode() == Some(vim::Mode::Insert)
            && self.code_language.is_some()
            && self.selection() == range
        {
            // In Insert mode a fully selected value is a navigation stop,
            // not a completion query.
            Vec::new()
        } else {
            let query = self.buffer.rope().slice(range.clone()).to_string();
            language_choices(query.trim())
        };
        let selected = self
            .code_language
            .as_ref()
            .map_or(self.fence_completion, |picker| picker.selected)
            .filter(|index| *index < choices.len())
            .or((!choices.is_empty()).then_some(0));
        Some((range, choices, selected))
    }

    pub(crate) fn confirm_pending_fence(&mut self, cx: &mut Context<Self>) -> bool {
        if self.code_language.is_some() {
            return false;
        }
        let Some((range, choices, selected)) = self.language_completion() else {
            return false;
        };
        let row = self.buffer.rope().char_to_line(range.start);
        self.pending_fence = Some(self.buffer.rope().line_to_char(row));
        self.buffer.begin_group();
        if let Some(language) = selected.and_then(|index| choices.get(index)).copied()
            && self.buffer.rope().slice(range.clone()) != language
        {
            self.replace(range, language, cx);
        }
        self.insert_newline_inner(cx);
        self.buffer.end_group();
        true
    }

    pub(crate) fn code_language_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.vim.accepts_text() || !self.focus.is_focused(window) || self.search.open {
            return None;
        }
        let footer = self.code_language.is_some();
        let (range, choices, selected) = self.language_completion()?;
        if choices.is_empty() {
            return None;
        }
        // Rebuild invalidated geometry before constructing either popup.
        if self.painted.is_empty() {
            self.painted = self.layout_surface(self.bounds?, window, cx);
        }
        let byte = self.buffer.rope().char_to_byte(range.start);
        let item = self.painted.iter().rev().find(|item| {
            if footer {
                item.language.is_some()
            } else {
                item.contains(byte)
            }
        })?;
        let anchor = if footer {
            item.bounds
        } else {
            Bounds::new(
                item.position(byte),
                size(px(0.), px(item.layout.line_height())),
            )
        };
        let id = if footer {
            "code-language-suggestions"
        } else {
            "pending-code-language"
        };
        let pane = self.popup_bounds()?;
        let theme = self.document_theme(cx);
        let width = px(180.).min(pane.size.width);
        let anchor_top = anchor.top().clamp(pane.top(), pane.bottom());
        let anchor_bottom = anchor.bottom().clamp(pane.top(), pane.bottom());
        let below = pane.bottom() - anchor_bottom;
        let above = anchor_top - pane.top();
        let down = below >= px(120.) || below >= above;
        let height = px(240.).min(if down { below } else { above });
        let x = if footer {
            anchor.right() - width
        } else {
            anchor.left()
        };
        Some(
            div()
                .id(id)
                .debug_selector(move || id.into())
                .absolute()
                .left((x - pane.left()).clamp(px(0.), pane.size.width - width))
                .top(
                    if down {
                        anchor_bottom
                    } else {
                        anchor_top - height
                    } - pane.top(),
                )
                .w(width)
                .max_h(height)
                .overflow_y_scroll()
                .when_some(self.code_language.as_ref(), |menu, picker| {
                    menu.track_scroll(&picker.scroll)
                })
                .bg(rgb(theme.menu))
                .border_1()
                .border_color(rgb(theme.border))
                .rounded(px(4.))
                .shadow_md()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .children(choices.into_iter().enumerate().map(|(index, language)| {
                    div()
                        .id(SharedString::from(format!("{id}-{language}")))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(13.))
                        .map(ui::menu_item(&theme, selected == Some(index)))
                        .child(language)
                        .on_click(cx.listener(move |editor, _, _, cx| {
                            if footer {
                                editor.finish_code_language(Some(language), None, cx);
                            } else {
                                editor.fence_completion = Some(index);
                                editor.confirm_pending_fence(cx);
                            }
                            cx.notify();
                        }))
                }))
                .into_any_element(),
        )
    }

    pub(crate) fn code_block_vertical(
        &mut self,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.source_mode || !self.selection().is_empty() || self.in_media_preview(self.cursor) {
            return false;
        }
        let rope = self.buffer.rope();
        let row = rope.char_to_line(self.cursor);
        if self.preview_edit_mode_at(row).is_some() {
            return false;
        }
        let block = self.project_row(row, 0).1.rich.block;
        // Table navigation owns exits from cells, including across separators.
        if block.table.is_some() {
            return false;
        }
        let prepend_line = !down
            && block.closed_fence
            && block
                .fence_lines
                .as_ref()
                .is_some_and(|lines| lines.start == 0 && row == usize::from(lines.len() > 2));
        // Vim Normal keeps the leading-block exit but doesn't stop at the
        // language field during document motions.
        if !prepend_line && !self.vim.accepts_text() {
            return false;
        }
        let next = self.vertical_position(down);
        let next_row = rope.char_to_line(next);
        if next != self.cursor && next_row == row {
            return false;
        }
        if prepend_line {
            self.replace_at(0..0, self.vim_eol(), 0, cx);
            return true;
        }
        let (at, fence_end) = if down {
            (row, row + 2)
        } else if self.vim.mode() == Some(vim::Mode::Insert) {
            // Follow the rendered destination even across a hidden separator.
            if next_row >= row {
                return false;
            }
            (next_row, next_row + 2)
        } else {
            let previous =
                self.skip_block_separators(rope.line_to_char(row.saturating_sub(1)), false);
            let previous_row = rope.char_to_line(previous);
            (previous_row, previous_row + 1)
        };
        let block = if at == row {
            block
        } else {
            self.project_row(at, 0).1.rich.block
        };
        let Some(lines) = block
            .fence_lines
            .filter(|lines| block.closed_fence && lines.end == fence_end)
        else {
            return false;
        };
        if self.in_media_preview(rope.line_to_char(lines.start))
            || (down && self.in_media_preview(next))
        {
            return false;
        }
        self.focus_code_language(lines, window, cx)
    }

    fn code_language_active(&self, row: &PaintedRow) -> bool {
        !self.source_mode
            && !self.embedded_read_only()
            && row
                .projection
                .rich
                .block
                .fence_lines
                .as_ref()
                .is_some_and(|lines| lines.contains(&self.buffer.rope().char_to_line(self.cursor)))
    }

    pub(crate) fn code_language_at(&self, pointer: Point<Pixels>) -> Option<usize> {
        if self.source_mode || !self.bounds.is_some_and(|bounds| bounds.contains(&pointer)) {
            return None;
        }
        self.painted.iter().find_map(|row| {
            if !self.code_language_active(row) {
                return None;
            }
            row.code_language_bounds(&self.typography.document, self.code_language_scale())
                .filter(|bounds| bounds.contains(&pointer))?;
            Some(row.projection.rich.block.fence_lines.as_ref()?.start)
        })
    }

    pub(crate) fn open_code_language(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.source_mode {
            return;
        }
        // The current body row retains block context even with an offscreen header.
        let current = self.buffer.rope().char_to_line(self.cursor);
        let lines = [current, current.saturating_sub(1), row]
            .into_iter()
            .find_map(|at| {
                let block = self.project_row(at, 0).1.rich.block;
                block
                    .fence_lines
                    .filter(|lines| block.closed_fence && lines.start == row)
            });
        if let Some(lines) = lines {
            self.focus_code_language(lines, window, cx);
        }
    }

    fn focus_code_language(
        &mut self,
        lines: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let row = lines.start;
        let source = language::line_window(&self.buffer.snapshot(), row, 0);
        let Some(marker) = language::FenceMarker::parse(&source) else {
            return false;
        };
        self.clear_multi_cursor();
        self.finish_vim_change();
        match self.vim.mode() {
            None | Some(vim::Mode::Insert) => {}
            Some(_) => self.vim.set_mode(Some(vim::Mode::Normal)),
        }
        self.marked = None;
        window.focus(&self.focus, cx);
        self.code_language = Some(LanguagePicker {
            lines,
            range: self.buffer.rope().line_to_char(row)
                + source[..marker.info.start].chars().count()
                ..self.line_end(row),
            return_cursor: self.cursor,
            return_anchor: self.anchor,
            selected: None,
            scroll: ScrollHandle::new(),
        });
        let range = self.code_language_range().unwrap();
        self.cursor = range.start;
        self.anchor = if self.vim.accepts_text() {
            range.end
        } else {
            range.start
        };
        self.buffer.begin_group();
        self.reset_search_results();
        self.context_menu = None;
        self.selection_drag = None;
        self.painted.clear();
        self.reveal_cursor();
        cx.notify();
        true
    }

    pub(crate) fn code_language_caret(&self) -> Option<usize> {
        let picker = self.code_language.as_ref()?;
        Some(self.line_end(picker.lines.end.saturating_sub(2)))
    }

    fn finish_code_language(
        &mut self,
        value: Option<&str>,
        direction: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if let Some(value) = value
            && let Some(range) = self.code_language_range()
            && self.buffer.rope().slice(range.clone()) != value
        {
            self.replace(range, value, cx);
        }
        if self.vim.mode().is_some() {
            self.finish_vim_change();
        }
        let picker = self.code_language.take().unwrap();
        self.reset_search_results();
        let eol = self.vim_eol();
        self.cursor = picker.return_cursor;
        self.anchor = picker.return_anchor;
        self.buffer.begin_group();
        if direction == Some(true) {
            let rope = self.buffer.rope();
            let eof = picker.lines.end >= rope.len_lines();
            let position = rope.line_to_char(picker.lines.end.min(rope.len_lines()));
            let next = self.skip_block_separators(position, true);
            // A lone EOF row is not yet a paragraph: reserve its separator
            // before placing the caret, just as Enter after a heading does.
            let final_blank = self.uses_block_spacing()
                && !eof
                && picker.lines.end + 1 == rope.len_lines()
                && language::is_blank_row(&self.buffer.snapshot(), picker.lines.end);
            if eof
                || final_blank
                || self
                    .project_row(rope.char_to_line(next), 0)
                    .1
                    .rich
                    .block
                    .in_fence
                || self.in_media_preview(next)
            {
                let needs_delimiter = self.uses_block_spacing() && !final_blank;
                let count = if needs_delimiter { 2 } else { 1 };
                let text = eol.repeat(count);
                let caret = position
                    + if eof {
                        eol.chars().count() * count
                    } else if final_blank || needs_delimiter {
                        eol.chars().count()
                    } else {
                        0
                    };
                self.replace_at(position..position, &text, caret, cx);
            } else {
                self.cursor = self.rendered_caret(next);
                self.anchor = self.cursor;
            }
            self.marked = None;
        } else if direction == Some(false) {
            self.cursor = self.line_end(picker.lines.end.saturating_sub(2));
            if self.vim.mode() == Some(vim::Mode::Normal) {
                self.cursor = ::vim::normal_position(self.buffer.rope(), self.cursor);
            }
            self.anchor = self.cursor;
        }
        self.buffer.end_group();
        self.reveal_cursor();
    }

    pub(crate) fn code_language_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some((_, choices, selected)) = self.language_completion() else {
            return false;
        };
        let footer = self.code_language.is_some();
        let value = selected.and_then(|index| choices.get(index)).copied();
        match key {
            "enter" if footer => {
                self.finish_code_language(value, Some(true), cx);
            }
            "escape" if footer && self.vim.mode().is_none() => {
                self.finish_code_language(None, None, cx);
            }
            "up" | "down" if self.vim.accepts_text() => {
                let down = key == "down";
                if choices.is_empty() {
                    if !footer {
                        return false;
                    }
                    self.finish_code_language(None, Some(down), cx);
                } else {
                    let step = if down { 1 } else { choices.len() - 1 };
                    let index = selected.unwrap_or(if down { choices.len() - 1 } else { 0 });
                    let selected = (index + step) % choices.len();
                    if let Some(picker) = &mut self.code_language {
                        picker.selected = Some(selected);
                        picker.scroll.scroll_to_item(selected);
                    } else {
                        self.fence_completion = Some(selected);
                    }
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(crate) fn leave_code_language(
        &mut self,
        motion: ::vim::Motion,
        count: usize,
        cx: &mut Context<Self>,
    ) {
        self.finish_code_language(None, Some(motion == ::vim::Motion::Down), cx);
        if count > 1 && self.vim.mode().is_some() {
            self.execute_vim_command(
                ::vim::Command::Move {
                    motion,
                    count: count - 1,
                },
                cx,
            );
        }
        cx.notify();
    }

    pub(crate) fn code_copy_at(&self, pointer: Point<Pixels>) -> Option<Range<usize>> {
        if self.source_mode || !self.bounds.is_some_and(|bounds| bounds.contains(&pointer)) {
            return None;
        }
        self.painted.iter().find_map(|row| {
            row.code_copy_bounds(&self.typography.document)
                .filter(|bounds| bounds.contains(&pointer))?;
            row.projection.rich.block.fence_lines.clone()
        })
    }

    pub(crate) fn copy_code(&self, lines: Range<usize>, cx: &mut Context<Self>) {
        let rope = self.buffer.rope();
        let source = rope.line_to_char(lines.start)..self.line_end(lines.end - 1);
        cx.write_to_clipboard(ClipboardItem::new_string(rope.slice(source).to_string()));
    }

    /// Only a selection wholly inside one rendered body represents code.
    /// Cross-block and source-mode copies must retain the original Markdown.
    pub(super) fn code_selection_text(&self, range: &Range<usize>) -> Option<String> {
        if self.source_mode || range.is_empty() {
            return None;
        }
        let snapshot = self.buffer.snapshot();
        let rope = &snapshot.rope;
        let first = rope.char_to_line(range.start);
        let block = self.edit_block_context(&snapshot, first);
        let body = block.fence_body_range(&snapshot)?;
        if range.start < body.start
            || range.end > body.end
            || (block.quote_depth == 0 && block.fence_indent == 0)
        {
            return None;
        }
        let start = rope.char_to_byte(range.start);
        let end = rope.char_to_byte(range.end);
        let mut code = String::with_capacity(end - start);
        let mut base = rope.line_to_byte(first);
        for line in rope.lines_at(first) {
            if base >= end {
                break;
            }
            let line = std::borrow::Cow::from(line);
            let source = line.trim_end_matches(['\r', '\n']);
            let prefix = language::BlockPrefix::parse(source).in_quote(source, block.quote_depth);
            let from = prefix
                .code_body_start(source, &block)
                .max(start.saturating_sub(base));
            let to = line.len().min(end - base);
            if from < to {
                code.push_str(&line[from..to]);
            }
            base += line.len();
        }
        Some(code)
    }

    /// Convert visible code to source once, before the normal edit transaction.
    /// A linewise Vim put targets a row boundary (possibly the closing fence),
    /// so resolve the container at the originating caret, not the insertion.
    pub(super) fn prefix_code_input(
        &self,
        row: usize,
        edit: &mut editor_core::CursorEdit,
        linewise: bool,
    ) {
        if self.source_mode || self.code_language.is_some() {
            return;
        }
        let snapshot = self.buffer.snapshot();
        let rope = &snapshot.rope;
        let block = self.edit_block_context(&snapshot, row);
        let Some(body) = block.fence_body_range(&snapshot) else {
            return;
        };
        if body.is_empty()
            && edit.range.is_empty()
            && block.fence == Some(language::FenceRole::Open)
        {
            if linewise {
                // Both p and P insert between the adjacent fences.
                edit.range = body.clone();
            }
        } else if edit.range.start < body.start || edit.range.end > body.end {
            return;
        }
        let Some(prefix) = block.fence_prefix(&snapshot) else {
            return;
        };
        let range = &edit.range;
        // The first prefix usually already exists (or is materialized by
        // structural input). Select All and linewise puts supply whole rows.
        let prefix_first = linewise || (!range.is_empty() && range.start == rope.line_to_char(row));
        let ends_at_row_start = linewise || (!range.is_empty() && rope.char(range.end - 1) == '\n');
        let caret_at_end = !linewise && edit.caret != 0;
        if !prefix.is_empty() {
            let mut text = String::with_capacity(edit.text.len());
            for (i, line) in edit.text.split_inclusive('\n').enumerate() {
                if prefix_first || i > 0 {
                    text.push_str(&prefix);
                }
                text.push_str(line);
            }
            if !ends_at_row_start && text.ends_with('\n') {
                text.push_str(&prefix);
            }
            // Prefixes contain only ASCII. A Vim put leaves the caret in
            // the first row; normal text input leaves it after the payload.
            if caret_at_end {
                edit.caret += text.len() - edit.text.len();
            } else if prefix_first {
                edit.caret += prefix.len();
            }
            edit.text = text;
        }
        if !range.is_empty() && range.end == body.end {
            // Keep the delimiter on a separate line and the caret in the body.
            if !edit.text.ends_with('\n') {
                edit.text.push_str(self.vim_eol_at(range.start));
            } else if caret_at_end {
                edit.caret -= if edit.text.ends_with("\r\n") { 2 } else { 1 };
            }
        }
    }

    pub(crate) fn paint_code_copy(
        &self,
        row: &PaintedRow,
        painted: &[PaintedRow],
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.source_mode {
            return;
        }
        let Some(bounds) = row.code_copy_bounds(&self.typography.document) else {
            return;
        };
        let pointer = window.mouse_position();
        let active = self.code_language_active(row);
        let hovered = bounds.contains(&pointer);
        if !active
            && (!self.bounds.is_some_and(|bounds| bounds.contains(&pointer))
                || (!hovered
                    && !painted.iter().any(|item| {
                        item.projection.rich.block.fence_lines
                            == row.projection.rich.block.fence_lines
                            && item
                                .code_background_bounds(&self.typography.document)
                                .contains(&pointer)
                    })))
        {
            return;
        }
        let theme = self.document_theme(cx);
        window.paint_quad(
            fill(
                bounds,
                rgb(if hovered {
                    theme.button_hover
                } else {
                    theme.code_block
                }),
            )
            .corner_radii(px(3.)),
        );
        let inset = bounds.size.width / 10.;
        window
            .paint_svg(
                Bounds::new(
                    bounds.origin + point(inset, inset),
                    size(
                        bounds.size.width - inset * 2.,
                        bounds.size.height - inset * 2.,
                    ),
                ),
                ui::Icon::Copy.path().into(),
                None,
                TransformationMatrix::default(),
                rgb(theme.text).into(),
                cx,
            )
            .ok();
    }

    pub(crate) fn layout_code_language(
        &self,
        rows: &[PaintedRow],
        window: &mut Window,
        cx: &App,
    ) -> Option<PaintedRow> {
        let (row, bounds) = rows
            .iter()
            .filter(|row| self.code_language_active(row))
            .find_map(|row| {
                Some((
                    row,
                    row.code_language_bounds(
                        &self.typography.document,
                        self.code_language_scale(),
                    )?,
                ))
            })?;
        let header = row.projection.rich.block.fence_lines.as_ref()?.start;
        let source = language::line_window(&self.buffer.snapshot(), header, 0);
        let marker = language::FenceMarker::parse(&source)?;
        let rope = self.buffer.rope();
        let bytes = self.code_language_range().map_or(
            rope.line_to_byte(header) + marker.info.start
                ..rope.line_to_byte(header) + marker.info.end,
            |range| rope.char_to_byte(range.start)..rope.char_to_byte(range.end),
        );
        let caret = self
            .code_language
            .as_ref()
            .map(|_| rope.char_to_byte(self.cursor));
        let value = rope.byte_slice(bytes.clone()).to_string();
        let pending = caret.and_then(|_| self.vim_pending_input(window));
        let layout = language_label(
            &value,
            self.code_language_scale(),
            caret
                .zip(pending.as_deref())
                .map(|(byte, text)| (byte - bytes.start, text)),
            &self.document_theme(cx),
            window,
            cx,
        );
        let padding = px(4. * self.code_language_scale()).min(bounds.size.width / 2.);
        let width = bounds.size.width - padding * 2.;
        let scroll = caret.map_or(px(0.), |byte| {
            (layout.position(byte - bytes.start).x - width).max(px(0.))
        });
        let x = padding + ((width - layout.unwrapped_width()) / 2.).max(px(0.)) - scroll;
        Some(PaintedRow {
            layout: Arc::new(layout),
            projection: Arc::new(language::Projection::plain(&value, false)),
            origin: bounds.origin + point(x, px(0.)),
            bounds,
            leading_gap: px(0.),
            source_byte: bytes.start,
            source_end: bytes.end,
            row: header,
            column: 0,
            marker: None,
            section_number: None,
            table: None,
            merged: None,
            diagram: None,
            image: None,
            toc: None,
            properties: None,
            formula: None,
            formula_source: false,
            code_last: false,
            language: Some(self.code_language.is_some()),
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::Editor;
    use crate::basic_shortcut_tests::focused_editor;
    use gpui::{CursorStyle, IntoElement, TestAppContext, point, px, size};

    #[test]
    fn language_completion_uses_highlight_registry_and_keeps_mermaid() {
        for (query, expected) in [
            ("JSON", "json"),
            ("yml", "yaml"),
            ("ts", "typescript"),
            ("tsx", "tsx"),
            ("C#", "csharp"),
            ("GO", "go"),
            ("ps1", "powershell"),
            ("bat", "batch"),
            ("md", "markdown"),
            ("tex", "latex"),
            ("docker", "dockerfile"),
            ("scala", "scala"),
            ("nginx", "nginx"),
            ("gql", "graphql"),
            ("merm", "mermaid"),
        ] {
            assert!(
                super::language_choices(query).contains(&expected),
                "{query}"
            );
        }
        assert_eq!(super::language_choices("tsx")[0], "tsx");
        assert!(super::language_choices("").is_empty());
    }

    #[gpui::test]
    fn typing_in_empty_list_code_preserves_container_and_rendering(cx: &mut TestAppContext) {
        use gpui::EntityInputHandler;
        cx.update(theme::init);
        for body in ["\n", " \n", "  \n", ""] {
            for input in ["typing", "paste", "ime"] {
                let source = format!("- abc\n  - dsafd\n  ```\n{body}  ```");
                let expected = "- abc\n  - dsafd\n  ```\n  中\n  ```";
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let editor = Editor::with_contents(None, &source, cx);
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_resize(size(px(800.), px(600.)));
                let position = editor.read_with(visual, |e, _| {
                    e.painted
                        .iter()
                        .find(|row| row.projection.rich.code)
                        .unwrap()
                        .origin
                        + point(px(2.), px(2.))
                });
                visual.simulate_click(position, Default::default());
                match input {
                    "paste" => {
                        visual.update(|_, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string("中".into()))
                        });
                        visual.simulate_keystrokes("ctrl-v");
                    }
                    "ime" => {
                        visual.update(|window, cx| {
                            editor.update(cx, |e, cx| {
                                e.replace_and_mark_text_in_range(
                                    None,
                                    "中😀",
                                    Some(3..3),
                                    window,
                                    cx,
                                );
                                let start = e.buffer.rope().line_to_char(3) + 2;
                                assert_eq!(e.marked, Some(start..start + 2));
                                assert_eq!(e.cursor, start + 2);
                                e.replace_text_in_range(None, "中", window, cx);
                            })
                        });
                    }
                    _ => visual.simulate_input("中"),
                }
                visual.draw(point(px(0.), px(0.)), size(px(800.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), expected, "{body:?} {input}");
                    assert_eq!(e.cursor, e.buffer.rope().line_to_char(3) + 3);
                    let block = language::local_block_context(&e.buffer.snapshot(), 3);
                    assert!(block.closed_fence && block.list_depth > 0);
                    assert!(
                        e.painted
                            .iter()
                            .any(|row| row.row == 3 && row.projection.rich.code)
                    );
                });
                if input != "ime" {
                    visual.simulate_keystrokes("ctrl-z");
                    editor.read_with(visual, |e, _| {
                        assert_eq!(e.buffer.rope().to_string(), source)
                    });
                }
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn fenced_container_vim_open_keeps_quote_and_only_code_indent(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source =
            "> 引用块中的代码：\n>\n> ```python\n> def hello():\n>     print(\"Hello\")\n> ```";
        for (keys, row) in [("o", 5), ("shift-o", 4)] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.vim.set_mode(Some(vim::Mode::Normal));
                e.cursor = e.line_end(4) - 1;
                e.anchor = e.cursor;
            });
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().line(row), ">     \n");
                assert_eq!(e.cursor, e.line_end(row));
                assert_eq!(e.vim.mode(), Some(vim::Mode::Insert));
            });
            visual.simulate_input("pass");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().line(row), ">     pass\n");
                assert!(language::local_block_context(&e.buffer.snapshot(), row).closed_fence);
            });
            visual.simulate_keystrokes("escape u");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn fenced_container_paste_materializes_each_body_row(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (item, prefix, body) in [
            ("- item", "  ", "  \r\n"),
            ("- item", "  ", "\r\n"),
            ("> - item", ">   ", "> \r\n"),
            ("> quote", "> ", ">\r\n"),
            ("- item", "  > ", ""),
        ] {
            let source = format!("{item}\r\n{prefix}```rust\r\n{body}{prefix}```");
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.cursor = e.line_end(if body.is_empty() { 1 } else { 2 });
                e.anchor = e.cursor;
            });
            visual.update(|_, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string("中\r\n\r\n\t> x".into()))
            });
            visual.simulate_keystrokes("ctrl-v");
            editor.read_with(visual, |e, _| {
                assert_eq!(
                    e.buffer.rope().to_string(),
                    format!("{item}\r\n{prefix}```rust\r\n{prefix}中\r\n{prefix}\r\n{prefix}\t> x\r\n{prefix}```")
                );
                assert_eq!(e.cursor, e.line_end(4));
                for row in 2..=4 {
                    assert!(e.project_row(row, 0).1.rich.code);
                }
            });
            visual.simulate_keystrokes("ctrl-z");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn copy_button_includes_fences_and_select_all_copies_body(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (item, prefix) in [
            ("before", ""),
            ("- item", "  "),
            ("> - item", ">   "),
            ("- item", "  > "),
        ] {
            let body = format!("{prefix}def hello():\n{prefix}  print('中')\n{prefix}> x\n");
            let block = format!("{prefix}```python\n{body}{prefix}```");
            let source = format!("{item}\n{block}");
            let code = "def hello():\n  print('中')\n> x\n";
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.cursor = e.line_end(3);
                e.anchor = e.cursor;
                crate::selection::wait_for_selection_index(e);
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            let button = editor.read_with(visual, |e, _| {
                e.painted
                    .iter()
                    .find_map(|row| row.code_copy_bounds(&e.typography.document))
                    .unwrap()
                    .center()
            });
            visual.simulate_click(button, Default::default());
            visual.update(|_, cx| {
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), block);
                cx.write_to_clipboard(gpui::ClipboardItem::new_string("old".into()));
            });
            visual.simulate_keystrokes("ctrl-a ctrl-c");
            visual.update(|_, cx| {
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), code)
            });
            visual.simulate_keystrokes("ctrl-v");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source);
                assert_eq!(e.cursor, e.line_end(4));
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn fenced_container_partial_copy_and_plain_paste_respect_selection_edges(
        cx: &mut TestAppContext,
    ) {
        cx.update(theme::init);
        let source = "> - item\r\n>   ```\r\n>   前中\r\n>     尾巴\r\n>   ```";
        for raw in [false, true] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.source_mode = raw;
                e.anchor = e.line_end(2) - 1;
                e.cursor = e.line_end(3) - 1;
            });
            visual.simulate_keystrokes("ctrl-c");
            visual.update(|_, cx| {
                let expected = if raw {
                    "中\r\n>     尾"
                } else {
                    "中\r\n  尾"
                };
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), expected);
                cx.write_to_clipboard(gpui::ClipboardItem::new_string("甲\r\n乙".into()));
            });
            visual.simulate_keystrokes("ctrl-shift-v");
            editor.read_with(visual, |e, _| {
                let expected = if raw { "甲\r\n乙" } else { "甲\r\n>   乙" };
                assert_eq!(
                    e.buffer.rope().to_string(),
                    source.replace("中\r\n>     尾", expected)
                );
                assert_eq!(e.cursor, e.line_end(3) - 1);
            });
            visual.simulate_keystrokes("ctrl-z ctrl-a ctrl-a ctrl-c");
            visual.update(|_, cx| {
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), source)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn fenced_container_vim_linewise_yank_and_put_round_trip(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "> - item\n>   ```\n>     中\n>   ```";
        for (key, row) in [("p", 3), ("shift-p", 2)] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.vim.set_mode(Some(vim::Mode::Normal));
                e.cursor = e.line_end(2) - 1;
                e.anchor = e.cursor;
            });
            visual.simulate_keystrokes("y y");
            visual.update(|_, cx| {
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "  中\n")
            });
            visual.simulate_keystrokes(key);
            editor.read_with(visual, |e, _| {
                assert_eq!(
                    e.buffer.rope().to_string(),
                    "> - item\n>   ```\n>     中\n>     中\n>   ```"
                );
                assert_eq!(e.cursor, e.line_end(row) - 1);
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn tab_nests_selected_code_under_preceding_list(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (before, fence, after, width) in [
            ("- parent\n", "```rust\n你好\n> body\n\n```\n", "- after", 2),
            ("10. parent\n\n", "```\nbody\n```\n", "after", 4),
            ("- [ ] task\n", "```\nbody\n```", "", 2),
            (
                "- parent\n  - child\n",
                "  ```\n  body\n  ```\n",
                "- after",
                2,
            ),
            ("- parent\n  continuation\n", "```\nbody\n```\n", "", 2),
            ("", "```\nbody\n```\n", "after", 0),
            ("paragraph\n", "```\nbody\n```\n", "", 0),
            ("- parent\n\noutside\n", "```\nbody\n```\n", "", 0),
            ("```\n- not an item\n```\n", "```\nbody\n```\n", "", 0),
            ("- parent\n", "  ```\n  body\n  ```\n", "", 0),
        ] {
            for reversed in [false, true] {
                let source = format!("{before}{fence}{after}");
                let (editor, visual) = cx.add_window_view(|_, cx| {
                    let mut e = Editor::with_contents(None, &source, cx);
                    let start = before.chars().count();
                    let end = start + fence.chars().count();
                    (e.cursor, e.anchor) = if reversed { (start, end) } else { (end, start) };
                    e
                });
                visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
                visual.simulate_keystrokes("tab");
                visual.update(|_, cx| {
                    let e = editor.read(cx);
                    let indented: String = fence
                        .split_inclusive('\n')
                        .map(|line| {
                            if line.trim().is_empty() {
                                line.to_owned()
                            } else {
                                format!("{}{line}", " ".repeat(width))
                            }
                        })
                        .collect();
                    assert_eq!(
                        e.buffer.rope().to_string(),
                        format!("{before}{indented}{after}")
                    );
                    assert!(e.selected_code_block().is_some(), "{source:?}");
                    assert_eq!(e.cursor < e.anchor, reversed);
                    if width > 0 {
                        let block = language::local_block_context(
                            &e.buffer.snapshot(),
                            before.lines().count(),
                        );
                        assert!(block.closed_fence && block.list_depth > 0, "{source:?}");
                    }
                });
                // Repeating Tab without another eligible parent is a no-op.
                let once = visual.update(|_, cx| editor.read(cx).buffer.rope().to_string());
                visual.simulate_keystrokes("tab");
                visual.update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), once));
                if width > 0 {
                    visual.simulate_keystrokes("ctrl-z");
                    visual.update(|_, cx| {
                        assert_eq!(editor.read(cx).buffer.rope().to_string(), source)
                    });
                }
            }
        }
    }

    #[gpui::test]
    fn selected_code_object_excludes_external_content(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source in [
            "```rust\n你好\n  body\n```\nafter",
            "before\n```rust\n\n```",
            "- parent\n  ```rust\n  body\n  ```\n- after",
        ] {
            for reversed in [false, true] {
                let (editor, visual) = cx.add_window_view(|_, cx| {
                    let mut e = Editor::with_contents(None, source, cx);
                    let row = if source.starts_with("```") { 0 } else { 1 };
                    let lines = e.project_row(row, 0).1.rich.block.fence_lines.unwrap();
                    let start = e.buffer.rope().line_to_char(lines.start);
                    let end = if lines.end < e.buffer.rope().len_lines() {
                        e.buffer.rope().line_to_char(lines.end)
                    } else {
                        e.buffer.rope().len_chars()
                    };
                    (e.cursor, e.anchor) = if reversed { (start, end) } else { (end, start) };
                    e
                });
                visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
                visual.update(|_, cx| {
                    editor.update(cx, |e, _| {
                        let lines = e.selected_code_block().unwrap();
                        let selected = e.selection();
                        e.anchor = selected.start;
                        e.cursor = e.line_end(lines.end - 1);
                        assert_eq!(e.selected_code_block(), Some(lines));
                        e.source_mode = true;
                        assert!(e.selected_code_block().is_none());
                        e.source_mode = false;
                        if selected.end < e.buffer.rope().len_chars() {
                            e.cursor = selected.end + 1;
                            assert!(e.selected_code_block().is_none());
                        }
                        e.cursor = selected.end;
                        if selected.start > 0 {
                            e.anchor = selected.start - 1;
                            assert!(e.selected_code_block().is_none());
                        }
                        e.anchor = selected.start + 1;
                        assert!(e.selected_code_block().is_none());
                    });
                });
            }
        }
    }

    impl Editor {
        fn language_layout(&self) -> Option<&crate::surface::PaintedRow> {
            self.painted.iter().find(|row| row.language.is_some())
        }

        fn selected_language(&self) -> Option<&'static str> {
            let (_, choices, index) = self.language_completion()?;
            choices.get(index?).copied()
        }
    }

    #[gpui::test]
    fn adjacent_fence_body_input_never_changes_the_language(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (source, expected) in [
            ("```rust\n```", "```rust\n界\n```"),
            ("```\n```", "```\n界\n```"),
            ("> ~~~rust\r\n> ~~~\r\n", "> ~~~rust\r\n> 界\r\n> ~~~\r\n"),
        ] {
            for (vim, paste, replace) in [
                (false, false, false),
                (true, false, false),
                (false, true, false),
                (true, true, false),
                (true, false, true),
            ] {
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, source, cx);
                    if vim {
                        editor.vim.set_mode(Some(crate::vim::Mode::Normal));
                    }
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_resize(size(px(800.), px(600.)));
                let body = editor.read_with(visual, |editor, _| {
                    editor.painted[0].origin + point(px(2.), px(2.))
                });
                visual.simulate_click(body, Default::default());
                if vim {
                    visual.simulate_keystrokes(if replace { "shift-r" } else { "i" });
                }
                if paste {
                    visual.update(|_, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string("界".into()))
                    });
                    visual.simulate_keystrokes("ctrl-v");
                } else {
                    visual.simulate_input("界");
                }
                editor.read_with(visual, |editor, _| {
                    assert_eq!(
                        editor.buffer.rope().to_string(),
                        expected,
                        "vim={vim}, paste={paste}"
                    );
                    assert!(editor.code_language.is_none());
                    assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 1);
                });
                visual.simulate_keystrokes(if vim { "escape u" } else { "ctrl-z" });
                editor.read_with(visual, |editor, _| {
                    assert_eq!(editor.buffer.rope().to_string(), source)
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn adjacent_fence_ime_and_pair_carets_use_the_materialized_body(cx: &mut TestAppContext) {
        use gpui::EntityInputHandler;
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, "```rust\n```", cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        let body = editor.read_with(visual, |editor, _| {
            editor.painted[0].origin + point(px(2.), px(2.))
        });
        visual.simulate_click(body, Default::default());
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_and_mark_text_in_range(None, "中😀", Some(3..3), window, cx);
                assert_eq!(editor.buffer.rope().to_string(), "```rust\n中😀\n```");
                assert_eq!(editor.marked_text_range(window, cx), Some(8..11));
                assert_eq!(
                    editor.selected_text_range(false, window, cx).unwrap().range,
                    11..11
                );
                editor.replace_text_in_range(None, "中文", window, cx);
                assert_eq!(editor.buffer.rope().to_string(), "```rust\n中文\n```");
                assert!(editor.marked.is_none());
            });
        });
        visual.update(|window, _| window.remove_window());
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, "```rust\n```", cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        let body = editor.read_with(visual, |editor, _| {
            editor.painted[0].origin + point(px(2.), px(2.))
        });
        visual.simulate_click(body, Default::default());
        visual.simulate_input("(");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), "```rust\n()\n```");
            assert_eq!(editor.cursor, 9);
        });
        visual.simulate_input(")");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), "```rust\n()\n```");
            assert_eq!(editor.cursor, 10);
        });
    }

    #[gpui::test]
    fn up_from_a_leading_code_block_creates_one_outside_line(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (vim, key) in [(false, "up"), (true, "up"), (true, "k")] {
            for (source, eol) in [
                ("```rust\nbody\n```", "\n"),
                ("> ~~~rust\r\n> body\r\n> ~~~", "\r\n"),
                ("```\n```", "\n"),
            ] {
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, source, cx);
                    editor.cursor = source.find("body").unwrap_or(3);
                    editor.anchor = editor.cursor;
                    if vim {
                        editor.vim.set_mode(Some(crate::vim::Mode::Normal));
                    }
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_resize(size(px(800.), px(600.)));
                visual.simulate_keystrokes(key);
                editor.read_with(visual, |editor, _| {
                    assert_eq!(editor.buffer.rope().to_string(), format!("{eol}{source}"));
                    assert_eq!(editor.cursor, 0);
                    assert!(editor.selection().is_empty());
                });
                visual.simulate_keystrokes(key);
                editor.read_with(visual, |editor, _| {
                    assert_eq!(editor.buffer.rope().to_string(), format!("{eol}{source}"));
                });
                visual.simulate_keystrokes(if vim { "u" } else { "ctrl-z" });
                editor.read_with(visual, |editor, _| {
                    assert_eq!(editor.buffer.rope().to_string(), source)
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn up_inside_wrapped_code_does_not_prepend_a_line(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = format!("```rust\n{}\n```", "wrapped ".repeat(100));
        for (vim, source_mode) in [(false, false), (true, false), (false, true)] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.source_mode = source_mode;
                editor.cursor = if source_mode {
                    8
                } else {
                    editor.line_end(1) - 1
                };
                editor.anchor = editor.cursor;
                if vim {
                    editor.vim.set_mode(Some(crate::vim::Mode::Normal));
                }
                editor.reveal_cursor();
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            let before = editor.read_with(visual, |editor, _| editor.cursor);
            visual.simulate_keystrokes(if vim { "k" } else { "up" });
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), source);
                assert!(editor.cursor < before);
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn both_language_menus_select_the_first_match_without_plain_text(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for footer in [false, true] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor =
                    Editor::with_contents(None, if footer { "```rust\nbody\n```" } else { "" }, cx);
                editor.cursor = if footer { 8 } else { 0 };
                editor.anchor = editor.cursor;
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            if footer {
                visual.simulate_keystrokes("ctrl-shift-l");
            } else {
                visual.simulate_input("```");
            }
            visual.simulate_input("p");
            editor.read_with(visual, |editor, _| {
                let (_, choices, selected) = editor.language_completion().unwrap();
                assert!(choices.starts_with(&["python", "protobuf", "php", "powershell"]));
                for language in ["perl", "javascript", "cpp", "typescript", "csharp", "diff"] {
                    assert!(choices.contains(&language));
                }
                assert!(!choices.contains(&"plain text"));
                assert_eq!(selected, Some(0));
            });
            visual.simulate_keystrokes("down");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.selected_language(), Some("protobuf"))
            });
            visual.simulate_keystrokes("up enter");
            editor.read_with(visual, |editor, _| {
                assert!(editor.buffer.rope().to_string().starts_with("```python\n"))
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn unclosed_openings_stay_source_and_enter_pairs_despite_rebased_analysis(
        cx: &mut TestAppContext,
    ) {
        cx.update(theme::init);
        for typed in [false, true] {
            for language in ["", "rust"] {
                let opening = format!("```{language}");
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor =
                        Editor::with_contents(None, if typed { "" } else { &opening }, cx);
                    editor.cursor = editor.buffer.rope().len_chars();
                    editor.anchor = editor.cursor;
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_resize(size(px(800.), px(600.)));
                if typed {
                    visual.simulate_input(&opening);
                }
                editor.update(visual, |editor, cx| {
                    let projection = editor.project_row(0, 0).1;
                    assert_eq!(projection.rich.text, opening);
                    assert!(!projection.rich.code);
                    // A rebased display revision can still carry the pre-edit
                    // paragraph context while the worker parses the new fence.
                    let revision = editor.buffer.snapshot().revision;
                    editor.analysis = Some(language::Analysis {
                        revision,
                        display_revision: revision,
                        viewport: editor.viewport(),
                        provisional: true,
                        outline: Default::default(),
                        formulae: Default::default(),
                        rows: vec![Default::default()],
                        elapsed: std::time::Duration::ZERO,
                    });
                    let projection = editor.project_row(0, 0).1;
                    assert_eq!(projection.rich.text, opening);
                    assert!(!projection.rich.code);
                    assert!(editor.painted.iter().all(|row| !row.code_last));
                    cx.notify();
                });
                visual.simulate_keystrokes("enter");
                editor.read_with(visual, |editor, _| {
                    assert_eq!(
                        editor.buffer.rope().to_string(),
                        format!("{opening}\n\n```\n")
                    );
                    assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 1);
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn draft_fence_keeps_later_blocks_independent(cx: &mut TestAppContext) {
        use std::time::{Duration, Instant};

        fn check_blocks(editor: &mut Editor, shift: usize) {
            let check = |editor: &Editor| {
                assert!(!editor.project_display_row(2 + shift, 0).1.rich.code);
                for start in [3 + shift, 7 + shift] {
                    let body = editor.project_display_row(start + 1, 0).1.rich;
                    assert!(body.code);
                    assert_eq!(body.block.fence_lines, Some(start..start + 3));
                }
            };
            // Both the immediate frame and the full parse must keep the same blocks.
            check(editor);
            let started = Instant::now();
            loop {
                if let Some(result) = editor.worker.as_ref().unwrap().take_result()
                    && editor.accept_display_analysis(result)
                {
                    break;
                }
                assert!(started.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(1));
            }
            check(editor);
            assert!(!editor.project_row(4 + shift, 0).1.rich.spans.is_empty());
        }

        cx.update(theme::init);
        for (fence, info) in [("```", ""), ("```", "p"), ("~~~", "")] {
            let tail = format!(
                "\n\n正文\n{fence}rust\nfn main() {{}}\n{fence}\n\n{fence}\nplain\n{fence}\n"
            );
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, &tail, cx));
            editor.update(visual, |editor, cx| {
                editor.request_analysis(true);
                check_blocks(editor, 0);
                for _ in 0..3 {
                    editor.insert_text(&fence[..1], cx);
                }
                if !info.is_empty() {
                    editor.insert_text(info, cx);
                }
                let draft = format!("{fence}{info}{tail}");
                assert_eq!(editor.buffer.rope().to_string(), draft);
                check_blocks(editor, 0);
                assert_eq!(
                    editor.project_row(0, 0).1.rich.text,
                    format!("{fence}{info}")
                );
                editor.insert_newline(cx);
                let language = if info.is_empty() { "" } else { "python" };
                let confirmed = format!("{fence}{language}\n\n{fence}{tail}");
                assert_eq!(editor.buffer.rope().to_string(), confirmed);
                assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 1);
                check_blocks(editor, 2);
                assert!(editor.project_row(1, 0).1.rich.code);
                assert!(editor.history_step(false, false, cx));
                assert_eq!(editor.buffer.rope().to_string(), draft);
                check_blocks(editor, 0);
                assert!(editor.history_step(true, false, cx));
                assert_eq!(editor.buffer.rope().to_string(), confirmed);
                check_blocks(editor, 2);
            });
        }
    }

    #[gpui::test]
    fn draft_fence_survives_a_source_mode_round_trip(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "标题\r\n\r\n> \r\n> text\r\n> ```\r\n> body\r\n> ```\r\n";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        editor.update(visual, |editor, cx| {
            editor.cursor = editor.line_end(2);
            editor.anchor = editor.cursor;
            editor.insert_text("```", cx);
            let draft = editor.buffer.rope().to_string();
            assert_eq!(draft, source.replacen("> ", "> ```", 1));
            assert_eq!(
                editor.project_row(5, 0).1.rich.block.fence_lines,
                Some(4..7)
            );
            assert!(editor.history_step(false, false, cx));
            assert_eq!(editor.buffer.rope().to_string(), source);
            assert!(editor.history_step(true, false, cx));
            assert_eq!(
                editor.project_row(5, 0).1.rich.block.fence_lines,
                Some(4..7)
            );
            editor.toggle_mode(cx);
            assert!(editor.source_mode);
            assert!(editor.pending_fence.is_none());
            assert_eq!(editor.buffer.rope().to_string(), draft);
            let block = editor.edit_block_context(&editor.buffer.snapshot(), 3);
            assert_eq!(block.fence_lines, Some(2..5));
            editor.toggle_mode(cx);
            assert!(!editor.source_mode);
            assert_eq!(editor.buffer.rope().to_string(), draft);
            assert_eq!(editor.project_row(2, 0).1.rich.text, "```");
            assert!(!editor.project_row(3, 0).1.rich.code);
            assert_eq!(
                editor.project_row(5, 0).1.rich.block.fence_lines,
                Some(4..7)
            );
            editor.insert_newline(cx);
            assert_eq!(
                editor.buffer.rope().to_string(),
                draft.replacen("> ```", "> ```\r\n> \r\n> ```", 1)
            );
            assert!(editor.project_row(3, 0).1.rich.code);
            assert_eq!(
                editor.project_row(7, 0).1.rich.block.fence_lines,
                Some(6..9)
            );
        });
    }

    #[gpui::test]
    fn fence_completed_in_source_mode_is_not_restored_as_a_draft(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            Editor::with_contents(None, "\n\n```rust\nfn main() {}\n```\n", cx)
        });
        editor.update(visual, |editor, cx| {
            editor.insert_text("```", cx);
            editor.toggle_mode(cx);
            editor.insert_text("text\nnew\n```", cx);
            editor.toggle_mode(cx);
            assert!(editor.pending_fence.is_none());
            assert_eq!(
                editor.project_row(1, 0).1.rich.block.fence_lines,
                Some(0..3)
            );
            assert_eq!(
                editor.project_row(5, 0).1.rich.block.fence_lines,
                Some(4..7)
            );
        });
    }

    #[gpui::test]
    fn new_fence_after_a_long_block_renders_in_both_editing_modes(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = format!("```text\n{}```\n\n", "previous body\n".repeat(120));
        for source_mode in [false, true] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                let snapshot = editor.buffer.snapshot();
                let end = snapshot.rope.len_lines();
                let viewport = language::Viewport::new(0..end, 0);
                editor.analysis = Some(language::Analysis {
                    revision: snapshot.revision,
                    display_revision: snapshot.revision,
                    rows: language::local_block_contexts(&snapshot, viewport.lines.clone(), 0)
                        .into_iter()
                        .map(|block| language::RichLine {
                            code: block.in_fence && block.closed_fence,
                            block,
                            ..Default::default()
                        })
                        .collect(),
                    viewport,
                    provisional: false,
                    outline: Default::default(),
                    formulae: Default::default(),
                    elapsed: std::time::Duration::ZERO,
                });
                editor.top = end - 10;
                editor.cursor = snapshot.rope.len_chars();
                editor.anchor = editor.cursor;
                editor.source_mode = source_mode;
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            visual.simulate_input("```");
            visual.simulate_keystrokes("enter");
            visual.simulate_input("new body");
            if source_mode {
                visual.simulate_keystrokes("enter");
                visual.simulate_input("```");
                editor.read_with(visual, |editor, _| assert!(editor.pending_fence.is_none()));
                editor.update(visual, |editor, cx| editor.toggle_mode(cx));
            }
            editor.read_with(visual, |editor, _| {
                let markdown = editor.buffer.rope().to_string();
                assert_eq!(
                    markdown.strip_prefix(&source).unwrap().trim_end(),
                    "```\nnew body\n```"
                );
                let opening = source.lines().count();
                for row in [opening, opening + 2] {
                    assert!(
                        super::hidden_fence(&editor.project_row(row, 0).1.rich.block),
                        "row={row}"
                    );
                }
                let body = editor.project_row(opening + 1, 0).1.rich;
                assert!(body.code);
                assert_eq!(body.text, "new body");
                assert!(editor.pending_fence.is_none());
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn language_footer_round_trips_from_the_following_line(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (mode, language, separator) in
            [(None, "", "\n"), (Some(vim::Mode::Insert), "rust", "\n\n")]
        {
            for suffix in [
                String::new(),
                "\n".into(),
                format!("{separator}after"),
                format!("{separator}{}", "wrapped ".repeat(100)),
            ] {
                let source = format!("```{language}\nbody\n```{suffix}");
                let after = 3 + usize::from(suffix.len() <= 1 || suffix.starts_with("\n\n"));
                let expected_source = if suffix.is_empty() {
                    format!("{source}\n\n")
                } else if suffix == "\n" {
                    format!("{source}\n")
                } else {
                    source.clone()
                };
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.cursor = source.find("body").unwrap();
                    editor.anchor = editor.cursor;
                    editor.vim.set_mode(mode);
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_resize(size(px(800.), px(600.)));
                for (key, target) in [
                    ("down", None),
                    ("down", Some(after)),
                    ("up", None),
                    ("up", Some(1)),
                ] {
                    visual.simulate_keystrokes(key);
                    editor.read_with(visual, |editor, _| {
                        let case = format!("{mode:?}, {key}, suffix={suffix:?}");
                        assert_eq!(editor.vim.mode(), mode, "{case}");
                        if let Some(row) = target {
                            assert!(editor.code_language.is_none(), "{case}");
                            assert_eq!(
                                editor.buffer.rope().char_to_line(editor.cursor),
                                row,
                                "{case}"
                            );
                            assert_eq!(editor.buffer.rope().to_string(), expected_source);
                        } else {
                            assert_eq!(
                                editor.code_language_range(),
                                Some(editor.selection()),
                                "{case}"
                            );
                        }
                    });
                }
                if suffix.len() > 100 {
                    editor.update(visual, |editor, cx| {
                        editor.cursor = editor.line_end(after) - 1;
                        editor.anchor = editor.cursor;
                        editor.reveal_cursor();
                        cx.notify();
                    });
                    visual.simulate_keystrokes("up");
                    editor.read_with(visual, |editor, _| {
                        assert!(
                            editor.code_language.is_none(),
                            "wrapped following text must remain navigable"
                        );
                        assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), after);
                    });
                }
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn unclosed_fence_body_is_not_markdown_or_highlighted_code(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            Editor::with_contents(None, "```rust\n# literal heading\n**literal emphasis**", cx)
        });
        editor.read_with(visual, |editor, _| {
            for (row, source) in ["```rust", "# literal heading", "**literal emphasis**"]
                .into_iter()
                .enumerate()
            {
                let projection = editor.project_row(row, 0).1;
                assert_eq!(projection.rich.text, source);
                assert!(!projection.rich.code);
                assert_eq!(projection.heading, 0);
            }
        });
    }

    #[gpui::test]
    fn language_overlay_does_not_capture_document_tail_clicks(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, "```rust\nbody\n```\nafter", cx);
            editor.cursor = 8;
            editor.anchor = 8;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        editor.read_with(visual, |editor, _| {
            assert!(editor.language_layout().is_some());
            let pane = editor.bounds.unwrap();
            let position = editor
                .hit_test(point(pane.center().x, pane.bottom() - px(5.)))
                .unwrap();
            assert_eq!(editor.buffer.rope().char_to_line(position), 3);
        });
    }

    #[gpui::test]
    fn pasting_into_empty_language_preserves_adjacent_fences(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, "```rust\n```\nafter", cx);
            editor.cursor = 3;
            editor.anchor = 3;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.simulate_keystrokes("ctrl-shift-l ctrl-a backspace");
        visual.update(|_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("python".into()))
        });
        visual.simulate_keystrokes("ctrl-v enter");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), "```python\n```\nafter");
            assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 2);
        });
    }

    #[gpui::test]
    fn language_projection_shares_document_history_and_protects_fences(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "```rust\nbody\n```\nafter";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.cursor = 8;
            editor.anchor = 8;
            editor.vim.set_mode(Some(crate::vim::Mode::Normal));
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.simulate_keystrokes("ctrl-shift-l i");
        visual.simulate_input("Python");
        editor.read_with(visual, |editor, _| {
            assert_eq!(
                editor.buffer.rope().to_string(),
                source.replacen("rust", "Python", 1)
            );
            assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 0);
        });
        visual.simulate_keystrokes("escape k u");
        editor.read_with(visual, |editor, _| {
            assert_eq!(
                editor.buffer.rope().to_string(),
                source,
                "body undo sees the same history"
            );
        });
        visual.simulate_keystrokes("ctrl-r ctrl-shift-l i");
        visual.simulate_input("中文😀");
        visual.simulate_keystrokes("escape 0 h shift-j");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.cursor, 3);
            assert_eq!(
                editor.buffer.rope().to_string(),
                source.replacen("rust", "中文😀", 1)
            );
        });
        visual.simulate_keystrokes("i");
        visual.simulate_input("`~Go\n\r");
        visual.simulate_keystrokes("escape k ctrl-shift-l");
        editor.read_with(visual, |editor, _| {
            assert_eq!(
                editor.buffer.rope().to_string(),
                source.replacen("rust", "Go", 1)
            );
            assert_eq!(editor.cursor, 3);
            assert!(editor.code_language.is_some());
        });
    }

    #[gpui::test]
    fn language_projection_keeps_glyphs_hit_testing_and_ime_in_one_coordinate_space(
        cx: &mut TestAppContext,
    ) {
        use gpui::EntityInputHandler;
        cx.update(theme::init);
        for value in ["iiii", "Wi界a\u{301}", ""] {
            let source = format!("```{value}\nbody\n```\nafter");
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.cursor = editor.buffer.rope().line_to_char(1);
                editor.anchor = editor.cursor;
                editor.vim.set_mode(Some(crate::vim::Mode::Normal));
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            let static_origin =
                editor.read_with(visual, |editor, _| editor.language_layout().unwrap().origin);
            visual.simulate_keystrokes("ctrl-shift-l");
            let origin = visual.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    let layout = editor.language_layout().unwrap();
                    assert_eq!(static_origin, layout.origin);
                    let (width, _) = layout.layout.block_cursor(
                        0,
                        gpui::rgb(theme::theme(cx).code_block).into(),
                        window,
                    );
                    if !value.is_empty() {
                        let next =
                            text::grapheme_boundary(editor.buffer.rope(), editor.cursor, true);
                        let advance = layout.position(editor.buffer.rope().char_to_byte(next)).x
                            - layout
                                .position(editor.buffer.rope().char_to_byte(editor.cursor))
                                .x;
                        assert!((f32::from(width - advance.max(px(1.)))).abs() < 0.001);
                    }
                    assert_eq!(
                        editor.hit_test(layout.position(layout.source_byte)),
                        Some(3)
                    );
                    layout.origin
                })
            });
            visual.simulate_keystrokes("i");
            visual.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    assert_eq!(editor.language_layout().unwrap().origin, origin);
                    assert_eq!(editor.selection(), 3..3 + value.chars().count());
                    editor.replace_and_mark_text_in_range(None, "中😀", Some(3..3), window, cx);
                    assert_eq!(
                        editor.buffer.rope().to_string(),
                        "```中😀\nbody\n```\nafter"
                    );
                    assert_eq!(editor.marked_text_range(window, cx), Some(3..6));
                    assert_eq!(
                        editor.selected_text_range(false, window, cx).unwrap().range,
                        6..6
                    );
                    editor.replace_text_in_range(None, "界", window, cx);
                    assert_eq!(editor.buffer.rope().to_string(), "```界\nbody\n```\nafter");
                });
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn language_field_uses_document_vim_commands(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (language, keys, inserted, finish, expected) in [
            ("alpha beta gamma", "2 w d b", "", "", "alpha gamma"),
            ("alpha beta", "c i w", "rust", "escape", "rust beta"),
            ("rust", "v e y end p", "", "", "rustrust"),
            ("rust", "x .", "", "", "st"),
            ("rust", "x u ctrl-r", "", "", "ust"),
            ("rust", "shift-r", "Go", "escape", "Gost"),
            ("rust", "r p", "", "", "pust"),
            ("rust", "shift-v d", "", "", ""),
            ("rust", "d d p", "", "", "rust"),
            ("rust", "y y p", "", "", "rustrust"),
        ] {
            let source = format!("```{language}\nbody\n```\nafter");
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.cursor = editor.buffer.rope().line_to_char(1);
                editor.anchor = editor.cursor;
                editor.vim.set_mode(Some(crate::vim::Mode::Normal));
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            visual.simulate_keystrokes("ctrl-shift-l");
            visual.simulate_keystrokes(keys);
            if !inserted.is_empty() {
                visual.simulate_input(inserted);
            }
            if !finish.is_empty() {
                visual.simulate_keystrokes(finish);
            }
            editor.read_with(visual, |editor, _| {
                editor.code_language.as_ref().expect(keys);
                assert_eq!(
                    editor
                        .buffer
                        .rope()
                        .slice(editor.code_language_range().unwrap())
                        .to_string(),
                    expected,
                    "{language}: {keys}"
                );
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    format!("```{expected}\nbody\n```\nafter"),
                    "field operations edit only the language source range"
                );
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn language_field_vim_search_and_boundary_navigation(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = format!("```alpha beta\n{} beta\n```\nafter", "wrapped ".repeat(60));
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, &source, cx);
            editor.cursor = editor.line_end(1) - 1;
            editor.anchor = editor.cursor;
            editor.vim.set_mode(Some(crate::vim::Mode::Normal));
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.simulate_keystrokes("ctrl-shift-l /");
        visual.simulate_input("beta");
        visual.run_until_parked();
        visual.simulate_keystrokes("enter");
        visual.simulate_keystrokes("n n");
        visual.update(|window, cx| {
            assert!(editor.read(cx).focus.is_focused(window));
            editor.update(cx, |field, cx| {
                use gpui::EntityInputHandler;
                assert_eq!(
                    field.selected_text_range(true, window, cx).unwrap().range,
                    9..9
                );
            });
            assert_eq!(editor.read(cx).buffer.rope().to_string(), source);
        });
        for (keys, row) in [("k j", 3), ("up", 1), ("ctrl-shift-l down", 3)] {
            visual.simulate_keystrokes(keys);
            visual.update(|window, cx| {
                let editor = editor.read(cx);
                assert!(editor.code_language.is_none(), "{keys}");
                assert_eq!(
                    editor.buffer.rope().char_to_line(editor.cursor),
                    row,
                    "{keys}"
                );
                assert!(editor.focus.is_focused(window), "{keys}");
                assert_eq!(editor.buffer.rope().to_string(), source);
            });
        }
    }

    #[gpui::test]
    fn fence_suggestions_survive_the_first_frame_of_each_edit(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, "", cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.simulate_input("```");
        visual.draw(point(px(0.), px(0.)), size(px(800.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        assert!(visual.debug_bounds("pending-code-language").is_none());
        visual.simulate_input("p");
        let initial = visual.debug_bounds("pending-code-language").unwrap().origin;
        for character in ["y", "t", "h", "o", "n"] {
            visual.simulate_input(character);
            let bounds = visual
                .debug_bounds("pending-code-language")
                .expect("typing must not remove suggestions for a frame");
            assert_eq!(bounds.origin, initial);
        }
        visual.simulate_input("zz");
        assert!(
            visual.debug_bounds("pending-code-language").is_none(),
            "no matches means no popup"
        );
        for _ in 0..8 {
            visual.simulate_keystrokes("backspace");
        }
        assert!(
            visual.debug_bounds("pending-code-language").is_none(),
            "an empty query has no popup"
        );
    }

    #[gpui::test]
    fn language_query_remains_filtered_when_it_matches_original(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, "```rust\nbody\n```\nafter", cx);
            editor.cursor = 8;
            editor.anchor = 8;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.simulate_keystrokes("ctrl-shift-l");
        let origin = visual
            .debug_bounds("code-language-suggestions")
            .unwrap()
            .origin;
        for ch in ["r", "u", "s", "t"] {
            visual.simulate_input(ch);
            assert_eq!(
                visual
                    .debug_bounds("code-language-suggestions")
                    .unwrap()
                    .origin,
                origin
            );
        }
        editor.read_with(visual, |editor, _| {
            let (range, choices, _) = editor.language_completion().unwrap();
            assert_eq!(editor.buffer.rope().slice(range).to_string(), "rust");
            assert_eq!(choices, vec!["rust"]);
        });
    }

    #[gpui::test]
    fn indented_fence_draft_keeps_its_column_and_pairs_inside_the_item(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (before, opening, continuation, marker, info, after) in [
            ("- item\n", "  ", "  ", "```", "", ""),
            ("- item\n", "  ", "  ", "```", "rust", "\n- next"),
            ("1. item\n", "   ", "   ", "~~~", "rust", "\n2. next"),
            (
                "- outer\n  - inner\n",
                "    ",
                "    ",
                "````",
                "rust",
                "\n  - next",
            ),
            ("> - item\r\n", ">   ", ">   ", "```", "p", "\r\n> - next"),
            ("- item\n", "  > ", "  > ", "```", "", ""),
            ("", "- ", "  ", "```", "rust", ""),
        ] {
            let eol = if before.ends_with("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            let row = before.lines().count();
            let source = format!("{before}{opening}{}{after}", &marker[..2]);
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.cursor = e.line_end(row);
                e.anchor = e.cursor;
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            let marker_position = |e: &Editor| {
                let line = e.painted.iter().find(|r| r.row == row).unwrap();
                let start = e.buffer.rope().line_to_byte(row) + opening.len();
                (line.position(start), line.position(start + 1))
            };
            let baseline = editor.read_with(visual, |e, _| marker_position(e));
            for ch in marker[2..].chars().chain(info.chars()) {
                visual.simulate_input(&ch.to_string());
                editor.read_with(visual, |e, _| {
                    assert_eq!(marker_position(e), baseline, "{source:?}, {ch}");
                    assert_eq!(e.cursor, e.line_end(row));
                });
            }
            visual.simulate_keystrokes("enter");
            let language = if info == "p" { "python" } else { info };
            let suffix = if after.is_empty() { eol } else { after };
            let expected = format!(
                "{before}{opening}{marker}{language}{eol}{continuation}{eol}{continuation}{marker}{suffix}"
            );
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), expected);
                assert_eq!(e.cursor, e.line_end(row + 1));
                let body = &e
                    .painted
                    .iter()
                    .find(|line| line.row == row + 1)
                    .unwrap()
                    .projection
                    .rich;
                assert!(
                    body.code && body.block.closed_fence && body.block.list_depth > 0,
                    "{source:?}"
                );
                assert!(body.text.is_empty(), "{source:?}: {:?}", body.text);
                // The language overlay maps to the opener, not a document row.
                assert!(!e.painted.iter().any(
                    |line| line.language.is_none() && (line.row == row || line.row == row + 2)
                ));
            });
            visual.simulate_input("中");
            editor.read_with(visual, |e, _| {
                let body = e.project_row(row + 1, 0).1.rich;
                assert!(body.code && body.block.closed_fence);
                assert_eq!(body.text, "中");
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn typing_fence_keeps_existing_glyph_positions(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (source, keys, before, row_num, gap) in [
            ("", "", "", 0, 0.),
            ("Body", "end enter", "Body\n\n", 2, 12.),
            ("Body", "end shift-enter", "Body\n", 1, 0.),
            ("Body\n", "", "Body\n", 1, 0.),
            ("Body\n\n\nFollowing", "down", "Body\n\n\nFollowing", 1, 0.),
            ("> Body", "end enter", "> Body\n> \n> ", 2, 12.),
            ("> Body", "end shift-enter", "> Body\n> ", 1, 0.),
        ] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, source, cx);
                if keys.is_empty() {
                    editor.cursor = editor.buffer.rope().len_chars();
                    editor.anchor = editor.cursor;
                }
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            if !keys.is_empty() {
                visual.simulate_keystrokes(keys);
            }
            let geometry = |e: &Editor| {
                let rope = e.buffer.rope();
                assert_eq!(rope.char_to_line(e.cursor), row_num);
                let row = e.painted.iter().find(|r| r.row == row_num).unwrap();
                if row_num > 0 {
                    let previous = &e.painted[0];
                    assert_eq!(
                        row.bounds.top() - previous.bounds.bottom(),
                        px(gap),
                        "{source:?}"
                    );
                    if row_num > 1 {
                        assert!(e.painted.iter().all(|r| r.row != 1));
                    }
                }
                (
                    row.position(row.source_byte),
                    row.origin.y,
                    row.layout.line_height(),
                )
            };
            let (start, baseline) = editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), before);
                (e.cursor, geometry(e))
            });
            let mut first_tick_end = None;
            for count in 1..=3 {
                visual.simulate_input("`");
                visual.draw(point(px(0.), px(0.)), size(px(800.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                editor.read_with(visual, |e, _| {
                    assert_eq!(geometry(e), baseline, "{source:?}, {count} backticks");
                    let row = e.painted.iter().find(|r| r.row == row_num).unwrap();
                    assert_eq!(row.projection.rich.text, "`".repeat(count));
                    assert!(!row.projection.rich.code);
                    assert_eq!(row.projection.rich.spans.len(), 1);
                    assert_eq!(
                        row.projection.quote_depth,
                        usize::from(source.starts_with("> "))
                    );
                    let edge = row.position(e.buffer.rope().char_to_byte(start + 1));
                    assert_eq!(*first_tick_end.get_or_insert(edge), edge);
                    assert_eq!(e.cursor, start + count);
                    assert_eq!(
                        row.position(e.buffer.rope().char_to_byte(e.cursor)).y,
                        baseline.1
                    );
                });
            }
            visual.simulate_input("python");
            editor.read_with(visual, |e, _| {
                assert_eq!(geometry(e), baseline);
                let projection = e.project_row(row_num, 0).1;
                assert_eq!(projection.rich.spans[0].bytes, 0..3);
                assert_eq!(projection.rich.spans[0].style, language::Style::Comment);
                assert!(!projection.rich.code);
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn language_selection_survives_blink_and_caret_notifications(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, "```rust\nbody\n```\nafter", cx);
            editor.cursor = 8;
            editor.anchor = 8;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.simulate_keystrokes("ctrl-shift-l");
        visual.simulate_input("p");
        visual.simulate_keystrokes("down up");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.selected_language(), Some("python"));
        });
        editor.update(visual, |_, cx| cx.notify());
        visual.run_until_parked();
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(500));
        visual.run_until_parked();
        visual.simulate_keystrokes("left");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.selected_language(), Some("python"));
        });
        visual.simulate_keystrokes("down");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.selected_language(), Some("protobuf"));
        });
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("bash");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.code_language.as_ref().unwrap().selected, None);
        });
    }

    #[gpui::test]
    fn vim_language_field_requires_insert_and_keeps_navigation(cx: &mut TestAppContext) {
        use gpui::EntityInputHandler;
        cx.update(theme::init);
        let source = "```rust\nbody\n```\nafter";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.cursor = 11;
            editor.anchor = 11;
            editor.vim.set_mode(Some(crate::vim::Mode::Normal));
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.simulate_keystrokes("ctrl-shift-l");
        editor.read_with(visual, |editor, _| {
            assert!(editor.code_language.is_some());
            assert!(!editor.vim.accepts_text());
        });
        visual.simulate_input("q");
        visual.update(|window, cx| {
            editor.update(cx, |input, cx| {
                input.replace_text_in_range(None, "paste", window, cx);
                input.replace_and_mark_text_in_range(None, "中文", None, window, cx);
                assert_eq!(input.buffer.rope().to_string(), source);
            });
        });
        visual.simulate_keystrokes("l");
        visual.update(|window, cx| {
            editor.update(cx, |input, cx| {
                assert_eq!(
                    input.selected_text_range(true, window, cx).unwrap().range,
                    4..4
                );
            });
        });
        visual.simulate_keystrokes("h k");
        editor.read_with(visual, |editor, _| {
            assert!(editor.code_language.is_none());
            assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 1);
            assert_eq!(editor.buffer.rope().to_string(), source);
        });
        visual.simulate_keystrokes("ctrl-shift-l i");
        visual.update(|window, cx| {
            editor.update(cx, |input, cx| {
                assert_eq!(
                    input.selected_text_range(false, window, cx).unwrap().range,
                    3..7
                );
            });
        });
        visual.simulate_input("python");
        visual.simulate_keystrokes("escape");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.vim.mode(), Some(crate::vim::Mode::Normal));
            assert!(!editor.vim.accepts_text());
        });
        visual.simulate_keystrokes("j");
        editor.read_with(visual, |editor, _| {
            assert!(editor.code_language.is_none());
            assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 3);
            assert_eq!(
                editor.buffer.rope().to_string(),
                source.replacen("rust", "python", 1)
            );
        });
    }

    #[gpui::test]
    fn opening_language_suggestions_confirm_before_rendering(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (prefix, eol) in [("", "\n"), ("> ", "\r\n")] {
            let source = format!("{eol}after");
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let editor = Editor::with_contents(None, &source, cx);
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            visual.simulate_input(&format!("{prefix}```p"));
            editor.read_with(visual, |editor, _| {
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    format!("{prefix}```p{eol}after")
                );
                let projection = editor.project_row(0, 0).1;
                assert_eq!(projection.rich.text, "```p");
                assert_eq!(projection.quote_depth, usize::from(!prefix.is_empty()));
                assert!(!projection.rich.code);
                assert!(
                    editor
                        .painted
                        .iter()
                        .all(|row| row.code_copy_bounds(&editor.typography.document).is_none())
                );
                assert_eq!(editor.selected_language(), Some("python"));
            });
            visual.simulate_keystrokes("down");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.selected_language(), Some("protobuf"))
            });
            visual.simulate_keystrokes("up enter");
            let expected = format!("{prefix}```python{eol}{prefix}{eol}{prefix}```{eol}after");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), expected);
                assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 1);
                assert!(editor.project_row(1, 0).1.rich.code);
                assert!(editor.pending_fence.is_none());
            });
            visual.simulate_keystrokes("ctrl-z");
            editor.read_with(visual, |editor, _| {
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    format!("{prefix}```p{eol}after")
                );
                assert!(!editor.project_row(0, 0).1.rich.code);
                assert_eq!(editor.pending_fence, Some(0));
            });
            visual.simulate_keystrokes("ctrl-shift-z");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), expected)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn draft_confirmation_handles_plain_custom_and_deleted_markers(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for language in ["", "custom-lang"] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let editor = Editor::with_contents(None, "", cx);
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            visual.simulate_input("```");
            visual.simulate_keystrokes("backspace");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), "``");
                assert!(editor.pending_fence.is_none());
            });
            visual.simulate_input(&format!("`{language}"));
            visual.simulate_keystrokes("enter");
            editor.read_with(visual, |editor, _| {
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    format!("```{language}\n\n```\n")
                );
                assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 1);
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn down_enters_footer_only_after_the_last_visual_line(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for mode in [None, Some(vim::Mode::Insert)] {
            let source = format!("```rust\nfirst\n{}\n```\nafter", "long ".repeat(60));
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.cursor = 8;
                editor.anchor = 8;
                editor.vim.set_mode(mode.map(|_| vim::Mode::Normal));
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            if mode.is_some() {
                visual.simulate_keystrokes("i");
            }
            visual.simulate_keystrokes("down");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 2);
                assert!(editor.code_language.is_none());
            });
            visual.simulate_keystrokes("down");
            editor.read_with(visual, |editor, _| {
                assert!(
                    editor.code_language.is_none(),
                    "wrapped code must remain navigable"
                )
            });
            editor.update(visual, |editor, cx| {
                editor.cursor = editor.line_end(2).saturating_sub(1);
                editor.anchor = editor.cursor;
                editor.reveal_cursor();
                cx.notify();
            });
            visual.simulate_keystrokes("down");
            visual.update(|window, cx| {
                let editor = editor.read(cx);
                assert!(editor.code_language.is_some());
                assert_eq!(editor.vim.mode(), mode);
                assert!(editor.focus.is_focused(window));
                assert_eq!(editor.buffer.rope().to_string(), source);
            });
            visual.simulate_input("p");
            visual.simulate_keystrokes("down up");
            visual.simulate_keystrokes("enter");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 4);
                assert!(editor.code_language.is_none());
                assert_eq!(editor.vim.mode(), mode);
                assert!(editor.buffer.rope().to_string().starts_with("```python\n"));
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vim_moves_through_blank_and_wrapped_code_lines(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |value| {
                value
                    .theme_style_override(theme::LIGHT_NAME)
                    .code_line_height = Some(16);
            });
        });
        let source = format!(
            "before\n```rust\nfirst\n\n{}\nlast\n```\nafter",
            "long ".repeat(72)
        );
        for (mode, enter, down, up) in [
            (vim::Mode::Normal, "", "j", "k"),
            (vim::Mode::Insert, "i", "down", "up"),
            (vim::Mode::Visual, "v", "j", "k"),
            (vim::Mode::VisualLine, "shift-v", "down", "up"),
        ] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.cursor = editor.buffer.rope().line_to_char(2);
                editor.anchor = editor.cursor;
                editor.vim.set_mode(Some(vim::Mode::Normal));
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(480.), px(800.)));
            if !enter.is_empty() {
                visual.simulate_keystrokes(enter);
            }
            let wrapped_lines = editor.read_with(visual, |editor, _| {
                let row = editor.painted.iter().find(|row| row.row == 4).unwrap();
                let lines = (row.layout.height() / px(row.layout.line_height())).round() as usize;
                assert!(lines > 3);
                lines
            });
            let stops: Vec<_> = [(2, 0), (3, 0)]
                .into_iter()
                .chain((0..wrapped_lines).map(|line| (4, line)))
                .chain([(5, 0)])
                .collect();
            for (&expected, key) in stops[1..]
                .iter()
                .map(|stop| (stop, down))
                .chain(stops[..stops.len() - 1].iter().rev().map(|stop| (stop, up)))
            {
                visual.simulate_keystrokes(key);
                editor.read_with(visual, |editor, _| {
                    let rope = editor.buffer.rope();
                    let row = rope.char_to_line(editor.cursor);
                    let painted = editor.painted.iter().find(|item| item.row == row).unwrap();
                    let y = painted.position(rope.char_to_byte(editor.cursor)).y - painted.origin.y;
                    let line = (y / px(painted.layout.line_height())).round() as usize;
                    assert_eq!((row, line), expected, "{mode:?}, key {key}");
                    assert_eq!(editor.vim.mode(), Some(mode));
                    if mode.is_visual() {
                        assert_eq!(editor.anchor, rope.line_to_char(2));
                    }
                    assert!(editor.code_language.is_none());
                    assert_eq!(rope.to_string(), source);
                });
            }
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn language_picker_enter_confirms_and_exits(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "> ~~~rust\r\n> let 中文 = 1;\r\n> ~~~\r\n";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.cursor = source[..source.find("中文").unwrap()].chars().count();
            editor.anchor = editor.cursor + 2;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.simulate_keystrokes("ctrl-shift-l");
        visual.simulate_input("python");
        visual.simulate_keystrokes("enter");
        editor.read_with(visual, |editor, _| {
            assert_eq!(
                editor.buffer.rope().to_string(),
                format!("{}\r\n", source.replacen("rust", "python", 1))
            );
            assert_eq!(editor.cursor, editor.buffer.rope().len_chars());
            assert!(editor.selection().is_empty());
            assert!(editor.code_language.is_none());
        });
        visual.simulate_keystrokes("ctrl-z");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), source)
        });
        visual.simulate_keystrokes("ctrl-home ctrl-shift-l");
        visual.simulate_input("bash");
        visual.simulate_keystrokes("escape");
        editor.read_with(visual, |editor, _| {
            assert_eq!(
                editor.buffer.rope().to_string(),
                source.replacen("rust", "bash", 1)
            );
            assert!(editor.code_language.is_none());
        });
        visual.simulate_keystrokes("ctrl-z");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), source)
        });
    }

    #[gpui::test]
    fn adjacent_fences_offer_a_blank_body_and_preserve_quotes(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (source, expected) in [
            ("```rust\n```\n", "```rust\nhello\n```\n"),
            (
                "> ~~~rust\r\n> ~~~\r\n",
                "> ~~~rust\r\n> hello\r\n> ~~~\r\n",
            ),
        ] {
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
            visual.draw(point(px(0.), px(0.)), size(px(800.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            editor.update(visual, |editor, cx| {
                assert!(editor.painted[0].projection.rich.text.is_empty());
                assert!(editor.painted[0].code_first());
                editor.cursor = editor.visual_edge(0, false);
                editor.anchor = editor.cursor;
                editor.insert_text("hello", cx);
                assert_eq!(editor.buffer.rope().to_string(), expected);
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn language_enter_reuses_or_creates_an_outside_line(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            for suffix in [
                "",
                eol,
                &format!("{eol}after"),
                &format!("{eol}```js{eol}x{eol}```"),
            ] {
                let source = format!("~~~rust{eol}body{eol}~~~{suffix}");
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.cursor = editor.buffer.rope().line_to_char(1);
                    editor.anchor = editor.cursor;
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_resize(size(px(800.), px(600.)));
                visual.simulate_keystrokes("ctrl-shift-l");
                visual.simulate_input("python");
                visual.simulate_keystrokes("enter");
                editor.read_with(visual, |editor, _| {
                    let mut expected = source.replacen("rust", "python", 1);
                    let mut row = 3;
                    if suffix.is_empty() {
                        expected.push_str(&eol.repeat(2));
                        row += 1;
                    } else if suffix == eol {
                        expected.push_str(eol);
                        row += 1;
                    } else if suffix.contains("```js") {
                        let at = expected.find("```js").unwrap();
                        expected.insert_str(at, &eol.repeat(2));
                        row += 1;
                    }
                    assert_eq!(editor.buffer.rope().to_string(), expected);
                    assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), row);
                    assert!(!editor.project_row(row, 0).1.rich.block.in_fence);
                    assert!(editor.selection().is_empty());
                });
                visual.simulate_keystrokes("ctrl-z");
                editor.read_with(visual, |editor, _| {
                    assert_eq!(
                        editor.buffer.rope().to_string(),
                        source,
                        "one undo restores header and EOF"
                    );
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn theme_code_spacing_is_symmetric_and_independent_of_language_controls(
        cx: &mut TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        for prefix in ["", "> "] {
            for body in ["body".to_string(), "wrapped ".repeat(24)] {
                let source = format!(
                    "{prefix}before\n{prefix}```rust\n{prefix}{body}\n{prefix}```\n{prefix}after"
                );
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.cursor = editor.buffer.rope().line_to_char(2);
                    editor.anchor = editor.cursor;
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_resize(size(px(1000.), px(900.)));
                for (horizontal, x, y) in [
                    (0, 0, 0),
                    (24, 8, 0),
                    (8, 0, 6),
                    (0, 12, 24),
                    (64, 6, 12),
                    (6, 64, 64),
                ] {
                    visual.update(|_, cx| {
                        settings::update(cx, |value| {
                            let style = value.theme_style_override(theme::LIGHT_NAME);
                            style.code_padding = Some(horizontal);
                            style.code_vertical_padding = Some(x);
                            style.code_margin = Some(y);
                        })
                    });
                    editor.update(visual, |editor, cx| {
                        editor.cursor = editor.buffer.rope().line_to_char(2);
                        editor.anchor = editor.cursor;
                        editor.reveal_cursor();
                        cx.notify();
                    });
                    visual.draw(point(px(0.), px(0.)), size(px(1000.), px(900.)), |_, _| {
                        editor.clone().into_any_element()
                    });
                    let geometry = |editor: &Editor| {
                        let row = |index| {
                            editor
                                .painted
                                .iter()
                                .find(|row| row.row == index && row.language.is_none())
                                .unwrap()
                        };
                        let before = row(0);
                        let code = row(2);
                        let after = row(4);
                        let block = code.code_background_bounds(&editor.typography.document);
                        assert!(
                            (code.origin.x - block.left() - px(f32::from(horizontal))).abs()
                                < px(0.001)
                        );
                        assert!((code.origin.y - block.top() - px(f32::from(x))).abs() < px(0.001));
                        assert!(
                            (block.bottom()
                                - code.origin.y
                                - code.layout.height()
                                - px(f32::from(x)))
                            .abs()
                                < px(0.001)
                        );
                        assert!(
                            (block.top() - before.bounds.bottom() - px(f32::from(y))).abs()
                                < px(0.001)
                        );
                        assert!(
                            (after.bounds.top() - block.bottom() - px(f32::from(y))).abs()
                                < px(0.001)
                        );
                        if let Some(label) = editor.language_layout() {
                            assert_eq!(label.bounds.top(), block.bottom() + px(2.));
                            assert_eq!(label.bounds.right(), block.right());
                            assert_eq!(label.bounds.size.height, px(20.));
                        }
                        (before.bounds, block, code.origin, after.bounds)
                    };
                    let expected = editor.read_with(visual, |editor, _| geometry(editor));
                    visual.simulate_keystrokes("ctrl-shift-l");
                    editor.read_with(visual, |editor, _| assert_eq!(geometry(editor), expected));
                    visual.simulate_input("python");
                    editor.read_with(visual, |editor, _| assert_eq!(geometry(editor), expected));
                    visual.simulate_keystrokes("enter");
                    editor.read_with(visual, |editor, _| {
                        assert!(editor.language_layout().is_none());
                        assert_eq!(geometry(editor), expected);
                    });
                }
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn language_overlay_is_outside_code_and_only_active_block_is_clickable(
        cx: &mut TestAppContext,
    ) {
        cx.update(theme::init);
        for gap in ["", "\n"] {
            let source = format!("```rust\nfirst\nlast\n```\n{gap}after");
            let (editor, visual) = cx.add_window_view(|_, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.cursor = editor.buffer.rope().line_to_char(1);
                editor.anchor = editor.cursor;
                editor
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            let (target, after_offset) = editor.read_with(visual, |editor, _| {
                let first = editor.painted.iter().find(|row| row.row == 1).unwrap();
                let last = editor.painted.iter().find(|row| row.row == 2).unwrap();
                let label = last
                    .code_language_bounds(&editor.typography.document, 1.)
                    .unwrap();
                let after = editor
                    .painted
                    .iter()
                    .find(|row| row.projection.rich.text == "after")
                    .unwrap();
                let block = last.code_background_bounds(&editor.typography.document);
                assert_eq!(label.top(), block.bottom() + px(2.));
                assert_eq!(label.right(), block.right());
                assert!(
                    first
                        .code_copy_bounds(&editor.typography.document)
                        .is_some()
                );
                assert!(
                    first
                        .code_language_bounds(&editor.typography.document, 1.)
                        .is_none()
                );
                assert_eq!(editor.code_language_at(label.center()), Some(0));
                (label.center(), after.bounds.top() - first.bounds.top())
            });
            visual.simulate_click(target, Default::default());
            visual.simulate_input("python");
            visual.simulate_keystrokes("enter");
            editor.read_with(visual, |editor, _| {
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    source.replacen("rust", "python", 1)
                );
                assert_eq!(
                    editor.buffer.rope().char_to_line(editor.cursor),
                    4 + usize::from(!gap.is_empty()),
                );
                assert!(editor.selection().is_empty());
            });
            editor.update(visual, |editor, cx| {
                editor.cursor = editor.buffer.rope().len_chars();
                editor.anchor = editor.cursor;
                assert!(editor.code_language_at(target).is_none());
                cx.notify();
            });
            visual.draw(point(px(0.), px(0.)), size(px(800.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            editor.read_with(visual, |editor, _| {
                let after = editor
                    .painted
                    .iter()
                    .find(|row| row.projection.rich.text == "after")
                    .unwrap();
                let first = editor.painted.iter().find(|row| row.row == 1).unwrap();
                assert_eq!(
                    after.bounds.top() - first.bounds.top(),
                    after_offset,
                    "leaving the block must not reflow (caret reveal may scroll)"
                );
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn choosing_a_language_keeps_selection_and_escape_does_not_edit(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "```rust\n中文\n```\nafter";
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.cursor = 8;
            editor.anchor = 10;
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.open_code_language(0, window, cx);
                editor.finish_code_language(Some("python"), None, cx);
                assert_eq!(
                    editor.buffer.rope().slice(editor.selection()).to_string(),
                    "中文"
                );
                editor.open_code_language(0, window, cx);
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    source.replacen("rust", "python", 1)
                );
            });
        });
        visual.simulate_keystrokes("escape");
        editor.read_with(visual, |editor, _| {
            assert!(editor.code_language.is_none());
            assert_eq!(
                editor.buffer.rope().slice(editor.selection()).to_string(),
                "中文"
            );
        });
    }

    #[gpui::test]
    fn language_shortcut_reveals_an_offscreen_footer(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = format!(
            "```rust\n{}{}\n```\n",
            "line\n".repeat(80),
            "x".repeat(3000)
        );
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, &source, cx);
            editor.cursor = 8;
            editor.anchor = 8;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.simulate_keystrokes("ctrl-shift-l");
        // Reveal lays out the offscreen footer; the following frame mounts its input.
        visual.draw(point(px(0.), px(0.)), size(px(800.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.read_with(visual, |editor, _| {
            let footer = editor
                .painted
                .iter()
                .find_map(|row| row.code_language_bounds(&editor.typography.document, 1.))
                .unwrap();
            let pane = editor.bounds.unwrap();
            assert!(footer.top() >= pane.top());
            assert!(footer.bottom() <= pane.bottom());
            assert_eq!(
                editor.cursor, 3,
                "the document caret edits the projected source range"
            );
        });
        visual.simulate_input("python");
        visual.simulate_keystrokes("enter");
        editor.read_with(visual, |editor, _| {
            assert_eq!(
                editor.buffer.rope().to_string(),
                format!("{}\n", source.replacen("rust", "python", 1))
            );
            assert_eq!(editor.cursor, editor.buffer.rope().len_chars());
        });
    }

    #[gpui::test]
    fn compact_body_geometry_is_independent_of_language(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        for line_height in [16, 24, 40] {
            cx.update(|cx| {
                settings::update(cx, |value| {
                    value
                        .theme_style_override(theme::LIGHT_NAME)
                        .code_line_height = Some(line_height);
                });
            });
            let mut geometry = Vec::new();
            for language in ["", "python"] {
                let source = format!("```{language}\npass\n```\n");
                let (editor, visual) = cx.add_window_view(|_, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.cursor = source.find("pass").unwrap();
                    editor.anchor = editor.cursor;
                    editor
                });
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                    editor.clone().into_any_element()
                });
                visual.update(|window, cx| {
                    editor.update(cx, |editor, cx| {
                        let row = &editor.painted[0];
                        assert_eq!(row.row, 1);
                        assert!(
                            editor
                                .painted
                                .iter()
                                .filter(|row| row.language.is_none())
                                .all(|row| row.row != 0 && row.row != 2)
                        );
                        let body = row;
                        let padding =
                            px(f32::from(editor.typography.document.code_vertical_padding));
                        let margin = px(f32::from(editor.typography.document.code_margin));
                        let background = row.code_background_bounds(&editor.typography.document);
                        assert_eq!(
                            row.bounds.size.height,
                            row.layout.height() + padding * 2. + margin
                        );
                        let next = editor.painted.iter().find(|row| row.row == 3).unwrap();
                        assert_eq!(next.bounds.top() - background.bottom(), margin);
                        assert_eq!(next.bounds.size.height, next.layout.height());
                        assert_eq!(row.origin.y, background.top() + padding);
                        let bottom = background.bottom() - body.origin.y - body.layout.height();
                        assert!((bottom - padding).abs() < px(0.001));
                        assert!(
                            ((row.origin.y - background.top()) + bottom - padding * 2.).abs()
                                < px(0.001)
                        );
                        assert_eq!(row.layout.line_height(), body.layout.line_height());
                        let copy = row.code_copy_bounds(&editor.typography.document).unwrap();
                        assert_eq!(copy.size, size(px(20.), px(20.)));
                        assert_eq!(copy.top(), background.top() + px(super::COPY_MARGIN));
                        assert_eq!(
                            editor.code_copy_at(copy.center()),
                            row.projection.rich.block.fence_lines.clone()
                        );
                        assert_eq!(
                            editor.surface_cursor(copy.center()),
                            CursorStyle::PointingHand
                        );
                        if language.is_empty() {
                            let hint = editor_layout::TextLayout::with_typography(
                                &language::RichLine {
                                    text: i18n::t!("editor.text_placeholder").into(),
                                    code: true,
                                    ..Default::default()
                                },
                                0,
                                true,
                                false,
                                row.bounds.size.width,
                                language::Alignment::Left,
                                window,
                                &theme::theme(cx),
                                &editor.typography,
                            );
                            assert_eq!(hint.line_height(), row.layout.line_height());
                        }
                        geometry.push((row.origin, row.bounds, row.layout.line_height()));
                        let position = row.position(source.find("pass").unwrap());
                        let height = row.layout.line_height();
                        let ime = gpui::EntityInputHandler::bounds_for_range(
                            editor,
                            editor.cursor..editor.cursor,
                            editor.bounds.unwrap(),
                            window,
                            cx,
                        )
                        .unwrap();
                        assert_eq!(ime.origin, position);
                        assert_eq!(ime.size.height, px(height));
                    });
                    window.remove_window();
                });
            }
            assert_eq!(geometry[0], geometry[1], "code line height {line_height}");
        }
    }

    #[gpui::test]
    fn language_label_does_not_trap_up(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        for line_height in [16, 24, 40] {
            cx.update(|cx| {
                settings::update(cx, |value| {
                    value
                        .theme_style_override(theme::LIGHT_NAME)
                        .code_line_height = Some(line_height);
                });
            });
            for language in ["", "python"] {
                for (vim, key) in [(false, "up"), (true, "up"), (true, "k")] {
                    let source = format!("before\n```{language}\npass\n```\n");
                    let (editor, visual) = cx.add_window_view(|window, cx| {
                        let mut editor = Editor::with_contents(None, &source, cx);
                        editor.cursor = "before\n```".len();
                        editor.anchor = editor.cursor;
                        if vim {
                            editor.vim.set_mode(Some(vim::Mode::Normal));
                        }
                        window.focus(&editor.focus, cx);
                        editor
                    });
                    visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                        editor.clone().into_any_element()
                    });
                    visual.simulate_keystrokes(key);
                    visual.update(|window, cx| {
                        let editor = editor.read(cx);
                        assert_eq!(
                            editor.buffer.rope().char_to_line(editor.cursor),
                            0,
                            "height={line_height}, language={language}, vim={vim}, key={key}"
                        );
                        assert_eq!(editor.buffer.rope().to_string(), source);
                        window.remove_window();
                    });
                }
            }
        }
    }

    #[gpui::test]
    fn compact_code_keeps_bottom_padding_without_trapping_down(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |value| {
                value
                    .theme_style_override(theme::LIGHT_NAME)
                    .code_line_height = Some(16);
            });
        });
        let (editor, visual) = cx.add_window_view(|_, cx| {
            Editor::with_contents(None, "```rust\nfirst\nlast\n```\nafter", cx)
        });
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|_, cx| {
            editor.update(cx, |editor, _| {
                let last = editor.painted.iter().find(|row| row.row == 2).unwrap();
                assert_eq!(editor.typography.document.code_line_height, 16);
                assert!(
                    (last
                        .code_background_bounds(&editor.typography.document)
                        .bottom()
                        - last.origin.y
                        - last.layout.height()
                        - px(f32::from(editor.typography.document.code_vertical_padding)))
                    .abs()
                        < px(0.001)
                );
                editor.cursor = editor.buffer.rope().line_to_char(2);
                assert_eq!(
                    editor
                        .buffer
                        .rope()
                        .char_to_line(editor.vertical_position(true)),
                    4
                );
            });
        });
    }

    #[gpui::test]
    fn copy_button_copies_fenced_source_without_editing(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source in [
            "```rust\n  let 中文 = 1;\n\n```",
            "~~~\r\n\ttext\r\n~~~",
            "> ```text\n>   quoted\n> ```",
            "```\n```",
        ] {
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|_, cx| {
                editor.update(cx, |editor, cx| {
                    let row = &editor.painted[0];
                    let bounds = row.code_copy_bounds(&editor.typography.document).unwrap();
                    let block = row.code_background_bounds(&editor.typography.document);
                    assert_eq!(bounds.top() - block.top(), block.right() - bounds.right());
                    assert_eq!(bounds.size, size(px(20.), px(20.)));
                    let target = bounds.center();
                    assert_eq!(editor.surface_cursor(target), CursorStyle::PointingHand);
                    let selection = editor.selection();
                    editor.copy_code(editor.code_copy_at(target).unwrap(), cx);
                    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), source);
                    assert_eq!(editor.selection(), selection);
                    assert_eq!(editor.buffer.rope().to_string(), source);
                    assert!(!editor.is_dirty());
                    editor.source_mode = true;
                    assert!(editor.code_copy_at(target).is_none());
                });
            });
        }
    }
}
