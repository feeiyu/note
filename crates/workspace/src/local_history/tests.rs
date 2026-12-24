use super::*;

#[test]
fn saves_merge_without_changing_explicit_or_referenced_versions() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::at(root.path().into());
    let path = Path::new("note.md");
    let save = |text, time| {
        store
            .record_at(path, text, Source::Save, None, time)
            .unwrap()
            .unwrap()
    };
    let first = save("one", 0);
    assert_eq!(save("one", 5), first);
    let second = save("two", 9999);
    assert_ne!(first, second);
    assert!(store.read(first).is_err());
    let third = save("three", 19999);
    assert_eq!(store.read(second).unwrap(), "two");
    store.set_reference(third, "one".into(), true).unwrap();
    store.set_reference(third, "two".into(), true).unwrap();
    store.set_reference(third, "one".into(), false).unwrap();
    save("four", 20000);
    assert_eq!(store.read(third).unwrap(), "three");
    assert!(store.delete(third).is_err());
    let draft = store
        .record_at(path, "four", Source::Manual, None, 20001)
        .unwrap()
        .unwrap();
    let dir = store
        .lookup(&identity(path).unwrap())
        .unwrap()
        .pop()
        .unwrap()
        .directory;
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 4); // index, two, three, four
    save("five", 20002);
    assert_eq!(store.list(path).unwrap().len(), 5);
    store.delete(draft).unwrap();
    assert!(dir.join(format!("{}.txt", digest("four"))).exists());
    store.set_reference(third, "two".into(), false).unwrap();
    store.delete(third).unwrap();
    assert!(!dir.join(format!("{}.txt", digest("three"))).exists());
    assert!(
        store
            .record(path, &"a".repeat(SAVE_LIMIT + 1), Source::Save, None)
            .unwrap()
            .is_none()
    );
}

#[test]
fn per_file_and_global_limits_preserve_pins_and_count_shared_text_once() {
    let root = tempfile::tempdir().unwrap();
    let mut store = Store::at(root.path().into());
    store.per_file = 3;
    store.budget = 6;
    let a = Path::new("a.md");
    let b = Path::new("b.md");
    let record = |path, text, time, pin| {
        store
            .record_at(path, text, Source::Manual, pin, time)
            .unwrap()
            .unwrap()
    };
    let pin = record(a, "aa", 1, Some("key".into()));
    let old = record(a, "bb", 2, None);
    record(a, "cc", 3, None);
    record(a, "cc", 4, None);
    assert!(store.read(old).is_err());
    record(b, "dd", 5, None);
    assert_eq!(store.list(a).unwrap().len(), 3);
    record(b, "ee", 6, None);
    assert_eq!(store.list(a).unwrap().len(), 1);
    assert_eq!(store.list(b).unwrap().len(), 2);
    assert_eq!(store.read(pin).unwrap(), "aa");
}

#[test]
fn moves_keep_ids_and_save_as_is_independent() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::at(root.path().into());
    let a = Path::new("old/a.md");
    let b = Path::new("new/b.md");
    let id = store
        .record(a, "draft", Source::Manual, None)
        .unwrap()
        .unwrap();
    store.moved(Path::new("old"), Path::new("new")).unwrap();
    store.moved(Path::new("new/a.md"), b).unwrap();
    store.record(a, "copy", Source::Save, None).unwrap();
    let reopened = Store::at(root.path().into());
    assert_eq!(reopened.list(b).unwrap()[0].id, id);
    assert_eq!(reopened.read(id).unwrap(), "draft");
    assert_ne!(reopened.list(a).unwrap()[0].id, id);
}

