//! One caret per plain line. Keep the common character column separate from
//! the line index so moving horizontally and painting don't expand the set.
use super::*;
use ::vim::Motion;

const MIN_LINES: usize = 256;
const BACKGROUND_LINES: usize = 8192;

#[derive(Clone, Copy)]
struct Row {
    start: usize,
    // Both lengths include trailing spaces but exclude the line ending.
    len: usize,
    byte_start: usize,
    bytes: usize,
}

impl Row {
    fn byte_at(self, column: usize, rope: &Rope) -> usize {
        if column == self.len {
            self.byte_start + self.bytes
        } else if self.len == self.bytes || column == 0 {
            self.byte_start + column
        } else {
            rope.char_to_byte(self.start + column)
        }
    }
}

#[derive(Clone)]
enum Column {
    Start(usize),
    End(usize),
    // Normal motions can hit the opposite edge on only the shortest rows.
    // Rows of equal length still agree, even after reversing direction.
    ByLength(Arc<Vec<usize>>),
}

impl Column {
    fn at(&self, len: usize) -> usize {
        match self {
            Self::Start(n) => *n,
            Self::End(n) => len - n,
            Self::ByLength(columns) => columns[len],
        }
    }
}

#[derive(Clone)]
pub(super) struct Lines {
    first_row: usize,
    rows: Arc<Vec<Row>>,
    active: Range<usize>,
    // Merging upward keeps the top ID unless it converges with the primary.
    // All other secondary IDs remain consecutive, skipping the primary.
    top_id: u64,
    id_base: u64,
    primary: usize,
    column: Column,
    min_len: usize,
    max_len: usize,
    // Lower bound on the leading run that can survive a deletion at column zero.
    leading: usize,
    numeric_start: bool,
    has_period: bool,
}

impl Lines {
    fn head(&self, i: usize) -> usize {
        let row = self.rows[self.active.start + i];
        row.start + self.column.at(row.len)
    }

    fn shift(&mut self, right: bool, count: usize, insert: bool) -> bool {
        let at = self.column.at(self.min_len);
        // Insert arrows may cross a newline. Normal motions stop on the
        // last glyph, even for a count larger than the remaining distance.
        let available = if right { self.min_len - at } else { at };
        if insert && count > available {
            return false;
        }
        let end_margin = usize::from(!insert);
        self.column = match self.column {
            Column::Start(n) if !right => Column::Start(n.saturating_sub(count)),
            Column::Start(n) if n.saturating_add(count) <= self.min_len - end_margin => {
                Column::Start(n + count)
            }
            Column::End(n) if right => Column::End(n.saturating_sub(count).max(end_margin)),
            Column::End(n) if n.saturating_add(count) <= self.min_len => Column::End(n + count),
            _ => {
                // Bounded by ROW_CHARS, independent of the number of carets.
                let mut columns = vec![0; self.max_len + 1];
                for (len, col) in columns.iter_mut().enumerate().skip(self.min_len) {
                    let old = self.column.at(len);
                    *col = if right {
                        old.saturating_add(count).min(len - end_margin)
                    } else {
                        old.saturating_sub(count)
                    };
                }
                Column::ByLength(Arc::new(columns))
            }
        };
        true
    }

    fn secondary(&self, i: usize, goal: Option<usize>) -> Endpoints {
        debug_assert_ne!(i, self.primary);
        Endpoints {
            id: if i == 0 {
                self.top_id
            } else {
                self.id_base + (i - usize::from(i > self.primary)) as u64
            },
            goal,
            ..Endpoints::caret(self.head(i))
        }
    }

    pub(super) fn additional(
        &self,
        goal: Option<usize>,
    ) -> impl ExactSizeIterator<Item = Cursor> + '_ {
        (0..self.active.len() - 1).map(move |rank| {
            let endpoints = self.secondary(rank + usize::from(rank >= self.primary), goal);
            Cursor {
                range: endpoints.head..endpoints.head,
                endpoints,
            }
        })
    }
}

// This proof is local to dense line editing. The general Markdown fast
// paths still rely on ASCII and their stricter first/last byte checks.
// Each accepted scalar is a complete grapheme even after concatenation.
fn word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || han(ch)
}

fn han(ch: char) -> bool {
    matches!(ch, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}')
}

fn literal(ch: char) -> bool {
    crate::editing::plain_ascii(ch) || han(ch) || ",.:;!?-+/%，。：；！？、".contains(ch)
}

impl Editor {
    pub(super) fn compact_lines(&self) -> Option<&Lines> {
        match &self.multi_cursor.cursors {
            CursorSet::Compact(lines) => Some(lines),
            CursorSet::Explicit(_) => None,
        }
    }

    pub(crate) fn cursor_rank_and_count(&self) -> (usize, usize) {
        if let Some(lines) = self.compact_lines() {
            return (lines.primary, lines.active.len());
        }
        let others = self.explicit_cursors();
        let start = self.selection().start;
        (
            others.partition_point(|entry| entry.range.start < start),
            others.len() + 1,
        )
    }

