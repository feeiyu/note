//! Blocking, device-local review history. Only IDs travel in the comments
//! sidecar; neither the sidecar nor the Markdown file is a snapshot store.
use note_comments::Uuid;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use text::Snapshot;

const MAX_RECEIPTS: usize = 4096;
const MAX_BYTES: usize = 128 * 1024 * 1024;

type DbResult<T> = Result<T, Box<dyn std::error::Error>>;

fn with_db<T>(operation: impl FnOnce(&mut Connection) -> DbResult<T>) -> Result<T, String> {
    let path = crate::session::path()?.with_file_name("review-history.sqlite");
    open(&path)
        .and_then(|mut db| operation(&mut db))
        .map_err(|e| e.to_string())
}

fn open(path: &Path) -> DbResult<Connection> {
    std::fs::create_dir_all(path.parent().ok_or("missing review history directory")?)?;
    let db = Connection::open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    db.execute_batch(
        "PRAGMA secure_delete=ON;
         PRAGMA foreign_keys=ON;
         CREATE TABLE IF NOT EXISTS history (
             id INTEGER PRIMARY KEY,
             session_id TEXT NOT NULL,
             thread_id TEXT,
             change_id TEXT NOT NULL,
             request_id TEXT NOT NULL,
             bytes INTEGER NOT NULL,
             path TEXT,
             before_text TEXT,
             after_text TEXT,
             CHECK ((thread_id IS NULL) = (session_id = change_id)),
             UNIQUE (session_id, request_id),
             UNIQUE (session_id, change_id)
         );
         CREATE TABLE IF NOT EXISTS edit_origin (
             id INTEGER PRIMARY KEY REFERENCES history(id) ON DELETE CASCADE,
             author TEXT NOT NULL,
             request_revision INTEGER NOT NULL,
             fingerprint BLOB NOT NULL
         );",
    )?;
    Ok(db)
}

pub(crate) struct EditOrigin {
    pub thread: Uuid,
    pub author: String,
    pub revision: u64,
    pub fingerprint: [u8; 32],
}

pub(crate) fn lookup(
    session: Uuid,
    request: &str,
    fingerprint: [u8; 32],
) -> Result<Option<Uuid>, String> {
    with_db(|db| retry(db, session, request, fingerprint))
}

fn retry(
    db: &Connection,
    session: Uuid,
    request: &str,
    fingerprint: [u8; 32],
) -> DbResult<Option<Uuid>> {
    let Some(change) = find(db, session, request)? else {
        return Ok(None);
    };
    let same: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM history JOIN edit_origin USING(id)
          WHERE session_id=?1 AND request_id=?2 AND fingerprint=?3)",
        params![session.to_string(), request, fingerprint.as_slice()],
        |row| row.get(0),
    )?;
    if !same {
        return Err("request_id_conflict".into());
    }
    Ok(Some(change))
}

fn find(db: &Connection, session: Uuid, request: &str) -> DbResult<Option<Uuid>> {
    let id: Option<String> = db
        .query_row(
            "SELECT change_id FROM history WHERE session_id=?1 AND request_id=?2",
            params![session.to_string(), request],
            |row| row.get(0),
        )
        .optional()?;
    Ok(id.map(|id| Uuid::parse_str(&id)).transpose()?)
}

pub(crate) fn record(
    session: Uuid,
    origin: Option<EditOrigin>,
    change: Uuid,
    request: &str,
    path: &Path,
    before: &Snapshot,
    after: &Snapshot,
) -> Result<(), String> {
    with_db(|db| insert(db, session, origin, change, request, path, [before, after]))
}

fn insert(
    db: &mut Connection,
    session: Uuid,
    origin: Option<EditOrigin>,
    change: Uuid,
    request: &str,
    path: &Path,
    [before, after]: [&Snapshot; 2],
) -> DbResult<()> {
    // A baseline only needs one copy. Keep enough space for both a baseline
    // and the newest edit even when the rest of the history is full.
    let thread = origin.as_ref().map(|o| o.thread);
    let after = thread.map(|_| after);
    let bytes = before.rope.len_bytes() + after.map_or(0, |s| s.rope.len_bytes());
    if bytes > MAX_BYTES / 2 || request.len() > 1024 {
        return Err("review snapshot or request ID exceeds the local history limit".into());
    }
    let before = before.rope.to_string();
    let after = after.map(|s| s.rope.to_string());
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if let Some(existing) = find(&tx, session, request)? {
        return if existing == change {
            Ok(())
        } else {
            Err("review request ID already belongs to another change".into())
        };
    }
    tx.execute(
        "INSERT INTO history
         (session_id, thread_id, change_id, request_id, bytes, path, before_text, after_text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            session.to_string(),
            thread.map(|id| id.to_string()),
            change.to_string(),
            request,
            bytes,
            path.to_str(),
            before,
            after
        ],
    )?;
    if let Some(origin) = origin {
        tx.execute(
            "INSERT INTO edit_origin(id,author,request_revision,fingerprint) VALUES (?1,?2,?3,?4)",
            params![
                tx.last_insert_rowid(),
                origin.author,
                origin.revision,
                origin.fingerprint.as_slice()
            ],
        )?;
    }
    prune(&tx, session, MAX_RECEIPTS, MAX_BYTES)?;
    tx.commit()?;
    Ok(())
}

