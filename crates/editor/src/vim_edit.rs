//! Host-side edit transactions and semantic dot replay. Following Zed, replay
//! records an editing action plus insertions, not physical keyboard events.
use super::*;
use crate::multi_cursor::{CursorEdit, Endpoints};
use ::vim::{Command, EditAction, Mode, line_bounds};

pub(super) const LINE_REGISTER: &str = "note.vim.linewise.v1";
pub(super) const CHAR_REGISTER: &str = "note.vim.characterwise.v1";
pub(super) const BLOCK_REGISTER: &str = "note.vim.blockwise.v1";

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct RegisterParts {
    pub kind: String,
    pub ranges: Vec<Range<usize>>,
}

/// Read the explicit register kind and byte ranges in the original clipboard text.
pub(super) fn vim_clipboard_parts(
    item: &ClipboardItem,
    text: &str,
) -> (Option<&'static str>, Vec<Range<usize>>) {
    let known_kind = |kind: &str| {
        [LINE_REGISTER, CHAR_REGISTER, BLOCK_REGISTER]
            .into_iter()
            .find(|&known| known == kind)
    };
    if let [ClipboardEntry::String(entry)] = item.entries()
        && let Some(parts) = entry.metadata_json::<RegisterParts>()
        && let Some(kind) = known_kind(&parts.kind)
        && !parts.ranges.is_empty()
        && parts
            .ranges
            .iter()
            .all(|range| text.get(range.clone()).is_some())
    {
        return (Some(kind), parts.ranges);
    }
    (
        item.metadata().and_then(|kind| known_kind(kind.as_str())),
        Vec::new(),
    )
}

#[derive(Clone, Copy)]
pub(super) enum InputKind {
    Edit,
    Replace,
    Restore,
    SoftBreak,
}

#[derive(Clone)]
struct Insertion {
    kind: InputKind,
    start: isize,
    end: isize,
    cursor: isize,
    text: String,
}

#[derive(Clone)]
struct Change {
    command: Command,
    search: Option<search::VimSearch>,
    selection: Option<SelectionShape>,
    insertions: Vec<Insertion>,
    revision: u64,
}

#[derive(Clone, Copy)]
enum SelectionShape {
    Linear { size: usize, linewise: bool },
    Block { rows: usize, columns: usize },
}

#[derive(Default)]
pub(super) struct Session {
    recording: Option<Change>,
    last: Option<Change>,
    pub(super) replaying: bool,
    pub(super) replace_steps: Vec<Vec<CursorEdit>>,
}

impl Editor {
    pub(super) fn history_step(&mut self, redo: bool, modal: bool, cx: &mut Context<Self>) -> bool {
        if self.loading {
            return false;
        }
        let before = self.buffer.snapshot();
        let positions = self.cursor_history();
        let target = self.buffer.history_target_revision(redo);
        let result = if redo {
            self.buffer.redo_with_selections(Some(positions))
        } else {
            self.buffer.undo_with_selections(Some(positions))
        };
        let Some((change, selection)) = result else {
            return false;
        };
        let edit = change.merged;
        self.clear_multi_cursor();
        let normal = modal || self.vim.is_visual();
        if normal {
            self.vim.set_mode(Some(Mode::Normal));
        }
        self.marked = None;
        self.fence_completion = None;
        self.pending_fence = target.and_then(|target| {
            let index = self
                .fence_history
                .iter()
                .position(|(rev, _)| *rev == target)?;
            let (_, start) = self.fence_history.remove(index)?;
            (!self.source_mode).then_some(start)
        });
        self.rebase_anchors(&before, &edit);
        self.rebase_navigation(change.spans());
        self.rebase_comments(before.revision, change.spans(), target);
        self.rebase_section_folds(&before, change.spans());
        self.rebase_history_outline(&before, change.spans());
        let selection = selection.unwrap_or_else(|| {
            let head = self.buffer.rope().byte_to_char(edit.start_byte);
            text::SelectionState::Single(head, head)
        });
        self.restore_cursor_history(selection, normal);
        self.finish_document_edit(&[edit], cx);
        true
    }