#[test]
fn writers_do_not_lose_updates() {
    let root = tempfile::tempdir().unwrap();
    let path = Path::new("note.md");
    std::thread::scope(|scope| {
        for i in 0..10 {
            let store = Store::at(root.path().into());
            scope.spawn(move || {
                store
                    .record(path, &i.to_string(), Source::Manual, None)
                    .unwrap()
            });
        }
    });
    let store = Store::at(root.path().into());
    let texts: HashSet<_> = store
        .list(path)
        .unwrap()
        .iter()
        .map(|e| store.read(e.id).unwrap())
        .collect();
    assert_eq!(texts.len(), 10);
}

#[test]
fn corrupt_metadata_and_damaged_bodies_never_become_restore_input() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::at(root.path().join("History"));
    let path = root.path().join("user.md");
    fs::write(&path, "untouched").unwrap();
    let id = store
        .record(&path, "one", Source::Save, None)
        .unwrap()
        .unwrap();
    let dir = store.lookup(&path).unwrap().pop().unwrap().directory;
    let body = dir.join(format!("{}.txt", digest("one")));
    fs::write(&body, "broken").unwrap();
    assert!(store.read(id).is_err());
    assert!(store.record(&path, "one", Source::Manual, None).is_err());
    let index = dir.join("entries.json");
    let unsafe_index = fs::read_to_string(&index)
        .unwrap()
        .replace(&digest("one"), "../../user");
    fs::write(&index, &unsafe_index).unwrap();
    assert!(store.read(id).is_err());
    assert!(store.delete(id).is_err());
    assert_eq!(fs::read_to_string(index).unwrap(), unsafe_index);
    assert_eq!(fs::read_to_string(path).unwrap(), "untouched");
}

#[test]
fn restore_requires_a_matching_document_and_an_intact_backup() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::at(root.path().into());
    let a = Path::new("a.md");
    let b = Path::new("b.md");
    let id = store
        .record(a, "saved", Source::Save, None)
        .unwrap()
        .unwrap();
    assert!(store.prepare_restore(b, id, "draft").is_err());
    let dir = store
        .lookup(&identity(a).unwrap())
        .unwrap()
        .pop()
        .unwrap()
        .directory;
    fs::write(dir.join(format!("{}.txt", digest("draft"))), "damaged").unwrap();
    assert!(store.prepare_restore(a, id, "draft").is_err());
    assert_eq!(store.list(a).unwrap().len(), 1);
    assert_eq!(store.read(id).unwrap(), "saved");
    fs::write(dir.join("entries.json"), "{").unwrap();
    let other = store
        .record(b, "second", Source::Manual, None)
        .unwrap()
        .unwrap();
    assert_eq!(store.read(other).unwrap(), "second");
    assert_eq!(fs::read_to_string(dir.join("entries.json")).unwrap(), "{");
}

#[cfg(unix)]
#[test]
fn history_root_cannot_be_redirected_to_the_project() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    fs::create_dir(&project).unwrap();
    let history = root.path().join("History");
    std::os::unix::fs::symlink(&project, &history).unwrap();
    let store = Store::at(history);
    assert!(
        store
            .record(&project.join("a.md"), "one", Source::Manual, None)
            .is_err()
    );
    assert_eq!(fs::read_dir(&project).unwrap().count(), 0);
}

fn colliding_store(root: &Path) -> Store {
    let mut store = Store::at(root.to_owned());
    store.force_collision = true;
    store
}

