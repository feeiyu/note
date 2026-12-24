//! Disposable secondary index. entries.json is authoritative. This lets ID-only
//! callers and the global budget find a path without walking unrelated buckets.
use super::*;
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, params};

pub(super) struct Catalog(Connection);

pub(super) enum Evict {
    Review(Uuid),
    Version(VersionId),
}

impl Catalog {
    pub fn open(store: &Store) -> io::Result<Self> {
        let root = store.root.canonicalize()?;
        let file = root.join("catalog.sqlite");
        regular(&file)?;
        let mut sidecars = false;
        for suffix in ["-journal", "-wal", "-shm"] {
            sidecars |= regular(&root.join(format!("catalog.sqlite{suffix}")))?;
        }
        match Self::connect(store, &file) {
            Err(e)
                if !sidecars
                    && matches!(
                        e.get_ref()
                            .and_then(|e| e.downcast_ref::<rusqlite::Error>())
                            .and_then(rusqlite::Error::sqlite_error_code),
                        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
                    ) =>
            {
                // Preserve the damaged file. Never discard an active journal or
                // replace an unknown schema, permissions failure, or I/O error.
                renamore::rename_exclusive(
                    &file,
                    root.join(format!("catalog-{}.damaged", Uuid::new_v4())),
                )?;
                Self::connect(store, &file)
            }
            result => result,
        }
    }

