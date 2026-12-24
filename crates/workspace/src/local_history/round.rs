//! A hidden submission base shares a content-addressed body with earlier
//! versions. Each edit adds only ordered replacements. Finish publishes the
//! single visible result, leaving the journal available for individual diffs.
use super::*;
use editor::AppliedReplacement as Patch;
use review::{Receipt, ReviewChange, Snapshots};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Batch {
    pub session: Uuid,
    pub number: usize,
    pub after: Option<Uuid>,
    changes: Vec<Delta>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Delta {
    pub id: Uuid,
    pub receipt: Receipt,
    pub patches: Vec<Patch>,
    pub gap: Option<Patch>,
}

fn replace(s: &mut String, p: &Patch) -> io::Result<()> {
    s.get(p.range.clone()).ok_or_else(invalid)?;
    s.replace_range(p.range.clone(), &p.text);
    Ok(())
}

// Edits outside Note review (typing, undo, paste) belong to the context of
// the next agent change, never to its diff.
fn gap(a: &str, b: &str) -> Option<Patch> {
    if a == b {
        return None;
    }
    let start = a
        .chars()
        .zip(b.chars())
        .take_while(|(l, r)| l == r)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let tail = a[start..]
        .chars()
        .rev()
        .zip(b[start..].chars().rev())
        .take_while(|(l, r)| l == r)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    Some(Patch {
        range: start..a.len() - tail,
        text: b[start..b.len() - tail].to_string(),
    })
}

impl Entry {
    // A replacement can span the whole document. Count inserted text in
    // the history budget even though patches live alongside the metadata.
    pub(super) fn journal_bytes(&self) -> u64 {
        let patches = self
            .batch
            .iter()
            .flat_map(|b| &b.changes)
            .flat_map(|d| d.gap.iter().chain(&d.patches));
        patches
            .chain(self.final_delta.iter().flatten())
            .map(|p| p.text.len() as u64)
            .sum()
    }
}

impl Batch {
    fn replay(
        &self,
        text: &mut String,
        until: Option<Uuid>,
    ) -> io::Result<Option<(usize, String)>> {
        for (i, d) in self.changes.iter().enumerate() {
            if let Some(p) = &d.gap {
                replace(text, p)?;
            }
            let old = (until == Some(d.id)).then(|| text.clone());
            for p in &d.patches {
                replace(text, p)?;
            }
            if let Some(old) = old {
                return Ok(Some((i + 1, old)));
            }
        }
        Ok(None)
    }
    pub(super) fn rows(self, round_id: Uuid) -> impl Iterator<Item = ReviewChange> {
        self.changes.into_iter().map(move |d| ReviewChange {
            round_id,
            round_number: self.number,
            thread_id: d.receipt.thread,
            change_id: d.id,
            request_id: d.receipt.request,
            author: d.receipt.author,
            request_revision: d.receipt.revision,
        })
    }
}

impl Store {
    pub(crate) fn begin_round(
        &self,
        path: &Path,
        session: Uuid,
        id: Uuid,
        number: usize,
        text: &str,
    ) -> io::Result<()> {
        self.stage_baseline(
            path,
            id,
            text,
            Some(Batch {
                session,
                number,
                after: None,
                changes: vec![],
            }),
        )
    }

    pub(crate) fn previous_edits(
        &self,
        path: &Path,
        session: Uuid,
        round: Uuid,
        request: Uuid,
        fingerprint: [u8; 32],
    ) -> io::Result<Vec<Uuid>> {
        let entries = self.all_entries(path)?;
        let mut ids = vec![];
        let mut found = false;
        for entry in entries {
            let Some(batch) = entry.batch.filter(|b| b.session == session) else {
                continue;
            };
            found |= entry.id == round;
            for d in batch
                .changes
                .iter()
                .filter(|d| d.receipt.request == request)
            {
                if entry.id != round || d.receipt.fingerprint != fingerprint {
                    return Err(io::Error::other("request_id_conflict"));
                }
                ids.push(d.id);
            }
        }
        if !found {
            return Err(missing());
        }
        Ok(ids)
    }

    pub(crate) fn append_deltas(
        &self,
        path: &Path,
        round: Uuid,
        before: &str,
        after: &str,
        mut deltas: Vec<Delta>,
    ) -> io::Result<()> {
        let path = identity(path)?;
        let (_lock, catalog) = self.lock()?;
        let mut docs = self.lookup(&path)?;
        let (index, i) = slot(&docs, round)?;
        let doc = &mut docs[index];
        let mut text = doc.read(&doc.entries[i])?;
        let batch = doc.entries[i].batch.as_mut().ok_or_else(missing)?;
        let first = deltas.first().ok_or_else(invalid)?;
        if batch.after.is_some()
            || deltas.iter().any(|d| {
                d.receipt.session != batch.session
                    || d.receipt.request != first.receipt.request
                    || d.receipt.fingerprint != first.receipt.fingerprint
            })
            || batch
                .changes
                .iter()
                .any(|d| d.receipt.request == first.receipt.request)
        {
            return Err(invalid());
        }
        batch.replay(&mut text, None)?;
        deltas[0].gap = gap(&text, before);
        for d in &deltas {
            if let Some(p) = &d.gap {
                replace(&mut text, p)?;
            }
            for p in &d.patches {
                replace(&mut text, p)?;
            }
        }
        if text != after {
            return Err(invalid());
        }
        batch.changes.extend(deltas);
        catalog.write(|catalog| {
            docs[index].publish_index()?;
            catalog.replace(&path, &docs)?;
            self.prune_global(catalog, round)
        })
    }

    pub(crate) fn finish_round(
        &self,
        path: &Path,
        session: Uuid,
        round: Uuid,
        text: &str,
    ) -> io::Result<Uuid> {
        let path = identity(path)?;
        let (_lock, catalog) = self.lock()?;
        let mut docs = self.lookup(&path)?;
        let (index, i) = slot(&docs, round)?;
        let doc = &mut docs[index];
        let base = &mut doc.entries[i];
        let batch = base
            .batch
            .as_mut()
            .filter(|b| b.session == session)
            .ok_or_else(missing)?;
        if let Some(version) = batch.after {
            return Ok(version);
        }
        if batch.changes.is_empty() || base.digest == digest(text) {
            batch.after = Some(round);
            doc.publish_index()?;
            return Ok(round);
        }
        let number = batch.number;
        let id = Uuid::new_v4();
        batch.after = Some(id);
        let mut entry = doc.stage(
            text,
            Source::RoundResult,
            chrono::Utc::now().timestamp_millis(),
        )?;
        entry.id = id;
        entry.round_number = Some(number);
        entry.references.insert(format!("review:{round}"));
        doc.entries.push(entry);
        self.commit_append(&catalog, &mut docs, index, &path, id)?;
        Ok(id)
    }

    pub(crate) fn close_review(&self, path: &Path, session: Uuid, text: &str) -> io::Result<()> {
        let path = identity(path)?;
        {
            let (_lock, catalog) = self.lock()?;
            let mut docs = self.lookup(&path)?;
            if let Ok((index, i)) = slot(&docs, session) {
                let doc = &mut docs[index];
                let base = doc.read(&doc.entries[i])?;
                doc.entries[i].final_delta = Some(gap(&base, text).into_iter().collect());
                catalog.write(|catalog| {
                    docs[index].publish_index()?;
                    catalog.replace(&path, &docs)
                })?;
            }
        }
        self.sync_reviews(&path)
    }

    pub(crate) fn review_snapshots(
        &self,
        path: &Path,
        session: Uuid,
        change: Option<Uuid>,
    ) -> io::Result<Snapshots> {
        let (_lock, _catalog) = self.lock()?;
        let docs = self.lookup(&identity(path)?)?;
        let snapshot = |s: &str| text::Snapshot {
            rope: text::Rope::from_str(s),
            revision: 0,
        };
        let Some(id) = change else {
            let (index, i) = slot(&docs, session)?;
            let doc = &docs[index];
            let entry = &doc.entries[i];
            if entry.source != Source::ReviewStart {
                return Err(missing());
            }
            let mut text = doc.read(entry)?;
            let before = snapshot(&text);
            let after = if let Some(patches) = &entry.final_delta {
                for p in patches {
                    replace(&mut text, p)?;
                }
                Some(snapshot(&text))
            } else {
                None
            };
            return Ok(Snapshots {
                before,
                after,
                edit_number: None,
                round_number: None,
            });
        };
        for doc in &docs {
            for e in &doc.entries {
                let Some(batch) = e.batch.as_ref().filter(|b| b.session == session) else {
                    continue;
                };

                let (before, after, edit_number) = if id == e.id {
                    (
                        doc.read(e)?,
                        Self::body(&docs, batch.after.ok_or_else(missing)?)?,
                        None,
                    )
                } else if batch.changes.iter().any(|d| d.id == id) {
                    let mut text = doc.read(e)?;
                    let (index, before) = batch.replay(&mut text, Some(id))?.ok_or_else(missing)?;
                    (before, text, Some(index))
                } else {
                    continue;
                };
                return Ok(Snapshots {
                    before: snapshot(&before),
                    after: Some(snapshot(&after)),
                    edit_number,
                    round_number: Some(batch.number),
                });
            }
        }
        Err(missing())
    }
}

fn slot(docs: &[Document], id: Uuid) -> io::Result<(usize, usize)> {
    for (index, doc) in docs.iter().enumerate() {
        if let Some(i) = doc.entries.iter().position(|e| e.id == id) {
            return Ok((index, i));
        }
    }
    Err(missing())
}
