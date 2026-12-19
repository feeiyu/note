//! Inline previews use the same geometry for selection, hit testing and paint.
//! The caret selects a ready formula or image; an explicit action edits its source.
use super::*;
use crate::surface::PaintedRow;

impl PaintedRow {
    pub(super) fn inline_preview_at_byte(
        &self,
        byte: usize,
    ) -> Option<(Range<usize>, Bounds<Pixels>)> {
        let local = byte.checked_sub(self.source_byte)?;
        if byte >= self.source_end {
            return None;
        }
        self.layout
            .inline_preview_bounds(self.origin)
            .find_map(|(r, bounds)| {
                r.contains(&local)
                    .then(|| (self.source_byte + r.start..self.source_byte + r.end, bounds))
            })
    }
}

impl Editor {
    pub(super) fn inline_preview_range(&self, position: usize) -> Option<Range<usize>> {
        let bytes = self.inline_preview_bytes(position)?;
        let rope = self.buffer.rope();
        Some(rope.byte_to_char(bytes.start)..rope.byte_to_char(bytes.end))
    }

    /// Visual's endpoints are inclusive source characters. Keep the outside
    /// delimiter at each end so copying/reversing a selection never splits
    /// a rendered expression, even after it scrolls out of the viewport.
    pub(super) fn expand_inline_visual_endpoints(&self, endpoints: &mut multi_cursor::Endpoints) {
        let (first, last) = if endpoints.anchor <= endpoints.head {
            (&mut endpoints.anchor, &mut endpoints.head)
        } else {
            (&mut endpoints.head, &mut endpoints.anchor)
        };
        let range = crate::selection::expand_atomic_range(*first..*last + 1, |at| {
            self.inline_preview_range(at).or_else(|| self.rule_at(at))
        });
        (*first, *last) = (range.start, range.end - 1);
    }

    pub(super) fn inline_preview_bytes(&self, position: usize) -> Option<Range<usize>> {
        if self.source_mode {
            return None;
        }
        let byte = self.buffer.rope().char_to_byte(position);
        self.painted
            .iter()
            .find_map(|row| row.inline_preview_at_byte(byte).map(|(range, _)| range))
    }

    pub(super) fn inline_preview_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.modifiers.number_of_modifiers() != 0 || self.source_mode {
            return false;
        }
        let Some(start) = self
            .painted
            .iter()
            .filter(|r| r.bounds.contains(&event.position))
            .find_map(|row| {
                row.layout
                    .inline_preview_bounds(row.origin)
                    .find_map(|(r, b)| {
                        b.contains(&event.position)
                            .then_some(row.source_byte + r.start)
                    })
            })
        else {
            return false;
        };
        window.focus(&self.focus, cx);
        let position = self.buffer.rope().byte_to_char(start);
        if event.click_count == 2 && self.cursor == position && self.selection().is_empty() {
            self.edit_preview_at_caret(settings::PreviewEditTrigger::DoubleClick, cx);
        } else {
            self.context_menu = None;
            self.table_interaction.clear_hover();
            self.place_preview_caret(position, false, cx);
        }
        cx.stop_propagation();
        true
    }
}

pub(super) fn rebase_inline_bytes(range: &mut Range<usize>, edit: &text::InputEdit) -> bool {
    let delta = edit.new_end_byte as isize - edit.old_end_byte as isize;
    if edit.old_end_byte <= range.start {
        *range = range.start.saturating_add_signed(delta)..range.end.saturating_add_signed(delta);
    } else if edit.start_byte >= range.end {
        // The active preview is before the edit.
    } else if edit.start_byte > range.start
        && edit.old_end_byte < range.end
        && edit.new_end_position.row == edit.start_position.row
    {
        range.end = range.end.saturating_add_signed(delta);
    } else {
        // Removing a delimiter or splitting the line ends this edit session.
        return false;
    }
    true
}
