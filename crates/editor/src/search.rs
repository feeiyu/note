//! File-local search, following Zed's query/replacement toolbar interaction.
use super::*;
use gpui::prelude::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Query {
    text: String,
    replacement: String,
    case: bool,
    word: bool,
    regex: bool,
}

#[derive(Clone, Copy)]
struct VimPrompt {
    scroll: ScrollPosition,
    cursor: usize,
    anchor: usize,
    preview: (usize, usize),
    revision: u64,
    backward: bool,
    count: usize,
    operator: Option<::vim::Operator>,
}

#[derive(Clone)]
pub(super) struct VimSearch {
    query: Query,
    backward: bool,
}

#[derive(Debug)]
struct Match {
    bytes: Range<usize>,
    replacement: String,
}

fn find(text: &str, query: &Query) -> Result<Vec<Match>, String> {
    if query.text.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = if query.regex {
        query.text.clone()
    } else {
        regex::escape(&query.text)
    };
    let pattern = if query.word {
        format!(r"\b(?:{pattern})\b")
    } else {
        pattern
    };
    let regex = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!query.case)
        .multi_line(true)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(regex
        .captures_iter(text)
        .map(|captures| {
            let matched = captures.get(0).unwrap();
            let replacement = if query.regex {
                let mut expanded = String::new();
                captures.expand(&query.replacement, &mut expanded);
                expanded
            } else {
                query.replacement.clone()
            };
            Match {
                bytes: matched.range(),
                replacement,
            }
        })
        .collect())
}

pub(crate) struct Search {
    pub(super) open: bool,
    replace: bool,
    query: Entity<TextInput>,
    replacement: Entity<TextInput>,
    options: Query,
    requested: Option<(u64, Query)>,
    ready: bool,
    select_after_replace: bool,
    // Document revision and selection last activated by search. Do not clear
    // a later manual selection or one rebased by a document edit.
    selected_match: Option<(u64, usize, usize)>,
    matches: Vec<Match>,
    error: Option<String>,
    task: Option<Task<()>>,
    vim_prompt: Option<VimPrompt>,
    pub(super) vim_last: Option<VimSearch>,
    vim_results: bool,
    // Only the initiating */# motion skips the word used to seed its query.
    vim_seed: Option<usize>,
}

impl Search {
    pub fn new(targets: cursor::Targets, cx: &mut Context<Editor>) -> Self {
        let query = cx.new(|cx| {
            TextInput::with_external_caret("", targets.clone().input_caret(cursor::Owner::Find), cx)
                .localized("search.find")
        });
        let replacement = cx.new(|cx| {
            TextInput::with_external_caret("", targets.input_caret(cursor::Owner::Replace), cx)
                .localized("search.replace")
        });
        for input in [&query, &replacement] {
            cx.observe(input, |_, _, cx| cx.notify()).detach();
        }
        Self {
            open: false,
            replace: false,
            query,
            replacement,
            options: Query::default(),
            requested: None,
            ready: false,
            select_after_replace: false,
            selected_match: None,
            matches: Vec::new(),
            error: None,
            task: None,
            vim_prompt: None,
            vim_last: None,
            vim_results: false,
            vim_seed: None,
        }
    }
}

