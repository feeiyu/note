//! Structural Tab and native line indentation share the document undo path.
use super::*;
use language::BlockPrefix;

impl Editor {
    /// Resolve Tab once: block objects, cell navigation, structural lists, then
    /// ordinary lines. Only the resulting indentation policy varies below.
    pub(super) fn indent(&mut self, outdent: bool, cx: &mut Context<Self>) {
        if self.loading || self.waiting_for_first_analysis {
            return;
        }
        if self.has_multi_cursor() {
            self.indent_cursors(outdent, cx);
            return;
        }
        let snapshot = self.buffer.snapshot();
        let selection = self.selection();
        let code = self.selected_code_block();
        if let Some(rows) = &code
            && !outdent
        {
            if let Some(plan) = self
                .worker
                .as_ref()
                .and_then(|worker| worker.code_block_indent(&snapshot, rows.clone()))
            {
                self.apply_indent(&snapshot, plan, true, cx);
            }
            return; // Never replace a selected block with literal spaces.
        }
        let rope = &snapshot.rope;
        let start = rope.char_to_line(selection.start);
        let last = rope.char_to_line(
            selection
                .end
                .saturating_sub(usize::from(!selection.is_empty())),
        );
        let in_cell = !selection.is_empty()
            && code.is_none()
            && self
                .cell_at(selection.start)
                .is_some_and(|(_, cell)| rope.char_to_byte(selection.end) <= cell.bytes.end);
        if code.is_none()
            && (selection.is_empty() || in_cell || self.code_language.is_some())
            && self.table_navigate(outdent, false, cx)
        {
            return;
        }
        if code.is_none()
            && !self.source_mode
            && self.input_formula_at(&snapshot, start).is_none()
            && let Some(worker) = &self.worker
            && let Some(mut plan) = worker.list_indent_for_rows(&snapshot, start..last + 1, outdent)
        {
            if plan.columns == 0 && (outdent || plan.rows.is_empty()) {
                return;
            }
            // Use item extents to validate the selection, but forward Tab
            // only edits explicitly targeted rows, not unselected descendants.
            if plan.columns != 0 && plan.rows.end > last {
                if !outdent {
                    plan.rows.end = last + 1;
                }
                self.apply_indent(&snapshot, plan, true, cx);
                return;
            }
        }
        let width = usize::from(settings::get(cx).tab_size).max(1);
        if !outdent && (selection.is_empty() || self.code_language.is_some()) {
            let in_code = self.code_language.is_none()
                && (self.code_indent_start(start).is_some()
                    || self.empty_code_body(&selection).is_some());
            let unit = if in_code {
                settings::get(cx).code_indent_style.unit(width)
            } else {
                " ".repeat(width)
            };
            self.insert_text(&unit, cx);
        } else if self.code_language.is_none() {
            if !self.source_mode
                && (start..=last).any(|row| self.edit_block_context(&snapshot, row).unverified)
            {
                return;
            }
            self.apply_indent(
                &snapshot,
                language::ListIndent {
                    rows: start..last + 1,
                    columns: if outdent {
                        -(width as isize)
                    } else {
                        width as isize
                    },
                },
                false,
                cx,
            );
        }
    }

    fn indent_cursors(&mut self, outdent: bool, cx: &mut Context<Self>) {
        use crate::multi_cursor::CursorEdit;
        let snapshot = self.buffer.snapshot();
        let width = usize::from(settings::get(cx).tab_size).max(1);
        let ranges: Vec<_> = self.cursor_ranges().collect();
        let endpoints = self.cursor_endpoints().collect();
        let mut plans = Vec::new();
        let mut fallback = Vec::new();
        let mut selected_rows = std::collections::BTreeSet::new();
        for range in &ranges {
            let first = snapshot.rope.char_to_line(range.start);
            let last = snapshot
                .rope
                .char_to_line(range.end.saturating_sub(usize::from(!range.is_empty())));
            selected_rows.extend(first..=last);
            let plan = (!self.source_mode
                && self.code_language.is_none()
                && self.input_formula_at(&snapshot, first).is_none())
            .then(|| {
                self.worker
                    .as_ref()?
                    .list_indent_for_rows(&snapshot, first..last + 1, outdent)
            })
            .flatten();
            if let Some(plan) = plan {
                if plan.rows.is_empty() {
                    continue;
                }
                if plan.columns != 0 && plan.rows.end > last {
                    plans.push(plan);
                    continue;
                }
                if outdent {
                    continue;
                }
            }
            fallback.push(range.clone());
        }
        if !outdent && fallback.len() == ranges.len() {
            self.replace_cursors(&" ".repeat(width), cx);
            return;
        }
        // All plans use the same snapshot. Parent/child selections move each
        // source row only once, and retain every original cursor.
        plans.sort_by_key(|plan| plan.rows.start);
        let mut edits = Vec::new();
        let mut covered = std::collections::BTreeSet::new();
        for plan in plans {
            let parent = BlockPrefix::parse(&language::line_window(&snapshot, plan.rows.start, 0));
            for row in plan.rows.clone() {
                if (outdent || selected_rows.contains(&row))
                    && !covered.contains(&row)
                    && let Some(edit) = Self::structural_indent_edit(&snapshot, &plan, &parent, row)
                {
                    covered.insert(row);
                    edits.push(edit);
                }
            }
        }
        for range in fallback {
            let row = snapshot.rope.char_to_line(range.start);
            if covered.contains(&row) {
                continue;
            }
            if outdent {
                covered.insert(row);
                let line = snapshot.rope.line(row).to_string();
                let at = snapshot.rope.line_to_char(row);
                let removed = text::indent_prefix_bytes(&line, width, width);
                edits.push(CursorEdit::replace(at..at + removed, String::new()));
            } else {
                edits.push(self.plan_user_edit(
                    CursorEdit::replace(range, " ".repeat(width)),
                    self.vim.is_visual(),
                    false,
                ));
            }
        }
        self.apply_edits_tracking(edits, false, self.vim.mode(), Some(endpoints), cx);
    }

