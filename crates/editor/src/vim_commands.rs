//! Run one Vim command over the whole selection set. Plans are computed
//! against the same rope, then committed as one editor transaction.
use super::*;
use crate::multi_cursor::{CursorEdit, Endpoints};
use crate::vim_edit::{BLOCK_REGISTER, CHAR_REGISTER, LINE_REGISTER, vim_clipboard_parts};
use ::vim::{
    EditAction, InsertPosition, Mode, Motion, Object, Operator, Target, VisualOperation,
    line_bounds, operation_range,
};
use std::collections::HashMap;

/// Memoize only for this command and snapshot. A viewport move must not
/// invalidate a Markdown decision midway through processing the caret set.
#[derive(Default)]
struct MotionRows {
    plain: HashMap<usize, Option<Range<usize>>>,
}

impl MotionRows {
    fn body(&mut self, editor: &Editor, row: usize) -> Option<&Range<usize>> {
        self.plain
            .entry(row)
            .or_insert_with(|| {
                let body = editor.plain_edit_body(row)?.range;
                if editor.source_mode {
                    return Some(body);
                }
                let snapshot = editor.buffer.snapshot();
                let block = editor.edit_block_context(&snapshot, row);
                (!block.unverified
                    && !block.in_fence
                    && !block.heading_underline
                    && !block.indented_code
                    && block.table.is_none()
                    && block.footnote_definition.is_none())
                .then_some(body)
            })
            .as_ref()
    }

    fn word(&mut self, editor: &Editor, head: usize, backward: bool, end: bool) -> Option<usize> {
        let rope = editor.buffer.rope();
        let body = self.body(editor, rope.char_to_line(head))?;
        if !body.contains(&head) {
            return None;
        }
        // In this body all non-space characters belong to one Vim word
        // class (including for W/B/E). Fall back if the motion leaves it.
        let slice = rope.slice(body.clone());
        let bytes = slice.as_str()?.as_bytes();
        let at = head - body.start;
        let next = if backward {
            let last = bytes[..at].iter().rposition(|&b| b != b' ')?;
            bytes[..last]
                .iter()
                .rposition(|&b| b == b' ')
                .map_or(0, |i| i + 1)
        } else if end {
            let first = at + 1 + bytes[at + 1..].iter().position(|&b| b != b' ')?;
            bytes[first..]
                .iter()
                .position(|&b| b == b' ')
                .map_or(bytes.len() - 1, |i| first + i - 1)
        } else {
            let rest = &bytes[at..];
            let space = rest.iter().position(|&b| b == b' ')?;
            at + space + rest[space..].iter().position(|&b| b != b' ')?
        };
        Some(body.start + next)
    }

    fn contains(&mut self, editor: &Editor, at: usize) -> bool {
        self.body(editor, editor.buffer.rope().char_to_line(at))
            .is_some_and(|body| body.contains(&at))
    }

    fn destination(&mut self, editor: &Editor, old: usize, at: usize, select: bool) -> usize {
        if self.contains(editor, at) {
            at
        } else {
            editor.cursor_destination(old, at, select)
        }
    }

