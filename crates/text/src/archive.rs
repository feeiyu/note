//! Completed dense transactions can pin a whole old rope plus millions of
//! byte mappings. Compress in the background, keeping undo available throughout.
use super::spans::Batch;
use super::*;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

pub(super) enum Slot {
    Live(HistoryEntry),
    Cold {
        revision: u64,
        data: Arc<Mutex<Option<Archive>>>,
    },
}

pub(super) enum Archive {
    Original(Arc<HistoryEntry>),
    Packed(Packed),
}

impl Slot {
    pub(super) fn revision(&self) -> u64 {
        match self {
            Self::Live(entry) => entry.target.revision,
            Self::Cold { revision, .. } => *revision,
        }
    }

    pub(super) fn take(self) -> HistoryEntry {
        match self {
            Self::Live(entry) => entry,
            Self::Cold { revision, data } => {
                // Neither compression nor decompression holds the mutex.
                let archived = data.lock().unwrap().take().unwrap();
                match archived {
                    Archive::Original(entry) => Arc::unwrap_or_clone(entry),
                    Archive::Packed(packed) => packed.unpack(revision),
                }
            }
        }
    }
}

impl Buffer {
    /// Only completed entries are immutable. A job owns no reference to the
    /// buffer; undo, branching, and closing the document can discard its slot.
    pub fn compact_history(&mut self) -> Option<impl FnOnce() + Send + 'static> {
        let undo = self.undo.len() - usize::from(self.group_started);
        let slot = self.undo[..undo]
            .last_mut()
            .into_iter()
            .chain(self.redo.last_mut())
            .find(|slot| matches!(slot, Slot::Live(e) if e.large()))?;
        let revision = slot.revision();
        let data = Arc::new(Mutex::new(None));
        let old = std::mem::replace(
            slot,
            Slot::Cold {
                revision,
                data: data.clone(),
            },
        );
        let Slot::Live(entry) = old else {
            unreachable!()
        };
        *data.lock().unwrap() = Some(Archive::Original(Arc::new(entry)));
        let weak = Arc::downgrade(&data);
        Some(move || {
            let Some(data) = weak.upgrade() else { return };
            let entry = match &*data.lock().unwrap() {
                Some(Archive::Original(entry)) => entry.clone(),
                _ => return,
            };
            if let Ok(packed) = Packed::pack(&entry) {
                let mut slot = data.lock().unwrap();
                if slot.is_some() {
                    *slot = Some(Archive::Packed(packed));
                }
            }
        })
    }
}

impl HistoryEntry {
    fn large(&self) -> bool {
        let edit = &self.change.merged;
        // A small localized edit shares its unaffected rope nodes. Never
        // archive a large document just because a small edit occurred in it.
        let affected = edit.old_end_byte - edit.start_byte;
        let dense = self.change.spans.iter().map(Batch::len).sum::<usize>() >= 8192;
        affected >= self.target.rope.len_bytes() / 4
            && (dense || (self.change.spans.is_empty() && affected >= 4 * 1024 * 1024))
    }
}

// Private, same-process format. Store relative byte and scalar coordinates
// so edits at regular intervals compress even when absolute offsets differ.
pub(super) struct Packed {
    merged: InputEdit,
    selection: Option<SelectionState>,
    carets: usize,
    spans: Vec<Batch<usize>>,
    bytes: Vec<u8>,
}

impl Packed {
    fn pack(entry: &HistoryEntry) -> io::Result<Self> {
        let mut out = io::BufWriter::new(zstd::stream::write::Encoder::new(Vec::new(), 1)?);
        let mut carets = 0;
        let selection = match &entry.selection {
            Some(SelectionState::Multiple {
                primary,
                additional,
            }) => {
                carets = additional.len();
                let mut prev = 0;
                for &(head, anchor) in additional {
                    out.write_all(&head.wrapping_sub(prev).to_ne_bytes())?;
                    out.write_all(&anchor.wrapping_sub(head).to_ne_bytes())?;
                    prev = head;
                }
                Some(SelectionState::Multiple {
                    primary: *primary,
                    additional: Vec::new(),
                })
            }
            single => single.clone(),
        };
        let mut prev = 0usize;
        let mut spans = Vec::with_capacity(entry.change.spans.len());
        for batch in &entry.change.spans {
            spans.push(match batch {
                Batch::Regular(series) => Batch::Regular(*series),
                Batch::Explicit(edits) => {
                    for span in edits {
                        out.write_all(&prev.wrapping_sub(span.start_byte).to_ne_bytes())?;
                        out.write_all(&(span.old_end_byte - span.start_byte).to_ne_bytes())?;
                        out.write_all(&(span.new_end_byte - span.start_byte).to_ne_bytes())?;
                        prev = span.start_byte;
                    }
                    Batch::Explicit(edits.len())
                }
            });
        }
        for chunk in entry.target.rope.chunks() {
            out.write_all(chunk.as_bytes())?;
        }
        let mut bytes = out.into_inner().map_err(|e| e.into_error())?.finish()?;
        bytes.shrink_to_fit();
        Ok(Self {
            merged: entry.change.merged,
            selection,
            carets,
            spans,
            bytes,
        })
    }

