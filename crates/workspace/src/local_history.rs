//! Local document snapshots. All methods are blocking and belong on an I/O
//! worker. The channel lock covers read-modify-write across Note processes.
//! Neither the document path nor any path from JSON is a write destination.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

mod catalog;
mod layout;
mod retention;
pub(crate) mod review;
pub(crate) mod round;

use catalog::Catalog;
use layout::identity;

pub type VersionId = Uuid;
pub const SAVE_LIMIT: usize = 5 * 1024 * 1024;
const MERGE_MS: i64 = 10_000;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Save,
    Manual,
    BeforeRestore,
    ReviewStart,
    #[serde(rename = "before_agent_edit")]
    RoundBase,
    #[serde(rename = "agent_edit")]
    RoundResult,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: VersionId,
    pub timestamp_ms: i64,
    pub source: Source,
    bytes: u64,
    digest: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    references: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    batch: Option<round::Batch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) round_number: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    final_delta: Option<Vec<editor::AppliedReplacement>>,
}

impl Entry {
    pub fn protected(&self) -> bool {
        !self.references.is_empty()
    }
}

#[derive(Serialize, Deserialize)]
struct Document {
    format: u32,
    path: PathBuf,
    entries: Vec<Entry>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    completed_reviews: BTreeMap<Uuid, i64>,
    #[serde(skip)]
    directory: PathBuf,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid history data")
}

fn missing() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "history version unavailable")
}