    fn step(
        &mut self,
        editor: &Editor,
        motion: Motion,
        head: usize,
        goal: &mut Option<usize>,
        select: bool,
    ) -> usize {
        let rope = editor.buffer.rope();
        let at = match motion {
            Motion::Word { backward, end, .. } => {
                if let Some(at) = self.word(editor, head, backward, end) {
                    return at;
                }
                let mut source = head;
                loop {
                    let next = motion.destination(rope, source, 1, &mut None);
                    if next == source {
                        return head;
                    }
                    source = next;
                    let plain = self.contains(editor, source);
                    let rendered = if plain {
                        source
                    } else {
                        editor.rendered_caret(source)
                    };
                    // Hidden syntax can map back to the same position. Keep
                    // scanning source until the visible caret makes progress.
                    if (backward && rendered < head) || (!backward && rendered > head) {
                        if plain {
                            return source;
                        }
                        break rendered;
                    }
                }
            }
            Motion::Left | Motion::Right => {
                let forward = motion == Motion::Right;
                let row = rope.char_to_line(head);
                if let Some(body) = self.body(editor, row)
                    && body.contains(&head)
                    && (forward || head > body.start)
                {
                    // Proven ASCII body: no grapheme or display mapping is
                    // needed, and the insertion boundary is not a Vim stop.
                    return if forward {
                        (head + 1).min(body.end - 1)
                    } else {
                        head - 1
                    };
                }
                let at = editor
                    .media_preview_step_from(head, forward)
                    .unwrap_or_else(|| editor.visual_step_from(head, forward));
                if editor.cell_at(head).is_none()
                    // Standalone previews can span rows. Inline formulas
                    // are part of this row and obey the same edge as text.
                    && editor.block_preview_range(head).is_none()
                    && (rope.char_to_line(at) != row || at >= editor.visual_edge_from(head, row, true))
                {
                    return head;
                }
                at
            }
            Motion::Up | Motion::Down if self.contains(editor, head) => editor
                .text_vertical_from(head, motion == Motion::Down, goal, &mut None, |row| {
                    self.body(editor, row).is_some()
                })
                .unwrap_or(head),
            Motion::Up | Motion::Down => editor
                .vertical_position_from(head, motion == Motion::Down, goal, &mut None)
                .unwrap_or(head),
            _ => unreachable!("only display-aware motions take individual steps"),
        };
        self.destination(editor, head, at, select)
    }
}

impl Editor {
    pub(super) fn swap_vim_selection_ends(&mut self, cx: &mut Context<Self>) {
        if let Some(mut block) = self.visual_block().cloned() {
            std::mem::swap(&mut block.rect.anchor, &mut block.rect.head);
            self.install_visual_block(block);
            self.cursor_set_changed(true, cx);
            return;
        }
        let endpoints = self
            .cursor_endpoints()
            .map(|e| Endpoints {
                anchor: e.head,
                head: e.anchor,
                goal: None,
                ..e
            })
            .collect();
        self.install_cursor_endpoints(endpoints);
        self.cursor_set_changed(true, cx);
    }

    pub(super) fn select_vim_objects(
        &mut self,
        object: Object,
        around: bool,
        count: usize,
        cx: &mut Context<Self>,
    ) {
        let mode = if object == Object::Paragraph {
            Mode::VisualLine
        } else {
            Mode::Visual
        };
        let rope = self.buffer.rope();
        let mut found = false;
        let endpoints = self
            .cursor_endpoints()
            .map(|e| {
                let Some(range) = object.range(rope, e.head, around, count) else {
                    return e;
                };
                found = true;
                Endpoints {
                    id: e.id,
                    ..Endpoints::from_range(rope, self.language_clip(range), Some(mode), false)
                }
            })
            .collect();
        if found {
            self.vim.set_mode(Some(mode));
            self.install_cursor_endpoints(endpoints);
            self.cursor_set_changed(false, cx);
        }
    }

    pub(super) fn move_vim_cursors(
        &mut self,
        motion: Motion,
        count: usize,
        cx: &mut Context<Self>,
    ) {
        if self.move_lines(motion, count, cx) {
            return;
        }
        let visible = !self.source_mode && self.code_language.is_none();
        if let Some(mut block) = self.visual_block().cloned() {
            block.move_by(self, motion, count);
            if let Some(field) = self.code_language_range() {
                let head = block
                    .offset(&self.buffer.snapshot(), block.rect.head)
                    .clamp(field.start, field.end);
                block.move_to(self, head);
            }
            self.install_visual_block(block);
            self.cursor_set_changed(true, cx);
            return;
        }
        if visible
            && motion == Motion::Down
            && !self.vim.is_visual()
            && self.exit_trailing_preview(cx)
        {
            return;
        }
        let rope = self.buffer.rope();
        let select = self.vim.is_visual();
        let mut rows = MotionRows::default();
        let display_steps = visible
            && matches!(
                motion,
                Motion::Word { .. } | Motion::Left | Motion::Right | Motion::Up | Motion::Down
            );
        let endpoints = self
            .cursor_endpoints()
            .map(|mut e| {
                e.head = if display_steps {
                    let mut head = e.head;
                    if !matches!(motion, Motion::Up | Motion::Down) {
                        e.goal = None;
                    }
                    for _ in 0..count {
                        let at = rows.step(self, motion, head, &mut e.goal, select);
                        if head == at {
                            break;
                        }
                        head = at;
                    }
                    head
                } else {
                    let head = if self.source_mode
                        && self.code_language.is_none()
                        && count == 1
                        && let Motion::Word { backward, end, .. } = motion
                        && let Some(at) = rows.word(self, e.head, backward, end)
                    {
                        e.goal = None;
                        at
                    } else {
                        motion.destination(rope, e.head, count, &mut e.goal)
                    };
                    if visible
                        && motion == Motion::Start
                        && self
                            .project_row(rope.char_to_line(head), 0)
                            .1
                            .bullet
                            .is_some()
                    {
                        // A rendered list's line start is its body, regardless
                        // of whether source column zero is a marker or indent.
                        self.rendered_line_insert_start(head)
                    } else if visible {
                        rows.destination(self, e.head, head, select)
                    } else {
                        self.cursor_destination(e.head, head, select)
                    }
                };
                if !select {
                    e.anchor = e.head;
                }
                e
            })
            .collect();
        let old = self.cursor;
        self.install_cursor_endpoints(endpoints);
        if !self.preview_caret_moved(old, cx) {
            self.cursor_set_changed(true, cx);
        }
    }

