use super::{Change, Comment, Compose, Editor, Location, Status, Uuid, storage};
use gpui::{AppContext, Context, TestAppContext};
use std::fs;

fn compose(editor: &mut Editor, target: Option<Uuid>, body: &str, cx: &mut Context<Editor>) {
    editor.begin_comment(target.map_or(Compose::New, Compose::Reply), cx);
    editor
        .comments
        .draft
        .as_ref()
        .unwrap()
        .input
        .update(cx, |input, cx| input.set(body, cx));
    editor.post_comment(cx);
}

#[test]
fn excerpt_collapses_lines_and_truncates_between_graphemes() {
    assert_eq!(super::excerpt("  一段\r\n \t 两行。 "), "一段 两行。");
    let grapheme = "👩‍💻";
    assert_eq!(super::excerpt(&grapheme.repeat(96)), grapheme.repeat(96));
    assert_eq!(
        super::excerpt(&grapheme.repeat(97)),
        format!("{}…", grapheme.repeat(96))
    );
}

#[test]
fn binding_updates_only_locate_new_or_changed_ranges() {
    use note_comments::Review;
    use std::collections::HashSet;
    let rope = text::Rope::from_str("abcdef");
    let mut old = Review::default();
    let mut add = |r| old.add(&rope, r, Comment::local("initial".into())).unwrap();
    let (kept, moved, removed) = (add(0..1), add(1..2), add(2..3));
    let mut next = old.clone();
    next.threads.swap(0, 2);
    let t = next.thread_mut(kept).unwrap();
    t.status = Status::Resolved;
    t.comments.push(Comment::local("reply".into()));
    let (positions, forgotten) = super::binding_updates(&old, &next, true, &rope);
    assert!(positions.is_empty() && forgotten.is_empty());
    // After a document reload the same review must restore all missing bindings.
    assert_eq!(
        super::binding_updates(&old, &next, false, &rope).0,
        next.locate(&rope)
    );

    next.threads.retain(|t| t.id != removed);
    next.reattach(moved, &rope, 3..5).unwrap();
    let new = next.add(&rope, 5..6, Comment::local("new".into())).unwrap();
    let (positions, forgotten) = super::binding_updates(&old, &next, true, &rope);
    assert_eq!(
        positions,
        [
            (moved, Location::Attached(3..5)),
            (new, Location::Attached(5..6))
        ]
        .into()
    );
    assert_eq!(
        forgotten.into_iter().collect::<HashSet<_>>(),
        [moved, removed].into()
    );
}