fn prune(db: &Connection, session: Uuid, receipts: usize, bytes: usize) -> DbResult<()> {
    // Prefer the active round's baseline, then newest first. Evicting large
    // snapshot pairs must not make a retried request look like a new edit.
    db.execute(
        "DELETE FROM history WHERE id IN (
             SELECT id FROM history
             ORDER BY (session_id=?1 AND thread_id IS NULL) DESC, id DESC
             LIMIT -1 OFFSET ?2
         )",
        params![session.to_string(), receipts],
    )?;
    db.execute(
        "WITH sizes AS (
             SELECT id, SUM(bytes) OVER (
                 ORDER BY (session_id=?1 AND thread_id IS NULL) DESC, id DESC
             ) AS total
             FROM history WHERE before_text IS NOT NULL
         )
         UPDATE history SET bytes=0, path=NULL, before_text=NULL, after_text=NULL
         WHERE id IN (SELECT id FROM sizes WHERE total > ?2)",
        params![session.to_string(), bytes],
    )?;
    Ok(())
}

pub(crate) fn changes(session: Uuid) -> Result<Value, String> {
    with_db(|db| list(db, session))
}

fn list(db: &Connection, session: Uuid) -> DbResult<Value> {
    let mut query = db.prepare(
        "SELECT thread_id, change_id, request_id, author, request_revision FROM history LEFT JOIN edit_origin USING(id)
         WHERE session_id=?1 AND thread_id IS NOT NULL ORDER BY id",
    )?;
    let edits = query.query_map([session.to_string()], |row| {
        Ok(json!({
            "thread_id": row.get::<_, String>(0)?,
            "change_id": row.get::<_, String>(1)?,
            "request_id": row.get::<_, String>(2)?,
            "author": row.get::<_, Option<String>>(3)?,
            "request_revision": row.get::<_, Option<u64>>(4)?,
        }))
    })?;
    Ok(Value::Array(edits.collect::<rusqlite::Result<_>>()?))
}

pub(super) struct Snapshots {
    pub path: Option<PathBuf>,
    /// One-based position in the round's edit history, excluding the baseline.
    pub edit_number: Option<usize>,
    pub before: Snapshot,
    /// Only a baseline comparison takes its right side from the live buffer.
    pub after: Option<Snapshot>,
}

pub(super) fn snapshots(session: Uuid, change: Option<Uuid>) -> Result<Option<Snapshots>, String> {
    with_db(|db| load(db, session, change))
}