    pub(super) fn operate_vim_cursors(
        &mut self,
        operator: Operator,
        targets: Vec<Option<(Range<usize>, bool)>>,
        cx: &mut Context<Self>,
    ) {
        if targets.iter().all(Option::is_none) {
            return;
        }
        let block = self.visual_block().is_some();
        let targets: Vec<_> = targets
            .into_iter()
            .map(|target| {
                target.map(|(range, linewise)| {
                    let range = if linewise || block {
                        range
                    } else {
                        // Source motions such as df- can stop inside a rule.
                        crate::selection::expand_atomic_range(range, |at| self.rule_at(at))
                    };
                    (self.language_clip(range), linewise)
                })
            })
            .collect();
        let rope = self.buffer.rope();
        let linewise = targets.iter().flatten().all(|(_, linewise)| *linewise);
        let register = if block {
            BLOCK_REGISTER
        } else if linewise {
            LINE_REGISTER
        } else {
            CHAR_REGISTER
        };
        self.copy_cursor_ranges(
            targets.iter().flatten().map(|(r, _)| r.clone()).collect(),
            Some(register),
            cx,
        );
        if operator == Operator::Yank {
            if let Some((range, _)) = &targets[0] {
                self.highlight_vim_yank(range.clone(), cx);
            }
            self.vim.set_mode(Some(Mode::Normal));
            let endpoints = self
                .cursor_endpoints()
                .zip(targets)
                .map(|(e, target)| {
                    e.collapse(self.vim_normal_at(target.map_or(e.head, |(r, _)| r.start)))
                })
                .collect();
            self.install_cursor_endpoints(endpoints);
            self.cursor_set_changed(true, cx);
            return;
        }
        let edits = self
            .cursor_endpoints()
            .zip(targets)
            .map(|(e, target)| {
                let Some((range, linewise)) = target else {
                    return CursorEdit::replace(e.head..e.head, String::new());
                };
                let linewise = linewise && self.code_language.is_none();
                let plan = VisualOperation::new(rope, range, linewise, operator);
                let caret = plan
                    .replacement
                    .trim_end_matches(['\r', '\n'])
                    .chars()
                    .count();
                let edit = CursorEdit::with_caret(plan.range, plan.replacement, caret);
                if linewise || block || edit.range.is_empty() {
                    edit
                } else {
                    self.plan_user_edit(edit, true, operator == Operator::Change)
                }
            })
            .collect();
        let mode = if operator == Operator::Change {
            Mode::Insert
        } else {
            Mode::Normal
        };
        if self
            .apply_cursor_edits_in_mode(edits, false, Some(mode), cx)
            .is_none()
        {
            self.vim_mode(Some(mode), cx);
        }
    }