    pub(super) fn begin_vim_change(&mut self, command: Command) {
        if self.vim_session.replaying {
            return;
        }
        self.finish_vim_change();
        let selection = self.vim.is_visual().then(|| {
            if let Some(block) = self.visual_block() {
                return SelectionShape::Block {
                    rows: self.explicit_cursors().len() + 1,
                    columns: block.rect.width(),
                };
            }
            let range = self.selection();
            let indent = matches!(
                command,
                Command::Edit {
                    action: EditAction::Indent { .. },
                    ..
                }
            );
            let linewise = indent || self.vim.mode() == Some(Mode::VisualLine);
            let size = if linewise {
                // Indentation is linewise even for characterwise selections,
                // including a selected empty final line.
                let end = if indent {
                    self.anchor.max(self.cursor)
                } else {
                    range.end.saturating_sub(1)
                };
                self.buffer.rope().char_to_line(end) - self.buffer.rope().char_to_line(range.start)
                    + 1
            } else {
                range.end - range.start
            };
            SelectionShape::Linear { size, linewise }
        });
        self.vim_session.recording = Some(Change {
            command,
            search: matches!(
                command,
                Command::Edit {
                    action: EditAction::Search { .. },
                    ..
                }
            )
            .then(|| self.search.vim_last.clone())
            .flatten(),
            selection,
            insertions: Vec::new(),
            revision: self.buffer.snapshot().revision,
        });
        self.buffer.begin_group();
    }

    pub(super) fn vim_change_active(&self) -> bool {
        self.vim_session.replaying || self.vim_session.recording.is_some()
    }

    pub(super) fn finish_vim_change(&mut self) {
        if self.vim_session.replaying {
            return;
        }
        if let Some(change) = self.vim_session.recording.take()
            && change.revision != self.buffer.snapshot().revision
        {
            self.vim_session.last = Some(change);
        }
        self.vim_session.replace_steps.clear();
        self.buffer.end_group();
    }

    pub(super) fn record_vim_input(&mut self, range: &Range<usize>, text: &str, cursor: usize) {
        self.record_vim_input_as(InputKind::Edit, range, text, cursor);
    }

    pub(super) fn record_vim_input_as(
        &mut self,
        kind: InputKind,
        range: &Range<usize>,
        text: &str,
        cursor: usize,
    ) {
        if self.vim_session.replaying
            || !matches!(self.vim.mode(), Some(Mode::Insert | Mode::Replace))
        {
            return;
        }
        // Native undo may end a session without leaving Insert/Replace.
        if self.vim_session.recording.is_none() {
            self.begin_vim_change(if self.vim.mode() == Some(Mode::Replace) {
                Command::Edit {
                    action: EditAction::ReplaceMode,
                    count: 1,
                }
            } else {
                Command::Insert(::vim::InsertPosition::Cursor)
            });
        }
        if let Some(change) = &mut self.vim_session.recording {
            change.insertions.push(Insertion {
                kind,
                start: range.start as isize - self.cursor as isize,
                end: range.end as isize - self.cursor as isize,
                cursor: cursor as isize - range.start as isize,
                text: text.to_owned(),
            });
        }
    }

