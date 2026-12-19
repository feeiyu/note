//! Persistent UTF-8 text storage. UI positions use Unicode scalar indices;
//! Tree-sitter uses bytes and the platform input method uses UTF-16.
mod archive;
use archive::Slot;
mod batch;
mod spans;
pub use batch::PreparedBatch;
pub use ropey::Rope;
use std::{io, ops::Range, path::Path};
pub use tree_sitter::InputEdit;
use tree_sitter::Point;

pub const HISTORY_LIMIT: usize = 256;

#[derive(Clone)]
pub struct Snapshot {
    pub rope: Rope,
    pub revision: u64,
}

pub struct Buffer {
    snapshot: Snapshot,
    undo: Vec<Slot>,
    redo: Vec<Slot>,
    grouping: bool,
    group_started: bool,
}

#[derive(Clone)]
struct HistoryEntry {
    target: Snapshot,
    change: HistoryChange,
    selection: Option<SelectionState>,
}

#[derive(Clone)]
pub struct HistoryChange {
    pub merged: InputEdit,
    // Empty for a one-edit transaction; otherwise in application order.
    spans: Vec<spans::Batch>,
}

/// The byte mapping alone suffices for source anchors; history does not need
/// to retain every parser point for large multi-caret transactions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditSpan {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
}

impl From<&InputEdit> for EditSpan {
    fn from(edit: &InputEdit) -> Self {
        Self {
            start_byte: edit.start_byte,
            old_end_byte: edit.old_end_byte,
            new_end_byte: edit.new_end_byte,
        }
    }
}

/// Primary first, followed by additional (head, anchor) pairs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectionState {
    Single(usize, usize),
    Multiple {
        primary: (usize, usize),
        additional: Vec<(usize, usize)>,
    },
}

impl SelectionState {
    pub fn primary(&self) -> (usize, usize) {
        match self {
            Self::Single(head, anchor) => (*head, *anchor),
            Self::Multiple { primary, .. } => *primary,
        }
    }
}

fn inverse(edit: &InputEdit) -> InputEdit {
    InputEdit {
        start_byte: edit.start_byte,
        old_end_byte: edit.new_end_byte,
        new_end_byte: edit.old_end_byte,
        start_position: edit.start_position,
        old_end_position: edit.new_end_position,
        new_end_position: edit.old_end_position,
    }
}