    pub(super) fn edit_vim_cursors(
        &mut self,
        action: EditAction,
        count: usize,
        cx: &mut Context<Self>,
    ) {
        if let EditAction::Search { operator, backward } = action {
            if let Some(positions) = self.vim_cursor_search_targets(backward, count, cx) {
                let targets = self
                    .cursor_endpoints()
                    .zip(positions)
                    .map(|(e, position)| {
                        position
                            .filter(|&p| p != e.head)
                            .map(|p| (e.head.min(p)..e.head.max(p), false))
                    })
                    .collect();
                self.operate_vim_cursors(operator, targets, cx);
            }
            return;
        }
        let rope = self.buffer.rope();
        match action {
            EditAction::Operator { operator, target } => {
                if operator == Operator::Delete && self.vim.mode() == Some(Mode::Normal) {
                    let handled = match target {
                        Target::Lines if count == 1 => self.delete_caret_lines(cx),
                        Target::Characters { backward: false } => {
                            self.edit_lines("", 0, count, true, cx)
                        }
                        _ => false,
                    };
                    if handled {
                        return;
                    }
                }
                let targets = self
                    .cursor_endpoints()
                    .map(|e| {
                        self.vim_operation_range(e.head, operator, target, count)
                            .filter(|(r, linewise)| {
                                !r.is_empty() || *linewise || operator == Operator::Change
                            })
                    })
                    .collect();
                self.operate_vim_cursors(operator, targets, cx);
            }
            EditAction::ReplaceMode => self.vim_mode(Some(Mode::Replace), cx),
            EditAction::Paste { before } => self.paste_vim_cursors(before, count, cx),
            EditAction::Join | EditAction::Indent { .. } if self.code_language.is_some() => {}
            EditAction::Open { .. }
            | EditAction::Join
            | EditAction::Replace(_)
            | EditAction::Indent { .. } => {
                let edits = self
                    .cursor_endpoints()
                    .map(|e| {
                        match action {
                            EditAction::Open { above } => Some(self.vim_open_at(e.head, above)),
                            EditAction::Join => self.vim_join_at(e.head, count),
                            EditAction::Replace(ch) => self
                                .vim_replace_at(e.head, ch, count)
                                .map(|edit| self.plan_user_edit(edit, true, false)),
                            EditAction::Indent { outdent } => {
                                let first = rope.char_to_line(e.anchor.min(e.head));
                                let last = rope.char_to_line(e.anchor.max(e.head));
                                let plan =
                                    self.vim_indent_rows(first..last + 1, count, outdent, cx);
                                let text = plan.replacement;
                                let caret = text
                                    .chars()
                                    .take_while(|ch| {
                                        ch.is_whitespace() && !matches!(ch, '\r' | '\n')
                                    })
                                    .count();
                                if rope.slice(plan.range.clone()) == text {
                                    let at = plan.range.start + caret;
                                    return CursorEdit::replace(at..at, String::new());
                                }
                                Some(CursorEdit::with_caret(plan.range, text, caret))
                            }
                            _ => unreachable!(),
                        }
                        .unwrap_or_else(|| CursorEdit::replace(e.head..e.head, String::new()))
                    })
                    .collect();
                let mode = if matches!(action, EditAction::Open { .. }) {
                    Mode::Insert
                } else {
                    Mode::Normal
                };
                if self
                    .apply_cursor_edits_in_mode(edits, false, Some(mode), cx)
                    .is_none()
                    && matches!(action, EditAction::Indent { .. })
                {
                    self.vim_mode(Some(Mode::Normal), cx);
                }
                if matches!(action, EditAction::Open { .. }) {
                    self.advance_past_line_separator(cx);
                }
            }
            EditAction::Search { .. } => unreachable!(),
        }
    }