impl Editor {
    pub(super) fn focus_vim_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.query.update(cx, |input, cx| {
            input.select_all(cx);
            input.focus.focus(window, cx);
        });
    }

    pub(super) fn vim_search(
        &mut self,
        kind: ::vim::SearchKind,
        backward: bool,
        count: usize,
        operator: Option<::vim::Operator>,
        cx: &mut Context<Self>,
    ) {
        use ::vim::{Object, SearchKind};
        match kind {
            SearchKind::Prompt => {
                self.search.vim_prompt = Some(VimPrompt {
                    scroll: self.recovery_scroll(),
                    cursor: self.cursor,
                    anchor: self.anchor,
                    preview: (self.anchor, self.cursor),
                    revision: self.buffer.snapshot().revision,
                    backward,
                    count,
                    operator,
                });
                self.search.open = true;
                self.search.replace = false;
                self.search.vim_results = true;
                self.search.options = Query {
                    case: true,
                    regex: true,
                    ..Query::default()
                };
                self.search.query.update(cx, |input, cx| input.set("", cx));
                self.reset_search_results();
                cx.notify();
                return;
            }
            SearchKind::Word => {
                let rope = self.buffer.rope();
                // Prefer a keyword on/after the cursor on this source line,
                // falling back to a punctuation word, as Vim does.
                let line = ::vim::line_bounds(rope, rope.char_to_line(self.cursor));
                let keyword = |ch: char| ch.is_alphanumeric() || ch == '_';
                let position = (self.cursor..line.end)
                    .find(|&p| keyword(rope.char(p)))
                    .or_else(|| (self.cursor..line.end).find(|&p| !rope.char(p).is_whitespace()));
                let Some(position) = position else { return };
                let Some(range) = (Object::Word { big: false }).range(rope, position, false, 1)
                else {
                    return;
                };
                self.search.vim_seed = Some(range.start);
                let query = Query {
                    text: rope.slice(range).to_string(),
                    case: true,
                    word: keyword(rope.char(position)),
                    ..Query::default()
                };
                self.search.vim_last = Some(VimSearch { query, backward });
            }
            SearchKind::Repeat => {}
        }
        let Some(last) = &self.search.vim_last else {
            return;
        };
        let backward = if kind == SearchKind::Repeat {
            last.backward ^ backward
        } else {
            backward
        };
        self.apply_vim_search(backward, count, operator, self.recovery_scroll(), cx);
    }

    fn apply_vim_search(
        &mut self,
        backward: bool,
        count: usize,
        operator: Option<::vim::Operator>,
        scroll: ScrollPosition,
        cx: &mut Context<Self>,
    ) {
        if let Some(operator) = operator {
            self.execute_vim_command(
                ::vim::Command::Edit {
                    action: ::vim::EditAction::Search { operator, backward },
                    count,
                },
                cx,
            );
        } else if let Some(positions) = self.vim_cursor_search_targets(backward, count, cx) {
            let old = self.cursor;
            self.move_vim_cursors_to_matches(positions, cx);
            self.record_navigation(old, scroll, true, cx);
        }
    }

    fn cancel_vim_search(&mut self, cx: &mut Context<Self>) {
        if let Some(prompt) = self.search.vim_prompt.take()
            && prompt.revision == self.buffer.snapshot().revision
            && prompt.preview == (self.anchor, self.cursor)
        {
            self.cursor = prompt.cursor;
            self.anchor = prompt.anchor;
            self.reveal_cursor();
            self.request_analysis(false);
            cx.notify();
        }
    }

    fn submit_vim_search(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.search.vim_prompt.take() else {
            return;
        };
        // A document edit while the query owns focus invalidates its operator
        // and source offsets. Never apply a stale pending delete/change.
        if prompt.revision != self.buffer.snapshot().revision
            || prompt.preview != (self.anchor, self.cursor)
        {
            return;
        }
        self.cursor = prompt.cursor;
        self.anchor = prompt.anchor;
        let mut query = self.search_query(cx);
        if query.text.is_empty() {
            let Some(last) = &self.search.vim_last else {
                return;
            };
            query = last.query.clone();
        }
        self.search.vim_last = Some(VimSearch {
            query,
            backward: prompt.backward,
        });
        self.apply_vim_search(
            prompt.backward,
            prompt.count,
            prompt.operator,
            prompt.scroll,
            cx,
        );
        cx.notify();
    }

    // Both native and Vim search use the same regex engine and result cache.
    // Typing is asynchronous; a committed motion resolves against the current
    // revision synchronously if necessary, keeping edits and dot replay atomic.
    pub(super) fn vim_cursor_search_targets(
        &mut self,
        backward: bool,
        count: usize,
        cx: &mut Context<Self>,
    ) -> Option<Vec<Option<usize>>> {
        if !self.prepare_vim_search(cx) {
            return None;
        }
        let seed = self.search.vim_seed.take();
        Some(
            self.cursor_endpoints()
                .enumerate()
                .map(|(i, e)| {
                    let origin = if i == 0 {
                        seed.unwrap_or(e.head)
                    } else {
                        e.head
                    };
                    self.vim_match_position(origin, backward, count)
                })
                .collect(),
        )
    }

    fn prepare_vim_search(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(last) = self.search.vim_last.as_ref() else {
            return false;
        };
        let query = last.query.clone();
        self.search.open = true;
        self.search.replace = false;
        self.search.vim_results = true;
        self.search.options = query.clone();
        if self.search.query.read(cx).text != query.text {
            self.search
                .query
                .update(cx, |input, cx| input.set(&query.text, cx));
        }
        let query = self.search_query(cx);
        let key = (self.buffer.snapshot().revision, query.clone());
        if !self.search.ready || self.search.requested.as_ref() != Some(&key) {
            self.reset_search_results();
            match find(&self.buffer.rope().to_string(), &query) {
                Ok(matches) => self.search.matches = matches,
                Err(error) => self.search.error = Some(error),
            }
            self.restrict_search_to_language();
            self.search.ready = true;
            self.search.requested = Some(key);
        }
        cx.notify();
        true
    }

    fn restrict_search_to_language(&mut self) {
        if let Some(range) = self.code_language_range() {
            let rope = self.buffer.rope();
            let bytes = rope.char_to_byte(range.start)..rope.char_to_byte(range.end);
            self.search
                .matches
                .retain(|item| item.bytes.start >= bytes.start && item.bytes.end <= bytes.end);
        }
    }

    fn vim_match_position(&self, cursor: usize, backward: bool, count: usize) -> Option<usize> {
        let matches = &self.search.matches;
        if !self.search.ready || matches.is_empty() {
            return None;
        }
        let byte = self.buffer.rope().char_to_byte(cursor);
        let first = if backward {
            matches
                .partition_point(|m| m.bytes.start < byte)
                .checked_sub(1)
                .unwrap_or(matches.len() - 1)
        } else {
            matches.partition_point(|m| m.bytes.start <= byte) % matches.len()
        };
        let steps = (count.max(1) - 1) % matches.len();
        let index = if backward {
            (first + matches.len() - steps) % matches.len()
        } else {
            (first + steps) % matches.len()
        };
        let position = self.buffer.rope().byte_to_char(matches[index].bytes.start);
        // Regex engines can report a boundary within a composed grapheme.
        Some(if position < self.buffer.rope().len_chars() {
            text::grapheme_boundary(
                self.buffer.rope(),
                text::grapheme_boundary(self.buffer.rope(), position, true),
                false,
            )
        } else {
            position
        })
    }

    pub(crate) fn reset_search_results(&mut self) {
        self.search.task = None;
        self.search.requested = None;
        self.search.ready = false;
        self.search.selected_match = None;
        self.search.matches.clear();
        self.search.error = None;
    }

    fn search_query(&self, cx: &App) -> Query {
        Query {
            text: self.search.query.read(cx).text.to_string(),
            replacement: self.search.replacement.read(cx).text.to_string(),
            ..self.search.options.clone()
        }
    }

    pub(crate) fn refresh_search(&mut self, cx: &mut Context<Self>) {
        if !self.search.open {
            return;
        }
        let query = self.search_query(cx);
        let snapshot = self.buffer.snapshot();
        let key = (snapshot.revision, query.clone());
        if self.search.requested.as_ref() == Some(&key) {
            return;
        }
        let query_changed = self.search.requested.as_ref().is_none_or(|(_, old)| {
            old.text != query.text
                || old.case != query.case
                || old.word != query.word
                || old.regex != query.regex
        });
        let activate = std::mem::take(&mut self.search.select_after_replace) || query_changed;
        if query_changed
            && self.search.selected_match.take()
                == Some((snapshot.revision, self.anchor, self.cursor))
        {
            // Invalidate the active match along with the highlights, even
            // while awaiting results or when the new query is empty/invalid.
            // Retain its start as the origin for incremental search.
            self.cursor = self.selection().start;
            self.anchor = self.cursor;
            self.adopt_host_selection();
        }
        self.search.requested = Some(key.clone());
        self.search.ready = false;
        self.search.matches.clear();
        self.search.error = None;
        let task = cx
            .background_executor()
            .spawn(async move { find(&snapshot.rope.to_string(), &query) });
        self.search.task = Some(cx.spawn(async move |entity, cx| {
            let result = task.await;
            let _ = entity.update(cx, |editor, cx| {
                if !editor.search.open
                    || editor.buffer.snapshot().revision != key.0
                    || editor.search_query(cx) != key.1
                    || editor.search.requested.as_ref() != Some(&key)
                {
                    return;
                }
                match result {
                    Ok(matches) => editor.search.matches = matches,
                    Err(error) => editor.search.error = Some(error),
                }
                editor.restrict_search_to_language();
                editor.search.ready = true;
                if let Some(prompt) = editor.search.vim_prompt {
                    if prompt.revision == editor.buffer.snapshot().revision
                        && prompt.preview == (editor.anchor, editor.cursor)
                    {
                        editor.cursor = prompt.cursor;
                        editor.anchor = prompt.anchor;
                        // Preview highlights are enough for multiple cursors.
                        // Only the confirmed search may move or merge the set.
                        if !editor.has_multi_cursor()
                            && editor.visual_block().is_none()
                            && let Some(position) = editor.vim_match_position(
                                prompt.cursor,
                                prompt.backward,
                                prompt.count,
                            )
                        {
                            editor.place_cursor(
                                position,
                                editor.vim.is_visual(),
                                Some(CaretReveal::Navigate),
                                cx,
                            );
                        }
                        editor.reveal_cursor();
                        editor.request_analysis(false);
                        editor.search.vim_prompt.as_mut().unwrap().preview =
                            (editor.anchor, editor.cursor);
                    } else {
                        editor.search.vim_prompt = None;
                    }
                } else if activate && !editor.search.vim_results {
                    editor.search_navigate(false, true, cx);
                }
                cx.notify();
            });
        }));
    }

    fn search_current(&self) -> Option<usize> {
        if self.search.vim_results {
            let byte = self.buffer.rope().char_to_byte(self.cursor);
            return self
                .search
                .matches
                .iter()
                .position(|m| m.bytes.start == byte);
        }
        let range = self.selection();
        let bytes = self.buffer.rope().char_to_byte(range.start)
            ..self.buffer.rope().char_to_byte(range.end);
        self.search.matches.iter().position(|m| m.bytes == bytes)
    }

    fn search_navigate(&mut self, previous: bool, inclusive: bool, cx: &mut Context<Self>) {
        if !self.search.ready
            || self.search.matches.is_empty()
            || self.search.requested.as_ref().map(|k| k.0) != Some(self.buffer.snapshot().revision)
        {
            return;
        }
        if self.search.vim_results {
            if self.has_multi_cursor() || self.visual_block().is_some() {
                if self.search.vim_prompt.is_none() {
                    let positions = self
                        .cursor_endpoints()
                        .map(|e| self.vim_match_position(e.head, previous, 1))
                        .collect();
                    let old = self.cursor;
                    self.move_vim_cursors_to_matches(positions, cx);
                    self.record_navigation(old, self.recovery_scroll(), true, cx);
                }
            } else if let Some(position) = self.vim_match_position(self.cursor, previous, 1) {
                let old = self.cursor;
                self.place_cursor(
                    position,
                    self.vim.is_visual(),
                    Some(CaretReveal::Navigate),
                    cx,
                );
                if self.search.vim_prompt.is_none() {
                    self.record_navigation(old, self.recovery_scroll(), true, cx);
                }
                if let Some(prompt) = &mut self.search.vim_prompt {
                    prompt.preview = (self.anchor, self.cursor);
                }
            }
            return;
        }
        let matches = &self.search.matches;
        let byte = self.buffer.rope().char_to_byte(self.selection().start);
        let index = if !inclusive && let Some(current) = self.search_current() {
            (current + if previous { matches.len() - 1 } else { 1 }) % matches.len()
        } else if previous {
            matches
                .iter()
                .rposition(|m| m.bytes.start < byte)
                .unwrap_or(matches.len() - 1)
        } else {
            matches
                .iter()
                .position(|m| m.bytes.start >= byte)
                .unwrap_or(0)
        };
        let range = matches[index].bytes.clone();
        let old = self.cursor;
        self.anchor = self.buffer.rope().byte_to_char(range.start);
        self.cursor = self.buffer.rope().byte_to_char(range.end);
        self.adopt_host_selection();
        self.record_navigation(old, self.recovery_scroll(), !inclusive, cx);
        self.search.selected_match =
            Some((self.buffer.snapshot().revision, self.anchor, self.cursor));
        self.marked = None;
        self.pending_select_all = None;
        self.reveal_cursor();
        self.request_analysis(false);
        cx.notify();
    }

    fn replace_search(&mut self, all: bool, cx: &mut Context<Self>) {
        self.refresh_search(cx);
        if self.loading
            || self.mermaid_inspector.is_some()
            || !self.search.ready
            || self.search.error.is_some()
        {
            return;
        }
        let selected = if all {
            0..self.search.matches.len()
        } else {
            let Some(index) = self.search_current() else {
                self.search_navigate(false, true, cx);
                return;
            };
            index..index + 1
        };
        let matches = &self.search.matches[selected];
        let (Some(first), Some(last)) = (matches.first(), matches.last()) else {
            return;
        };
        let before = self.buffer.snapshot();
        let start = before.rope.byte_to_char(first.bytes.start);
        let end = before.rope.byte_to_char(last.bytes.end);
        if self.code_language.is_some() {
            let mut replacement = String::new();
            let mut previous = first.bytes.start;
            for matched in matches {
                replacement.push_str(
                    &before
                        .rope
                        .byte_slice(previous..matched.bytes.start)
                        .to_string(),
                );
                replacement.push_str(&matched.replacement);
                previous = matched.bytes.end;
            }
            self.replace(start..end, &replacement, cx);
            self.search.select_after_replace = !all;
            self.refresh_search(cx);
            return;
        }
        // One undo transaction, but preserve the gaps between matches for
        // range anchors. A single wholesale replacement loses that information.
        let edits = self.buffer.replace_batch(
            matches.iter().rev().map(|m| {
                (
                    before.rope.byte_to_char(m.bytes.start)..before.rope.byte_to_char(m.bytes.end),
                    m.replacement.as_str(),
                )
            }),
            None,
        );
        let merged = text::batch_extent(self.buffer.rope(), &edits).unwrap();
        self.cursor = self.buffer.rope().byte_to_char(merged.new_end_byte);
        if !all && start == end && merged.start_byte == merged.new_end_byte {
            self.cursor = if self.cursor == self.buffer.rope().len_chars() {
                0
            } else {
                text::grapheme_boundary(self.buffer.rope(), self.cursor, true)
            };
        }
        self.anchor = self.cursor;
        self.adopt_host_selection();
        self.marked = None;
        self.pending_fence = None;
        self.publish_changes(&before, merged, &edits, cx);
        self.search.select_after_replace = !all;
        self.refresh_search(cx);
    }

    pub fn open_search(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_lines(cx);
        self.clear_multi_cursor();
        self.cancel_vim_search(cx);
        self.search.vim_results = false;
        if !self.search.open && !self.selection().is_empty() {
            let text = self.buffer.rope().slice(self.selection()).to_string();
            if !text.contains(['\r', '\n']) {
                let text = if self.search.options.regex {
                    regex::escape(&text)
                } else {
                    text
                };
                self.search
                    .query
                    .update(cx, |input, cx| input.set(&text, cx));
            }
        }
        self.search.open = true;
        self.search.replace |= replace;
        self.search.query.update(cx, |input, cx| {
            input.select_all(cx);
            input.focus.focus(window, cx);
        });
        cx.notify();
    }

    pub fn navigate_search(&mut self, previous: bool, cx: &mut Context<Self>) {
        self.finish_lines(cx);
        self.search_navigate(previous, false, cx);
    }

    pub fn can_navigate_search(&self) -> bool {
        self.search.open && self.search.ready && !self.search.matches.is_empty()
    }

    pub(crate) fn search_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let command = key.modifiers.control || key.modifiers.platform;
        if !self.search.open {
            return false;
        }
        let in_query = self.search.query.read(cx).focus.is_focused(window);
        let in_replace = self.search.replacement.read(cx).focus.is_focused(window);
        if self.search.vim_prompt.is_some() && in_query && key.key == "enter" {
            self.submit_vim_search(cx);
            self.focus.focus(window, cx);
            return true;
        }
        match key.key.as_str() {
            "escape" => {
                let document_vim = self.search.vim_results && !in_query && !in_replace;
                self.cancel_vim_search(cx);
                self.search.open = false;
                self.reset_search_results();
                self.focus.focus(window, cx);
                if document_vim {
                    cx.notify();
                    return false;
                }
            }
            "enter" if in_query || in_replace => {
                if in_replace {
                    self.replace_search(command, cx);
                } else {
                    self.search_navigate(key.modifiers.shift, false, cx);
                }
            }
            "tab" if in_query || in_replace => {
                if self.search.replace && in_query {
                    self.search
                        .replacement
                        .read(cx)
                        .focus
                        .clone()
                        .focus(window, cx);
                } else {
                    self.search.query.read(cx).focus.clone().focus(window, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(crate) fn search_highlights(
        &self,
        visible: Range<usize>,
    ) -> impl Iterator<Item = &Range<usize>> {
        let valid = self.search.open
            && self.search.ready
            && self.search.requested.as_ref().map(|k| k.0) == Some(self.buffer.snapshot().revision);
        let start = self
            .search
            .matches
            .partition_point(|m| m.bytes.end < visible.start);
        self.search.matches[start..]
            .iter()
            .take_while(move |m| m.bytes.start <= visible.end)
            .filter(move |_| valid)
            .map(|m| &m.bytes)
    }

    pub(crate) fn search_bar(
        &self,
        pane_width: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.search.open {
            return None;
        }
        use crate::search_layout as controls;
        use ui::{ICON_BUTTON_SIZE, Icon, icon_button};
        let theme = theme::theme(cx);
        // Zed reserves a common action column for both rows. Shrink it only
        // when this pane (not the whole window) cannot fit a usable input.
        let compact = pane_width < ui::scaled(520., cx);
        let stacked = pane_width < ui::scaled(200., cx);
        let action_width = ui::scaled(
            if compact {
                controls::COMPACT_ACTION_WIDTH
            } else {
                controls::ACTION_WIDTH
            },
            cx,
        );
        let available = self.search.ready
            && self.search.error.is_none()
            && !self.search.matches.is_empty()
            && !self.loading;
        let no_matches = self.search.ready
            && self.search.matches.is_empty()
            && self.search.query.read(cx).text.len_chars() != 0;
        self.search.query.update(cx, |input, cx| {
            let error = no_matches || self.search.error.is_some();
            if input.error != error {
                input.error = error;
                cx.notify();
            }
        });
        let button = |id, icon, tooltip, selected, disabled| {
            icon_button(id, icon, tooltip, selected, disabled, &theme)
        };
        let input = |id: &'static str, error: bool| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex()
                .items_center()
                .flex_1()
                .min_w_0()
                .max_w(ui::u(1200.))
                .h(ui::u(controls::INPUT_HEIGHT))
                .when(stacked, |input| {
                    input
                        .h_auto()
                        .w_full()
                        .flex_none()
                        .flex_col()
                        .items_stretch()
                        .py_1()
                })
                .pl_2()
                .pr_1()
                .border_1()
                .border_color(rgb(if error { theme.caution } else { theme.border }))
                .rounded_md()
        };
        let count = if self.search.ready {
            format!(
                "{}/{}",
                self.search_current().map_or(0, |i| i + 1),
                self.search.matches.len()
            )
        } else {
            "…".into()
        };
        let options = [
            (
                "search-case",
                SearchMatchOption::Case,
                self.search.options.case,
                (|query: &mut Query| query.case = !query.case) as fn(&mut Query),
            ),
            (
                "search-word",
                SearchMatchOption::Word,
                self.search.options.word,
                |query| query.word = !query.word,
            ),
            (
                "search-regex",
                SearchMatchOption::Regex,
                self.search.options.regex,
                |query| query.regex = !query.regex,
            ),
        ];
        let query = input("search-query-container", self.search.error.is_some())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, _, window, cx| {
                    e.search.query.read(cx).focus.clone().focus(window, cx);
                }),
            )
            .child(self.search.query.clone())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_1()
                    .when(stacked, |flags| flags.flex_wrap())
                    .children(options.map(|(id, option, selected, toggle)| {
                        option.button(id, selected, &theme).on_click(cx.listener(
                            move |e, _, window, cx| {
                                toggle(&mut e.search.options);
                                e.search.query.read(cx).focus.clone().focus(window, cx);
                                cx.notify();
                            },
                        ))
                    })),
            );
        let actions = div()
            .relative()
            .flex()
            .items_center()
            .flex_none()
            .w(action_width)
            .when(!compact, |el| el.gap_1())
            .child(
                button(
                    "toggle-replace",
                    Icon::Replace,
                    if cfg!(target_os = "macos") {
                        i18n::t!("search.toggle_mac")
                    } else {
                        i18n::t!("search.toggle")
                    },
                    self.search.replace,
                    false,
                )
                .on_click(cx.listener(|e, _, window, cx| {
                    e.search.replace = !e.search.replace;
                    e.search.query.read(cx).focus.clone().focus(window, cx);
                    cx.notify();
                })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .when(!compact, |el| {
                        el.ml_2()
                            .pl_2()
                            .border_l_1()
                            .border_color(rgb(theme.border_variant))
                    })
                    .child(
                        button(
                            "search-prev",
                            Icon::ChevronLeft,
                            i18n::t!("search.previous"),
                            false,
                            !available,
                        )
                        .when(available, |el| {
                            el.on_click(cx.listener(|e, _, window, cx| {
                                e.search.query.read(cx).focus.clone().focus(window, cx);
                                e.search_navigate(true, false, cx);
                            }))
                        }),
                    )
                    .child(
                        button(
                            "search-next",
                            Icon::ChevronRight,
                            i18n::t!("search.next"),
                            false,
                            !available,
                        )
                        .when(available, |el| {
                            el.on_click(cx.listener(|e, _, window, cx| {
                                e.search.query.read(cx).focus.clone().focus(window, cx);
                                e.search_navigate(false, false, cx);
                            }))
                        }),
                    )
                    .when(!compact, |el| {
                        el.child(
                            div()
                                .id("search-count")
                                .debug_selector(|| "search-count".into())
                                .ml_2()
                                .min_w(ui::u(40.))
                                .h(ui::u(ICON_BUTTON_SIZE))
                                .flex()
                                .items_center()
                                .font(ui::font(cx))
                                .text_size(ui::u(12.))
                                .line_height(ui::u(ICON_BUTTON_SIZE))
                                .text_color(rgb(if available { theme.text } else { theme.muted }))
                                .child(count),
                        )
                    }),
            )
            .child(
                div().absolute().right_0().child(
                    button(
                        "search-close",
                        Icon::Close,
                        i18n::t!("search.close"),
                        false,
                        false,
                    )
                    .on_click(cx.listener(|e, _, window, cx| {
                        e.cancel_vim_search(cx);
                        e.search.open = false;
                        e.reset_search_results();
                        e.focus.focus(window, cx);
                        cx.notify();
                    })),
                ),
            );
        Some(
            div()
                .id("search-bar")
                .debug_selector(|| "search-bar".into())
                .flex_none()
                .max_h(relative(0.6))
                .overflow_y_scroll()
                .px_2()
                .py(ui::u(6.))
                .flex()
                .flex_col()
                .gap_2()
                .border_b_1()
                .border_color(rgb(theme.border_variant))
                .bg(rgb(theme.background))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(stacked, |row| row.flex_col().items_stretch())
                        .child(query)
                        .child(actions),
                )
                .children(self.search.error.as_ref().map(|error| {
                    div()
                        .id("search-error")
                        .debug_selector(|| "search-error".into())
                        .ml_2()
                        .text_size(ui::u(12.))
                        .text_color(rgb(theme.caution))
                        .max_h(ui::u(60.))
                        .overflow_y_scroll()
                        .child(error.clone())
                }))
                .when(self.search.replace, |bar| {
                    bar.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(stacked, |row| row.flex_col().items_stretch())
                            .child(
                                input("search-replacement-container", false)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|e, _, window, cx| {
                                            e.search
                                                .replacement
                                                .read(cx)
                                                .focus
                                                .clone()
                                                .focus(window, cx);
                                        }),
                                    )
                                    .child(self.search.replacement.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .flex_none()
                                    .w(action_width)
                                    .child(
                                        button(
                                            "replace-next",
                                            Icon::ReplaceNext,
                                            i18n::t!("search.replace_current"),
                                            false,
                                            !available,
                                        )
                                        .when(
                                            available,
                                            |el| {
                                                el.on_click(cx.listener(|e, _, window, cx| {
                                                    e.search
                                                        .replacement
                                                        .read(cx)
                                                        .focus
                                                        .clone()
                                                        .focus(window, cx);
                                                    e.replace_search(false, cx);
                                                }))
                                            },
                                        ),
                                    )
                                    .child(
                                        button(
                                            "replace-all",
                                            Icon::ReplaceAll,
                                            i18n::t!("search.replace_all"),
                                            false,
                                            !available,
                                        )
                                        .when(
                                            available,
                                            |el| {
                                                el.on_click(cx.listener(|e, _, window, cx| {
                                                    e.search
                                                        .replacement
                                                        .read(cx)
                                                        .focus
                                                        .clone()
                                                        .focus(window, cx);
                                                    e.replace_search(true, cx);
                                                }))
                                            },
                                        ),
                                    ),
                            ),
                    )
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Query, find};
    use crate::Editor;
    use gpui::AppContext;

    fn ready(editor: &mut Editor, cx: &mut gpui::Context<Editor>, query: Query) {
        editor.search.open = true;
        editor
            .search
            .query
            .update(cx, |input, cx| input.set(&query.text, cx));
        editor
            .search
            .replacement
            .update(cx, |input, cx| input.set(&query.replacement, cx));
        editor.search.options = query.clone();
        editor.search.matches = find(&editor.buffer.rope().to_string(), &query).unwrap();
        editor.search.requested = Some((editor.buffer.snapshot().revision, query));
        editor.search.ready = true;
    }

    #[gpui::test]
    fn find_and_replace_publish_ime_selection_to_the_shared_caret(cx: &mut gpui::TestAppContext) {
        use crate::cursor::Owner;
        use gpui::EntityInputHandler;

        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, "正文", cx);
            window.focus(&editor.focus, cx);
            editor
        });
        let (query, replacement) = editor.read_with(visual, |e, _| {
            (e.search.query.clone(), e.search.replacement.clone())
        });
        for (key, field, owner) in [
            ("ctrl-h", query, Owner::Find),
            ("tab", replacement, Owner::Replace),
        ] {
            visual.simulate_keystrokes(key);
            visual.update(|window, cx| {
                field.update(cx, |input, cx| {
                    input.replace_and_mark_text_in_range(None, "中🦀文", Some(1..3), window, cx);
                });
            });
            // While composing, Escape belongs to the IME, not the search bar.
            visual.simulate_keystrokes("escape");
            visual.update(|window, cx| {
                let target = editor.read(cx).cursor_targets.focused(window).unwrap();
                assert!(target.activity.owner == owner && target.activity.composing);
                assert_eq!((target.activity.anchor, target.activity.cursor), (1, 2));
                field.update(cx, |input, cx| {
                    assert_eq!(target.activity.revision, input.revision());
                    let ime = input
                        .bounds_for_range(3..3, target.viewport.bounds, window, cx)
                        .unwrap();
                    assert_eq!(target.position.unwrap().x, ime.origin.x);
                    input.replace_text_in_range(None, "中文", window, cx);
                });
            });
            visual.run_until_parked();
            visual.update(|window, cx| {
                let target = editor.read(cx).cursor_targets.focused(window).unwrap();
                assert!(target.activity.owner == owner && !target.activity.composing);
                assert_eq!((target.activity.anchor, target.activity.cursor), (2, 2));
            });
        }
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            let e = editor.read(cx);
            assert!(e.focus.is_focused(window));
            assert_eq!(e.buffer.rope().to_string(), "正文");
        });
    }

    #[gpui::test]
    fn vim_search_preview_is_reversible_and_stale_operators_cannot_edit(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut e = Editor::with_contents(None, "zero one two one", cx);
            e.source_mode = true;
            e.vim.set_mode(Some(::vim::Mode::Normal));
            window.focus(&e.focus, cx);
            e
        });
        visual.simulate_keystrokes("/");
        visual.simulate_input("one");
        visual.run_until_parked();
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!(e.cursor, 5);
            assert!(e.search.query.read(cx).text == "one");
        });
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("[");
        visual.run_until_parked();
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!(e.cursor, 0);
            assert!(e.search.error.is_some());
        });
        visual.simulate_keystrokes("escape d /");
        visual.simulate_input("one");
        visual.update(|_, cx| {
            editor.update(cx, |e, cx| {
                e.replace_user(0..0, "new ", cx);
            })
        });
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            let e = editor.read(cx);
            assert_eq!(e.buffer.rope().to_string(), "new zero one two one");
            assert_eq!(e.vim.mode(), Some(::vim::Mode::Normal));
        });
    }

    #[gpui::test]
    fn toolbar_stays_in_document_pane_and_aligns_both_rows(cx: &mut gpui::TestAppContext) {
        use gpui::{IntoElement, MouseButton, point, px, size};
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            Editor::with_contents(None, "# Heading\n\nalpha beta alpha", cx)
        });
        for mode in [theme::ThemeMode::Dark, theme::ThemeMode::Light] {
            visual.update(|_, cx| theme::set_mode(mode, cx));
            for width in [1440., 800., 480.] {
                visual.simulate_resize(size(px(width), px(600.)));
                editor.update(visual, |editor, _| editor.search.open = false);
                for _ in 0..2 {
                    visual.draw(point(px(0.), px(0.)), size(px(width), px(600.)), |_, _| {
                        editor.clone().into_any_element()
                    });
                }
                let outline = visual.debug_bounds("outline-card").unwrap();
                editor.update(visual, |editor, cx| {
                    ready(
                        editor,
                        cx,
                        Query {
                            text: "alpha".into(),
                            ..Query::default()
                        },
                    );
                    editor.search.replace = true;
                });
                visual.draw(point(px(0.), px(0.)), size(px(width), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                assert_eq!(outline, visual.debug_bounds("outline-card").unwrap());
                let card = visual.debug_bounds("editor-card").unwrap();
                let bar = visual.debug_bounds("search-bar").unwrap();
                let query = visual.debug_bounds("search-query-container").unwrap();
                let replace = visual.debug_bounds("search-replacement-container").unwrap();
                assert_eq!(bar.left(), card.left() + px(1.));
                assert_eq!(bar.top(), card.top() + px(1.));
                assert_eq!(query.left(), replace.left());
                assert_eq!(query.right(), replace.right());
                assert_eq!(query.size.height, px(32.));
                assert_eq!(replace.size.height, px(32.));
                assert_eq!(replace.top() - query.bottom(), px(8.));
                for selector in ["search-case", "search-word", "search-regex"] {
                    let button = visual.debug_bounds(selector).unwrap();
                    assert!(button.left() >= query.left() && button.right() <= query.right());
                    assert_eq!(button.size, size(px(20.), px(20.)));
                }
                let toggle = visual.debug_bounds("toggle-replace").unwrap();
                let replace_next = visual.debug_bounds("replace-next").unwrap();
                assert_eq!(toggle.left(), replace_next.left());
                if width >= 800. {
                    let count = visual.debug_bounds("search-count").unwrap();
                    assert_eq!(count.size.height, px(20.));
                    assert_eq!(count.center().y, query.center().y);
                    for selector in [
                        "search-prev",
                        "search-next",
                        "search-close",
                        "toggle-replace",
                    ] {
                        assert_eq!(
                            count.center().y,
                            visual.debug_bounds(selector).unwrap().center().y
                        );
                    }
                }
                let close = visual.debug_bounds("search-close").unwrap();
                assert!(close.right() <= bar.right());
                assert!(close.left() >= visual.debug_bounds("search-next").unwrap().right());
                assert!(visual.debug_bounds("document-surface").unwrap().top() > bar.bottom());
                let case = visual.debug_bounds("search-case").unwrap();
                visual.simulate_mouse_down(case.center(), MouseButton::Left, Default::default());
                visual.simulate_mouse_up(case.center(), MouseButton::Left, Default::default());
                visual.update(|window, cx| {
                    let editor = editor.read(cx);
                    assert!(editor.search.options.case);
                    assert!(editor.search.query.read(cx).focus.is_focused(window));
                });
            }
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn replace_all_preserves_comment_between_disjoint_matches(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("two.md");
        let source = "x 🦀 x";
        std::fs::write(&path, source).unwrap();
        let mut review = note_comments::Review::default();
        review
            .add(
                &text::Rope::from_str(source),
                2..6,
                note_comments::Comment::local("keep".into()),
            )
            .unwrap();
        note_comments::storage::write(&note_comments::storage::path_for(&path), &review, None)
            .unwrap();
        let editor = cx.new(|cx| Editor::new(Some(path), cx));
        cx.run_until_parked();
        editor.update(cx, |editor, cx| {
            ready(
                editor,
                cx,
                Query {
                    text: "x".into(),
                    replacement: "中文".into(),
                    ..Query::default()
                },
            );
            editor.replace_search(true, cx);
            assert_eq!(editor.comments.highlights(0..20).first(), Some(&(7..11)));
            editor.history_step(false, false, cx);
            assert_eq!(editor.comments.highlights(0..20).first(), Some(&(2..6)));
        });
    }

    #[gpui::test]
    fn replace_all_is_one_raw_transaction_and_stale_results_cannot_edit(
        cx: &mut gpui::TestAppContext,
    ) {
        let editor = cx.new(|cx| Editor::with_contents(None, "中 🦀 中\r\n", cx));
        editor.update(cx, |editor, cx| {
            ready(
                editor,
                cx,
                Query {
                    text: "中".into(),
                    replacement: "```".into(),
                    ..Query::default()
                },
            );
            editor.replace_search(true, cx);
            assert_eq!(editor.buffer.rope().to_string(), "``` 🦀 ```\r\n");
            assert!(editor.buffer.undo());
            assert_eq!(editor.buffer.rope().to_string(), "中 🦀 中\r\n");
            assert!(editor.buffer.redo());
            assert_eq!(editor.buffer.rope().to_string(), "``` 🦀 ```\r\n");
            let revision = editor.buffer.snapshot().revision;
            editor.replace_search(true, cx);
            assert_eq!(editor.buffer.snapshot().revision, revision);
        });
    }

    #[gpui::test]
    fn navigation_wraps_and_zero_width_replace_advances(cx: &mut gpui::TestAppContext) {
        let editor = cx.new(|cx| Editor::with_contents(None, "中 x 中", cx));
        editor.update(cx, |editor, cx| {
            ready(
                editor,
                cx,
                Query {
                    text: "中".into(),
                    ..Query::default()
                },
            );
            editor.search_navigate(false, true, cx);
            assert_eq!(editor.selection(), 0..1);
            editor.search_navigate(true, false, cx);
            assert_eq!(editor.selection(), 4..5);
            editor.search_navigate(false, false, cx);
            assert_eq!(editor.selection(), 0..1);
            ready(
                editor,
                cx,
                Query {
                    text: r"\b".into(),
                    regex: true,
                    ..Query::default()
                },
            );
            editor.anchor = 0;
            editor.cursor = 0;
            editor.replace_search(false, cx);
            assert_eq!(editor.cursor, 1);
            assert_eq!(editor.buffer.rope().to_string(), "中 x 中");
        });
    }

    #[gpui::test]
    fn query_changes_clear_old_match_before_and_after_async_results(cx: &mut gpui::TestAppContext) {
        for (query, regex, expected) in [
            ("all", false, 1..1),
            ("", false, 1..1),
            ("[", true, 1..1),
            ("hello", false, 0..5),
        ] {
            let editor = cx.new(|cx| Editor::with_contents(None, "hello", cx));
            editor.update(cx, |editor, cx| {
                ready(
                    editor,
                    cx,
                    Query {
                        text: "ell".into(),
                        ..Query::default()
                    },
                );
                editor.search_navigate(false, true, cx);
                assert_eq!(editor.selection(), 1..4);
                editor
                    .search
                    .query
                    .update(cx, |input, cx| input.set(query, cx));
                editor.search.options.regex = regex;
                editor.refresh_search(cx);
                assert!(editor.selection().is_empty());
                assert!(editor.search.matches.is_empty());
            });
            cx.run_until_parked();
            editor.update(cx, |editor, _| {
                assert!(editor.search.ready);
                assert_eq!(editor.selection(), expected);
                assert_eq!(editor.search.error.is_some(), regex);
                assert_eq!(editor.buffer.rope().to_string(), "hello");
            });
        }
    }

    #[gpui::test]
    fn replacement_edits_and_manual_selections_are_not_cleared(cx: &mut gpui::TestAppContext) {
        let editor = cx.new(|cx| Editor::with_contents(None, "hello", cx));
        editor.update(cx, |editor, cx| {
            ready(
                editor,
                cx,
                Query {
                    text: "ell".into(),
                    ..Query::default()
                },
            );
            editor.search_navigate(false, true, cx);
            editor
                .search
                .replacement
                .update(cx, |input, cx| input.set("other", cx));
            editor.refresh_search(cx);
            assert_eq!(editor.selection(), 1..4);
        });
        cx.run_until_parked();
        editor.update(cx, |editor, cx| {
            assert_eq!(editor.selection(), 1..4);
            // A user-created selection must survive a subsequent failed search.
            editor.anchor = 0;
            editor.cursor = 5;
            editor
                .search
                .query
                .update(cx, |input, cx| input.set("all", cx));
            editor.refresh_search(cx);
            assert_eq!(editor.selection(), 0..5);
        });
        cx.run_until_parked();
        editor.update(cx, |editor, _| assert_eq!(editor.selection(), 0..5));
    }

    #[test]
    fn unicode_case_word_and_literal_replacement() {
        let query = Query {
            text: "café".into(),
            replacement: "$1".into(),
            word: true,
            ..Query::default()
        };
        let matches = find("中 CAFÉ caféine café", &query).unwrap();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].bytes, 4..9);
        assert_eq!(matches[0].replacement, "$1");
        assert_eq!(
            find(
                "CAFÉ café",
                &Query {
                    case: true,
                    ..query
                }
            )
            .unwrap()
            .len(),
            1
        );
    }
    #[test]
    fn regex_captures_zero_width_and_errors() {
        let query = Query {
            text: r"(?P<word>中|🦀)".into(),
            replacement: "${word}!".into(),
            regex: true,
            ..Query::default()
        };
        let matches = find("中🦀", &query).unwrap();
        assert_eq!(matches[1].bytes, 3..7);
        assert_eq!(matches[1].replacement, "🦀!");
        assert_eq!(
            find(
                "中\n🦀",
                &Query {
                    text: "^".into(),
                    ..query.clone()
                }
            )
            .unwrap()
            .len(),
            2
        );
        assert!(
            find(
                "",
                &Query {
                    text: "[".into(),
                    ..query
                }
            )
            .is_err()
        );
        assert!(find("abc", &Query::default()).unwrap().is_empty());
    }
}