impl Buffer {
    pub fn new(rope: Rope) -> Self {
        Self {
            snapshot: Snapshot { rope, revision: 0 },
            undo: Vec::new(),
            redo: Vec::new(),
            grouping: false,
            group_started: false,
        }
    }

    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Self::new(Rope::from_reader(io::BufReader::new(
            std::fs::File::open(path)?,
        ))?))
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.clone()
    }

    /// Identity of the snapshot an undo/redo would restore. Consumers can
    /// retain non-invertible geometry (e.g. both endpoints of deleted text)
    /// once per history entry rather than once per keystroke in a group.
    pub fn history_target_revision(&self, redo: bool) -> Option<u64> {
        (if redo { &self.redo } else { &self.undo })
            .last()
            .map(Slot::revision)
    }

    pub fn rope(&self) -> &Rope {
        &self.snapshot.rope
    }

    /// A transaction copies only touched rope paths, not the whole document.
    pub fn replace(&mut self, range: Range<usize>, text: &str) -> InputEdit {
        self.replace_with_selection(range, text, None)
    }

    /// Selection endpoints are Unicode scalar indices, in the pre-edit snapshot.
    /// Grouped edits retain the selection from the beginning of the transaction.
    pub fn replace_with_selection(
        &mut self,
        range: Range<usize>,
        text: &str,
        selection: Option<(usize, usize)>,
    ) -> InputEdit {
        self.replace_with_selections(
            range,
            text,
            selection.map(|(head, anchor)| SelectionState::Single(head, anchor)),
        )
    }

    pub fn replace_with_selections(
        &mut self,
        range: Range<usize>,
        text: &str,
        selection: Option<SelectionState>,
    ) -> InputEdit {
        let before = self.history_snapshot();
        let edit = self.replace_text(range, text);
        self.record_edit(before, edit, std::slice::from_ref(&edit), selection);
        edit
    }

    /// Apply disjoint edits in descending source order. The returned edits
    /// describe each precise change for the parser and for history.
    pub fn replace_batch<'a>(
        &mut self,
        edits: impl IntoIterator<Item = (Range<usize>, &'a str)>,
        selection: Option<SelectionState>,
    ) -> Vec<InputEdit> {
        let edits: Vec<_> = edits.into_iter().collect();
        // Keep path copying for sparse edits. Rebuilding a large quiet gap
        // between distant cursors would defeat structural sharing.
        if edits.len() >= 256 {
            let rope = self.rope();
            let start = rope.char_to_byte(edits.last().unwrap().0.start);
            let end = rope.char_to_byte(edits[0].0.end);
            if end.saturating_sub(start) <= edits.len() * 256 {
                // Equal byte and scalar lengths prove the entire interval
                // is ASCII, even when the prefix contains non-ASCII text.
                let first = edits.last().unwrap().0.start;
                let ascii = end - start == edits[0].0.end - first;
                let byte = |ch| {
                    if ascii {
                        start - first + ch
                    } else {
                        rope.char_to_byte(ch)
                    }
                };
                let batch = self.snapshot.prepare_batch(
                    edits
                        .iter()
                        .rev()
                        .map(|(r, s)| (byte(r.start)..byte(r.end), *s)),
                    |_, _| {},
                );
                return self.commit_batch(batch, selection).unwrap();
            }
        }
        let before = self.history_snapshot();
        let mut previous_start = self.rope().len_chars();
        let changes: Vec<_> = edits
            .into_iter()
            .map(|(range, text)| {
                assert!(range.end <= previous_start);
                previous_start = range.start;
                self.replace_text(range, text)
            })
            .collect();
        if let Some(merged) = batch_extent(self.rope(), &changes) {
            self.record_edit(before, merged, &changes, selection);
        }
        changes
    }

    /// Grouped edits only store the first pre-edit selection.
    pub fn needs_history_selection(&self) -> bool {
        !self.group_started
    }

    fn history_snapshot(&self) -> Option<Snapshot> {
        (!self.group_started).then(|| self.snapshot())
    }

    fn replace_text(&mut self, range: Range<usize>, text: &str) -> InputEdit {
        assert!(range.start <= range.end && range.end <= self.rope().len_chars());
        let start_byte = self.rope().char_to_byte(range.start);
        let old_end_byte = self.rope().char_to_byte(range.end);
        let start_position = point(self.rope(), start_byte);
        let old_end_position = point(self.rope(), old_end_byte);
        if !range.is_empty() {
            self.snapshot.rope.remove(range.clone());
        }
        if !text.is_empty() {
            self.snapshot.rope.insert(range.start, text);
        }
        self.snapshot.revision += 1;
        let new_end_byte = start_byte + text.len();
        InputEdit {
            start_byte,
            old_end_byte,
            new_end_byte,
            start_position,
            old_end_position,
            new_end_position: point(self.rope(), new_end_byte),
        }
    }

    fn record_edit(
        &mut self,
        before: Option<Snapshot>,
        merged: InputEdit,
        edits: &[InputEdit],
        selection: Option<SelectionState>,
    ) {
        self.redo.clear();
        if self.grouping && self.group_started {
            let Some(Slot::Live(entry)) = self.undo.last_mut() else {
                unreachable!("active history group")
            };
            let previous = entry.change.merged;
            if entry.change.spans.is_empty() {
                entry.change.append(std::slice::from_ref(&previous));
            }
            entry.change.append(edits);
            let start = previous.start_byte.min(merged.start_byte);
            let old_end =
                previous.old_end_byte + merged.old_end_byte.saturating_sub(previous.new_end_byte);
            let new_end =
                merged.new_end_byte + previous.new_end_byte.saturating_sub(merged.old_end_byte);
            entry.change.merged = InputEdit {
                start_byte: start,
                old_end_byte: old_end,
                new_end_byte: new_end,
                start_position: point(&entry.target.rope, start),
                old_end_position: point(&entry.target.rope, old_end),
                new_end_position: point(&self.snapshot.rope, new_end),
            };
        } else {
            let mut change = HistoryChange {
                merged,
                spans: Vec::new(),
            };
            if edits.len() > 1 {
                change.append(edits);
            }
            self.undo.push(Slot::Live(HistoryEntry {
                target: before.expect("first edit in history entry has a snapshot"),
                change,
                selection,
            }));
            self.group_started = self.grouping;
        }
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.remove(0);
        }
    }

    /// Group a modal editing session into one undo entry, while each edit
    /// still returns its own precise syntax/display invalidation.
    pub fn begin_group(&mut self) {
        if !self.grouping {
            self.grouping = true;
            self.group_started = false;
        }
    }

    pub fn end_group(&mut self) {
        self.grouping = false;
        self.group_started = false;
    }

    /// End a local editing session without changing its current snapshot.
    pub fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.end_group();
    }

    pub fn undo(&mut self) -> bool {
        self.undo_edit().is_some()
    }

    /// Return the inverse transaction so syntax/display state can be rebased
    /// without diffing or reparsing the entire restored snapshot.
    pub fn undo_edit(&mut self) -> Option<InputEdit> {
        self.undo_with_selection(None).map(|(edit, _)| edit)
    }

    pub fn undo_with_selection(
        &mut self,
        selection: Option<(usize, usize)>,
    ) -> Option<(InputEdit, Option<(usize, usize)>)> {
        self.undo_with_selections(
            selection.map(|(head, anchor)| SelectionState::Single(head, anchor)),
        )
        .map(|(change, selection)| (change.merged, selection.map(|s| s.primary())))
    }

    pub fn undo_with_selections(
        &mut self,
        selection: Option<SelectionState>,
    ) -> Option<(HistoryChange, Option<SelectionState>)> {
        self.step_history(false, selection)
    }

    pub fn redo(&mut self) -> bool {
        self.redo_edit().is_some()
    }

    pub fn redo_edit(&mut self) -> Option<InputEdit> {
        self.redo_with_selection(None).map(|(edit, _)| edit)
    }

    pub fn redo_with_selection(
        &mut self,
        selection: Option<(usize, usize)>,
    ) -> Option<(InputEdit, Option<(usize, usize)>)> {
        self.redo_with_selections(
            selection.map(|(head, anchor)| SelectionState::Single(head, anchor)),
        )
        .map(|(change, selection)| (change.merged, selection.map(|s| s.primary())))
    }

    pub fn redo_with_selections(
        &mut self,
        selection: Option<SelectionState>,
    ) -> Option<(HistoryChange, Option<SelectionState>)> {
        self.step_history(true, selection)
    }

    fn step_history(
        &mut self,
        redo: bool,
        selection: Option<SelectionState>,
    ) -> Option<(HistoryChange, Option<SelectionState>)> {
        self.end_group();
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let mut entry = from.pop()?.take();
        let next = Snapshot {
            rope: entry.target.rope,
            revision: self.snapshot.revision + 1,
        };
        entry.target = std::mem::replace(&mut self.snapshot, next);
        entry.change.invert();
        let result = entry.change.clone();
        let previous = std::mem::replace(&mut entry.selection, selection);
        to.push(Slot::Live(entry));
        Some((result, previous))
    }
}