    fn vim_operation_range(
        &self,
        head: usize,
        operator: Operator,
        target: Target,
        count: usize,
    ) -> Option<(Range<usize>, bool)> {
        let rope = self.buffer.rope();
        let raw = || operation_range(rope, head, operator, target, count);
        if self.source_mode || self.code_language.is_some() {
            return raw();
        }
        let forward = match target {
            Target::Characters { backward } => !backward,
            Target::Motion(Motion::Right) => true,
            Target::Motion(Motion::Left) => false,
            _ => return raw(),
        };
        if self.in_media_preview(head) {
            return None;
        }
        let (base, projection) = self.project_position(head);
        // Code tabs and separately painted list markers are source characters,
        // not inline prose. Keep their existing structural editing semantics.
        if projection.rich.code
            || projection
                .bullet_start
                .is_some_and(|marker| base + marker == rope.char_to_byte(head))
        {
            return raw();
        }
        let mut remaining = count.max(1);
        let range =
            self.projected_text_range(head, forward, (base, projection), |window, mut at| {
                while remaining != 0 {
                    let next = text::grapheme_boundary(window, at, forward);
                    if next == at {
                        break;
                    }
                    at = next;
                    remaining -= 1;
                }
                (at, remaining == 0)
            });
        Some((range.unwrap_or(head..head), false))
    }

    fn paste_vim_cursors(&mut self, before: bool, count: usize, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(value) = item.text().filter(|s| !s.is_empty()) else {
            return;
        };
        let (kind, parts) = vim_clipboard_parts(&item, &value);
        let block_register = kind == Some(BLOCK_REGISTER);
        if block_register
            && !self.vim.is_visual()
            && !self.has_multi_cursor()
            && self.code_language.is_none()
        {
            self.paste_vim_block(&value, before, count, cx);
            return;
        }
        let linewise = kind.map(|kind| kind == LINE_REGISTER);
        let (primary_rank, cursor_count) = self.cursor_rank_and_count();
        let rope = self.buffer.rope();
        let visual = self.vim.is_visual();
        let visual_line = self.vim.mode() == Some(Mode::VisualLine);
        let edits = self
            .cursor_endpoints()
            .zip(self.cursor_ranges())
            .enumerate()
            .map(|(i, (e, range))| {
                let value = if parts.len() == cursor_count
                    || (block_register && !parts.is_empty() && self.visual_block().is_some())
                {
                    let rank = if i == 0 {
                        primary_rank
                    } else {
                        i - usize::from(i <= primary_rank)
                    };
                    &value[parts[rank % parts.len()].clone()]
                } else {
                    value.as_str()
                };
                let mut value = self.normalized_paste_text(value).into_owned();
                let linewise = linewise.unwrap_or_else(|| value.ends_with('\n'));
                if linewise && let Some(field) = self.code_language_range() {
                    let at = if before { field.start } else { field.end };
                    let range = if visual { range } else { at..at };
                    return self.plan_user_edit(
                        CursorEdit::replace(range, value.repeat(count)),
                        true,
                        false,
                    );
                }
                let eol = self.vim_eol_at(e.head);
                if linewise && !value.ends_with('\n') {
                    value.push_str(eol);
                }
                value = value.repeat(count);
                if visual {
                    if visual_line && !value.ends_with('\n') && range.end < rope.len_chars() {
                        value.push_str(eol);
                    } else if linewise
                        && !visual_line
                        && range.start > 0
                        && rope.char(range.start - 1) != '\n'
                    {
                        value.insert_str(0, eol);
                    }
                    return if visual_line || linewise {
                        let row = rope.char_to_line(range.start);
                        let mut edit = CursorEdit::with_caret(range, value, 0);
                        self.prefix_code_input(row, &mut edit, visual_line);
                        edit
                    } else {
                        self.plan_character_paste(range, value)
                    };
                }
                if linewise {
                    let row = rope.char_to_line(e.head);
                    let at = rope.line_to_char(row + usize::from(!before));
                    let add_break = !before && at == line_bounds(rope, row).end;
                    if add_break {
                        let ending = if value.ends_with("\r\n") { 2 } else { 1 };
                        value.truncate(value.len() - ending);
                        value.insert_str(0, eol);
                    }
                    let prefix = eol.len() * usize::from(add_break);
                    let indent = value[prefix..]
                        .chars()
                        .take_while(|ch| !matches!(ch, '\r' | '\n') && ch.is_whitespace())
                        .count();
                    let mut edit = CursorEdit::with_caret(at..at, value, indent + prefix);
                    self.prefix_code_input(row, &mut edit, true);
                    edit
                } else {
                    let at = if before {
                        e.head
                    } else {
                        self.vim_insert_destination(InsertPosition::After, e.head)
                    };
                    self.plan_character_paste(at..at, value)
                }
            })
            .collect();
        if visual {
            self.copy_cursor_ranges(
                self.cursor_ranges().collect(),
                Some(if self.visual_block().is_some() {
                    BLOCK_REGISTER
                } else if visual_line {
                    LINE_REGISTER
                } else {
                    CHAR_REGISTER
                }),
                cx,
            );
        }
        self.apply_cursor_edits_in_mode(edits, false, Some(Mode::Normal), cx);
    }