#[test]
fn collisions_match_full_paths_past_holes_and_never_reuse_damaged_slots() {
    let root = tempfile::tempdir().unwrap();
    let store = colliding_store(root.path());
    let a = Path::new("one/same.md");
    let b = Path::new("two/same.md");
    let c = Path::new("three/same.md");
    let record = |path, text| {
        store
            .record(path, text, Source::Manual, None)
            .unwrap()
            .unwrap()
    };
    let old = record(a, "one");
    let saved = record(b, "two");
    let bucket = store.bucket(&identity(a).unwrap());
    let zero = bucket.join("0");
    let one = bucket.join("1");
    assert!(one.join("entries.json").is_file());
    assert!(store.read_for(a, saved).is_err());
    assert!(store.prepare_restore(b, old, "draft").is_err());
    fs::remove_dir_all(&zero).unwrap();
    let next = record(b, "two again");
    assert!(!zero.exists());
    assert_eq!(store.list(b).unwrap().len(), 2);
    let third = record(c, "three");
    assert!(zero.join("entries.json").is_file());
    assert_eq!(store.read(third).unwrap(), "three");
    assert!(store.read(old).is_err());
    assert_eq!(store.read(saved).unwrap(), "two");
    assert_eq!(store.read(next).unwrap(), "two again");
    let damaged = one.join("entries.json");
    fs::write(&damaged, b"{").unwrap();
    let fresh = record(b, "new history");
    assert!(bucket.join("2/entries.json").is_file());
    assert_eq!(fs::read(&damaged).unwrap(), b"{");
    assert_eq!(store.list(b).unwrap()[0].id, fresh);
    assert_eq!(store.list(c).unwrap()[0].id, third);
    assert!(store.read(saved).is_err());
}

#[test]
fn concurrent_collisions_and_rename_onto_prior_history_keep_ids_and_pins() {
    let root = tempfile::tempdir().unwrap();
    let store = colliding_store(root.path());
    let ids = std::thread::scope(|scope| {
        let writers: Vec<_> = (0..8)
            .map(|n| {
                let writer = colliding_store(root.path());
                scope.spawn(move || {
                    let path = format!("dir-{n}/note.md");
                    writer
                        .record(Path::new(&path), &path, Source::Manual, Some("pin".into()))
                        .unwrap()
                        .unwrap()
                })
            })
            .collect();
        writers
            .into_iter()
            .map(|w| w.join().unwrap())
            .collect::<Vec<_>>()
    });
    store.moved(Path::new("dir-1"), Path::new("dir-2")).unwrap();
    assert!(store.list(Path::new("dir-1/note.md")).unwrap().is_empty());
    assert_eq!(store.list(Path::new("dir-2/note.md")).unwrap().len(), 2);
    for (n, id) in ids.into_iter().enumerate() {
        assert_eq!(store.read(id).unwrap(), format!("dir-{n}/note.md"));
        assert!(store.delete(id).is_err());
    }
}

fn fixture(directory: PathBuf, path: &Path, time: i64, pinned: bool) -> VersionId {
    fs::create_dir_all(&directory).unwrap();
    let id = Uuid::new_v4();
    let hash = digest("x");
    fs::write(directory.join(format!("{hash}.txt")), "x").unwrap();
    let doc = Document {
        directory,
        format: 1,
        path: identity(path).unwrap(),
        completed_reviews: BTreeMap::new(),
        entries: vec![Entry {
            id,
            timestamp_ms: time,
            source: Source::Manual,
            review: None,
            bytes: 1,
            digest: hash,
            references: pinned.then(|| "key".into()).into_iter().collect(),
        }],
    };
    fs::write(
        doc.directory.join("entries.json"),
        serde_json::to_vec(&doc).unwrap(),
    )
    .unwrap();
    id
}