    fn structural_indent_edit(
        snapshot: &text::Snapshot,
        plan: &language::ListIndent,
        parent: &BlockPrefix,
        row: usize,
    ) -> Option<crate::multi_cursor::CursorEdit> {
        let rope = &snapshot.rope;
        let edit = plan.structural_edit(parent, row, &std::borrow::Cow::from(rope.line(row)))?;
        Some(crate::multi_cursor::CursorEdit::from_byte_edit(
            rope,
            rope.line_to_byte(row),
            edit,
        ))
    }

    /// Only code body indentation is editable here; Markdown container prefixes
    /// and fence delimiters keep their structural whitespace in both view modes.
    pub(super) fn code_indent_start(&self, row: usize) -> Option<usize> {
        let snapshot = self.buffer.snapshot();
        self.edit_block_context(&snapshot, row)
            .code_indent_start(&snapshot, row)
    }

    fn apply_indent(
        &mut self,
        snapshot: &text::Snapshot,
        plan: language::ListIndent,
        structural: bool,
        cx: &mut Context<Self>,
    ) {
        let row = plan.rows.start;
        let prefix = if structural && !self.source_mode {
            BlockPrefix::parse(&language::line_window(snapshot, row, 0))
        } else {
            BlockPrefix::default()
        };
        let selected_block = self.selected_code_block().is_some();
        if structural && !selected_block {
            let edits = plan
                .rows
                .clone()
                .filter_map(|row| Self::structural_indent_edit(snapshot, &plan, &prefix, row))
                .collect();
            let endpoints = self.cursor_endpoints().collect();
            self.apply_edits_tracking(edits, false, self.vim.mode(), Some(endpoints), cx);
            return;
        }
        let end = plan.rows.end;
        let outdent = plan.columns < 0;
        let width = plan.columns.unsigned_abs();
        let selection = self.selection();
        let mut code_unit = None;
        let mut replacement = String::new();
        let mut cursor = self.cursor;
        let mut anchor = self.anchor;
        for current in row..end {
            let line = std::borrow::Cow::from(snapshot.rope.line(current));
            let spaces;
            let (at, removed, insertion) = if structural {
                let Some(edit) = plan.structural_edit(&prefix, current, &line) else {
                    replacement.push_str(&line);
                    continue;
                };
                spaces = edit.text;
                (edit.range.start, edit.range.len(), spaces.as_str())
            } else {
                if !outdent && line.trim().is_empty() {
                    replacement.push_str(&line);
                    continue;
                }
                let code_start = if selected_block {
                    None
                } else {
                    self.code_indent_start(current)
                };
                let at = code_start.unwrap_or_else(|| {
                    if self.source_mode {
                        0
                    } else {
                        BlockPrefix::parse(&line).quote_prefix(&line).len()
                    }
                });
                if outdent {
                    (at, text::indent_prefix_bytes(&line[at..], width, width), "")
                } else if code_start.is_some() {
                    let unit = code_unit
                        .get_or_insert_with(|| settings::get(cx).code_indent_style.unit(width));
                    (at, 0, unit.as_str())
                } else {
                    spaces = " ".repeat(width);
                    (at, 0, spaces.as_str())
                }
            };
            let inserted = insertion.len();
            let position = snapshot.rope.line_to_char(current) + line[..at].chars().count();
            for (original, mapped) in [(self.cursor, &mut cursor), (self.anchor, &mut anchor)] {
                if original >= position {
                    let added = if !selection.is_empty()
                        && original == selection.start
                        && original == position
                    {
                        0
                    } else {
                        inserted
                    };
                    *mapped = *mapped + added - removed.min(original - position);
                }
            }
            replacement.push_str(&line[..at]);
            replacement.push_str(insertion);
            replacement.push_str(&line[at + removed..]);
        }
        let start = snapshot.rope.line_to_char(row);
        let end = snapshot.rope.line_to_char(end);
        if snapshot.rope.slice(start..end) == replacement {
            return;
        }
        if !structural {
            self.finish_vim_change();
        }
        self.replace_at(start..end, &replacement, cursor, cx);
        // replace_at normalizes collapsed carets away from hidden fences.
        // Restore both endpoints of the structural selection after that edit.
        self.cursor = cursor;
        self.anchor = anchor;
        if !structural {
            self.finish_vim_change();
        }
    }
}
