//! Additional selections use half-open source character ranges, even in Vim
//! Visual mode. The primary endpoints still own scrolling and platform input.
pub(super) mod lines;

use super::*;
use crate::vim_edit::{BLOCK_REGISTER, CHAR_REGISTER, LINE_REGISTER, RegisterParts};
use ::vim::{InsertPosition, Mode, Occurrences, Operator, normal_position};

enum CursorSet {
    Explicit(Vec<Cursor>),
    Compact(lines::Lines),
}

impl Default for CursorSet {
    fn default() -> Self {
        Self::Explicit(Vec::new())
    }
}

#[derive(Default)]
pub(super) struct MultiCursor {
    cursors: CursorSet,
    block: Option<(crate::vim_block::BlockSelection, Range<usize>)>,
    primary_goal: Option<usize>,
    primary_id: u64,
    next_id: u64,
    epoch: u64,
    marked: Vec<Range<usize>>,
    wordwise: bool,
    column: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct Endpoints {
    /// Stable across motion and edits. Zero requests a fresh identity.
    pub id: u64,
    pub anchor: usize,
    pub head: usize,
    pub goal: Option<usize>,
}

impl Endpoints {
    pub fn caret(head: usize) -> Self {
        Self {
            id: 0,
            anchor: head,
            head,
            goal: None,
        }
    }

    pub fn collapse(self, head: usize) -> Self {
        Self {
            id: self.id,
            ..Self::caret(head)
        }
    }

    pub fn range(self, vim: &::vim::Vim, rope: &Rope) -> Range<usize> {
        vim.selection(rope, self.anchor, self.head)
            .unwrap_or_else(|| self.anchor.min(self.head)..self.anchor.max(self.head))
    }

    pub fn from_range(
        rope: &Rope,
        range: Range<usize>,
        mode: Option<Mode>,
        reversed: bool,
    ) -> Self {
        let end = if !range.is_empty() && mode.is_some_and(Mode::is_visual) {
            text::grapheme_boundary(rope, range.end, false)
        } else {
            range.end
        };
        let (anchor, head) = if reversed {
            (end, range.start)
        } else {
            (range.start, end)
        };
        Self {
            id: 0,
            anchor,
            head,
            goal: None,
        }
    }
}

#[derive(Clone)]
pub(super) struct Cursor {
    pub range: Range<usize>,
    pub endpoints: Endpoints,
}

pub(super) struct CursorEdit {
    pub range: Range<usize>,
    pub text: String,
    pub caret: usize,
    /// Source-body proof for this snapshot, not a proof about replacement text.
    pub plain_body: Option<super::editing::PlainEditBody>,
    /// A selection or caret to track through the edit, in pre-edit coordinates.
    pub selection_after: Option<Range<usize>>,
}

impl CursorEdit {
    pub fn replace(range: Range<usize>, text: String) -> Self {
        let caret = text.chars().count();
        Self::with_caret(range, text, caret)
    }

    pub fn with_caret(range: Range<usize>, text: String, caret: usize) -> Self {
        Self {
            range,
            text,
            caret,
            plain_body: None,
            selection_after: None,
        }
    }
}

fn keyword(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn surrounding_word(rope: &Rope, mut position: usize) -> Option<Range<usize>> {
    position = grapheme_start(rope, position);
    if !rope.get_char(position).is_some_and(keyword) {
        // At an insertion boundary such as `word| `, prefer the word to the left.
        position = text::grapheme_boundary(rope, position, false);
        if !rope.get_char(position).is_some_and(keyword) {
            return None;
        }
    }
    let left = text::grapheme_boundary(rope, position, false);
    let start = if left < position && rope.get_char(left).is_some_and(keyword) {
        text::word_boundary(rope, position, false)
    } else {
        position
    };
    Some(start..text::word_boundary(rope, position, true))
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end || a.start == b.start
}

fn grapheme_start(rope: &Rope, position: usize) -> usize {
    let previous = text::grapheme_boundary(rope, position, false);
    if text::grapheme_boundary(rope, previous, true) == position {
        position
    } else {
        previous
    }
}

/// Stream a literal query across rope chunks. A prefix table avoids rescanning
/// long repeated prefixes, and no copy of the rest of the document is needed.
fn literal_matches<'a>(
    rope: &'a Rope,
    span: Range<usize>,
    needle: &'a [char],
    prefixes: &'a [usize],
    backward: bool,
) -> impl Iterator<Item = Range<usize>> + 'a {
    let slice = rope.slice(span.clone());
    let chars = if backward {
        slice.chars_at(slice.len_chars()).reversed()
    } else {
        slice.chars()
    };
    let mut matched = 0;
    chars.enumerate().filter_map(move |(i, ch)| {
        while matched > 0 && ch != needle[matched] {
            matched = prefixes[matched - 1];
        }
        if ch == needle[matched] {
            matched += 1;
        }
        if matched == needle.len() {
            matched = prefixes[matched - 1];
            let consumed = i + 1;
            Some(if backward {
                let start = span.end - consumed;
                start..start + needle.len()
            } else {
                let end = span.start + consumed;
                end - needle.len()..end
            })
        } else {
            None
        }
    })
}

#[derive(Default)]
struct RegisterText {
    text: String,
    ranges: Vec<Range<usize>>,
}

impl RegisterText {
    // A single selection may span several Rope chunks.
    fn push<'a>(
        &mut self,
        index: usize,
        chunks: impl IntoIterator<Item = &'a str>,
        kind: Option<&str>,
    ) {
        if kind.is_none() || self.ranges.len() == index {
            if index > 0 && (kind != Some(LINE_REGISTER) || !self.text.ends_with('\n')) {
                self.text.push('\n');
            }
            if kind.is_some() {
                self.ranges.push(self.text.len()..self.text.len());
            }
        }
        self.text.extend(chunks);
        if let Some(range) = self.ranges.last_mut() {
            range.end = self.text.len();
        }
    }

    fn finish(self, kind: Option<&str>) -> ClipboardItem {
        let Self { text, ranges } = self;
        match kind {
            None => ClipboardItem::new_string(text),
            Some(kind) if ranges.len() == 1 && kind != BLOCK_REGISTER => {
                ClipboardItem::new_string_with_metadata(text, kind.into())
            }
            Some(kind) => ClipboardItem::new_string_with_json_metadata(
                text,
                RegisterParts {
                    kind: kind.into(),
                    ranges,
                },
            ),
        }
    }
}

fn cursor_selection(
    primary: (usize, usize),
    others: impl Iterator<Item = Cursor>,
) -> text::SelectionState {
    text::SelectionState::Multiple {
        primary,
        additional: others
            .map(|cursor| (cursor.endpoints.head, cursor.endpoints.anchor))
            .collect(),
    }
}

impl Editor {
    pub(super) fn has_multi_cursor(&self) -> bool {
        self.compact_lines().is_some() || !self.explicit_cursors().is_empty()
    }

    pub(super) fn clear_multi_cursor(&mut self) {
        if self.visual_block().is_some() {
            self.vim.set_mode(Some(Mode::Normal));
            self.anchor = self.cursor;
        }
        let epoch = self
            .multi_cursor
            .epoch
            .wrapping_add(u64::from(self.has_multi_cursor()));
        if self.has_multi_cursor() {
            self.finish_vim_change();
        }
        self.multi_cursor = MultiCursor {
            epoch,
            primary_id: self.primary_cursor_id(),
            next_id: self.multi_cursor.next_id,
            ..MultiCursor::default()
        };
    }

    pub(super) fn cursor_set_epoch(&self) -> u64 {
        self.multi_cursor.epoch
    }

    pub(super) fn primary_cursor_id(&self) -> u64 {
        self.multi_cursor.primary_id.max(1)
    }

    pub(super) fn reset_cursor_goal(&mut self) {
        self.multi_cursor.primary_goal = None;
    }

    pub(super) fn explicit_cursors(&self) -> &[Cursor] {
        match &self.multi_cursor.cursors {
            CursorSet::Explicit(cursors) => cursors,
            CursorSet::Compact(_) => &[],
        }
    }

