//! One-time, read-only import. The legacy file is left untouched for rollback.
//! Existing IDs make a partially completed import safe to resume.
use super::*;
use review::Receipt;
use rusqlite::{Connection, OpenFlags};

impl Store {
    pub(crate) fn import_reviews(&self) -> Result<(), Box<dyn std::error::Error>> {
        let marker = self.root.join(".review-imported");
        let Some(parent) = self.root.parent() else {
            return Ok(());
        };
        let legacy = parent.join("db/review-history.sqlite");
        if regular(&marker)? || !regular(&legacy)? {
            return Ok(());
        }
        let db = Connection::open_with_flags(
            legacy,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        let mut query = db.prepare(
            "SELECT path, session_id, change_id, thread_id, request_id, before_text, after_text,
                    author, request_revision, fingerprint
             FROM history LEFT JOIN edit_origin USING(id)
             WHERE path IS NOT NULL AND before_text IS NOT NULL ORDER BY id",
        )?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let path = PathBuf::from(row.get::<_, String>(0)?);
            let uuid = |col: usize| -> Result<Uuid, Box<dyn std::error::Error>> {
                Ok(Uuid::parse_str(row.get_ref(col)?.as_str()?)?)
            };
            let session = uuid(1)?;
            let id = uuid(2)?;
            let edit = if let Some(thread) = row.get::<_, Option<String>>(3)? {
                let receipt = Receipt {
                    session,
                    thread: Uuid::parse_str(&thread)?,
                    request: uuid(4)?,
                    author: row.get(7)?,
                    revision: row.get(8)?,
                    fingerprint: row.get(9)?,
                };
                Some((receipt, row.get_ref(6)?.as_str()?))
            } else if id == session {
                None
            } else {
                return Err(invalid().into());
            };
            let before = row.get_ref(5)?.as_str()?;
            self.record_review(&path, id, before, edit)?;
        }
        directory(&self.root)?;
        publish(&marker, b"1", true)?;
        Ok(())
    }
}

#[test]
fn import_resumes_without_replacing_versions_or_writing_legacy_data()
-> Result<(), Box<dyn std::error::Error>> {
    use rusqlite::params;
    let temp = tempfile::tempdir()?;
    let store = Store::at(temp.path().join("History"));
    let path = temp.path().join("review.md");
    let legacy = temp.path().join("db/review-history.sqlite");
    store.import_reviews()?;
    assert!(!legacy.exists());
    fs::create_dir(temp.path().join("db"))?;
    let session = Uuid::new_v4();
    let change = Uuid::new_v4();
    let request = Uuid::new_v4();
    let db = Connection::open(&legacy)?;
    db.execute_batch("CREATE TABLE history(id,session_id,thread_id,change_id,request_id,path,before_text,after_text);
        CREATE TABLE edit_origin(id,author,request_revision,fingerprint);")?;
    db.execute(
        "INSERT INTO history VALUES(1,?1,NULL,?1,'start',?2,'draft',NULL)",
        params![session.to_string(), path.to_str()],
    )?;
    db.execute(
        "INSERT INTO history VALUES(2,?1,?2,?3,?4,?5,'draft','edited')",
        params![
            session.to_string(),
            Uuid::new_v4().to_string(),
            change.to_string(),
            request.to_string(),
            path.to_str()
        ],
    )?;
    db.execute(
        "INSERT INTO edit_origin VALUES(2,'Codex',1,?1)",
        [[4u8; 32]],
    )?;
    drop(db);
    let bytes = fs::read(&legacy)?;
    store.record_review(&path, session, "draft", None)?;
    store.import_reviews()?;
    fs::remove_file(store.root.join(".review-imported"))?;
    store.import_reviews()?;
    assert!(
        store
            .record_review(&path, session, "replacement", None)
            .is_err()
    );
    assert_eq!(fs::read(&legacy)?, bytes);
    assert_eq!(store.list(&path)?.len(), 2);
    assert_eq!(
        store.review_lookup(&path, session, request, [4; 32])?,
        Some(change)
    );
    assert_eq!(store.read(change)?, "edited");
    assert_eq!(
        store
            .review_snapshots(&path, session, Some(change))?
            .before
            .rope,
        "draft"
    );
    Ok(())
}