    pub(super) fn begin_lines(&mut self, edge: InsertPosition, cx: &mut Context<Self>) -> bool {
        if !matches!(edge, InsertPosition::First | InsertPosition::End)
            || self.has_multi_cursor()
            || self.vim.mode() != Some(Mode::VisualLine)
            || self.embedded.is_some()
            || !self.folded_sections.is_empty()
            || self.pending_fence.is_some()
            || self.preview_edit.is_some()
            || !self.autoclose.1.is_empty()
        {
            return false;
        }
        let snapshot = self.buffer.snapshot();
        let rope = &snapshot.rope;
        let first = rope.char_to_line(self.anchor.min(self.cursor));
        let last = rope.char_to_line(self.anchor.max(self.cursor));
        let count = last - first + 1;
        if count < MIN_LINES {
            return false;
        }
        let start = rope.line_to_byte(first);
        let end = rope.line_to_byte(last + 1);
        // For a whole document the literal checks below rule out enclosing
        // blocks on their own, even while an earlier edit is being parsed.
        if (start != 0 || end != rope.len_bytes())
            && let Some(worker) = &self.worker
            && !worker.contains_prose(&snapshot, start..end)
        {
            return false;
        }
        let mut rows = Vec::with_capacity(count);
        let mut byte = start;
        let mut scalar = rope.line_to_char(first);
        let mut min_len = usize::MAX;
        let mut max_len = 0;
        let mut leading = usize::MAX;
        let mut numeric_start = false;
        let mut has_period = false;
        let mut previous = None;
        for line in rope.lines_at(first).take(count) {
            if line.len_chars() > language::ROW_CHARS {
                return false;
            }
            let source = std::borrow::Cow::from(line);
            // Markdown also exposes trailing spaces as real caret stops.
            // In particular, gA must append *after* both hard-break spaces.
            let body = source.trim_end_matches(['\r', '\n']);
            let len = line.len_chars() - (source.len() - body.len());
            // Repeated rows have the same syntax proof. Retain only the
            // previous slice; no per-line strings survive this scan.
            if previous.as_ref() != Some(&source) {
                if !body.starts_with(word_char) || !body.chars().all(literal) {
                    return false;
                }
                leading = leading.min(body.chars().take_while(|&ch| word_char(ch)).count());
                numeric_start |= body.as_bytes()[0].is_ascii_digit();
                has_period |= body.contains('.');
            }
            rows.push(Row {
                start: scalar,
                len,
                byte_start: byte,
                bytes: body.len(),
            });
            byte += line.len_bytes();
            scalar += line.len_chars();
            min_len = min_len.min(len);
            max_len = max_len.max(line.len_chars());
            previous = Some(source);
        }
        // Avoid introducing or removing ordered-list markers such as "1. ".
        if self.is_markdown() && numeric_start && has_period {
            return false;
        }
        let primary = rope.char_to_line(self.cursor) - first;
        let first_id = self.multi_cursor.ids.reserve(count - 1);
        let lines = Lines {
            first_row: first,
            rows: Arc::new(rows),
            active: 0..count,
            top_id: first_id,
            id_base: first_id,
            primary,
            column: if edge == InsertPosition::End {
                Column::End(0)
            } else {
                Column::Start(0)
            },
            min_len,
            max_len,
            leading,
            numeric_start,
            has_period,
        };
        self.begin_vim_change(::vim::Command::InsertOnSelectedLines(edge));
        self.vim.set_mode(Some(Mode::Insert));
        self.install_lines(lines, None);
        self.cursor_set_changed(true, cx);
        true
    }

    fn install_lines(&mut self, lines: Lines, goal: Option<usize>) {
        self.cursor = lines.head(lines.primary);
        self.anchor = self.cursor;
        self.multi_cursor.primary_goal = goal;
        self.multi_cursor.epoch = self.multi_cursor.epoch.wrapping_add(1);
        self.multi_cursor.cursors = CursorSet::Compact(lines);
    }

