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
        if self.has_multi_cursor() && !outdent {
            let width = usize::from(settings::get(cx).tab_size).max(1);
            self.replace_cursors(&" ".repeat(width), cx);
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
            && let Some(mut plan) = worker.list_indent(&snapshot, start, outdent)
        {
            if plan.columns == 0 {
                return; // A first sibling cannot be nested under a previous item.
            }
            // Extend the same plan across selected siblings and their children.
            while plan.rows.end <= last {
                let Some(next) = worker
                    .list_indent(&snapshot, plan.rows.end, outdent)
                    .filter(|next| next.columns == plan.columns && next.rows.end > plan.rows.end)
                else {
                    break;
                };
                plan.rows.end = next.rows.end;
            }
            if plan.rows.end > last {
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

    /// Only code body indentation is editable here; Markdown container prefixes
    /// and fence delimiters keep their structural whitespace in both view modes.
    pub(super) fn code_indent_start(&self, row: usize) -> Option<usize> {
        let snapshot = self.buffer.snapshot();
        let block = self.edit_block_context(&snapshot, row);
        // Indented Markdown code is also marked `in_fence` by the parser.
        // Its leading spaces are syntax, not a configurable code indent.
        if !block.closed_fence || block.fence_lines.is_none() || block.fence.is_some() {
            return None;
        }
        let source = language::line_window(&snapshot, row, 0);
        Some(BlockPrefix::parse(&source).code_body_start(&source, &block))
    }

    fn apply_indent(
        &mut self,
        snapshot: &text::Snapshot,
        plan: language::ListIndent,
        structural: bool,
        cx: &mut Context<Self>,
    ) {
        let row = plan.rows.start;
        let end = plan.rows.end;
        let outdent = plan.columns < 0;
        let width = plan.columns.unsigned_abs();
        let prefix = BlockPrefix::parse(&language::line_window(snapshot, row, 0));
        let selection = self.selection();
        let selected_block = self.selected_code_block().is_some();
        let keep_start = !structural || selected_block;
        let mut code_unit = None;
        let quote_depth = if self.source_mode {
            0
        } else if structural {
            prefix.quote_markers.len()
        } else {
            usize::MAX
        };
        let mut replacement = String::new();
        let mut cursor = self.cursor;
        let mut anchor = self.anchor;
        for current in row..end {
            let line = snapshot.rope.line(current).to_string();
            if line.trim().is_empty() && (structural || !outdent) {
                replacement.push_str(&line);
                continue;
            }
            let child = BlockPrefix::parse(&line);
            let code_start = if !structural && !selected_block {
                self.code_indent_start(current)
            } else {
                None
            };
            let at = code_start.unwrap_or_else(|| {
                child
                    .quote_markers
                    .iter()
                    .take(quote_depth)
                    .next_back()
                    .map_or(0, |range| range.end)
            });
            let mut removed = 0;
            let mut columns = 0;
            if outdent && structural {
                // Markdown structural indentation counts each Tab as four
                // columns and restores any overshoot as spaces below.
                for byte in line[at..].bytes() {
                    if columns >= width || !matches!(byte, b' ' | b'\t') {
                        break;
                    }
                    removed += 1;
                    columns += if byte == b'\t' { 4 } else { 1 };
                }
            } else if outdent {
                removed = text::indent_prefix_bytes(&line[at..], width, width);
            }
            // Lazy continuation text belongs at the item's content column,
            // even when the original Markdown omitted all leading spaces.
            let lazy_padding = if !outdent
                && structural
                && let Some(marker) = &prefix.list
                && current > row
                && child.indent <= prefix.indent
                && child.list.is_none()
            {
                marker.range.end.saturating_sub(at + child.indent)
            } else {
                0
            };
            let padding = if outdent {
                if structural {
                    columns.saturating_sub(width)
                } else {
                    0
                }
            } else {
                width + lazy_padding
            };
            let spaces;
            let insertion = if !outdent && code_start.is_some() {
                code_unit
                    .get_or_insert_with(|| settings::get(cx).code_indent_style.unit(width))
                    .as_str()
            } else {
                spaces = " ".repeat(padding);
                spaces.as_str()
            };
            let inserted = insertion.len();
            let position = snapshot.rope.line_to_char(current) + line[..at].chars().count();
            for (original, mapped) in [(self.cursor, &mut cursor), (self.anchor, &mut anchor)] {
                if original >= position {
                    let added = if keep_start
                        && !selection.is_empty()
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
