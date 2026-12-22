use note_comments::{Change, Comment, CommentSnapshot, Delete, Location, Session, Status, storage};
use std::io::ErrorKind;
use text::{EditSpan, Rope};

fn edit(
    start_byte: usize,
    old_end_byte: usize,
    new_end_byte: usize,
) -> impl Iterator<Item = EditSpan> {
    std::iter::once(EditSpan {
        start_byte,
        old_end_byte,
        new_end_byte,
    })
}

#[test]
fn undo_and_redo_restore_only_positions_including_a_post_in_flight() {
    let mut session = Session::default();
    let rope = Rope::from_str("abcdef");
    let post = session.begin_write(Change::Add(1..4, Comment::local("why?".into())));
    // Delete the entire passage before the post acquires a durable thread ID.
    session.rebase(0, edit(1, 4, 1), None, Some(0));
    let (_, posted) = session.finish_write(post.run(None, &rope)).unwrap();
    let id = posted.unwrap().thread;
    assert_eq!(session.locations()[&id], Location::Deleted);

    let after = Rope::from_str("aef");
    let reply = session.begin_write(Change::Reply(id, Comment::local("because".into())));
    let (changed, reply) = session.finish_write(reply.run(None, &after)).unwrap();
    assert!(!changed, "a reply does not invalidate the open-range index");
    let reply = reply.unwrap();
    let resolve = session.begin_write(Change::Status(id, Status::Resolved));
    assert!(session.finish_write(resolve.run(None, &after)).unwrap().0);

    session.rebase(1, edit(1, 1, 4), Some(0), None);
    assert_eq!(session.locations()[&id], Location::Attached(1..4));
    assert_eq!(session.review().threads[0].status, Status::Resolved);
    assert_eq!(reply.get(session.review()).unwrap().body, "because");
    session.rebase(2, edit(1, 4, 1), Some(1), Some(2));
    assert_eq!(session.locations()[&id], Location::Deleted);
    assert_eq!(session.review().threads[0].status, Status::Resolved);
    assert_eq!(reply.get(session.review()).unwrap().body, "because");

    let delete = session.begin_write(Change::Delete(Delete::Thread(id)));
    session.finish_write(delete.run(None, &after)).unwrap();
    let add = session.begin_write(Change::Add(1..3, Comment::local("new".into())));
    let (_, posted) = session.finish_write(add.run(None, &after)).unwrap();
    session.rebase(3, edit(1, 1, 4), Some(2), None);
    assert_eq!(session.locations().len(), 1);
    assert_eq!(
        session.locations()[&posted.unwrap().thread],
        Location::Attached(4..6)
    );
}

#[test]
fn explicit_replacement_only_overrides_the_live_binding() {
    let mut session = Session::default();
    let rope = Rope::from_str("abc");
    let add = session.begin_write(Change::Add(1..2, Comment::local("note".into())));
    let (_, posted) = session.finish_write(add.run(None, &rope)).unwrap();
    let id = posted.unwrap().thread;
    session.rebase(0, edit(1, 2, 3), None, Some(0));
    let rows = session.row_request(&Rope::from_str("aXXc"), None).project();
    session.set_review_location(id, Some(1..3));
    assert!(!rows.current(&session));
    assert_eq!(session.locations()[&id], Location::Attached(1..3));
    session.rebase(1, edit(1, 3, 2), Some(0), None);
    assert_eq!(session.locations()[&id], Location::Attached(1..2));
    session.rebase(2, edit(1, 2, 3), Some(1), Some(2));
    assert_eq!(session.locations()[&id], Location::Attached(1..3));
    session.set_review_location(id, None);
    assert_eq!(session.locations()[&id], Location::Deleted);
}

#[test]
fn recovery_and_checkpoint_use_captured_ranges_without_rewinding_live_edits() {
    let dir = tempfile::tempdir().unwrap();
    let document = dir.path().join("note.md");
    let sidecar = storage::path_for(&document);
    let mut session = Session::default();
    let rope = Rope::from_str("abcdef");
    let add = session.begin_write(Change::Add(1..4, Comment::local("note".into())));
    let (_, posted) = session.finish_write(add.run(None, &rope)).unwrap();
    let id = posted.unwrap().thread;
    session.rebase(0, edit(2, 2, 3), None, Some(0));
    let edited = Rope::from_str("abXcdef");
    let encoded = session.snapshot().encode(&edited).unwrap();
    let mut restored = Session::restore(CommentSnapshot::decode(&encoded, &edited).unwrap());
    assert_eq!(restored.locations()[&id], Location::Attached(1..5));
    let first_save = restored.snapshot();
    restored.rebase(0, edit(0, 0, 1), None, Some(0));
    let saved = first_save.save(&document, &edited).unwrap().unwrap();
    restored.accept_checkpoint(saved);
    assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), encoded);
    assert_eq!(restored.locations()[&id], Location::Attached(2..6));
    let (disk, _) = storage::read(&sidecar).unwrap();
    assert_eq!(disk.threads[0].original_quote, "bcd");
    assert_eq!(disk.threads[0].anchor.exact, "bXcd");

    let live = Rope::from_str("_abXcdef");
    let saved = restored.snapshot().save(&document, &live).unwrap().unwrap();
    restored.accept_checkpoint(saved);
    assert!(
        restored
            .snapshot()
            .save(&document, &live)
            .unwrap()
            .is_none()
    );
    assert!(
        restored
            .read_request(true)
            .read(&sidecar, &live)
            .unwrap()
            .is_none()
    );
}

#[test]
fn stale_checkpoint_and_reattach_preserve_external_reply_and_live_history() {
    let dir = tempfile::tempdir().unwrap();
    let document = dir.path().join("note.md");
    let sidecar = storage::path_for(&document);
    let mut session = Session::default();
    let rope = Rope::from_str("abXcdef");
    let add = session.begin_write(Change::Add(1..5, Comment::local("note".into())));
    let (_, posted) = session
        .finish_write(add.run(Some(&sidecar), &rope))
        .unwrap();
    let id = posted.unwrap().thread;
    session.rebase(0, edit(0, 0, 1), None, Some(0));
    let live = Rope::from_str("_abXcdef");
    let stale = session.snapshot();
    let reattach = session.begin_write(Change::Reattach(id, 6..8));
    let (mut disk, baseline) = storage::read(&sidecar).unwrap();
    disk.threads[0]
        .comments
        .push(Comment::local("external".into()));
    storage::write(&sidecar, &disk, baseline).unwrap();
    assert!(matches!(stale.save(&document, &live), Err(e) if e.kind() == ErrorKind::AlreadyExists));
    session.rebase(1, edit(0, 0, 1), None, Some(1));
    let failed = session.finish_write(reattach.run(Some(&sidecar), &live));
    assert_eq!(failed.unwrap_err().kind(), ErrorKind::AlreadyExists);
    assert_eq!(session.locations().len(), 1);
    assert_eq!(session.locations()[&id], Location::Attached(3..7));
    session.rebase(2, edit(0, 1, 0), Some(1), Some(0));
    assert_eq!(session.locations().len(), 1);
    assert_eq!(session.locations()[&id], Location::Attached(2..6));

    let refresh = session
        .read_request(true)
        .read(&sidecar, &live)
        .unwrap()
        .unwrap();
    assert!(refresh.disk_changed && !refresh.relocated());
    assert!(!session.apply_refresh(refresh));
    assert_eq!(session.review().as_ref(), &disk);
    assert_eq!(session.locations()[&id], Location::Attached(2..6));
}
