use note_comments::{
    Change, Comment, Delete, MessageKey, ProcessingStatus, Session, Status, Uuid, storage,
};
use std::io;
use text::Rope;

fn human() -> Comment {
    Comment::local("question".into())
}

fn agent(reply_revision: Option<u64>) -> Comment {
    Comment {
        author: "agent".into(),
        is_agent: true,
        reply_revision,
        ..Comment::local("suggestion".into())
    }
}

fn write(session: &mut Session, change: Change) -> io::Result<Option<MessageKey>> {
    let result = session
        .begin_write(change)
        .run(None, &Rope::from_str("abc"));
    session.finish_write(result).map(|(_, posted)| posted)
}

fn respond(s: &mut Session, thread: Uuid, reply: Comment) -> io::Result<MessageKey> {
    let id = s.review().active_session().unwrap().id;
    let round = Uuid::new_v4();
    write(s, Change::Submit(id, round))?;
    let posted = write(s, Change::Respond(round, vec![(thread, reply)], [1; 32]))?.unwrap();
    write(s, Change::FinishRound(round, round))?;
    Ok(posted)
}

#[test]
fn empty_session_persists_and_the_edit_guard_tracks_its_disk_baseline() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.md.comments.json");
    let mut session = Session::default();
    let id = Uuid::new_v4();
    let rope = Rope::from_str("abc");
    session.check_baseline(&path).unwrap();
    for change in [Change::Start(id), Change::Complete(id)] {
        let result = session.begin_write(change).run(Some(&path), &rope);
        assert_eq!(session.finish_write(result).unwrap(), (false, None));
        session.check_baseline(&path).unwrap();
        let (disk, _) = storage::read(&path).unwrap();
        assert_eq!(&disk, session.review().as_ref());
        assert_eq!(disk.version, 2);
        assert!(!disk.is_empty() && disk.threads.is_empty());
        assert_eq!(disk.sessions[0].id, id);
    }
    assert!(session.review().active_session().is_none());
    assert!(write(&mut session, Change::Start(id)).is_err());
    std::fs::write(&path, b"external edit").unwrap();
    assert_eq!(
        session.check_baseline(&path).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    std::fs::remove_file(&path).unwrap();
    assert!(session.check_baseline(&path).is_err());
}

#[test]
fn start_adopts_open_discussions_with_replies_but_skips_resolved_ones() {
    let mut session = Session::default();
    assert!(write(&mut session, Change::Add(0..1, agent(None))).is_err());
    let old = write(&mut session, Change::Add(0..1, human()))
        .unwrap()
        .unwrap();
    write(&mut session, Change::Reply(old.thread, human())).unwrap();
    let closed = write(&mut session, Change::Add(1..2, human()))
        .unwrap()
        .unwrap();
    write(
        &mut session,
        Change::Status(closed.thread, Status::Resolved),
    )
    .unwrap();
    let v1 = storage::encode(session.review()).unwrap();
    for field in [
        "sessions",
        "session_id",
        "request_revision",
        "is_agent",
        "change_ids",
        "reply_revision",
    ] {
        assert!(!v1.contains(&format!("\"{field}\":")));
    }
    let legacy = storage::decode(v1.as_bytes()).unwrap();
    assert_eq!(legacy.version, 1);
    let id = Uuid::new_v4();
    write(&mut session, Change::Start(id)).unwrap();
    let mut expected = legacy.threads.clone();
    expected[0].session_id = Some(id);
    expected[0].request_revision = 2;
    assert_eq!(session.review().threads, expected);
    assert_eq!(
        session.review().threads[0].processing_status(),
        ProcessingStatus::Pending
    );
    write(&mut session, Change::Start(id)).unwrap();
    assert_eq!(session.review().threads, expected);
    assert!(write(&mut session, Change::Start(Uuid::new_v4())).is_err());
    assert!(write(&mut session, Change::Reply(old.thread, agent(Some(1)))).is_err());
    assert!(write(&mut session, Change::Reply(old.thread, agent(Some(2)))).is_err());
    respond(&mut session, old.thread, agent(Some(2))).unwrap();
    write(&mut session, Change::Status(old.thread, Status::Resolved)).unwrap();
    let root = write(&mut session, Change::Add(1..2, agent(None)))
        .unwrap()
        .unwrap();
    let thread = &session.review().threads[2];
    assert_eq!(thread.session_id, Some(id));
    assert_eq!(thread.request_revision, 1);
    assert_eq!(thread.processing_status(), ProcessingStatus::Pending);
    assert!(write(&mut session, Change::Edit(root, "edit".into())).is_err());
    assert!(write(&mut session, Change::Complete(id)).is_err());
    write(&mut session, Change::Status(root.thread, Status::Resolved)).unwrap();
    assert!(write(&mut session, Change::Complete(Uuid::new_v4())).is_err());
    write(&mut session, Change::Complete(id)).unwrap();
    write(&mut session, Change::Add(0..1, human())).unwrap();
    for i in [1, 3] {
        assert_eq!(session.review().threads[i].session_id, None);
        assert_eq!(session.review().threads[i].request_revision, 0);
    }
}

