//! Session baselines and the public view of per-round changes.
use super::*;
use text::Snapshot;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Receipt {
    pub session: Uuid,
    pub thread: Uuid,
    pub request: Uuid,
    pub author: String,
    pub revision: u64,
    pub fingerprint: [u8; 32],
}

#[derive(Serialize)]
pub(crate) struct ReviewChange {
    pub round_id: Uuid,
    pub round_number: usize,
    pub thread_id: Uuid,
    pub change_id: Uuid,
    pub request_id: Uuid,
    pub author: String,
    pub request_revision: u64,
}

pub(crate) struct Snapshots {
    pub round_number: Option<usize>,
    pub edit_number: Option<usize>,
    pub before: Snapshot,
    pub after: Option<Snapshot>,
}

impl Store {
    pub(crate) fn review_changes(
        &self,
        path: &Path,
        session: Uuid,
    ) -> io::Result<Vec<ReviewChange>> {
        let mut rows = Vec::new();
        for entry in self.all_entries(path)?.into_iter().rev() {
            if let Some(batch) = entry.batch.filter(|b| b.session == session) {
                rows.extend(batch.rows(entry.id));
            }
        }
        Ok(rows)
    }

    pub(crate) fn begin_session(&self, path: &Path, session: Uuid, text: &str) -> io::Result<()> {
        self.stage_baseline(path, session, text, None)
    }

    pub(super) fn stage_baseline(
        &self,
        path: &Path,
        id: Uuid,
        text: &str,
        batch: Option<round::Batch>,
    ) -> io::Result<()> {
        let path = identity(path)?;
        let (_lock, catalog) = self.lock()?;
        match catalog.owner(id) {
            Ok(_) => return Err(invalid()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let mut docs = self.lookup(&path)?;
        let index = self.writable_slot(&mut docs, &path)?;
        let doc = &mut docs[index];
        let source = if batch.is_some() {
            Source::RoundBase
        } else {
            Source::ReviewStart
        };
        let mut base = doc.stage(text, source, chrono::Utc::now().timestamp_millis())?;
        base.id = id;
        base.references.insert(format!("review:{id}"));
        base.batch = batch;
        doc.entries.push(base);
        self.commit_append(&catalog, &mut docs, index, &path, id)
    }
}