#[test]
fn uuid_migration_and_interrupted_move_rebuild_only_once() {
    use std::sync::atomic::Ordering::Relaxed;
    let root = tempfile::tempdir().unwrap();
    let a = Path::new("旧笔记.md");
    let b = Path::new("b.md");
    let legacy = root.path().join(Uuid::new_v4().to_string());
    let broken = root.path().join(Uuid::new_v4().to_string());
    let pin = fixture(legacy.clone(), a, 1, true);
    fs::create_dir(&broken).unwrap();
    fs::write(broken.join("entries.json"), b"{").unwrap();
    let store = colliding_store(root.path());
    let existing = fixture(store.bucket(&identity(b).unwrap()).join("0"), b, 2, false);
    assert_eq!(store.read(pin).unwrap(), "x");
    assert!(!legacy.exists());
    assert!(store.list(a).unwrap()[0].protected());
    assert_eq!(store.list(b).unwrap()[0].id, existing);
    assert_eq!(store.rebuilds.load(Relaxed), 1);
    let store = colliding_store(root.path());
    assert!(store.delete(pin).is_err());
    assert_eq!(store.rebuilds.load(Relaxed), 0);
    {
        let (_lock, catalog) = store.lock().unwrap();
        let mut doc = store.lookup(&identity(a).unwrap()).unwrap().pop().unwrap();
        // Simulate termination after updating the staged index but before
        // moving it to the new bucket and committing the derived catalog.
        let failed: io::Result<()> = catalog.write(|_| {
            let staging = root.path().join(".moving");
            fs::rename(&doc.directory, &staging)?;
            doc.directory = staging;
            doc.path = identity(b)?;
            doc.publish_index()?;
            Err(io::Error::other("interrupted"))
        });
        assert!(failed.is_err());
    }
    assert!(store.list(a).unwrap().is_empty());
    assert_eq!(store.list(b).unwrap().len(), 2);
    assert_eq!(store.read(pin).unwrap(), "x");
    assert!(store.delete(pin).is_err());
    assert_eq!(store.rebuilds.load(Relaxed), 1);
    assert_eq!(fs::read(broken.join("entries.json")).unwrap(), b"{");
}

#[test]
fn a_thousand_unrelated_documents_do_not_add_index_reads_to_lookup_or_save() {
    use std::sync::atomic::Ordering::Relaxed;
    let root = tempfile::tempdir().unwrap();
    let mut store = Store::at(root.path().into());
    let path = identity(Path::new("笔记/active.md")).unwrap();
    let bucket = root.path().join(digest(path.to_str().unwrap()));
    let id = fixture(bucket.join("0"), &path, 2000, false);
    for n in 0..1000 {
        let other = identity(Path::new(&format!("notes-{n}/active.md"))).unwrap();
        fixture(store.bucket(&other).join("0"), &other, n, false);
    }
    // Build the disposable catalog once, then count actual index visits on
    // fresh connections, including an eviction and a new Store instance.
    assert_eq!(store.list(&path).unwrap().len(), 1);
    assert_eq!(store.rebuilds.load(Relaxed), 1);
    store = Store::at(root.path().into());
    assert!(store.list(Path::new("absent.md")).unwrap().is_empty());
    assert_eq!(store.index_reads.swap(0, Relaxed), 0);
    assert_eq!(store.list(&path).unwrap()[0].id, id);
    assert_eq!(store.index_reads.swap(0, Relaxed), 1);
    assert_eq!(store.read(id).unwrap(), "x");
    assert_eq!(store.index_reads.swap(0, Relaxed), 1);
    store.record(&path, "y", Source::Save, None).unwrap();
    assert_eq!(store.index_reads.swap(0, Relaxed), 1);
    store.set_reference(id, "pin".into(), true).unwrap();
    assert_eq!(store.index_reads.swap(0, Relaxed), 1);
    store.budget = 1002;
    store.record(&path, "z", Source::Manual, None).unwrap();
    assert_eq!(store.index_reads.swap(0, Relaxed), 2);
    assert!(
        store
            .list(Path::new("notes-0/active.md"))
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.rebuilds.load(Relaxed), 0);
}

#[cfg(unix)]
#[test]
fn linked_hash_and_numbered_directories_cannot_redirect_history_writes() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let store = Store::at(root.path().into());
    let path = identity(Path::new("note.md")).unwrap();
    let bucket = store.bucket(&path);
    symlink(project.path(), &bucket).unwrap();
    assert!(store.record(&path, "text", Source::Manual, None).is_err());
    fs::remove_file(&bucket).unwrap();
    fs::create_dir(&bucket).unwrap();
    symlink(project.path(), bucket.join("0")).unwrap();
    store.record(&path, "safe", Source::Manual, None).unwrap();
    assert!(bucket.join("1/entries.json").is_file());
    assert_eq!(fs::read_dir(project.path()).unwrap().count(), 0);
}

