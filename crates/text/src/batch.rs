//! Rebuild the edited interval of a dense batch in one forward pass. Byte
//! coordinates always refer to the input snapshot, including parser points.
use super::{Buffer, InputEdit, Point, SelectionState, Snapshot, batch_extent, point};
use ropey::{Rope, RopeBuilder};
use std::ops::Range;

pub struct PreparedBatch {
    source: Snapshot,
    result: Rope,
    changes: Vec<InputEdit>,
}

fn advance(mut p: Point, text: &str) -> Point {
    p.column += text.len();
    for (i, _) in text.match_indices('\n') {
        p.row += 1;
        p.column = text.len() - i - 1;
    }
    p
}

impl Snapshot {
    /// Disjoint UTF-8 ranges in ascending order. The callback receives removed
    /// text in source order, possibly split at chunk boundaries.
    pub fn prepare_batch<'a>(
        &self,
        edits: impl IntoIterator<Item = (Range<usize>, &'a str)>,
        mut removed: impl FnMut(usize, &str),
    ) -> PreparedBatch {
        let mut edits = edits.into_iter().peekable();
        let start = edits.peek().expect("empty batch").0.start;
        let mut pos = point(&self.rope, start);
        let mut offset = start;
        let mut builder = RopeBuilder::new();
        let mut chunks = self.rope.byte_slice(start..).chunks();
        let mut chunk = "";
        let mut changes = Vec::with_capacity(edits.size_hint().0);
        for (index, (range, replacement)) in edits.enumerate() {
            assert!(offset <= range.start && range.start <= range.end);
            let mut start_position = pos;
            for end in [range.start, range.end] {
                while offset < end {
                    if chunk.is_empty() {
                        chunk = chunks.next().expect("edit past EOF");
                    }
                    let (part, rest) = chunk.split_at(chunk.len().min(end - offset));
                    if offset < range.start {
                        builder.append(part);
                    } else {
                        removed(index, part);
                    }
                    pos = advance(pos, part);
                    offset += part.len();
                    chunk = rest;
                }
                if end == range.start {
                    start_position = pos;
                }
            }
            builder.append(replacement);
            changes.push(InputEdit {
                start_byte: range.start,
                old_end_byte: range.end,
                new_end_byte: range.start + replacement.len(),
                start_position,
                old_end_position: pos,
                new_end_position: advance(start_position, replacement),
            });
        }
        // Share the prefix and suffix even when the selected paragraph is
        // only a small part of a very large document.
        let mut result = self.rope.clone();
        let suffix = result.split_off(self.rope.byte_to_char(offset));
        result.split_off(self.rope.byte_to_char(start));
        result.append(builder.finish());
        result.append(suffix);
        changes.reverse();
        PreparedBatch {
            source: self.clone(),
            result,
            changes,
        }
    }
}

impl Buffer {
    /// Reject a stale background result, including a replaced document with
    /// the same revision. History and parser updates retain descending order.
    pub fn commit_batch(
        &mut self,
        batch: PreparedBatch,
        selection: Option<SelectionState>,
    ) -> Option<Vec<InputEdit>> {
        if self.snapshot.revision != batch.source.revision
            || !self.rope().is_instance(&batch.source.rope)
        {
            return None;
        }
        let before = self.history_snapshot();
        self.snapshot.rope = batch.result;
        self.snapshot.revision += batch.changes.len() as u64;
        let merged = batch_extent(self.rope(), &batch.changes).unwrap();
        self.record_edit(before, merged, &batch.changes, selection);
        Some(batch.changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_edits_match_sequential_points_and_history() {
        let source = Rope::from_str(&format!("前🙂\r\n{}\n尾", "abc汉字".repeat(500)));
        let mut buffer = Buffer::new(source.clone());
        let mut reference = Buffer::new(source.clone());
        let edits = [
            (1..2, "a\nβ"),
            (4..1801, ""),
            (1901..1901, "🙂"),
            (2300..2301, "\n"),
        ];
        let mut removed = String::new();
        let batch = buffer.snapshot().prepare_batch(
            edits
                .iter()
                .map(|(r, s)| (source.char_to_byte(r.start)..source.char_to_byte(r.end), *s)),
            |_, s| removed.push_str(s),
        );
        let expected: Vec<_> = edits
            .iter()
            .rev()
            .map(|(r, s)| reference.replace(r.clone(), s))
            .collect();
        assert_eq!(
            removed,
            edits
                .iter()
                .map(|(r, _)| source.slice(r.clone()).to_string())
                .collect::<String>()
        );
        assert_eq!(buffer.commit_batch(batch, None).unwrap(), expected);
        assert_eq!(buffer.rope(), reference.rope());
        let stale = buffer.snapshot().prepare_batch([(0..0, "x")], |_, _| {});
        assert!(buffer.undo());
        assert_eq!(buffer.rope(), &source);
        assert!(buffer.commit_batch(stale, None).is_none());
        assert!(buffer.redo());
        assert_eq!(buffer.rope(), reference.rope());
    }
}