    #[cfg(test)]
    pub(crate) fn unexpanded_heads(&self) -> impl Iterator<Item = usize> + '_ {
        self.compact_lines()
            .into_iter()
            .flat_map(|lines| lines.additional(None).map(|c| c.endpoints.head))
    }

    pub(crate) fn caret_rows(&self) -> Option<Range<usize>> {
        let lines = self.compact_lines()?;
        let start = lines.first_row + lines.active.start;
        Some(start..start + lines.active.len())
    }

    /// A single dd at every compact caret deletes one contiguous run. Keep
    /// the original per-line clipboard parts without looking up each caret.
    pub(crate) fn delete_caret_lines(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(lines) = self.compact_lines() else {
            return false;
        };
        if self.code_language.is_some() || lines.active.len() < 2 {
            return false;
        }
        let active = &lines.rows[lines.active.clone()];
        let rope = self.buffer.rope();
        let range = active[0].start..rope.line_to_char(lines.first_row + lines.active.end);
        let text = rope.slice(range.clone()).to_string();
        let mut ranges = Vec::with_capacity(active.len());
        let mut start = 0;
        for row in &active[1..] {
            let end = row.byte_start - active[0].byte_start;
            ranges.push(start..end);
            start = end;
        }
        ranges.push(start..text.len());
        cx.write_to_clipboard(RegisterText { text, ranges }.finish(Some(LINE_REGISTER)));

        // At EOF the preceding newline for the last caret is already inside
        // the run. Don't consume another one before the first caret.
        self.apply_cursor_edits(vec![CursorEdit::replace(range, String::new())], false, cx);
        true
    }

    pub(crate) fn secondary_on_row(
        &self,
        row: usize,
        start: usize,
        end: usize,
    ) -> impl Iterator<Item = Endpoints> + '_ {
        let lines = self.compact_lines();
        let one = lines.and_then(|lines| {
            let i = row.checked_sub(lines.first_row + lines.active.start)?;
            (i < lines.active.len() && i != lines.primary)
                .then(|| lines.secondary(i, self.multi_cursor.primary_goal))
        });
        let additional = self.explicit_cursors();
        let first = additional.partition_point(|cursor| cursor.endpoints.head < start);
        one.into_iter()
            .chain(additional[first..].iter().map(|c| c.endpoints))
            .skip_while(move |e| e.head < start)
            .take_while(move |e| e.head <= end)
    }

    pub(crate) fn move_lines(
        &mut self,
        motion: Motion,
        count: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(mut lines) = self.compact_lines().cloned() else {
            return false;
        };
        let insert = self.vim.mode() == Some(Mode::Insert);
        if !insert && self.vim.mode() != Some(Mode::Normal) {
            return false;
        }
        let mut goal = None;
        match motion {
            // A counted $ can change rows and merge carets. Plain 0 and $
            // only reset the shared column, even after rows hit different edges.
            Motion::Start | Motion::End if !insert && count == 1 => {
                lines.column = if motion == Motion::Start {
                    Column::Start(0)
                } else {
                    Column::End(1)
                };
            }
            Motion::Left | Motion::Right => {
                if !lines.shift(motion == Motion::Right, count, insert) {
                    return false;
                }
                if insert {
                    self.finish_vim_change();
                }
            }
            Motion::Up | Motion::Down
                if !insert
                    && count == 1
                    && matches!(lines.column, Column::Start(0))
                    && lines.active.len() > 2 =>
            {
                let down = motion == Motion::Down;
                let rows = self.caret_rows().unwrap();
                // A wrapped line can stop inside its own row. Defer to the
                // display motion if the painted geometry disagrees.
                if !self.source_mode
                    && self.painted.iter().any(|p| {
                        rows.contains(&p.row)
                            && self
                                .painted_vertical_from(
                                    lines.head(p.row - rows.start),
                                    down,
                                    &mut None,
                                )
                                .is_some_and(|at| {
                                    let expected = if down {
                                        (p.row + 1).min(self.buffer.rope().len_lines() - 1)
                                    } else {
                                        p.row.saturating_sub(1)
                                    };
                                    at != self.buffer.rope().line_to_char(expected)
                                })
                    })
                {
                    return false;
                }
                if down && lines.active.end < lines.rows.len() {
                    lines.active.start += 1;
                    lines.active.end += 1;
                } else if !down && lines.active.start > 0 {
                    lines.active.start -= 1;
                    lines.active.end -= 1;
                } else if !down && rows.start == 0 {
                    // The top two carets converge. Preserve the primary ID.
                    lines.id_base += 1;
                    lines.primary = lines.primary.saturating_sub(1);
                    lines.active.end -= 1;
                } else if down && rows.end == self.buffer.rope().len_lines() {
                    lines.active.start += 1;
                    lines.primary = lines.primary.min(lines.active.len() - 1);
                } else {
                    return false;
                }
                goal = Some(0);
            }
            _ => return false,
        }
        self.install_lines(lines, goal);
        self.cursor_set_changed(true, cx);
        true
    }

    pub(super) fn reenter_lines(&mut self, edge: InsertPosition, cx: &mut Context<Self>) -> bool {
        if self.vim.mode() != Some(Mode::Normal) || self.code_language.is_some() {
            return false;
        }
        let Some(mut lines) = self.compact_lines().cloned() else {
            return false;
        };
        match edge {
            InsertPosition::First => lines.column = Column::Start(0),
            InsertPosition::End => lines.column = Column::End(0),
            InsertPosition::Cursor => {}
            InsertPosition::After => {
                if !lines.shift(true, 1, true) {
                    return false;
                }
            }
        }
        self.vim.set_mode(Some(Mode::Insert));
        self.install_lines(lines, None);
        self.cursor_set_changed(true, cx);
        true
    }

    pub(super) fn escape_lines(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(mut lines) = self.compact_lines().cloned() else {
            return false;
        };
        lines.shift(false, 1, false);
        self.install_lines(lines, None);
        self.painted.clear();
        self.cursor_set_changed(true, cx);
        true
    }
}

