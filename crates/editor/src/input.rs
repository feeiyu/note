use super::*;
use crate::interaction::Command;

impl Editor {
    pub(super) fn deselect(&mut self, cx: &mut Context<Self>) {
        if self.vim.is_visual() {
            self.exit_vim_selection(cx);
        } else if self.has_multi_cursor() || !self.selection().is_empty() || self.marked.is_some() {
            self.move_host_cursor(self.cursor, false, cx);
        }
        self.pending_select_all = None;
        self.selection_drag = None;
    }

    pub(super) fn input_text<'a>(&self, text: &'a str) -> std::borrow::Cow<'a, str> {
        if self.code_language.is_some() {
            text.replace(['\r', '\n', '`', '~'], "").into()
        } else {
            text.into()
        }
    }

    fn apply_input(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        composing: bool,
        selection: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        if !self.vim.accepts_text()
            || self.context_menu.is_some()
            || self.table_picker.is_some()
            || self.mermaid_inspector.is_some()
        {
            return;
        }
        if !composing
            && range.is_none()
            && let Some(queue) = self.line_input_queue(text)
        {
            queue.push_str(text);
            return;
        }
        self.finish_lines(cx);
        if composing && (self.loading || self.in_media_preview(self.cursor)) {
            return;
        }
        let text = self.input_text(text);
        let text = text.as_ref();
        let range = range.map(|range| self.utf16_to_chars(range));
        if self.replace_input_for_cursors(range.clone(), text, composing, selection.clone(), cx) {
            return;
        }
        let typed = range.is_none() && self.marked.is_none();
        let mut range = range
            .or(self.marked.clone())
            .unwrap_or_else(|| self.selection());
        if range.is_empty()
            && self.marked.is_none()
            && !matches!(
                self.vim.mode(),
                Some(vim::Mode::Insert | vim::Mode::Replace)
            )
        {
            let position = self.rendered_caret(range.start);
            range = position..position;
        }
        if !composing {
            if typed
                && text == " "
                && range == (self.cursor..self.cursor)
                && self.exit_empty_quote(true, cx)
            {
                return;
            }
            if !typed || !self.autoclose_input(range.clone(), text, cx) {
                self.replace_user(range, text, cx);
            }
            return;
        }
        let range = self.language_clip(range);
        let cursor = range.start + text.chars().count();
        let start = self.replace_input_at(range, text, cursor, cx);
        let inserted = Rope::from_str(text);
        self.marked = (!text.is_empty()).then_some(start..start + inserted.len_chars());
        if let Some(selection) = selection {
            self.anchor =
                start + inserted.utf16_cu_to_char(selection.start.min(inserted.len_utf16_cu()));
            self.cursor =
                start + inserted.utf16_cu_to_char(selection.end.min(inserted.len_utf16_cu()));
        }
        self.reveal_cursor();
        self.request_analysis(false);
    }

    fn utf16_to_chars(&self, range: Range<usize>) -> Range<usize> {
        let rope = self.buffer.rope();
        let len = rope.len_utf16_cu();
        rope.utf16_cu_to_char(range.start.min(len))..rope.utf16_cu_to_char(range.end.min(len))
    }

    fn to_utf16(&self, range: Range<usize>) -> Range<usize> {
        let rope = self.buffer.rope();
        rope.char_to_utf16_cu(range.start)..rope.char_to_utf16_cu(range.end)
    }

    pub(crate) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        if self.table_picker.is_some() {
            self.table_picker_key(key, window, cx);
            return;
        }
        if self.pending_lines.is_some()
            && (key.modifiers.control
                || key.modifiers.platform
                || key.modifiers.alt
                || key.key.len() != 1
                || self.line_input_queue(&key.key).is_none())
        {
            self.finish_lines(cx);
        }
        if self.embedded.is_some() {
            let command = key.modifiers.control || key.modifiers.platform;
            // File commands belong to the drawing host. Do not let the
            // embedded editor overwrite its attachment-base file.
            if command && matches!(key.key.as_str(), "s" | "w" | "n" | "o" | "tab") {
                return;
            }
            if command && key.key == "enter" && self.marked.is_none() {
                return;
            }
        }
        if self.toolbar_visible && self.toolbar.focus.is_focused(window) {
            self.format_toolbar_key(event, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.context_menu.is_none()
            && !((key.modifiers.control || key.modifiers.platform) && key.key == "c")
            && !(key.modifiers.control && key.key == "m")
            && self.table_interaction.clear_selection()
        {
            cx.notify();
            if key.key == "escape" {
                self.table_interaction.clear_hover();
                cx.stop_propagation();
                return;
            }
        }
        if self.inspector_key(key, cx) {
            cx.stop_propagation();
            return;
        }
        if self.menu_key(&key.key, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.search_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        // Query fields own text/IME input. Their unhandled printable keys may
        // bubble here, but must not become Normal-mode document commands.
        if !self.focus.is_focused(window) {
            return;
        }
        if key.key == "escape" && self.vim.mode().is_none() && self.finish_inline_edit() {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if !key.modifiers.control
            && !key.modifiers.platform
            && !key.modifiers.alt
            && (!key.modifiers.shift || key.key == "enter")
            && self.code_language_key(&key.key, cx)
        {
            cx.stop_propagation();
            return;
        }
        // Close the editor's own tools first. Only a bare Escape (outside
        // Vim or composition) finishes the sticky note edit.
        if self.embedded.is_some()
            && key.key == "escape"
            && self.marked.is_none()
            && self.vim.mode().is_none()
            && !self.has_multi_cursor()
        {
            return;
        }
        if key.key == "enter"
            && key.modifiers.number_of_modifiers() == 0
            && self.edit_preview_at_caret(settings::PreviewEditTrigger::Enter, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.vim_key(event, window, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if !key.modifiers.control
            && !key.modifiers.platform
            && !key.modifiers.alt
            && !key.modifiers.shift
            && !self.has_multi_cursor()
            && self.math_prediction_key(&key.key, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        let command = key.modifiers.control || key.modifiers.platform;
        let select = key.modifiers.shift;
        if self.has_multi_cursor()
            && self.vim.accepts_text()
            && self.marked.is_none()
            && self.multi_cursor_motion(key, cx)
        {
            cx.stop_propagation();
            return;
        }
        let table_delete =
            command && select && key.key == "backspace" && self.cell_at(self.cursor).is_some();
        if text_input::word_modifier(key)
            && !table_delete
            && matches!(key.key.as_str(), "left" | "right" | "backspace" | "delete")
        {
            match key.key.as_str() {
                "left" | "right" => {
                    self.restore_host_endpoints();
                    let position = self.word_position_from(self.cursor, key.key == "right");
                    self.move_host_cursor(position, select, cx);
                }
                _ => self.delete_word(key.key == "delete", cx),
            }
        } else if key.modifiers.platform
            && !key.modifiers.control
            && !key.modifiers.alt
            && matches!(key.key.as_str(), "left" | "right" | "up" | "down")
        {
            self.restore_host_endpoints();
            let row = self.buffer.rope().char_to_line(self.cursor);
            let position = match key.key.as_str() {
                "left" | "right" => self.visual_edge(row, key.key == "right"),
                "up" => 0,
                _ => self.buffer.rope().len_chars(),
            };
            self.move_host_cursor(position, select, cx);
        } else if command {
            match key.key.as_str() {
                "n" => self.execute(Command::New, cx),
                "o" => self.execute(Command::Open, cx),
                "s" => self.execute(Command::Save, cx),
                "w" => self.execute(Command::Close, cx),
                "tab" => cx.emit(EditorEvent::CycleTab(if select { -1 } else { 1 })),
                "l" if select => {
                    let row = self.buffer.rope().char_to_line(self.cursor);
                    if let Some(lines) = self.project_row(row, 0).1.rich.block.fence_lines {
                        self.open_code_language(lines.start, window, cx);
                    }
                }
                "enter" if self.cell_at(self.cursor).is_some() => {
                    self.table_action(language::TableAction::InsertRow, cx)
                }
                "backspace" if select && self.cell_at(self.cursor).is_some() => {
                    self.table_action(language::TableAction::DeleteRow, cx)
                }
                "e" if self.cell_at(self.cursor).is_some() => {
                    let (table, cell) = self.cell_at(self.cursor).unwrap();
                    self.select_cell(&table, cell.row, cell.column, true, cx);
                }
                "a" => self.execute(Command::SelectAll, cx),
                "c" => self.execute(Command::Copy, cx),
                "x" => self.execute(Command::Cut, cx),
                "v" if select => self.execute(Command::PastePlainText, cx),
                "v" => self.execute(Command::Paste, cx),
                "z" | "y" => self.execute(
                    if select || key.key == "y" {
                        Command::Redo
                    } else {
                        Command::Undo
                    },
                    cx,
                ),
                "home" => self.move_host_cursor(0, select, cx),
                "end" => self.move_host_cursor(self.buffer.rope().len_chars(), select, cx),
                _ => return,
            }
        } else {
            let row = self.buffer.rope().char_to_line(self.cursor);
            match key.key.as_str() {
                "left" => {
                    let position = if !select && !self.selection().is_empty() {
                        self.selection().start
                    } else {
                        self.visual_step(false)
                    };
                    self.move_cursor(position, select, cx);
                }
                "right" => {
                    let position = if !select && !self.selection().is_empty() {
                        self.selection().end
                    } else {
                        self.visual_step(true)
                    };
                    self.move_cursor(position, select, cx);
                }
                "up" | "down"
                    if !select && self.code_block_vertical(key.key == "down", window, cx) => {}
                "down"
                    if !select
                        && (self.exit_trailing_preview(cx)
                            || self.exit_trailing_code_block(cx)) => {}
                "up" | "down" => {
                    let down = key.key == "down";
                    // No adjacent display line: select the rest of this line
                    // just as Shift+Home/End would (including projected text).
                    let position = self
                        .vertical_position_from(self.cursor, down, &mut None, &mut None)
                        .unwrap_or_else(|| {
                            if select {
                                self.visual_edge(row, down)
                            } else {
                                self.cursor
                            }
                        });
                    self.move_cursor(position, select, cx);
                }
                "pageup" | "pagedown" => {
                    self.move_page(key.key == "pagedown", select, window, cx);
                }
                "home" => self.move_cursor(self.visual_edge(row, false), select, cx),
                "end" => self.move_cursor(self.visual_edge(row, true), select, cx),
                "backspace" => self.visual_delete(true, cx),
                "delete" => self.visual_delete(false, cx),
                "enter" if key.modifiers.alt && self.cell_at(self.cursor).is_some() => {
                    if self.has_multi_cursor() {
                        self.insert_newline(cx);
                    } else if self.vim.accepts_text() {
                        self.table_break(cx);
                    }
                }
                "enter" if select => {
                    if self.has_multi_cursor() || !self.is_markdown() {
                        self.insert_newline(cx);
                    } else if !self.table_break(cx) {
                        self.insert_soft_break(cx);
                    }
                }
                "enter" => self.insert_newline(cx),
                "tab" => self.indent(select, cx),
                "escape"
                    if self.writing_enabled(WritingMode::Immersive)
                        && self.selection().is_empty()
                        && !self.has_multi_cursor()
                        && self.marked.is_none() =>
                {
                    self.toggle_writing(WritingMode::Immersive)
                }
                "escape" => self.deselect(cx),
                _ => return, // Printable text belongs to the OS input handler.
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn hit_test(&self, position: Point<Pixels>) -> Option<usize> {
        let row = self.hit_row(position)?;
        Some(self.buffer.rope().byte_to_char(row.index_at(position)))
    }

    pub(crate) fn hit_row(&self, position: Point<Pixels>) -> Option<&surface::PaintedRow> {
        if let Some(row) = self.painted.iter().find(|row| {
            row.language == Some(true)
                && (self.selection_drag.is_some() || row.bounds.contains(&position))
        }) {
            return Some(row);
        }
        // A clipped column still has layout bounds, but is not a target
        // when clicking in the document margin.
        let viewport = self.bounds.map(|bounds| self.table_viewport(bounds));
        let visible = |row: &surface::PaintedRow| {
            row.table.is_none()
                || viewport
                    .is_none_or(|v| row.bounds.right() > v.left() && row.bounds.left() < v.right())
        };
        let row = self
            .painted
            .iter()
            .find(|row| visible(row) && row.bounds.contains(&position))
            .or_else(|| {
                // A virtual leading gap belongs to the following row. As for
                // table margins, choose the nearest cell when outside its x range.
                self.painted
                    .iter()
                    .filter(|row| {
                        row.language.is_none()
                            && visible(row)
                            && position.y >= row.flow_top()
                            && position.y < row.bounds.bottom()
                    })
                    .min_by(|a, b| {
                        let distance = |row: &surface::PaintedRow| {
                            f32::from(
                                (row.bounds.left() - position.x)
                                    .max(position.x - row.bounds.right())
                                    .max(px(0.)),
                            )
                        };
                        distance(a).total_cmp(&distance(b))
                    })
            })
            .or_else(|| {
                if position.y < self.bounds?.top().max(self.painted.first()?.flow_top()) {
                    self.painted.iter().find(|row| visible(row))
                } else {
                    self.painted
                        .iter()
                        .rfind(|row| row.language.is_none() && visible(row))
                }
            })?;
        if row
            .diagram
            .as_ref()
            .is_some_and(|d| d.bounds.contains(&position))
        {
            return None;
        }
        Some(row)
    }
}

impl EntityInputHandler for Editor {
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        // GPUI uses this to enable the platform IME on Wayland and Windows.
        // Rejecting composition callbacks alone does not stop IME key interception.
        self.vim.accepts_text()
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.utf16_to_chars(range);
        *actual = Some(self.to_utf16(range.clone()));
        Some(self.buffer.rope().slice(range).to_string())
    }

    fn selected_text_range(
        &mut self,
        ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if !ignore_disabled_input && !self.vim.accepts_text() {
            return None;
        }
        // Platform IME queries also run in Normal mode and between key events.
        // A selected preview is a valid navigation target, not a hidden text
        // caret to relocate into the preceding paragraph.
        if !self.has_multi_cursor()
            && self.selection().is_empty()
            && self.marked.is_none()
            && !self.in_media_preview(self.cursor)
            && !matches!(
                self.vim.mode(),
                Some(vim::Mode::Insert | vim::Mode::Replace)
            )
        {
            self.cursor = self.rendered_caret(self.cursor);
            self.anchor = self.cursor;
        }
        Some(UTF16Selection {
            range: self.to_utf16(self.selection()),
            reversed: self.cursor < self.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|range| self.to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.unmark_cursor_input();
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_input(range, text, false, None, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_input(range, text, true, selection, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.utf16_to_chars(range);
        let byte = self.buffer.rope().char_to_byte(range.start);
        self.input_bounds(byte, bounds, window, cx)
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.hit_test(position)
            .map(|index| self.buffer.rope().char_to_utf16_cu(index))
    }
}

#[cfg(test)]
mod tests {
    use super::Editor;
    use gpui::{AppContext, EntityInputHandler, IntoElement, TestAppContext, point, px, size};

    #[gpui::test]
    fn typed_pairs_skip_delete_and_keep_paste_literal(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::empty(cx);
                editor.source_mode = source_mode;
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_input("(");
            visual.update(|_, cx| {
                assert_eq!(editor.read(cx).buffer.rope().to_string(), "()");
                assert_eq!(editor.read(cx).cursor, 1);
            });
            visual.simulate_input("[中文])");
            visual.update(|_, cx| {
                assert_eq!(editor.read(cx).buffer.rope().to_string(), "([中文])");
            });
            visual.simulate_input("{");
            visual.simulate_keystrokes("backspace");
            visual.update(|_, cx| {
                assert_eq!(editor.read(cx).buffer.rope().to_string(), "([中文])");
                editor.update(cx, |e, cx| e.insert_text("(", cx));
                assert_eq!(editor.read(cx).buffer.rope().to_string(), "([中文])(");
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn enter_indents_fenced_languages_in_both_modes(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            for (info, body, offset, expected) in [
                ("rust", "fn main() {}", 11, "fn main() {\n    \n}"),
                ("python", "if ok:", 6, "if ok:\n    "),
                ("json", "{}", 1, "{\n    \n}"),
                ("ts", "function f() {}", 14, "function f() {\n    \n}"),
                ("html", "<div></div>", 5, "<div>\n    \n</div>"),
                ("xml", "<root></root>", 6, "<root>\n    \n</root>"),
                ("yaml", "- key:", 6, "- key:\n      "),
                ("toml", "[section]", 9, "[section]\n"),
                ("make", "all: input.o", 12, "all: input.o\n\t"),
                ("ruby", "if ready", 8, "if ready\n    "),
                ("lua", "function f()", 12, "function f()\n    "),
                ("fish", "if true", 7, "if true\n    "),
                ("matlab", "if ready", 8, "if ready\n    "),
                ("diff", "+ {", 3, "+ {\n"),
                ("unknown", "  value", 7, "  value\n  "),
            ] {
                let source = format!("```{info}\n{body}\n```\n");
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.source_mode = source_mode;
                    editor.cursor = info.len() + 4 + offset;
                    editor.anchor = editor.cursor;
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_keystrokes("enter");
                visual.update(|window, cx| {
                    assert_eq!(
                        editor.read(cx).buffer.rope().to_string(),
                        format!("```{info}\n{expected}\n```\n")
                    );
                    window.remove_window();
                });
            }
        }
    }

    #[gpui::test]
    fn enter_uses_whole_fenced_body_and_preserves_quote_offsets(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            for (marked, insertion) in [
                ("```rust\n/*\n  {| \n*/\n```\n", "\n  "),
                (
                    "> ```python\r\n> text = \"\"\"\r\n> if ok:|\r\n> \"\"\"\r\n> ```\r\n",
                    "\r\n> ",
                ),
                ("> ```python\n> if ok:|\n>     pass\n> ```\n", "\n>     "),
                ("```cpp\nvoid f() {|\n}\n```\n", "\n    "),
            ] {
                let byte = marked.find('|').unwrap();
                let source = marked.replacen('|', "", 1);
                let mut expected = source.clone();
                expected.insert_str(byte, insertion);
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.source_mode = source_mode;
                    editor.cursor = source[..byte].chars().count();
                    editor.anchor = editor.cursor;
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_keystrokes("enter");
                visual.update(|window, cx| {
                    assert_eq!(editor.read(cx).buffer.rope().to_string(), expected);
                    window.remove_window();
                });
            }
        }
    }

    #[gpui::test]
    fn vim_modes_update_platform_ime_policy(cx: &mut TestAppContext) {
        use crate::vim::Mode;

        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, "text", cx);
            editor.vim.set_mode(Some(Mode::Normal));
            window.focus(&editor.focus, cx);
            editor
        });
        for (keys, mode, accepts_text) in [
            ("", Some(Mode::Normal), false),
            ("i", Some(Mode::Insert), true),
            ("escape", Some(Mode::Normal), false),
            ("v", Some(Mode::Visual), false),
            ("escape shift-v", Some(Mode::VisualLine), false),
            ("escape f6", None, true),
        ] {
            visual.simulate_keystrokes(keys);
            visual.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    assert_eq!(editor.vim.mode(), mode, "{keys}");
                    assert_eq!(editor.accepts_text_input(window, cx), accepts_text);
                    assert_eq!(
                        editor.selected_text_range(false, window, cx).is_some(),
                        accepts_text
                    );
                    assert!(editor.selected_text_range(true, window, cx).is_some());
                    if !accepts_text {
                        editor.replace_and_mark_text_in_range(None, "中", None, window, cx);
                        editor.replace_text_in_range(None, "中", window, cx);
                        assert!(editor.marked.is_none());
                        assert_eq!(editor.buffer.rope().to_string(), "text");
                    }
                });
            });
        }
    }

    #[gpui::test]
    fn vim_default_is_for_new_documents_but_tab_width_changes_live(cx: &mut TestAppContext) {
        use crate::vim::Mode;
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |value| {
                value.vim_mode = true;
                value.tab_size = 2;
            });
        });
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, "text", cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.update(|_, cx| assert_eq!(editor.read(cx).vim.mode(), Some(Mode::Normal)));
        visual.simulate_keystrokes("i tab");
        visual.update(|_, cx| {
            assert_eq!(editor.read(cx).buffer.rope().to_string(), "  text");
            settings::update(cx, |value| {
                value.vim_mode = false;
                value.tab_size = 8;
            });
            assert_eq!(editor.read(cx).vim.mode(), Some(Mode::Insert));
            let next = cx.new(Editor::empty);
            assert_eq!(next.read(cx).vim.mode(), None);
        });
        visual.simulate_keystrokes("tab");
        visual.update(|_, cx| {
            assert_eq!(editor.read(cx).buffer.rope().to_string(), "          text")
        });
        visual.simulate_keystrokes("ctrl-z");
        // Both Tabs belong to the same Vim insertion session, even though
        // the live tab-width setting changed between them.
        visual.update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), "text"));
        visual.simulate_keystrokes("escape v");
        visual.update(|_, cx| {
            let before = editor.read(cx).selection();
            settings::update(cx, |value| value.vim_mode = true);
            assert_eq!(editor.read(cx).vim.mode(), Some(Mode::Visual));
            assert_eq!(editor.read(cx).selection(), before);
        });
        visual.simulate_keystrokes("f6");
        visual.update(|window, cx| {
            assert_eq!(editor.read(cx).vim.mode(), None);
            assert!(settings::get(cx).vim_mode);
            let next = cx.new(Editor::empty);
            assert_eq!(next.read(cx).vim.mode(), Some(Mode::Normal));
            window.remove_window();
        });
    }

    #[gpui::test]
    fn configured_tab_width_preserves_source_code_and_table_navigation(cx: &mut TestAppContext) {
        cx.update(|cx| {
            theme::init(cx);
        });
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| settings::init_at(dir.path().join("settings.json"), cx));
        for source_mode in [false, true] {
            for (text, cursor, expected) in [
                ("text", 0, "   text"),
                ("```rust\nx\n```\n", 8, "```rust\n   x\n```\n"),
            ] {
                cx.update(|cx| {
                    settings::update(cx, |value| {
                        value.tab_size = 3;
                        value.source_mode = source_mode;
                    })
                });
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, text, cx);
                    editor.cursor = cursor;
                    editor.anchor = cursor;
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_keystrokes("tab");
                visual.update(|window, cx| {
                    assert_eq!(editor.read(cx).buffer.rope().to_string(), expected);
                    window.remove_window();
                });
            }
        }
        cx.update(|cx| settings::update(cx, |value| value.source_mode = false));
        let text = "| aa | bb |\n| --- | --- |\n| cc | dd |\n";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, text, cx);
            editor.cursor = 2;
            editor.anchor = 2;
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_keystrokes("tab");
        visual.update(|window, cx| {
            assert_eq!(editor.read(cx).buffer.rope().to_string(), text);
            assert!(editor.read(cx).cursor > 2);
            window.remove_window();
        });
    }

    #[gpui::test]
    fn ime_bounds_before_repaint_match_the_next_frame(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let prefix = format!("{}中文😀", "line\n".repeat(12));
        let text = format!("{prefix}{}", "\nmore".repeat(40));
        let long = "ni hao ".repeat(16);
        for source_mode in [false, true] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &text, cx);
                editor.source_mode = source_mode;
                editor.cursor = prefix.chars().count();
                editor.anchor = editor.cursor;
                window.focus(&editor.focus, cx);
                editor
            });
            editor.update(visual, |e, _| e.top = 6);
            visual.simulate_resize(size(px(480.), px(500.)));
            for preedit in ["n", "ni hao", long.as_str()] {
                let (start, caret) = visual.update(|window, cx| {
                    editor.update(cx, |e, cx| {
                        let bounds = e.bounds.unwrap();
                        let end = preedit.encode_utf16().count();
                        e.replace_and_mark_text_in_range(None, preedit, Some(end..end), window, cx);
                        // Native IMEs can ask for both rectangles before another paint.
                        let scroll = e.scroll_position();
                        let marked = e.marked_text_range(window, cx).unwrap();
                        let at = marked.end;
                        e.performance = Some(Default::default());
                        let start = e
                            .bounds_for_range(marked, bounds, window, cx)
                            .expect("marked text must have coordinates before repaint");
                        let passes = e.performance.as_ref().unwrap().measure_passes;
                        assert_eq!(passes, 1);
                        assert!(e.painted.is_empty(), "a partial layout is not a viewport");
                        let caret = e.bounds_for_range(at..at, bounds, window, cx).unwrap();
                        assert_eq!(e.performance.as_ref().unwrap().measure_passes, passes);
                        assert_eq!(e.scroll_position(), scroll);
                        (start.origin, caret.origin)
                    })
                });
                if preedit == long {
                    assert!(
                        caret.y > start.y,
                        "long preedit must wrap: source_mode={source_mode} {start:?} {caret:?}"
                    );
                }
                visual.run_until_parked();
                editor.read_with(visual, |e, _| {
                    assert!(e.performance.as_ref().unwrap().generation > 0);
                    let row = e
                        .painted
                        .iter()
                        .find(|row| row.contains(prefix.len()))
                        .unwrap();
                    assert_eq!(start, row.position(prefix.len()));
                    assert_eq!(caret, row.position(prefix.len() + preedit.len()));
                });
            }
        }
    }

    #[gpui::test]
    fn ime_replacing_multiple_rows_rebuilds_the_viewport(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let e = Editor::with_contents(None, "first\nsecond\nlast", cx);
            window.focus(&e.focus, cx);
            e
        });
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                let bounds = e.bounds.unwrap();
                e.replace_and_mark_text_in_range(Some(0..12), "ni", None, window, cx);
                let caret = e.bounds_for_range(2..2, bounds, window, cx).unwrap();
                assert_eq!(caret.origin, e.painted[0].position(2));
                assert!(e.painted.iter().any(|row| row.row == 1));
            })
        });
    }

    #[gpui::test]
    fn ime_bounds_follow_caret_after_reflow_and_scroll(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let text = format!("# 中文😀\n{}\n末尾", "中文😀 wrapped text ".repeat(100));
        for source_mode in [false, true] {
            let (editor, visual) = cx.add_window_view(|_, cx| {
                let mut editor = Editor::with_contents(None, &text, cx);
                editor.source_mode = source_mode;
                editor
            });
            visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
            for (position, width) in [(5, 1000.), (60, 600.), (text.chars().count(), 600.)] {
                visual.update(|_, cx| {
                    editor.update(cx, |editor, cx| editor.move_cursor(position, false, cx));
                });
                visual.draw(
                    point(px(30.), px(50.)),
                    size(px(width), px(400.)),
                    |_, _| editor.clone().into_any_element(),
                );
                visual.update(|window, cx| {
                    editor.update(cx, |editor, cx| {
                        let utf16 = editor.buffer.rope().char_to_utf16_cu(editor.cursor);
                        let bounds = editor
                            .bounds_for_range(utf16..utf16, editor.bounds.unwrap(), window, cx)
                            .expect("visible caret must supply IME coordinates");
                        let byte = editor.buffer.rope().char_to_byte(editor.cursor);
                        let row = editor
                            .painted
                            .iter()
                            .rev()
                            .find(|row| row.contains(byte))
                            .unwrap();
                        assert_eq!(bounds.origin, row.position(byte));
                        assert_eq!(bounds.size, size(px(2.), px(row.layout.line_height())));
                        assert!(editor.bounds.unwrap().contains(&bounds.origin));
                    });
                });
            }
        }
    }
}