    fn plan_character_paste(&self, range: Range<usize>, value: String) -> CursorEdit {
        let mut edit = self.plan_user_edit(self.text_input_edit(range, value), true, false);
        let rope = Rope::from_str(&edit.text);
        edit.caret = text::grapheme_boundary(&rope, edit.caret, false);
        edit
    }

    fn paste_vim_block(&mut self, value: &str, before: bool, count: usize, cx: &mut Context<Self>) {
        use ::vim::BlockPoint;
        let rope = self.buffer.rope();
        let at = if before {
            self.cursor
        } else {
            self.vim_insert_destination(InsertPosition::After, self.cursor)
        };
        let origin = BlockPoint::at(rope, at);
        let mut edits = Vec::new();
        let mut extension = String::new();
        for (i, text) in value.split('\n').enumerate() {
            let point = BlockPoint {
                row: origin.row + i,
                ..origin
            };
            if point.row >= rope.len_lines() {
                extension.push_str(self.vim_eol());
                extension.push_str(&" ".repeat(origin.column));
                extension.push_str(&text.repeat(count));
            } else {
                let at = point.offset(rope);
                let padding = origin.column - BlockPoint::at(rope, at).column;
                let value = " ".repeat(padding) + &text.repeat(count);
                edits.push(CursorEdit::with_caret(at..at, value, padding));
            }
        }
        if !extension.is_empty() {
            let end = rope.len_chars();
            if let Some(last) = edits.last_mut().filter(|e| e.range.start == end) {
                last.text.push_str(&extension);
            } else {
                edits.push(CursorEdit::with_caret(end..end, extension, 0));
            }
        }
        self.apply_cursor_edits(edits, false, cx);
        self.install_cursor_endpoints(vec![Endpoints::caret(self.cursor)]);
    }