struct Completed {
    batch: text::PreparedBatch,
    selection: Option<text::SelectionState>,
    lines: Lines,
    clipboard: Option<ClipboardItem>,
}

impl Lines {
    // The range is measured from the selected edge. For gA the smaller
    // distance is the right boundary of the edit.
    fn prepare(
        mut self,
        source: text::Snapshot,
        range: Range<usize>,
        replacement: String,
        register: bool,
        save_selection: bool,
    ) -> Completed {
        let selection = save_selection.then(|| {
            let head = self.head(self.primary);
            cursor_selection((head, head), self.additional(None))
        });
        let rows = &self.rows[self.active.clone()];
        let from_end = matches!(self.column, Column::End(_));
        let mut output = RegisterText::default();
        let inserted = replacement.chars().count();
        let delta = inserted as isize - range.len() as isize;
        let mut byte_delta = 0isize;
        let mut updated = Vec::with_capacity(rows.len());
        let batch = source.prepare_batch(
            rows.iter().enumerate().map(|(i, &row)| {
                let column = if from_end {
                    row.len - range.end
                } else {
                    range.start
                };
                let start = row.byte_at(column, &source.rope);
                let end = if range.is_empty() {
                    start
                } else {
                    row.byte_at(column + range.len(), &source.rope)
                };
                // Different rows may delete the same number of characters
                // but a different number of UTF-8 bytes.
                updated.push(Row {
                    start: row.start.saturating_add_signed(delta * i as isize),
                    len: row.len.saturating_add_signed(delta),
                    byte_start: row.byte_start.saturating_add_signed(byte_delta),
                    bytes: row.bytes - (end - start) + replacement.len(),
                });
                byte_delta += replacement.len() as isize - (end - start) as isize;
                (start..end, replacement.as_str())
            }),
            |index, part| {
                if register {
                    output.push(index, [part], Some(CHAR_REGISTER));
                }
            },
        );
        let clipboard = register.then(|| output.finish(Some(CHAR_REGISTER)));
        self.rows = Arc::new(updated);
        self.first_row += self.active.start;
        self.active = 0..self.active.len();
        if from_end {
            self.leading = self.leading.min(self.min_len - range.end);
        } else if range.start <= self.leading {
            let tail = self.leading.saturating_sub(range.end);
            let prefix = replacement.chars().take_while(|&ch| word_char(ch)).count();
            self.leading = range.start + prefix;
            if prefix == inserted {
                self.leading += tail;
            }
        }
        self.min_len = self.min_len.saturating_add_signed(delta);
        self.max_len = self.max_len.saturating_add_signed(delta);
        self.has_period |= replacement.contains('.');
        if !from_end && range.start == 0 {
            self.numeric_start = replacement
                .as_bytes()
                .first()
                .is_none_or(u8::is_ascii_digit);
        }
        self.column = if from_end {
            // After x at EOL, Normal must land on the previous glyph.
            Column::End(range.start.max(usize::from(register)))
        } else {
            Column::Start(range.start + inserted)
        };
        Completed {
            batch,
            selection,
            lines: self,
            clipboard,
        }
    }
}

pub(crate) struct Pending {
    _worker: gpui::Task<()>,
    result: async_channel::Receiver<Completed>,
    queued: String,
    capacity: usize,
}

