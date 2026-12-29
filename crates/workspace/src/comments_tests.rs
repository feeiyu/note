use super::Workspace;
use gpui::{Entity, EntityInputHandler, TestAppContext, VisualTestContext, point, px, size};
use note_comments::{Comment, Review, Status, storage};
use std::{fs, path::Path, time::Duration};

fn open_document<'a>(
    cx: &'a mut TestAppContext,
    path: &Path,
    width: f32,
    height: f32,
) -> (Entity<editor::Editor>, &'a mut VisualTestContext) {
    cx.update(theme::init);
    let (workspace, visual) =
        cx.add_window_view(|w, cx| Workspace::new(vec![path.to_owned()], w, cx));
    visual.simulate_resize(size(px(width), px(height)));
    visual.run_until_parked();
    let editor = workspace.read_with(visual, |w, _| w.tabs[0].editor.text().unwrap().clone());
    (editor, visual)
}

fn elapse(visual: &mut VisualTestContext, millis: u64) {
    visual
        .executor()
        .advance_clock(Duration::from_millis(millis));
    visual.run_until_parked();
}

pub(super) fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let button = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} not visible"));
    visual.simulate_click(button.center(), Default::default());
    visual.run_until_parked();
}

pub(super) fn hover(visual: &mut VisualTestContext, selector: &'static str) {
    let point = visual.debug_bounds(selector).unwrap().center();
    visual.simulate_mouse_move(point, None, Default::default());
    visual.run_until_parked();
}

/// Use the document's real IME coordinates, including reflow when the dock opens.
fn hover_text(
    visual: &mut VisualTestContext,
    editor: &Entity<editor::Editor>,
    source: &str,
    text: &str,
) {
    let offset = source[..source.find(text).unwrap()].encode_utf16().count();
    let rect = editor.update_in(visual, |e, w, cx| {
        e.bounds_for_range(offset..offset, Default::default(), w, cx)
            .unwrap()
    });
    visual.simulate_mouse_move(
        point(rect.center().x, rect.bottom() - px(3.)),
        None,
        Default::default(),
    );
    visual.run_until_parked();
}

fn submit(visual: &mut VisualTestContext) {
    visual.simulate_keystrokes("ctrl-enter");
    visual.run_until_parked();
    assert!(visual.debug_bounds("comment-composer").is_none());
}

#[gpui::test]
fn toolbar_adds_a_comment_only_to_a_single_text_selection(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.md");
    fs::write(&path, "word word").unwrap();
    let (_, visual) = open_document(cx, &path, 1000., 700.);
    let button = "format-toolbar-comments.new";

    visual.simulate_keystrokes("ctrl-m m");
    assert!(visual.debug_bounds("format-toolbar").is_some());
    assert!(visual.debug_bounds(button).is_none());
    assert!(visual.debug_bounds("comments-card").is_none());

    visual.simulate_keystrokes("escape ctrl-home ctrl-d ctrl-d ctrl-m");
    assert!(visual.debug_bounds("format-toolbar").is_some());
    assert!(visual.debug_bounds(button).is_none());

    visual.simulate_keystrokes("escape escape ctrl-home shift-right shift-right ctrl-m");
    let code = visual
        .debug_bounds("format-toolbar-editor.code_block")
        .unwrap();
    let comment = visual.debug_bounds(button).unwrap();
    assert_eq!(comment.top() - code.bottom(), px(2.));
    assert_eq!(comment.left(), code.left());
    assert_eq!(comment.size, code.size);
    assert!(comment.bottom() <= visual.debug_bounds("format-toolbar").unwrap().bottom());
    click(visual, button);
    assert!(visual.debug_bounds("format-toolbar").is_none());
    visual.simulate_input("first two letters");
    submit(visual);
    let (review, _) = storage::read(&storage::path_for(&path)).unwrap();
    assert_eq!(review.threads[0].original_quote, "wo");
    assert_eq!(review.threads[0].comments[0].body, "first two letters");
    assert_eq!(fs::read_to_string(&path).unwrap(), "word word");
}

#[gpui::test]
fn panel_can_comment_on_unsaved_edits_without_saving_markdown(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edited.md");
    fs::write(&path, "disk").unwrap();
    let (editor, visual) = open_document(cx, &path, 1000., 700.);
    visual.simulate_keystrokes("ctrl-end");
    visual.simulate_input(" 新文");
    click(visual, "toggle-comments");
    let add = visual.debug_bounds("comment-new").unwrap();
    click(visual, "comment-new");
    assert!(visual.debug_bounds("comment-input").is_none());
    assert!(visual.debug_bounds("comments-notice").is_none());
    let filter = visual.debug_bounds("comments-filter").unwrap();

    editor.update_in(visual, |e, w, cx| w.focus(&e.focus_handle(), cx));
    visual.simulate_keystrokes("shift-left shift-left");
    assert_eq!(visual.debug_bounds("comment-new").unwrap(), add);
    assert!(filter.right() <= add.left());
    assert_eq!(visual.debug_bounds("comments-filter").unwrap(), filter);
    click(visual, "comment-new");
    visual.simulate_input("on unsaved text");
    submit(visual);
    assert!(editor.read_with(visual, |e, _| e.is_dirty()));
    assert!(visual.debug_bounds("comment-card-0").is_some());
    assert!(visual.debug_bounds("comments-notice").is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), "disk");
    let (review, _) = storage::read(&storage::path_for(&path)).unwrap();
    assert_eq!(review.threads[0].original_quote, "新文");
    assert_eq!(review.threads[0].comments[0].body, "on unsaved text");

    editor.update_in(visual, |e, w, cx| w.focus(&e.focus_handle(), cx));
    visual.simulate_keystrokes("right ctrl-s");
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds("comment-new").unwrap(), add);
    let rope = text::Rope::from_str(&fs::read_to_string(&path).unwrap());
    assert_eq!(rope, "disk 新文");
    assert_eq!(
        review.locate(&rope)[&review.threads[0].id],
        note_comments::Location::Attached(5..11)
    );
}

