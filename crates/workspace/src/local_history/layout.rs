//! A path hash narrows the search. Only the full path in the index identifies
//! a document. Numbered slots are never assumed to be contiguous.
use super::*;

// Workspace paths are already canonical. Do not resolve the path against
// today's filesystem: a move notification arrives after the old name is gone.
pub(super) fn identity(path: &Path) -> io::Result<PathBuf> {
    let full = std::path::absolute(path)?;
    let path: PathBuf = file_paths::windows_shell_path(&full).components().collect();
    path.to_str().ok_or_else(invalid)?;
    Ok(path)
}

fn slot(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|s| s.parse::<u64>().is_ok_and(|n| n.to_string() == s))
}

impl Store {
    pub(super) fn bucket(&self, path: &Path) -> PathBuf {
        #[cfg(test)]
        if self.force_collision {
            return self.root.join("0".repeat(64));
        }
        self.root
            .join(digest(path.to_str().expect("validated history path")))
    }

    fn index(&self, directory: PathBuf) -> io::Result<Option<Document>> {
        #[cfg(test)]
        self.index_reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let file = directory.join("entries.json");
        match regular(&file) {
            Ok(true) => (),
            Ok(false) => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return Ok(None),
            Err(e) => return Err(e),
        }
        let Ok(mut doc) = serde_json::from_slice::<Document>(&fs::read(file)?) else {
            return Ok(None);
        };
        let mut ids = HashSet::new();
        if doc.format != 1
            || doc
                .entries
                .iter()
                .any(|e| !valid_digest(&e.digest) || e.bytes > i64::MAX as u64 || !ids.insert(e.id))
        {
            return Ok(None);
        }
        let Ok(path) = identity(&doc.path) else {
            return Ok(None);
        };
        doc.path = path;
        doc.directory = directory;
        Ok(Some(doc))
    }

    fn visit_bucket(
        &self,
        bucket: &Path,
        mut visit: impl FnMut(Document) -> io::Result<()>,
    ) -> io::Result<()> {
        match bucket.symlink_metadata() {
            Ok(meta) if meta.is_dir() => (),
            Ok(_) => return Err(invalid()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
        for child in fs::read_dir(bucket)? {
            let child = child?;
            if slot(&child.file_name())
                && child.file_type()?.is_dir()
                && let Some(doc) = self.index(child.path())?
                && self.bucket(&doc.path) == bucket
            {
                visit(doc)?;
            }
        }
        Ok(())
    }

    pub(super) fn lookup(&self, path: &Path) -> io::Result<Vec<Document>> {
        let mut docs = Vec::new();
        let mut ids = HashSet::new();
        self.visit_bucket(&self.bucket(path), |doc| {
            if doc.path == path {
                // A rename onto a path with prior history may retain multiple
                // slots. They form a single timeline and share the file limit.
                if doc.entries.iter().any(|entry| !ids.insert(entry.id)) {
                    return Err(invalid());
                }
                docs.push(doc);
            }
            Ok(())
        })?;
        Ok(docs)
    }

    // Reserve only after examining *all* slots for an existing match. Both
    // create_dir and rename_exclusive reject occupied, damaged and linked slots.
    pub(super) fn allocate(&self, path: &Path, source: Option<&Path>) -> io::Result<PathBuf> {
        let bucket = self.bucket(path);
        directory(&bucket)?;
        for n in 0u64.. {
            let target = bucket.join(n.to_string());
            let result = match source {
                Some(dir) => renamore::rename_exclusive(dir, &target),
                None => fs::create_dir(&target),
            };
            match result {
                Ok(()) => return Ok(target),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    }

    // A single staging directory suffices because the channel is locked.
    // Whichever index was atomically published determines the recovery path.
    pub(super) fn relocate(&self, doc: &mut Document, target: &Path) -> io::Result<()> {
        let staging = self.root.join(".moving");
        renamore::rename_exclusive(&doc.directory, &staging)?;
        doc.directory = staging;
        doc.path = target.to_owned();
        doc.publish_index()?;
        doc.directory = self.allocate(target, Some(&doc.directory))?;
        Ok(())
    }

    // Only initialization or recovery walks the root. Import format-1 UUID
    // directories by moving them whole; neither snapshots nor IDs are rewritten.
    pub(super) fn rebuild(&self, catalog: &Catalog) -> io::Result<()> {
        #[cfg(test)]
        self.rebuilds
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut buckets = BTreeSet::new();
        let mut imports = Vec::new();
        for item in fs::read_dir(&self.root)? {
            let item = item?;
            if !item.file_type()?.is_dir() {
                continue;
            }
            let name = item.file_name();
            let Some(name) = name.to_str() else { continue };
            if valid_digest(name) {
                buckets.insert(item.path());
            } else if (name == ".moving" || Uuid::parse_str(name).is_ok())
                && let Some(doc) = self.index(item.path())?
            {
                imports.push(doc);
            }
        }
        for doc in imports {
            self.allocate(&doc.path, Some(&doc.directory))?;
            buckets.insert(self.bucket(&doc.path));
        }
        for bucket in buckets {
            self.visit_bucket(&bucket, |doc| catalog.add(&doc))?;
        }
        Ok(())
    }
}