fn load(db: &Connection, session: Uuid, change: Option<Uuid>) -> DbResult<Option<Snapshots>> {
    let snapshot = |text: &str| Snapshot {
        rope: text::Rope::from_str(text),
        revision: 0,
    };
    Ok(db
        .query_row(
            "SELECT path, before_text, after_text,
                CASE WHEN thread_id IS NOT NULL THEN (
                    SELECT count(*) FROM history AS edits
                    WHERE edits.session_id=history.session_id AND edits.thread_id IS NOT NULL
                      AND edits.id <= history.id
                ) END
             FROM history
             WHERE session_id=?1 AND change_id=?2 AND (thread_id IS NULL)=?3
             AND before_text IS NOT NULL",
            params![
                session.to_string(),
                change.unwrap_or(session).to_string(),
                change.is_none()
            ],
            |row| {
                Ok(Snapshots {
                    edit_number: row.get(3)?,
                    path: row.get::<_, Option<String>>(0)?.map(PathBuf::from),
                    before: snapshot(row.get_ref(1)?.as_str()?),
                    after: if change.is_some() {
                        Some(snapshot(row.get_ref(2)?.as_str()?))
                    } else {
                        None
                    },
                })
            },
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(thread: Uuid) -> Option<EditOrigin> {
        Some(EditOrigin {
            thread,
            author: "Codex".into(),
            revision: 1,
            fingerprint: [7; 32],
        })
    }

    fn snapshot(text: &str) -> Snapshot {
        text::Buffer::new(text::Rope::from_str(text)).snapshot()
    }

    #[test]
    fn baseline_and_exact_edit_survive_reopening_without_the_document() -> DbResult<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("db/history.sqlite");
        let path = dir.path().join("文档.md");
        let mut db = open(&file)?;
        let session = Uuid::new_v4();
        let thread = Uuid::new_v4();
        let change = Uuid::new_v4();
        let start = snapshot("# 草稿\r\n");
        let before = snapshot("# 草稿\r\nUnsaved\0");
        let after = snapshot("# 完成\r\nUnsaved\0");
        insert(&mut db, session, None, session, "start", &path, [&start; 2])?;
        insert(
            &mut db,
            session,
            origin(thread),
            change,
            "edit",
            &path,
            [&before, &after],
        )?;
        drop(db);

        let db = open(&file)?;
        assert!(!path.exists());
        assert_eq!(find(&db, session, "start")?, Some(session));
        assert_eq!(find(&db, session, "edit")?, Some(change));
        assert_eq!(find(&db, Uuid::new_v4(), "edit")?, None);
        let baseline = load(&db, session, None)?.unwrap();
        assert_eq!(baseline.edit_number, None);
        assert_eq!(baseline.path.as_ref(), Some(&path));
        assert_eq!(baseline.before.rope, start.rope);
        assert!(baseline.after.is_none());
        let edit = load(&db, session, Some(change))?.unwrap();
        assert_eq!(edit.edit_number, Some(1));
        assert_eq!(edit.before.rope, before.rope);
        assert_eq!(edit.after.unwrap().rope, after.rope);
        assert!(load(&db, session, Some(session))?.is_none());
        assert!(load(&db, Uuid::new_v4(), Some(change))?.is_none());
        assert_eq!(
            list(&db, session)?,
            json!([{
                "thread_id": thread, "change_id": change, "request_id": "edit", "author":"Codex", "request_revision":1
            }])
        );
        Ok(())
    }

    #[test]
    fn retries_do_not_replace_snapshots_or_reassign_request_ids() -> DbResult<()> {
        let dir = tempfile::tempdir()?;
        let mut db = open(&dir.path().join("history.sqlite"))?;
        let session = Uuid::new_v4();
        let thread = Uuid::new_v4();
        let change = Uuid::new_v4();
        let mut record = |session, change, content| {
            insert(
                &mut db,
                session,
                origin(thread),
                change,
                "request",
                Path::new("a.md"),
                [&snapshot(""), &snapshot(content)],
            )
        };
        record(session, change, "first")?;
        record(session, change, "retry")?;
        assert!(record(session, Uuid::new_v4(), "conflict").is_err());
        record(Uuid::new_v4(), Uuid::new_v4(), "other session")?;
        assert_eq!(retry(&db, session, "request", [7; 32])?, Some(change));
        assert!(retry(&db, session, "request", [8; 32]).is_err());
        assert_eq!(list(&db, session)?.as_array().unwrap().len(), 1);
        assert_eq!(
            load(&db, session, Some(change))?
                .unwrap()
                .after
                .unwrap()
                .rope,
            "first"
        );
        Ok(())
    }

    #[test]
    fn pruning_keeps_current_baseline_and_bounded_receipts_for_evicted_edits() -> DbResult<()> {
        let dir = tempfile::tempdir()?;
        let mut db = open(&dir.path().join("history.sqlite"))?;
        let session = Uuid::new_v4();
        let thread = Uuid::new_v4();
        let path = Path::new("a.md");
        let text = snapshot("字");
        insert(&mut db, session, None, session, "start", path, [&text; 2])?;
        let [first, second, third] = std::array::from_fn(|_| Uuid::new_v4());
        for (change, request) in [(first, "one"), (second, "two"), (third, "three")] {
            insert(
                &mut db,
                session,
                origin(thread),
                change,
                request,
                path,
                [&text; 2],
            )?;
        }
        // One baseline and one pair fit. Receipts get a separate limit.
        assert_eq!(
            load(&db, session, Some(third))?.unwrap().edit_number,
            Some(3)
        );
        prune(&db, session, 3, 9)?;
        assert_eq!(find(&db, session, "one")?, None);
        assert_eq!(find(&db, session, "two")?, Some(second));
        assert!(load(&db, session, Some(second))?.is_none());
        assert!(load(&db, session, Some(third))?.is_some());
        assert!(load(&db, session, None)?.is_some());
        let changes = list(&db, session)?;
        assert_eq!(changes[0]["request_id"], "two");
        assert_eq!(changes[1]["request_id"], "three");
        Ok(())
    }
}
