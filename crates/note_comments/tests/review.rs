use note_comments::{Comment, Location, Review, Status, storage};
use std::{fs, io::ErrorKind};
use text::{EditSpan, Rope};

fn anchored(doc: &str, quote: &str) -> (Review, note_comments::Uuid) {
    let mut review = Review::default();
    let start = doc.find(quote).unwrap();
    let id = review
        .add(
            &Rope::from_str(doc),
            start..start + quote.len(),
            Comment::local("why?".into()),
        )
        .unwrap();
    (review, id)
}

#[test]
fn anchor_revision_preserves_the_full_document_sha256_format() {
    let (review, _) = anchored("abc", "b");
    assert_eq!(
        review.threads[0].anchor.revision,
        "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn raw_unicode_ranges_survive_reopen_and_corroborated_moves() {
    let text = "# Raft\r\n\r\n客户端选择 **一致性🦀** 后继续。\r\n";
    let quote = "一致性🦀";
    let (review, id) = anchored(text, quote);
    for doc in [text.to_string(), format!("新章节。\r\n\r\n{text}")] {
        let start = doc.find(quote).unwrap();
        assert_eq!(
            review.locate(&Rope::from_str(&doc))[&id],
            Location::Attached(start..start + quote.len())
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("笔记.md");
    fs::write(&doc, text).unwrap();
    let path = storage::path_for(&doc);
    let baseline = storage::write(&path, &review, None).unwrap();
    assert_eq!(storage::read(&path).unwrap(), (review, baseline));
    assert_eq!(fs::read(&doc).unwrap(), text.as_bytes());
}

#[test]
fn sole_surviving_duplicate_is_not_the_commented_passage() {
    let (review, id) = anchored(
        "# 客户端\n超时后重试。\n\n# 服务端\n超时后重试。\n",
        "超时后重试",
    );
    assert_eq!(
        review.locate(&Rope::from_str("# 服务端\n超时后重试。\n"))[&id],
        Location::Ambiguous
    );
    assert_eq!(
        review.locate(&Rope::from_str("# 完全移除\n"))[&id],
        Location::Orphaned
    );
    let para = format!("{}foo{}", "a".repeat(70), "b".repeat(70));
    let (review, id) = anchored(&para, "foo");
    assert_eq!(
        review.locate(&Rope::from_str(&format!("{para}\n{para}")))[&id],
        Location::Ambiguous
    );
    let (duplicated, id) = anchored(&format!("{para}\n{para}"), "foo");
    assert!(duplicated.threads[0].anchor.position_only);
    assert_eq!(
        duplicated.locate(&Rope::from_str(&para))[&id],
        Location::Ambiguous
    );
}

#[test]
fn dynamic_endpoints_exclude_boundary_insertions_and_keep_surviving_text() {
    for (start_byte, old_end_byte, new_end_byte, expected, touched) in [
        (2, 2, 4, Location::Attached(4..8), false),
        (6, 6, 8, Location::Attached(2..6), false),
        (0, 2, 0, Location::Attached(0..4), false),
        (4, 4, 6, Location::Attached(2..8), true),
        (3, 5, 5, Location::Attached(2..6), true), // same byte length, different text
        (3, 5, 3, Location::Attached(2..4), true),
        (0, 4, 1, Location::Attached(1..3), true),
        (4, 8, 7, Location::Attached(2..4), true),
        (1, 7, 1, Location::Deleted, true),
        (2, 6, 9, Location::Deleted, true),
    ] {
        let mut location = Location::Attached(2..6);
        let changed = location.apply(EditSpan {
            start_byte,
            old_end_byte,
            new_end_byte,
        });
        assert_eq!(location, expected);
        assert_eq!(changed, touched);
    }
}

#[test]
fn checkpoints_and_manual_reattachment_do_not_change_history_or_resolution() {
    let (mut review, id) = anchored("A first quote.", "first");
    let rope = Rope::from_str("A second quote.");
    review.thread_mut(id).unwrap().status = Status::Resolved;
    review
        .checkpoint(&rope, &[(id, Location::Deleted)].into())
        .unwrap();
    assert_eq!(
        review.locate(&Rope::from_str("A first quote."))[&id],
        Location::Deleted
    );
    review.reattach(id, &rope, 2..8).unwrap();
    assert_eq!(review.threads[0].original_quote, "first");
    assert_eq!(review.threads[0].anchor.exact, "second");
    assert_eq!(review.threads[0].status, Status::Resolved);
}

#[test]
fn stale_missing_invalid_and_future_files_are_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.md.comments.json");
    let (review, _) = anchored("x", "x");
    let base = storage::write(&path, &review, None).unwrap();
    assert_eq!(
        storage::write(&path, &review, None).unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    for other in [
        b"{bad json".as_slice(),
        br#"{"version":2,"threads":[]}"#,
        br#"{"version":1,"threads":[],"future":true}"#,
    ] {
        fs::write(&path, other).unwrap();
        assert!(storage::read(&path).is_err());
        assert_eq!(
            storage::write(&path, &review, base).unwrap_err().kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&path).unwrap(), other);
    }
    fs::remove_file(&path).unwrap();
    assert!(storage::write(&path, &review, base).is_err());
    assert!(!path.exists());
}