#[gpui::test]
fn bubble_tracks_projected_text_not_the_editor_edge(cx: &mut TestAppContext) {
    use gpui::{px, size};
    use note_comments::Review;
    use std::time::Duration;
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("position.md");
    let source = "# 标题\r\n\r\n先选 **候选节点**，再选 `多数票🦀`，后面还有文字。";
    fs::write(&path, source).unwrap();
    let (editor, visual) = cx.add_window_view(|_, cx| Editor::new(Some(path.clone()), cx));
    visual.simulate_resize(size(px(950.), px(550.)));
    visual.run_until_parked();
    let geometry = |editor: &Editor| {
        let row = editor.painted.iter().find(|r| r.row == 2).unwrap();
        (row.bounds, row.origin, row.layout.height())
    };
    let before = editor.read_with(visual, |e, _| geometry(e));
    let mut review = Review::default();
    let rope = text::Rope::from_str(source);
    for quote in ["候选节点", "多数票🦀"] {
        let at = source.find(quote).unwrap();
        review
            .add(&rope, at..at + quote.len(), Comment::local(quote.into()))
            .unwrap();
    }
    storage::write(&storage::path_for(&path), &review, None).unwrap();
    editor.update(visual, |e, cx| e.refresh_comments(cx));
    visual.run_until_parked();
    assert_eq!(
        editor.read_with(visual, |e, _| geometry(e)),
        before,
        "a bubble must not narrow or reflow the text"
    );

    for source_mode in [false, true] {
        if source_mode {
            editor.update(visual, |e, cx| e.toggle_mode(cx));
            visual.run_until_parked();
        }
        for (text, own, other) in [
            ("候选节点", "comment-bubble-0", "comment-bubble-1"),
            ("多数票🦀", "comment-bubble-1", "comment-bubble-0"),
        ] {
            let rect = editor.read_with(visual, |e, _| {
                let row = e.painted.iter().find(|r| r.row == 2).unwrap();
                let at = source.find(text).unwrap();
                row.selection_background(&(at..at + text.len()))[0]
            });
            visual.simulate_mouse_move(rect.center(), None, Default::default());
            visual.run_until_parked();
            let bubble = visual.debug_bounds(own).unwrap();
            assert!(
                bubble.left() > rect.right() && bubble.left() - rect.right() <= px(5.),
                "{bubble:?} not beside {rect:?}"
            );
            assert!(bubble.size.height > px(12.) && bubble.top() < rect.top());
            assert!(visual.debug_bounds(other).is_none());
            // There is an actual gap. Crossing it, even slowly, must not make
            // the click target disappear. Reentry cancels the pending timer.
            let gap = gpui::point((rect.right() + bubble.left()) * 0.5, bubble.center().y);
            visual.simulate_mouse_move(gap, None, Default::default());
            visual.run_until_parked();
            visual.executor().advance_clock(Duration::from_millis(499));
            visual.run_until_parked();
            assert_eq!(visual.debug_bounds(own), Some(bubble));
            visual.simulate_mouse_move(bubble.center(), None, Default::default());
            visual.run_until_parked();
            visual.executor().advance_clock(Duration::from_millis(600));
            visual.run_until_parked();
            assert_eq!(visual.debug_bounds(own), Some(bubble));
            let blank = gpui::point(before.0.right() - px(4.), rect.center().y);
            visual.simulate_mouse_move(blank, None, Default::default());
            visual.run_until_parked();
            visual.executor().advance_clock(Duration::from_millis(400));
            visual.run_until_parked();
            visual.simulate_mouse_move(
                blank - gpui::point(px(1.), px(0.)),
                None,
                Default::default(),
            );
            visual.run_until_parked();
            visual.executor().advance_clock(Duration::from_millis(99));
            visual.run_until_parked();
            assert_eq!(visual.debug_bounds(own), Some(bubble));
            visual.executor().advance_clock(Duration::from_millis(1));
            visual.run_until_parked();
            assert!(visual.debug_bounds(own).is_none());
            // Approaching a potential button from blank space is not a text hover.
            visual.simulate_mouse_move(bubble.center(), None, Default::default());
            visual.run_until_parked();
            assert!(visual.debug_bounds(own).is_none());
        }
    }
}

#[gpui::test]
fn bubble_at_a_soft_wrap_stays_with_the_last_selected_glyph(cx: &mut TestAppContext) {
    use gpui::{point, px, size};
    use note_comments::Review;
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wrapped.md");
    let source = format!("前文\n\n{}", "word ".repeat(100));
    fs::write(&path, &source).unwrap();
    let (editor, visual) = cx.add_window_view(|_, cx| Editor::new(Some(path.clone()), cx));
    visual.simulate_resize(size(px(720.), px(560.)));
    visual.run_until_parked();
    let (range, rects) = editor.read_with(visual, |e, _| {
        let row = e.painted.iter().find(|r| r.row == 2).unwrap();
        let line_height = px(row.layout.line_height());
        let split = row.index_at(row.origin + point(px(0.), line_height * 2.5));
        let selected = row.source_byte..split;
        let rects = row.selection_background(&selected);
        assert_eq!(rects.len(), 2);
        assert!(row.position(split).y > rects[1].top());
        (selected, rects)
    });
    let mut review = Review::default();
    review
        .add(
            &text::Rope::from_str(&source),
            range,
            Comment::local("two visual lines".into()),
        )
        .unwrap();
    storage::write(&storage::path_for(&path), &review, None).unwrap();
    editor.update(visual, |e, cx| e.refresh_comments(cx));
    visual.run_until_parked();
    visual.simulate_mouse_move(rects[0].center(), None, Default::default());
    visual.run_until_parked();
    let bubble = visual.debug_bounds("comment-bubble-0").unwrap();
    assert!(bubble.left() > rects[1].right() && bubble.bottom() > rects[1].top());
    assert!(rects.iter().all(|r| !bubble.intersects(r)));
    visual.simulate_mouse_move(rects[1].center(), None, Default::default());
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds("comment-bubble-0"), Some(bubble));
}

