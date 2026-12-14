use super::{MAX_QUOTE_BYTES, Review, Thread, Uuid, invalid};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, io, ops::Range};
use text::{EditSpan, Rope};

pub(super) const CONTEXT_CHARS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub revision: String,
    pub start_byte: usize,
    pub end_byte: usize,
    pub exact: String,
    pub prefix: String,
    pub suffix: String,
    /// At capture time even the quote *and* its distinguishing context
    /// matched more than one passage. A later deletion can make the wrong
    /// remaining passage look unique. Trust offsets only on this revision.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub position_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    Attached(Range<usize>),
    Ambiguous,
    Orphaned,
    Deleted,
}
pub type Locations = HashMap<Uuid, Location>;

pub(super) fn fingerprint(rope: &Rope) -> String {
    let mut hash = Sha256::new();
    for chunk in rope.chunks() {
        hash.update(chunk.as_bytes());
    }
    format!("sha256:{}", hex::encode(hash.finalize()))
}

impl Location {
    /// Edits arrive in application order. At an insertion, the start has
    /// right affinity and the exclusive end has left affinity. Return true if
    /// the selected text may have changed, not if the whole range merely moved.
    pub fn apply(&mut self, edit: EditSpan) -> bool {
        let Self::Attached(r) = self else {
            return false;
        };
        if edit.start_byte >= r.end {
            return false;
        }
        if edit.old_end_byte <= r.start {
            r.start = edit.new_end_byte + (r.start - edit.old_end_byte);
            r.end = edit.new_end_byte + (r.end - edit.old_end_byte);
            return false;
        } else if edit.start_byte <= r.start && edit.old_end_byte >= r.end {
            *self = Self::Deleted;
        } else {
            // Only surviving original text at the boundary belongs to us.
            if edit.start_byte <= r.start {
                r.start = edit.new_end_byte;
            }
            r.end = if edit.old_end_byte < r.end {
                edit.new_end_byte + (r.end - edit.old_end_byte)
            } else {
                edit.start_byte
            };
        }
        true
    }
}

impl Anchor {
    pub(super) fn capture(
        rope: &Rope,
        r: Range<usize>,
        revision: &str,
        source: &str,
    ) -> io::Result<Self> {
        if r.is_empty() || r.len() > MAX_QUOTE_BYTES {
            return Err(invalid(
                "select between 1 and 65536 bytes of Markdown source",
            ));
        }
        let slice = rope
            .get_byte_slice(r.clone())
            .ok_or_else(|| invalid("invalid UTF-8 selection"))?;
        let start = rope.byte_to_char(r.start);
        let end = rope.byte_to_char(r.end);
        let mut anchor = Self {
            revision: revision.to_owned(),
            start_byte: r.start,
            end_byte: r.end,
            exact: slice.to_string(),
            prefix: rope
                .slice(start.saturating_sub(CONTEXT_CHARS)..start)
                .to_string(),
            suffix: rope
                .slice(end..(end + CONTEXT_CHARS).min(rope.len_chars()))
                .to_string(),
            position_only: false,
        };
        let (signature, prefix_len) = anchor.signature();
        let first = r.start - prefix_len;
        anchor.position_only =
            source.find(&signature) != Some(first) || second_match(source, first, &signature);
        Ok(anchor)
    }

    /// Keep the nearest eight meaningful characters on either side (including
    /// their intervening punctuation). Use exactly the same evidence when
    /// checking uniqueness on the old revision and resolving on a new one.
    fn signature(&self) -> (String, usize) {
        let prefix = self
            .prefix
            .char_indices()
            .rev()
            .filter(|(_, c)| c.is_alphanumeric())
            .take(8)
            .last()
            .map_or("", |(i, _)| &self.prefix[i..]);
        let suffix = self
            .suffix
            .char_indices()
            .filter(|(_, c)| c.is_alphanumeric())
            .take(8)
            .last()
            .map_or("", |(i, c)| &self.suffix[..i + c.len_utf8()]);
        (format!("{prefix}{}{suffix}", self.exact), prefix.len())
    }

    fn search(&self, source: &str) -> Location {
        if !self.position_only {
            let (signature, prefix_len) = self.signature();
            if signature.len() > self.exact.len()
                && let Some(first) = source.find(&signature)
            {
                if second_match(source, first, &signature) {
                    return Location::Ambiguous;
                }
                let start = first + prefix_len;
                return Location::Attached(start..start + self.exact.len());
            }
        }
        if source.contains(&self.exact) {
            Location::Ambiguous
        } else {
            Location::Orphaned
        }
    }
}

fn second_match(source: &str, first: usize, signature: &str) -> bool {
    // A second occurrence may overlap the first.
    source[first + signature.chars().next().unwrap().len_utf8()..].contains(signature)
}

impl Review {
    /// Resolve off the UI thread. Allocate contiguous source only if some
    /// anchors really need a search, once for the whole sidecar.
    pub fn locate(&self, rope: &Rope) -> Locations {
        self.locate_matching(rope, |_| true)
    }

    /// A metadata-only update need not hash or flatten the document.
    pub fn locate_matching(
        &self,
        rope: &Rope,
        mut include: impl FnMut(&Thread) -> bool,
    ) -> Locations {
        let mut revision = None;
        let mut source = None;
        self.threads
            .iter()
            .filter(|thread| include(thread))
            .map(|t| {
                let a = &t.anchor;
                let range = a.start_byte..a.end_byte;
                let location = if t.detached {
                    Location::Deleted
                } else if *revision.get_or_insert_with(|| fingerprint(rope)) == a.revision {
                    if rope
                        .get_byte_slice(range.clone())
                        .is_some_and(|s| s == a.exact.as_str())
                    {
                        Location::Attached(range)
                    } else {
                        Location::Orphaned
                    }
                } else {
                    a.search(source.get_or_insert_with(|| rope.to_string()))
                };
                (t.id, location)
            })
            .collect()
    }
}
