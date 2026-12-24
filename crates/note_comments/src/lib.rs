//! File-backed Markdown review threads. Coordinates always address raw source,
//! not rendered glyphs or the platform input method's UTF-16 offsets.
mod anchor;
mod round;
mod rows;
pub use round::{ReviewRound, SubmittedRequest};
mod session;
pub mod storage;

pub use anchor::{Anchor, Location, Locations, fingerprint};
use chrono::{DateTime, Utc};
pub use rows::{Binding, RowRequest, Rows};
use serde::{Deserialize, Serialize};
pub use session::{
    Change, CommentSnapshot, Delete, MessageKey, ReadRequest, Refresh, SavedReview, Session,
    WriteRequest, WriteResult,
};
use std::{collections::HashSet, io, ops::Range};
use text::Rope;
pub use uuid::Uuid;

pub const MAX_QUOTE_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<ReviewSession>,
    pub threads: Vec<Thread>,
}

impl Default for Review {
    fn default() -> Self {
        Self {
            version: 1,
            sessions: Vec::new(),
            threads: Vec::new(),
        }
    }
}

/// A review session spanning one or more submissions in the sidecar, distinct from a tab's live `Session`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewSession {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rounds: Vec<ReviewRound>,
    pub id: Uuid,
    pub started_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thread {
    pub id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<Uuid>,
    /// Zero for ordinary comments; review requests start at one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub request_revision: u64,
    pub status: Status,
    pub original_quote: String,
    pub anchor: Anchor,
    /// Observed deletion, not a failed search. Don't migrate a known-deleted
    /// anchor to a different occurrence on the next open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
    pub comments: Vec<Comment>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingStatus {
    Pending,
    AwaitingReview,
    NeedsFollowUp,
    Resolved,
}

impl Thread {
    pub fn processing_status(&self) -> ProcessingStatus {
        if self.status == Status::Resolved {
            return ProcessingStatus::Resolved;
        }
        // An agent may also originate a request. Only an actual reply
        // acknowledges it, and only for the version the agent saw.
        match self.comments.iter().rev().find_map(|c| c.reply_revision) {
            None => ProcessingStatus::Pending,
            Some(rev) if rev == self.request_revision => ProcessingStatus::AwaitingReview,
            Some(_) => ProcessingStatus::NeedsFollowUp,
        }
    }

    fn join_session(&mut self, session: Uuid) {
        // Before the first agent reply, the root and every human reply count
        // as a revision. Keep the original messages and live anchor intact.
        self.session_id = Some(session);
        self.request_revision = self.comments.len() as u64;
    }

    fn request_changed(&mut self) -> io::Result<()> {
        if self.session_id.is_some() {
            self.request_revision = self
                .request_revision
                .checked_add(1)
                .ok_or_else(|| invalid("review request revision overflow"))?;
            self.status = Status::Open;
        }
        Ok(())
    }

    fn validate_comments(&self, ids: &mut HashSet<Uuid>) -> io::Result<()> {
        // Edits, deletions and reattachments can leave gaps in the revision
        // history. Surviving replies still give a lower bound at each step.
        let mut revision = u64::from(self.session_id.is_some());
        for (index, c) in self.comments.iter().enumerate() {
            if !ids.insert(c.id) || c.body.trim().is_empty() || c.author.trim().is_empty() {
                return Err(invalid("invalid or duplicate comment"));
            }
            if c.is_agent {
                let mut changes = HashSet::new();
                if self.session_id.is_none()
                    || c.change_ids
                        .iter()
                        .any(|id| id.is_nil() || !changes.insert(id))
                    || (index > 0) != c.reply_revision.is_some()
                {
                    return Err(invalid("invalid agent comment"));
                }
                if let Some(reply) = c.reply_revision {
                    if reply < revision {
                        return Err(invalid("agent reply precedes its request"));
                    }
                    revision = reply;
                }
            } else {
                if !c.change_ids.is_empty() || c.reply_revision.is_some() {
                    return Err(invalid("unexpected agent metadata on a human comment"));
                }
                if index > 0 && self.session_id.is_some() {
                    revision = revision
                        .checked_add(1)
                        .ok_or_else(|| invalid("review request revision overflow"))?;
                }
            }
        }
        if self.request_revision < revision
            || (self.session_id.is_none() && self.request_revision != 0)
        {
            return Err(invalid("invalid review request revision"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Open,
    Resolved,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comment {
    pub id: Uuid,
    pub author: String,
    pub body: String,
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_agent: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub change_ids: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_revision: Option<u64>,
}

impl Comment {
    pub fn local(body: String) -> Self {
        let author = ["USER", "USERNAME"]
            .iter()
            .find_map(|key| std::env::var(key).ok().filter(|v| !v.trim().is_empty()))
            .unwrap_or_else(|| "Local".into());
        Self {
            id: Uuid::new_v4(),
            author,
            body,
            created_at: Utc::now(),
            is_agent: false,
            change_ids: Vec::new(),
            reply_revision: None,
        }
    }
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

impl Review {
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty() && self.threads.is_empty()
    }

    pub fn active_session(&self) -> Option<&ReviewSession> {
        self.sessions.last().filter(|s| s.completed_at.is_none())
    }

    fn start_session(&mut self, id: Uuid) -> io::Result<()> {
        if let Some(active) = self.active_session() {
            if active.id != id {
                return Err(invalid("a review session is already active"));
            }
        } else {
            self.version = self.version.max(2);
            self.sessions.push(ReviewSession {
                rounds: vec![],
                id,
                started_at: Utc::now(),
                completed_at: None,
            });
        }
        // Starting or resuming a session adopts outstanding discussions.
        for thread in &mut self.threads {
            if thread.session_id.is_none() && thread.status == Status::Open {
                thread.join_session(id);
            }
        }
        Ok(())
    }

    fn complete_session(&mut self, id: Uuid) -> io::Result<()> {
        if self.processing().is_some() {
            return Err(invalid("round_processing"));
        }
        let session = self
            .sessions
            .last_mut()
            .filter(|s| s.id == id && s.completed_at.is_none())
            .ok_or_else(|| invalid("review session is not active"))?;
        if self
            .threads
            .iter()
            .any(|t| t.session_id == Some(id) && t.status == Status::Open)
        {
            return Err(invalid("resolve all review requests before completing"));
        }
        session.completed_at = Some(Utc::now().max(session.started_at));
        Ok(())
    }

    pub fn thread_mut(&mut self, id: Uuid) -> io::Result<&mut Thread> {
        let active = self.active_session().map(|s| s.id);
        let thread = self
            .threads
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| invalid("thread no longer exists"))?;
        if thread.session_id.is_some() && thread.session_id != active {
            return Err(invalid("completed review session is read-only"));
        }
        Ok(thread)
    }

    pub fn add(&mut self, rope: &Rope, range: Range<usize>, comment: Comment) -> io::Result<Uuid> {
        let session_id = self.active_session().map(|s| s.id);
        if comment.is_agent && session_id.is_none() {
            return Err(invalid("agent comments require an active review session"));
        }
        let anchor = Anchor::capture(rope, range, &anchor::fingerprint(rope), &rope.to_string())?;
        let id = Uuid::new_v4();
        self.threads.push(Thread {
            id,
            session_id,
            request_revision: u64::from(session_id.is_some()),
            status: Status::Open,
            original_quote: anchor.exact.clone(),
            anchor,
            detached: false,
            comments: vec![comment],
        });
        Ok(id)
    }

    pub fn reattach(&mut self, id: Uuid, rope: &Rope, range: Range<usize>) -> io::Result<()> {
        let thread = self.thread_mut(id)?;
        let anchor = Anchor::capture(rope, range, &anchor::fingerprint(rope), &rope.to_string())?;
        thread.request_changed()?;
        thread.anchor = anchor;
        thread.detached = false;
        Ok(())
    }

    /// Capture geometry for exactly the snapshot saved to the Markdown file,
    /// never for the possibly newer live buffer when the write completes.
    pub fn checkpoint(&mut self, rope: &Rope, locations: &Locations) -> io::Result<()> {
        self.checkpoint_matching(rope, locations, false)
    }

    fn checkpoint_session(&mut self, rope: &Rope, locations: &Locations) -> io::Result<()> {
        self.checkpoint_matching(rope, locations, true)
    }

    fn checkpoint_matching(
        &mut self,
        rope: &Rope,
        locations: &Locations,
        session_only: bool,
    ) -> io::Result<()> {
        let revision = anchor::fingerprint(rope);
        let mut source = None;
        let active = self.active_session().map(|s| s.id);
        for thread in &mut self.threads {
            if (session_only || thread.session_id.is_some()) && thread.session_id != active {
                continue;
            }
            match locations.get(&thread.id) {
                Some(Location::Attached(range)) => {
                    if thread.anchor.revision != revision
                        || thread.anchor.start_byte != range.start
                        || thread.anchor.end_byte != range.end
                    {
                        thread.anchor = Anchor::capture(
                            rope,
                            range.clone(),
                            &revision,
                            source.get_or_insert_with(|| rope.to_string()),
                        )?;
                    }
                    thread.detached = false;
                }
                Some(Location::Deleted) => thread.detached = true,
                _ => {} // Preserve the last good evidence if a search was inconclusive.
            }
        }
        Ok(())
    }

    fn validate(&self) -> io::Result<()> {
        let expected_version = if self.sessions.is_empty() {
            1
        } else if self.sessions.iter().any(|s| !s.rounds.is_empty()) {
            3
        } else {
            2
        };
        if self.version != expected_version {
            return Err(invalid("unsupported comment file version"));
        }
        let mut sessions = HashSet::new();
        for (index, session) in self.sessions.iter().enumerate() {
            if session.id.is_nil()
                || !sessions.insert(session.id)
                || match session.completed_at {
                    None => index + 1 != self.sessions.len(),
                    Some(end) => end < session.started_at,
                }
            {
                return Err(invalid("invalid or duplicate review session"));
            }
        }
        let active = self.active_session().map(|s| s.id);
        let mut ids = sessions.clone();
        for session in &self.sessions {
            session.validate_rounds(&mut ids)?;
        }
        for thread in &self.threads {
            if let Some(id) = thread.session_id
                && (!sessions.contains(&id)
                    || (Some(id) != active && thread.status == Status::Open))
            {
                return Err(invalid("unknown session or unresolved completed request"));
            }
            let a = &thread.anchor;
            if !ids.insert(thread.id)
                || thread.comments.is_empty()
                || thread.original_quote.is_empty()
                || thread.original_quote.len() > MAX_QUOTE_BYTES
                || a.exact.is_empty()
                || a.exact.len() > MAX_QUOTE_BYTES
                || a.prefix.chars().count() > anchor::CONTEXT_CHARS
                || a.suffix.chars().count() > anchor::CONTEXT_CHARS
                || a.end_byte.checked_sub(a.start_byte) != Some(a.exact.len())
                || !a
                    .revision
                    .strip_prefix("sha256:")
                    .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(invalid("invalid comment thread or anchor"));
            }
            thread.validate_comments(&mut ids)?;
        }
        Ok(())
    }
}