#[test]
fn only_a_response_to_the_current_request_can_mark_it_processed() {
    use ProcessingStatus::*;
    let mut session = Session::default();
    let id = Uuid::new_v4();
    write(&mut session, Change::Start(id)).unwrap();
    let root = write(&mut session, Change::Add(0..1, human()))
        .unwrap()
        .unwrap();
    let t = root.thread;
    let state = |s: &Session| {
        let thread = &s.review().threads[0];
        (thread.request_revision, thread.processing_status())
    };
    assert_eq!(state(&session), (1, Pending));
    let mut response = agent(Some(1));
    response.change_ids = vec![Uuid::new_v4()];
    let key = respond(&mut session, t, response).unwrap();
    assert!(write(&mut session, Change::Edit(key, "edit".into())).is_err());
    assert!(write(&mut session, Change::Delete(Delete::Reply(key))).is_err());
    write(&mut session, Change::Edit(root, human().body)).unwrap();
    write(&mut session, Change::Status(t, Status::Open)).unwrap();
    assert_eq!(state(&session), (1, AwaitingReview));

    let follow_up = write(&mut session, Change::Reply(t, human()))
        .unwrap()
        .unwrap();
    assert_eq!(state(&session), (2, NeedsFollowUp));
    let round = Uuid::new_v4();
    write(&mut session, Change::Submit(id, round)).unwrap();
    for revision in [None, Some(1), Some(3)] {
        assert!(
            write(
                &mut session,
                Change::Respond(round, vec![(t, agent(revision))], [2; 32])
            )
            .is_err()
        );
    }
    write(
        &mut session,
        Change::Respond(round, vec![(t, agent(Some(2)))], [2; 32]),
    )
    .unwrap();
    write(&mut session, Change::FinishRound(round, round)).unwrap();
    assert_eq!(state(&session), (2, AwaitingReview));
    write(&mut session, Change::Edit(root, "new request".into())).unwrap();
    assert_eq!(state(&session), (3, NeedsFollowUp));
    write(&mut session, Change::Delete(Delete::Reply(follow_up))).unwrap();
    assert_eq!(state(&session), (4, NeedsFollowUp));
    write(&mut session, Change::Status(t, Status::Resolved)).unwrap();
    assert_eq!(state(&session), (4, Resolved));
    assert!(write(&mut session, Change::Reply(t, agent(Some(4)))).is_err());
    write(&mut session, Change::Status(t, Status::Open)).unwrap();
    assert_eq!(state(&session), (5, NeedsFollowUp));
    write(&mut session, Change::Reattach(t, 1..2)).unwrap();
    assert_eq!(state(&session), (6, NeedsFollowUp));
    write(&mut session, Change::Status(t, Status::Resolved)).unwrap();
    write(&mut session, Change::Reply(t, human())).unwrap();
    assert_eq!(state(&session), (7, NeedsFollowUp));
    let encoded = storage::encode(session.review()).unwrap();
    assert_eq!(
        &storage::decode(encoded.as_bytes()).unwrap(),
        session.review().as_ref()
    );
}