#[gpui::test]
fn untitled_comments_survive_session_recovery_and_first_save(cx: &mut TestAppContext) {
    use crate::session::{DocumentSnapshot, Session, Snapshot, Store};
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let path = dir.path().join("first.md");
    let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
    visual.simulate_resize(size(px(1000.), px(700.)));
    visual.simulate_input("草稿🦀");
    visual.simulate_keystrokes("ctrl-home shift-right shift-right ctrl-alt-m");
    visual.simulate_input("未命名评论");
    submit(visual);
    assert!(visual.debug_bounds("comment-card-0").is_some());
    assert!(visual.debug_bounds("comments-notice").is_none());
    let editor = workspace.read_with(visual, |w, _| w.tabs[0].editor.text().unwrap().clone());
    editor.update_in(visual, |e, w, cx| w.focus(&e.focus_handle(), cx));
    visual.simulate_keystrokes("ctrl-home");
    visual.simulate_input("新");
    let state = editor.read_with(visual, |e, _| e.recovery_snapshot().unwrap());
    assert!(state.path.is_none() && state.comments.is_some());
    Store::open(database.clone())
        .unwrap()
        .save(&Snapshot {
            roots: vec![],
            active: 0,
            documents: vec![DocumentSnapshot::Text(state)],
            auxiliary: Default::default(),
        })
        .unwrap();
    visual.update(|w, _| w.remove_window());

    let (restored, visual) = cx
        .add_window_view(|w, cx| Workspace::from_session(vec![], Session::at(Ok(database)), w, cx));
    visual.simulate_resize(size(px(1000.), px(700.)));
    click(visual, "toggle-comments");
    click(visual, "comment-card-0");
    let editor = restored.read_with(visual, |w, _| w.tabs[0].editor.text().unwrap().clone());
    editor.read_with(visual, |e, _| assert_eq!(e.recovery_view(), (3, 1, false)));
    // Cancel or pick an occupied companion: neither loses the local review.
    visual.simulate_keystrokes("ctrl-s");
    visual.simulate_new_path_selection(|_| None);
    visual.run_until_parked();
    let occupied = dir.path().join("other.md");
    fs::write(&occupied, "other document").unwrap();
    fs::write(storage::path_for(&occupied), "other review").unwrap();
    visual.simulate_keystrokes("ctrl-s");
    visual.simulate_new_path_selection(|_| Some(occupied.clone()));
    visual.run_until_parked();
    assert!(editor.read_with(visual, |e, _| e.path().is_none() && e.is_dirty()));
    assert!(visual.debug_bounds("comments-notice").is_some());
    assert_eq!(fs::read_to_string(&occupied).unwrap(), "other document");
    assert_eq!(
        fs::read_to_string(storage::path_for(&occupied)).unwrap(),
        "other review"
    );

    visual.simulate_keystrokes("ctrl-s");
    visual.simulate_new_path_selection(|_| Some(path.clone()));
    visual.run_until_parked();
    assert!(
        editor.read_with(visual, |e, _| e.path() == Some(path.as_path())
            && !e.is_dirty())
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "新草稿🦀");
    assert!(visual.debug_bounds("comments-notice").is_none());
    let (review, _) = storage::read(&storage::path_for(&path)).unwrap();
    let thread = &review.threads[0];
    assert_eq!(thread.original_quote, "草稿");
    assert_eq!(thread.comments[0].body, "未命名评论");
    assert_eq!(thread.anchor.start_byte..thread.anchor.end_byte, 3..9);
}

#[gpui::test]
fn external_reply_keeps_a_bubble_until_its_original_deadline(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reply.md");
    let source = "alpha beta";
    fs::write(&path, source).unwrap();
    let rope = text::Rope::from_str(source);
    let mut review = Review::default();
    let first = review
        .add(&rope, 0..5, Comment::local("first".into()))
        .unwrap();
    review
        .add(&rope, 6..10, Comment::local("second".into()))
        .unwrap();
    let sidecar = storage::path_for(&path);
    let baseline = storage::write(&sidecar, &review, None).unwrap();
    let (editor, visual) = open_document(cx, &path, 1000., 600.);
    hover_text(visual, &editor, source, "alpha");
    let bubble = visual.debug_bounds("comment-bubble-0").unwrap();
    hover(visual, "document-surface");
    elapse(visual, 300);
    review
        .thread_mut(first)
        .unwrap()
        .comments
        .push(Comment::local("external".into()));
    let baseline = storage::write(&sidecar, &review, baseline).unwrap();
    editor.update(visual, |e, cx| e.refresh_comments(cx));
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds("comment-bubble-0"), Some(bubble));
    elapse(visual, 200);
    assert!(visual.debug_bounds("comment-bubble-0").is_none());

    // Reordering, unlike replying, must replace the file indices used by the buttons.
    hover_text(visual, &editor, source, "alpha");
    review.threads.swap(0, 1);
    storage::write(&sidecar, &review, baseline).unwrap();
    editor.update(visual, |e, cx| e.refresh_comments(cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("comment-bubble-0").is_none());
    assert_eq!(visual.debug_bounds("comment-bubble-1"), Some(bubble));
    click(visual, "comment-bubble-1");
    assert!(visual.debug_bounds("comment-revealed-1").is_some());
}

