//! Only the review sidecar determines whether a round is complete. Cache
//! completion times in entries.json so budget enforcement also works offline.
use super::*;
use note_comments::storage;

const COMPLETED_LIMIT: usize = 10;

impl Entry {
    // Only the two baselines own retention units. A result shares its round's key.
    pub(super) fn retention_id(&self) -> Option<Uuid> {
        (self.source == Source::ReviewStart || self.batch.is_some()).then_some(self.id)
    }

    pub(super) fn ordinary_source(&self) -> bool {
        matches!(
            self.source,
            Source::Save | Source::Manual | Source::BeforeRestore
        )
    }
}

impl Store {
    pub(super) fn retire_reviews(docs: &mut [Document], retired: &HashSet<Uuid>) {
        // A session baseline lives as long as its last retained submission.
        let mut retired = retired.clone();
        let mut kept = HashSet::new();
        let mut ended = HashSet::new();
        for doc in docs.iter() {
            for entry in &doc.entries {
                if let Some(b) = &entry.batch {
                    if !retired.contains(&entry.id) {
                        kept.insert(b.session);
                    } else if doc.completed_reviews.contains_key(&entry.id) {
                        ended.insert(b.session);
                    }
                }
            }
        }
        retired.extend(ended.difference(&kept).copied());
        let keys: HashSet<_> = retired.iter().map(|id| format!("review:{id}")).collect();
        for doc in docs {
            doc.completed_reviews.retain(|id, _| !retired.contains(id));
            doc.entries.retain_mut(|entry| {
                let old_len = entry.references.len();
                entry.references.retain(|key| !keys.contains(key));
                if old_len == entry.references.len() {
                    return true;
                }
                if !entry.protected() {
                    return false;
                }
                // A separate reference may keep the body, never the retired journal.
                entry.batch = None;
                entry.final_delta = None;
                entry.round_number = None;
                entry.source = Source::Manual;
                true
            });
        }
    }

    /// Reconcile pre-policy indexes and recover a sidecar write interrupted
    /// before its history job. Avoid scanning unrelated Markdown documents.
    pub(crate) fn refresh_review_history(&self) -> io::Result<()> {
        if !self.root.exists() {
            return Ok(());
        }
        let paths = {
            let (_lock, catalog) = self.lock()?;
            catalog.review_paths()?
        };
        // Discover completions across all paths before choosing the oldest
        // round globally. Path iteration order must not affect eviction.
        let mut changed = false;
        for path in paths {
            match self.reconcile_reviews(&path, false) {
                Ok(updated) => changed |= updated,
                Err(err) => eprintln!("Could not refresh review history: {err}"),
            }
        }
        if changed {
            self.enforce_review_budget()?;
        }
        Ok(())
    }

    pub(crate) fn remove_reviews_under(&self, path: &Path) -> io::Result<()> {
        let paths = {
            let (_lock, catalog) = self.lock()?;
            let root = identity(path)?;
            catalog
                .review_paths()?
                .into_iter()
                .filter(|p| p.starts_with(&root))
                .collect::<Vec<_>>()
        };
        for path in paths {
            self.reconcile_reviews(&path, true)?;
        }
        Ok(())
    }

    pub(crate) fn sync_reviews(&self, path: &Path) -> io::Result<()> {
        if self.reconcile_reviews(path, false)? {
            self.enforce_review_budget()?;
        }
        Ok(())
    }

    fn enforce_review_budget(&self) -> io::Result<()> {
        let (_lock, catalog) = self.lock()?;
        if catalog
            .oldest_over_budget(self.budget, Uuid::nil())?
            .is_some()
        {
            catalog.write(|catalog| self.prune_global(catalog, Uuid::nil()))?;
        }
        Ok(())
    }

    // Read the current file under the history lock, never a stale UI snapshot.
    // A missing sidecar on an unavailable drive is not proof of deletion.
    fn reconcile_reviews(&self, path: &Path, removed: bool) -> io::Result<bool> {
        let path = identity(path)?;
        let (_lock, catalog) = self.lock()?;
        let mut docs = self.lookup(&path)?;
        let local: HashSet<_> = docs
            .iter()
            .flat_map(|doc| &doc.entries)
            .filter_map(Entry::retention_id)
            .collect();
        if local.is_empty() {
            return Ok(false);
        }
        let (review, baseline) = storage::read(&storage::path_for(&path))?;
        if baseline.is_none() && !removed && !path.is_file() {
            return Ok(false);
        }

        let mut retired = local;
        let mut completed = Vec::new();
        for (position, session) in review.sessions.iter().enumerate() {
            let has_base = retired.remove(&session.id);
            let mut local_round = false;
            for (i, r) in session.rounds.iter().enumerate() {
                if retired.remove(&r.id) {
                    local_round = true;
                    if let Some(end) = session.completed_at {
                        completed.push((r.finished_at.unwrap_or(end), (position, i), r.id));
                    }
                }
            }
            if !local_round
                && has_base
                && let Some(end) = session.completed_at
            {
                completed.push((end, (position, 0), session.id));
            }
        }
        completed.sort_unstable();
        let mut keep = BTreeMap::new();
        for (index, (at, _, id)) in completed.into_iter().rev().enumerate() {
            if index < COMPLETED_LIMIT {
                keep.insert(id, at.timestamp_millis());
            } else {
                retired.insert(id);
            }
        }
        for session in &review.sessions {
            if session.completed_at.is_some()
                && !session.rounds.is_empty()
                && !keep.contains_key(&session.id)
                && !session.rounds.iter().any(|r| keep.contains_key(&r.id))
                && docs
                    .iter()
                    .any(|d| d.entries.iter().any(|e| e.id == session.id))
            {
                retired.insert(session.id);
            }
        }
        let mut changed = !retired.is_empty();
        for doc in &mut docs {
            let next = doc
                .entries
                .iter()
                .filter_map(Entry::retention_id)
                .filter_map(|id| keep.get(&id).map(|time| (id, *time)))
                .collect();
            changed |= doc.completed_reviews != next;
            doc.completed_reviews = next;
        }
        if !changed {
            return Ok(false);
        }
        if !retired.is_empty() {
            Self::retire_reviews(&mut docs, &retired);
        }
        catalog.write(|catalog| {
            self.prune_file(&mut docs, None, Uuid::nil())?;
            catalog.replace(&path, &docs)
        })?;
        Ok(true)
    }
}