#[test]
fn completed_requests_stay_frozen_across_later_sessions_and_checkpoints() {
    let mut session = Session::default();
    let id = Uuid::new_v4();
    write(&mut session, Change::Start(id)).unwrap();
    let root = write(&mut session, Change::Add(0..1, human()))
        .unwrap()
        .unwrap();
    let t = root.thread;
    let reply = write(&mut session, Change::Reply(t, human()))
        .unwrap()
        .unwrap();
    write(&mut session, Change::Status(t, Status::Resolved)).unwrap();
    write(&mut session, Change::Complete(id)).unwrap();
    write(&mut session, Change::Start(Uuid::new_v4())).unwrap();
    let frozen = session.review().clone();
    let locations = session.locations().clone();
    for change in [
        Change::Reply(t, human()),
        Change::Edit(root, "other".into()),
        Change::Delete(Delete::Reply(reply)),
        Change::Delete(Delete::Thread(t)),
        Change::Status(t, Status::Open),
        Change::Reattach(t, 1..2),
    ] {
        assert!(write(&mut session, change).is_err());
        assert_eq!(session.review(), &frozen);
        assert_eq!(session.locations(), &locations);
    }
    let checkpoint = session.snapshot().encode(&Rope::from_str("xyz")).unwrap();
    assert_eq!(checkpoint, storage::encode(&frozen).unwrap());
}

#[test]
fn reject_inconsistent_session_and_reply_metadata() {
    let mut session = Session::default();
    let id = Uuid::new_v4();
    write(&mut session, Change::Start(id)).unwrap();
    let root = write(&mut session, Change::Add(0..1, human()))
        .unwrap()
        .unwrap();
    respond(&mut session, root.thread, agent(Some(1))).unwrap();
    let invalid = |mutate: fn(&mut note_comments::Review)| {
        let mut file = session.review().as_ref().clone();
        mutate(&mut file);
        assert!(storage::decode(&serde_json::to_vec(&file).unwrap()).is_err());
    };
    invalid(|r| r.version = 1);
    invalid(|r| r.threads[0].session_id = Some(Uuid::new_v4()));
    invalid(|r| r.threads[0].request_revision = 0);
    invalid(|r| r.threads[0].comments[1].reply_revision = Some(2));
    invalid(|r| r.threads[0].comments[0].reply_revision = Some(1));
    invalid(|r| r.threads[0].comments[1].change_ids = vec![Uuid::new_v4(); 2]);
    invalid(|r| r.threads[0].comments.push(human()));
    invalid(|r| r.sessions[0].completed_at = Some(r.sessions[0].started_at));
    invalid(|r| {
        let mut duplicate = r.sessions[0].clone();
        duplicate.id = Uuid::new_v4();
        r.sessions.push(duplicate);
    });
}

#[test]
fn freeze_the_live_selection_when_completing_before_save() {
    let mut session = Session::default();
    let id = Uuid::new_v4();
    write(&mut session, Change::Start(id)).unwrap();
    let root = write(&mut session, Change::Add(0..1, human()))
        .unwrap()
        .unwrap();
    let replacement = Rope::from_str("改写bc");
    session.set_review_location(root.thread, Some(0.."改写".len()));
    let round = Uuid::new_v4();
    for change in [
        Change::Submit(id, round),
        Change::Respond(round, vec![(root.thread, agent(Some(1)))], [1; 32]),
        Change::FinishRound(round, round),
        Change::Status(root.thread, Status::Resolved),
        Change::Complete(id),
    ] {
        let result = session.begin_write(change).run(None, &replacement);
        session.finish_write(result).unwrap();
    }
    let file = storage::decode(storage::encode(session.review()).unwrap().as_bytes()).unwrap();
    assert_eq!(file.threads[0].original_quote, "a");
    assert_eq!(file.threads[0].anchor.exact, "改写");
    assert_eq!(
        file.locate(&replacement)[&root.thread],
        note_comments::Location::Attached(0.."改写".len())
    );
}