#[test]
fn damaged_catalog_is_rebuilt_without_losing_references_or_trusting_ambiguous_ids() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::at(root.path().into());
    let a = identity(Path::new("one.md")).unwrap();
    let b = identity(Path::new("two.md")).unwrap();
    let id = store
        .record(&a, "only", Source::Manual, Some("keep".into()))
        .unwrap()
        .unwrap();
    let catalog = root.path().join("catalog.sqlite");
    fs::write(&catalog, b"damaged").unwrap();
    assert_eq!(store.read(id).unwrap(), "only");
    assert!(store.delete(id).is_err());

    // Even a parseable copied index with somebody else's ID must not make
    // an ID-based read or deletion select one of the two arbitrarily.
    let mut copy = store.lookup(&a).unwrap().pop().unwrap();
    copy.directory = store.allocate(&b, None).unwrap();
    copy.path = b.clone();
    copy.publish_index().unwrap();
    fs::remove_file(catalog).unwrap();
    assert!(store.read(id).is_err());
    assert!(store.delete(id).is_err());
    assert_eq!(store.read_for(&a, id).unwrap(), "only");
    assert!(store.read_for(&b, id).is_err());
    let other = store
        .record(Path::new("third.md"), "other", Source::Manual, None)
        .unwrap()
        .unwrap();
    assert_eq!(store.read(other).unwrap(), "other");
}

#[test]
fn review_versions_share_saved_text_and_survive_pruning_moves_and_reindexing() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("draft.md");
    let moved = dir.path().join("renamed.md");
    let root = dir.path().join("History");
    let mut store = Store::at(root.clone());
    let session = Uuid::new_v4();
    store.record_review(&path, session, "draft", None)?;
    let saved = store.record(&path, "saved", Source::Save, None)?.unwrap();
    let receipt = review::Receipt {
        session,
        thread: Uuid::new_v4(),
        request: Uuid::new_v4(),
        author: Some("Codex".into()),
        revision: Some(1),
        fingerprint: Some([7; 32]),
    };
    let first = Uuid::new_v4();
    store.record_review(&path, first, "saved", Some((receipt.clone(), "edited")))?;
    let entries = store.list(&path)?;
    assert_eq!(entries.len(), 3);
    assert!(entries.iter().all(Entry::protected));
    assert_eq!(
        store.delete(saved).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert!(
        store
            .record_review(
                &path,
                Uuid::new_v4(),
                "edited",
                Some((receipt.clone(), "duplicate"))
            )
            .is_err()
    );
    let second = Uuid::new_v4();
    let unsaved = "未保存\r\n\0";
    store.record_review(
        &path,
        second,
        unsaved,
        Some((
            review::Receipt {
                request: Uuid::new_v4(),
                ..receipt.clone()
            },
            "done",
        )),
    )?;
    assert_eq!(store.list(&path)?[1].source, Source::BeforeAgentEdit);
    store.budget = 1;
    store.per_file = 1;
    for text in ["more", "latest"] {
        store.record(&path, text, Source::Manual, None)?;
    }
    assert_eq!(store.list(&path)?.len(), 6);
    store.moved(&path, &moved)?;
    fs::remove_file(root.join("catalog.sqlite"))?;
    let store = Store::at(root);
    assert_eq!(store.read(session)?, "draft");
    assert_eq!(store.read(first)?, "edited");
    assert_eq!(store.read(second)?, "done");
    assert!(store.review_snapshots(&path, session, Some(first)).is_err());
    assert!(
        store
            .review_snapshots(&moved, Uuid::new_v4(), Some(first))
            .is_err()
    );
    assert!(store.review_snapshots(&moved, saved, None).is_err());
    let start = store.review_snapshots(&moved, session, None)?;
    assert_eq!(start.before.rope, "draft");
    assert!(start.after.is_none());
    let pair = store.review_snapshots(&moved, session, Some(second))?;
    assert_eq!(pair.edit_number, Some(2));
    assert_eq!(pair.before.rope, unsaved);
    assert_eq!(pair.after.unwrap().rope, "done");
    assert_eq!(
        store.review_lookup(&moved, session, receipt.request, [7; 32])?,
        Some(first)
    );
    assert_eq!(
        store
            .review_lookup(&moved, session, receipt.request, [9; 32])
            .unwrap_err()
            .to_string(),
        "request_id_conflict"
    );
    let changes = store.review_changes(&moved, session)?;
    assert_eq!(changes[0]["change_id"], first.to_string());
    assert_eq!(changes[1]["change_id"], second.to_string());
    Ok(())
}

