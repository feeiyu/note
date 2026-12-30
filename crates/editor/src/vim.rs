//! GPUI and Markdown adapter for the `vim` crate.
//! Vim owns key interpretation and source semantics; the editor owns display
//! mapping, clipboard access and the single editing/undo transaction path.
use super::*;
use ::vim::{Command, Key, Motion, Operator};
pub(super) use ::vim::{Mode, Vim};

gpui::actions!(vim, [NormalBefore]);

struct InsertExitBinding(String);
impl Global for InsertExitBinding {}

/// Use the same key-dispatch machinery as Zed: GPUI buffers a sequence prefix,
/// replays unmatched input, and flushes a text prefix after its one-second timeout.
pub(super) fn init_insert_exit(cx: &mut App) {
    if cx.has_global::<InsertExitBinding>() {
        return;
    }
    sync_insert_exit(cx);
    cx.observe_global::<settings::SettingsStore>(sync_insert_exit)
        .detach();
}

fn sync_insert_exit(cx: &mut App) {
    let keys = &settings::get(cx).vim_insert_exit;
    if cx
        .try_global::<InsertExitBinding>()
        .is_some_and(|installed| installed.0 == *keys)
    {
        return;
    }
    let keys = keys.clone();
    // Keep this mapping before the command registry, regardless of whether
    // Vim or the registry is rebuilt first. At the same context depth an
    // explicit command binding then consistently takes precedence.
    let exit_binding = (!keys.trim().is_empty()).then(|| {
        settings::shortcuts::load_binding(
            &keys,
            Box::new(NormalBefore),
            Some("Editor && VimInsert"),
            cx,
        )
    });
    cx.set_global(InsertExitBinding(keys));
    settings::shortcuts::replace_bindings(
        cx,
        |binding| binding.action().as_any().is::<NormalBefore>(),
        exit_binding,
        settings::shortcuts::BindingPlacement::BeforeExisting,
    );
}

impl Editor {
    pub fn vim_enabled(&self) -> bool {
        self.vim.mode().is_some()
    }

    pub(super) fn toggle_vim(&mut self, cx: &mut Context<Self>) {
        let mode = (!self.vim_enabled()).then_some(Mode::Normal);
        self.execute_vim_command(Command::SetMode(mode), cx);
    }

    pub(super) fn exit_vim_selection(&mut self, cx: &mut Context<Self>) {
        self.execute_vim_command(Command::Escape, cx);
    }

    pub(super) fn vim_pending_input(&self, window: &Window) -> Option<String> {
        if !self.insert_exit_enabled(window) {
            return None;
        }
        let text: String = window
            .pending_input_keystrokes()?
            .iter()
            .filter_map(|key| key.key_char.as_deref())
            .flat_map(str::chars)
            .filter(|ch| !ch.is_control())
            .collect();
        (!text.is_empty()).then_some(text)
    }

    fn insert_exit_enabled(&self, window: &Window) -> bool {
        self.vim.mode() == Some(Mode::Insert)
            && self.focus.is_focused(window)
            && self.marked.is_none()
            && !self.loading
            && self.context_menu.is_none()
            && self.mermaid_inspector.is_none()
            && !self.table_interaction.has_selection()
    }

    pub(super) fn key_context(&self, window: &Window) -> KeyContext {
        let mut context = KeyContext::default();
        context.add("Editor");
        if self.focus.is_focused(window) {
            context.add("DocumentFocus");
            if self.context_menu.is_some() {
                context.add(ui::menu::CONTEXT);
                context.add(ui::menu::SUBMENU_CONTEXT);
            }
        }
        if self.standalone_document_focused(window) {
            if !self.vim.accepts_text() && self.context_menu.is_none() && self.marked.is_none() {
                context.add("VimControl");
            }
            context.add(ui::content_zoom::CONTEXT);
        }
        if self.search.open {
            context.add("SearchOpen");
        }
        if self.insert_exit_enabled(window) {
            context.add("VimInsert");
        }
        context
    }

    pub(super) fn normal_before(
        &mut self,
        _: &NormalBefore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.insert_exit_enabled(window) {
            cx.propagate();
            return;
        }
        self.execute_vim_command(Command::Escape, cx);
    }

    pub(super) fn vim_mode(&mut self, mode: Option<Mode>, cx: &mut Context<Self>) {
        self.transition_vim_mode(mode, false, cx);
    }