#[gpui::test]
fn hovering_visible_paragraphs_never_substitutes_for_an_offscreen_tail(cx: &mut TestAppContext) {
    use gpui::{px, size};
    use note_comments::Review;
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.md");
    let source = format!("开头\r\n\r\n{}最后一段🦀", "中间段落\r\n\r\n".repeat(30));
    fs::write(&path, &source).unwrap();
    let rope = text::Rope::from_str(&source);
    let bytes = 0..source.len();
    let mut review = Review::default();
    review
        .add(&rope, bytes.clone(), Comment::local("跨段引用".into()))
        .unwrap();
    storage::write(&storage::path_for(&path), &review, None).unwrap();
    let (editor, visual) = cx.add_window_view(|_, cx| Editor::new(Some(path), cx));
    visual.simulate_resize(size(px(720.), px(400.)));
    visual.run_until_parked();
    for source_mode in [false, true] {
        editor.update(visual, |e, cx| e.restore_view(0, 0, source_mode, cx));
        visual.run_until_parked();
        let first_rect =
            editor.read_with(visual, |e, _| e.painted[0].selection_background(&bytes)[0]);
        visual.simulate_mouse_move(first_rect.center(), None, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("comment-bubble-0").is_none());

        let last = rope.len_lines() - 1;
        editor.update(visual, |e, cx| {
            e.restore_scroll(
                crate::ScrollPosition {
                    row: last - 2,
                    column: 0,
                    offset: 0.,
                },
                cx,
            )
        });
        visual.run_until_parked();
        let (prev, tail) = editor.read_with(visual, |e, _| {
            let rect = |n| {
                e.painted
                    .iter()
                    .find(|p| p.row == n)
                    .unwrap()
                    .selection_background(&bytes)[0]
            };
            (rect(last - 2), rect(last))
        });
        visual.simulate_mouse_move(prev.center(), None, Default::default());
        visual.run_until_parked();
        let bubble = visual.debug_bounds("comment-bubble-0").unwrap();
        assert!(bubble.left() > tail.right() && bubble.bottom() > tail.top());
        visual.simulate_mouse_move(tail.center(), None, Default::default());
        visual.run_until_parked();
        assert_eq!(visual.debug_bounds("comment-bubble-0"), Some(bubble));
        editor.update(visual, |e, cx| {
            e.restore_scroll(
                crate::ScrollPosition {
                    row: 0,
                    column: 0,
                    offset: 0.,
                },
                cx,
            )
        });
        visual.run_until_parked();
        assert!(visual.debug_bounds("comment-bubble-0").is_none());
    }
}

#[gpui::test]
fn refreshed_comment_cannot_be_overwritten_by_an_older_inline_edit(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("discuss.md");
    fs::write(&path, "abc").unwrap();
    let editor = cx.new(|cx| Editor::new(Some(path.clone()), cx));
    cx.run_until_parked();
    editor.update(cx, |e, cx| {
        e.cursor = 3;
        compose(e, None, "first", cx);
    });
    cx.run_until_parked();
    let sidecar = storage::path_for(&path);
    let (mut other, baseline) = storage::read(&sidecar).unwrap();
    let id = other.threads[0].id;
    editor.update(cx, |e, cx| {
        e.begin_comment(
            Compose::Edit(super::MessageKey {
                thread: id,
                message: other.threads[0].comments[0].id,
            }),
            cx,
        );
        assert!(!e.has_comment_draft(cx));
        e.comments
            .draft
            .as_ref()
            .unwrap()
            .input
            .update(cx, |i, cx| i.set("my edit", cx));
        assert!(e.has_comment_draft(cx));
    });
    other.threads[0].comments[0].body = "external edit".into();
    storage::write(&sidecar, &other, baseline).unwrap();
    editor.update(cx, |e, cx| e.refresh_comments(cx));
    cx.run_until_parked();
    editor.update(cx, |e, cx| {
        assert_eq!(*e.comments.file, other);
        e.post_comment(cx);
        assert!(!e.comments.writing());
        assert_eq!(
            e.comments.draft.as_ref().unwrap().input.read(cx).text,
            "my edit"
        );
        assert!(e.comments.notice.is_some());
    });
    assert_eq!(storage::read(&sidecar).unwrap().0, other);
}

