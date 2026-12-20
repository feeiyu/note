use crate::{Endpoints, overlaps};
use std::ops::Range;

/// A source-body proof for one snapshot, not a proof about replacement text.
/// The host checks it against the merged range before choosing a fast path.
pub struct PlainEditBody {
    pub row: usize,
    pub range: Range<usize>,
}

impl PlainEditBody {
    pub fn contains(&self, range: &Range<usize>) -> bool {
        self.range.start <= range.start && range.end <= self.range.end
    }
}

pub struct CursorEdit {
    pub range: Range<usize>,
    pub text: String,
    /// Relative to the replacement, in characters.
    pub caret: usize,
    pub plain_body: Option<PlainEditBody>,
    /// A selection or caret to track in pre-edit coordinates instead.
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

    fn changes_text(&self) -> bool {
        !self.range.is_empty() || !self.text.is_empty()
    }
}

pub struct EditPlan {
    /// Disjoint edits in descending source order, ready for Buffer::replace_batch.
    /// Empty for a selection-only update.
    pub edits: Vec<CursorEdit>,
    /// Post-edit endpoints, primary first.
    pub endpoints: Vec<Endpoints>,
    /// Inserted ranges in the new text: primary, then others in document order.
    pub primary: Range<usize>,
    pub additional: Vec<Range<usize>>,
}

struct Change {
    edit: CursorEdit,
    id: u64,
    primary: bool,
}

/// Plan parallel edits without mutating the document. The first edit belongs
/// to the primary cursor. Structural operations may edit several rows per
/// cursor and track the original directed endpoints independently instead.
pub fn plan_edits(
    edits: Vec<CursorEdit>,
    ids: impl Iterator<Item = u64>,
    tracked: Option<Vec<Endpoints>>,
) -> Option<EditPlan> {
    let mut changes: Vec<_> = edits
        .into_iter()
        .zip(ids.chain(std::iter::repeat(0)))
        .enumerate()
        .map(|(i, (edit, id))| Change {
            edit,
            id,
            primary: i == 0,
        })
        .collect();
    // Stable for identical ranges. Overlapping deletions take the union;
    // conflicting replacements keep the first edit, never delete extra text.
    changes.sort_by_key(|c| (c.edit.range.start, c.edit.range.end));
    changes.dedup_by(|next, prev| {
        if !overlaps(&prev.edit.range, &next.edit.range) {
            return false;
        }
        if !prev.edit.changes_text() {
            std::mem::swap(&mut prev.edit, &mut next.edit);
        } else if prev.edit.text.is_empty() && next.edit.text.is_empty() {
            prev.edit.range.end = prev.edit.range.end.max(next.edit.range.end);
        }
        if next.primary {
            prev.id = next.id;
            prev.primary = true;
        }
        true
    });
    // Adjacent deletions leave coincident carets. Merge them before the host
    // rebases the document and projects each caret, not just at normalization.
    if tracked.is_none()
        && changes.len() > 1
        && changes.iter().all(|c| {
            !c.edit.range.is_empty() && c.edit.text.is_empty() && c.edit.selection_after.is_none()
        })
    {
        changes.dedup_by(|next, prev| {
            if prev.edit.range.end != next.edit.range.start {
                return false;
            }
            prev.edit.range.end = next.edit.range.end;
            // Match CursorIds::normalize: primary wins, then the oldest ID.
            if next.primary || (!prev.primary && next.id < prev.id) {
                prev.id = next.id;
                prev.primary = next.primary;
            }
            true
        });
    }
    if changes
        .iter()
        .all(|c| !c.edit.changes_text() && c.edit.selection_after.is_none())
    {
        return None;
    }

    let mut old_end = 0;
    let mut new_end = 0;
    let mut inserted = Vec::with_capacity(changes.len());
    let mut primary_index = 0;
    for (i, change) in changes.iter().enumerate() {
        if change.primary {
            primary_index = i;
        }
        let edit = &change.edit;
        let start = new_end + (edit.range.start - old_end);
        old_end = edit.range.end;
        new_end = start + edit.text.chars().count();
        inserted.push(start..new_end);
    }

    // Inserted ends already include every preceding delta. A position inside
    // a replacement (or at an insertion) follows the inserted text. Binary
    // search avoids walking the entire batch again for each tracked endpoint.
    let map = |position: usize| {
        let n = changes.partition_point(|c| c.edit.range.start <= position);
        if n == 0 {
            position
        } else {
            inserted[n - 1].end + position.saturating_sub(changes[n - 1].edit.range.end)
        }
    };
    let endpoints = if let Some(mut tracked) = tracked {
        for endpoint in &mut tracked {
            endpoint.anchor = map(endpoint.anchor);
            endpoint.head = map(endpoint.head);
            endpoint.goal = None;
        }
        tracked
    } else {
        let mut heads = Vec::with_capacity(changes.len());
        for (change, result) in changes.iter().zip(&inserted) {
            let edit = &change.edit;
            let (anchor, head) = if let Some(range) = &edit.selection_after {
                (map(range.start), map(range.end))
            } else {
                let caret = result.start + edit.caret.min(result.len());
                (caret, caret)
            };
            heads.push(Endpoints {
                id: change.id,
                anchor,
                head,
                goal: None,
            });
        }
        heads[..=primary_index].rotate_right(1);
        heads
    };
    Some(EditPlan {
        edits: changes
            .into_iter()
            .rev()
            .map(|c| c.edit)
            .filter(CursorEdit::changes_text)
            .collect(),
        endpoints,
        primary: inserted.remove(primary_index),
        additional: inserted,
    })
}
