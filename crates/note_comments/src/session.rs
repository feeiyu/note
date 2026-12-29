//! One document's posted discussions and live byte ranges. Only the ranges
//! participate in text history, never replies, resolutions or disk baselines.
use crate::{
    Location, Locations, Review, Thread, Uuid,
    storage::{self, Baseline},
};
use std::{
    collections::{HashMap, VecDeque},
    io,
    ops::Range,
    path::Path,
    sync::Arc,
};
use text::{EditSpan, Rope};

mod write;
pub use write::{Change, Delete, MessageKey, WriteRequest, WriteResult};

/// The review and the fingerprint against which its next write must compare.
#[derive(Clone, Default, PartialEq)]
pub struct SavedReview {
    file: Arc<Review>,
    baseline: Baseline,
}

/// Cheap immutable input for document saves and untitled session recovery.
#[derive(Clone, PartialEq)]
pub struct CommentSnapshot {
    saved: SavedReview,
    locations: Arc<Locations>,
}

impl CommentSnapshot {
    /// Save As must not reuse the source document's overwrite permission.
    pub fn reset_disk_baseline(&mut self) {
        self.saved.baseline = None;
    }

    fn checkpoint(&self, rope: &Rope) -> io::Result<Review> {
        let mut next = self.saved.file.as_ref().clone();
        next.checkpoint(rope, &self.locations)?;
        Ok(next)
    }

    /// Run off the UI thread. Recovery uses the same bounded format as a sidecar.
    pub fn encode(&self, rope: &Rope) -> io::Result<String> {
        storage::encode(&self.checkpoint(rope)?)
    }

    pub fn decode(data: &str, rope: &Rope) -> io::Result<Self> {
        let file = storage::decode(data.as_bytes())?;
        Ok(Self {
            locations: Arc::new(file.locate(rope)),
            saved: SavedReview {
                file: Arc::new(file),
                baseline: None,
            },
        })
    }

    /// Checkpoint against the exact text being saved, not a later live edit.
    pub fn save(self, document: &Path, rope: &Rope) -> io::Result<Option<SavedReview>> {
        let next = self.checkpoint(rope)?;
        // An unchanged untitled review still needs its first companion file.
        if self.saved.baseline.is_some() && next == *self.saved.file {
            return Ok(None);
        }
        let baseline = storage::write(&storage::path_for(document), &next, self.saved.baseline)?;
        Ok(Some(SavedReview {
            file: Arc::new(next),
            baseline,
        }))
    }
}

#[derive(Clone, Default)]
pub struct Session {
    saved: SavedReview,
    locations: Arc<Locations>,
    history: VecDeque<(u64, Arc<Locations>)>,
    // Moving a whole quote preserves its content and relative order. This
    // revision is independent of the host's generation for stale sidecar I/O.
    pub(super) row_revision: u64,
}

impl Session {
    pub fn review(&self) -> &Arc<Review> {
        &self.saved.file
    }

    pub fn locations(&self) -> &Arc<Locations> {
        &self.locations
    }

    /// An explicit replacement range supersedes the generic span mapping for
    /// this edit only. Undo must still restore the pre-edit binding.
    pub fn set_review_location(&mut self, id: Uuid, range: Option<Range<usize>>) {
        let location = range.map_or(Location::Deleted, Location::Attached);
        Arc::make_mut(&mut self.locations).insert(id, location);
        self.row_revision += 1;
    }

    /// Check the same disk precondition as a comment write before changing text.
    pub fn check_baseline(&self, sidecar: &Path) -> io::Result<()> {
        storage::check_baseline(sidecar, self.saved.baseline)
    }

    pub fn snapshot(&self) -> CommentSnapshot {
        CommentSnapshot {
            saved: self.saved.clone(),
            locations: self.locations.clone(),
        }
    }

    pub fn restore(mut snapshot: CommentSnapshot) -> Self {
        snapshot.reset_disk_baseline();
        Self {
            saved: snapshot.saved,
            locations: snapshot.locations,
            ..Self::default()
        }
    }

    /// Edits during a document save already moved the live locations.
    pub fn accept_checkpoint(&mut self, saved: SavedReview) {
        self.saved = saved;
    }

    fn positions_mut(&mut self) -> impl Iterator<Item = &mut Arc<Locations>> {
        std::iter::once(&mut self.locations)
            .chain(self.history.iter_mut().map(|(_, positions)| positions))
    }

    fn forget_position(&mut self, id: Uuid) {
        for positions in self.positions_mut() {
            if positions.contains_key(&id) {
                Arc::make_mut(positions).remove(&id);
            }
        }
    }

