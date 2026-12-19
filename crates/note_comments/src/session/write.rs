//! Posted changes are serialized by the host. Text edits may continue while
//! the worker validates and writes the next review.
use super::{SavedReview, Session};
use crate::{Comment, Location, Review, Status, Uuid, storage};
use std::{io, ops::Range, path::Path, sync::Arc};
use text::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageKey {
    pub thread: Uuid,
    pub message: Uuid,
}

impl MessageKey {
    pub fn get(self, file: &Review) -> Option<&Comment> {
        file.threads
            .iter()
            .find(|t| t.id == self.thread)?
            .comments
            .iter()
            .find(|c| c.id == self.message)
    }
}

#[derive(Clone, Copy)]
pub enum Delete {
    Thread(Uuid),
    Reply(MessageKey),
}

pub enum Change {
    Add(Range<usize>, Comment),
    Reply(Uuid, Comment),
    Edit(MessageKey, String),
    Delete(Delete),
    Status(Uuid, Status),
    Reattach(Uuid, Range<usize>),
}

pub struct WriteRequest {
    previous: SavedReview,
    change: Change,
    provisional: Option<Uuid>,
}

/// Return to the originating session even on failure to retire the temporary
/// binding from live positions and undo history.
#[must_use]
pub struct WriteResult {
    provisional: Option<Uuid>,
    result: io::Result<Written>,
}

struct Written {
    saved: SavedReview,
    rebound: Option<Uuid>,
    removed: Option<Uuid>,
    posted: Option<MessageKey>,
}

impl Session {
    pub fn begin_write(&mut self, change: Change) -> WriteRequest {
        // A failed reattach must leave the previously committed binding intact.
        let provisional = match &change {
            Change::Add(range, _) | Change::Reattach(_, range) => {
                let key = Uuid::new_v4();
                Arc::make_mut(&mut self.locations).insert(key, Location::Attached(range.clone()));
                Some(key)
            }
            _ => None,
        };
        WriteRequest {
            previous: self.saved.clone(),
            change,
            provisional,
        }
    }

    /// Returns whether the open-range index changed and the posted message, if any.
    pub fn finish_write(&mut self, write: WriteResult) -> io::Result<(bool, Option<MessageKey>)> {
        let written = write.result.inspect_err(|_| {
            if let Some(key) = write.provisional {
                self.forget_position(key);
            }
        })?;
        if let Some(id) = written.removed {
            self.forget_position(id);
        }
        if let (Some(id), Some(key)) = (written.rebound, write.provisional) {
            // Re-key every revision captured during the write. Older revisions
            // must not resurrect the binding that was explicitly replaced.
            for positions in self
                .positions_mut()
                .filter(|p| p.contains_key(&id) || p.contains_key(&key))
            {
                let positions = Arc::make_mut(positions);
                positions.remove(&id);
                if let Some(location) = positions.remove(&key) {
                    positions.insert(id, location);
                }
            }
        }
        let changed = self.install(written.saved, written.rebound.is_some());
        Ok((changed, written.posted))
    }
}

impl WriteRequest {
    /// Blocking worker operation. Untitled documents use the same validation
    /// and size limit but have no companion path yet.
    pub fn run(self, sidecar: Option<&Path>, rope: &Rope) -> WriteResult {
        WriteResult {
            provisional: self.provisional,
            result: self.write(sidecar, rope),
        }
    }

    fn write(self, sidecar: Option<&Path>, rope: &Rope) -> io::Result<Written> {
        let mut file = self.previous.file.as_ref().clone();
        let mut rebound = None;
        let mut removed = None;
        let mut posted = None;
        match self.change {
            Change::Add(range, comment) => {
                let message = comment.id;
                let thread = file.add(rope, range, comment)?;
                rebound = Some(thread);
                posted = Some(MessageKey { thread, message });
            }
            Change::Reply(thread, comment) => {
                posted = Some(MessageKey {
                    thread,
                    message: comment.id,
                });
                file.thread_mut(thread)?.comments.push(comment);
            }
            Change::Edit(key, body) => {
                let existing = file
                    .thread_mut(key.thread)?
                    .comments
                    .iter_mut()
                    .find(|c| c.id == key.message)
                    .ok_or_else(|| io::Error::other("comment no longer exists"))?;
                existing.body = body;
                posted = Some(key);
            }
            Change::Delete(Delete::Thread(id)) => {
                file.threads.retain(|t| t.id != id);
                removed = Some(id);
            }
            Change::Delete(Delete::Reply(key)) => {
                let messages = &mut file.thread_mut(key.thread)?.comments;
                let at = messages
                    .iter()
                    .position(|c| c.id == key.message)
                    .filter(|i| *i > 0)
                    .ok_or_else(|| io::Error::other("reply no longer exists"))?;
                messages.remove(at);
            }
            Change::Status(id, status) => file.thread_mut(id)?.status = status,
            Change::Reattach(id, range) => {
                file.reattach(id, rope, range)?;
                rebound = Some(id);
            }
        }
        let baseline = if let Some(path) = sidecar {
            storage::write(path, &file, self.previous.baseline)?
        } else {
            storage::encode(&file)?;
            None
        };
        Ok(Written {
            saved: SavedReview {
                file: Arc::new(file),
                baseline,
            },
            rebound,
            removed,
            posted,
        })
    }
}