    fn unpack(mut self, revision: u64) -> HistoryEntry {
        let mut input =
            io::BufReader::new(zstd::stream::read::Decoder::new(self.bytes.as_slice()).unwrap());
        let mut word = || {
            let mut bytes = [0; size_of::<usize>()];
            input.read_exact(&mut bytes).expect("in-memory history");
            usize::from_ne_bytes(bytes)
        };
        if let Some(SelectionState::Multiple { additional, .. }) = &mut self.selection {
            let mut head = 0usize;
            additional.extend((0..self.carets).map(|_| {
                head = head.wrapping_add(word());
                (head, head.wrapping_add(word()))
            }));
        }
        let mut start_byte = 0usize;
        let spans = self
            .spans
            .into_iter()
            .map(|batch| match batch {
                Batch::Regular(series) => Batch::Regular(series),
                Batch::Explicit(count) => Batch::Explicit(
                    (0..count)
                        .map(|_| {
                            start_byte = start_byte.wrapping_sub(word());
                            EditSpan {
                                start_byte,
                                old_end_byte: start_byte + word(),
                                new_end_byte: start_byte + word(),
                            }
                        })
                        .collect(),
                ),
            })
            .collect();
        HistoryEntry {
            target: Snapshot {
                rope: Rope::from_reader(input).expect("in-memory history"),
                revision,
            },
            change: HistoryChange {
                merged: self.merged,
                spans,
            },
            selection: self.selection,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_group_preserves_selections_and_exact_edit_order() {
        let n = 8192;
        let source = Rope::from_str(&"a中\r\n".repeat(n));
        let mut buffer = Buffer::new(source.clone());
        let selection = SelectionState::Multiple {
            primary: (2, 0),
            additional: (1..n).rev().map(|i| (4 * i, 4 * i + 1)).collect(),
        };
        buffer.begin_group();
        let mut edits = buffer.replace_batch(
            (0..n).rev().map(|i| (4 * i..4 * i + 1, "界")),
            Some(selection.clone()),
        );
        assert!(buffer.compact_history().is_none());
        assert!(!buffer.needs_history_selection());
        edits.extend(
            buffer.replace_batch(
                (0..n)
                    .rev()
                    .map(|i| (4 * i + 1..4 * i + 2, if i % 2 == 0 { "z" } else { "" })),
                None,
            ),
        );
        edits.push(buffer.replace(0..1, "🙂"));
        buffer.end_group();
        let after = buffer.snapshot();
        let saved = buffer.history_target_revision(false);
        buffer.compact_history().unwrap()();
        assert_eq!(buffer.history_target_revision(false), saved);
        let Some(Slot::Cold { data, .. }) = buffer.undo.last() else {
            panic!()
        };
        {
            let guard = data.lock().unwrap();
            let Some(Archive::Packed(packed)) = guard.as_ref() else {
                panic!()
            };
            assert!(matches!(packed.spans[0], Batch::Regular(_)));
            assert!(matches!(packed.spans[1], Batch::Explicit(_)));
            assert!(packed.bytes.len() < source.len_bytes());
        }
        let final_selection = SelectionState::Single(1, 0);
        let (undo, restored) = buffer
            .undo_with_selections(Some(final_selection.clone()))
            .unwrap();
        assert_eq!(restored, Some(selection));
        assert_eq!(buffer.rope(), &source);
        assert!(
            undo.spans()
                .eq(edits.iter().rev().map(|e| EditSpan::from(&inverse(e))))
        );
        assert_eq!(buffer.history_target_revision(true), Some(after.revision));
        buffer.compact_history().unwrap()();
        let (redo, restored) = buffer.redo_with_selections(None).unwrap();
        assert_eq!(restored, Some(final_selection));
        assert_eq!(buffer.rope(), &after.rope);
        assert!(redo.spans().eq(edits.iter().map(EditSpan::from)));
    }

    #[test]
    fn delayed_compression_cannot_overwrite_a_new_history_branch() {
        let original = Rope::from_str(&"a\n".repeat(8192));
        let mut buffer = Buffer::new(original.clone());
        buffer.replace_batch((0..8192).rev().map(|i| (2 * i..2 * i, "x")), None);
        let pack = buffer.compact_history().unwrap();
        assert!(buffer.undo());
        assert_eq!(buffer.rope(), &original);
        buffer.replace(0..1, "b");
        pack();
        assert!(buffer.compact_history().is_none());
        assert!(!buffer.redo());
        assert!(buffer.undo());
        assert_eq!(buffer.rope(), &original);
    }
}