fn digest(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn directory(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    if !path.symlink_metadata()?.is_dir() {
        return Err(invalid());
    }
    Ok(())
}

fn regular(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(invalid()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn publish(path: &Path, bytes: &[u8], replace: bool) -> io::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    if replace {
        temp.persist(path)
    } else {
        temp.persist_noclobber(path)
    }
    .map_err(|e| e.error)?;
    #[cfg(unix)]
    File::open(path.parent().unwrap())?.sync_all()?;
    Ok(())
}

impl Document {
    fn stage(&self, text: &str, source: Source, now: i64) -> io::Result<Entry> {
        let hash = digest(text);
        let body = self.directory.join(format!("{hash}.txt"));
        if regular(&body)? {
            if fs::read(&body)? != text.as_bytes() {
                return Err(invalid());
            }
        } else {
            publish(&body, text.as_bytes(), false)?;
        }
        Ok(Entry {
            id: Uuid::new_v4(),
            source,
            timestamp_ms: self
                .entries
                .last()
                .map_or(now, |last| now.max(last.timestamp_ms.saturating_add(1))),
            digest: hash,
            bytes: text.len() as u64,
            references: BTreeSet::new(),
            batch: None,
            round_number: None,
            final_delta: None,
        })
    }

    fn read(&self, entry: &Entry) -> io::Result<String> {
        let path = self.directory.join(format!("{}.txt", entry.digest));
        if !regular(&path)? {
            return Err(missing());
        }
        let text = fs::read_to_string(path)?;
        if digest(&text) != entry.digest {
            return Err(invalid());
        }
        Ok(text)
    }

    // Publish the index before removing unreachable bodies. A crash between
    // these steps leaves at worst an orphan, swept on the next commit.
    fn publish_index(&self) -> io::Result<()> {
        let index = self.directory.join("entries.json");
        publish(&index, &serde_json::to_vec(self)?, true)
    }

    fn commit(&self) -> io::Result<()> {
        self.publish_index()?;
        let live: HashSet<_> = self.entries.iter().map(|e| e.digest.as_str()).collect();
        for file in fs::read_dir(&self.directory)? {
            let file = file?;
            let name = file.file_name();
            if let Some(hash) = name.to_str().and_then(|s| s.strip_suffix(".txt"))
                && valid_digest(hash)
                && !live.contains(hash)
                && file.file_type()?.is_file()
            {
                fs::remove_file(file.path())?;
            }
        }
        Ok(())
    }
}

fn valid_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

struct Pending {
    source: Source,
    reference: Option<String>,
    now: i64,
}

pub struct Store {
    root: PathBuf,
    per_file: usize,
    budget: u64,
    #[cfg(test)]
    force_collision: bool,
    #[cfg(test)]
    index_reads: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    rebuilds: std::sync::atomic::AtomicUsize,
}

impl Store {
    pub fn load() -> io::Result<Self> {
        Ok(Self::at(
            crate::session::data_directory()
                .map_err(io::Error::other)?
                .join("History"),
        ))
    }

    pub fn at(root: PathBuf) -> Self {
        Self {
            root,
            per_file: 50,
            budget: 512 * 1024 * 1024,
            #[cfg(test)]
            force_collision: false,
            #[cfg(test)]
            index_reads: Default::default(),
            #[cfg(test)]
            rebuilds: Default::default(),
        }
    }

    fn lock(&self) -> io::Result<(File, Catalog)> {
        directory(&self.root)?;
        let path = self.root.join(".lock");
        regular(&path)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        lock.lock()?;
        Ok((lock, Catalog::open(self)?))
    }

    pub fn list(&self, path: &Path) -> io::Result<Vec<Entry>> {
        Ok(self
            .all_entries(path)?
            .into_iter()
            .filter(|e| match e.source {
                Source::RoundBase => false,
                Source::RoundResult => e.round_number.is_some(),
                _ => true,
            })
            .collect())
    }
    fn all_entries(&self, path: &Path) -> io::Result<Vec<Entry>> {
        let (_lock, _catalog) = self.lock()?;
        let mut entries: Vec<_> = self
            .lookup(&identity(path)?)?
            .into_iter()
            .flat_map(|doc| doc.entries)
            .collect();
        entries.sort_by_key(|e| std::cmp::Reverse(e.timestamp_ms));
        Ok(entries)
    }

    pub fn read(&self, id: VersionId) -> io::Result<String> {
        let (_lock, catalog) = self.lock()?;
        Self::body(&self.lookup(&catalog.owner(id)?)?, id)
    }

    pub(super) fn read_for(&self, path: &Path, id: VersionId) -> io::Result<String> {
        let (_lock, _catalog) = self.lock()?;
        Self::body(&self.lookup(&identity(path)?)?, id)
    }

    fn body(docs: &[Document], id: VersionId) -> io::Result<String> {
        for doc in docs {
            if let Some(entry) = doc.entries.iter().find(|e| e.id == id) {
                return doc.read(entry);
            }
        }
        Err(missing())
    }

    /// Verify ownership and persist a recovery point under the same lock.
    pub(super) fn prepare_restore(
        &self,
        path: &Path,
        id: VersionId,
        current: &str,
    ) -> io::Result<String> {
        let path = identity(path)?;
        let (_lock, catalog) = self.lock()?;
        let docs = self.lookup(&path)?;
        let body = Self::body(&docs, id)?;
        self.append(
            &catalog,
            docs,
            &path,
            current,
            Pending {
                source: Source::BeforeRestore,
                reference: None,
                now: chrono::Utc::now().timestamp_millis(),
            },
        )?;
        Ok(body)
    }

    /// Explicit snapshots are never coalesced. Supply a reference key to
    /// protect the new version in the same transaction as its creation.
    pub fn record(
        &self,
        path: &Path,
        text: &str,
        source: Source,
        reference: Option<String>,
    ) -> io::Result<Option<VersionId>> {
        if source == Source::Save && text.len() > SAVE_LIMIT && reference.is_none() {
            return Ok(None);
        }
        self.record_at(
            path,
            text,
            source,
            reference,
            chrono::Utc::now().timestamp_millis(),
        )
    }

    // The workspace applies its automatic-save policy before queuing and
    // supplies the original timestamp, independent of queue latency.
    pub(super) fn record_at(
        &self,
        path: &Path,
        text: &str,
        source: Source,
        reference: Option<String>,
        now: i64,
    ) -> io::Result<Option<VersionId>> {
        let path = identity(path)?;
        let (_lock, catalog) = self.lock()?;
        self.append(
            &catalog,
            self.lookup(&path)?,
            &path,
            text,
            Pending {
                source,
                reference,
                now,
            },
        )
        .map(Some)
    }

    fn append(
        &self,
        catalog: &Catalog,
        mut docs: Vec<Document>,
        path: &Path,
        text: &str,
        pending: Pending,
    ) -> io::Result<VersionId> {
        let Pending {
            source,
            reference,
            now,
        } = pending;
        let index = self.writable_slot(&mut docs, path)?;
        let doc = &mut docs[index];
        let mut entry = doc.stage(text, source, now)?;
        if source == Source::Save
            && reference.is_none()
            && let Some(last) = doc.entries.last()
        {
            // A saved copy must outlive a review-only entry even when the
            // immutable body is shared with that entry.
            if last.digest == entry.digest && last.ordinary_source() {
                return Ok(last.id);
            }
            if last.source == source
                && !last.protected()
                && (0..MERGE_MS).contains(&now.saturating_sub(last.timestamp_ms))
            {
                doc.entries.pop();
            }
        }
        let id = entry.id;
        entry.references.extend(reference);
        doc.entries.push(entry);
        self.commit_append(catalog, &mut docs, index, path, id)?;
        Ok(id)
    }

    fn writable_slot(&self, docs: &mut Vec<Document>, path: &Path) -> io::Result<usize> {
        if docs.is_empty() {
            docs.push(Document {
                format: 1,
                path: path.to_owned(),
                directory: self.allocate(path, None)?,
                entries: Vec::new(),
                completed_reviews: BTreeMap::new(),
            });
        }
        let latest = docs
            .iter()
            .enumerate()
            .filter_map(|(i, doc)| doc.entries.last().map(|last| (i, last.timestamp_ms)))
            .max_by_key(|&(_, time)| time);
        Ok(latest.map_or(0, |(i, _)| i))
    }

    fn commit_append(
        &self,
        catalog: &Catalog,
        docs: &mut [Document],
        index: usize,
        path: &Path,
        id: VersionId,
    ) -> io::Result<()> {
        catalog.write(|catalog| {
            self.prune_file(docs, Some(index), id)?;
            catalog.replace(path, docs)?;
            self.prune_global(catalog, id)
        })
    }

    fn prune_file(
        &self,
        docs: &mut [Document],
        index: Option<usize>,
        newest: VersionId,
    ) -> io::Result<()> {
        let count = docs
            .iter()
            .flat_map(|doc| &doc.entries)
            .filter(|entry| entry.ordinary_source())
            .count();
        let mut order = Vec::new();
        if count > self.per_file {
            for doc in docs.iter() {
                for entry in &doc.entries {
                    if entry.ordinary_source() && !entry.protected() && entry.id != newest {
                        order.push((entry.timestamp_ms, entry.id));
                    }
                }
            }
            order.sort_unstable();
        }
        let remove: HashSet<_> = order
            .into_iter()
            .take(count.saturating_sub(self.per_file))
            .map(|(_, id)| id)
            .collect();
        // Publish the new version before reclaiming any other slot.
        for i in index
            .into_iter()
            .chain((0..docs.len()).filter(|&i| Some(i) != index))
        {
            let doc = &mut docs[i];
            let len = doc.entries.len();
            doc.entries.retain(|e| !remove.contains(&e.id));
            if index.is_none() || Some(i) == index || doc.entries.len() != len {
                doc.commit()?;
            }
        }
        Ok(())
    }

    fn prune_global(&self, catalog: &Catalog, newest: VersionId) -> io::Result<()> {
        while let Some((path, candidate)) = catalog.oldest_over_budget(self.budget, newest)? {
            let mut docs = self.lookup(&path)?;
            let id = match candidate {
                catalog::Evict::Review(retention_id) => {
                    if docs
                        .iter()
                        .any(|d| d.completed_reviews.contains_key(&retention_id))
                    {
                        Self::retire_reviews(&mut docs, &[retention_id].into());
                        self.prune_file(&mut docs, None, newest)?;
                    }
                    catalog.replace(&path, &docs)?;
                    continue;
                }
                catalog::Evict::Version(id) => id,
            };
            for doc in &mut docs {
                if let Some(i) = doc
                    .entries
                    .iter()
                    .position(|e| e.id == id && !e.protected())
                {
                    doc.entries.remove(i);
                    doc.commit()?;
                    break;
                }
            }
            // Reconcile missing or damaged slots, stale protection, and shared
            // bodies from the authoritative indexes before choosing another ID.
            catalog.replace(&path, &docs)?;
        }
        Ok(())
    }

    pub fn set_reference(&self, id: VersionId, key: String, protect: bool) -> io::Result<()> {
        self.update(id, |entries, i| {
            if protect {
                entries[i].references.insert(key);
            } else {
                entries[i].references.remove(&key);
            }
            Ok(())
        })
    }

    pub fn delete(&self, id: VersionId) -> io::Result<()> {
        self.update(id, |entries, i| {
            if entries[i].protected() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "referenced version",
                ));
            }
            entries.remove(i);
            Ok(())
        })
    }

    fn update(
        &self,
        id: VersionId,
        edit: impl FnOnce(&mut Vec<Entry>, usize) -> io::Result<()>,
    ) -> io::Result<()> {
        let (_lock, catalog) = self.lock()?;
        let path = catalog.owner(id)?;
        let mut docs = self.lookup(&path)?;
        for (index, doc) in docs.iter_mut().enumerate() {
            if let Some(i) = doc.entries.iter().position(|e| e.id == id) {
                edit(&mut doc.entries, i)?;
                return catalog.write(|catalog| {
                    docs[index].commit()?;
                    catalog.replace(&path, &docs)
                });
            }
        }
        Err(missing())
    }

    /// An in-app move follows the whole subtree, including closed files.
    /// Save As simply records at the destination, leaving the original intact.
    pub fn moved(&self, from: &Path, to: &Path) -> io::Result<()> {
        let from = identity(from)?;
        let to = identity(to)?;
        let (_lock, catalog) = self.lock()?;
        let paths = catalog.subtree(&from)?;
        if paths.is_empty() || from == to {
            return Ok(());
        }
        catalog.write(|catalog| {
            for path in paths {
                let suffix = path.strip_prefix(&from).map_err(|_| invalid())?;
                let target = if suffix.as_os_str().is_empty() {
                    to.clone()
                } else {
                    to.join(suffix)
                };
                let mut docs = self.lookup(&path)?;
                catalog.replace(&path, &[])?;
                for doc in &mut docs {
                    self.relocate(doc, &target)?;
                    catalog.add(doc)?;
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