    pub(super) fn vim_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        if !self.vim.accepts_text()
            && key.key == "q"
            && key.modifiers.control
            && key.modifiers.number_of_modifiers() == 1
        {
            let target = if self.vim.mode() == Some(Mode::VisualBlock) {
                Mode::Normal
            } else {
                Mode::VisualBlock
            };
            self.execute_vim_command(Command::SetMode(Some(target)), cx);
            return true;
        }
        if key.key == "tab"
            && key.modifiers.number_of_modifiers() == 0
            && self.vim.mode() == Some(Mode::VisualBlock)
            && self.toggle_cell_block(cx)
        {
            return true;
        }
        if self.cell_block().is_some()
            && key.modifiers.number_of_modifiers() == 0
            && matches!(key.key.as_str(), "m" | "s")
        {
            self.vim.set_mode(Some(Mode::VisualBlock)); // Clear any count or prefix.
            if let Some(action) = self.cell_span_action()
                && matches!(
                    (key.key.as_str(), action),
                    ("m", language::TableAction::Merge(_)) | ("s", language::TableAction::Split)
                )
            {
                self.table_action(action, cx);
            }
            return true;
        }
        if matches!(self.vim.mode(), Some(Mode::Normal | Mode::Visual))
            && key.key == "tab"
            && !key.modifiers.control
            && !key.modifiers.platform
            && !key.modifiers.alt
            && self.vim_table_tab(!key.modifiers.shift, cx)
        {
            return true;
        }
        if matches!(self.vim.mode(), Some(Mode::Insert | Mode::Replace))
            && matches!(
                key.key.as_str(),
                "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown"
            )
        {
            self.finish_vim_change();
        }
        if self.vim.mode() == Some(Mode::Normal)
            && key.modifiers.control
            && !key.modifiers.alt
            && !key.modifiers.platform
            && key.key == "r"
        {
            self.execute_vim_command(
                Command::Undo {
                    redo: true,
                    count: 1,
                },
                cx,
            );
            return true;
        }
        if self.vim.mode() == Some(Mode::Replace)
            && key.key == "backspace"
            && !key.modifiers.control
            && !key.modifiers.platform
            && !key.modifiers.alt
        {
            self.restore_vim_replace(cx);
            return true;
        }
        let command = self.vim.key(Key {
            key: &key.key,
            shift: key.modifiers.shift,
            // Page geometry belongs to the host. Treat it like a host shortcut
            // so Normal/Visual mode passes it through and cancels pending keys.
            shortcut: key.modifiers.control
                || key.modifiers.platform
                || key.modifiers.alt
                || matches!(key.key.as_str(), "pageup" | "pagedown"),
        });
        if command == Command::PassThrough {
            return false;
        }
        if self.cell_block().is_some() {
            // Reuse Vim's count and motion parser, but never apply a text
            // operator to a rectangle of cells or their Markdown separators.
            match command {
                Command::Move { .. } | Command::SwapEnds => self.move_cell_block(command, cx),
                Command::Operate(Operator::Yank) => {
                    if self.copy_table(cx) {
                        self.vim_mode(Some(Mode::Normal), cx);
                    }
                }
                Command::Escape | Command::SetMode(_) => self.execute_vim_command(command, cx),
                _ => {}
            }
            return true;
        }
        if self.vim.mode() == Some(Mode::Normal)
            && let Command::Move {
                motion: motion @ (Motion::Up | Motion::Down),
                count,
            } = command
        {
            if self.code_language.is_some() {
                self.leave_code_language(motion, count, cx);
                return true;
            }
            if count == 1 && self.code_block_vertical(motion == Motion::Down, window, cx) {
                return true;
            }
        }
        self.execute_vim_command(command, cx);
        if matches!(
            command,
            Command::Search {
                kind: ::vim::SearchKind::Prompt,
                ..
            }
        ) {
            self.focus_vim_search(window, cx);
        }
        true
    }

    pub(super) fn execute_vim_command(&mut self, command: Command, cx: &mut Context<Self>) {
        self.finish_lines(cx);
        match command {
            Command::SelectOccurrences { action, count } => {
                let default =
                    if matches!(action, ::vim::Occurrences::Add { .. }) && !self.vim.is_visual() {
                        2
                    } else {
                        1
                    };
                self.select_occurrences(count.unwrap_or(default), action, cx);
                return;
            }
            Command::InsertOnSelectedLines(edge) => {
                self.insert_on_selected_lines(edge, cx);
                return;
            }
            _ => {}
        }
        let changes = matches!(
            command,
            Command::Insert(_)
                | Command::Operate(Operator::Delete | Operator::Change)
                | Command::Edit { .. }
        );
        let changes = changes
            && !matches!(
                command,
                Command::Edit {
                    action: ::vim::EditAction::Operator {
                        operator: Operator::Yank,
                        ..
                    } | ::vim::EditAction::Search {
                        operator: Operator::Yank,
                        ..
                    },
                    ..
                }
            );
        if changes {
            self.begin_vim_change(command);
        }
        let block = self.visual_block().is_some();
        match command {
            Command::PassThrough | Command::Consumed => {}
            Command::SelectOccurrences { .. } | Command::InsertOnSelectedLines(_) => {
                unreachable!()
            }
            Command::SetMode(mode) => {
                self.finish_vim_change();
                self.vim_mode(mode, cx);
            }
            Command::Escape => {
                if self.vim.mode() == Some(Mode::Normal) {
                    self.clear_multi_cursor();
                }
                self.finish_vim_change();
                self.transition_vim_mode(Some(Mode::Normal), true, cx);
            }
            Command::Move { motion, count } => {
                let old = self.cursor;
                let scroll = self.recovery_scroll();
                self.move_vim_cursors(motion, count, cx);
                let jump = matches!(
                    motion,
                    Motion::Line(_)
                        | Motion::Matching
                        | Motion::Percentage(_)
                        | Motion::Paragraph { .. }
                        | Motion::Sentence { .. }
                );
                self.record_navigation(old, scroll, jump, cx);
            }
            Command::SwapEnds => self.swap_vim_selection_ends(cx),
            Command::Operate(operator) => {
                let linewise = self.vim.mode() == Some(Mode::VisualLine);
                let targets = self.cursor_ranges().map(|r| Some((r, linewise))).collect();
                self.operate_vim_cursors(operator, targets, cx);
            }
            Command::Insert(position) => {
                if position == ::vim::InsertPosition::Cursor
                    && self.vim.mode() == Some(Mode::Normal)
                {
                    self.edit_preview_at_caret(settings::PreviewEditTrigger::VimI, cx);
                }
                self.insert_at_cursors(position, cx);
            }
            Command::Edit { action, count } => self.edit_vim_cursors(action, count, cx),
            Command::SelectObject {
                object,
                around,
                count,
            } => self.select_vim_objects(object, around, count, cx),
            Command::Undo { redo, count } => {
                self.finish_vim_change();
                for _ in 0..count {
                    if !self.history_step(redo, true, cx) {
                        break;
                    }
                }
            }
            Command::Repeat { count } => self.vim_repeat(count, cx),
            Command::Search {
                kind,
                backward,
                count,
                operator,
            } => {
                self.vim_search(kind, backward, count, operator, cx);
            }
        }
        if block && self.vim.mode() == Some(Mode::Normal) && self.has_multi_cursor() {
            // The row selections were one rectangle, not independent Normal carets.
            let first = self.cursor_endpoints().min_by_key(|e| e.head).unwrap();
            self.install_cursor_endpoints(vec![first]);
            self.reveal_cursor();
        }
        if self.pending_lines.is_none()
            && changes
            && !matches!(self.vim.mode(), Some(Mode::Insert | Mode::Replace))
        {
            self.finish_vim_change();
        }
        self.compact_history(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, Mode};
    use gpui::{point, px, size};

    #[gpui::test]
    fn visual_block_stops_on_empty_rows_but_not_rendered_gaps(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let (editor, visual) =
                crate::basic_shortcut_tests::focused_editor(cx, "ab\n\n\ncd", |e| {
                    e.source_mode = source_mode;
                    e.vim.set_mode(Some(Mode::Normal));
                    crate::selection::wait_for_selection_index(e);
                });
            visual.simulate_resize(size(px(900.), px(500.)));
            let rows: Vec<usize> =
                editor.read_with(visual, |e, _| e.painted.iter().map(|r| r.row).collect());
            assert_eq!(
                rows,
                if source_mode {
                    vec![0, 1, 2, 3]
                } else {
                    vec![0, 1, 3]
                }
            );
            visual.simulate_keystrokes("l ctrl-q");
            for (key, row) in rows
                .iter()
                .skip(1)
                .map(|&r| ("j", r))
                .chain(rows.iter().rev().skip(1).map(|&r| ("k", r)))
            {
                visual.simulate_keystrokes(key);
                visual.update(|window, cx| {
                    let e = editor.read(cx);
                    assert_eq!(e.buffer.rope().char_to_line(e.cursor), row);
                    let bounds = e.painted.iter().find(|r| r.row == row).unwrap().bounds;
                    let caret = e.cursor_targets.focused(window).unwrap();
                    assert!(bounds.contains(&caret.position.unwrap()));
                });
            }
            visual.simulate_keystrokes("3 j y");
            editor.read_with(visual, |_, cx| {
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().unwrap(),
                    if source_mode { "b\n\n\nd" } else { "b\n\nd" }
                );
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn visual_block_edits_only_selected_columns(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "abcd\r\nx\r\n\r\nα👩‍💻e\u{301}z";
        for source_mode in [true, false] {
            let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
                e.source_mode = source_mode;
                e.vim.set_mode(Some(Mode::Normal));
            });
            visual.simulate_keystrokes("l ctrl-q l 3 j");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.vim.mode(), Some(Mode::VisualBlock));
                assert!(e.status_summary().contains("VISUAL BLOCK"));
                let mut slices: Vec<_> = e.cursor_ranges().collect();
                slices.sort_by_key(|r| r.start);
                assert_eq!(
                    slices
                        .iter()
                        .map(|r| e.buffer.rope().slice(r.clone()).to_string())
                        .collect::<Vec<_>>(),
                    if source_mode {
                        vec!["bc", "", "", "👩‍💻e\u{301}"]
                    } else {
                        vec!["bc", "", "👩‍💻e\u{301}"]
                    }
                );
            });
            visual.simulate_keystrokes("o d");
            editor.read_with(visual, |e, cx| {
                assert_eq!(e.buffer.rope().to_string(), "ad\r\nx\r\n\r\nαz");
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().unwrap(),
                    if source_mode {
                        "bc\n\n\n👩‍💻e\u{301}"
                    } else {
                        "bc\n\n👩‍💻e\u{301}"
                    }
                );
                assert_eq!(e.vim.mode(), Some(Mode::Normal));
                assert!(!e.has_multi_cursor());
            });
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source);
                assert!(!e.has_multi_cursor());
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn visual_block_tracks_table_column_and_cell_offset(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "|姓名 | 年龄 | 城市 |\n|------|------|------|\n| Alice | 28 | Beijing |\n| Bob | 6 | Shanghai |\n| Carol | 25 | Shenzhen |";
        for source_mode in [false, true] {
            let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
                e.source_mode = source_mode;
                e.vim.set_mode(Some(Mode::Normal));
                e.cursor = source[..source.find("Beijing").unwrap()].chars().count();
                e.anchor = e.cursor;
                crate::selection::wait_for_selection_index(e);
            });
            visual.simulate_keystrokes("ctrl-q j j");
            editor.read_with(visual, |e, _| {
                let mut ranges: Vec<_> = e.cursor_ranges().collect();
                ranges.sort_by_key(|r| r.start);
                assert_eq!(
                    ranges
                        .into_iter()
                        .map(|r| e.buffer.rope().slice(r).to_string())
                        .collect::<Vec<_>>(),
                    ["B", "S", "S"]
                );
            });
            visual.simulate_keystrokes("l o l y");
            editor.read_with(visual, |_, cx| {
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "e\nh\nh");
            });
            visual.simulate_keystrokes("ctrl-q 2 down right d");
            editor.read_with(visual, |e, _| {
                assert_eq!(
                    e.buffer.rope().to_string(),
                    source
                        .replace("Beijing", "Bjing")
                        .replace("Shanghai", "Snghai")
                        .replace("Shenzhen", "Snzhen")
                );
            });
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn visual_block_word_motions_stay_in_the_table_column(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "|姓名 | 年龄 | 城市 |\n|------|------|------|\n| Alice | 28 | Beijing |\n| Bob | 6 | Shanghai |\n| Carol | 25 | Shenzhen |\n";
        for source_mode in [false, true] {
            for (cities, keys, expected) in [
                ("Shenzhen", "ctrl-q j j w", "Beijing\nShanghai\nShenzhen"),
                // An internal word boundary still takes precedence over the cell edge.
                ("New York", "ctrl-q 2 j w", "Beiji\nShang\nNew Y"),
                ("New York", "ctrl-q 2 j 2 w b", "Beiji\nShang\nNew Y"),
            ] {
                let source = source.replace("Shenzhen", cities);
                let (editor, visual) =
                    crate::basic_shortcut_tests::focused_editor(cx, &source, |e| {
                        e.source_mode = source_mode;
                        e.vim.set_mode(Some(Mode::Normal));
                        e.cursor = source[..source.find("Beijing").unwrap()].chars().count();
                        e.anchor = e.cursor;
                        crate::selection::wait_for_selection_index(e);
                    });
                visual.simulate_keystrokes(keys);
                visual.simulate_keystrokes("y");
                editor.read_with(visual, |e, cx| {
                    assert_eq!(
                        cx.read_from_clipboard().unwrap().text().as_deref(),
                        Some(expected),
                        "{keys} source_mode={source_mode}"
                    );
                    assert_eq!(e.buffer.rope().to_string(), source);
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn visual_block_keeps_row_origins_across_table_edges(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let table = "|姓名 | 年龄 | 城市 |\n|------|------|------|\n| Alice | 28 | Beijing |\n| Bob | 6 | Shanghai |\n| Carol | 25 | Shenzhen |";
        for suffix in ["\n", "\n\n- After the table", ""] {
            let source = format!("Before the table\n\n{table}{suffix}");
            let at = |s: &str| source[..source.find(s).unwrap()].chars().count();
            for source_mode in [false, true] {
                let (editor, visual) =
                    crate::basic_shortcut_tests::focused_editor(cx, &source, |e| {
                        e.source_mode = source_mode;
                        e.vim.set_mode(Some(Mode::Normal));
                        e.cursor = at("Beijing");
                        e.anchor = e.cursor;
                        crate::selection::wait_for_selection_index(e);
                    });
                let mut extended = vec!["Beijing", "Shanghai", "Shenzhen"];
                let head = match suffix {
                    "" => at("Shenzhen") + 7,
                    "\n" => {
                        extended.push("");
                        source.chars().count()
                    }
                    _ if source_mode => {
                        extended.push("");
                        at("- After") - 1
                    }
                    _ => {
                        extended.push("After th");
                        at("After") + 7
                    }
                };
                let mut reversed = vec!["Before t"];
                if source_mode {
                    reversed.push("");
                }
                reversed.push("城市");
                reversed.extend(&extended);
                for (keys, head, expected) in [
                    ("ctrl-q j j w j", head, extended),
                    ("o 9 9 up 0", at("Before"), reversed),
                ] {
                    visual.simulate_keystrokes(keys);
                    visual.draw(point(px(0.), px(0.)), size(px(900.), px(500.)), |_, _| {
                        editor.clone().into_any_element()
                    });
                    visual.update(|window, cx| {
                        let e = editor.read(cx);
                        let rope = e.buffer.rope();
                        let mut ranges = e.cursor_ranges().collect::<Vec<_>>();
                        ranges.sort_by_key(|r| r.start);
                        assert_eq!(
                            ranges
                                .into_iter()
                                .map(|r| rope.slice(r).to_string())
                                .collect::<Vec<_>>(),
                            expected,
                            "{keys} suffix={suffix:?}"
                        );
                        assert_eq!(e.cursor, head);
                        let target = e.cursor_targets.focused(window).unwrap();
                        assert!(target.block_content.is_some());
                        let row = e
                            .painted
                            .iter()
                            .find(|r| r.contains(rope.char_to_byte(head)))
                            .unwrap();
                        assert!(row.bounds.contains(&target.position.unwrap()));
                    });
                }
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn visual_block_remembers_two_tables_and_rendered_list_bodies(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "| Key | City |\n|---|---|\n| a | 北京 |\n\n- **项目**\n\n1. [清单](url)\n\n| Name | Price |\n|---|---|\n| Fruit | 12 |\n\nEnd";
        let at = |s: &str| source[..source.find(s).unwrap()].chars().count();
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
            e.vim.set_mode(Some(Mode::Normal));
            e.cursor = at("北京");
            e.anchor = e.cursor;
            crate::selection::wait_for_selection_index(e);
        });
        visual.simulate_keystrokes("ctrl-q");
        for (key, word) in [
            ("j", "项目"),
            ("j", "清单"),
            ("j", "Name"),
            ("j", "Fruit"),
            ("j", "End"),
            ("k", "Fruit"),
            ("k", "Name"),
            ("k", "清单"),
            ("k", "项目"),
            ("k", "北京"),
        ] {
            visual.simulate_keystrokes(key);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.cursor, at(word), "{key} to {word}")
            });
        }
        visual.simulate_keystrokes("5 j d");
        editor.read_with(visual, |e, _| {
            assert_eq!(
                e.buffer.rope().to_string(),
                source
                    .replace("北京", "京")
                    .replace("项目", "目")
                    .replace("清单", "单")
                    .replace("Name", "ame")
                    .replace("Fruit", "ruit")
                    .replace("End", "nd")
            );
        });
        visual.simulate_keystrokes("u");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), source)
        });
    }

    #[gpui::test]
    fn visual_block_skips_table_separator_and_missing_cells(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "| title | 香港岛 |\r\n|---|---|\r\n| Alice | 上海市 |\r\n| B | x |\r\n| no city |\r\n| C | 深圳市 |";
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
            e.vim.set_mode(Some(Mode::Normal));
            e.cursor = source[..source.find('市').unwrap()].chars().count();
            e.anchor = e.cursor;
            crate::selection::wait_for_selection_index(e);
        });
        // The active end on the short cell is an empty range before its
        // padding. A must insert there, not one grapheme past it.
        visual.simulate_keystrokes("ctrl-q j shift-a Q escape");
        editor.read_with(visual, |e, _| {
            assert_eq!(
                e.buffer.rope().to_string(),
                source.replace("上海市", "上海市Q").replace("x |", "xQ |")
            );
        });
        visual.simulate_keystrokes("u escape");
        editor.update(visual, |e, _| {
            e.cursor = source[..source.find('市').unwrap()].chars().count();
            e.anchor = e.cursor;
        });
        visual.simulate_keystrokes("ctrl-q k o 2 j x");
        editor.read_with(visual, |e, _| {
            assert_eq!(
                e.buffer.rope().to_string(),
                source.replace(['岛', '市'], "")
            );
        });
    }

    #[gpui::test]
    fn visual_block_shortcut_is_scoped_to_vim_command_modes(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for mode in [
            None,
            Some(Mode::Insert),
            Some(Mode::Replace),
            Some(Mode::Normal),
        ] {
            let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, "abc", |e| {
                e.vim.set_mode(mode);
            });
            let keys = if mode == Some(Mode::Normal) {
                "alt-q ctrl-shift-q"
            } else {
                "ctrl-q"
            };
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.vim.mode(), mode);
                assert_eq!(e.buffer.rope().to_string(), "abc");
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn visual_block_switches_kinds_and_edits_parallel_rows(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for (keys, expected) in [
            ("l ctrl-q j l shift-i X escape", "aXbcd\neXfgh\nijkl"),
            ("l ctrl-q j l shift-a X escape", "abcXd\nefgXh\nijkl"),
            ("l ctrl-q j l c X escape", "aXd\neXh\nijkl"),
            ("l v j ctrl-q l o v d", "ah\nijkl"),
            ("l ctrl-q j ctrl-q x", "abcd\negh\nijkl"),
            ("l ctrl-q j escape x", "abcd\negh\nijkl"),
            ("l ctrl-q j l y shift-g shift-p", "abcd\nefgh\nbcijkl\nfg"),
            (
                "l ctrl-q down right y shift-g $ p",
                "abcd\nefgh\nijklbc\n    fg",
            ),
            ("l ctrl-q j l d .", "a\ne\nijkl"),
        ] {
            let source = "abcd\nefgh\nijkl";
            let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
                e.source_mode = true;
                e.vim.set_mode(Some(Mode::Normal));
            });
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), expected, "{keys}")
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn code_visual_indent_uses_tabs_counts_and_undo(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| s.code_indent_style = settings::CodeIndentStyle::Tab);
        });
        let source = "> ```rust\n> α\n> β\n> ```\n";
        for source_mode in [false, true] {
            let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
                e.source_mode = source_mode;
                e.cursor = source.find('α').unwrap();
                e.anchor = e.cursor;
                e.vim.set_mode(Some(Mode::Normal));
            });
            visual.simulate_keystrokes("v j 2 >");
            editor.read_with(visual, |e, _| {
                assert_eq!(
                    e.buffer.rope().to_string(),
                    "> ```rust\n> \t\tα\n> \t\tβ\n> ```\n"
                );
            });
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.simulate_keystrokes("ctrl-r v j 2 <");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn visual_indent_keys_undo_redo_and_linewise_repeat(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |value| value.tab_size = 2);
        });
        let source = "α\nlonger β\nx\nlast";
        let indented = "    α\n    longer β\nx\nlast";
        for source_mode in [false, true] {
            for select in ["v j", "shift-v j", "j v k", "j shift-v k"] {
                let (editor, visual) =
                    crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
                        e.source_mode = source_mode;
                        e.vim.set_mode(Some(Mode::Normal));
                    });
                visual.update(|_, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string("keep".into()));
                });
                visual.simulate_keystrokes(&format!("{select} 2 >"));
                editor.read_with(visual, |e, cx| {
                    assert_eq!(e.buffer.rope().to_string(), indented);
                    assert_eq!(e.vim.mode(), Some(Mode::Normal));
                    assert_eq!((e.cursor, e.anchor), (4, 4));
                    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "keep");
                });
                visual.simulate_keystrokes("u");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), source)
                });
                visual.simulate_keystrokes("ctrl-r");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), indented);
                });
                // Repeat the selected line count, not the original character count,
                // and let a count on dot override the indentation depth.
                visual.simulate_keystrokes("3 shift-g 3 .");
                editor.read_with(visual, |e, _| {
                    assert_eq!(
                        e.buffer.rope().to_string(),
                        "    α\n    longer β\n      x\n      last"
                    );
                });
                visual.simulate_keystrokes("u g g v j 2 <");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), source);
                    assert_eq!(e.vim.mode(), Some(Mode::Normal));
                    assert_eq!((e.cursor, e.anchor), (0, 0));
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn visual_indent_noop_preserves_last_change(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, "a\nb", |e| {
            e.source_mode = true;
            e.vim.set_mode(Some(Mode::Normal));
        });
        visual.simulate_keystrokes("v > j v < .");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), "    a\n    b");
            assert_eq!(e.vim.mode(), Some(Mode::Normal));
        });
        visual.simulate_keystrokes("u u");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), "a\nb")
        });
    }

    fn assert_input(editor: &Editor, text: &str, mode: Mode, pending: Option<&str>) {
        assert_eq!(editor.buffer.rope().to_string(), text);
        assert_eq!(editor.vim.mode(), Some(mode));
        let displayed: Vec<_> = editor
            .painted
            .iter()
            .filter_map(|row| row.layout.pending_input_text())
            .collect();
        assert_eq!(
            displayed,
            pending.into_iter().map(str::to_owned).collect::<Vec<_>>()
        );
    }

    #[gpui::test]
    fn insert_exit_sequence_preserves_graphemes_undo_and_dot(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, "", |e| {
                e.source_mode = source_mode;
                e.vim.set_mode(Some(Mode::Normal));
            });
            visual.simulate_keystrokes("i");
            visual.simulate_input("a👩‍💻");
            visual.simulate_keystrokes("j");
            editor.read_with(visual, |e, _| {
                assert_input(e, "a👩‍💻", Mode::Insert, Some("j"));
            });
            visual.simulate_keystrokes("k");
            editor.read_with(visual, |e, _| {
                assert_input(e, "a👩‍💻", Mode::Normal, None);
                assert_eq!(e.cursor, 1);
                assert_eq!(e.anchor, e.cursor);
            });
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |e, _| assert_eq!(e.buffer.rope().to_string(), ""));
            visual.simulate_keystrokes(".");
            editor.read_with(visual, |e, _| {
                assert_input(e, "a👩‍💻", Mode::Normal, None);
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn insert_exit_prefix_is_visible_in_prose_code_tables_and_empty_lines(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            for (text, cursor) in [
                ("", 0),
                ("abc", 1),
                ("# Heading", 3),
                ("```rust\nabc\n```", 9),
                ("| A | B |\n| --- | --- |\n| abc | def |\n", 26),
            ] {
                let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, text, |e| {
                    e.source_mode = source_mode;
                    e.vim.set_mode(Some(Mode::Normal));
                    e.cursor = cursor;
                    e.anchor = cursor;
                });
                visual.simulate_keystrokes("i j");
                editor.read_with(visual, |e, _| {
                    assert_input(e, text, Mode::Insert, Some("j"));
                    assert!(!e.is_dirty());
                });
                visual.simulate_keystrokes("k");
                editor.read_with(visual, |e, _| {
                    assert_input(e, text, Mode::Normal, None);
                    assert!(!e.is_dirty());
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn insert_exit_prefix_is_visible_in_code_language_field(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for text in ["```\nbody\n```", "```rust\nbody\n```"] {
            let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, text, |e| {
                e.vim.set_mode(Some(Mode::Normal));
            });
            visual.update(|window, cx| {
                editor.update(cx, |e, cx| {
                    e.open_code_language(0, window, cx);
                })
            });
            visual.simulate_keystrokes("i j");
            editor.read_with(visual, |e, _| {
                assert!(e.painted.iter().any(|row| row.language.is_some()
                    && row.layout.pending_input_text().as_deref() == Some("j")));
                assert_eq!(e.buffer.rope().to_string(), text);
            });
            visual.simulate_keystrokes("k");
            editor.read_with(visual, |e, _| {
                assert_input(e, text, Mode::Normal, None);
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn insert_exit_three_key_preview_commits_once_or_cancels_on_focus_change(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |value| value.vim_insert_exit = "j k l".into());
        });
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, "", |e| {
            e.vim.set_mode(Some(Mode::Insert));
        });
        for (keys, pending) in [("j", "j"), ("k", "jk")] {
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |e, _| {
                assert_input(e, "", Mode::Insert, Some(pending));
            });
        }
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            assert_input(e, "jk", Mode::Insert, None);
            assert_eq!(e.cursor, 2);
        });
        visual.simulate_keystrokes("j");
        visual.update(|window, cx| window.blur(cx));
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            assert_input(e, "jk", Mode::Insert, None);
        });
        visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
        visual.simulate_keystrokes("j k l u");
        editor.read_with(visual, |e, _| assert_eq!(e.buffer.rope().to_string(), ""));
    }

    #[gpui::test]
    fn insert_exit_replays_mismatch_repeated_prefix_timeout_and_escape(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, "", |e| {
                e.source_mode = source_mode;
                e.vim.set_mode(Some(Mode::Insert));
            });
            visual.simulate_keystrokes("j x j j k");
            editor.read_with(visual, |e, _| {
                assert_input(e, "jxj", Mode::Normal, None);
            });
            visual.simulate_keystrokes("a j");
            visual.update(|window, _| assert!(window.has_pending_keystrokes()));
            visual
                .executor()
                .advance_clock(std::time::Duration::from_secs(1));
            visual.run_until_parked();
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), "jxjj")
            });
            visual.simulate_keystrokes("k");
            editor.read_with(visual, |e, _| {
                assert_input(e, "jxjjk", Mode::Insert, None);
            });
            visual.simulate_keystrokes("j escape");
            editor.read_with(visual, |e, _| {
                assert_input(e, "jxjjkj", Mode::Normal, None);
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn insert_exit_reconfigures_live_without_leaking_bindings(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            cx.bind_keys([gpui::KeyBinding::new("ctrl-q", gpui::NoAction, None)]);
        });
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, "", |e| {
            e.vim.set_mode(Some(Mode::Insert));
        });
        for (keys, input, expected) in [
            ("j j", "j k j j", "jk"),
            ("k j", "j j k j", "jj"),
            ("ctrl-[", "j k ctrl-[", "jk"),
            ("j k l", "j k l", ""),
            ("", "j k j j k j", "jkjjkj"),
        ] {
            visual.update(|_, cx| {
                settings::update(cx, |value| value.vim_insert_exit = keys.into());
                editor.update(cx, |e, cx| {
                    e.buffer = text::Buffer::new(text::Rope::new()).into();
                    e.cursor = 0;
                    e.anchor = 0;
                    e.vim_mode(Some(Mode::Insert), cx);
                });
            });
            visual.simulate_keystrokes(input);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), expected, "{keys}");
                assert_eq!(
                    e.vim.mode(),
                    Some(if keys.is_empty() {
                        Mode::Insert
                    } else {
                        Mode::Normal
                    }),
                    "{keys}"
                );
            });
            visual.update(|_, cx| {
                let keymap = cx.key_bindings();
                let keymap = keymap.borrow();
                let vim_bindings: Vec<_> = keymap
                    .bindings()
                    .enumerate()
                    .filter_map(|(index, binding)| {
                        binding
                            .action()
                            .as_any()
                            .is::<super::NormalBefore>()
                            .then_some(index)
                    })
                    .collect();
                // The Vim exit binding stays before all existing bindings after a refresh.
                let expected: &[usize] = if keys.is_empty() { &[] } else { &[0] };
                assert_eq!(vim_bindings.as_slice(), expected);
                assert!(
                    keymap
                        .bindings()
                        .any(|binding| { binding.action().as_any().is::<gpui::NoAction>() })
                );
            });
        }
    }

    #[gpui::test]
    fn insert_exit_is_scoped_to_document_insert_not_search_paste_or_composition(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::EntityInputHandler;
        cx.update(theme::init);
        for mode in [None, Some(Mode::Replace), Some(Mode::Insert)] {
            let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, "", |e| {
                e.vim.set_mode(mode);
            });
            if mode == Some(Mode::Insert) {
                // Pasted/IME-committed text is not a sequence of keystrokes.
                visual.update(|_, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string("jk".into()));
                });
                visual.simulate_keystrokes("ctrl-v");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), "jk");
                    assert_eq!(e.vim.mode(), mode);
                });
                visual.update(|window, cx| {
                    editor.update(cx, |e, cx| {
                        e.replace_and_mark_text_in_range(None, "j", None, window, cx);
                    });
                });
                visual.simulate_keystrokes("j k");
                editor.read_with(visual, |e, _| assert_eq!(e.vim.mode(), mode));
                visual.update(|window, cx| {
                    editor.update(cx, |e, cx| {
                        e.replace_text_in_range(None, "中", window, cx);
                    });
                });
                visual.simulate_keystrokes("ctrl-f j k");
                visual.update(|window, cx| {
                    assert!(!window.has_pending_keystrokes());
                    assert_eq!(editor.read(cx).vim.mode(), mode);
                    assert!(!editor.read(cx).focus.is_focused(window));
                });
            } else {
                visual.simulate_keystrokes("j k");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), "jk");
                    assert_eq!(e.vim.mode(), mode);
                });
            }
            visual.update(|window, _| window.remove_window());
        }
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, "a\nb\nc", |e| {
            e.vim.set_mode(Some(Mode::Normal));
        });
        visual.simulate_keystrokes("j");
        editor.read_with(visual, |e, _| assert_eq!(e.cursor, 2));
        visual.simulate_keystrokes("k");
        editor.read_with(visual, |e, _| assert_eq!(e.cursor, 0));
    }

    #[gpui::test]
    fn paragraph_selection_preserves_reading_position(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for source_mode in [false, true] {
            let table = format!(
                "| 阶段 | node0 | node1 | node0 − node1 |\n| --- | ---: | ---: | ---: |\n{}",
                "| 补充写入 | **192** | **208** | **-16** |\n".repeat(80)
            );
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut e = Editor::with_contents(None, &table, cx);
                e.source_mode = source_mode;
                e.vim.set_mode(Some(Mode::Normal));
                e.cursor = e.buffer.rope().line_to_char(10) + 2;
                e.anchor = e.cursor;
                e.top = 8;
                e.top_offset = 7.;
                e.caret_reveal = None;
                window.focus(&e.focus, cx);
                e
            });
            visual.draw(point(px(0.), px(0.)), size(px(650.), px(400.)), |_, _| {
                editor.clone().into_any_element()
            });
            let before = visual.update(|_, cx| {
                let e = editor.read(cx);
                (e.top, e.top_offset, e.column, e.table_offset(0))
            });
            for key in ["v", "i", "p"] {
                visual.simulate_keystrokes(key);
                visual.draw(point(px(0.), px(0.)), size(px(650.), px(400.)), |_, _| {
                    editor.clone().into_any_element()
                });
            }
            visual.update(|_, cx| {
                let e = editor.read(cx);
                assert_eq!(e.vim.mode(), Some(Mode::VisualLine));
                assert_eq!(e.selection(), 0..table.chars().count());
                assert_eq!((e.top, e.top_offset, e.column, e.table_offset(0)), before);
                assert_eq!(e.buffer.rope().to_string(), table);
                assert!(e.caret_reveal.is_none());
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn rendered_search_keeps_visual_anchor_and_crosses_table_cells(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source =
            "# Title\n\n**one** two **one**\n\n| Key | Value |\n| --- | --- |\n| one | two |";
        let hits: Vec<usize> = source.match_indices("one").map(|(p, _)| p).collect();
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut e = Editor::with_contents(None, source, cx);
            e.vim.set_mode(Some(Mode::Normal));
            window.focus(&e.focus, cx);
            e
        });
        visual.simulate_keystrokes("/");
        visual.simulate_input("one");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, hits[0]));
        visual.simulate_keystrokes("v n");
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!((e.anchor, e.cursor), (hits[0], hits[1]));
        });
        visual.simulate_keystrokes("n");
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!((e.anchor, e.cursor), (hits[0], hits[2]));
            assert_eq!(e.buffer.rope().to_string(), source);
        });
        visual.simulate_keystrokes("escape");
        visual.update(|_, cx| assert_eq!(editor.read(cx).vim.mode(), Some(Mode::Normal)));
    }

    #[gpui::test]
    fn search_prompt_repeat_direction_visual_and_cancel(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut e = Editor::with_contents(None, "one two one two one", cx);
            e.source_mode = true;
            e.vim.set_mode(Some(Mode::Normal));
            window.focus(&e.focus, cx);
            e
        });
        visual.simulate_keystrokes("/");
        visual.simulate_input("one");
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            let e = editor.read(cx);
            assert!(e.focus.is_focused(window));
            assert_eq!(e.cursor, 8);
            assert_eq!(e.anchor, 8);
            assert_eq!(e.vim.mode(), Some(Mode::Normal));
        });
        visual.simulate_keystrokes("n");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, 16));
        visual.simulate_keystrokes("n shift-n");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, 16));
        visual.simulate_keystrokes("?");
        visual.simulate_input("two");
        visual.simulate_keystrokes("enter n");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, 4));
        visual.simulate_keystrokes("shift-n");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, 12));
        visual.simulate_keystrokes("v /");
        visual.simulate_input("one");
        visual.run_until_parked();
        visual.simulate_keystrokes("escape");
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!((e.anchor, e.cursor), (12, 12));
            assert_eq!(e.vim.mode(), Some(Mode::Visual));
        });
        visual.simulate_keystrokes("/");
        visual.simulate_input("one");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!((e.anchor, e.cursor), (12, 16));
            assert_eq!(e.vim.mode(), Some(Mode::Visual));
            assert_eq!(e.buffer.rope().to_string(), "one two one two one");
        });
    }

    #[gpui::test]
    fn search_operators_undo_dot_and_failed_queries(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut e = Editor::with_contents(None, "a stop b stop c", cx);
            e.source_mode = true;
            e.vim.set_mode(Some(Mode::Normal));
            window.focus(&e.focus, cx);
            e
        });
        visual.simulate_keystrokes("d /");
        visual.simulate_input("stop");
        visual.simulate_keystrokes("enter");
        visual
            .update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), "stop b stop c"));
        visual.simulate_keystrokes("/");
        visual.simulate_input("missing");
        visual.simulate_keystrokes("enter");
        visual.simulate_keystrokes(".");
        visual.update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), "stop c"));
        visual.simulate_keystrokes("u u");
        visual.update(|_, cx| {
            assert_eq!(editor.read(cx).buffer.rope().to_string(), "a stop b stop c")
        });
        for query in ["missing", "["] {
            visual.simulate_keystrokes("c /");
            visual.simulate_input(query);
            visual.simulate_keystrokes("enter");
            visual.update(|_, cx| {
                let e = editor.read(cx);
                assert_eq!(e.vim.mode(), Some(Mode::Normal));
                assert_eq!(e.cursor, 0);
                assert_eq!(e.buffer.rope().to_string(), "a stop b stop c");
            });
        }
        visual.simulate_keystrokes("c /");
        visual.simulate_input("stop");
        visual.simulate_keystrokes("enter");
        visual.simulate_input("中 ");
        visual.simulate_keystrokes("escape");
        visual.update(|_, cx| assert_eq!(editor.read(cx).vim.mode(), Some(Mode::Normal)));
        visual.simulate_keystrokes("u");
        visual.update(|_, cx| {
            assert_eq!(editor.read(cx).buffer.rope().to_string(), "a stop b stop c")
        });
    }

    #[gpui::test]
    fn word_search_counts_whole_words_and_unicode(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut e = Editor::with_contents(None, "中 中间 中 x 中", cx);
            e.source_mode = true;
            e.vim.set_mode(Some(Mode::Normal));
            window.focus(&e.focus, cx);
            e
        });
        visual.simulate_keystrokes("*");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, 5));
        visual.simulate_keystrokes("2 n");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, 0));
        visual.simulate_keystrokes("#");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, 9));
        visual.simulate_keystrokes("n");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, 5));
        visual.simulate_keystrokes("h *");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, 9));
    }

    #[gpui::test]
    fn find_and_matching_operators_use_shared_edit_history(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut e = Editor::with_contents(None, "a,x,b,x,c\n(a [b] c)", cx);
            e.source_mode = true;
            e.vim.set_mode(Some(Mode::Normal));
            window.focus(&e.focus, cx);
            e
        });
        visual.simulate_keystrokes("d f x .");
        visual
            .update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), ",c\n(a [b] c)"));
        visual.simulate_keystrokes("u u j 0 d %");
        visual.update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), "a,x,b,x,c\n"));
        visual.simulate_keystrokes("u c f z");
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!(e.vim.mode(), Some(Mode::Normal));
            assert_eq!(e.buffer.rope().to_string(), "a,x,b,x,c\n(a [b] c)");
        });
    }

    #[gpui::test]
    fn unicode_insert_replay_and_replace_use_committed_text(cx: &mut gpui::TestAppContext) {
        use gpui::EntityInputHandler;
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut e = Editor::with_contents(None, "one two", cx);
            e.source_mode = true;
            e.vim.set_mode(Some(Mode::Normal));
            window.focus(&e.focus, cx);
            e
        });
        visual.simulate_keystrokes("c w");
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                e.replace_and_mark_text_in_range(None, "zhong", None, window, cx);
                e.replace_text_in_range(None, "中👩‍💻", window, cx);
            })
        });
        visual.simulate_keystrokes("escape w .");
        visual.update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), "中👩‍💻 中👩‍💻"));
        visual.simulate_keystrokes("u");
        visual.update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), "中👩‍💻 two"));
        visual.simulate_keystrokes("u");
        visual.update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), "one two"));
        visual.simulate_keystrokes("shift-r");
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                e.replace_text_in_range(None, "中👩‍💻", window, cx);
            })
        });
        visual.simulate_keystrokes("escape shift-w .");
        visual.update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), "中👩‍💻e 中👩‍💻o"));
    }

    #[gpui::test]
    fn rendered_operator_changes_keep_markdown_valid_and_undoable(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for (source, keys, expected) in [
            ("# one two", "f6 d w", "# two"),
            ("**one** two", "f6 d i w", " two"),
            (
                "| one | two |\n| --- | --- |\n| a | b |",
                "f6 c i w x escape",
                "| x | two |\n| --- | --- |\n| a | b |",
            ),
        ] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let e = Editor::with_contents(None, source, cx);
                window.focus(&e.focus, cx);
                e
            });
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.simulate_keystrokes(keys);
            visual.update(|_, cx| {
                assert_eq!(
                    editor.read(cx).buffer.rope().to_string(),
                    expected,
                    "{keys}: {source}"
                )
            });
            visual.simulate_keystrokes("u");
            visual.update(|window, cx| {
                assert_eq!(editor.read(cx).buffer.rope().to_string(), source);
                window.remove_window();
            });
        }
    }

    #[gpui::test]
    fn normal_editing_commands_and_dot(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for source_mode in [true, false] {
            for (source, keys, expected) in [
                ("one two three", "d w", "two three"),
                ("one x", "d w", "x"),
                ("one two three", "d e", " two three"),
                ("one two three", "d $", ""),
                ("one two", "c w x escape", "x two"),
                ("one two", "c i w x escape", "x two"),
                ("one two", "d a w", "two"),
                ("say \"yes\" now", "w d i \"", "say \"\" now"),
                ("one (two) end", "w d a (", "one  end"),
                ("one\ntwo\nthree", "d d", "two\nthree"),
                ("one\ntwo", "c c x escape", "x\ntwo"),
                ("one two three four five six seven", "2 d 3 w", "seven"),
                ("one two", "y w w p", "one tone wo"),
                ("one\ntwo", "y y p", "one\none\ntwo"),
                ("one\ntwo", "shift-g y y p", "one\ntwo\ntwo"),
                ("one\r\ntwo", "y y p", "one\r\none\r\ntwo"),
                ("one\r\ntwo", "shift-g d d", "one"),
                ("one\n", "shift-g d d", "one"),
                ("abc", "x", "bc"),
                ("abc def", "v e x", " def"),
                ("abc def", "e v b x", " def"),
                ("abc def", "v e x u", "abc def"),
                ("abcdef", "v 2 l x shift-p", "abcdef"),
                ("abcdefghi", "v 2 l x .", "ghi"),
                ("one\ntwo\nthree", "shift-v j x", "three"),
                ("one\r\ntwo\r\nthree", "j shift-v x", "one\r\nthree"),
                ("one\ntwo", "shift-v x shift-p", "one\ntwo"),
                ("one\ntwo", "shift-v x u", "one\ntwo"),
                ("abc", "l shift-x", "bc"),
                ("abc", "r z", "zbc"),
                ("abc", "2 r z", "zzc"),
                ("abc", "s z escape", "zbc"),
                ("abc", "shift-s z escape", "z"),
                ("abc", "l shift-d", "a"),
                ("abc", "l shift-c z escape", "az"),
                (
                    "abc",
                    "o z escape",
                    if source_mode { "abc\nz" } else { "abc\n\nz" },
                ),
                (
                    "abc",
                    "shift-o z escape",
                    if source_mode { "z\nabc" } else { "z\n\nabc" },
                ),
                ("abc\n  def", "shift-j", "abc def"),
                ("abc", "shift-r x y escape", "xyc"),
                ("abc", "shift-r x y backspace escape", "xbc"),
                ("abc def", "shift-r x y backspace escape w .", "xbc xef"),
                ("one two three", "d w .", "three"),
                ("one two three four", "d w 2 .", "four"),
                ("one two three", "d w r escape .", "three"),
                ("one two three", "c w x escape w .", "x x three"),
                ("\"one\"\ntwo", "c i \" x escape j .", "\"x\"\ntwo"),
                ("abc def", "i x y escape w .", "xyabc xydef"),
                ("one two", "c w x y escape u", "one two"),
                ("one two", "c w x y escape u ctrl-r", "xy two"),
                ("one two three", "v e c x escape w .", "x x three"),
                ("one two three", "y i w w v e p", "one one three"),
                ("one\ntwo\nthree", "y i w j shift-v p", "one\none\nthree"),
                ("one\ntwo\nthree", "d i p", ""),
            ] {
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut e = Editor::with_contents(None, source, cx);
                    e.source_mode = source_mode;
                    e.vim.set_mode(Some(Mode::Normal));
                    window.focus(&e.focus, cx);
                    e
                });
                visual.simulate_keystrokes(keys);
                visual.update(|window, cx| {
                    let e = editor.read(cx);
                    assert_eq!(
                        e.buffer.rope().to_string(),
                        expected,
                        "{keys}, source={source_mode}"
                    );
                    assert_eq!(e.vim.mode(), Some(Mode::Normal), "{keys}");
                    window.remove_window();
                });
            }
        }
    }

    #[gpui::test]
    fn missing_image_without_blank_lines_navigates_and_opens_source(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let source = "aaaa\n![[notfond.png]]\nbbbb";
        for vim in [false, true] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut e = Editor::with_contents(None, source, cx);
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                loop {
                    if let Some(result) = e.worker.as_ref().unwrap().take_result() {
                        e.accept_display_analysis(result);
                        break;
                    }
                    assert!(std::time::Instant::now() < deadline, "analysis timed out");
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                if vim {
                    e.vim.set_mode(Some(Mode::Normal));
                }
                window.focus(&e.focus, cx);
                e
            });
            for (keys, expected) in [
                (if vim { "j" } else { "down" }, 1),
                (if vim { "j" } else { "down" }, 2),
                (if vim { "k" } else { "up" }, 1),
                (if vim { "k" } else { "up" }, 0),
                (if vim { "j" } else { "down" }, 1),
            ] {
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                visual.simulate_keystrokes(keys);
                visual.update(|window, cx| {
                    editor.update(cx, |e, cx| {
                        // Native input methods query this between key events;
                        // simulate_keystrokes alone does not exercise it.
                        gpui::EntityInputHandler::selected_text_range(e, true, window, cx);
                    });
                    let e = editor.read(cx);
                    assert_eq!(e.buffer.rope().char_to_line(e.cursor), expected, "{keys}");
                });
            }
            if vim {
                visual.simulate_keystrokes("i");
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                visual.update(|_, cx| {
                    let e = editor.read(cx);
                    assert_eq!(e.vim.mode(), Some(Mode::Insert));
                    assert!(e.preview_edit_mode_at(1).is_some());
                    let row = e.painted.iter().find(|row| row.row == 1).unwrap();
                    assert_eq!(row.projection.rich.text, "![[notfond.png]]");
                });
            }
        }
    }

    #[gpui::test]
    fn media_navigation_crosses_code_and_consecutive_previews(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for vim in [false, true] {
            for redraw in [false, true] {
                let source = "```text\nbody\n```\n\n![[a.png]]\n![[b.png]]\n```mermaid\nflowchart LR\nA-->B\n```\nafter\n";
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let mut editor = Editor::with_contents(None, source, cx);
                    editor.cursor = editor.buffer.rope().line_to_char(1);
                    editor.anchor = editor.cursor;
                    if vim {
                        editor.vim.set_mode(Some(Mode::Normal));
                    }
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                    editor.clone().into_any_element()
                });
                for (down, row) in [
                    (true, 4),
                    (true, 5),
                    (true, 6),
                    (true, 10),
                    (false, 6),
                    (false, 5),
                    (false, 4),
                    (false, 1),
                ] {
                    visual.simulate_keystrokes(match (vim, down) {
                        (true, true) => "j",
                        (true, false) => "k",
                        (false, true) => "down",
                        (false, false) => "up",
                    });
                    if editor.read_with(visual, |editor, _| editor.code_language.is_some()) {
                        visual.simulate_keystrokes(if down { "enter" } else { "up" });
                    }
                    if redraw {
                        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                            editor.clone().into_any_element()
                        });
                    }
                    visual.update(|_, cx| {
                        let e = editor.read(cx);
                        assert_eq!(
                            e.buffer.rope().char_to_line(e.cursor),
                            row,
                            "vim={vim}, redraw={redraw}, down={down}"
                        );
                        assert_eq!(e.buffer.rope().to_string(), source);
                    });
                }
            }
        }
    }

    #[gpui::test]
    fn insert_on_selected_media_opens_only_its_source(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for (media, diagram) in [
            ("![[a.png]]", false),
            ("```mermaid\nflowchart LR\nA-->B\n```", true),
        ] {
            let source = format!("before\n{media}\nafter\n");
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.vim.set_mode(Some(Mode::Normal));
                window.focus(&editor.focus, cx);
                editor
            });
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.simulate_keystrokes("j i");
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|_, cx| {
                let e = editor.read(cx);
                assert_eq!(e.vim.mode(), Some(Mode::Insert));
                assert!(e.preview_edit_mode_at(1).is_some());
                assert!(!e.in_media_preview(e.cursor));
                assert!(!e.source_mode);
                let row = e
                    .painted
                    .iter()
                    .find(|row| row.row == if diagram { 2 } else { 1 })
                    .unwrap();
                assert_eq!(row.projection.rich.code, diagram);
                if !diagram {
                    assert_eq!(row.projection.rich.text, media);
                }
                assert_eq!(e.buffer.rope().to_string(), source);
            });
        }
    }

    #[gpui::test]
    fn visual_keys_switch_kind_preserve_anchor_and_reverse_selection(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for source_mode in [false, true] {
            let (editor, visual) = cx.add_window_view(|_, cx| {
                let mut editor = Editor::with_contents(None, "one\ntwo\nlast", cx);
                editor.source_mode = source_mode;
                editor
            });
            visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            for (keys, mode, anchor, cursor, range) in [
                ("f6 l v", Mode::Visual, 1, 1, 1..2),
                ("j", Mode::Visual, 1, 5, 1..6),
                ("shift-v", Mode::VisualLine, 1, 5, 0..8),
                ("o", Mode::VisualLine, 5, 1, 0..8),
                ("v", Mode::Visual, 5, 1, 1..6),
                ("v", Mode::Normal, 1, 1, 1..1),
                ("shift-v", Mode::VisualLine, 1, 1, 0..4),
                ("shift-v", Mode::Normal, 1, 1, 1..1),
                ("shift-v 2 j", Mode::VisualLine, 1, 9, 0..12),
                ("escape", Mode::Normal, 9, 9, 9..9),
            ] {
                visual.simulate_keystrokes(keys);
                visual.update(|_, cx| {
                    let editor = editor.read(cx);
                    assert_eq!(
                        (editor.vim.mode(), editor.anchor, editor.cursor),
                        (Some(mode), anchor, cursor),
                        "{keys}, source={source_mode}"
                    );
                    assert_eq!(editor.selection(), range, "{keys}");
                    assert_eq!(editor.buffer.rope().to_string(), "one\ntwo\nlast");
                });
            }
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn visual_line_operations_preserve_line_endings_and_change_leaves_an_insert_line(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for (source, position, keys, expected, mode) in [
            ("one\ntwo\nlast", 5, "shift-v d", "one\nlast", Mode::Normal),
            ("one\ntwo\nlast", 9, "shift-v d", "one\ntwo", Mode::Normal),
            (
                "one\r\ntwo\r\nlast",
                6,
                "shift-v c",
                "one\r\n\r\nlast",
                Mode::Insert,
            ),
            ("one\ntwo\nlast", 9, "shift-v c", "one\ntwo\n", Mode::Insert),
            (
                "one\ntwo\nlast",
                5,
                "shift-v y",
                "one\ntwo\nlast",
                Mode::Normal,
            ),
            ("", 0, "shift-v d", "", Mode::Normal),
        ] {
            let (editor, visual) = cx.add_window_view(|_, cx| {
                let mut editor = Editor::with_contents(None, source, cx);
                editor.source_mode = true;
                editor.cursor = position;
                editor.anchor = position;
                editor
            });
            visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.simulate_keystrokes("f6");
            visual.simulate_keystrokes(keys);
            visual.update(|_, cx| {
                let editor = editor.read(cx);
                assert_eq!(editor.vim.mode(), Some(mode));
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    expected,
                    "{source:?} {keys}"
                );
                assert!(editor.selection().is_empty());
            });
            if mode == Mode::Insert {
                visual.simulate_keystrokes("x");
                visual.update(|_, cx| {
                    let editor = editor.read(cx);
                    assert_eq!(editor.buffer.rope().char(editor.cursor - 1), 'x');
                });
            } else if keys.ends_with(" d") && !source.is_empty() {
                visual.simulate_keystrokes("ctrl-z");
                visual
                    .update(|_, cx| assert_eq!(editor.read(cx).buffer.rope().to_string(), source));
            }
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn paragraph_selection_preserves_viewport(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for source_mode in [false, true] {
            for block in [
                format!("```rust\n{}```\n", "some content\n".repeat(120)),
                format!(
                    "| name | value |\n| --- | --- |\n{}",
                    "| item | value |\n".repeat(120)
                ),
            ] {
                let source = format!("before\n\n{block}\nafter\n");
                let (editor, visual) = cx.add_window_view(|_, cx| {
                    let mut editor = Editor::with_contents(None, &source, cx);
                    editor.source_mode = source_mode;
                    editor.cursor = editor.buffer.rope().line_to_char(25) + 2;
                    editor.anchor = editor.cursor;
                    editor.vim.set_mode(Some(Mode::Normal));
                    editor.top = 20;
                    editor.top_offset = 7.;
                    editor.caret_reveal = None;
                    editor
                });
                visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                let before = visual.update(|_, cx| {
                    let editor = editor.read(cx);
                    (editor.top, editor.top_offset, editor.column)
                });
                visual.simulate_keystrokes("v i p");
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                editor.update(visual, |editor, cx| {
                    assert_eq!(editor.vim.mode(), Some(Mode::VisualLine));
                    assert_eq!(editor.selection(), 8..8 + block.len());
                    assert_eq!((editor.top, editor.top_offset, editor.column), before);
                    assert!(editor.caret_reveal.is_none());
                    assert_eq!(editor.buffer.rope().to_string(), source);
                    editor.execute_vim_command(
                        ::vim::Command::Move {
                            motion: ::vim::Motion::Down,
                            count: 1,
                        },
                        cx,
                    );
                    assert!(editor.caret_reveal.is_some());
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn rendered_code_and_table_navigation_uses_visible_rows(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let code = "before\n```rust\nab\ncd\n```\nafter\n";
        let code_with_separator = "before\n```rust\nab\ncd\n```\n\nafter\n";
        let table = "before\n| aa | bb |\n| --- | --- |\n| cc | dd |\nafter\n";
        for (source, start, offset, keys, expected) in [
            (code, "ab", 0, ["l", "right"], "b"),
            (code, "ab", 1, ["h", "left"], "ab"),
            (code, "ab", 0, ["j", "down"], "cd"),
            (code, "cd", 0, ["k", "up"], "ab"),
            (code, "cd", 0, ["j", "down"], "after"),
            (code, "after", 0, ["k", "up"], "cd"),
            (code_with_separator, "cd", 0, ["j", "down"], "after"),
            (code_with_separator, "after", 0, ["k", "up"], "cd"),
            (table, "aa", 0, ["j", "down"], "cc"),
            (table, "cc", 0, ["k", "up"], "aa"),
            (table, "aa", 2, ["l", "right"], "bb"),
            (table, "bb", 0, ["h", "left"], "aa"),
            (table, "dd", 0, ["j", "down"], "after"),
        ] {
            for (key, visual_key) in keys
                .into_iter()
                .flat_map(|key| [(key, ""), (key, "v"), (key, "shift-v")])
            {
                let (editor, visual) = cx.add_window_view(|_, cx| {
                    let mut editor = Editor::with_contents(None, source, cx);
                    editor.cursor = source.find(start).unwrap() + offset;
                    editor.anchor = editor.cursor;
                    editor
                });
                visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                visual.simulate_keystrokes("f6");
                if !visual_key.is_empty() {
                    visual.simulate_keystrokes(visual_key);
                }
                let before = visual.update(|_, cx| editor.read(cx).cursor);
                visual.simulate_keystrokes(key);
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                visual.update(|_, cx| {
                    let editor = editor.read(cx);
                    assert!(editor.code_language.is_none(), "{source}: {start} {key}");
                    let target = if expected == "b" {
                        source.find("ab").unwrap() + 1
                    } else {
                        source.find(expected).unwrap()
                    };
                    assert_ne!(editor.cursor, before, "{source}: {start} {key}");
                    assert!(
                        (target..=target + expected.len()).contains(&editor.cursor),
                        "{source}: {start} {key}: {} not in {target}",
                        editor.cursor
                    );
                    assert_eq!(editor.buffer.rope().to_string(), source);
                    if !visual_key.is_empty() {
                        assert_eq!(editor.anchor, before);
                        assert!(!editor.selection().is_empty());
                    }
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn rendered_word_motions_keep_advancing(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        for source in [
            "Try **bold**, *emphasis*, `inline code`, and [a link](https://zed.dev).",
            "| Header | Other |\n| --- | --- |\n| body | value |\nafter",
            "试试 **加粗**, *强调*, `代码`, [链接](https://zed.dev).",
        ] {
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
            visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.simulate_keystrokes("f6");
            let start = visual.update(|_, cx| editor.read(cx).cursor);
            let end =
                visual.update(|_, cx| editor.read(cx).rendered_caret(source.chars().count() - 1));
            let mut positions = vec![start];
            for _ in 0..source.chars().count() {
                visual.simulate_keystrokes("w");
                let position = visual.update(|_, cx| editor.read(cx).cursor);
                assert!(
                    position > *positions.last().unwrap(),
                    "{source}: {positions:?}"
                );
                positions.push(position);
                if position == end {
                    break;
                }
            }
            assert_eq!(positions.last(), Some(&end), "{source}");
            visual.simulate_keystrokes("w");
            visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, end));
            visual.simulate_keystrokes("g g");
            for digit in (positions.len() - 1).to_string().chars() {
                visual.simulate_keystrokes(&digit.to_string());
            }
            visual.simulate_keystrokes("w");
            visual.update(|_, cx| {
                assert_eq!(editor.read(cx).cursor, end, "counted w: {source}");
                assert_eq!(editor.read(cx).buffer.rope().to_string(), source);
            });
            for _ in 0..source.chars().count() {
                let before = visual.update(|_, cx| editor.read(cx).cursor);
                if before == start {
                    break;
                }
                visual.simulate_keystrokes("b");
                visual.update(|_, cx| assert!(editor.read(cx).cursor < before, "{source}"));
            }
            visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, start));
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn rendered_horizontal_motions_cross_hidden_markup(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let (editor, visual) =
            cx.add_window_view(|_, cx| Editor::with_contents(None, "a **bc** d\nnext", cx));
        visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.simulate_keystrokes("f6 1 0 l");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, 9));
        visual.simulate_keystrokes("1 0 h");
        visual.update(|_, cx| assert_eq!(editor.read(cx).cursor, 0));
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn modal_keys_selection_and_input_gating(cx: &mut gpui::TestAppContext) {
        use gpui::{EntityInputHandler, IntoElement};
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, "one two\nlast", cx);
            editor.source_mode = true;
            editor
        });
        visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        for (keys, mode, cursor, selection) in [
            ("f6", Mode::Normal, 0, 0..0),
            ("w", Mode::Normal, 4, 4..4),
            ("v", Mode::Visual, 4, 4..5),
            ("h", Mode::Visual, 3, 3..5),
            ("2 l", Mode::Visual, 5, 4..6),
            ("escape", Mode::Normal, 5, 5..5),
            ("g g", Mode::Normal, 0, 0..0),
            ("i", Mode::Insert, 0, 0..0),
        ] {
            visual.simulate_keystrokes(keys);
            visual.update(|_, cx| {
                let editor = editor.read(cx);
                assert_eq!(editor.vim.mode(), Some(mode), "{keys}");
                assert_eq!(editor.cursor, cursor, "{keys}");
                assert_eq!(editor.selection(), selection, "{keys}");
            });
        }
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(None, "中", window, cx);
                assert_eq!(editor.cursor, 1);
            })
        });
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                assert_eq!(editor.cursor, 0);
                let before = editor.buffer.rope().to_string();
                editor.replace_text_in_range(None, "bad", window, cx);
                editor.replace_and_mark_text_in_range(None, "bad", None, window, cx);
                assert_eq!(editor.buffer.rope().to_string(), before);
                assert!(editor.marked.is_none());
            })
        });
        visual.update(|window, _| window.remove_window());
    }
}
