//! Posted changes are serialized by the host. Text edits may continue while
//! the worker validates and writes the next review.
use super::{SavedReview, Session};
use crate::{Comment, Location, Review, Status, Uuid, invalid, storage};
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
    Session(Uuid),
    Thread(Uuid),
    Reply(MessageKey),
}

pub enum Change {
    Start(Uuid),
    Submit(Uuid, Uuid),
    Respond(Uuid, Vec<(Uuid, Comment)>, [u8; 32]),
    FinishRound(Uuid, Uuid),
    Complete(Uuid),
    Add(Range<usize>, Comment),
    Reply(Uuid, Comment),
    Edit(MessageKey, String),
    Delete(Delete),
    Status(Uuid, Status),
    Reattach(Uuid, Range<usize>),
}

pub struct WriteRequest {
    previous: SavedReview,
    review_locations: Option<Arc<crate::Locations>>,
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
    removed: Vec<Uuid>,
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
            // A reply or completion may be durable before the Markdown is saved.
            // Capture the matching live ranges, never the subsequent UI state.
            review_locations: (matches!(
                change,
                Change::Complete(_)
                    | Change::Reply(..)
                    | Change::Respond(..)
                    | Change::Submit(..)
                    | Change::FinishRound(..)
            ) && self.review().active_session().is_some())
            .then(|| self.locations.clone()),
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
        for id in written.removed {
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
        if let Some(locations) = self.review_locations {
            file.checkpoint_session(rope, &locations)?;
        }
        let mut rebound = None;
        let mut removed = Vec::new();
        let mut posted = None;
        match self.change {
            Change::Submit(session, id) => file.submit_round(session, id)?,
            Change::FinishRound(id, version) => file.finish_round(id, version)?,
            Change::Respond(id, replies, fingerprint) => {
                posted = replies.first().map(|(thread, c)| MessageKey {
                    thread: *thread,
                    message: c.id,
                });
                file.respond(id, replies, fingerprint)?;
            }
            Change::Start(id) => file.start_session(id)?,
            Change::Complete(id) => file.complete_session(id)?,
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
                let thread = file.thread_mut(thread)?;
                if comment.is_agent {
                    return Err(invalid("agent replies require a submitted round"));
                }
                thread.request_changed()?;
                thread.comments.push(comment);
            }
            Change::Edit(key, body) => {
                let thread = file.thread_mut(key.thread)?;
                let existing = thread
                    .comments
                    .iter_mut()
                    .find(|c| c.id == key.message)
                    .ok_or_else(|| io::Error::other("comment no longer exists"))?;
                if existing.is_agent {
                    return Err(invalid("agent comments cannot be edited"));
                }
                if existing.body != body {
                    existing.body = body;
                    thread.request_changed()?;
                }
                posted = Some(key);
            }
            Change::Delete(Delete::Session(id)) => {
                let index = file
                    .sessions
                    .iter()
                    .position(|s| s.id == id && s.completed_at.is_some())
                    .ok_or_else(|| invalid("only a completed review can be deleted"))?;
                file.sessions.remove(index);
                file.threads.retain(|thread| {
                    if thread.session_id == Some(id) {
                        removed.push(thread.id);
                        return false;
                    }
                    true
                });
                if file.sessions.is_empty() {
                    file.version = 1;
                } else if file.sessions.iter().all(|s| s.rounds.is_empty()) {
                    file.version = 2;
                }
            }
            Change::Delete(Delete::Thread(id)) => {
                file.thread_mut(id)?;
                file.threads.retain(|t| t.id != id);
                removed.push(id);
            }
            Change::Delete(Delete::Reply(key)) => {
                let thread = file.thread_mut(key.thread)?;
                let at = thread
                    .comments
                    .iter()
                    .position(|c| c.id == key.message)
                    .filter(|i| *i > 0)
                    .ok_or_else(|| io::Error::other("reply no longer exists"))?;
                if thread.comments[at].is_agent {
                    return Err(invalid("agent replies cannot be deleted"));
                }
                thread.comments.remove(at);
                thread.request_changed()?;
            }
            Change::Status(id, status) => {
                let active = file.active_session().map(|s| s.id);
                let thread = file.thread_mut(id)?;
                if thread.status == Status::Resolved && status == Status::Open {
                    if thread.session_id.is_none()
                        && let Some(session) = active
                    {
                        thread.join_session(session);
                    } else {
                        thread.request_changed()?;
                    }
                }
                thread.status = status;
            }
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
