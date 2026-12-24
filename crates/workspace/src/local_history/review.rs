//! Session IDs are baseline version IDs. A change ID identifies the after
//! version, whose metadata links to the exact before version and CLI receipt.
use super::*;
use serde_json::{Value, json};
use text::Snapshot;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Receipt {
    pub session: Uuid,
    pub thread: Uuid,
    pub request: Uuid,
    pub author: Option<String>,
    pub revision: Option<u64>,
    pub fingerprint: Option<[u8; 32]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Edit {
    before: VersionId,
    #[serde(flatten)]
    receipt: Receipt,
}

impl Entry {
    pub(super) fn round(&self) -> Option<Uuid> {
        match self.source {
            Source::ReviewStart => Some(self.id),
            Source::AgentEdit => Some(self.review.as_ref()?.receipt.session),
            _ => None,
        }
    }
}

pub(crate) struct Snapshots {
    pub path: Option<PathBuf>,
    pub edit_number: Option<usize>,
    pub before: Snapshot,
    pub after: Option<Snapshot>,
}

fn edits(entries: &[Entry], session: Uuid) -> impl Iterator<Item = (&Entry, &Edit)> {
    entries.iter().filter_map(move |entry| {
        let edit = entry.review.as_ref()?;
        (entry.source == Source::AgentEdit && edit.receipt.session == session)
            .then_some((entry, edit))
    })
}

impl Store {
    pub(crate) fn review_lookup(
        &self,
        path: &Path,
        session: Uuid,
        request: Uuid,
        fingerprint: [u8; 32],
    ) -> io::Result<Option<Uuid>> {
        let entries = self.list(path)?;
        let Some((entry, edit)) =
            edits(&entries, session).find(|(_, e)| e.receipt.request == request)
        else {
            return Ok(None);
        };
        if edit.receipt.fingerprint != Some(fingerprint) {
            return Err(io::Error::other("request_id_conflict"));
        }
        Ok(Some(entry.id))
    }

    pub(crate) fn review_changes(&self, path: &Path, session: Uuid) -> io::Result<Value> {
        let mut entries = self.list(path)?;
        entries.reverse();
        Ok(Value::Array(
            edits(&entries, session)
                .map(|(entry, edit)| {
                    let r = &edit.receipt;
                    json!({"thread_id":r.thread, "change_id":entry.id, "request_id":r.request,
                   "author":r.author,"request_revision":r.revision})
                })
                .collect(),
        ))
    }

    pub(crate) fn record_review(
        &self,
        path: &Path,
        id: Uuid,
        before: &str,
        edit: Option<(Receipt, &str)>,
    ) -> io::Result<()> {
        let path = identity(path)?;
        let (_lock, catalog) = self.lock()?;
        let mut docs = self.lookup(&path)?;
        match catalog.owner(id) {
            Ok(owner) => {
                // A restarted import may encounter an already published pair.
                // Only an exact match is safe to skip.
                let existing = docs
                    .iter()
                    .flat_map(|d| &d.entries)
                    .find(|entry| entry.id == id)
                    .ok_or_else(invalid)?;
                let same = match (&existing.review, &edit) {
                    (None, None) => {
                        existing.source == Source::ReviewStart && existing.digest == digest(before)
                    }
                    (Some(saved), Some((receipt, after))) => {
                        existing.source == Source::AgentEdit
                            && saved.receipt == *receipt
                            && existing.digest == digest(after)
                            && Self::body(&docs, saved.before)? == before
                    }
                    _ => false,
                };
                return if owner == path && same {
                    Ok(())
                } else {
                    Err(invalid())
                };
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        if let Some((receipt, _)) = &edit
            && docs.iter().any(|doc| {
                edits(&doc.entries, receipt.session)
                    .any(|(_, existing)| existing.receipt.request == receipt.request)
            })
        {
            return Err(io::Error::other("request_id_conflict"));
        }
        let index = self.writable_slot(&mut docs, &path)?;
        let doc = &mut docs[index];
        let now = chrono::Utc::now().timestamp_millis();
        let key = format!("review:{id}");
        let mut entry = if let Some((receipt, after)) = edit {
            // Keep the pair in a single index publication. Reuse a previous
            // version only if its body is present and byte-for-byte identical.
            let previous = doc.stage(before, Source::BeforeAgentEdit, now)?;
            if doc
                .entries
                .last()
                .is_none_or(|last| last.digest != previous.digest)
            {
                doc.entries.push(previous);
            }
            let last = doc.entries.last_mut().unwrap();
            last.references.insert(key.clone());
            let before = last.id;
            let mut entry = doc.stage(after, Source::AgentEdit, now)?;
            entry.review = Some(Edit { before, receipt });
            entry
        } else {
            doc.stage(before, Source::ReviewStart, now)?
        };
        entry.id = id;
        entry.references.insert(key);
        doc.entries.push(entry);
        self.commit_append(&catalog, &mut docs, index, &path, id)
    }

    pub(crate) fn review_snapshots(
        &self,
        path: &Path,
        session: Uuid,
        change: Option<Uuid>,
    ) -> io::Result<Snapshots> {
        let path = identity(path)?;
        let (_lock, _catalog) = self.lock()?;
        let docs = self.lookup(&path)?;
        let read = |id| -> io::Result<Snapshot> {
            Ok(Snapshot {
                rope: text::Rope::from_str(&Self::body(&docs, id)?),
                revision: 0,
            })
        };
        let (before, after, edit_number) = if let Some(id) = change {
            let mut history: Vec<_> = docs
                .iter()
                .flat_map(|doc| edits(&doc.entries, session))
                .collect();
            history.sort_by_key(|(entry, _)| entry.timestamp_ms);
            let (index, (_, edit)) = history
                .iter()
                .enumerate()
                .find(|(_, (entry, _))| entry.id == id)
                .ok_or_else(missing)?;
            (read(edit.before)?, Some(read(id)?), Some(index + 1))
        } else {
            if !docs
                .iter()
                .flat_map(|doc| &doc.entries)
                .any(|e| e.id == session && e.source == Source::ReviewStart)
            {
                return Err(missing());
            }
            (read(session)?, None, None)
        };
        Ok(Snapshots {
            path: Some(path),
            before,
            after,
            edit_number,
        })
    }
}