/// Enclosing edit for display invalidation of a descending, disjoint batch.
/// Range anchors must use the individual edits, not this envelope.
pub fn batch_extent(after: &Rope, changes: &[InputEdit]) -> Option<InputEdit> {
    let (last, first) = (changes.first()?, changes.last()?);
    let delta: isize = changes
        .iter()
        .map(|e| e.new_end_byte as isize - e.old_end_byte as isize)
        .sum();
    let new_end_byte = last.old_end_byte.saturating_add_signed(delta);
    Some(InputEdit {
        start_byte: first.start_byte,
        start_position: first.start_position,
        old_end_byte: last.old_end_byte,
        old_end_position: last.old_end_position,
        new_end_byte,
        new_end_position: point(after, new_end_byte),
    })
}

pub fn point(rope: &Rope, byte: usize) -> Point {
    let row = rope.byte_to_line(byte);
    Point::new(row, byte - rope.line_to_byte(row))
}

/// Borrow the containing chunk directly for Tree-sitter's input callback.
pub fn chunk_at(rope: &Rope, byte: usize) -> &[u8] {
    if byte >= rope.len_bytes() {
        return &[];
    }
    let (chunk, start, _, _) = rope.chunk_at_byte(byte);
    &chunk.as_bytes()[byte - start..]
}