#[gpui::test]
fn hovering_a_quote_reveals_individual_threads_without_moving_the_document(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.md");
    let source = "many 🦀\r\n\r\nsingle comment\r\n\r\n两个讨论\r\n\r\nold comment\r\n\r\ngone";
    fs::write(&path, source).unwrap();
    let rope = text::Rope::from_str(source);
    let mut review = Review::default();
    let mut add = |quote: &str, body: String| {
        let start = source.find(quote).unwrap();
        review
            .add(&rope, start..start + quote.len(), Comment::local(body))
            .unwrap()
    };
    for i in 0..14 {
        add("🦀", format!("earlier-{i}"));
    }
    add("single comment", "single".into());
    add("两个", "first".into());
    add("个讨论", "second".into());
    let resolved = add("old comment", "resolved".into());
    let orphan = add("gone", "detached".into());
    review.thread_mut(resolved).unwrap().status = Status::Resolved;
    review.thread_mut(orphan).unwrap().detached = true;
    let sidecar = storage::path_for(&path);
    storage::write(&sidecar, &review, None).unwrap();
    let before = fs::read(&sidecar).unwrap();
    let (editor, visual) = open_document(cx, &path, 1000., 600.);
    editor.update(visual, |e, cx| e.restore_view(5, 1, false, cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("comments-card").is_none());
    assert!(visual.debug_bounds("comment-bubble-0").is_none());
    hover_text(visual, &editor, source, "🦀");
    let first = visual.debug_bounds("comment-bubble-0").unwrap();
    let last = visual.debug_bounds("comment-bubble-13").unwrap();
    assert!(first.right() <= last.left());
    hover(visual, "comment-bubble-13");
    assert_eq!(visual.debug_bounds("comment-bubble-0"), Some(first));
    click(visual, "comment-bubble-13");
    assert!(visual.debug_bounds("comment-revealed-13").is_some());
    hover_text(visual, &editor, source, "old comment");
    assert!(visual.debug_bounds("comment-bubble-17").is_none());
    hover_text(visual, &editor, source, "gone");
    assert!(visual.debug_bounds("comment-bubble-18").is_none());
    hover_text(visual, &editor, source, "single comment");
    elapse(visual, 500);
    assert!(visual.debug_bounds("comment-bubble-0").is_none());
    hover(visual, "comment-bubble-14");
    click(visual, "comment-bubble-14");
    let pane = visual.debug_bounds("comments-card").unwrap();
    assert!(pane.contains(&visual.debug_bounds("comment-revealed-14").unwrap().center()));
    visual.update(|w, cx| {
        assert_eq!(editor.read(cx).recovery_view(), (5, 1, false));
        assert!(editor.read(cx).focus_handle().is_focused(w));
    });
    elapse(visual, 2000);
    assert!(visual.debug_bounds("comment-revealed-14").is_none());
    // Source and rendered modes use identical byte anchors, not display columns.
    editor.update(visual, |e, cx| e.execute(editor::Command::Source, cx));
    click(visual, "toggle-comments");
    hover_text(visual, &editor, source, "两个");
    assert!(visual.debug_bounds("comment-bubble-15").is_some());
    assert!(visual.debug_bounds("comment-bubble-16").is_none());
    hover_text(visual, &editor, source, "个讨论");
    let left = visual.debug_bounds("comment-bubble-15").unwrap();
    let right = visual.debug_bounds("comment-bubble-16").unwrap();
    assert!(left.right() <= right.left());
    hover(visual, "comment-bubble-16");
    click(visual, "comment-bubble-16");
    assert!(pane.contains(&visual.debug_bounds("comment-revealed-16").unwrap().center()));
    editor.read_with(visual, |e, _| assert_eq!(e.recovery_view(), (5, 1, true)));
    assert_eq!(fs::read(&sidecar).unwrap(), before);
    // Resolving a thread removes its hover target, not its overlapping neighbor.
    hover(visual, "comment-excerpt-16");
    click(visual, "comment-status-16");
    assert_eq!(
        storage::read(&sidecar).unwrap().0.threads[16].status,
        Status::Resolved
    );
    hover_text(visual, &editor, source, "个讨论");
    assert!(visual.debug_bounds("comment-bubble-16").is_none());
    click(visual, "comment-bubble-15");
    assert!(visual.debug_bounds("comment-revealed-15").is_some());
    assert_eq!(fs::read(&path).unwrap(), source.as_bytes());
    // Before Resolve above, navigation was read-only; revert only the expected
    // status in memory to check that nothing else in the sidecar changed.
    let (mut saved, _) = storage::read(&sidecar).unwrap();
    saved.threads[16].status = Status::Open;
    assert_eq!(saved, review);
}

#[gpui::test]
fn bubbles_follow_half_open_multiline_ranges_through_edits_and_undo(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lines.md");
    let source = "开头\nmiddle\nlast";
    fs::write(&path, source).unwrap();
    let rope = text::Rope::from_str(source);
    let mut review = Review::default();
    review
        .add(
            &rope,
            0..source.find("last").unwrap(),
            Comment::local("two lines".into()),
        )
        .unwrap();
    review
        .add(&rope, 0.."开".len(), Comment::local("nested".into()))
        .unwrap();
    storage::write(&storage::path_for(&path), &review, None).unwrap();
    let (editor, visual) = open_document(cx, &path, 1000., 600.);
    hover_text(visual, &editor, source, "开头");
    let tail = visual.debug_bounds("comment-bubble-0").unwrap();
    let nested = visual.debug_bounds("comment-bubble-1").unwrap();
    assert!(tail.top() > nested.top());
    hover_text(visual, &editor, source, "middle");
    assert_eq!(visual.debug_bounds("comment-bubble-0"), Some(tail));
    assert_eq!(visual.debug_bounds("comment-bubble-1"), Some(nested));
    elapse(visual, 500);
    assert!(visual.debug_bounds("comment-bubble-1").is_none());
    assert_eq!(visual.debug_bounds("comment-bubble-0"), Some(tail));
    hover_text(visual, &editor, source, "last");
    assert_eq!(visual.debug_bounds("comment-bubble-0"), Some(tail));
    elapse(visual, 500);
    assert!(visual.debug_bounds("comment-bubble-0").is_none());
    editor.update_in(visual, |e, w, cx| {
        e.restore_view(0, 0, true, cx);
        w.focus(&e.focus_handle(), cx);
    });
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    let shifted = format!("\n{source}");
    hover_text(visual, &editor, &shifted, "\n");
    assert!(visual.debug_bounds("comment-bubble-0").is_none());
    hover_text(visual, &editor, &shifted, "开头");
    assert!(visual.debug_bounds("comment-bubble-0").is_some());
    assert!(visual.debug_bounds("comment-bubble-1").is_some());
    visual.simulate_keystrokes("ctrl-z");
    visual.run_until_parked();
    hover_text(visual, &editor, source, "开头");
    assert!(visual.debug_bounds("comment-bubble-0").is_some());
    assert!(visual.debug_bounds("comment-bubble-1").is_some());
}

#[gpui::test]
fn table_cell_bubbles_are_independent_and_navigation_leaves_a_draft_alone(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("table.md");
    let source = "| Term | Note |\n| --- | --- |\n| **算法** | 🦀例子 |\n\n最后一段";
    fs::write(&path, source).unwrap();
    let mut review = Review::default();
    let rope = text::Rope::from_str(source);
    for text in ["算法", "🦀例子", "最后一段", "算法** | 🦀例子 |"] {
        let at = source.find(text).unwrap();
        review
            .add(&rope, at..at + text.len(), Comment::local(text.into()))
            .unwrap();
    }
    let sidecar = storage::path_for(&path);
    storage::write(&sidecar, &review, None).unwrap();
    let before = fs::read(&sidecar).unwrap();
    let (editor, visual) = open_document(cx, &path, 1000., 700.);
    hover_text(visual, &editor, source, "算法");
    assert!(visual.debug_bounds("comment-bubble-0").is_some());
    assert!(visual.debug_bounds("comment-bubble-1").is_none());
    // The cross-cell quote ends on the hidden closing pipe, not in the
    // hovered first cell. Its bubble is beside the second cell's final glyph.
    let offset = source[..source.find("例子").unwrap() + "例子".len()]
        .encode_utf16()
        .count();
    let end = editor.update_in(visual, |e, w, cx| {
        e.bounds_for_range(offset..offset, Default::default(), w, cx)
            .unwrap()
    });
    let cross_cell = visual.debug_bounds("comment-bubble-3").unwrap();
    assert!(cross_cell.left() > end.left() && cross_cell.left() - end.left() <= px(5.));
    hover_text(visual, &editor, source, "🦀例子");
    assert!(visual.debug_bounds("comment-bubble-1").is_some());
    elapse(visual, 500);
    assert!(visual.debug_bounds("comment-bubble-0").is_none());
    click(visual, "comment-bubble-1");
    hover(visual, "comment-excerpt-1");
    click(visual, "comment-edit-1");
    visual.simulate_input("尚未发送");
    let end = rope.len_chars();
    editor.update_in(visual, |e, w, cx| {
        e.restore_view(end, end - 2, false, cx);
        w.focus(&e.focus_handle(), cx);
    });
    hover_text(visual, &editor, source, "最后一段");
    click(visual, "comment-bubble-2");
    assert!(visual.debug_bounds("comment-revealed-2").is_some());
    visual.update(|w, cx| {
        let e = editor.read(cx);
        assert!(e.has_comment_draft(cx) && e.focus_handle().is_focused(w));
        assert_eq!(e.recovery_view(), (end, end - 2, false));
    });
    assert_eq!(fs::read(sidecar).unwrap(), before);
}

#[gpui::test]
fn card_navigation_keeps_the_view_for_markup_table_cells_and_previews(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("navigate.md");
    let source = format!(
        "# 导航\n\n{}**标记** 与 🦀\n\n| A | B |\n| --- | --- |\n| 左 | 右 |\n\n$$\nx^2\n$$\n\n尾段\n",
        "前文。\n\n".repeat(32)
    );
    fs::write(&path, &source).unwrap();
    let rope = text::Rope::from_str(&source);
    let mut review = Review::default();
    let cases = [
        ("**标记**", "comment-excerpt-0"),
        ("左 | 右", "comment-excerpt-1"),
        ("x^2", "comment-excerpt-2"),
    ];
    for (text, _) in cases {
        let at = source.find(text).unwrap();
        review
            .add(&rope, at..at + text.len(), Comment::local(text.into()))
            .unwrap();
    }
    let sidecar = storage::path_for(&path);
    storage::write(&sidecar, &review, None).unwrap();
    let (editor, visual) = open_document(cx, &path, 1000., 620.);
    click(visual, "toggle-comments");
    for source_mode in [false, true] {
        editor.update(visual, |e, cx| e.restore_view(0, 0, source_mode, cx));
        visual.run_until_parked();
        for (text, card) in cases {
            click(visual, card);
            let start = source.find(text).unwrap();
            let end = start + text.len();
            let surface = visual.debug_bounds("document-surface").unwrap();
            editor.update_in(visual, |e, w, cx| {
                assert_eq!(
                    e.recovery_view(),
                    (
                        rope.byte_to_char(end),
                        rope.byte_to_char(start),
                        source_mode
                    )
                );
                let offset = source[..start].encode_utf16().count();
                let target = e.bounds_for_range(offset..offset, surface, w, cx).unwrap();
                assert!(
                    surface.contains(&target.center()),
                    "{text} not revealed in {surface:?}: {target:?}"
                );
                assert!(e.focus_handle().is_focused(w));
            });
        }
    }
    assert_eq!(fs::read_to_string(path).unwrap(), source);
    assert_eq!(storage::read(&sidecar).unwrap().0, review);
}

#[gpui::test]
fn reply_actions_edit_or_delete_only_the_hovered_message(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("讨论.md");
    fs::write(&path, "abcdef").unwrap();
    let sidecar = storage::path_for(&path);
    let mut review = Review::default();
    let id = review
        .add(
            &text::Rope::from_str("abcdef"),
            0..2,
            Comment::local("root".into()),
        )
        .unwrap();
    review
        .thread_mut(id)
        .unwrap()
        .comments
        .extend(["first", "second"].map(|body| Comment::local(body.into())));
    storage::write(&sidecar, &review, None).unwrap();
    let (_, visual) = open_document(cx, &path, 1050., 700.);
    click(visual, "toggle-comments");
    hover(visual, "comment-excerpt-0");
    assert!(visual.debug_bounds("reply-edit-0-1").is_none());
    hover(visual, "comment-reply-row-0-2");
    assert!(visual.debug_bounds("reply-edit-0-1").is_none());
    assert!(
        visual.debug_bounds("reply-edit-0-2").unwrap().right()
            <= visual.debug_bounds("reply-delete-0-2").unwrap().left()
    );
    let read = || storage::read(&sidecar).unwrap().0;
    click(visual, "reply-edit-0-2");
    assert!(
        visual
            .debug_bounds("comment-reply-row-0-2")
            .unwrap()
            .contains(&visual.debug_bounds("comment-input").unwrap().center())
    );
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("不要保存");
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert_eq!(read(), review);
    hover(visual, "comment-reply-row-0-2");
    click(visual, "reply-edit-0-2");
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("修订");
    visual.simulate_keystrokes("enter");
    visual.simulate_input("🦀");
    submit(visual);
    review.threads[0].comments[2].body = "修订\n🦀".into();
    assert_eq!(read(), review); // Also checks ID, author, timestamp, anchor and status.
    hover(visual, "comment-reply-row-0-1");
    click(visual, "reply-delete-0-1");
    visual.simulate_prompt_answer(i18n::t!("common.cancel"));
    visual.run_until_parked();
    assert_eq!(read(), review);
    hover(visual, "comment-reply-row-0-1");
    click(visual, "reply-delete-0-1");
    visual.simulate_prompt_answer(i18n::t!("comments.delete_reply"));
    visual.run_until_parked();
    review.threads[0].comments.remove(1);
    assert_eq!(read(), review);
    assert_eq!(fs::read_to_string(path).unwrap(), "abcdef");
}

#[gpui::test]
fn cached_card_follows_a_shifted_quote_and_redraws_when_its_text_changes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shift.md");
    fs::write(&path, "abc target").unwrap();
    let mut review = Review::default();
    review
        .add(
            &text::Rope::from_str("abc target"),
            4..10,
            Comment::local("here".into()),
        )
        .unwrap();
    storage::write(&storage::path_for(&path), &review, None).unwrap();
    let (editor, visual) = open_document(cx, &path, 1000., 600.);
    click(visual, "toggle-comments");
    editor.update_in(visual, |e, w, cx| w.focus(&e.focus_handle(), cx));
    visual.simulate_keystrokes("right");
    let height = |v: &mut VisualTestContext| v.debug_bounds("comment-card-0").unwrap().size.height;
    let original = height(visual);
    let stats = |v: &VisualTestContext| {
        editor.read_with(v, |e, _| {
            (e.benchmark_panel_builds(), e.benchmark_panel_projections())
        })
    };
    let warm = stats(visual);
    assert!(
        warm.0 > 0 && warm.1 > 0,
        "must exercise a rendered, populated panel"
    );
    visual.simulate_keystrokes("right x");
    assert_eq!(height(visual), original);
    assert_eq!(
        stats(visual),
        warm,
        "moving anchors without touching a quote"
    );
    click(visual, "comment-card-0");
    editor.read_with(visual, |e, _| assert_eq!(e.recovery_view(), (11, 5, false)));
    editor.update(visual, |e, cx| e.restore_view(7, 7, false, cx));
    visual.simulate_keystrokes("y");
    let hint = visual.debug_bounds("comment-quote-Modified").unwrap();
    assert!(
        visual
            .debug_bounds("comment-excerpt-0")
            .unwrap()
            .contains(&hint.center())
    );
    assert_eq!(height(visual), original);
    visual.simulate_keystrokes("ctrl-z");
    assert!(visual.debug_bounds("comment-quote-Modified").is_none());
    assert_eq!(height(visual), original);

    // Filter, selection availability and the writable flag can change cards but
    // must not rescan the source or sort threads.
    let projections = stats(visual).1;
    click(visual, "comments-filter");
    click(visual, "review-pending");
    let add = visual.debug_bounds("comment-new").unwrap();
    editor.update(visual, |e, cx| e.restore_view(8, 7, false, cx));
    assert_eq!(visual.debug_bounds("comment-new").unwrap(), add);
    editor.update(visual, |e, cx| e.lock_path_operation(cx));
    editor.update(visual, |e, cx| e.finish_path_operation(None, cx));
    visual.run_until_parked();
    assert_eq!(stats(visual).1, projections);

    click(visual, "toggle-comments");
    editor.update_in(visual, |e, w, cx| {
        e.replace_text_in_range(Some(7..8), "Z", w, cx)
    });
    visual.run_until_parked();
    assert_eq!(stats(visual).1, projections, "closed panel scheduled work");
    click(visual, "toggle-comments");
    assert!(
        visual.debug_bounds("comment-quote-Modified").is_some(),
        "reopened panel did not use current text"
    );
}