    fn additional_cursors(&self) -> impl Iterator<Item = Cursor> + '_ {
        self.explicit_cursors().iter().cloned().chain(
            self.compact_lines()
                .into_iter()
                .flat_map(|lines| lines.additional(self.multi_cursor.primary_goal)),
        )
    }

    #[cfg(test)]
    fn additional_selections(&self) -> Vec<Range<usize>> {
        self.additional_cursors()
            .map(|cursor| cursor.range)
            .collect()
    }

    pub(super) fn additional_marks(&self) -> &[Range<usize>] {
        &self.multi_cursor.marked
    }

    pub(super) fn cursor_ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        std::iter::once(self.selection())
            .chain(self.additional_cursors().map(|cursor| cursor.range))
    }

    pub(super) fn cursor_endpoints(&self) -> impl Iterator<Item = Endpoints> + '_ {
        std::iter::once(Endpoints {
            id: self.primary_cursor_id(),
            anchor: self.anchor,
            head: self.cursor,
            goal: self.multi_cursor.primary_goal,
        })
        .chain(self.additional_cursors().map(|cursor| cursor.endpoints))
    }

    pub(super) fn visual_block(&self) -> Option<&crate::vim_block::BlockSelection> {
        self.multi_cursor
            .block
            .as_ref()
            .filter(|_| self.vim.mode() == Some(Mode::VisualBlock))
            .map(|(block, _)| block)
    }

    pub(super) fn primary_block_range(&self) -> Option<Range<usize>> {
        self.multi_cursor
            .block
            .as_ref()
            .filter(|_| self.vim.mode() == Some(Mode::VisualBlock))
            .map(|(_, range)| range.clone())
    }

    /// Materialize one ordinary selection per row for painting, clipboard,
    /// and parallel edits. Only the active corner drives block motions.
    pub(super) fn install_visual_block(&mut self, mut block: crate::vim_block::BlockSelection) {
        let rect = block.rect;
        let rows =
            std::iter::once(rect.head.row).chain(rect.rows().filter(|&r| r != rect.head.row));
        let cursors: Vec<_> = rows.filter_map(|row| block.cursor(self, row)).collect();
        let primary = cursors[0].range.clone();
        self.vim.set_mode(Some(Mode::VisualBlock));
        self.install_cursors(cursors);
        self.multi_cursor.block = Some((block, primary));
    }

    /// Keep the primary identity when selections converge. Motions retain
    /// each cursor's direction and desired column until it merges.
    pub(super) fn install_cursor_endpoints(&mut self, mut endpoints: Vec<Endpoints>) {
        let rope = self.buffer.rope();
        let mode = self.vim.mode();
        if mode == Some(Mode::Visual) {
            for endpoint in &mut endpoints {
                self.expand_inline_visual_endpoints(endpoint);
            }
        }
        let cursors = endpoints
            .into_iter()
            .map(|endpoints| Cursor {
                range: endpoints.range(&self.vim, rope),
                endpoints,
            })
            .collect();
        self.install_cursors(cursors);
    }

    fn install_cursors(&mut self, mut cursors: Vec<Cursor>) {
        self.multi_cursor.block = None;
        self.multi_cursor.epoch = self.multi_cursor.epoch.wrapping_add(1);
        for cursor in &mut cursors {
            if cursor.endpoints.id == 0 {
                self.multi_cursor.next_id = self.multi_cursor.next_id.max(1) + 1;
                cursor.endpoints.id = self.multi_cursor.next_id;
            }
        }
        let Some(first) = cursors.first() else {
            self.multi_cursor.cursors = CursorSet::default();
            return;
        };
        let primary = first.endpoints.id;
        // For coincident secondaries keep the older ID, matching boundary
        // merges in the compact set. Merge in place without two scratch vectors.
        cursors.sort_unstable_by_key(|c| (c.range.start, c.range.end, c.endpoints.id));
        cursors.dedup_by(|next, prev| {
            if !overlaps(&prev.range, &next.range) {
                return false;
            }
            let range = prev.range.start..prev.range.end.max(next.range.end);
            if next.endpoints.id == primary {
                std::mem::swap(next, prev);
            }
            if prev.range != range {
                let reversed = prev.endpoints.head < prev.endpoints.anchor;
                prev.endpoints = Endpoints {
                    id: prev.endpoints.id,
                    ..Endpoints::from_range(
                        self.buffer.rope(),
                        range.clone(),
                        self.vim.mode(),
                        reversed,
                    )
                };
                prev.range = range;
            }
            true
        });
        let rank = cursors
            .iter()
            .position(|c| c.endpoints.id == primary)
            .unwrap();
        let head = cursors.remove(rank).endpoints;
        self.multi_cursor.primary_id = primary;
        self.anchor = head.anchor;
        self.cursor = head.head;
        self.multi_cursor.primary_goal = head.goal;
        self.multi_cursor.cursors = CursorSet::Explicit(cursors);
    }

    pub(super) fn cursor_set_changed(&mut self, reveal: bool, cx: &mut Context<Self>) {
        self.multi_cursor.wordwise = false;
        self.multi_cursor.column = None;
        self.vim_session.replace_steps.clear();
        self.multi_cursor.marked.clear();
        self.marked = None;
        self.pending_select_all = None;
        self.reconcile_preview_edit();
        if reveal {
            self.reveal_cursor();
        } else {
            self.caret_reveal = None;
        }
        self.request_analysis(false);
        cx.notify();
    }

    pub(super) fn cursor_history(&self) -> text::SelectionState {
        if self.has_multi_cursor() && self.visual_block().is_none() {
            cursor_selection((self.cursor, self.anchor), self.additional_cursors())
        } else {
            text::SelectionState::Single(self.cursor, self.anchor)
        }
    }

    pub(super) fn restore_cursor_history(
        &mut self,
        selection: text::SelectionState,
        collapse: bool,
    ) {
        let (primary, additional) = match selection {
            text::SelectionState::Single(head, anchor) => ((head, anchor), Vec::new()),
            text::SelectionState::Multiple {
                primary,
                additional,
            } => (primary, additional),
        };
        let len = self.buffer.rope().len_chars();
        self.install_edited_cursor_endpoints(
            std::iter::once(primary)
                .chain(additional)
                .map(|(head, anchor)| {
                    let head = head.min(len);
                    Endpoints {
                        id: 0,
                        head,
                        anchor: if collapse { head } else { anchor.min(len) },
                        goal: None,
                    }
                })
                .collect(),
        );
    }

    fn install_edited_cursor_endpoints(&mut self, mut endpoints: Vec<Endpoints>) {
        // Projection uses the primary endpoints for active Markdown syntax.
        // They must already refer to the new rope before projecting any caret.
        self.cursor = endpoints[0].head;
        self.anchor = endpoints[0].anchor;
        if self.vim.mode() == Some(Mode::Normal) {
            for endpoint in &mut endpoints {
                if endpoint.anchor == endpoint.head {
                    *endpoint = endpoint.collapse(self.vim_normal_at(endpoint.head));
                }
            }
        }
        self.install_cursor_endpoints(endpoints);
    }

    pub(super) fn vim_normal_at(&self, at: usize) -> usize {
        let rope = self.buffer.rope();
        // A hidden closer can map the previous source character to an
        // end-of-line insertion boundary. Clip in display space in that case.
        let clipped = normal_position(rope, at);
        if self.source_mode {
            return clipped;
        }
        let mapped = self.rendered_caret(clipped);
        // A cell-end caret is a navigation stop before crossing to the
        // adjacent cell, not the physical end of the document line.
        if self.cell_at(mapped).is_some() {
            return mapped;
        }
        let (base, projection) = self.project_position(mapped);
        let local = rope.char_to_byte(mapped).saturating_sub(base);
        let hit = projection.source_to_display(local);
        let stop = crate::layout::TextLayout::cursor_byte(&projection.rich.text, hit, true);
        if stop != hit
            && let Some(glyph) = projection.source_range_for_display(stop..hit)
        {
            return rope.byte_to_char(base + glyph.start);
        }
        mapped
    }

    pub(super) fn transition_vim_mode(
        &mut self,
        mode: Option<Mode>,
        escape: bool,
        cx: &mut Context<Self>,
    ) {
        let previous = self.vim.mode();
        let rope = self.buffer.rope();
        if mode == Some(Mode::VisualBlock) {
            let head = normal_position(rope, self.cursor);
            let anchor = if self.vim.is_visual() {
                self.anchor
            } else {
                head
            };
            self.install_visual_block(crate::vim_block::BlockSelection::new(self, anchor, head));
            self.cursor_set_changed(false, cx);
            return;
        }
        if let Some(block) = self.visual_block() {
            // v/V/o and Escape operate on the corners, not the projection of
            // the rectangle on the last row.
            let snapshot = self.buffer.snapshot();
            (self.anchor, self.cursor) = (
                block.offset(&snapshot, block.rect.anchor),
                block.offset(&snapshot, block.rect.head),
            );
            self.multi_cursor.cursors = CursorSet::default();
        }
        if mode == Some(Mode::Normal) {
            self.finish_inline_edit();
        }
        self.vim.set_mode(mode);
        if escape
            && previous == Some(Mode::Insert)
            && mode == Some(Mode::Normal)
            && self.escape_lines(cx)
        {
            return;
        }
        let rope = self.buffer.rope();
        let endpoints = self
            .cursor_endpoints()
            .map(|e| {
                if mode.is_some_and(Mode::is_visual) {
                    return if previous.is_some_and(Mode::is_visual) {
                        Endpoints { goal: None, ..e }
                    } else {
                        e.collapse(normal_position(rope, e.head))
                    };
                }
                let mut head = e.head;
                if escape && matches!(previous, Some(Mode::Insert | Mode::Replace)) {
                    let start = self.cell_at(head).map_or_else(
                        || rope.line_to_char(rope.char_to_line(head)),
                        |(_, cell)| rope.byte_to_char(cell.bytes.start),
                    );
                    head = if head > start {
                        text::grapheme_boundary(rope, head, false).max(start)
                    } else {
                        start
                    };
                }
                if mode == Some(Mode::Normal) {
                    head = self.vim_normal_at(head);
                }
                e.collapse(head)
            })
            .collect();
        if mode.is_none() {
            self.vim_yank = None;
        }
        self.install_cursor_endpoints(endpoints);
        self.painted.clear();
        self.cursor_set_changed(!mode.is_some_and(Mode::is_visual), cx);
    }

    pub(super) fn insert_at_cursors(&mut self, position: InsertPosition, cx: &mut Context<Self>) {
        if self.reenter_lines(position, cx) {
            return;
        }
        let endpoints = self
            .cursor_endpoints()
            .zip(self.cursor_ranges())
            .map(|(e, range)| {
                let head = if self.vim.is_visual() {
                    if position == InsertPosition::After {
                        if self.vim.mode() == Some(Mode::VisualLine) {
                            let row = self
                                .buffer
                                .rope()
                                .char_to_line(range.end.saturating_sub(1).max(range.start));
                            self.line_end(row)
                        } else {
                            range.end
                        }
                    } else {
                        range.start
                    }
                } else {
                    self.vim_insert_destination(position, e.head)
                };
                if !self.vim.is_visual()
                    && position == InsertPosition::Cursor
                    && let Some(field) = self.code_language_range()
                {
                    return Endpoints {
                        anchor: field.end,
                        head: field.start,
                        goal: None,
                        ..e
                    };
                }
                // Normal `a` advances one source grapheme. That can land
                // inside a rendered marker (e.g. between `-` and its space).
                // Visual `A` already has the selection's exclusive end.
                let head = if (position == InsertPosition::After && !self.vim.is_visual())
                    || self.code_language.is_some()
                {
                    self.rendered_caret(head)
                } else {
                    head
                };
                e.collapse(head)
            })
            .collect();
        self.vim.set_mode(Some(Mode::Insert));
        self.install_cursor_endpoints(endpoints);
        self.cursor_set_changed(true, cx);
    }

    pub(super) fn vim_insert_destination(&self, position: InsertPosition, head: usize) -> usize {
        if position == InsertPosition::After
            && let Some(rule) = self.rule_at(head)
        {
            return rule.end;
        }
        let rope = self.buffer.rope();
        let raw = position.destination(rope, head);
        // Vim line edges belong to the visible row. Never insert on the
        // other side of its outer pipe, even after returning to Normal.
        if matches!(position, InsertPosition::First | InsertPosition::End)
            && let Some((_, cell)) = self.cell_at(raw)
        {
            return rope.byte_to_char(if position == InsertPosition::First {
                cell.bytes.start
            } else {
                cell.bytes.end
            });
        }
        if position == InsertPosition::First {
            self.rendered_line_insert_start(raw)
        } else {
            raw
        }
    }

    fn can_add_cursors(&self) -> bool {
        self.can_edit_document()
            && self.code_language.is_none()
            && self.marked.is_none()
            && self.vim.mode() != Some(Mode::Replace)
    }

    fn set_cursor_ranges(
        &mut self,
        primary: Range<usize>,
        additional: Vec<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        self.finish_vim_change();
        self.selection_drag = None;
        self.dragging = false;
        let mut identities: std::collections::HashMap<_, _> = self
            .cursor_ranges()
            .zip(self.cursor_endpoints().map(|e| e.id))
            .collect();
        let primary_id = identities.remove(&primary).unwrap_or_default();
        self.anchor = primary.start;
        self.cursor = primary.end;
        self.adopt_host_selection();
        let mut endpoints = vec![Endpoints {
            id: primary_id,
            anchor: self.anchor,
            head: self.cursor,
            goal: None,
        }];
        endpoints.extend(additional.into_iter().map(|range| {
            let id = identities.remove(&range).unwrap_or_default();
            Endpoints {
                id,
                ..Endpoints::from_range(self.buffer.rope(), range, self.vim.mode(), false)
            }
        }));
        self.install_cursor_endpoints(endpoints);
        let (wordwise, column) = (self.multi_cursor.wordwise, self.multi_cursor.column);
        self.unfold_cursor_selections();
        self.cursor_set_changed(true, cx);
        self.multi_cursor.wordwise = wordwise;
        self.multi_cursor.column = column;
    }

    /// Native select-next expands a caret first; Vim Normal defaults to two
    /// steps so the same chord also selects the next occurrence, as in Zed.
    pub(super) fn select_occurrences(
        &mut self,
        mut count: usize,
        action: Occurrences,
        cx: &mut Context<Self>,
    ) {
        if !self.can_add_cursors() {
            return;
        }
        let rope = self.buffer.rope();
        let selection = self.selection();
        let (seed, wordwise) = if selection.is_empty() {
            let Some(word) = surrounding_word(rope, self.cursor) else {
                return;
            };
            (word, true)
        } else {
            (selection.clone(), self.multi_cursor.wordwise)
        };
        if !self.editable_cursor_range(&seed) {
            return;
        }
        let all = action == Occurrences::All;
        let skip = matches!(action, Occurrences::Skip { .. });
        let backward = matches!(
            action,
            Occurrences::Add { backward: true } | Occurrences::Skip { backward: true }
        );
        let mut additional: Vec<_> = if all {
            Vec::new()
        } else {
            self.cursor_ranges()
                .skip(1)
                .map(|range| {
                    if selection.is_empty() && range.is_empty() {
                        surrounding_word(rope, range.start)
                            .filter(|r| self.editable_cursor_range(r))
                            .unwrap_or(range)
                    } else {
                        range
                    }
                })
                .collect()
        };
        if selection.is_empty() {
            count = count.saturating_sub(1);
        }
        let mut newest = seed.clone();
        if all || count > 0 {
            let mut needle: Vec<_> = rope.slice(seed.clone()).chars().collect();
            if backward {
                needle.reverse();
            }
            let mut prefixes = vec![0; needle.len()];
            for i in 1..needle.len() {
                let mut n = prefixes[i - 1];
                while n > 0 && needle[i] != needle[n] {
                    n = prefixes[n - 1];
                }
                prefixes[i] = n + usize::from(needle[i] == needle[n]);
            }
            let mut occupied = additional.clone();
            occupied.push(seed.clone());
            // Existing disjoint carets may expand to the same word.
            occupied.retain(|r| !r.is_empty());
            occupied.sort_unstable_by_key(|r| r.start);
            let mut furthest = 0;
            occupied.retain_mut(|r| {
                r.start = r.start.max(furthest);
                furthest = furthest.max(r.end);
                r.start < r.end
            });
            let mut spans = [seed.end..rope.len_chars(), 0..seed.start];
            if backward {
                spans.reverse();
            }
            'spans: for span in spans {
                let mut previous = None;
                for found in literal_matches(rope, span, &needle, &prefixes, backward) {
                    let index = occupied.partition_point(|r| r.end <= found.start);
                    if previous.as_ref().is_some_and(|r| overlaps(r, &found))
                        || occupied.get(index).is_some_and(|r| overlaps(r, &found))
                        || (wordwise
                            && ((found.start > 0
                                && rope
                                    .get_char(text::grapheme_boundary(rope, found.start, false))
                                    .is_some_and(keyword))
                                || rope.get_char(found.end).is_some_and(keyword)))
                        || grapheme_start(rope, found.start) != found.start
                        || grapheme_start(rope, found.end) != found.end
                        || !self.editable_cursor_range(&found)
                    {
                        continue;
                    }
                    previous = Some(found.clone());
                    if all {
                        additional.push(found);
                    } else {
                        let old = std::mem::replace(&mut newest, found);
                        if !skip {
                            additional.push(old);
                        }
                        count -= 1;
                        if count == 0 {
                            break 'spans;
                        }
                    }
                }
            }
        }
        self.multi_cursor.wordwise = wordwise;
        self.multi_cursor.column = None;
        self.set_cursor_ranges(newest, additional, cx);
    }

    pub(super) fn editable_cursor_range(&self, range: &Range<usize>) -> bool {
        if self.source_mode {
            return true;
        }
        let snapshot = self.buffer.snapshot();
        let rope = &snapshot.rope;
        let row = rope.char_to_line(range.start);
        let (start, projection) = if self.editable_cursor_block(&snapshot, row) {
            if self.plain_edit_body(row).is_some_and(|body| {
                body.range.contains(&range.start) && range.end <= body.range.end
            }) {
                return true;
            }
            self.project_position(range.start)
        } else {
            // A table is not an editable text block, but each rendered cell
            // is. cell_at also snaps pipes and padding to the nearest cell.
            let Some((_, cell)) = self.cell_at(range.start) else {
                return false;
            };
            if rope.char_to_byte(range.start) < cell.bytes.start
                || rope.char_to_byte(range.end) > cell.bytes.end
            {
                return false;
            }
            let (base, _, projection) = self.project_cell(&cell);
            (base, projection)
        };
        let start_byte = rope.char_to_byte(range.start).saturating_sub(start);
        let end_byte = rope.char_to_byte(range.end).saturating_sub(start);
        if let Some(rule) = projection.rule_source() {
            return (start_byte..end_byte) == *rule
                || (range.is_empty() && (start_byte == rule.start || start_byte == rule.end));
        }
        // Don't select invisible words (e.g. a link destination).
        range.is_empty()
            || projection
                .glyphs
                .iter()
                .any(|glyph| glyph.source.start < end_byte && glyph.source.end > start_byte)
    }

    pub(super) fn editable_cursor_block(&self, snapshot: &text::Snapshot, row: usize) -> bool {
        if self.collapsed_properties_at(snapshot, row).is_some() {
            return false;
        }
        let context = self.edit_block_context(snapshot, row);
        if context.unverified
            || self.hides_block_separator(row, &context)
            || context
                .table
                .as_ref()
                .is_some_and(|table| table.is_complete(snapshot))
            || context.fence == Some(language::FenceRole::Close)
            || crate::code_block::hidden_fence(&context)
        {
            return false;
        }
        if self.preview_edit_mode_at(row).is_some() {
            return true;
        }
        if !context.in_fence && snapshot.rope.line(row).len_chars() <= language::ROW_CHARS {
            let line = std::borrow::Cow::from(snapshot.rope.line(row));
            if context.image_embed(&line).is_some() {
                return false;
            }
        }
        self.painted_formula_preview_at(row).is_none()
            && !(context.closed_fence
                && context
                    .fence_lines
                    .as_ref()
                    .is_some_and(|lines| ::mermaid::Diagram::is_preview(snapshot, lines.clone())))
    }

    pub(super) fn add_cursor(&mut self, position: usize, cx: &mut Context<Self>) {
        let position = if self.vim.mode() == Some(Mode::Normal) {
            self.vim_normal_at(position)
        } else {
            position
        };
        let range = position..position;
        if self.vim.is_visual() || !self.can_add_cursors() || !self.editable_cursor_range(&range) {
            return;
        }
        let additional: Vec<_> = self.cursor_ranges().collect();
        if additional
            .iter()
            .any(|r| r.contains(&position) || r.start == position || !self.editable_cursor_range(r))
        {
            return;
        }
        self.multi_cursor.wordwise = false;
        self.multi_cursor.column = None;
        self.set_cursor_ranges(range, additional, cx);
    }

    pub(super) fn add_cursor_vertically(&mut self, down: bool, cx: &mut Context<Self>) {
        if self.vim.is_visual() || !self.can_add_cursors() {
            return;
        }
        let rope = self.buffer.rope();
        let row = rope.char_to_line(self.cursor);
        let line = ::vim::line_bounds(rope, row);
        let column = self.multi_cursor.column.unwrap_or(self.cursor - line.start);
        let mut target = row;
        while let Some(next) = target.checked_add_signed(if down { 1 } else { -1 })
            && next < rope.len_lines()
        {
            target = next;
            let line = ::vim::line_bounds(rope, target);
            let raw = grapheme_start(rope, (line.start + column).min(line.end));
            let position = self.rendered_caret(raw);
            if rope.char_to_line(position) == target
                && self.editable_cursor_range(&(position..position))
            {
                self.add_cursor(position, cx);
                self.multi_cursor.column = Some(column);
                break;
            }
        }
    }

    pub(super) fn insert_on_selected_lines(
        &mut self,
        edge: InsertPosition,
        cx: &mut Context<Self>,
    ) {
        if !self.can_add_cursors() {
            return;
        }
        if self.begin_lines(edge, cx) {
            return;
        }
        let rope = self.buffer.rope();
        let mut rows: Vec<_> = self
            .cursor_endpoints()
            .flat_map(|e| {
                rope.char_to_line(e.anchor.min(e.head))..=rope.char_to_line(e.anchor.max(e.head))
            })
            .collect();
        rows.sort_unstable();
        rows.dedup();
        let primary_row = rope.char_to_line(self.cursor);
        let mut positions = Vec::new();
        for row in rows {
            let position = self.vim_insert_destination(edge, rope.line_to_char(row));
            if rope.char_to_line(position) == row
                && self.editable_cursor_range(&(position..position))
            {
                positions.push((row, position..position));
            }
        }
        if positions.is_empty() {
            return;
        }
        let index = positions
            .partition_point(|(row, _)| *row < primary_row)
            .min(positions.len() - 1);
        let primary = positions.remove(index);
        let mut by_row: std::collections::HashMap<_, _> = self
            .cursor_endpoints()
            .map(|e| (rope.char_to_line(e.head), e.id))
            .collect();
        by_row.insert(primary_row, self.primary_cursor_id());
        self.begin_vim_change(::vim::Command::InsertOnSelectedLines(edge));
        self.vim.set_mode(Some(Mode::Insert));
        let endpoints = std::iter::once(primary)
            .chain(positions)
            .map(|(row, r)| Endpoints {
                id: by_row.remove(&row).unwrap_or_default(),
                ..Endpoints::caret(r.start)
            })
            .collect();
        self.install_cursor_endpoints(endpoints);
        self.cursor_set_changed(true, cx);
    }

    pub(super) fn replace_cursors(&mut self, text: &str, cx: &mut Context<Self>) {
        let ranges = self.cursor_ranges().collect();
        if self.vim.mode() == Some(Mode::Replace) && !text.is_empty() {
            self.vim_replace_input(ranges, text, false, cx);
            return;
        }
        self.edit_cursors(ranges, text, false, cx);
    }

    pub(super) fn move_cursors_horizontally(&mut self, forward: bool, cx: &mut Context<Self>) {
        use ::vim::Motion::{Left, Right};
        if self.move_lines(if forward { Right } else { Left }, 1, cx) {
            return;
        }
        let endpoints = self
            .cursor_endpoints()
            .zip(self.cursor_ranges())
            .map(|(e, range)| {
                let position = if range.is_empty() {
                    self.visual_step_from(range.start, forward)
                } else if forward {
                    range.end
                } else {
                    range.start
                };
                e.collapse(if self.editable_cursor_range(&(position..position)) {
                    position
                } else {
                    range.start
                })
            })
            .collect();
        self.finish_vim_change();
        self.install_cursor_endpoints(endpoints);
        self.cursor_set_changed(true, cx);
    }

    pub(super) fn delete_at_cursors(&mut self, backward: bool, word: bool, cx: &mut Context<Self>) {
        if !word && self.edit_lines("", usize::from(backward), usize::from(!backward), false, cx) {
            return;
        }
        let edits: Vec<_> = self
            .cursor_ranges()
            .map(|range| self.plan_cursor_deletion(range, backward, word))
            .collect();
        if let Some(edit) = edits.first()
            && !edit.range.is_empty()
        {
            self.record_vim_input(&edit.range, "", edit.range.start);
        }
        self.apply_cursor_edits(edits, false, cx);
    }

    pub(super) fn copy_cursors(&self, cx: &mut Context<Self>) {
        let register = self.visual_block().map(|_| BLOCK_REGISTER);
        self.copy_cursor_ranges(self.cursor_ranges().collect(), register, cx);
    }

    pub(super) fn copy_cursor_ranges(
        &self,
        mut ranges: Vec<Range<usize>>,
        register: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let block = register == Some(BLOCK_REGISTER);
        if !block {
            ranges.retain(|r| !r.is_empty());
        }
        ranges.sort_unstable_by_key(|range| range.start);
        if ranges.is_empty() {
            return;
        }
        let mut output = RegisterText::default();
        for (index, range) in ranges.into_iter().enumerate() {
            output.push(index, self.buffer.rope().slice(range).chunks(), register);
        }
        cx.write_to_clipboard(output.finish(register));
    }

    /// Apply parallel replacements to the original coordinates, right to
    /// left. Compute the resulting carets before publishing the batch so no
    /// intermediate state reaches layout or the syntax worker.
    fn edit_cursors(
        &mut self,
        ranges: Vec<Range<usize>>,
        value: &str,
        composing: bool,
        cx: &mut Context<Self>,
    ) -> Option<(Range<usize>, Vec<Range<usize>>)> {
        if let Some(range) = ranges.first()
            && !(range.is_empty() && value.is_empty())
        {
            self.record_vim_input(range, value, range.start + value.chars().count());
        }
        let inserted = self.apply_cursor_edits(
            ranges
                .into_iter()
                .map(|range| {
                    let edit = CursorEdit::replace(range, value.to_owned());
                    if composing {
                        self.plan_structural_input(&edit.range, value, edit.caret)
                            .map_or(edit, |(planned, _)| planned)
                    } else {
                        self.plan_user_edit(edit, self.vim.is_visual(), false)
                    }
                })
                .collect(),
            composing,
            cx,
        )?;
        if composing {
            // The generated paragraph separators aren't IME text. Each
            // post-edit head is at the end of its own composition payload.
            let len = value.chars().count();
            let mut marks = self
                .cursor_endpoints()
                .map(|e| e.head.saturating_sub(len)..e.head);
            Some((marks.next()?, marks.collect()))
        } else {
            Some(inserted)
        }
    }

    pub(super) fn apply_cursor_edits(
        &mut self,
        ordered: Vec<CursorEdit>,
        composing: bool,
        cx: &mut Context<Self>,
    ) -> Option<(Range<usize>, Vec<Range<usize>>)> {
        let mode = if self.vim.is_visual() {
            Some(Mode::Normal)
        } else {
            self.vim.mode()
        };
        self.apply_cursor_edits_in_mode(ordered, composing, mode, cx)
    }

    pub(super) fn apply_cursor_edits_in_mode(
        &mut self,
        ordered: Vec<CursorEdit>,
        composing: bool,
        mode: Option<Mode>,
        cx: &mut Context<Self>,
    ) -> Option<(Range<usize>, Vec<Range<usize>>)> {
        self.apply_edits_tracking(ordered, composing, mode, None, cx)
    }

    /// Structural edits can affect many rows per cursor. Track the original
    /// endpoints independently of the edit count, including duplicate rows.
    pub(super) fn apply_edits_tracking(
        &mut self,
        ordered: Vec<CursorEdit>,
        composing: bool,
        mode: Option<Mode>,
        endpoints: Option<Vec<Endpoints>>,
        cx: &mut Context<Self>,
    ) -> Option<(Range<usize>, Vec<Range<usize>>)> {
        if !self.can_edit_document() {
            return None;
        }
        let mut history_selection = self
            .buffer
            .needs_history_selection()
            .then(|| self.cursor_history());
        let mut ordered: Vec<_> = ordered
            .into_iter()
            .zip(
                self.cursor_endpoints()
                    .map(|e| e.id)
                    .chain(std::iter::repeat(0)),
            )
            .enumerate()
            .map(|(i, (edit, id))| (edit, id, i == 0))
            .collect();
        ordered.sort_by_key(|(edit, _, _)| (edit.range.start, edit.range.end));
        let mut changes: Vec<(CursorEdit, u64, bool)> = Vec::with_capacity(ordered.len());
        for (edit, id, primary) in ordered {
            if let Some((last, last_id, last_primary)) = changes.last_mut()
                && overlaps(&last.range, &edit.range)
            {
                if last.range.is_empty() && last.text.is_empty() {
                    *last = edit;
                } else if last.text.is_empty() && edit.text.is_empty() && !edit.range.is_empty() {
                    last.range.end = last.range.end.max(edit.range.end);
                }
                // Non-identical overlapping replacements cannot be composed
                // against the same source. Keep the first edit, not a union
                // that would also delete text it never intended to replace.
                if primary {
                    *last_id = id;
                }
                *last_primary |= primary;
            } else {
                changes.push((edit, id, primary));
            }
        }
        let has_text_edits = changes
            .iter()
            .any(|(edit, _, _)| !edit.range.is_empty() || !edit.text.is_empty());
        if !has_text_edits
            && changes
                .iter()
                .all(|(edit, _, _)| edit.selection_after.is_none())
        {
            return None;
        }
        let map_position = |position: usize| {
            let mut delta = 0isize;
            for (edit, _, _) in &changes {
                if position < edit.range.start {
                    break;
                }
                let inserted = edit.text.chars().count();
                if position < edit.range.end {
                    return edit.range.start.saturating_add_signed(delta) + inserted;
                }
                delta += inserted as isize - edit.range.len() as isize;
            }
            position.saturating_add_signed(delta)
        };
        let mut primary = 0..0;
        let mut additional = Vec::new();
        let mut heads = vec![Endpoints::caret(0)];
        let mut delta = 0;
        for (edit, id, is_primary) in &changes {
            let start = edit.range.start.saturating_add_signed(delta);
            let inserted = edit.text.chars().count();
            let result = start..start + inserted;
            let head = if let Some(range) = &edit.selection_after {
                Endpoints {
                    id: *id,
                    anchor: map_position(range.start),
                    head: map_position(range.end),
                    goal: None,
                }
            } else {
                Endpoints {
                    id: *id,
                    ..Endpoints::caret(start + edit.caret.min(inserted))
                }
            };
            if *is_primary {
                primary = result;
                heads[0] = head;
            } else {
                additional.push(result);
                heads.push(head);
            }
            delta += inserted as isize - edit.range.len() as isize;
        }
        if let Some(endpoints) = endpoints {
            heads = endpoints
                .into_iter()
                .map(|endpoint| Endpoints {
                    anchor: map_position(endpoint.anchor),
                    head: map_position(endpoint.head),
                    goal: None,
                    ..endpoint
                })
                .collect();
        }
        if !has_text_edits {
            self.install_cursor_endpoints(heads);
            self.cursor_set_changed(false, cx);
            return None;
        }

        self.buffer.begin_group();
        let initial = self.buffer.snapshot();
        let stable = self.stable_text_batch(changes.iter().map(|(edit, _, _)| edit));
        let changes = changes.iter().rev().filter_map(|(edit, _, _)| {
            (!edit.range.is_empty() || !edit.text.is_empty()).then_some(edit)
        });
        if self.autoclose.0 == initial.revision && !self.autoclose.1.is_empty() {
            for edit in changes.clone() {
                self.rebase_autoclose(&edit.range, edit.text.chars().count());
            }
        } else {
            self.autoclose.1.clear();
        }
        let edits = if stable {
            self.buffer.replace_batch(
                changes.map(|edit| (edit.range.clone(), edit.text.as_str())),
                history_selection.take(),
            )
        } else {
            let edits = changes
                .map(|edit| {
                    let before = self.buffer.snapshot();
                    let edit = self.buffer.replace_with_selections(
                        edit.range.clone(),
                        &edit.text,
                        history_selection.take(),
                    );
                    self.rebase_anchors(&before, &edit);
                    edit
                })
                .collect::<Vec<_>>();
            self.rebase_section_folds(&initial, edits.iter().map(text::EditSpan::from));
            self.rebase_outline(&initial, &edits);
            edits
        };
        if !matches!(mode, Some(Mode::Insert | Mode::Replace))
            && (!composing || primary.is_empty())
            && !self.vim_change_active()
        {
            self.buffer.end_group();
        }
        if self.vim.mode() != mode {
            self.vim.set_mode(mode);
        }
        self.finish_cursor_edits(
            &initial,
            &edits,
            stable,
            |e| e.install_edited_cursor_endpoints(heads),
            cx,
        );
        Some((primary, additional))
    }

    fn finish_cursor_edits(
        &mut self,
        before: &text::Snapshot,
        edits: &[text::InputEdit],
        stable: bool,
        install: impl FnOnce(&mut Self),
        cx: &mut Context<Self>,
    ) {
        if stable {
            self.rebase_stable_text_batch(before, edits);
        }
        install(self);
        self.multi_cursor.wordwise = false;
        self.multi_cursor.column = None;
        self.multi_cursor.marked.clear();
        self.marked = None;
        self.context_menu = None;
        self.table_hover = None;
        self.update_pending_fence(before, if stable { &[] } else { edits });
        self.autoclose.0 = self.buffer.snapshot().revision;
        self.rebase_navigation(edits.iter().map(text::EditSpan::from));
        self.rebase_comments(
            before.revision,
            edits.iter().map(text::EditSpan::from),
            None,
        );
        self.finish_document_edit(edits, cx);
    }

    // The platform addresses only the primary selection/marked string. An
    // explicit replacement inside that string maps by relative character
    // offsets to the identical preedit at each other caret.
    pub(super) fn replace_input_for_cursors(
        &mut self,
        range: Option<Range<usize>>,
        value: &str,
        composing: bool,
        selection: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !composing
            && range.as_ref().is_none_or(|r| r == &self.selection())
            && self.edit_lines(value, 0, 0, false, cx)
        {
            return true;
        }
        let replace = self.vim.mode() == Some(Mode::Replace);
        if replace
            && range.is_none()
            && self.marked.is_none()
            && !value.is_empty()
            && (!composing || self.empty_code_body(&self.selection()).is_none())
        {
            let ranges = self.cursor_ranges().collect();
            if let Some((primary, additional)) =
                self.vim_replace_input(ranges, value, composing, cx)
                && composing
            {
                self.set_composition_marks(primary, additional, value, selection);
            }
            return true;
        }
        if !(self.has_multi_cursor() || replace && self.marked.is_some()) {
            return false;
        }
        let (primary, mut ranges) = if let Some(mark) = &self.marked {
            (mark.clone(), self.multi_cursor.marked.clone())
        } else {
            (self.selection(), self.cursor_ranges().skip(1).collect())
        };
        let range = range.unwrap_or_else(|| primary.clone());
        if range != primary {
            if self.marked.is_some() && range.start >= primary.start && range.end <= primary.end {
                for secondary in &mut ranges {
                    *secondary = secondary.start + (range.start - primary.start)
                        ..secondary.start + (range.end - primary.start);
                }
            } else {
                self.clear_multi_cursor();
                return false;
            }
        }
        ranges.insert(0, range);
        let replaces_overwrite = replace
            && self
                .vim_session
                .replace_steps
                .last()
                .is_some_and(|step| step.iter().map(|edit| &edit.range).eq(ranges.iter()));
        if let Some((primary, additional)) = self.edit_cursors(ranges, value, composing, cx) {
            if replaces_overwrite && let Some(step) = self.vim_session.replace_steps.last_mut() {
                if step.len() == additional.len() + 1 {
                    for (edit, range) in step
                        .iter_mut()
                        .zip(std::iter::once(&primary).chain(&additional))
                    {
                        edit.range = range.clone();
                    }
                } else {
                    self.vim_session.replace_steps.clear();
                }
            }
            if composing && !value.is_empty() {
                self.set_composition_marks(primary, additional, value, selection);
            }
        }
        true
    }

    fn set_composition_marks(
        &mut self,
        primary: Range<usize>,
        additional: Vec<Range<usize>>,
        value: &str,
        selection: Option<Range<usize>>,
    ) {
        self.marked = Some(primary.clone());
        self.multi_cursor.marked = additional;
        if let Some(selection) = selection {
            let inserted = Rope::from_str(value);
            let offset = |n: usize| inserted.utf16_cu_to_char(n.min(inserted.len_utf16_cu()));
            self.anchor = primary.start + offset(selection.start);
            self.cursor = primary.start + offset(selection.end);
        }
    }

    pub(super) fn unmark_cursor_input(&mut self) {
        if !self.multi_cursor.marked.is_empty() {
            self.multi_cursor.marked.clear();
            if !matches!(self.vim.mode(), Some(Mode::Insert | Mode::Replace)) {
                self.buffer.end_group();
            }
        }
    }

    pub(super) fn vim_replace_input(
        &mut self,
        ranges: Vec<Range<usize>>,
        value: &str,
        composing: bool,
        cx: &mut Context<Self>,
    ) -> Option<(Range<usize>, Vec<Range<usize>>)> {
        let rope = self.buffer.rope();
        let input = Rope::from_str(value);
        let mut count = 0;
        let mut offset = 0;
        while offset < input.len_chars() && !matches!(input.char(offset), '\n' | '\r') {
            count += 1;
            offset = text::grapheme_boundary(&input, offset, true);
        }
        let edits: Vec<_> = ranges
            .into_iter()
            .map(|range| {
                let end = if range.is_empty()
                    && count > 0
                    && let Some(rule) = self.rule_at(range.start)
                    && range.start == rule.start
                {
                    rule.end
                } else if range.is_empty() && self.empty_code_body(&range).is_none() {
                    ::vim::operation_range(
                        rope,
                        range.start,
                        Operator::Change,
                        ::vim::Target::Characters { backward: false },
                        count,
                    )
                    .filter(|_| count > 0)
                    .map_or(range.end, |(r, _)| r.end)
                } else {
                    range.end
                };
                let edit = CursorEdit::replace(range.start..end, value.to_owned());
                if composing {
                    edit
                } else {
                    self.plan_user_edit(edit, false, false)
                }
            })
            .collect();
        let old: Vec<_> = edits
            .iter()
            .map(|edit| rope.slice(edit.range.clone()).to_string())
            .collect();
        self.record_vim_overwrite(value, false);
        let inserted = self.apply_cursor_edits(edits, composing, cx);
        if let Some((primary, additional)) = &inserted
            && old.len() == additional.len() + 1
        {
            let restore = std::iter::once(primary)
                .chain(additional)
                .zip(old)
                .map(|(range, text)| CursorEdit::with_caret(range.clone(), text, 0))
                .collect();
            self.vim_session.replace_steps.push(restore);
        } else {
            self.vim_session.replace_steps.clear();
        }
        inserted
    }

    pub(super) fn restore_vim_replace(&mut self, cx: &mut Context<Self>) {
        if let Some(edits) = self.vim_session.replace_steps.pop() {
            self.record_vim_overwrite("", true);
            self.apply_cursor_edits(edits, false, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Editor;
    use crate::basic_shortcut_tests::focused_editor;
    use ::vim::Mode;
    use gpui::{
        ClipboardItem, Entity, EntityInputHandler, IntoElement, Modifiers, MouseButton,
        MouseDownEvent, point, px, size,
    };

    fn draw(editor: &Entity<Editor>, visual: &mut gpui::VisualTestContext) {
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(500.)), |_, _| {
            editor.clone().into_any_element()
        });
    }

    #[gpui::test]
    fn native_shortcuts_select_and_replace_occurrences(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let source = "a café caféine **café**\ncafé";
            let (editor, visual) = focused_editor(cx, source, |editor| {
                editor.source_mode = source_mode;
                (editor.anchor, editor.cursor) = (2, 2);
            });
            draw(&editor, visual);
            visual.simulate_keystrokes("ctrl-d");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.selection(), 2..6);
                assert!(!editor.has_multi_cursor());
            });
            visual.simulate_keystrokes("ctrl-d");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.selection(), 17..21);
                assert_eq!(
                    editor.additional_selections(),
                    std::slice::from_ref(&(2..6))
                );
            });
            visual.simulate_keystrokes("ctrl-f2");
            draw(&editor, visual);
            visual.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.replace_text_in_range(None, "中文", window, cx);
                });
            });
            editor.read_with(visual, |editor, _| {
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    "a 中文 caféine **中文**\n中文"
                );
                assert_eq!(editor.additional_selections(), &[4..4, 22..22]);
            });
            visual.simulate_keystrokes("ctrl-z");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), source);
                assert!(editor.has_multi_cursor());
            });
            visual.simulate_keystrokes("ctrl-shift-z");
            editor.read_with(visual, |editor, _| {
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    "a 中文 caféine **中文**\n中文"
                );
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vim_gl_changes_all_matches_in_one_undo_group(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let source = "cat **cat** cats\ncat";
            let (editor, visual) = focused_editor(cx, source, |editor| {
                editor.source_mode = source_mode;
                editor.vim.set_mode(Some(Mode::Normal));
                (editor.anchor, editor.cursor) = (7, 7);
            });
            draw(&editor, visual);
            visual.simulate_keystrokes("g l");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.vim.mode(), Some(Mode::Visual));
                assert_eq!(editor.selection(), 17..20);
                assert_eq!(
                    editor.additional_selections(),
                    std::slice::from_ref(&(6..9))
                );
            });
            visual.simulate_keystrokes("g l g l c");
            draw(&editor, visual);
            visual.simulate_input("猫");
            visual.simulate_keystrokes("x backspace escape");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.vim.mode(), Some(Mode::Normal));
                assert_eq!(editor.buffer.rope().to_string(), "猫 **猫** cats\n猫");
                assert_eq!(editor.additional_selections().len(), 2);
            });
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), source)
            });
            visual.simulate_keystrokes("ctrl-r");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), "猫 **猫** cats\n猫");
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vim_visual_line_edges_handle_reversed_ranges_blank_lines_and_crlf(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        let source = "  one\r\n\r\n  二\r\nlast";
        for source_mode in [false, true] {
            let cases = if source_mode {
                [
                    ("shift-v 2 k g shift-i", 9, "  Xone\r\nX\r\n  X二\r\nlast"),
                    ("v 2 j g shift-a", 2, "  oneX\r\nX\r\n  二X\r\nlast"),
                ]
            } else {
                [
                    ("shift-v k g shift-i", 9, "  Xone\r\n\r\n  X二\r\nlast"),
                    ("v j g shift-a", 2, "  oneX\r\n\r\n  二X\r\nlast"),
                ]
            };
            for (keys, start, expected) in cases {
                let (editor, visual) = focused_editor(cx, source, |editor| {
                    editor.source_mode = source_mode;
                    editor.vim.set_mode(Some(Mode::Normal));
                    (editor.anchor, editor.cursor) = (start, start);
                });
                draw(&editor, visual);
                visual.simulate_keystrokes(keys);
                editor.read_with(visual, |editor, _| {
                    assert_eq!(editor.vim.mode(), Some(Mode::Insert), "{keys}");
                    assert_eq!(
                        editor.additional_selections().len(),
                        1 + usize::from(source_mode),
                        "{keys}"
                    );
                });
                visual.simulate_input("X");
                visual.simulate_keystrokes("escape");
                editor.read_with(visual, |editor, _| {
                    assert_eq!(editor.buffer.rope().to_string(), expected, "{keys}");
                });
                visual.simulate_keystrokes("u");
                editor.read_with(visual, |editor, _| {
                    assert_eq!(editor.buffer.rope().to_string(), source);
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn vertical_cursors_keep_column_and_compose_at_all_positions(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "abc\nx\nabc";
        let (editor, visual) = focused_editor(cx, source, |editor| {
            (editor.anchor, editor.cursor) = (2, 2);
        });
        draw(&editor, visual);
        visual.simulate_keystrokes("alt-shift-down alt-shift-down");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.cursor, 8);
            assert_eq!(editor.additional_selections(), &[2..2, 5..5]);
        });
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
                assert_eq!(editor.buffer.rope().to_string(), "abnic\nxni\nabnic");
                let primary = editor.marked_text_range(window, cx);
                editor.replace_and_mark_text_in_range(primary, "你", Some(1..1), window, cx);
                assert_eq!(editor.buffer.rope().to_string(), "ab你c\nx你\nab你c");
                editor.replace_text_in_range(None, "你好", window, cx);
                assert_eq!(editor.buffer.rope().to_string(), "ab你好c\nx你好\nab你好c");
            });
        });
        visual.simulate_keystrokes("ctrl-z");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), source)
        });
    }

    #[gpui::test]
    fn alt_click_adds_carets_for_paste_and_plain_click_clears_them(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "first\nsecond\nthird", |_| {});
        draw(&editor, visual);
        let (second, third) = editor.read_with(visual, |editor, _| {
            let point_for_row = |row| {
                let byte = editor.buffer.rope().line_to_byte(row);
                editor
                    .painted
                    .iter()
                    .find(|item| item.row == row)
                    .unwrap()
                    .position(byte)
                    + point(px(0.5), px(2.))
            };
            (point_for_row(1), point_for_row(2))
        });
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: second,
            modifiers: Modifiers {
                alt: true,
                ..Default::default()
            },
            click_count: 1,
            first_mouse: false,
        });
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.selection(), 6..6);
            assert_eq!(
                editor.additional_selections(),
                std::slice::from_ref(&(0..0))
            );
        });
        visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(">".into())));
        visual.simulate_keystrokes("ctrl-v");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), ">first\n>second\nthird");
        });
        draw(&editor, visual);
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: third,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        });
        editor.read_with(visual, |editor, _| assert!(!editor.has_multi_cursor()));
    }

    #[gpui::test]
    fn arrows_collapse_and_move_each_selection(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "name=1 name=2", |_| {});
        draw(&editor, visual);
        visual.simulate_keystrokes("ctrl-d ctrl-d right right");
        visual.simulate_input("X");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), "name=X1 name=X2");
        });
        visual.simulate_keystrokes("escape");
        editor.read_with(visual, |editor, _| assert!(!editor.has_multi_cursor()));
    }

    #[gpui::test]
    fn vim_visual_insert_edges_preserve_the_cursor_set(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            for (key, expected) in [
                ("shift-i", "left xcat right\nleft xcat right"),
                ("shift-a", "left catx right\nleft catx right"),
            ] {
                let (editor, visual) = focused_editor(cx, "left cat right\nleft cat right", |e| {
                    e.source_mode = source_mode;
                    e.vim.set_mode(Some(Mode::Normal));
                    (e.anchor, e.cursor) = (5, 5);
                });
                draw(&editor, visual);
                visual.simulate_keystrokes(&format!("g l {key}"));
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.vim.mode(), Some(Mode::Insert));
                    assert!(e.has_multi_cursor());
                });
                visual.simulate_input("x");
                visual.simulate_keystrokes("j k");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.vim.mode(), Some(Mode::Normal));
                    assert!(e.has_multi_cursor());
                    assert_eq!(e.buffer.rope().to_string(), expected);
                });
                visual.simulate_keystrokes("escape");
                editor.read_with(visual, |e, _| assert!(!e.has_multi_cursor()));
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn vim_normal_and_visual_motions_and_operators_use_every_caret(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let source = "one cat dog\none cat dog";
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.source_mode = source_mode;
                e.vim.set_mode(Some(Mode::Normal));
                (e.anchor, e.cursor) = (4, 4);
            });
            draw(&editor, visual);
            visual.simulate_keystrokes("g l escape 2 h v l o");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.vim.mode(), Some(Mode::Visual));
                assert_eq!(e.additional_selections(), std::slice::from_ref(&(4..6)));
                assert_eq!(
                    e.cursor_endpoints()
                        .map(|e| (e.anchor, e.head))
                        .collect::<Vec<_>>(),
                    vec![(17, 16), (5, 4)]
                );
            });
            visual.simulate_keystrokes("escape c i w");
            visual.simulate_input("fox");
            visual.simulate_keystrokes("escape w .");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), "one fox fox\none fox fox");
                assert_eq!(e.vim.mode(), Some(Mode::Normal));
                assert!(e.has_multi_cursor());
            });
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), "one fox dog\none fox dog");
                assert!(e.has_multi_cursor());
            });
            visual.simulate_keystrokes("u ctrl-r 0 d w");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), "fox dog\nfox dog");
                assert!(e.has_multi_cursor());
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vim_linewise_and_replace_commands_are_parallel(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "  one\r\ntwo\r\n  one\r\nfour";
        let (editor, visual) = focused_editor(cx, source, |e| {
            e.source_mode = true;
            e.vim.set_mode(Some(Mode::Normal));
            (e.anchor, e.cursor) = (2, 2);
        });
        draw(&editor, visual);
        visual.simulate_keystrokes("g l escape 0 shift-i");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.vim.mode(), Some(Mode::Insert));
            assert_eq!(e.additional_selections(), std::slice::from_ref(&(2..2)));
        });
        visual.simulate_keystrokes("escape 0 w shift-r");
        visual.simulate_input("yz");
        visual.simulate_keystrokes("backspace escape");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), "  yne\r\ntwo\r\n  yne\r\nfour");
            assert!(e.has_multi_cursor());
        });
        visual.simulate_keystrokes("u d d");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), "two\r\nfour");
            assert!(e.has_multi_cursor());
        });
    }

    #[gpui::test]
    fn vim_search_confirms_for_all_carets_but_cancel_preserves_them(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "cat fox\ncat fox", |e| {
            e.vim.set_mode(Some(Mode::Normal));
        });
        draw(&editor, visual);
        visual.simulate_keystrokes("g l escape /");
        visual.simulate_input("fox");
        visual.run_until_parked();
        visual.simulate_keystrokes("escape");
        editor.read_with(visual, |e, _| {
            assert_eq!(
                e.cursor_endpoints().map(|e| e.head).collect::<Vec<_>>(),
                [10, 2]
            );
        });
        visual.simulate_keystrokes("/");
        visual.simulate_input("fox");
        visual.simulate_keystrokes("enter x");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), "cat ox\ncat ox");
            assert!(e.has_multi_cursor());
        });
    }

    #[gpui::test]
    fn vim_yank_and_paste_match_parts_in_document_order(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "α cat\nβ cat";
        let (editor, visual) = focused_editor(cx, source, |e| {
            e.source_mode = true;
            e.vim.set_mode(Some(Mode::Normal));
            (e.anchor, e.cursor) = (2, 2);
        });
        draw(&editor, visual);
        visual.simulate_keystrokes("g l escape 0 y y p");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), "α cat\nα cat\nβ cat\nβ cat");
            assert!(e.has_multi_cursor());
        });
        visual.simulate_keystrokes("u");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), source)
        });
    }

    #[gpui::test]
    fn vim_ga_matches_whole_unicode_words_and_keeps_the_current_match_primary(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        let source = "词语 词语长 **词语**\n词语 词语_";
        for source_mode in [false, true] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.source_mode = source_mode;
                e.vim.set_mode(Some(Mode::Normal));
                (e.anchor, e.cursor) = (9, 9);
            });
            draw(&editor, visual);
            visual.simulate_keystrokes("g a");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.vim.mode(), Some(Mode::Visual));
                assert_eq!(e.selection(), 9..11);
                assert_eq!(e.additional_selections(), &[0..2, 14..16]);
            });
            visual.simulate_keystrokes("c");
            visual.simulate_input("X");
            visual.simulate_keystrokes("escape u");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.simulate_keystrokes("ctrl-r");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), "X 词语长 **X**\nX 词语_");
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vim_multi_delete_to_line_end_rebases_carets_before_using_the_shorter_document(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let source = "cat tails\ncat tails";
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.source_mode = source_mode;
                e.vim.set_mode(Some(Mode::Normal));
            });
            draw(&editor, visual);
            visual.simulate_keystrokes("g l escape");
            editor.read_with(visual, |e, _| assert_eq!(e.cursor, 12));
            for (keys, expected, primary, secondary) in [
                ("d $", "ca\nca", 4, 1),
                ("u", source, 12, 2),
                ("ctrl-r", "ca\nca", 4, 1),
            ] {
                visual.simulate_keystrokes(keys);
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), expected, "{keys}");
                    assert_eq!(e.vim.mode(), Some(Mode::Normal), "{keys}");
                    assert_eq!(e.selection(), primary..primary, "{keys}");
                    assert_eq!(
                        e.additional_selections(),
                        std::slice::from_ref(&(secondary..secondary)),
                        "{keys}"
                    );
                });
            }
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vim_previous_and_skip_matches_wrap_and_only_replace_the_newest(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "cat cat cat cat", |e| {
            e.source_mode = true;
            e.vim.set_mode(Some(Mode::Normal));
            (e.anchor, e.cursor) = (4, 4);
        });
        draw(&editor, visual);
        for (keys, primary) in [("g shift-l", 0..3), ("g <", 12..15), ("g >", 0..3)] {
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.selection(), primary);
                assert_eq!(e.additional_selections(), std::slice::from_ref(&(4..7)));
            });
        }
        visual.simulate_keystrokes("g a");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.additional_selections(), &[4..7, 8..11, 12..15]);
        });
    }

    #[gpui::test]
    fn vim_linewise_paste_keeps_crlf_for_one_or_many_cursors(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "cat\r\nkeep\r\ncat\r\nlast";
        for (select, expected) in [
            ("shift-v", "new\r\nkeep\r\ncat\r\nlast"),
            ("g a shift-v", "new\r\nkeep\r\nnew\r\nlast"),
        ] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.vim.set_mode(Some(Mode::Normal));
            });
            draw(&editor, visual);
            visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("new".into())));
            visual.simulate_keystrokes(&format!("{select} p"));
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), expected)
            });
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vim_rendered_delete_repairs_inline_delimiters_for_one_or_many_cursors(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        let source = "**cat**\nkeep **cat**";
        for (select, expected) in [("g l", "\nkeep "), ("1 g l", "\nkeep **cat**")] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.vim.set_mode(Some(Mode::Normal));
                (e.anchor, e.cursor) = (2, 2);
            });
            draw(&editor, visual);
            visual.simulate_keystrokes(&format!("{select} d"));
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), expected)
            });
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn vim_replace_composition_overwrites_and_restores_for_one_or_many_cursors(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        let source = "cat\ncat";
        for (keys, expected) in [
            ("shift-r", "你t\ncat"),
            ("g a escape 0 shift-r", "你t\n你t"),
        ] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.vim.set_mode(Some(Mode::Normal));
            });
            draw(&editor, visual);
            visual.simulate_keystrokes(keys);
            visual.update(|window, cx| {
                editor.update(cx, |e, cx| {
                    e.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
                    e.replace_and_mark_text_in_range(None, "你", Some(1..1), window, cx);
                    e.replace_text_in_range(None, "你", window, cx);
                    assert_eq!(e.buffer.rope().to_string(), expected);
                });
            });
            visual.simulate_keystrokes("backspace escape");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn table_line_insert_escape_and_normal_append(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "|姓名 | 年龄 | 城市 |\n|------|------|------|\n| Alice | 28 | Beijing |\n| Bob | 32 | Shanghai |\n| Carol | 25 | Shenzhen |";
        let (editor, visual) = focused_editor(cx, source, |e| {
            e.vim.set_mode(Some(Mode::Normal));
            e.cursor = source[..source.find("Alice").unwrap()].chars().count();
            e.anchor = e.cursor;
            crate::selection::wait_for_selection_index(e);
        });
        draw(&editor, visual);
        visual.simulate_keystrokes("shift-v j j g shift-i escape");
        for (keys, column, end, mode) in [
            ("", 0, false, Mode::Normal),
            ("shift-a", 2, true, Mode::Insert),
        ] {
            if !keys.is_empty() {
                visual.simulate_keystrokes(keys);
            }
            draw(&editor, visual);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.vim.mode(), Some(mode));
                assert_eq!(e.buffer.rope().to_string(), source);
                let mut rows = Vec::new();
                for cursor in e.cursor_endpoints() {
                    let (_, cell) = e.cell_at(cursor.head).unwrap();
                    rows.push(cell.row);
                    assert_eq!(cell.column, column);
                    let byte = e.buffer.rope().char_to_byte(cursor.head);
                    assert_eq!(
                        byte,
                        if end {
                            cell.bytes.end
                        } else {
                            cell.bytes.start
                        }
                    );
                    let painted = e
                        .painted
                        .iter()
                        .find(|p| {
                            p.row == cell.row && p.table.as_ref().is_some_and(|(_, c)| *c == column)
                        })
                        .unwrap();
                    assert_eq!(painted.source_byte, cell.bytes.start);
                    assert!(painted.contains(byte));
                }
                rows.sort_unstable();
                assert_eq!(rows, [2, 3, 4]);
            });
        }
        visual.simulate_keystrokes("1 escape");
        editor.read_with(visual, |e, _| {
            let expected = source
                .replace("Beijing", "Beijing1")
                .replace("Shanghai", "Shanghai1")
                .replace("Shenzhen", "Shenzhen1");
            assert_eq!(e.buffer.rope().to_string(), expected);
        });
        visual.simulate_keystrokes("u");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), source)
        });
    }

    #[gpui::test]
    fn rendered_table_multicursor_commands(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "| 甲 | cat |\n| --- | --- |\n| cat | 乙 |\n| 丙 | 丁 |";
        for (keys, mode, count, expected) in [
            (
                "v 2 j g shift-i",
                Mode::Insert,
                3,
                "| x甲 | cat |\n| --- | --- |\n| xcat | 乙 |\n| x丙 | 丁 |",
            ),
            (
                "v 2 j o g shift-a",
                Mode::Insert,
                3,
                "| 甲 | catx |\n| --- | --- |\n| cat | 乙x |\n| 丙 | 丁x |",
            ),
            (
                "g l",
                Mode::Visual,
                2,
                "| 甲 | x |\n| --- | --- |\n| x | 乙 |\n| 丙 | 丁 |",
            ),
        ] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.source_mode = false;
                e.vim.set_mode(Some(Mode::Normal));
                e.cursor = source[..source.find("cat").unwrap()].chars().count();
                e.anchor = e.cursor;
                crate::selection::wait_for_selection_index(e);
            });
            draw(&editor, visual);
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |e, _| {
                assert_eq!(e.vim.mode(), Some(mode), "{keys}");
                assert_eq!(e.cursor_ranges().count(), count, "{keys}");
                assert!(!e.editable_cursor_range(&(0..1))); // outer pipe
                assert!(!e.editable_cursor_range(&(2..9))); // spans two cells
            });
            if mode == Mode::Visual {
                visual.simulate_keystrokes("c");
                draw(&editor, visual);
                editor.read_with(visual, |e, _| {
                    for caret in e.cursor_endpoints() {
                        let byte = e.buffer.rope().char_to_byte(caret.head);
                        assert!(
                            e.painted
                                .iter()
                                .any(|p| p.table.is_some() && p.contains(byte))
                        );
                    }
                });
            }
            visual.simulate_input("x");
            visual.simulate_keystrokes("escape");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), expected)
            });
            visual.simulate_keystrokes("u");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().to_string(), source)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn rendered_matches_and_edits_are_independent_of_viewport(cx: &mut gpui::TestAppContext) {
        use ::vim::{Command, Occurrences, Operator};
        use text::Rope;

        cx.update(theme::init);
        let prefix = "**needle**\n\n";
        let filler = "unmatched text\n".repeat(450);
        let hidden = "\n[link](https://example.test/needle)\n\n![needle](image.png)\n\n```mermaid\ngraph TD; needle-->B\n```\n\n";
        let visible = "| needle | other |\n| --- | --- |\n\n```rust\nneedle\n```\n\n## needle\n";
        let source = format!("{prefix}{filler}{hidden}{visible}");
        let expected = format!(
            "**x**\n\n{filler}{hidden}{}",
            visible.replace("needle", "x")
        );
        for top in [0, 450] {
            let (editor, visual) = focused_editor(cx, &source, |e| {
                e.vim.set_mode(Some(Mode::Normal));
                e.source_mode = false;
                e.top = top;
                e.caret_reveal = None;
                e.anchor = 2;
                e.cursor = 2;
                crate::selection::wait_for_selection_index(e);
            });
            draw(&editor, visual);
            visual.update(|_, cx| {
                editor.update(cx, |e, cx| {
                    assert_eq!(e.top, top);
                    e.execute_vim_command(
                        Command::SelectOccurrences {
                            action: Occurrences::All,
                            count: None,
                        },
                        cx,
                    );
                    assert_eq!(e.cursor_ranges().count(), 4);
                    e.execute_vim_command(Command::Operate(Operator::Change), cx);
                    e.replace_cursors("x", cx);
                    e.execute_vim_command(Command::Escape, cx);
                    assert_eq!(e.buffer.rope(), &Rope::from_str(&expected));
                    e.execute_vim_command(
                        Command::Undo {
                            redo: false,
                            count: 1,
                        },
                        cx,
                    );
                    assert_eq!(e.buffer.rope(), &Rope::from_str(&source));
                })
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn rendered_backspace_preserves_heading_prefixes_and_falls_back_for_markup(
        cx: &mut gpui::TestAppContext,
    ) {
        use ::vim::{Command, InsertPosition, Occurrences};
        cx.update(theme::init);
        for (source, expected) in [
            ("## cat\r\ncat\r\n", "## ca\r\nca\r\n"),
            ("## cat\r\n**cat**\r\n", "## ca\r\n**ca**\r\n"),
        ] {
            let (editor, visual) = focused_editor(cx, source, |e| {
                e.source_mode = false;
                e.anchor = 3;
                e.cursor = 3;
                e.vim.set_mode(Some(Mode::Normal));
                crate::selection::wait_for_selection_index(e);
            });
            draw(&editor, visual);
            visual.update(|_, cx| {
                editor.update(cx, |e, cx| {
                    e.execute_vim_command(
                        Command::SelectOccurrences {
                            action: Occurrences::All,
                            count: None,
                        },
                        cx,
                    );
                    assert_eq!(e.cursor_ranges().count(), 2);
                    e.execute_vim_command(Command::Insert(InsertPosition::After), cx);
                    e.visual_delete(true, cx);
                    assert_eq!(e.buffer.rope().to_string(), expected);
                    e.execute_vim_command(Command::Escape, cx);
                    e.execute_vim_command(
                        Command::Undo {
                            redo: false,
                            count: 1,
                        },
                        cx,
                    );
                    assert_eq!(e.buffer.rope().to_string(), source);
                })
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn native_deletion_plans_match_for_one_or_many_insert_carets(cx: &mut gpui::TestAppContext) {
        use super::Endpoints;
        cx.update(theme::init);
        for (line, column, backward, word, pair, expected) in [
            ("## café", 3, true, false, false, "café"),
            ("- cat", 0, false, false, false, "cat"),
            ("one café", 8, true, true, false, "one "),
            ("()", 1, true, false, true, ""),
        ] {
            for count in [1, 2] {
                let source = std::iter::repeat_n(line, count)
                    .collect::<Vec<_>>()
                    .join("\n");
                let (editor, visual) = focused_editor(cx, &source, |e| {
                    e.source_mode = false;
                    e.vim.set_mode(Some(Mode::Insert));
                    crate::selection::wait_for_selection_index(e);
                });
                draw(&editor, visual);
                visual.update(|_, cx| {
                    editor.update(cx, |e, cx| {
                        let endpoints: Vec<_> = (0..count)
                            .map(|row| Endpoints::caret(e.buffer.rope().line_to_char(row) + column))
                            .collect();
                        if pair {
                            e.autoclose = (
                                e.buffer.snapshot().revision,
                                endpoints
                                    .iter()
                                    .map(|endpoint| (endpoint.head, ')'))
                                    .collect(),
                            );
                        }
                        e.install_cursor_endpoints(endpoints);
                        if word {
                            e.delete_word(!backward, cx);
                        } else {
                            e.visual_delete(backward, cx);
                        }
                        assert_eq!(
                            e.buffer.rope().to_string(),
                            std::iter::repeat_n(expected, count)
                                .collect::<Vec<_>>()
                                .join("\n"),
                            "{line}, {count} carets",
                        );
                        assert!(e.history_step(false, false, cx));
                        assert_eq!(e.buffer.rope().to_string(), source);
                    })
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn backspace_can_select_an_image_and_delete_text_at_another_caret(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::Endpoints;
        cx.update(theme::init);
        let (editor, visual) = focused_editor(cx, "abc\n![alt](img.png)\nnext", |e| {
            e.source_mode = false;
            crate::selection::wait_for_selection_index(e);
        });
        draw(&editor, visual);
        visual.update(|_, cx| {
            editor.update(cx, |e, cx| {
                let next = e.buffer.rope().line_to_char(2);
                e.install_cursor_endpoints(vec![Endpoints::caret(3)]);
                e.visual_delete(false, cx);
                assert_eq!(e.buffer.rope().to_string(), "abc\n![alt](img.png)\nnext");
                e.install_cursor_endpoints(vec![Endpoints::caret(next), Endpoints::caret(3)]);
                e.visual_delete(true, cx);
                assert_eq!(e.buffer.rope().to_string(), "ab\n![alt](img.png)\nnext");
                assert_eq!(
                    e.buffer.rope().slice(e.selection()).to_string(),
                    "![alt](img.png)\n"
                );
                assert_eq!(e.additional_selections(), vec![2..2]);
            })
        });
        visual.update(|window, _| window.remove_window());
    }
}