fn receipt(session: Uuid) -> review::Receipt {
    review::Receipt {
        session,
        thread: Uuid::new_v4(),
        request: Uuid::new_v4(),
        author: Some("Agent".into()),
        revision: Some(1),
        fingerprint: Some([1; 32]),
    }
}

fn write_rounds(path: &Path, rounds: &[(Uuid, Option<i64>)]) -> io::Result<()> {
    use note_comments::{Review, ReviewSession, storage};
    let sidecar = storage::path_for(path);
    let review = Review {
        version: if rounds.is_empty() { 1 } else { 2 },
        sessions: rounds
            .iter()
            .map(|&(id, end)| ReviewSession {
                id,
                started_at: chrono::DateTime::UNIX_EPOCH,
                completed_at: end.and_then(chrono::DateTime::from_timestamp_millis),
            })
            .collect(),
        threads: vec![],
    };
    storage::write(&sidecar, &review, storage::read(&sidecar)?.1)?;
    Ok(())
}

#[test]
fn one_hundred_edits_do_not_displace_fifty_ordinary_versions() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::at(dir.path().join("History"));
    let path = dir.path().join("review.md");
    let mut manual = Vec::new();
    for i in 0..51 {
        manual.push(
            store
                .record(&path, &format!("saved-{i}"), Source::Manual, None)?
                .unwrap(),
        );
    }
    let session = Uuid::new_v4();
    store.record_review(&path, session, "0", None)?;
    for i in 0..100 {
        store.record_review(
            &path,
            Uuid::new_v4(),
            &i.to_string(),
            Some((receipt(session), &(i + 1).to_string())),
        )?;
    }
    let entries = store.list(&path)?;
    assert_eq!(entries.len(), 151);
    assert_eq!(entries.iter().filter(|e| e.protected()).count(), 101);
    assert!(store.read(manual[0]).is_err());
    assert!(
        manual[1..]
            .iter()
            .all(|id| entries.iter().any(|entry| entry.id == *id))
    );
    Ok(())
}

#[test]
fn retain_ten_completed_rounds_and_release_only_their_own_references() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::at(dir.path().join("History"));
    let path = dir.path().join("review.md");
    let mut rounds = vec![];
    let mut changes = vec![];
    let mut shared = Uuid::nil();
    for i in 0..12 {
        let session = Uuid::new_v4();
        let change = Uuid::new_v4();
        rounds.push((session, (i < 11).then_some(i)));
        changes.push(change);
        store.record_review(&path, session, "start", None)?;
        if i == 0 {
            shared = store
                .record(&path, "before", Source::Manual, Some("other".into()))?
                .unwrap();
        }
        store.record_review(&path, change, "before", Some((receipt(session), "after")))?;
    }
    write_rounds(&path, &rounds)?;
    store.refresh_review_history()?;
    assert!(store.read(rounds[0].0).is_err());
    assert!(store.read(changes[0]).is_err());
    assert_eq!(store.read(shared)?, "before");
    assert!(store.delete(shared).is_err());
    store.set_reference(shared, "other".into(), false)?;
    store.delete(shared)?;
    for i in 1..12 {
        assert_eq!(store.read(rounds[i].0)?, "start");
        assert_eq!(
            store
                .review_snapshots(&path, rounds[i].0, Some(changes[i]))?
                .before
                .rope,
            "before"
        );
    }
    let sidecar = note_comments::storage::path_for(&path);
    assert_eq!(note_comments::storage::read(&sidecar)?.0.sessions.len(), 12);
    fs::write(&sidecar, b"broken")?;
    assert!(store.sync_reviews(&path).is_err());
    assert_eq!(store.read(changes[11])?, "after");
    fs::remove_file(sidecar)?;
    store.remove_reviews_under(dir.path())?;
    assert!(store.list(&path)?.is_empty());
    Ok(())
}

