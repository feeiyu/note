//! Selection and transaction calculations on a single source snapshot.
//! All offsets are Unicode scalar indices. The host owns the buffer, display
//! projection, platform input and publication of the resulting edits.
mod transaction;

use std::ops::Range;
use text::{Rope, SelectionState};
pub use transaction::{CursorEdit, EditPlan, PlainEditBody, plan_edits};
use vim::{Mode, Vim};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpoints {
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

    pub fn range(self, vim: &Vim, rope: &Rope) -> Range<usize> {
        vim.selection(rope, self.anchor, self.head)
            .unwrap_or_else(|| self.anchor.min(self.head)..self.anchor.max(self.head))
    }

    /// Convert a half-open range to directed endpoints. Vim Visual includes
    /// the entire final grapheme, not just its last scalar.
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    /// Half-open source range, including for projected rows of a Visual block.
    pub range: Range<usize>,
    pub endpoints: Endpoints,
}

/// Adjacent ranges are independent; carets at the same start coincide.
pub fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end || a.start == b.start
}

pub fn grapheme_start(rope: &Rope, position: usize) -> usize {
    let previous = text::grapheme_boundary(rope, position, false);
    if text::grapheme_boundary(rope, previous, true) == position {
        position
    } else {
        previous
    }
}

/// Explicit and compact selections share one identity sequence per editor.
#[derive(Clone, Copy)]
pub struct CursorIds {
    primary: u64,
    last: u64,
}

impl Default for CursorIds {
    fn default() -> Self {
        Self {
            primary: 1,
            last: 1,
        }
    }
}

impl CursorIds {
    pub fn primary(&self) -> u64 {
        self.primary
    }

    /// Allocate consecutive identities without materializing compact rows.
    pub fn reserve(&mut self, count: usize) -> u64 {
        let first = self.last + 1;
        self.last += count as u64;
        first
    }

    /// The first input is primary. Retain its direction and identity through
    /// merges and return the other cursors in document order.
    pub fn normalize(
        &mut self,
        rope: &Rope,
        mode: Option<Mode>,
        mut cursors: Vec<Cursor>,
    ) -> Option<(Endpoints, Vec<Cursor>)> {
        for cursor in &mut cursors {
            if cursor.endpoints.id == 0 {
                cursor.endpoints.id = self.reserve(1);
            }
        }
        self.primary = cursors.first()?.endpoints.id;
        // For coincident secondaries keep the older ID, matching boundary
        // merges in the compact set. Merge in place without scratch vectors.
        cursors.sort_unstable_by_key(|c| (c.range.start, c.range.end, c.endpoints.id));
        cursors.dedup_by(|next, prev| {
            if !overlaps(&prev.range, &next.range) {
                return false;
            }
            let range = prev.range.start..prev.range.end.max(next.range.end);
            if next.endpoints.id == self.primary {
                std::mem::swap(next, prev);
            }
            if prev.range != range {
                let reversed = prev.endpoints.head < prev.endpoints.anchor;
                prev.endpoints = Endpoints {
                    id: prev.endpoints.id,
                    ..Endpoints::from_range(rope, range.clone(), mode, reversed)
                };
                prev.range = range;
            }
            true
        });
        let rank = cursors
            .iter()
            .position(|c| c.endpoints.id == self.primary)
            .unwrap();
        Some((cursors.remove(rank).endpoints, cursors))
    }
}

pub fn cursor_selection(
    primary: (usize, usize),
    others: impl Iterator<Item = Cursor>,
) -> SelectionState {
    SelectionState::Multiple {
        primary,
        additional: others
            .map(|cursor| (cursor.endpoints.head, cursor.endpoints.anchor))
            .collect(),
    }
}

pub fn restore_selection(selection: SelectionState, len: usize, collapse: bool) -> Vec<Endpoints> {
    let (primary, additional) = match selection {
        SelectionState::Single(head, anchor) => ((head, anchor), Vec::new()),
        SelectionState::Multiple {
            primary,
            additional,
        } => (primary, additional),
    };
    std::iter::once(primary)
        .chain(additional)
        .map(|(head, anchor)| {
            let head = head.min(len);
            Endpoints {
                anchor: if collapse { head } else { anchor.min(len) },
                ..Endpoints::caret(head)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