impl Editor {
    // While a batch is running, combine consecutive literal insertions into
    // the next batch. Other commands must see the preceding edit first.
    pub(crate) fn line_input_queue(&mut self, text: &str) -> Option<&mut String> {
        let pending = self.pending_lines.as_mut()?;
        (self.vim.mode() == Some(Mode::Insert)
            && !text.is_empty()
            && text.len() <= pending.capacity - pending.queued.len()
            && text.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then_some(&mut pending.queued)
    }

    pub(crate) fn edit_lines(
        &mut self,
        value: &str,
        before: usize,
        after: usize,
        register: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(lines) = self.compact_lines() else {
            return false;
        };
        // Mirror both the deletion direction and edge checks for gA.
        let (offset, toward, away) = match lines.column {
            Column::Start(n) => (n, before, after),
            Column::End(n) => {
                // Counted x stops at EOL. Insert-mode Delete can join lines.
                let toward = if register { after.min(n) } else { after };
                (n, toward, before)
            }
            Column::ByLength(_) => return false,
        };
        let Some(start) = offset.checked_sub(toward) else {
            return false;
        };
        let end = offset.saturating_add(away);
        let from_end = matches!(lines.column, Column::End(_));
        let at_start = if from_end {
            end == lines.min_len
        } else {
            start == 0
        };
        let inserted = value.chars().count();
        // Changing the first character can introduce Markdown structure.
        // End-relative edits can reach column zero on just the shortest row.
        if !self.can_add_cursors()
            || self.vim_session.replaying
            || !self.folded_sections.is_empty()
            || !self.autoclose.1.is_empty()
            || (!register && self.vim.mode() != Some(Mode::Insert))
            || end > lines.min_len
            || (at_start && from_end)
            || (at_start && value.is_empty() && end >= lines.leading)
            || (at_start && !value.is_empty() && !value.starts_with(word_char))
            || (self.is_markdown()
                && (lines.has_period || value.contains('.'))
                && (lines.numeric_start
                    || (at_start && value.as_bytes().first().is_none_or(u8::is_ascii_digit))))
            || (!from_end && end == lines.min_len && value.is_empty() && register)
            || (value.is_empty() && start == end)
            || inserted > language::ROW_CHARS - lines.max_len
            || !value.chars().all(literal)
        {
            return false;
        }
        let lines = lines.clone();
        let source = self.buffer.snapshot();
        let save_selection = self.buffer.needs_history_selection();
        let capacity = language::ROW_CHARS - lines.max_len - inserted;
        let background = lines.active.len() >= BACKGROUND_LINES;
        let replacement = value.to_owned();
        let prepare =
            move || lines.prepare(source, start..end, replacement, register, save_selection);
        if !register {
            self.record_vim_input(
                &(self.cursor - before..self.cursor + after),
                value,
                self.cursor - before + inserted,
            );
        }
        self.buffer.begin_group();
        if !background {
            self.publish_lines(prepare(), cx);
        } else {
            // Only the foreground consumes results. A dependent command can
            // take the one message before the normal completion callback runs.
            let (sender, result) = async_channel::bounded(1);
            let worker = cx.background_executor().spawn(async move {
                let _ = sender.send(prepare()).await;
            });
            self.pending_lines = Some(Pending {
                _worker: worker,
                result: result.clone(),
                capacity,
                queued: String::new(),
            });
            cx.spawn(async move |editor, cx| {
                if let Ok(batch) = result.recv().await {
                    editor.update(cx, |e, cx| e.publish_lines(batch, cx)).ok();
                }
            })
            .detach();
            cx.notify();
        }
        true
    }

    pub(crate) fn finish_lines(&mut self, cx: &mut Context<Self>) {
        while let Some(pending) = &self.pending_lines {
            let result = cx
                .foreground_executor()
                .block_on(pending.result.recv())
                .expect("line edit worker stopped");
            self.publish_lines(result, cx);
        }
    }

    fn publish_lines(&mut self, result: Completed, cx: &mut Context<Self>) {
        let pending = self.pending_lines.take();
        let before = self.buffer.snapshot();
        let Some(edits) = self.buffer.commit_batch(result.batch, result.selection) else {
            return;
        };
        if let Some(item) = result.clipboard {
            cx.write_to_clipboard(item);
            self.finish_vim_change();
        }
        self.finish_cursor_edits(
            &before,
            &edits,
            true,
            |e| e.install_lines(result.lines, None),
            cx,
        );
        if let Some(pending) = pending
            && !pending.queued.is_empty()
        {
            self.replace_input_for_cursors(None, &pending.queued, false, None, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BACKGROUND_LINES, MIN_LINES, Mode};
    use crate::{basic_shortcut_tests::focused_editor, selection::wait_for_selection_index};
    use gpui::{EntityInputHandler, px, size};

    #[gpui::test]
    fn compact_carets_preserve_ids_history_and_register(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let prefix = "前🙂\r\n\r\n";
        let source = format!(
            "{prefix}{}\r\n尾",
            "alpha one\r\nbeta two\r\n".repeat(MIN_LINES / 2)
        );
        let (editor, visual) = focused_editor(cx, &source, |e| {
            e.vim.set_mode(Some(Mode::Normal));
            e.cursor = prefix.chars().count();
            e.anchor = e.cursor;
            wait_for_selection_index(e);
        });
        visual.simulate_resize(size(px(900.), px(500.)));
        visual.simulate_keystrokes("v i p g shift-i");
        let ids = editor.read_with(visual, |e, _| {
            assert_eq!(e.caret_rows(), Some(2..2 + MIN_LINES));
            e.cursor_endpoints().map(|e| e.id).collect::<Vec<_>>()
        });
        visual.simulate_input("zy");
        visual.simulate_keystrokes("backspace escape");
        let inserted = source.replace("alpha", "zalpha").replace("beta", "zbeta");
        editor.read_with(visual, |e, _| assert!(e.buffer.rope() == inserted.as_str()));
        visual.simulate_keystrokes("x");
        editor.read_with(visual, |e, cx| {
            assert!(e.buffer.rope() == source.as_str());
            assert!(e.cursor_endpoints().map(|e| e.id).eq(ids));
            for endpoint in e.cursor_endpoints() {
                let rope = e.buffer.rope();
                assert_eq!(
                    endpoint.head,
                    rope.line_to_char(rope.char_to_line(endpoint.head))
                );
            }
            let item = cx.read_from_clipboard().unwrap();
            let text = item.text().unwrap();
            let (kind, ranges) = crate::vim_edit::vim_clipboard_parts(&item, &text);
            assert_eq!(kind, Some(crate::vim_edit::CHAR_REGISTER));
            assert_eq!(ranges.len(), MIN_LINES);
            assert!(ranges.iter().all(|r| &text[r.clone()] == "z"));
        });
        visual.simulate_keystrokes("u");
        editor.read_with(visual, |e, _| assert!(e.buffer.rope() == inserted.as_str()));
        visual.simulate_keystrokes("u");
        editor.read_with(visual, |e, _| assert!(e.buffer.rope() == source.as_str()));
        visual.simulate_keystrokes("ctrl-r ctrl-r");
        editor.read_with(visual, |e, _| {
            assert!(e.buffer.rope() == source.as_str());
            assert_eq!(e.cursor_endpoints().count(), MIN_LINES);
        });
    }

    #[gpui::test]
    fn dd_merges_adjacent_lines_but_keeps_clipboard_parts_and_undo(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "甲行\r\nbeta\n".repeat(MIN_LINES / 2);
        let source = source.trim_end();
        for explicit in [false, true] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.source_mode = true;
                e.vim.set_mode(Some(Mode::Normal));
                wait_for_selection_index(e);
            });
            // Moving down merges the last two carets and leaves row zero intact.
            visual.simulate_keystrokes("v i p g shift-i escape j");
            let before = editor.update(visual, |e, _| {
                assert_eq!(e.caret_rows(), Some(1..MIN_LINES));
                if explicit {
                    e.install_cursor_endpoints(e.cursor_endpoints().collect());
                }
                e.cursor_history()
            });
            visual.simulate_keystrokes("d d");
            editor.read_with(visual, |e, cx| {
                assert_eq!(e.buffer.snapshot().revision, 1);
                assert_eq!(e.buffer.rope().to_string(), "甲行\r\n");
                assert!(!e.has_multi_cursor());
                assert_eq!(e.cursor, 4);
                let item = cx.read_from_clipboard().unwrap();
                let text = item.text().unwrap();
                assert_eq!(text, source.strip_prefix("甲行\r\n").unwrap());
                let (kind, parts) = crate::vim_edit::vim_clipboard_parts(&item, &text);
                assert_eq!(kind, Some(crate::vim_edit::LINE_REGISTER));
                assert!(
                    parts
                        .iter()
                        .map(|r| &text[r.clone()])
                        .eq(text.split_inclusive('\n'))
                );
            });
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |e, _| {
                assert!(e.buffer.rope() == source);
                assert_eq!(e.cursor_history(), before);
            });
            visual.simulate_keystrokes("ctrl-r");
            editor.read_with(visual, |e, _| assert!(e.buffer.rope() == "甲行\r\n"));
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn boundary_merges_match_explicit_ids_and_paste_order(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = vec!["alpha"; MIN_LINES].join("\n");
        for entry in ["v i p g shift-i escape", "v i p o g shift-i escape"] {
            let mut runs = Vec::new();
            for explicit in [false, true] {
                let (editor, visual) = focused_editor(cx, &source, |e| {
                    e.source_mode = true;
                    e.vim.set_mode(Some(Mode::Normal));
                    wait_for_selection_index(e);
                });
                visual.simulate_keystrokes(entry);
                editor.update(visual, |e, _| {
                    assert_eq!(e.caret_rows(), Some(0..MIN_LINES));
                    if explicit {
                        e.install_cursor_endpoints(e.cursor_endpoints().collect());
                    }
                });
                let mut run = Vec::new();
                for key in ["k", "k", "j", "j", "j", "j", "k", "k", "k"] {
                    visual.simulate_keystrokes(key);
                    run.push(editor.read_with(visual, |e, _| {
                        assert_eq!(e.caret_rows().is_some(), !explicit);
                        let heads = e
                            .cursor_endpoints()
                            .map(|p| (p.id, p.head, p.goal))
                            .collect::<Vec<_>>();
                        (e.cursor_rank_and_count(), heads)
                    }));
                }
                runs.push(run);
                visual.update(|window, _| window.remove_window());
            }
            for (step, (a, b)) in runs[0].iter().zip(&runs[1]).enumerate() {
                assert_eq!(a.0, b.0, "{entry} step {step}");
                for (x, y) in a.1.iter().zip(&b.1) {
                    assert_eq!(x, y, "{entry} step {step}");
                }
            }
        }
    }

    #[gpui::test]
    fn background_input_publishes_in_order_before_save(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lines.md");
        let source = "alpha\n".repeat(BACKGROUND_LINES);
        let (editor, visual) = focused_editor(cx, &source, |e| {
            e.vim.set_mode(Some(Mode::Normal));
            wait_for_selection_index(e);
        });
        visual.simulate_resize(size(px(900.), px(500.)));
        visual.simulate_keystrokes("v i p g shift-i");
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                for key in ["a", "b", "c"] {
                    e.replace_text_in_range(None, key, window, cx);
                }
                assert_eq!(e.pending_lines.as_ref().unwrap().queued, "bc");
                assert!(e.is_dirty());
                assert!(e.markdown_snapshot().is_none());
                e.save_to(path.clone(), cx);
                assert!(e.pending_lines.is_none());
                e.execute_vim_command(::vim::Command::Escape, cx);
            });
        });
        visual.run_until_parked();
        assert!(std::fs::read_to_string(&path).unwrap() == "abcalpha\n".repeat(BACKGROUND_LINES));
        visual.simulate_keystrokes("x");
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            assert!(e.buffer.rope() == "abalpha\n".repeat(BACKGROUND_LINES).as_str());
            assert!(e.is_dirty());
        });
    }

    #[gpui::test]
    fn interior_spaces_and_end_of_line_match_explicit_carets(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "abc\n".repeat(MIN_LINES);
        let mut runs = Vec::new();
        for explicit in [false, true] {
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.vim.set_mode(Some(Mode::Normal));
                wait_for_selection_index(e);
            });
            visual.simulate_keystrokes("v i p g shift-i");
            if explicit {
                visual.update(|_, cx| {
                    editor.update(cx, |e, _| {
                        e.install_cursor_endpoints(e.cursor_endpoints().collect());
                    })
                });
            }
            visual.simulate_input("z y");
            visual.simulate_keystrokes("escape x");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.caret_rows().is_none(), explicit);
                assert!(e.buffer.rope() == "z abc\n".repeat(MIN_LINES).as_str());
            });
            visual.simulate_keystrokes("l l x");
            runs.push(editor.read_with(visual, |e, _| {
                assert!(e.buffer.rope() == "z ab\n".repeat(MIN_LINES).as_str());
                e.cursor_endpoints()
                    .map(|e| (e.id, e.head, e.anchor))
                    .collect::<Vec<_>>()
            }));
            visual.update(|window, _| window.remove_window());
        }
        assert_eq!(runs[0], runs[1]);
    }

    #[gpui::test]
    fn non_ascii_input_materializes_carets(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, &"alpha\n".repeat(MIN_LINES), |e| {
            e.vim.set_mode(Some(Mode::Normal));
            wait_for_selection_index(e);
        });
        visual.simulate_keystrokes("v i p g shift-i");
        editor.read_with(visual, |e, _| assert!(e.caret_rows().is_some()));
        visual.simulate_input("汉🙂");
        visual.simulate_keystrokes("escape x");
        editor.read_with(visual, |e, _| {
            assert!(e.caret_rows().is_none());
            assert!(e.buffer.rope() == "汉alpha\n".repeat(MIN_LINES).as_str());
        });
    }

    #[gpui::test]
    fn append_matches_explicit_carets_across_short_lines(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let prefix = "前🙂\r\n\r\n";
        let source = format!("{prefix}{}\r\n尾", "a\r\nlong line\n".repeat(MIN_LINES / 2));
        for raw in [false, true] {
            let mut runs = Vec::new();
            for explicit in [false, true] {
                let (editor, visual) = focused_editor(cx, &source, |e| {
                    e.vim.set_mode(Some(Mode::Normal));
                    e.source_mode = raw;
                    e.cursor = prefix.chars().count();
                    e.anchor = e.cursor;
                    wait_for_selection_index(e);
                });
                visual.simulate_resize(size(px(900.), px(500.)));
                visual.simulate_keystrokes("v i p g shift-a");
                visual.update(|_, cx| {
                    editor.update(cx, |e, _| {
                        assert_eq!(e.caret_rows(), Some(2..2 + MIN_LINES));
                        let rope = e.buffer.rope();
                        for head in e.unexpanded_heads().chain([e.cursor]) {
                            assert_eq!(head, ::vim::line_bounds(rope, rope.char_to_line(head)).end);
                        }
                        if explicit {
                            e.install_cursor_endpoints(e.cursor_endpoints().collect());
                        }
                    })
                });
                visual.simulate_input("zy");
                let mut actions = Vec::new();
                for keys in [
                    "left",
                    "right",
                    "backspace",
                    "escape",
                    "l",
                    "h",
                    "l",
                    "0",
                    "$",
                    "x",
                    "h",
                    "l",
                    "3 h",
                    "2 l",
                    "9 l",
                    "0",
                    "1 $",
                    "h",
                    "$",
                    "2 $",
                ] {
                    visual.simulate_keystrokes(keys);
                    actions.push(editor.read_with(visual, |e, _| {
                        let compact = !explicit && keys != "2 $";
                        assert_eq!(e.caret_rows().is_some(), compact, "{keys}");
                        let heads = e
                            .cursor_endpoints()
                            .map(|e| (e.id, e.head, e.anchor))
                            .collect::<Vec<_>>();
                        (e.buffer.rope().to_string(), heads)
                    }));
                }
                editor.read_with(visual, |e, cx| {
                    assert!(e.buffer.rope() == source.as_str());
                    let item = cx.read_from_clipboard().unwrap();
                    assert_eq!(item.text().unwrap(), vec!["z"; MIN_LINES].join("\n"));
                });
                runs.push(actions);
                visual.update(|window, _| window.remove_window());
            }
            for (index, (actual, expected)) in runs[0].iter().zip(&runs[1]).enumerate() {
                assert!(actual == expected, "step {index}, source mode {raw}");
            }
        }
    }

    #[gpui::test]
    fn append_burst_then_escape_keeps_end_offsets_and_undo(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "a\nlong line\n".repeat(BACKGROUND_LINES / 2);
        let (editor, visual) = focused_editor(cx, &source, |e| {
            e.vim.set_mode(Some(Mode::Normal));
            wait_for_selection_index(e);
        });
        visual.simulate_keystrokes("v i p g shift-a");
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                for key in ["x", "y", "z"] {
                    e.replace_text_in_range(None, key, window, cx);
                }
                assert_eq!(e.pending_lines.as_ref().unwrap().queued, "yz");
                e.execute_vim_command(::vim::Command::Escape, cx);
                assert!(e.pending_lines.is_none());
                assert_eq!(e.vim.mode(), Some(Mode::Normal));
                let rope = e.buffer.rope();
                assert!(rope == "axyz\nlong linexyz\n".repeat(BACKGROUND_LINES / 2).as_str());
                assert!(
                    e.unexpanded_heads()
                        .chain([e.cursor])
                        .all(|at| rope.char(at) == 'z')
                );
            })
        });
        visual.simulate_keystrokes("h l 3 x");
        editor.read_with(visual, |e, _| {
            let rope = e.buffer.rope();
            assert!(rope == "axy\nlong linexy\n".repeat(BACKGROUND_LINES / 2).as_str());
            assert_eq!(e.caret_rows(), Some(0..BACKGROUND_LINES));
            assert!(
                e.unexpanded_heads()
                    .chain([e.cursor])
                    .all(|at| rope.char(at) == 'y')
            );
        });
        visual.simulate_keystrokes("u u");
        editor.read_with(visual, |e, _| assert!(e.buffer.rope() == source.as_str()));
    }

    #[gpui::test]
    fn hard_break_spaces_survive_append_and_reentry(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for markdown in [true, false] {
            let source = "line  \r\n".repeat(MIN_LINES);
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut e = super::Editor::create(None, &source, markdown, cx);
                e.vim.set_mode(Some(Mode::Normal));
                window.focus(&e.focus, cx);
                e
            });
            visual.simulate_resize(size(px(900.), px(500.)));
            visual.simulate_keystrokes("v i p g shift-a");
            for (keys, tail, column) in [
                ("z escape h", "  z", 5),
                ("l", "  z", 6),
                ("x", "  ", 5),
                ("0", "  ", 0),
                ("$", "  ", 5),
                ("shift-a space escape", "   ", 6),
                ("a q escape h l", "   q", 7),
                ("shift-a backspace escape", "   ", 6),
                ("i c escape", "  c ", 6),
                ("shift-i z escape", "  c ", 0),
            ] {
                visual.simulate_keystrokes(keys);
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.vim.mode(), Some(Mode::Normal));
                    assert_eq!(e.caret_rows(), Some(0..MIN_LINES), "{keys}");
                    let prefix = if keys == "shift-i z escape" { "z" } else { "" };
                    let line = format!("{prefix}line{tail}\r\n");
                    assert!(e.buffer.rope() == line.repeat(MIN_LINES).as_str(), "{keys}");
                    assert!(
                        e.unexpanded_heads()
                            .chain([e.cursor])
                            .eq((0..MIN_LINES).map(|i| i * line.len() + column)),
                        "{keys}"
                    );
                });
            }
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn end_edits_track_bytes_and_scalars_independently(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "abc中\r\n文字a\n".repeat(MIN_LINES / 2);
        let (editor, visual) = focused_editor(cx, &source, |e| {
            e.vim.set_mode(Some(Mode::Normal));
            wait_for_selection_index(e);
        });
        visual.simulate_keystrokes("v i p g shift-a backspace");
        visual.simulate_input("，尾");
        visual.simulate_keystrokes("escape 0 $ h l x");
        editor.read_with(visual, |e, _| {
            let rope = e.buffer.rope();
            assert!(rope == "abc，\r\n文字，\n".repeat(MIN_LINES / 2).as_str());
            assert_eq!(e.caret_rows(), Some(0..MIN_LINES));
            assert!(
                e.unexpanded_heads()
                    .chain([e.cursor])
                    .all(|at| rope.char(at) == '，')
            );
        });
        visual.simulate_keystrokes("u u");
        editor.read_with(visual, |e, _| assert!(e.buffer.rope() == source.as_str()));
    }
}
