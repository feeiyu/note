//! Only the review sidecar determines whether a round is complete. Cache
//! completion times in entries.json so budget enforcement also works offline.
use super::*;
use note_comments::storage;

const COMPLETED_LIMIT: usize = 10;

impl Entry {
    pub(super) fn ordinary_source(&self) -> bool {
        matches!(
            self.source,
            Source::Save | Source::Manual | Source::BeforeRestore
        )
    }

    pub(super) fn counts_toward_file_limit(&self) -> bool {
        self.ordinary_source() && !self.references.iter().any(|key| key.starts_with("review:"))
    }
}

impl Store {
    // Release only keys owned by these rounds. A before version can be a
    // normal save, or the after version of an edit with another reference.
    pub(super) fn retire_reviews(docs: &mut [Document], retired: &HashSet<Uuid>) {
        let keys: HashSet<_> = docs
            .iter()
            .flat_map(|doc| &doc.entries)
            .filter(|e| e.round().is_some_and(|id| retired.contains(&id)))
            .map(|e| format!("review:{}", e.id))
            .collect();
        for doc in docs {
            doc.completed_reviews.retain(|id, _| !retired.contains(id));
            doc.entries.retain_mut(|entry| {
                let old_len = entry.references.len();
                entry.references.retain(|key| !keys.contains(key));
                let owner_removed = entry.round().is_some_and(|id| retired.contains(&id));
                if owner_removed {
                    entry.review = None;
                    entry.source = Source::BeforeAgentEdit;
                }
                entry.protected()
                    || entry.ordinary_source()
                    || (!owner_removed && old_len == entry.references.len())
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
            .filter_map(Entry::round)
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
        for (position, round) in review.sessions.iter().enumerate() {
            if retired.remove(&round.id)
                && let Some(at) = round.completed_at
            {
                completed.push((at, position, round.id));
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
        let mut changed = !retired.is_empty();
        for doc in &mut docs {
            let next = doc
                .entries
                .iter()
                .filter_map(Entry::round)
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