#[gpui::test]
fn rapid_equal_length_edits_publish_only_the_latest_comment_rows(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("burst.md");
    let source = "abc target";
    fs::write(&path, source).unwrap();
    let mut review = Review::default();
    review
        .add(
            &text::Rope::from_str(source),
            4..10,
            Comment::local("here".into()),
        )
        .unwrap();
    storage::write(&storage::path_for(&path), &review, None).unwrap();
    let (editor, visual) = open_document(cx, &path, 1000., 600.);
    click(visual, "toggle-comments");
    let counts = |v: &VisualTestContext| {
        editor.read_with(v, |e, _| {
            (e.benchmark_panel_builds(), e.benchmark_panel_projections())
        })
    };
    let original = visual.debug_bounds("comment-card-0").unwrap().size.height;
    // GPUI delivers entity notifications after each update. Do not run its
    // background executor between edits: the first result must be stale.
    let replace = |s: &str, v: &mut VisualTestContext| {
        editor.update_in(v, |e, w, cx| e.replace_text_in_range(Some(5..6), s, w, cx))
    };
    let warm = counts(visual);
    for s in ["X", "Y", "Z", "a"] {
        replace(s, visual);
    }
    assert_eq!(counts(visual), (warm.0, warm.1 + 1), "one job in flight");
    visual.run_until_parked();
    assert_eq!(
        counts(visual),
        (warm.0, warm.1 + 2),
        "no transient card or queued intermediate jobs"
    );
    assert_eq!(
        visual.debug_bounds("comment-card-0").unwrap().size.height,
        original
    );

    // Undo before a worker is allowed to publish its equal-length replacement.
    replace("X", visual);
    editor.update(visual, |e, cx| e.execute(editor::Command::Undo, cx));
    visual.run_until_parked();
    assert_eq!(
        counts(visual).0,
        warm.0,
        "stale result from before undo caused a redraw"
    );

    replace("X", visual);
    visual.run_until_parked();
    assert!(visual.debug_bounds("comment-quote-Modified").is_some());
    assert_eq!(
        visual.debug_bounds("comment-card-0").unwrap().size.height,
        original
    );
    editor.update(visual, |e, cx| e.execute(editor::Command::Undo, cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("comment-quote-Modified").is_none());
    assert_eq!(
        visual.debug_bounds("comment-card-0").unwrap().size.height,
        original
    );
}

#[gpui::test]
fn saved_cards_follow_live_document_order_but_drafts_start_at_the_bottom(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sort.md");
    fs::write(&path, "abcdef").unwrap();
    let rope = text::Rope::from_str("abcdef");
    let mut review = Review::default();
    for r in [5..6, 0..1, 1..2] {
        review.add(&rope, r, Comment::local("here".into())).unwrap();
    }
    review.threads[2].detached = true;
    let sidecar = storage::path_for(&path);
    storage::write(&sidecar, &review, None).unwrap();
    let before = fs::read(&sidecar).unwrap();
    let (editor, visual) = open_document(cx, &path, 1050., 800.);
    click(visual, "toggle-comments");
    let top = |v: &mut VisualTestContext, id: &'static str| v.debug_bounds(id).unwrap().top();
    assert!(top(visual, "comment-card-1") < top(visual, "comment-card-0"));
    assert!(top(visual, "comment-card-0") < top(visual, "comment-card-2"));
    editor.update(visual, |e, cx| e.restore_view(4, 3, false, cx));
    click(visual, "comment-new");
    let draft = visual.debug_bounds("comment-card-draft").unwrap();
    assert!(draft.top() >= visual.debug_bounds("comment-card-2").unwrap().bottom());
    let panel = visual.debug_bounds("comments-card").unwrap();
    assert!((panel.bottom() - draft.bottom()).abs() < px(16.));
    visual.simulate_input("temporary");
    visual.simulate_keystrokes("escape ctrl-home delete");
    visual.run_until_parked();
    assert!(visual.debug_bounds("comment-card-draft").is_none());
    assert!(top(visual, "comment-card-0") < top(visual, "comment-card-1"));
    visual.simulate_keystrokes("ctrl-z");
    visual.run_until_parked();
    assert!(top(visual, "comment-card-1") < top(visual, "comment-card-0"));
    assert_eq!(fs::read(sidecar).unwrap(), before);
}

#[gpui::test]
fn posting_a_bottom_draft_reveals_its_sorted_card_in_a_long_list(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long-list.md");
    let text = "abcdefghijklmnopqrstuvwxyz";
    fs::write(&path, text).unwrap();
    let rope = text::Rope::from_str(text);
    let mut review = Review::default();
    for i in 1..16 {
        review
            .add(&rope, i..i + 1, Comment::local(format!("comment {i}")))
            .unwrap();
    }
    let sidecar = storage::path_for(&path);
    storage::write(&sidecar, &review, None).unwrap();
    let (editor, visual) = open_document(cx, &path, 900., 520.);
    editor.update(visual, |e, cx| e.restore_view(1, 0, false, cx));
    visual.simulate_keystrokes("ctrl-alt-m");
    visual.run_until_parked();
    let panel = visual.debug_bounds("comments-card").unwrap();
    let draft = visual.debug_bounds("comment-card-draft").unwrap();
    assert!(panel.contains(&draft.center()));
    assert!(draft.top() >= visual.debug_bounds("comment-card-14").unwrap().bottom());
    visual.simulate_input("comment on the first character");
    submit(visual);
    let posted = visual.debug_bounds("comment-card-15").unwrap();
    assert!(
        panel.contains(&posted.center()),
        "newly saved card is offscreen: {posted:?}"
    );
    assert!(posted.bottom() <= visual.debug_bounds("comment-card-0").unwrap().top());
    let saved = storage::read(&sidecar).unwrap().0;
    assert_eq!(saved.threads.last().unwrap().original_quote, "a");
    assert_eq!(fs::read_to_string(path).unwrap(), text);
}

#[gpui::test]
fn replying_to_a_long_thread_reveals_the_field_without_moving_the_document(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.md");
    fs::write(&path, "abc").unwrap();
    let rope = text::Rope::from_str("abc");
    let mut review = Review::default();
    let id = review
        .add(&rope, 0..1, Comment::local("first\r\nsecond line".into()))
        .unwrap();
    review
        .thread_mut(id)
        .unwrap()
        .comments
        .extend((0..30).map(|i| Comment::local(format!("reply {i}"))));
    review
        .add(&rope, 2..3, Comment::local("second".into()))
        .unwrap();
    let sidecar = storage::path_for(&path);
    storage::write(&sidecar, &review, None).unwrap();
    let (editor, visual) = open_document(cx, &path, 900., 520.);
    click(visual, "toggle-comments");
    hover(visual, "comment-header-0");
    assert!(visual.debug_bounds("comment-reply-1").is_none());
    click(visual, "comment-edit-0");
    // Editing existing text must retain its original line endings.
    submit(visual);
    assert_eq!(
        storage::read(&sidecar).unwrap().0.threads[0].comments[0].body,
        "first\r\nsecond line"
    );
    hover(visual, "comment-header-0");
    click(visual, "comment-reply-0");
    let dock = visual.debug_bounds("comments-card").unwrap();
    let field = visual.debug_bounds("comment-input").unwrap();
    assert!(
        field.top() >= dock.top() && field.bottom() <= dock.bottom(),
        "{field:?} not visible in {dock:?}"
    );
    editor.read_with(visual, |e, _| assert_eq!(e.recovery_view(), (0, 0, false)));
}

#[gpui::test]
fn markdown_review_from_selection_through_dock_and_back_to_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("示例.md");
    let doc = "客户端 🦀\r\n第二段。";
    fs::write(&path, doc).unwrap();
    let (editor, visual) = open_document(cx, &path, 1000., 700.);
    visual.simulate_keystrokes("ctrl-home shift-right shift-right shift-right ctrl-alt-m");
    visual.run_until_parked();
    assert!(visual.debug_bounds("comments-card").is_some());
    assert!(
        visual
            .debug_bounds("comment-card-draft")
            .unwrap()
            .contains(&visual.debug_bounds("comment-input").unwrap().center())
    );
    hover(visual, "comment-header-draft");
    for id in [
        "comment-edit-0",
        "comment-delete-0",
        "comment-reply-0",
        "comment-status-0",
        "comment-post",
        "comment-cancel",
    ] {
        assert!(
            visual.debug_bounds(id).is_none(),
            "{id} should not appear on a new discussion"
        );
    }
    assert!(
        visual
            .debug_bounds("comments-panel-header")
            .unwrap()
            .contains(&visual.debug_bounds("comments-filter").unwrap().center())
    );
    let path_to_review = storage::path_for(&path);
    visual.simulate_input("客户端如何重试？");
    let one_line = visual.debug_bounds("comment-input").unwrap().size.height;
    visual.simulate_keystrokes("enter");
    visual.simulate_input("请说明时间。");
    visual.run_until_parked();
    assert!(visual.debug_bounds("comment-input").unwrap().size.height > one_line);
    assert!(!path_to_review.exists());
    submit(visual);
    let read = || storage::read(&path_to_review).unwrap().0;
    assert_eq!(read().threads[0].original_quote, "客户端");
    assert_eq!(
        read().threads[0].comments[0].body,
        "客户端如何重试？\n请说明时间。"
    );
    let end = doc.chars().count();
    editor.update(visual, |e, cx| e.restore_view(end, end, false, cx));
    hover(visual, "document-surface");
    let buttons = [
        "comment-reply-0",
        "comment-edit-0",
        "comment-delete-0",
        "comment-status-0",
    ];
    assert!(buttons.iter().all(|id| visual.debug_bounds(id).is_none()));
    assert!(visual.debug_bounds("comment-composer").is_none());
    hover(visual, "comment-excerpt-0");
    let header = visual.debug_bounds("comment-header-0").unwrap();
    assert!(visual.debug_bounds("comment-excerpt-0").unwrap().top() >= header.bottom());
    let centers = buttons.map(|id| visual.debug_bounds(id).unwrap().center());
    assert!(centers.iter().all(|p| header.contains(p)));
    assert!(centers.windows(2).all(|p| p[0].x < p[1].x));
    click(visual, "comment-reply-0");
    assert!(
        visual
            .debug_bounds("comment-card-0")
            .unwrap()
            .contains(&visual.debug_bounds("comment-input").unwrap().center())
    );
    click(visual, "comment-input");
    visual.simulate_input("已补充示例。");
    visual.simulate_keystrokes("enter");
    visual.simulate_input("见第二段。");
    assert_eq!(read().threads[0].comments.len(), 1);
    submit(visual);
    let replied = read().threads.remove(0);
    assert_eq!(replied.comments[1].body, "已补充示例。\n见第二段。");
    hover(visual, "comment-excerpt-0");
    click(visual, "comment-edit-0");
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("请说明退避时间。");
    submit(visual);
    let mut expected = replied;
    expected.comments[0].body = "请说明退避时间。".into();
    assert_eq!(read().threads[0], expected);
    hover(visual, "comment-excerpt-0");
    click(visual, "comment-status-0");
    assert_eq!(read().threads[0].status, Status::Resolved);
    assert!(visual.debug_bounds("comment-card-0").is_some());
    click(visual, "comments-filter");
    click(visual, "review-pending");
    assert!(visual.debug_bounds("comment-card-0").is_none());
    click(visual, "comments-filter");
    click(visual, "review-all");
    hover(visual, "document-surface");
    assert!(
        buttons
            .iter()
            .filter(|id| **id != "comment-status-0")
            .all(|id| visual.debug_bounds(id).is_none())
    );
    assert!(visual.debug_bounds("comment-status-0").is_some());
    click(visual, "comment-status-0");
    assert_eq!(read().threads[0].status, Status::Open);
    editor.read_with(visual, |e, _| {
        assert_eq!(e.recovery_view(), (end, end, false))
    });
    click(visual, "comment-excerpt-0");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.recovery_view(), (3, 0, false));
        assert!(!e.is_dirty());
    });
    hover(visual, "comment-excerpt-0");
    click(visual, "comment-delete-0");
    visual.simulate_prompt_answer(i18n::t!("common.cancel"));
    visual.run_until_parked();
    assert_eq!(read().threads[0], expected);
    hover(visual, "comment-excerpt-0");
    click(visual, "comment-delete-0");
    // The confirmation was for the older discussion, not for a new reply
    // that arrived while the prompt was open.
    let (mut external, baseline) = storage::read(&path_to_review).unwrap();
    external.threads[0]
        .comments
        .push(note_comments::Comment::local("新的问题".into()));
    storage::write(&path_to_review, &external, baseline).unwrap();
    editor.update(visual, |e, cx| e.refresh_comments(cx));
    visual.run_until_parked();
    visual.simulate_prompt_answer(i18n::t!("comments.delete"));
    visual.run_until_parked();
    assert_eq!(read(), external);
    hover(visual, "comment-excerpt-0");
    click(visual, "comment-delete-0");
    visual.simulate_prompt_answer(i18n::t!("comments.delete"));
    visual.run_until_parked();
    assert!(read().threads.is_empty());
    assert!(visual.debug_bounds("comment-card-0").is_none());
    assert_eq!(fs::read(path).unwrap(), doc.as_bytes());
}