    /// Map spans in application order. `history_target` is the revision being
    /// restored by undo/redo; `undo_target` is the buffer's next undo target
    /// after the transaction. Remember just one snapshot per edit group.
    /// Returns whether the host has anchor geometry to refresh.
    pub fn rebase(
        &mut self,
        before: u64,
        spans: impl Iterator<Item = EditSpan>,
        history_target: Option<u64>,
        undo_target: Option<u64>,
    ) -> bool {
        if self.review().threads.is_empty() && self.locations.is_empty() {
            return false;
        }
        let restored = history_target.and_then(|target| {
            let index = self.history.iter().position(|(rev, _)| *rev == target)?;
            Some(self.history.remove(index)?.1)
        });
        if (history_target.is_some() || undo_target == Some(before)) && !self.locations.is_empty() {
            self.history.push_back((before, self.locations.clone()));
            if self.history.len() > text::HISTORY_LIMIT {
                self.history.pop_front();
            }
        }
        let mut reproject = restored.is_some();
        let locations = Arc::make_mut(&mut self.locations);
        for span in spans {
            for location in locations.values_mut() {
                reproject |= location.apply(span);
            }
        }
        if let Some(restored) = restored {
            // Newer threads absent from history still need the span mapping.
            locations.extend(Arc::unwrap_or_clone(restored));
        }
        if reproject {
            self.row_revision += 1;
        }
        true
    }

    /// A whole-document reload needs a fresh search, not a recorded deletion.
    pub fn reset_locations(&mut self) {
        self.locations = Arc::default();
        self.row_revision += 1;
    }

    pub fn read_request(&self, ready: bool) -> ReadRequest {
        ReadRequest {
            previous: self.saved.clone(),
            complete: ready && self.locations.len() == self.review().threads.len(),
        }
    }

    /// Apply only after the host checks the request generation, path and, for
    /// newly located anchors, text revision. Return whether the index changed.
    pub fn apply_refresh(&mut self, refresh: Refresh) -> bool {
        let relocated = refresh.relocated();
        for id in refresh.invalidated {
            self.forget_position(id);
        }
        for (id, location) in refresh.located {
            Arc::make_mut(&mut self.locations)
                .entry(id)
                .or_insert(location);
        }
        self.install(refresh.saved, relocated)
    }

    // An index of open ranges by thread number survives message-only changes.
    fn install(&mut self, saved: SavedReview, relocated: bool) -> bool {
        let indexed = |t: &Thread| (t.id, t.status);
        let changed = relocated
            || self
                .review()
                .threads
                .iter()
                .map(indexed)
                .ne(saved.file.threads.iter().map(indexed));
        self.saved = saved;
        changed
    }
}

pub struct ReadRequest {
    previous: SavedReview,
    complete: bool,
}

pub struct Refresh {
    saved: SavedReview,
    located: Locations,
    invalidated: Vec<Uuid>,
    pub disk_changed: bool,
}

impl Refresh {
    pub fn relocated(&self) -> bool {
        !self.located.is_empty()
    }
}

impl ReadRequest {
    /// Compare bindings on the I/O worker. Replies, resolutions and reordering
    /// neither rescan the Markdown nor replace positions in an unsaved buffer.
    pub fn read(self, sidecar: &Path, rope: &Rope) -> io::Result<Option<Refresh>> {
        let (file, baseline) = storage::read(sidecar)?;
        let disk_changed = self.previous.baseline != baseline;
        if self.complete && !disk_changed {
            return Ok(None);
        }
        let (located, invalidated) =
            binding_updates(&self.previous.file, &file, self.complete, rope);
        Ok(Some(Refresh {
            saved: SavedReview {
                file: Arc::new(file),
                baseline,
            },
            located,
            invalidated,
            disk_changed,
        }))
    }
}

fn binding_updates(
    previous: &Review,
    next: &Review,
    complete: bool,
    rope: &Rope,
) -> (Locations, Vec<Uuid>) {
    let mut old: HashMap<_, _> = previous.threads.iter().map(|t| (t.id, t)).collect();
    let mut invalidated = Vec::new();
    let locations = next.locate_matching(rope, |thread| match old.remove(&thread.id) {
        Some(t) if t.anchor == thread.anchor && t.detached == thread.detached => !complete,
        Some(_) => {
            invalidated.push(thread.id);
            true
        }
        None => true,
    });
    invalidated.extend(old.into_keys()); // Removed threads must also leave undo history.
    (locations, invalidated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Comment, Status};
    use std::collections::HashSet;

    #[test]
    fn binding_updates_only_locate_new_or_changed_ranges() {
        let rope = Rope::from_str("abcdef");
        let mut old = Review::default();
        let mut add = |r| old.add(&rope, r, Comment::local("initial".into())).unwrap();
        let (kept, moved, removed) = (add(0..1), add(1..2), add(2..3));
        let mut next = old.clone();
        next.threads.swap(0, 2);
        let t = next.thread_mut(kept).unwrap();
        t.status = Status::Resolved;
        t.comments.push(Comment::local("reply".into()));
        let (positions, forgotten) = binding_updates(&old, &next, true, &rope);
        assert!(positions.is_empty() && forgotten.is_empty());
        // After a document reload the same review must restore all missing bindings.
        assert_eq!(
            binding_updates(&old, &next, false, &rope).0,
            next.locate(&rope)
        );

        next.threads.retain(|t| t.id != removed);
        next.reattach(moved, &rope, 3..5).unwrap();
        let new = next.add(&rope, 5..6, Comment::local("new".into())).unwrap();
        let (positions, forgotten) = binding_updates(&old, &next, true, &rope);
        assert_eq!(
            positions,
            [
                (moved, Location::Attached(3..5)),
                (new, Location::Attached(5..6))
            ]
            .into()
        );
        assert_eq!(
            forgotten.into_iter().collect::<HashSet<_>>(),
            [moved, removed].into()
        );
    }
}