    pub(super) fn vim_repeat(&mut self, count: Option<usize>, cx: &mut Context<Self>) {
        let Some(mut change) = self.vim_session.last.clone() else {
            return;
        };
        if let Some(count) = count
            && let Command::Edit { count: old, .. } = &mut change.command
        {
            *old = count;
        }
        self.vim_session.replaying = true;
        self.buffer.begin_group();
        if let Some(SelectionShape::Block { rows, columns }) = change.selection {
            let mut block = crate::vim_block::BlockSelection::new(self, self.cursor, self.cursor);
            if rows > 1 {
                block.move_by(self, ::vim::Motion::Down, rows - 1);
            }
            block.rect.head.column = block.rect.anchor.column + columns - 1;
            self.install_visual_block(block);
        } else if let Some(SelectionShape::Linear { size, linewise }) = change.selection {
            let rope = self.buffer.rope();
            let selections = self
                .cursor_endpoints()
                .map(|e| Endpoints {
                    id: e.id,
                    anchor: e.head,
                    head: if linewise {
                        rope.line_to_char(
                            (rope.char_to_line(e.head) + size.saturating_sub(1))
                                .min(rope.len_lines() - 1),
                        )
                    } else {
                        (e.head + size.saturating_sub(1)).min(rope.len_chars())
                    },
                    goal: None,
                })
                .collect();
            self.vim.set_mode(Some(if linewise {
                Mode::VisualLine
            } else {
                Mode::Visual
            }));
            self.install_cursor_endpoints(selections);
        }
        if let Some(search) = &change.search {
            self.search.vim_last = Some(search.clone());
        }
        self.execute_vim_command(change.command, cx);
        for insertion in &change.insertions {
            // A failed target (e.g. ci" on a line without quotes) must not
            // replay its insertion at an unrelated Normal-mode position.
            if !matches!(self.vim.mode(), Some(Mode::Insert | Mode::Replace)) {
                break;
            }
            match insertion.kind {
                InputKind::Replace => {
                    self.replace_cursors(&insertion.text, cx);
                    continue;
                }
                InputKind::Restore => {
                    self.restore_vim_replace(cx);
                    continue;
                }
                InputKind::Edit | InputKind::SoftBreak => {}
            }
            let len = self.buffer.rope().len_chars();
            let range_at = |head: usize| {
                let start = head.saturating_add_signed(insertion.start).min(len);
                let end = head
                    .saturating_add_signed(insertion.end)
                    .min(len)
                    .max(start);
                start..end
            };
            let edits = self
                .cursor_endpoints()
                .map(|e| {
                    if matches!(insertion.kind, InputKind::SoftBreak) {
                        // The edit may belong on the far side of an existing
                        // newline; re-plan it relative to the new caret.
                        self.plan_user_edit(self.plan_soft_break(e.head..e.head), false, false)
                    } else {
                        CursorEdit::with_caret(
                            range_at(e.head),
                            insertion.text.clone(),
                            insertion.cursor.max(0) as usize,
                        )
                    }
                })
                .collect();
            self.apply_cursor_edits(edits, false, cx);
            if matches!(insertion.kind, InputKind::SoftBreak) {
                self.advance_past_line_separator(cx);
            }
        }
        if matches!(self.vim.mode(), Some(Mode::Insert | Mode::Replace)) {
            self.execute_vim_command(Command::Escape, cx);
        }
        self.buffer.end_group();
        self.vim_session.replace_steps.clear();
        self.vim_session.replaying = false;
        self.vim_session.last = Some(change);
    }

    pub(super) fn record_vim_overwrite(&mut self, text: &str, restore: bool) {
        let kind = if restore {
            InputKind::Restore
        } else {
            InputKind::Replace
        };
        self.record_vim_input_as(kind, &(self.cursor..self.cursor), text, self.cursor);
    }