#[gpui::test]
fn review_cards_keep_thread_actions_and_diffs_in_their_headers(cx: &mut TestAppContext) {
    use note_comments::{ReviewSession, Uuid};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.md");
    fs::write(&path, "remaining").unwrap();
    let mut review = Review::default();
    let root = Comment::local("Remove this".into());
    review.version = 2;
    review.sessions.push(ReviewSession {
        rounds: vec![],
        id: Uuid::new_v4(),
        started_at: root.created_at,
        completed_at: None,
    });
    let rope = text::Rope::from_str("old lost");
    let id = review.add(&rope, 0..3, root).unwrap();
    let thread = review.thread_mut(id).unwrap();
    thread.detached = true;
    thread.comments.push(Comment {
        id: Uuid::from_u128(1),
        is_agent: true,
        reply_revision: Some(1),
        change_ids: vec![Uuid::new_v4(), Uuid::new_v4()],
        ..Comment::local("Deleted".into())
    });
    review
        .add(
            &rope,
            4..8,
            Comment {
                is_agent: true,
                ..Comment::local("Where did this go?".into())
            },
        )
        .unwrap();
    let sidecar = storage::path_for(&path);
    storage::write(&sidecar, &review, None).unwrap();
    let history = dir.path().join("History");
    let store = crate::local_history::Store::at(history.clone());
    let session = review.sessions[0].id;
    store.begin_session(&path, session, "old lost").unwrap();
    cx.update(theme::init);
    let (_, visual) = cx.add_window_view(|win, cx| {
        let mut w = Workspace::new(vec![path.clone()], win, cx);
        w.timeline = crate::timeline::Timeline::start(crate::local_history::Store::at(history), cx);
        w
    });
    visual.simulate_resize(size(px(1000.), px(750.)));
    visual.run_until_parked();
    click(visual, "toggle-comments");
    let header = visual.debug_bounds("comments-panel-header").unwrap();
    assert_eq!(header.size.height, px(ui::PANEL_HEADER_HEIGHT));
    for button in [
        "comments-filter",
        "review-submit",
        "review-session-diff",
        "comments-more",
    ] {
        assert!(header.contains(&visual.debug_bounds(button).unwrap().center()));
    }
    let submit = visual.debug_bounds("review-submit").unwrap();
    assert!(submit.right() < visual.debug_bounds("review-session-diff").unwrap().left());
    assert!(visual.debug_bounds("review-complete").is_none());
    click(visual, "comments-filter");
    click(visual, "review-awaiting");
    assert!(visual.debug_bounds("comment-card-0").is_some());
    assert!(visual.debug_bounds("comment-card-1").is_none());
    click(visual, "comments-filter");
    click(visual, "review-all");
    click(visual, "comments-more");
    assert!(visual.debug_bounds("review-resume").is_some());
    for duplicate in [
        "review-all-changes",
        "review-menu-complete",
        "review-copy-id",
    ] {
        assert!(visual.debug_bounds(duplicate).is_none());
    }
    visual.simulate_keystrokes("escape");
    assert!(visual.debug_bounds("comments-menu").is_none());
    hover(visual, "document-surface");
    let diffs = [
        "review-change-00000000-0000-0000-0000-000000000001-0",
        "review-change-00000000-0000-0000-0000-000000000001-1",
    ];
    let reply = visual.debug_bounds("comment-reply-row-0-1").unwrap();
    let buttons = diffs.map(|id| visual.debug_bounds(id).unwrap().center());
    assert!(
        buttons
            .iter()
            .all(|p| reply.contains(p) && p.y < reply.center().y)
    );
    assert!(buttons[0].x < buttons[1].x);
    assert_eq!(
        visual.debug_bounds("comment-card-0").unwrap().bottom(),
        reply.bottom() + px(1.)
    );
    assert!(visual.debug_bounds("comment-reattach-0").is_none());
    let missing = visual.debug_bounds("comment-excerpt-1").unwrap();
    assert!(missing.contains(&visual.debug_bounds("comment-reattach-1").unwrap().center()));
    let actions = [
        "comment-reply-0",
        "comment-edit-0",
        "comment-delete-0",
        "comment-status-0",
    ];
    assert!(actions.iter().all(|id| visual.debug_bounds(id).is_none()));
    hover(visual, "comment-reply-row-0-1");
    assert!(visual.debug_bounds("reply-edit-0-1").is_none());
    assert!(visual.debug_bounds("reply-delete-0-1").is_none());
    let header = visual.debug_bounds("comment-header-0").unwrap();
    let centers = actions.map(|id| visual.debug_bounds(id).unwrap().center());
    assert!(centers.iter().all(|p| header.contains(p)));
    assert!(centers.windows(2).all(|p| p[0].x < p[1].x));
    click(visual, "comment-status-0");
    hover(visual, "comment-header-1");
    assert!(visual.debug_bounds("comment-edit-1").is_none());
    assert!(visual.debug_bounds("comment-reply-1").is_some());
    click(visual, "comment-status-1");
    assert!(visual.debug_bounds("review-submit").is_none());
    let complete = visual.debug_bounds("review-complete").unwrap();
    // Short labels can have different widths across locales.
    assert_eq!(complete.right(), submit.right());
    assert_eq!(complete.center().y, submit.center().y);
    assert_eq!(complete.size.height, submit.size.height);
    click(visual, "review-complete");
    assert!(
        storage::read(&sidecar)
            .unwrap()
            .0
            .active_session()
            .is_none()
    );
    assert!(visual.debug_bounds("comment-card-0").is_none());
    click(visual, "comments-more");
    click(visual, "review-history-0");
    click(visual, "comment-new");
    assert!(visual.debug_bounds("comment-input").is_none());
    hover(visual, "comment-header-0");
    assert!(actions.iter().all(|id| visual.debug_bounds(id).is_none()));
    assert!(diffs.iter().all(|id| visual.debug_bounds(id).is_some()));
    assert!(visual.debug_bounds("comment-reattach-1").is_none());
    click(visual, "comments-more");
    click(visual, "review-delete-session");
    visual.simulate_prompt_answer(i18n::t!("common.cancel"));
    visual.run_until_parked();
    assert_eq!(store.read(session).unwrap(), "old lost");
    click(visual, "comments-more");
    click(visual, "review-current");
    click(visual, "comments-more");
    click(visual, "review-history-0");
    click(visual, "comments-more");
    click(visual, "review-delete-session");
    visual.simulate_prompt_answer(i18n::t!("comments.delete_session"));
    visual.run_until_parked();
    assert!(store.read(session).is_err());
    assert!(storage::read(&sidecar).unwrap().0.is_empty());
    assert_eq!(fs::read_to_string(&path).unwrap(), "remaining");
    assert!(visual.debug_bounds("comment-card-0").is_none());
}