#[gpui::test]
fn save_as_copies_posted_comments_without_replacing_an_existing_review(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.md");
    let copy = dir.path().join("copy.md");
    fs::write(&source, "original").unwrap();
    let editor = cx.new(|cx| Editor::new(Some(source.clone()), cx));
    cx.run_until_parked();
    editor.update(cx, |e, cx| {
        e.anchor = 0;
        e.cursor = 2;
        compose(e, None, "posted", cx);
    });
    cx.run_until_parked();
    let sidecar = storage::path_for(&copy);
    fs::write(&sidecar, "unrelated annotations").unwrap();
    editor.update(cx, |e, cx| e.save_to(copy.clone(), cx));
    cx.run_until_parked();
    editor.read_with(cx, |e, _| assert_eq!(e.path(), Some(source.as_path())));
    assert!(!copy.exists());
    assert_eq!(
        fs::read_to_string(&sidecar).unwrap(),
        "unrelated annotations"
    );
    fs::remove_file(&sidecar).unwrap();
    editor.update(cx, |e, cx| e.save_to(copy.clone(), cx));
    cx.run_until_parked();
    editor.read_with(cx, |e, _| assert_eq!(e.path(), Some(copy.as_path())));
    assert_eq!(
        storage::read(&sidecar).unwrap().0,
        storage::read(&storage::path_for(&source)).unwrap().0
    );
}

#[gpui::test]
fn comments_follow_edits_undo_and_only_write_the_companion(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("review.md");
    let source = "# 文档\r\n\r\nA 🦀 字。\r\n";
    fs::write(&path, source).unwrap();
    let editor = cx.new(|cx| Editor::new(Some(path.clone()), cx));
    cx.run_until_parked();
    let start = source.find('🦀').unwrap();
    let end = start + "🦀 字".len();
    editor.update(cx, |e, cx| {
        assert!(e.can_write_comments());
        e.anchor = e.buffer.rope().byte_to_char(start);
        e.cursor = e.buffer.rope().byte_to_char(end);
        compose(e, None, "解释一下", cx);
    });
    cx.run_until_parked();
    let id = editor.update(cx, |e, cx| {
        let id = e.comments.file.threads[0].id;
        let expected = start..end;
        assert_eq!(
            e.comments.highlights(0..usize::MAX),
            std::slice::from_ref(&expected)
        );
        assert!(!e.is_dirty());
        e.toggle_mode(cx);
        assert_eq!(
            e.comments.highlights(0..usize::MAX),
            std::slice::from_ref(&expected)
        );
        compose(e, Some(id), "回复", cx);
        id
    });
    cx.run_until_parked();
    editor.update(cx, |e, cx| {
        e.write_comment(Change::Status(id, Status::Resolved), cx)
    });
    cx.run_until_parked();
    editor.update(cx, |e, cx| {
        assert!(e.comments.highlights(0..usize::MAX).is_empty());
        assert_eq!(e.comments.file.threads[0].comments.len(), 2);
        e.write_comment(Change::Status(id, Status::Open), cx);
    });
    cx.run_until_parked();
    assert_eq!(fs::read(&path).unwrap(), source.as_bytes());
    editor.update(cx, |e, cx| {
        let lo = e.buffer.rope().byte_to_char(start);
        let hi = e.buffer.rope().byte_to_char(end);
        e.replace(lo..hi, "", cx);
        assert_eq!(e.comments.locations[&id], Location::Deleted);
        assert!(e.history_step(false, false, cx));
        assert_eq!(e.comments.locations[&id], Location::Attached(start..end));
        assert!(e.history_step(true, false, cx));
        assert_eq!(e.comments.locations[&id], Location::Deleted);
        e.history_step(false, false, cx);
        e.replace(lo + 1..lo + 1, "新", cx);
        e.save(cx);
    });
    cx.run_until_parked();
    let reopened = cx.new(|cx| Editor::new(Some(path), cx));
    cx.run_until_parked();
    reopened.update(cx, |e, _| {
        assert_eq!(
            e.comments.locations[&id],
            Location::Attached(start..end + "新".len())
        );
        assert_eq!(e.comments.file.threads[0].original_quote, "🦀 字");
        assert_eq!(e.comments.file.threads[0].anchor.exact, "🦀新 字");
    });
}