    pub(super) fn move_vim_cursors_to_matches(
        &mut self,
        positions: Vec<Option<usize>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(mut block) = self.visual_block().cloned() {
            if let Some(Some(position)) = positions.first() {
                block.move_to(self, *position);
                self.install_visual_block(block);
                self.cursor_set_changed(true, cx);
            }
            return;
        }
        let endpoints = self
            .cursor_endpoints()
            .zip(positions)
            .map(|(mut e, position)| {
                if let Some(position) = position {
                    e.head = self.cursor_destination(e.head, position, self.vim.is_visual());
                    if !self.vim.is_visual() {
                        e.anchor = e.head;
                    }
                    e.goal = None;
                }
                e
            })
            .collect();
        self.install_cursor_endpoints(endpoints);
        self.cursor_set_changed(true, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Mode, Motion, MotionRows, line_bounds};

    #[gpui::test]
    fn character_operators_target_displayed_graphemes(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for (source, keys, expected, register) in [
            ("a==中👩‍💻z==b", "l x", "a==👩‍💻z==b", "中"),
            ("a**中b**", "l x", "a**b**", "中"),
            ("a*中b*", "l x", "a*b*", "中"),
            ("a~~中b~~", "l x", "a~~b~~", "中"),
            ("a`中b`", "l x", "a`b`", "中"),
            ("a[中b](url)", "l x", "a[b](url)", "中"),
            ("a**e\u{301}👩‍💻** b", "l 2 x", "a b", "e\u{301}👩‍💻"),
            ("a**b**c", "2 l x", "a**b**", "c"),
            ("a==b==c", "2 l shift-x", "ac", "b"),
            ("a**bc**", "l d l", "a**c**", "b"),
            ("a*bc*", "l s Q escape", "a*Qc*", "b"),
            ("a==bc==\r\nnext", "l 9 x", "a\r\nnext", "bc"),
            ("a==👩‍💻e\u{301}z==!", "l x .", "a==z==!", "e\u{301}"),
            ("a&amp;b", "l x", "ab", "&amp;"),
        ] {
            let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
                e.vim.set_mode(Some(Mode::Normal));
            });
            visual.simulate_keystrokes(keys);
            visual.update(|_, cx| {
                assert_eq!(
                    editor.read(cx).buffer.rope().to_string(),
                    expected,
                    "{source} / {keys}"
                );
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().as_deref(),
                    Some(register)
                );
            });
            visual.simulate_keystrokes(if keys.ends_with(" .") { "u u" } else { "u" });
            assert_eq!(
                editor.read_with(visual, |e, _| e.buffer.rope().to_string()),
                source
            );
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn x_cleans_up_a_single_formatted_character_beyond_the_first_window(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        let prefix = "a".repeat(language::ROW_CHARS + 10);
        let source = format!("{prefix} ==中==!");
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, &source, |e| {
            e.vim.set_mode(Some(Mode::Normal));
            e.cursor = prefix.len();
            e.anchor = e.cursor;
        });
        visual.simulate_keystrokes("l x");
        assert_eq!(
            editor.read_with(visual, |e, _| e.buffer.rope().to_string()),
            format!("{prefix} !")
        );
    }

    #[gpui::test]
    fn x_at_clicked_format_boundary_respects_cell_and_source_mode(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px, size};
        cx.update(theme::init);
        for (source, byte, source_mode, keys, expected) in [
            ("前 **甲乙** 后", "前 **".len(), false, "x", "前 **乙** 后"),
            ("a**bc**", 1, true, "x", "a*bc**"),
            (
                "| a==bc== | next |\n| --- | --- |\n",
                5,
                false,
                "9 x",
                "| a | next |\n| --- | --- |\n",
            ),
            ("a**bcd** end", 4, false, "4 x", "a**b**nd"),
        ] {
            let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
                e.source_mode = source_mode;
                e.vim.set_mode(Some(Mode::Normal));
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            let click = editor.read_with(visual, |e, _| {
                let row = e.painted.iter().find(|row| row.contains(byte)).unwrap();
                row.position(byte) + point(px(1.), px(6.))
            });
            visual.simulate_click(click, Default::default());
            visual.simulate_keystrokes(keys);
            assert_eq!(
                editor.read_with(visual, |e, _| e.buffer.rope().to_string()),
                expected,
                "{source}"
            );
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn plain_motion_agrees_with_projection_at_body_boundaries(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source =
            "  abc  def\r\n## red fox\r\n**bold** text\r\n```mermaid\r\nbody\r\n```\r\nlast line";
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
            e.source_mode = false;
            e.vim.set_mode(Some(Mode::Normal));
            crate::selection::wait_for_selection_index(e);
        });
        editor.read_with(visual, |e, _| {
            let mut fast = MotionRows::default();
            let mut projected = MotionRows {
                plain: (0..e.buffer.rope().len_lines())
                    .map(|row| (row, None))
                    .collect(),
            };
            assert_eq!(fast.body(e, 0), Some(&(2..10)));
            assert!(fast.body(e, 1).is_some());
            assert!(fast.body(e, 4).is_none());
            for row in [0, 1, 2, 6] {
                for at in line_bounds(e.buffer.rope(), row) {
                    for motion in [
                        Motion::Left,
                        Motion::Right,
                        Motion::Up,
                        Motion::Down,
                        Motion::Word {
                            backward: true,
                            end: false,
                            big: false,
                        },
                        Motion::Word {
                            backward: false,
                            end: false,
                            big: false,
                        },
                        Motion::Word {
                            backward: false,
                            end: true,
                            big: false,
                        },
                    ] {
                        let (mut fast_goal, mut projected_goal) = (None, None);
                        assert_eq!(
                            fast.step(e, motion, at, &mut fast_goal, false),
                            projected.step(e, motion, at, &mut projected_goal, false),
                            "row={row} at={at} motion={motion:?}",
                        );
                        assert_eq!(fast_goal, projected_goal);
                    }
                }
            }
        });
        visual.update(|window, _| window.remove_window());
    }
}