/// Unicode word/space/punctuation segment containing a byte in a bounded text
/// window. At the end of the window, select the preceding segment.
pub fn word_range(text: &str, byte: usize) -> Range<usize> {
    use unicode_segmentation::UnicodeSegmentation;
    let byte = byte.min(text.len().saturating_sub(1));
    text.split_word_bound_indices()
        .find(|(start, word)| *start <= byte && byte < start + word.len())
        .map(|(start, word)| start..start + word.len())
        .unwrap_or(0..0)
}

/// Extend a pointer selection by whole units, keeping the initial word or line
/// selected even when the drag reverses. An empty seed is a normal caret.
pub fn selection_endpoints(seed: &Range<usize>, target: &Range<usize>) -> (usize, usize) {
    if target.start < seed.start {
        (seed.end, target.start)
    } else {
        (seed.start, target.end.max(seed.end))
    }
}

/// Native word movement/deletion: skip whitespace, then consume one run of
/// letters/digits/underscores or punctuation. Positions are grapheme boundaries,
/// so combining marks and emoji stay intact. Stream the rope, including giant
/// lines, rather than allocating a document-sized string.
pub fn word_boundary(rope: &Rope, position: usize, forward: bool) -> usize {
    WordRun::default().advance(rope, position, forward).0
}

/// Retain word classification across bounded display windows. `advance` returns
/// whether a word boundary was found, rather than merely the window's edge.
#[derive(Default)]
pub struct WordRun {
    kind: Option<u8>,
}

impl WordRun {
    pub fn advance(&mut self, rope: &Rope, position: usize, forward: bool) -> (usize, bool) {
        let mut position = position.min(rope.len_chars());
        loop {
            let next = grapheme_boundary(rope, position, forward);
            if next == position {
                return (position, false);
            }
            let ch = rope.char(position.min(next));
            let class = if ch.is_whitespace() {
                0
            } else if ch.is_alphanumeric() || ch == '_' {
                1
            } else {
                2
            };
            if let Some(previous) = self.kind {
                if class != previous {
                    return (position, true);
                }
            } else if class != 0 {
                self.kind = Some(class);
            }
            position = next;
        }
    }
}

/// Move by an extended grapheme cluster without flattening even a giant line.
pub fn grapheme_boundary(rope: &Rope, position: usize, forward: bool) -> usize {
    use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};
    if (forward && position == rope.len_chars()) || (!forward && position == 0) {
        return position;
    }
    let at = if forward { position } else { position - 1 };
    let (mut chunk, mut start, start_char, _) = rope.chunk_at_char(at);
    let local = ropey::str_utils::char_to_byte_idx(chunk, at - start_char);
    let byte = start
        + local
        + if forward {
            0
        } else {
            chunk[local..].chars().next().unwrap().len_utf8()
        };
    // Between two ASCII code points the only non-boundary is CRLF. The
    // Unicode cursor still handles cluster context and cross-chunk positions.
    let bytes = chunk.as_bytes();
    let left = if forward {
        Some(local)
    } else {
        local.checked_sub(1)
    };
    if let Some(left) = left
        && let Some(&right) = bytes.get(left + 1)
        && bytes[left].is_ascii()
        && right.is_ascii()
        && (bytes[left], right) != (b'\r', b'\n')
    {
        return if forward { position + 1 } else { position - 1 };
    }
    let mut cursor = GraphemeCursor::new(byte, rope.len_bytes(), true);
    loop {
        let result = if forward {
            cursor.next_boundary(chunk, start)
        } else {
            cursor.prev_boundary(chunk, start)
        };
        match result {
            Ok(Some(boundary)) => return rope.byte_to_char(boundary),
            Ok(None) => return if forward { rope.len_chars() } else { 0 },
            Err(GraphemeIncomplete::PreContext(end)) => {
                let (context, context_start, _, _) = rope.chunk_at_byte(end - 1);
                cursor.provide_context(&context[..end - context_start], context_start);
            }
            Err(GraphemeIncomplete::NextChunk) => {
                (chunk, start, _, _) = rope.chunk_at_byte(start + chunk.len());
            }
            Err(GraphemeIncomplete::PrevChunk) => {
                (chunk, start, _, _) = rope.chunk_at_byte(start - 1);
            }
            Err(GraphemeIncomplete::InvalidOffset) => {
                unreachable!("rope chunk covers grapheme cursor")
            }
        }
    }
}

