use super::*;

pub(crate) const PLACEHOLDER_SPACE: f32 = 40.;

/// Hidden rows include child sections, but exclude the heading itself.
fn section_body(outline: &[Heading], index: usize, lines: usize) -> Range<usize> {
    let heading = &outline[index];
    let end = outline[index + 1..]
        .iter()
        .find(|next| next.level <= heading.level)
        .map_or(lines, |next| next.line);
    heading.line + 1..end
}

impl Editor {
    fn section_gutter(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            bounds.origin,
            size(self.content_inset(bounds.size.width), bounds.size.height),
        )
    }

    fn section_controls(
        &self,
        bounds: Bounds<Pixels>,
        pointer: Point<Pixels>,
    ) -> Vec<(usize, Bounds<Pixels>)> {
        if self.source_mode {
            return Vec::new();
        }
        let gutter = self.section_gutter(bounds);
        let hovered = gutter.contains(&pointer);
        self.painted
            .iter()
            .filter_map(|row| {
                if row.column != 0 {
                    return None;
                }
                let index = self
                    .outline
                    .binary_search_by_key(&row.row, |heading| heading.line)
                    .ok()?;
                if self.outline_revision != Some(self.buffer.snapshot().revision)
                    && !self.section_folded(row.row)
                {
                    return None;
                }
                if (!hovered && !row.bounds.contains(&pointer) && !self.section_folded(row.row))
                    || section_body(&self.outline, index, self.buffer.rope().len_lines()).is_empty()
                {
                    return None;
                }
                let control_height = row.layout.line_height().min(22.);
                let control = Bounds::new(
                    point(
                        gutter.right() - px(26.),
                        row.origin.y + px((row.layout.line_height() - control_height) / 2.),
                    ),
                    size(px(22.), px(control_height)),
                );
                (control.bottom() > bounds.top() && control.top() < bounds.bottom())
                    .then_some((index, control))
            })
            .collect()
    }

    pub(crate) fn section_control_at(&self, pointer: Point<Pixels>) -> Option<usize> {
        let bounds = self.bounds?;
        if !bounds.contains(&pointer) {
            return None;
        }
        self.section_controls(bounds, pointer)
            .into_iter()
            .chain(self.section_placeholders())
            .find(|(_, control)| control.contains(&pointer))
            .map(|(index, _)| index)
    }

    fn section_placeholders(&self) -> Vec<(usize, Bounds<Pixels>)> {
        if self.source_mode {
            return Vec::new();
        }
        self.painted
            .iter()
            .filter_map(|row| {
                if !self.section_folded(row.row)
                    || row.source_end < self.buffer.rope().char_to_byte(self.line_end(row.row))
                {
                    return None;
                }
                let index = self
                    .outline
                    .binary_search_by_key(&row.row, |heading| heading.line)
                    .ok()?;
                let end = row.position(self.buffer.rope().char_to_byte(self.line_end(row.row)));
                let height = row.layout.line_height().min(22.);
                Some((
                    index,
                    Bounds::new(
                        end + point(px(6.), px((row.layout.line_height() - height) / 2.)),
                        size(px(32.), px(height)),
                    ),
                ))
            })
            .collect()
    }

    pub(crate) fn section_cursor(&self, pointer: Point<Pixels>) -> CursorStyle {
        if self.section_control_at(pointer).is_some() {
            CursorStyle::PointingHand
        } else if self
            .bounds
            .is_some_and(|bounds| self.section_gutter(bounds).contains(&pointer))
        {
            CursorStyle::Arrow
        } else {
            CursorStyle::IBeam
        }
    }

    pub(crate) fn paint_section_controls(
        &self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let theme = theme::theme(cx);
        let pointer = window.mouse_position();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (_, placeholder) in self.section_placeholders() {
                let hovered = placeholder.contains(&pointer);
                window.paint_quad(
                    fill(
                        placeholder,
                        rgb(if hovered {
                            theme.button_hover
                        } else {
                            theme.button
                        }),
                    )
                    .corner_radii(px(4.)),
                );
                let label_theme = theme::Theme {
                    editor_text: theme.muted,
                    ..theme
                };
                let mut label_typography = settings::Typography {
                    buffer_font_size: (f32::from(placeholder.size.height) - 4.).clamp(10., 16.)
                        as u8,
                    ..Default::default()
                };
                label_typography.document.line_height = f32::from(placeholder.size.height) as u8;
                let label = editor_layout::TextLayout::with_typography(
                    &language::RichLine {
                        text: "...".into(),
                        ..Default::default()
                    },
                    0,
                    false,
                    false,
                    placeholder.size.width,
                    language::Alignment::Center,
                    window,
                    &label_theme,
                    &label_typography,
                );
                label.paint(
                    placeholder.origin
                        - point(px(0.), (label.height() - placeholder.size.height) / 2.),
                    window,
                    cx,
                );
            }
            for (index, control) in self.section_controls(bounds, pointer) {
                if control.contains(&pointer) {
                    window.paint_quad(fill(control, rgb(theme.hover)).corner_radii(px(4.)));
                }
                let center = control.center();
                let folded = self.section_folded(self.outline[index].line);
                let icon = if folded {
                    ui::Icon::ChevronRight
                } else {
                    ui::Icon::ChevronDown
                };
                let side = ui::scaled(16., cx)
                    .min(control.size.width)
                    .min(control.size.height);
                window
                    .paint_svg(
                        Bounds::new(center - point(side / 2., side / 2.), size(side, side)),
                        icon.path().into(),
                        None,
                        TransformationMatrix::default(),
                        rgb(if control.contains(&pointer) {
                            theme.accent
                        } else {
                            theme.muted
                        })
                        .into(),
                        cx,
                    )
                    .ok();
            }
        });
    }

    pub(crate) fn section_folded(&self, row: usize) -> bool {
        self.folded_sections
            .iter()
            .any(|range| range.start == row + 1)
    }

    pub(crate) fn hidden_section(&self, row: usize) -> Option<Range<usize>> {
        if self.source_mode {
            return None;
        }
        self.folded_sections
            .iter()
            .filter(|range| range.contains(&row))
            .min_by_key(|range| range.start)
            .cloned()
    }

    pub(crate) fn sync_section_heights(&mut self) {
        self.scroll_heights.set_hidden(if self.source_mode {
            Vec::new()
        } else {
            self.folded_sections.clone()
        });
    }

    fn refresh_section_layout(&mut self) {
        self.scroll_heights.reset(self.buffer.rope().len_lines());
        self.sync_section_heights();
        self.painted.clear();
        self.scrollbar_drag = None;
        self.table_scroll.invalidate();
        self.table_resize.cancel_pointer();
        self.pending_scroll = None;
        if let Some(hidden) = self.hidden_section(self.top) {
            self.top = hidden.start - 1;
            self.column = 0;
            self.top_offset = 0.;
        }
    }

    pub(crate) fn clear_section_folds(&mut self) {
        if !self.folded_sections.is_empty() {
            self.folded_sections.clear();
            self.refresh_section_layout();
        }
    }

    pub(super) fn rebase_section_folds(
        &mut self,
        before: &text::Snapshot,
        spans: impl Clone + Iterator<Item = text::EditSpan>,
    ) {
        if self.folded_sections.is_empty() {
            return;
        }
        let after = self.buffer.rope();
        // The precise edits are in application order. Keep byte boundaries
        // until the final snapshot, even if history swapped in that rope all
        // at once. The enclosing parser edit must not invalidate the gaps.
        self.folded_sections = self
            .folded_sections
            .iter()
            .filter_map(|range| {
                let mut start = before.rope.line_to_byte(range.start - 1);
                let mut end = before.rope.line_to_byte(range.end);
                let at_eof = range.end == before.rope.len_lines();
                for edit in spans.clone() {
                    if edit.start_byte >= end {
                        continue; // The exclusive end has left affinity.
                    }
                    if edit.old_end_byte <= start {
                        start = edit.new_end_byte + start - edit.old_end_byte;
                        end = edit.new_end_byte + end - edit.old_end_byte;
                    } else {
                        return None;
                    }
                }
                let row = after.byte_to_line(start);
                if after.line_to_byte(row) != start {
                    return None;
                }
                let end_row = after.byte_to_line(end);
                let end = end_row
                    + usize::from(
                        at_eof && (end == after.len_bytes() || after.line_to_byte(end_row) != end),
                    );
                (row + 1 < end).then_some(row + 1..end)
            })
            .collect();
    }

    /// Edits were applied right to left, so their old byte spans are in the
    /// original snapshot. Sweep headings and edit boundaries in source order.
    pub(super) fn rebase_outline(&mut self, before: &text::Snapshot, edits: &[text::InputEdit]) {
        let mut edits = edits.iter().rev().peekable();
        let mut delta = 0isize;
        self.remap_outline(before, move |byte| {
            while let Some(edit) = edits.peek().filter(|edit| edit.old_end_byte <= byte) {
                delta += edit.new_end_byte as isize - edit.old_end_byte as isize;
                edits.next();
            }
            edits
                .peek()
                .is_none_or(|edit| edit.start_byte > byte)
                .then(|| byte.saturating_add_signed(delta))
        });
    }

    // Undo applies inverses in reverse order, and an Insert group can edit
    // the same row more than once. Its coordinates cannot use the batch sweep.
    pub(super) fn rebase_history_outline(
        &mut self,
        before: &text::Snapshot,
        spans: impl Clone + Iterator<Item = text::EditSpan>,
    ) {
        self.remap_outline(before, move |mut byte| {
            for edit in spans.clone() {
                if byte >= edit.old_end_byte {
                    byte = edit.new_end_byte + byte - edit.old_end_byte;
                } else if byte >= edit.start_byte {
                    return None;
                }
            }
            Some(byte)
        });
    }

    fn remap_outline(
        &mut self,
        before: &text::Snapshot,
        mut map: impl Clone + FnMut(usize) -> Option<usize>,
    ) {
        if self.outline.is_empty() {
            return;
        }
        let after = self.buffer.rope();
        let mut last_row = None;
        let headings = self.outline.iter().filter_map(move |heading| {
            let byte = map(before.rope.line_to_byte(heading.line))?;
            let row = after.byte_to_line(byte);
            // Joining two headings leaves at most one heading on this row.
            // Keep the first surviving anchor until the worker reparses it.
            (last_row.replace(row) != Some(row)).then_some((heading, row))
        });
        // Keep the last parsed numbers attached to their rebased headings.
        // The worker will renumber if the heading structure actually changed.
        if let Some(numbers) = &mut self.section_numbers {
            numbers.rebase_rows(headings.clone().map(|(heading, row)| (heading.line, row)));
        }
        self.outline = Arc::new(
            headings
                .map(|(heading, line)| Heading {
                    line,
                    ..heading.clone()
                })
                .collect(),
        );
    }

    pub(crate) fn reconcile_section_folds(&mut self) {
        let ranges = self
            .folded_sections
            .iter()
            .filter_map(|range| {
                let index = self
                    .outline
                    .binary_search_by_key(&(range.start - 1), |heading| heading.line)
                    .ok()?;
                let mut body = section_body(&self.outline, index, self.buffer.rope().len_lines());
                // Parsing may shorten an existing fold, but must not absorb
                // visible text added at its exclusive end while indexing.
                body.end = body.end.min(range.end);
                (!body.is_empty()).then_some(body)
            })
            .collect::<Vec<_>>();
        if ranges != self.folded_sections {
            self.folded_sections = ranges;
            self.refresh_section_layout();
            self.unfold_position(self.cursor);
        }
    }

    pub(crate) fn unfold_position(&mut self, position: usize) {
        if self.source_mode {
            return;
        }
        let row = self.buffer.rope().char_to_line(position);
        let count = self.folded_sections.len();
        self.folded_sections.retain(|range| !range.contains(&row));
        if count != self.folded_sections.len() {
            self.refresh_section_layout();
        }
    }

    pub(super) fn unfold_cursor_selections(&mut self) {
        if self.source_mode || self.folded_sections.is_empty() {
            return;
        }
        let mut ranges: Vec<_> = self.cursor_ranges().collect();
        ranges.sort_unstable_by_key(|range| range.start);
        let rope = self.buffer.rope();
        let old = self.folded_sections.len();
        self.folded_sections.retain(|fold| {
            let start = rope.line_to_char(fold.start);
            let end = rope.line_to_char(fold.end);
            let index = ranges.partition_point(|range| range.end <= start && range.start < start);
            ranges.get(index).is_none_or(|range| range.start >= end)
        });
        if self.folded_sections.len() != old {
            self.refresh_section_layout();
        }
    }

    pub(crate) fn toggle_section(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.source_mode || self.marked.is_some() || index >= self.outline.len() {
            return;
        }
        if self.outline_revision != Some(self.buffer.snapshot().revision)
            && !self.section_folded(self.outline[index].line)
        {
            return;
        }
        let body = section_body(&self.outline, index, self.buffer.rope().len_lines());
        if body.is_empty() {
            return;
        }
        if self.section_folded(body.start - 1) {
            self.folded_sections
                .retain(|range| range.start != body.start);
        } else {
            // Clear selection before hiding text: subsequent typing must not
            // silently replace an invisible selection.
            self.clear_multi_cursor();
            self.cursor = self.buffer.rope().line_to_char(body.start - 1);
            self.anchor = self.cursor;
            self.unfold_position(self.cursor);
            self.folded_sections.push(body);
        }
        self.selection_drag = None;
        self.pending_select_all = None;
        self.refresh_section_layout();
        self.caret_reveal = None;
        self.request_analysis(false);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::section_body;
    use language::Heading;

    #[test]
    fn sections_stop_at_same_or_higher_level() {
        let outline = [(0, 1), (2, 2), (4, 3), (6, 2), (8, 1)].map(|(line, level)| Heading {
            line,
            level,
            title: String::new(),
            ..Default::default()
        });
        assert_eq!(section_body(&outline, 0, 10), 1..8);
        assert_eq!(section_body(&outline, 1, 10), 3..6);
        assert_eq!(section_body(&outline, 4, 10), 9..10);
    }

    #[gpui::test]
    fn disjoint_multicursor_edits_rebase_outline_and_keep_the_fold_between_them(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::multi_cursor::CursorEdit;
        use gpui::AppContext;
        cx.update(theme::init);
        let editor = cx.new(|cx| {
            let mut editor = super::Editor::with_contents(
                None,
                "# A\ncat\n# B\nbody\n# C\ncat\n# D\nrest\n",
                cx,
            );
            editor.source_mode = false;
            editor.outline = std::sync::Arc::new(
                [0, 2, 4, 6]
                    .into_iter()
                    .map(|line| Heading {
                        line,
                        level: 1,
                        title: String::new(),
                        ..Default::default()
                    })
                    .collect(),
            );
            editor.folded_sections.push(3..4);
            editor
        });
        cx.update(|cx| {
            editor.update(cx, |editor, cx| {
                let edits = [1, 5].map(|row| {
                    let at = editor.buffer.rope().line_to_char(row);
                    CursorEdit::replace(at..at + 3, "甲\n乙".into())
                });
                editor.apply_cursor_edits(edits.into(), false, cx);
                assert_eq!(editor.folded_sections, vec![4..5]);
                assert_eq!(
                    editor.outline.iter().map(|h| h.line).collect::<Vec<_>>(),
                    [0, 3, 5, 8]
                );
                assert!(editor.history_step(false, false, cx));
                assert_eq!(editor.folded_sections, vec![3..4]);
                assert_eq!(
                    editor.outline.iter().map(|h| h.line).collect::<Vec<_>>(),
                    [0, 2, 4, 6]
                );
                assert!(editor.history_step(true, false, cx));
                assert_eq!(editor.folded_sections, vec![4..5]);
                assert_eq!(
                    editor.outline.iter().map(|h| h.line).collect::<Vec<_>>(),
                    [0, 3, 5, 8]
                );
            })
        });
    }

    #[gpui::test]
    fn folding_navigation_modes_and_edits(cx: &mut gpui::TestAppContext) {
        use super::Editor;
        use gpui::AppContext;
        cx.update(theme::init);
        let editor = cx.new(|cx| {
            let mut editor = Editor::with_contents(None, "# A\nbody\n## B\nchild\n# C\nend", cx);
            editor.outline = std::sync::Arc::new(vec![
                Heading {
                    line: 0,
                    level: 1,
                    title: "A".into(),
                    ..Default::default()
                },
                Heading {
                    line: 2,
                    level: 2,
                    title: "B".into(),
                    ..Default::default()
                },
                Heading {
                    line: 4,
                    level: 1,
                    title: "C".into(),
                    ..Default::default()
                },
            ]);
            editor.outline_revision = Some(editor.buffer.snapshot().revision);
            editor
        });
        editor.update(cx, |editor, cx| {
            let before = editor.buffer.snapshot();
            editor.toggle_section(1, cx);
            editor.toggle_section(0, cx);
            assert_eq!(editor.hidden_section(3), Some(1..4));
            assert_eq!(
                editor.vertical_position(true),
                editor.buffer.rope().line_to_char(4)
            );
            assert_eq!(editor.scroll_heights.prefix(4), editor.line_height() as f64);
            editor.toggle_section(0, cx);
            assert!(editor.section_folded(2));
            editor.toggle_mode(cx);
            assert_eq!(editor.hidden_section(3), None);
            editor.toggle_mode(cx);
            assert_eq!(editor.hidden_section(3), Some(3..4));
            editor.move_cursor(editor.buffer.rope().line_to_char(3), false, cx);
            assert!(editor.folded_sections.is_empty());
            assert_eq!(editor.buffer.snapshot().revision, before.revision);
            assert_eq!(editor.buffer.rope(), &before.rope);
            editor.toggle_section(0, cx);
            editor.replace(0..0, "intro\n", cx);
            assert_eq!(editor.folded_sections, vec![2..5]);
            assert!(editor.outline_revision.is_none());
            editor.toggle_section(0, cx);
            assert!(editor.folded_sections.is_empty());
        });
    }

    #[gpui::test]
    fn gutter_controls_follow_hover_and_fold_state(cx: &mut gpui::TestAppContext) {
        use super::Editor;
        use gpui::{IntoElement, MouseButton, point, px, size};
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let source = format!("# {}\nbody\n# B\nend", "很长的章节标题 ".repeat(12));
            let mut editor = Editor::with_contents(None, &source, cx);
            editor.outline = std::sync::Arc::new(vec![
                Heading {
                    line: 0,
                    level: 1,
                    title: "A".into(),
                    ..Default::default()
                },
                Heading {
                    line: 2,
                    level: 1,
                    title: "B".into(),
                    ..Default::default()
                },
            ]);
            editor.outline_revision = Some(editor.buffer.snapshot().revision);
            editor
        });
        visual.simulate_resize(size(px(1000.), px(600.)));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        assert!(visual.debug_bounds("section-fold-0").is_none());
        let (position, body) = editor.update(visual, |editor, _| {
            let bounds = editor.bounds.unwrap();
            let body = bounds.center();
            assert!(editor.section_controls(bounds, body).is_empty());
            for (index, line) in [(0, 0), (1, 2)] {
                let heading = editor.painted.iter().find(|row| row.row == line).unwrap();
                // Include wrapped title lines, not just the first visual line.
                let pointer = heading.bounds.center();
                let controls = editor.section_controls(bounds, pointer);
                assert_eq!(controls.len(), 1);
                assert_eq!(controls[0].0, index);
                assert_eq!(editor.section_control_at(pointer), None);
                assert_eq!(editor.section_cursor(pointer), gpui::CursorStyle::IBeam);
            }
            let paragraph = editor.painted.iter().find(|row| row.row == 1).unwrap();
            assert!(
                editor
                    .section_controls(bounds, paragraph.bounds.center())
                    .is_empty()
            );
            let gutter = editor.section_gutter(bounds).center();
            let controls = editor.section_controls(bounds, gutter);
            assert_eq!(controls.len(), 2);
            assert_eq!(
                controls[0].1.center().y,
                editor.painted[0].origin.y + px(editor.painted[0].layout.line_height() / 2.)
            );
            assert_eq!(editor.section_cursor(body), gpui::CursorStyle::IBeam);
            assert_eq!(editor.section_cursor(gutter), gpui::CursorStyle::Arrow);
            assert_eq!(
                editor.section_cursor(controls[0].1.center()),
                gpui::CursorStyle::PointingHand
            );
            (controls[0].1.center(), body)
        });
        visual.simulate_mouse_move(position, None, Default::default());
        visual.simulate_mouse_down(position, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(position, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(body, None, Default::default());
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        let placeholder = editor.update(visual, |editor, _| {
            assert!(editor.section_folded(0));
            assert!(!editor.painted.iter().any(|row| row.row == 1));
            assert!(editor.painted.iter().any(|row| row.row == 2));
            assert!(!editor.is_dirty());
            let controls = editor.section_controls(editor.bounds.unwrap(), body);
            assert_eq!(controls.len(), 1);
            assert_eq!(controls[0].0, 0);
            assert!(editor.selection_drag.is_none());
            let placeholders = editor.section_placeholders();
            assert_eq!(placeholders.len(), 1);
            let placeholder = placeholders[0].1;
            let heading = editor.painted.iter().find(|row| row.row == 0).unwrap();
            assert!(heading.bounds.size.height > px(super::LINE_HEIGHT));
            assert!(placeholder.right() <= heading.bounds.right());
            assert!(placeholder.top() > heading.origin.y);
            assert_eq!(editor.section_control_at(placeholder.center()), Some(0));
            assert_eq!(
                editor.section_cursor(placeholder.center()),
                gpui::CursorStyle::PointingHand
            );
            editor.source_mode = true;
            assert!(editor.section_placeholders().is_empty());
            editor.source_mode = false;
            placeholder.center()
        });
        visual.simulate_mouse_move(placeholder, None, Default::default());
        visual.simulate_mouse_down(placeholder, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(placeholder, MouseButton::Left, Default::default());
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.update(visual, |editor, _| {
            assert!(!editor.section_folded(0));
            assert!(editor.section_placeholders().is_empty());
            assert!(editor.painted.iter().any(|row| row.row == 1));
            assert!(
                editor
                    .section_controls(editor.bounds.unwrap(), body)
                    .is_empty()
            );
            editor.source_mode = true;
            assert!(
                editor
                    .section_controls(editor.bounds.unwrap(), position)
                    .is_empty()
            );
        });
    }

    #[gpui::test]
    fn unrelated_edits_rebase_folds_through_undo_and_redo(cx: &mut gpui::TestAppContext) {
        use super::Editor;
        use crate::interaction::Command;
        use gpui::AppContext;
        cx.update(theme::init);
        let editor = cx.new(|cx| {
            let mut editor = Editor::with_contents(
                None,
                "前言\r\n# A\r\nhidden\r\n# B\r\nother\r\n# C\r\nlast",
                cx,
            );
            editor.outline = std::sync::Arc::new(
                [(1, "A"), (3, "B"), (5, "C")]
                    .map(|(line, title)| Heading {
                        line,
                        level: 1,
                        title: title.into(),
                        ..Default::default()
                    })
                    .to_vec(),
            );
            editor.outline_revision = Some(editor.buffer.snapshot().revision);
            editor.toggle_section(0, cx);
            editor.toggle_section(2, cx);
            editor
        });
        editor.update(cx, |editor, cx| {
            let position = editor.buffer.rope().line_to_char(4);
            editor.replace(position..position, "中文", cx);
            assert_eq!(editor.folded_sections, vec![2..3, 6..7]);
            editor.replace(0..0, "新增\r\n", cx);
            assert_eq!(editor.folded_sections, vec![3..4, 7..8]);
            assert!(editor.section_folded(2));
            assert_eq!(editor.outline[0].line, 2);
            editor.execute(Command::Undo, cx);
            assert_eq!(editor.folded_sections, vec![2..3, 6..7]);
            editor.execute(Command::Redo, cx);
            assert_eq!(editor.folded_sections, vec![3..4, 7..8]);
            // A direct edit to A expands only A, not the unrelated C section.
            let position = editor.buffer.rope().line_to_char(2) + 2;
            editor.replace(position..position + 1, "Renamed", cx);
            assert_eq!(editor.folded_sections, vec![7..8]);
            // Pending analysis must not prevent expanding an existing fold.
            editor.toggle_section(2, cx);
            assert!(editor.folded_sections.is_empty());
        });
    }

    #[gpui::test]
    fn enter_before_next_section_leaves_new_lines_visible(cx: &mut gpui::TestAppContext) {
        use super::Editor;
        use gpui::{IntoElement, point, px, size};
        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            let source = ["# A", "hidden", "# B", "body"].join(eol);
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &source, cx);
                editor.outline = std::sync::Arc::new(
                    [(0, "A"), (2, "B")]
                        .map(|(line, title)| Heading {
                            line,
                            level: 1,
                            title: title.into(),
                            ..Default::default()
                        })
                        .to_vec(),
                );
                editor.outline_revision = Some(editor.buffer.snapshot().revision);
                editor.toggle_section(0, cx);
                editor.move_cursor(editor.buffer.rope().line_to_char(2), false, cx);
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(1000.), px(600.)));
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            let original_y = editor.update(visual, |editor, _| {
                editor
                    .painted
                    .iter()
                    .find(|row| row.row == 2)
                    .unwrap()
                    .origin
                    .y
            });
            for added in 1..=2 {
                visual.simulate_keystrokes("enter");
                // The first Enter supplies a missing separator. Each Enter
                // then adds an editable paragraph plus its other separator.
                let heading_row = 3 + 2 * added;
                // Reconcile the rebased heading positions as the authoritative
                // parser would; the new gap must survive this asynchronous step.
                editor.update(visual, |editor, _| {
                    editor.outline_revision = Some(editor.buffer.snapshot().revision);
                    editor.reconcile_section_folds();
                });
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                editor.update(visual, |editor, _| {
                    assert_eq!(editor.folded_sections, vec![1..2]);
                    assert!(!editor.painted.iter().any(|row| row.row == 1));
                    for row in 2..heading_row {
                        assert_eq!(
                            editor.painted.iter().any(|item| item.row == row),
                            row % 2 == 1
                        );
                    }
                    let next = editor
                        .painted
                        .iter()
                        .find(|row| row.row == heading_row)
                        .unwrap();
                    assert_eq!(
                        next.origin.y,
                        original_y
                            + px(added as f32
                                * (editor.line_height()
                                    + f32::from(editor.typography.document.paragraph_margin)))
                    );
                    assert_eq!(
                        editor.buffer.rope().line(heading_row).to_string(),
                        format!("# B{eol}")
                    );
                });
            }
            visual.simulate_keystrokes("ctrl-z");
            visual.simulate_keystrokes("ctrl-y");
            editor.update(visual, |editor, _| {
                assert_eq!(editor.folded_sections, vec![1..2]);
                editor.reconcile_section_folds();
                assert_eq!(editor.folded_sections, vec![1..2]);
            });
        }
    }

    #[gpui::test]
    fn parsed_outline_reconciles_changed_section_boundaries(cx: &mut gpui::TestAppContext) {
        use super::Editor;
        use gpui::AppContext;
        cx.update(theme::init);
        let editor =
            cx.new(|cx| Editor::with_contents(None, "# A\nbody\n## B\nbody\n# C\nend", cx));
        editor.update(cx, |editor, _| {
            editor.folded_sections.push(1..6);
            editor.outline = std::sync::Arc::new(
                [(0, 1), (2, 2), (4, 1)]
                    .map(|(line, level)| Heading {
                        line,
                        level,
                        title: String::new(),
                        ..Default::default()
                    })
                    .to_vec(),
            );
            editor.reconcile_section_folds();
            assert_eq!(editor.folded_sections, vec![1..4]);
            assert_eq!(editor.scroll_heights.prefix(4), editor.line_height() as f64);
            editor.outline = std::sync::Arc::new(Vec::new());
            editor.reconcile_section_folds();
            assert!(editor.folded_sections.is_empty());
            assert_eq!(
                editor.scroll_heights.prefix(4),
                4. * editor.line_height() as f64
            );
        });
    }
}