#[test]
fn budget_evicts_oldest_completed_round_across_files_before_ordinary_history() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("History");
    let mut store = Store::at(root.clone());
    let a = dir.path().join("a.md");
    let b = dir.path().join("b.md");
    let saved = store.record(&a, "old", Source::Manual, None)?.unwrap();
    let newer = Uuid::new_v4();
    let older = Uuid::new_v4();
    let active = Uuid::new_v4();
    store.record_review(&a, newer, "new", None)?;
    store.record_review(&b, older, "old", None)?;
    let edit = Uuid::new_v4();
    store.record_review(&b, edit, "old", Some((receipt(older), "rev")))?;
    store.record_review(&a, active, "now", None)?;
    write_rounds(&a, &[(newer, Some(200)), (active, None)])?;
    write_rounds(&b, &[(older, Some(100))])?;
    // Simulate a catalog from before round-aware retention. The path
    // sorted first has the newer completion and must not be evicted first.
    rusqlite::Connection::open(root.join("catalog.sqlite"))
        .unwrap()
        .execute_batch("DROP TABLE rounds; PRAGMA user_version=1;")
        .unwrap();
    store.budget = 9;
    store.refresh_review_history()?;
    assert!(store.list(&b)?.is_empty());
    fs::remove_file(root.join("catalog.sqlite"))?;
    store.budget = 12;
    store.record(&a, "xxx", Source::Manual, None)?;
    assert_eq!(store.read(saved)?, "old");
    assert_eq!(store.read(newer)?, "new");
    assert_eq!(store.read(active)?, "now");
    store.budget = 1;
    store.record(&a, "yyy", Source::Manual, None)?;
    assert!(store.read(newer).is_err());
    assert_eq!(store.read(active)?, "now");
    assert_eq!(store.list(&a)?.len(), 2);
    Ok(())
}

#[test]
fn saving_an_ai_edit_keeps_one_body_after_deleting_the_round() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::at(dir.path().join("History"));
    let path = dir.path().join("draft.md");
    let round = Uuid::new_v4();
    let change = Uuid::new_v4();
    store.record_review(&path, round, "draft", None)?;
    store.record_review(
        &path,
        change,
        "edited",
        Some((receipt(round), "edited again")),
    )?;
    let saved = store
        .record(&path, "edited again", Source::Save, None)?
        .unwrap();
    assert_ne!(saved, change);
    assert_eq!(
        store.record(&path, "edited again", Source::Save, None)?,
        Some(saved)
    );
    let slot = store.lookup(&path)?.pop().unwrap().directory;
    assert_eq!(fs::read_dir(&slot)?.count(), 4); // three distinct bodies and entries.json
    write_rounds(&path, &[])?;
    store.sync_reviews(&path)?;
    assert_eq!(store.list(&path)?.len(), 1);
    assert_eq!(fs::read_dir(slot)?.count(), 2);
    assert_eq!(store.read(saved)?, "edited again");
    assert!(store.read(change).is_err());
    Ok(())
}