#[gpui::test]
fn external_reload_refuses_wrong_passage_and_manual_reattach_keeps_quote(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("net.md");
    let source = "# 客户端\n请求超时。\n\n# 服务端\n请求超时。\n";
    fs::write(&path, source).unwrap();
    let editor = cx.new(|cx| Editor::new(Some(path.clone()), cx));
    cx.run_until_parked();
    let at = source.find("请求超时").unwrap();
    editor.update(cx, |e, cx| {
        e.anchor = e.buffer.rope().byte_to_char(at);
        e.cursor = e.anchor + 4;
        compose(e, None, "why?", cx);
    });
    cx.run_until_parked();
    fs::write(&path, "# 服务端\n请求超时。\n").unwrap();
    editor.update(cx, |e, cx| e.refresh_from_disk(cx));
    cx.run_until_parked();
    editor.update(cx, |e, cx| {
        let id = e.comments.file.threads[0].id;
        assert_eq!(e.comments.locations[&id], Location::Ambiguous);
        e.write_comment(Change::Reattach(id, 2.."# 服务端".len()), cx);
    });
    cx.run_until_parked();
    editor.update(cx, |e, _| {
        let thread = &e.comments.file.threads[0];
        assert_eq!(thread.original_quote, "请求超时");
        assert_eq!(thread.anchor.exact, "服务端");
        assert!(matches!(
            e.comments.locations[&thread.id],
            Location::Attached(_)
        ));
    });
}

#[gpui::test]
fn new_thread_tracks_edits_while_posting_and_does_not_swallow_save(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("draft.md");
    fs::write(&path, "one two").unwrap();
    let editor = cx.new(|cx| Editor::new(Some(path.clone()), cx));
    cx.run_until_parked();
    editor.update(cx, |e, cx| {
        e.cursor = 3;
        compose(e, None, "original", cx);
        e.replace(1..1, "新", cx);
        assert!(e.comments.writing());
        e.save(cx);
    });
    cx.run_until_parked();
    let (file, _) = storage::read(&storage::path_for(&path)).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "o新ne two");
    assert_eq!(file.threads[0].original_quote, "one");
    assert_eq!(file.threads[0].anchor.exact, "o新ne");
}

#[gpui::test]
fn external_reply_wins_over_stale_write_without_losing_local_draft(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("review.md");
    fs::write(&path, "one").unwrap();
    let editor = cx.new(|cx| Editor::new(Some(path.clone()), cx));
    cx.run_until_parked();
    editor.update(cx, |e, cx| {
        e.cursor = 3;
        compose(e, None, "initial", cx);
    });
    cx.run_until_parked();
    let sidecar = storage::path_for(&path);
    let (mut other, baseline) = storage::read(&sidecar).unwrap();
    let id = other.threads[0].id;
    other.threads[0]
        .comments
        .push(Comment::local("from agent".into()));
    storage::write(&sidecar, &other, baseline).unwrap();
    editor.update(cx, |e, cx| compose(e, Some(id), "local reply", cx));
    cx.run_until_parked();
    editor.update(cx, |e, cx| {
        assert!(e.comments.notice.is_some());
        assert_eq!(
            e.comments.draft.as_ref().unwrap().input.read(cx).text,
            "local reply"
        );
        assert_eq!(*e.comments.file, other);
        e.post_comment(cx);
    });
    cx.run_until_parked();
    let (file, _) = storage::read(&sidecar).unwrap();
    assert_eq!(
        file.threads[0]
            .comments
            .iter()
            .map(|c| c.body.as_str())
            .collect::<Vec<_>>(),
        ["initial", "from agent", "local reply"]
    );
}