/// Count leading ASCII whitespace bytes covering up to `columns` indentation
/// columns. A Tab advances to the next stop and is consumed whole even when it
/// crosses the requested limit. Content and line endings are never consumed.
pub fn indent_prefix_bytes(source: &str, columns: usize, tab_width: usize) -> usize {
    let tab_width = tab_width.max(1);
    let mut width = 0;
    let mut bytes = 0;
    for byte in source.bytes() {
        if width >= columns || !matches!(byte, b' ' | b'\t') {
            break;
        }
        width += if byte == b'\t' {
            tab_width - width % tab_width
        } else {
            1
        };
        bytes += 1;
    }
    bytes
}

/// Stream a snapshot to a same-directory temporary file, then atomically replace
/// the target. No document-sized String is allocated. Preserve file permissions.
pub fn save(snapshot: &Snapshot, path: &Path) -> io::Result<()> {
    use io::Write;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    if let Ok(metadata) = std::fs::metadata(path) {
        temporary
            .as_file()
            .set_permissions(metadata.permissions())?;
    }
    {
        let mut writer = io::BufWriter::new(temporary.as_file_mut());
        snapshot.rope.write_to(&mut writer)?;
        writer.flush()?;
    }
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indentation_prefix_uses_tab_stops_and_preserves_content() {
        for (source, columns, tab_width, expected) in [
            ("", 4, 4, 0),
            ("   text", 0, 4, 0),
            ("   text", 2, 4, 2),
            ("\ttext", 2, 4, 1),
            (" \t\ttext", 4, 4, 2),
            (" \t\ttext", 8, 4, 3),
            (" \t \ttext", 6, 3, 4),
            (" \t中文", 8, 4, 2),
            (" \t\r\n next", 8, 4, 2),
            ("\u{a0}text", 4, 4, 0),
            ("\t text", 2, 0, 2),
        ] {
            let bytes = indent_prefix_bytes(source, columns, tab_width);
            assert_eq!(
                bytes, expected,
                "{source:?}, columns={columns}, tab_width={tab_width}"
            );
            assert!(source.is_char_boundary(bytes));
        }
    }

    #[test]
    fn word_motion_streams_unicode_graphemes_whitespace_and_long_runs() {
        for segment in ["snake_case", "中文", "cafe\u{301}", "👩‍💻", ",.!"] {
            let source = format!("  {segment}  ");
            let rope = Rope::from_str(&source);
            let end = 2 + segment.chars().count();
            assert_eq!(word_boundary(&rope, 0, true), end);
            assert_eq!(word_boundary(&rope, rope.len_chars(), false), 2);
            assert_eq!(word_boundary(&rope, end, false), 2);
        }
        let rope = Rope::from_str(&format!("{} next", "a".repeat(20_000)));
        assert_eq!(word_boundary(&rope, 0, true), 20_000);
        assert_eq!(word_boundary(&rope, 20_000, false), 0);
        assert_eq!(word_boundary(&rope, 20_000, true), rope.len_chars());
        assert_eq!(word_boundary(&rope, 0, false), 0);
        assert_eq!(word_boundary(&Rope::new(), 0, true), 0);
    }

    #[test]
    fn history_restores_selections_and_keeps_the_first_selection_of_a_group() {
        let mut buffer = Buffer::new(Rope::from_str("中文\nabc\n"));
        buffer.begin_group();
        buffer.replace_with_selection(3..3, "  ", Some((6, 3)));
        buffer.replace_with_selection(8..8, "X", Some((8, 8)));
        buffer.end_group();
        let (_, selection) = buffer.undo_with_selection(Some((9, 9))).unwrap();
        assert_eq!(selection, Some((6, 3)));
        assert_eq!(buffer.rope().to_string(), "中文\nabc\n");
        let (_, selection) = buffer.redo_with_selection(Some((6, 3))).unwrap();
        assert_eq!(selection, Some((9, 9)));
        assert_eq!(buffer.rope().to_string(), "中文\n  abcX\n");
        buffer.undo_with_selection(Some((9, 9))).unwrap();
        buffer.replace_with_selection(3..6, "new", Some((6, 3)));
        assert!(buffer.redo_with_selection(Some((6, 6))).is_none());
    }

    #[test]
    fn unicode_word_selection_keeps_identifiers_accents_and_emoji_intact() {
        for (text, byte, expected) in [
            ("hello world", 2, "hello"),
            ("hello world", 11, "world"),
            ("snake_case café", 4, "snake_case"),
            ("cafe\u{301} next", 4, "cafe\u{301}"),
            ("a   b", 2, "   "),
            ("a, b", 1, ","),
            ("你好", 1, "你"),
            ("👩‍💻!", 4, "👩‍💻"),
            ("", 0, ""),
        ] {
            assert_eq!(&text[word_range(text, byte)], expected);
        }
    }

    #[test]
    fn unicode_edit_positions_and_persistent_snapshots() {
        let mut buffer = Buffer::new(Rope::from_str("# 中文\n🦀 rust\n"));
        let before = buffer.snapshot();
        let edit = buffer.replace(2..4, "你好\n世界");
        assert_eq!(edit.start_byte, 2);
        assert_eq!(edit.old_end_byte, 8);
        assert_eq!(edit.new_end_position, Point::new(1, 6));
        assert_eq!(before.rope.to_string(), "# 中文\n🦀 rust\n");
        assert_eq!(buffer.rope().to_string(), "# 你好\n世界\n🦀 rust\n");
        assert!(buffer.undo());
        assert_eq!(buffer.rope(), &before.rope);
        assert!(buffer.redo());
        assert_eq!(buffer.snapshot().revision, 3);
    }

    #[test]
    fn chunks_reconstruct_utf8() {
        let rope = Rope::from_str(&"中文🦀\n".repeat(1000));
        let mut bytes = Vec::new();
        while bytes.len() < rope.len_bytes() {
            bytes.extend_from_slice(chunk_at(&rope, bytes.len()));
        }
        assert_eq!(bytes, rope.to_string().as_bytes());
        assert!(chunk_at(&rope, bytes.len()).is_empty());
    }

    #[test]
    fn tree_sitter_points_count_only_lf() {
        let rope = Rope::from_str("a\r\n中\u{2028}b\rc\n");
        assert_eq!(point(&rope, 3), Point::new(1, 0));
        assert_eq!(point(&rope, rope.len_bytes() - 1), Point::new(1, 9));
    }

    #[test]
    fn graphemes_cross_rope_chunks() {
        use unicode_segmentation::UnicodeSegmentation;
        let source = "ascii\twords\r\na\u{301}👨‍👩‍👧‍👦🇨🇳\r\n".repeat(400);
        let rope = Rope::from_str(&source);
        let expected: Vec<_> = source
            .grapheme_indices(true)
            .map(|(byte, _)| rope.byte_to_char(byte))
            .chain([rope.len_chars()])
            .collect();
        for pair in expected.windows(2) {
            for position in pair[0]..pair[1] {
                assert_eq!(grapheme_boundary(&rope, position, true), pair[1]);
                assert_eq!(grapheme_boundary(&rope, position + 1, false), pair[0]);
            }
        }
    }

    #[test]
    fn atomic_save_round_trips_and_invalid_utf8_is_rejected() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let buffer = Buffer::new(Rope::from_str("# 中文\r\n🦀\n"));
        save(&buffer.snapshot(), file.path()).unwrap();
        assert_eq!(Buffer::open(file.path()).unwrap().rope(), buffer.rope());
        std::fs::write(file.path(), [0xff, 0xfe]).unwrap();
        assert!(Buffer::open(file.path()).is_err());
    }
}