#[test]
fn reopening_a_skipped_comment_joins_the_active_session() {
    let mut session = Session::default();
    let root = write(&mut session, Change::Add(0..1, human()))
        .unwrap()
        .unwrap();
    write(&mut session, Change::Status(root.thread, Status::Resolved)).unwrap();
    let id = Uuid::new_v4();
    write(&mut session, Change::Start(id)).unwrap();
    assert_eq!(session.review().threads[0].session_id, None);
    write(&mut session, Change::Status(root.thread, Status::Open)).unwrap();
    assert_eq!(session.review().threads[0].session_id, Some(id));
    respond(&mut session, root.thread, agent(Some(1))).unwrap();
    assert_eq!(
        session.review().threads[0].processing_status(),
        ProcessingStatus::AwaitingReview
    );
}

#[test]
fn deleting_a_session_requires_completion_and_preserves_the_active_session() {
    let mut session = Session::default();
    let first = Uuid::new_v4();
    let next = Uuid::new_v4();
    write(&mut session, Change::Start(first)).unwrap();
    let thread = write(&mut session, Change::Add(0..1, human()))
        .unwrap()
        .unwrap()
        .thread;
    assert!(write(&mut session, Change::Delete(Delete::Session(first))).is_err());
    write(&mut session, Change::Status(thread, Status::Resolved)).unwrap();
    write(&mut session, Change::Complete(first)).unwrap();
    write(&mut session, Change::Start(next)).unwrap();
    let current = write(&mut session, Change::Add(1..2, human()))
        .unwrap()
        .unwrap()
        .thread;
    write(&mut session, Change::Delete(Delete::Session(first))).unwrap();
    assert_eq!(session.review().active_session().unwrap().id, next);
    assert_eq!(session.review().threads.len(), 1);
    assert_eq!(session.review().threads[0].id, current);
    assert!(!session.locations().contains_key(&thread));
    assert!(session.locations().contains_key(&current));
    write(&mut session, Change::Status(current, Status::Resolved)).unwrap();
    write(&mut session, Change::Complete(next)).unwrap();
    write(&mut session, Change::Delete(Delete::Session(next))).unwrap();
    assert_eq!(session.review().version, 1);
    assert!(session.review().is_empty());
}

#[test]
fn submissions_freeze_revisions_and_replies_commit_as_a_batch() -> io::Result<()> {
    let mut session = Session::default();
    let id = Uuid::new_v4();
    let first = Uuid::new_v4();
    write(&mut session, Change::Start(id))?;
    assert!(write(&mut session, Change::Submit(id, first)).is_err());
    let a = write(&mut session, Change::Add(0..1, human()))?
        .unwrap()
        .thread;
    let b = write(&mut session, Change::Add(1..2, human()))?
        .unwrap()
        .thread;
    write(&mut session, Change::Submit(id, first))?;
    assert_eq!(session.review().version, 3);
    assert!(write(&mut session, Change::Submit(id, Uuid::new_v4())).is_err());
    let c = write(&mut session, Change::Add(2..3, human()))?
        .unwrap()
        .thread;
    write(&mut session, Change::Reply(b, human()))?;
    let answer = |t| {
        Change::Respond(
            first,
            vec![(a, agent(Some(1))), (t, agent(Some(1)))],
            [0; 32],
        )
    };
    for t in [b, c] {
        assert!(write(&mut session, answer(t)).is_err());
        assert_eq!(session.review().threads[0].comments.len(), 1);
    }
    assert!(write(&mut session, Change::FinishRound(first, first)).is_err());
    write(
        &mut session,
        Change::Respond(first, vec![(a, agent(Some(1)))], [0; 32]),
    )?;
    write(&mut session, Change::FinishRound(first, first))?;
    write(&mut session, Change::Status(a, Status::Resolved))?;
    let second = Uuid::new_v4();
    write(&mut session, Change::Submit(id, second))?;
    let round = session.review().processing().unwrap();
    assert_eq!(
        round
            .requests
            .iter()
            .map(|q| (q.thread_id, q.request_revision))
            .collect::<Vec<_>>(),
        [(b, 2), (c, 1)]
    );
    for thread in [b, c] {
        write(&mut session, Change::Status(thread, Status::Resolved))?;
    }
    assert!(write(&mut session, Change::Complete(id)).is_err());
    write(&mut session, Change::FinishRound(second, second))?;
    write(&mut session, Change::Complete(id))?;
    write(&mut session, Change::Delete(Delete::Session(id)))?;
    assert_eq!(session.review().version, 1);
    Ok(())
}