    pub(super) fn vim_eol(&self) -> &'static str {
        self.vim_eol_at(self.cursor)
    }

    pub(super) fn vim_eol_at(&self, position: usize) -> &'static str {
        let rope = self.buffer.rope();
        let row = rope.char_to_line(position);
        if rope.line(row).to_string().ends_with("\r\n")
            || (row > 0 && rope.line(row - 1).to_string().ends_with("\r\n"))
        {
            "\r\n"
        } else {
            "\n"
        }
    }

    pub(super) fn vim_indent_rows(
        &self,
        rows: Range<usize>,
        count: usize,
        outdent: bool,
        cx: &App,
    ) -> ::vim::IndentOperation {
        let settings = settings::get(cx);
        let width = usize::from(settings.tab_size);
        let code_unit = settings.code_indent_style.unit(width);
        ::vim::IndentOperation::with_line_indent(
            self.buffer.rope(),
            rows,
            width,
            count,
            outdent,
            |row| {
                self.code_indent_start(row)
                    .map(|at| (at, code_unit.as_str()))
            },
        )
    }

    pub(super) fn vim_open_at(&self, position: usize, above: bool) -> CursorEdit {
        let rope = self.buffer.rope();
        let row = rope.char_to_line(position);
        let line = line_bounds(rope, row);
        let indent: String = rope
            .slice(line.clone())
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .collect();
        let eol = self.vim_eol_at(position);
        if self.uses_block_spacing() {
            let snapshot = self.buffer.snapshot();
            let context = self.edit_block_context(&snapshot, row);
            if !context.in_fence && !context.unverified && context.table.is_none() {
                let source = language::line_window(&snapshot, row, 0);
                let prefix = language::BlockPrefix::parse(&source);
                if above {
                    let mut opening = if prefix.list.is_some() {
                        source[..prefix.content_start].to_owned()
                    } else {
                        prefix.quote_prefix(&source).to_owned()
                    };
                    if let Some((task, _)) = &prefix.task {
                        opening.replace_range(task.clone(), "[ ]");
                    }
                    let mut caret = opening.chars().count();
                    opening.push_str(eol);
                    if context.flow.paragraph || context.heading > 0 || prefix.heading.is_some() {
                        // Before an adjacent source row the existing newline
                        // is not yet a paragraph separator. Reserve one on
                        // that side too, and keep the caret between the gaps.
                        if row > 0
                            && !language::is_container_blank(
                                &snapshot,
                                row - 1,
                                context.quote_depth,
                            )
                        {
                            let separator = format!("{}{eol}", prefix.quote_prefix(&source));
                            caret += separator.chars().count();
                            opening.insert_str(0, &separator);
                        }
                        opening.push_str(prefix.quote_prefix(&source));
                        opening.push_str(eol);
                    }
                    return CursorEdit::with_caret(line.start..line.start, opening, caret);
                }
                let column = source.len();
                let at = snapshot
                    .rope
                    .byte_to_char(snapshot.rope.line_to_byte(row) + column);
                if let Some(edit) = self
                    .list_break_edit(&snapshot, row, &context, at..at, true)
                    .or_else(|| self.plan_split_before_next_prose_line(&snapshot, row, &context))
                {
                    return edit;
                }
                let edit = self
                    .plan_paragraph_newline(&snapshot, row, &context, column)
                    .unwrap_or_else(|| language::newline_edit(&source, column, &context, eol));
                let start = snapshot.rope.line_to_byte(row);
                let range = snapshot.rope.byte_to_char(start + edit.range.start)
                    ..snapshot.rope.byte_to_char(start + edit.range.end);
                let caret = edit.text[..edit.caret].chars().count();
                return CursorEdit::with_caret(range, edit.text, caret);
            }
        }
        if above {
            CursorEdit::with_caret(
                line.start..line.start,
                format!("{indent}{eol}"),
                indent.len(),
            )
        } else {
            let text = format!("{eol}{indent}");
            CursorEdit::replace(line.end..line.end, text)
        }
    }

    pub(super) fn vim_replace_at(
        &self,
        start: usize,
        ch: char,
        count: usize,
    ) -> Option<CursorEdit> {
        if let Some(rule) = self.rule_at(start) {
            return (count == 1).then(|| CursorEdit::with_caret(rule, ch.to_string(), 0));
        }
        let rope = self.buffer.rope();
        let end = line_bounds(rope, rope.char_to_line(start)).end;
        let mut p = start;
        for _ in 0..count {
            if p >= end {
                return None;
            }
            p = text::grapheme_boundary(rope, p, true);
        }
        Some(CursorEdit::with_caret(
            start..p,
            ch.to_string().repeat(count),
            count.saturating_sub(1),
        ))
    }

    pub(super) fn vim_join_at(&self, position: usize, count: usize) -> Option<CursorEdit> {
        let rope = self.buffer.rope();
        let row = rope.char_to_line(position);
        let last = (row + count.max(2) - 1).min(rope.len_lines() - 1);
        if last == row {
            return None;
        }
        let start = line_bounds(rope, row).end;
        let mut joined = String::new();
        let mut previous = start.checked_sub(1).map(|p| rope.char(p));
        for row in row + 1..=last {
            let line = rope.slice(line_bounds(rope, row)).to_string();
            let body = line.trim_start_matches([' ', '\t']);
            if !body.is_empty()
                && previous.is_some_and(|c| !c.is_whitespace())
                && !body.starts_with(')')
            {
                joined.push(' ');
            }
            joined.push_str(body);
            previous = joined.chars().last().or(previous);
        }
        Some(CursorEdit::with_caret(
            start..line_bounds(rope, last).end,
            joined,
            0,
        ))
    }
}