    fn connect(store: &Store, file: &Path) -> io::Result<Self> {
        let db = Connection::open_with_flags(
            file,
            OpenFlags::default() | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(io::Error::other)?;
        let version: u32 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(io::Error::other)?;
        match version {
            0 => db
                .execute_batch(
                    "BEGIN;
                 CREATE TABLE usage (total INTEGER NOT NULL, dirty INTEGER NOT NULL);
                 INSERT INTO usage VALUES (0, 1);
                 CREATE TABLE versions (
                    id BLOB NOT NULL, path TEXT NOT NULL, evict_at INTEGER, bytes INTEGER NOT NULL
                 );
                 CREATE INDEX by_id ON versions(id);
                 CREATE INDEX by_path ON versions(path);
                 CREATE INDEX oldest ON versions(evict_at) WHERE evict_at IS NOT NULL;
                 CREATE TRIGGER added AFTER INSERT ON versions BEGIN
                    UPDATE usage SET total = total + NEW.bytes;
                 END;
                 CREATE TRIGGER removed AFTER DELETE ON versions BEGIN
                    UPDATE usage SET total = total - OLD.bytes;
                 END;
                 PRAGMA user_version=1;
                 COMMIT;",
                )
                .map_err(io::Error::other)?,
            1 | 2 => (),
            _ => return Err(invalid()),
        }
        if version < 2 {
            db.execute_batch(
                "BEGIN;
                CREATE TABLE rounds(path TEXT NOT NULL, session BLOB NOT NULL, completed INTEGER,
                                    PRIMARY KEY(path, session));
                CREATE INDEX completed_rounds ON rounds(completed) WHERE completed IS NOT NULL;
                UPDATE usage SET dirty=1;
                PRAGMA user_version=2;
                COMMIT;",
            )
            .map_err(io::Error::other)?;
        }
        let dirty: bool = db
            .query_row("SELECT dirty FROM usage", [], |r| r.get(0))
            .map_err(io::Error::other)?;
        let catalog = Self(db);
        if dirty {
            catalog.write(|catalog| {
                catalog
                    .0
                    .execute_batch(
                        "DELETE FROM versions; DELETE FROM rounds; UPDATE usage SET total=0",
                    )
                    .map_err(io::Error::other)?;
                store.rebuild(catalog)
            })?;
        }
        Ok(catalog)
    }

    // Commit the intent before publishing any JSON. If interrupted, rollback
    // leaves dirty set and the next lock holder rebuilds from published files.
    pub fn write<T>(&self, edit: impl FnOnce(&Self) -> io::Result<T>) -> io::Result<T> {
        self.0
            .execute("UPDATE usage SET dirty=1", [])
            .map_err(io::Error::other)?;
        let tx = self.0.unchecked_transaction().map_err(io::Error::other)?;
        let result = edit(self)?;
        tx.execute("UPDATE usage SET dirty=0", [])
            .map_err(io::Error::other)?;
        tx.commit().map_err(io::Error::other)?;
        Ok(result)
    }

    pub fn add(&self, doc: &Document) -> io::Result<()> {
        let path = doc.path.to_str().ok_or_else(invalid)?;
        // The on-disk "session" column stores a baseline ID (session or round).
        let mut rounds = self
            .0
            .prepare_cached(
                "INSERT OR REPLACE INTO rounds(path,session,completed) VALUES (?1,?2,?3)",
            )
            .map_err(io::Error::other)?;
        for id in doc.entries.iter().filter_map(Entry::retention_id) {
            rounds
                .execute(params![path, id.as_bytes(), doc.completed_reviews.get(&id)])
                .map_err(io::Error::other)?;
        }
        let mut seen = HashSet::new();
        let mut insert = self
            .0
            .prepare_cached("INSERT INTO versions VALUES (?1, ?2, ?3, ?4)")
            .map_err(io::Error::other)?;
        for entry in &doc.entries {
            // One body per digest per directory, even with multiple references.
            let bytes = if seen.insert(&entry.digest) {
                entry.bytes
            } else {
                0
            };
            let bytes = bytes + entry.journal_bytes();
            let evict_at = (!entry.protected()).then_some(entry.timestamp_ms);
            insert
                .execute(params![entry.id.as_bytes(), path, evict_at, bytes])
                .map_err(io::Error::other)?;
        }
        Ok(())
    }

    pub fn replace(&self, path: &Path, docs: &[Document]) -> io::Result<()> {
        self.0
            .execute(
                "DELETE FROM versions WHERE path=?1",
                [path.to_str().ok_or_else(invalid)?],
            )
            .map_err(io::Error::other)?;
        self.0
            .execute(
                "DELETE FROM rounds WHERE path=?1",
                [path.to_str().ok_or_else(invalid)?],
            )
            .map_err(io::Error::other)?;
        for doc in docs {
            self.add(doc)?;
        }
        Ok(())
    }

    // Duplicate IDs in externally copied indexes must not alias another
    // document, or prevent rebuilding the catalog for unrelated documents.
    pub fn owner(&self, id: VersionId) -> io::Result<PathBuf> {
        self.0
            .query_row(
                "SELECT min(path) FROM versions WHERE id=?1 HAVING count(*)=1",
                [id.as_bytes()],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(io::Error::other)?
            .map(PathBuf::from)
            .ok_or_else(missing)
    }

    pub fn review_paths(&self) -> io::Result<Vec<PathBuf>> {
        self.0
            .prepare("SELECT DISTINCT path FROM rounds")
            .map_err(io::Error::other)?
            .query_map([], |r| r.get::<_, String>(0).map(PathBuf::from))
            .map_err(io::Error::other)?
            .collect::<rusqlite::Result<_>>()
            .map_err(io::Error::other)
    }

    pub fn oldest_over_budget(
        &self,
        budget: u64,
        newest: VersionId,
    ) -> io::Result<Option<(PathBuf, Evict)>> {
        let total: u64 = self
            .0
            .query_row("SELECT total FROM usage", [], |r| r.get(0))
            .map_err(io::Error::other)?;
        if total <= budget {
            return Ok(None);
        }
        if let Some(round) = self
            .0
            .query_row(
                "SELECT path,session FROM rounds WHERE completed IS NOT NULL
             ORDER BY completed LIMIT 1",
                [],
                |row| {
                    let path = PathBuf::from(row.get::<_, String>(0)?);
                    let id = Uuid::from_bytes(row.get(1)?);
                    Ok((path, Evict::Review(id)))
                },
            )
            .optional()
            .map_err(io::Error::other)?
        {
            return Ok(Some(round));
        }
        self.0
            .query_row(
                "SELECT path, id FROM versions WHERE evict_at IS NOT NULL AND id != ?1
             ORDER BY evict_at LIMIT 1",
                [newest.as_bytes()],
                |r| {
                    Ok((
                        PathBuf::from(r.get::<_, String>(0)?),
                        Evict::Version(Uuid::from_bytes(r.get(1)?)),
                    ))
                },
            )
            .optional()
            .map_err(io::Error::other)
    }

    pub fn subtree(&self, from: &Path) -> io::Result<Vec<PathBuf>> {
        // Seek to the prefix in the path index. Path::starts_with below also
        // enforces the component boundary (e.g. notes vs notes-old).
        let prefix = from.to_str().ok_or_else(invalid)?;
        let mut query = self
            .0
            .prepare("SELECT DISTINCT path FROM versions WHERE path>=?1 ORDER BY path")
            .map_err(io::Error::other)?;
        let mut paths = Vec::new();
        for row in query
            .query_map([prefix], |r| r.get::<_, String>(0))
            .map_err(io::Error::other)?
        {
            let path = row.map_err(io::Error::other)?;
            if !path.starts_with(prefix) {
                break;
            }
            let path = PathBuf::from(path);
            if path.starts_with(from) {
                paths.push(path);
            }
        }
        Ok(paths)
    }
}