#[gpui::test]
fn split_views_share_comments_and_rebase_the_quote_once(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (w, v) = cx.add_window_view(Workspace::with_empty_document);
    v.simulate_resize(size(px(1400.), px(800.)));
    v.simulate_input("Note");
    v.simulate_keystrokes("ctrl-k right ctrl-home shift-right shift-right ctrl-alt-m");
    v.simulate_input("comment");
    submit(v);
    let id = w.read_with(v, |w, cx| {
        let id = w.tabs[0].editor.text().unwrap().read(cx).review().threads[0].id;
        for t in &w.tabs {
            assert_eq!(
                t.editor.text().unwrap().read(cx).review_location(id),
                Some(0..2)
            );
        }
        id
    });
    v.simulate_keystrokes("ctrl-k ctrl-left ctrl-home");
    v.simulate_input("文");
    w.read_with(v, |w, cx| {
        assert_eq!(w.panes.active, 0);
        assert_eq!(w.tabs.len(), 2);
        assert_eq!(
            w.tabs[0]
                .editor
                .text()
                .unwrap()
                .read(cx)
                .markdown_snapshot()
                .unwrap()
                .rope
                .to_string(),
            "文Note"
        );
        for t in &w.tabs {
            assert_eq!(
                t.editor.text().unwrap().read(cx).review_location(id),
                Some(3..5)
            );
        }
    });
    v.simulate_keystrokes("ctrl-k ctrl-right ctrl-z");
    w.read_with(v, |w, cx| {
        for t in &w.tabs {
            assert_eq!(
                t.editor.text().unwrap().read(cx).review_location(id),
                Some(0..2)
            );
        }
    });
    v.update(|window, _| window.remove_window());
}
