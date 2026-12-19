//! File-backed Markdown review threads. Coordinates always address raw source,
//! not rendered glyphs or the platform input method's UTF-16 offsets.
mod anchor;
mod rows;
mod session;
pub mod storage;

pub use anchor::{Anchor, Location, Locations};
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
    pub threads: Vec<Thread>,
}

impl Default for Review {
    fn default() -> Self {
        Self {
            version: 1,
            threads: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thread {
    pub id: Uuid,
    pub status: Status,
    pub original_quote: String,
    pub anchor: Anchor,
    /// Observed deletion, not a failed search. Don't migrate a known-deleted
    /// anchor to a different occurrence on the next open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
    pub comments: Vec<Comment>,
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
        }
    }
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

impl Review {
    pub fn thread_mut(&mut self, id: Uuid) -> io::Result<&mut Thread> {
        self.threads
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| invalid("thread no longer exists"))
    }

    pub fn add(&mut self, rope: &Rope, range: Range<usize>, comment: Comment) -> io::Result<Uuid> {
        let anchor = Anchor::capture(rope, range, &anchor::fingerprint(rope), &rope.to_string())?;
        let id = Uuid::new_v4();
        self.threads.push(Thread {
            id,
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
        thread.anchor =
            Anchor::capture(rope, range, &anchor::fingerprint(rope), &rope.to_string())?;
        thread.detached = false;
        Ok(())
    }

    /// Capture geometry for exactly the snapshot saved to the Markdown file,
    /// never for the possibly newer live buffer when the write completes.
    pub fn checkpoint(&mut self, rope: &Rope, locations: &Locations) -> io::Result<()> {
        let revision = anchor::fingerprint(rope);
        let mut source = None;
        for thread in &mut self.threads {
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
        if self.version != 1 {
            return Err(invalid("unsupported comment file version"));
        }
        let mut ids = HashSet::new();
        for thread in &self.threads {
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
            for c in &thread.comments {
                if !ids.insert(c.id) || c.body.trim().is_empty() || c.author.trim().is_empty() {
                    return Err(invalid("invalid or duplicate comment"));
                }
            }
        }
        Ok(())
    }
}
