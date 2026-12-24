use super::Workspace;
use crate::{
    DocumentKind, DocumentView,
    commands::Command,
    session::{DocumentSnapshot, Snapshot, Store},
};
use gpui::{
    EntityInputHandler, ExternalPaths, FileDropEvent, TestAppContext, VisualTestContext, point, px,
    size,
};
use std::path::Path;
use std::time::{Duration, Instant};
use text::Rope;

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40" fill="red"/></svg>"#;

#[gpui::test]
fn markdown_document_links_navigate_reuse_tabs_and_confirm_creation(cx: &mut TestAppContext) {
    cx.update(|cx| {
        theme::init(cx);
        settings::update(cx, |settings| settings.source_mode = false);
    });
    let root = tempfile::tempdir().unwrap();
    let source =
        "# Home\n\n[other][ref]\n\n[local](#home)\n\n[new](sub/new)\n\n[ref]: guide%20book#安装-1";
    let guide = "# 安装\n\nintro\n\n## **安装**\n";
    let home = root.path().join("home.md");
    let target = root.path().join("guide book.md");
    std::fs::write(&home, source).unwrap();
    std::fs::write(&target, guide).unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![home], window, cx));
    visual.simulate_resize(size(px(1000.), px(760.)));
    let editor = workspace.read_with(visual, |w, _| w.tabs[0].editor.text().unwrap().clone());
    let follow = |label: &str, visual: &mut gpui::VisualTestContext| {
        visual.run_until_parked();
        let offset = source.find(label).unwrap() + 1;
        let point = editor.update_in(visual, |e, window, cx| {
            e.bounds_for_range(offset..offset, Default::default(), window, cx)
                .unwrap()
                .center()
        });
        visual.simulate_click(
            point,
            gpui::Modifiers {
                control: true,
                ..Default::default()
            },
        );
        visual.run_until_parked();
    };
    visual.run_until_parked();
    let toggle = visual
        .debug_bounds("toggle-outline-panel")
        .unwrap()
        .center();
    visual.simulate_click(toggle, Default::default());
    wait_for_outline_heading(visual, true);
    let (back, forward) = if cfg!(target_os = "macos") {
        ("cmd-[", "cmd-]")
    } else {
        ("alt-left", "alt-right")
    };
    for _ in 0..2 {
        follow("other", visual);
        wait_for_outline_heading(visual, true);
        workspace.read_with(visual, |w, cx| {
            assert_eq!(w.tabs.len(), 2);
            let active = w.active_menu_document().unwrap().text().unwrap().read(cx);
            assert_eq!(
                active.path(),
                Some(target.canonicalize().unwrap().as_path())
            );
            assert!(active.recovery_view().0 >= guide[..guide.find("##").unwrap()].chars().count());
            assert!(!active.is_dirty());
        });
        visual.simulate_keystrokes(back);
        assert!(workspace.read_with(visual, |w, _| w.active == w.tabs[0].id));
        visual.simulate_keystrokes(forward);
        assert!(workspace.read_with(visual, |w, _| w.active == w.tabs[1].id));
        visual.simulate_keystrokes("ctrl-shift-tab");
    }
    visual.simulate_keystrokes("ctrl-end");
    follow("local", visual);
    assert!(editor.read_with(visual, |e, _| e.recovery_view().0 < "# Home".len()));

    visual.simulate_keystrokes(back);
    assert_eq!(
        editor.read_with(visual, |e, _| e.recovery_view().0),
        source.chars().count()
    );

    let new = root.path().join("sub/new.md");
    follow("new", visual);
    visual.simulate_prompt_answer(i18n::t!("common.cancel"));
    visual.run_until_parked();
    assert!(!new.parent().unwrap().exists());
    follow("new", visual);
    visual.simulate_prompt_answer(i18n::t!("files.new_file"));
    visual.run_until_parked();
    assert_eq!(std::fs::read(&new).unwrap(), b"");
    workspace.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 3);
        assert_eq!(
            w.active_menu_document().unwrap().read(cx).path(),
            Some(new.canonicalize().unwrap().as_path())
        );
    });
    visual.update(|window, _| window.remove_window());
}

pub(super) fn wait_for_outline_heading(visual: &mut gpui::VisualTestContext, visible: bool) {
    // The Markdown worker runs on a native thread; the view polls its result
    // on the GPUI test clock.
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        visual.run_until_parked();
        if visual.debug_bounds("outline-heading-0").is_some() == visible {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "outline heading visibility did not update to {visible}"
        );
        std::thread::sleep(Duration::from_millis(1));
        visual.executor().advance_clock(Duration::from_millis(33));
    }
}

#[gpui::test]
fn outline_branches_survive_tab_switch_and_restart_but_not_tab_close(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("nested.md");
    let database = directory.path().join("session.sqlite");
    // A skipped heading level and identical sibling names are both legal Markdown.
    let source = "## Root\n#### Section\n##### First\n#### Section\n##### Second\n";
    std::fs::write(&path, source).unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![path.clone()], window, cx));
    let click = |visual: &mut gpui::VisualTestContext, selector| {
        let center = visual.debug_bounds(selector).unwrap().center();
        visual.simulate_click(center, Default::default());
        visual.run_until_parked();
    };
    click(visual, "toggle-outline-panel");
    wait_for_outline_heading(visual, true);
    assert!(visual.debug_bounds("outline-title-1").is_some());
    assert!(visual.debug_bounds("outline-title-3").is_some());
    assert!(visual.debug_bounds("outline-title-2").is_none());
    assert!(visual.debug_bounds("outline-title-4").is_none());
    click(visual, "outline-toggle-3");
    assert!(visual.debug_bounds("outline-title-4").is_some());
    assert!(visual.debug_bounds("outline-title-2").is_none());
    workspace.read_with(visual, |w, cx| {
        assert_eq!(
            w.tabs[0].editor.text().unwrap().read(cx).recovery_view().0,
            0
        );
    });
    click(visual, "outline-toggle-3");
    assert!(visual.debug_bounds("outline-title-4").is_none());
    for _ in 0..2 {
        click(visual, "outline-title-3");
        assert!(visual.debug_bounds("outline-title-4").is_some());
        workspace.read_with(visual, |w, cx| {
            let cursor = w.tabs[0].editor.text().unwrap().read(cx).recovery_view().0;
            assert!(
                (source.rfind("#### Section").unwrap()..source.find("##### Second").unwrap())
                    .contains(&cursor)
            );
        });
    }
    click(visual, "outline-title-4");
    click(visual, "outline-toggle-0");
    assert!(visual.debug_bounds("outline-title-3").is_none());
    workspace.update_in(visual, |w, window, cx| {
        let editor = w.tabs[0].editor.text().unwrap().read(cx);
        assert!(editor.recovery_view().0 >= source.find("##### Second").unwrap());
        assert!(!editor.is_dirty());
        let snapshot = w.session_snapshot(window, cx).unwrap();
        Store::open(database.clone())
            .unwrap()
            .save(&snapshot)
            .unwrap();
    });
    visual.update(|window, _| window.remove_window());

    std::fs::write(&path, format!("Intro\n\n{source}")).unwrap();
    let (restored, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(Vec::new(), Ok(database), window, cx)
    });
    wait_for_outline_heading(visual, true);
    assert!(visual.debug_bounds("outline-title-3").is_none());
    click(visual, "outline-toggle-0");
    assert!(visual.debug_bounds("outline-title-2").is_none());
    assert!(visual.debug_bounds("outline-title-4").is_some());
    let other = directory.path().join("other.txt");
    std::fs::write(&other, "No Markdown outline here.").unwrap();
    restored.update_in(visual, |w, window, cx| w.open_path(other, window, cx));
    wait_for_outline_heading(visual, false);
    visual.simulate_keystrokes("ctrl-tab");
    wait_for_outline_heading(visual, true);
    assert!(visual.debug_bounds("outline-title-4").is_some());

    visual.simulate_keystrokes("ctrl-w");
    wait_for_outline_heading(visual, false);
    restored.update_in(visual, |w, window, cx| w.open_path(path, window, cx));
    wait_for_outline_heading(visual, true);
    assert!(visual.debug_bounds("outline-title-1").is_some());
    assert!(visual.debug_bounds("outline-title-3").is_some());
    assert!(visual.debug_bounds("outline-title-2").is_none());
    assert!(visual.debug_bounds("outline-title-4").is_none());
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn outline_and_directory_tooltips_hide_before_the_next_rows_delay(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("headings.md");
    std::fs::write(&path, "# **Alpha**\n# [`Beta`](/guide)\n").unwrap();
    let (_, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![root.path().into(), path], window, cx));
    visual.run_until_parked();
    let check = |visual: &mut gpui::VisualTestContext, first, second, tip_a, tip_b| {
        let a = visual.debug_bounds(first).unwrap();
        let b = visual.debug_bounds(second).unwrap();
        let wait = |visual: &mut gpui::VisualTestContext, ms| {
            visual.executor().advance_clock(Duration::from_millis(ms));
            visual.run_until_parked();
        };
        let hover = |visual: &mut gpui::VisualTestContext, position| {
            visual.simulate_mouse_move(position, None, Default::default());
            visual.run_until_parked();
        };
        hover(visual, point(a.center().x, a.bottom() - px(3.)));
        wait(visual, 200);
        assert!(visual.debug_bounds(tip_a).is_none());
        wait(visual, 400);
        assert!(visual.debug_bounds(tip_a).is_some());
        // Move just across the row boundary, where the old popup can overlap B.
        hover(visual, point(a.center().x + px(4.), b.top() + px(3.)));
        assert!(visual.debug_bounds(tip_a).is_none());
        wait(visual, 200);
        assert!(visual.debug_bounds(tip_b).is_none());
        wait(visual, 400);
        assert!(visual.debug_bounds(tip_b).is_some());
    };
    check(
        visual,
        "directory-row-0",
        "directory-row-1",
        "directory-path-tip",
        "directory-path-tip",
    );
    let toggle = visual
        .debug_bounds("toggle-outline-panel")
        .unwrap()
        .center();
    visual.simulate_click(toggle, Default::default());
    wait_for_outline_heading(visual, true);
    check(
        visual,
        "outline-heading-0",
        "outline-heading-1",
        "tooltip:Alpha",
        "tooltip:Beta",
    );
    visual.update(|window, _| window.remove_window());
}

#[test]
fn routes_file_suffixes_case_insensitively_and_prefers_compound_whiteboard_suffix() {
    use DocumentKind::*;
    for (kind, names) in [
        (Drawing, &["sketch.excalidraw", "sketch.EXCALIDRAW.MD"][..]),
        (Markdown, &["note.MD", "note.markdown", "note.mdx"]),
        (
            Image,
            &[
                "a.PNG", "a.jpg", "a.jpeg", "a.gif", "a.webp", "a.SVG", "a.bmp", "a.ico", "a.IMG",
            ],
        ),
        (
            PlainText,
            &["README", ".gitignore", "a.rs", "sketch.excalidraw.md.bak"],
        ),
    ] {
        for name in names {
            assert_eq!(DocumentKind::for_path(Path::new(name)), kind, "{name}");
        }
    }
}

#[gpui::test]
fn relaunch_reuses_dirty_tabs_and_opens_folders(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.md");
    let folder = dir.path().join("notes");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(&file, "body").unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![file.clone()], window, cx));
    visual.run_until_parked();
    visual.simulate_input("draft");
    workspace.update_in(visual, |w, window, cx| {
        let active = w.active;
        w.reopen(vec![], window, cx);
        assert_eq!(w.active, active);
        assert_eq!(w.tabs.len(), 1);
        w.reopen(
            vec![folder.clone(), dir.path().join("new.md"), file],
            window,
            cx,
        );
        assert_eq!(w.folders.roots, [folder.canonicalize().unwrap()]);
        assert_eq!(w.tabs.len(), 2);
        assert_eq!(w.active, active);
        let editor = w.tabs[0].editor.text().unwrap().read(cx);
        assert!(editor.is_dirty());
        assert_eq!(editor.markdown_snapshot().unwrap().rope, "draftbody");
    });
}

#[gpui::test]
fn external_drops_open_documents_and_reuse_tabs_across_surfaces(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let note = dir.path().join("笔记 1.MD");
    let board = dir.path().join("board.excalidraw");
    let obsidian = dir.path().join("sketch.excalidraw.md");
    let image = dir.path().join("picture.svg");
    let folder = dir.path().join("folder.md");
    std::fs::write(&note, "body").unwrap();
    std::fs::write(&image, SVG).unwrap();
    std::fs::create_dir(&folder).unwrap();
    for path in [&board, &obsidian] {
        drawing::persistence::save(&drawing::Scene::default(), path, drawing::Limits::default())
            .unwrap();
    }
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));
    visual.simulate_resize(size(px(1000.), px(760.)));
    drop_on(visual, "welcome-page", &[&folder, &note]);
    workspace.read_with(visual, |w, cx| {
        assert!(w.folders.roots.is_empty());
        assert_eq!(w.tabs.len(), 1);
        assert!(w.tabs[0].editor.text().unwrap().read(cx).is_markdown());
    });

    visual.simulate_input("draft");
    drop_on(visual, "document-surface", &[&board, &image, &obsidian]);
    workspace.read_with(visual, |w, _| {
        assert_eq!(w.tabs.len(), 3);
        assert!(w.tabs[1].editor.drawing().is_some());
        assert!(w.tabs[2].editor.drawing().is_some());
        assert_eq!(w.active, w.tabs[2].id);
    });

    drop_on(visual, "drawing-surface", &[&note]);
    workspace.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 3);
        assert_eq!(w.active, w.tabs[0].id);
        let editor = w.tabs[0].editor.text().unwrap().read(cx);
        assert!(editor.is_dirty());
        assert_eq!(editor.markdown_snapshot().unwrap().rope, "draftbody");
    });
    visual.update(|window, _| window.remove_window());
}

fn drop_on(visual: &mut VisualTestContext, selector: &'static str, paths: &[&Path]) {
    visual.run_until_parked();
    let position = visual.debug_bounds(selector).unwrap().center();
    visual.simulate_event(FileDropEvent::Entered {
        position,
        paths: ExternalPaths(paths.iter().map(|path| path.to_path_buf()).collect()),
    });
    visual.simulate_event(FileDropEvent::Submit { position });
    visual.run_until_parked();
}

#[gpui::test]
fn external_document_drop_leaves_onboarding_only_for_supported_files(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let note = dir.path().join("note.markdown");
    let text = dir.path().join("raw.txt");
    std::fs::write(&note, "note").unwrap();
    std::fs::write(&text, "text").unwrap();
    let database = dir.path().join("session.sqlite");
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(Vec::new(), Ok(database), window, cx)
    });
    drop_on(visual, "onboarding-page", &[&text]);
    assert!(workspace.read_with(visual, |w, _| w.tabs.is_empty()));
    drop_on(visual, "onboarding-page", &[&note]);
    visual.executor().advance_clock(Duration::from_millis(450));
    visual.run_until_parked();
    assert!(visual.debug_bounds("document-surface").is_some());
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn opening_mixed_files_uses_the_correct_views_and_keeps_tab_shortcuts(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let markdown = directory.path().join("note.MD");
    let text = directory.path().join("raw.txt");
    let image = directory.path().join("picture.IMG");
    let bad_image = directory.path().join("broken.png");
    std::fs::write(&markdown, "# Heading").unwrap();
    std::fs::write(&text, "# Literal heading\r\n- item").unwrap();
    std::fs::write(&image, SVG).unwrap();
    std::fs::write(&bad_image, "not an image").unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));

    visual.simulate_keystrokes("ctrl-o");
    visual.simulate_path_prompt_response(|_| {
        Some(vec![markdown, text.clone(), image.clone(), image.clone()])
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("image-preview").is_some());
    workspace.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 3);
        assert!(w.tabs[0].editor.text().unwrap().read(cx).is_markdown());
        assert!(matches!(w.tabs[2].editor, DocumentView::Image(_)));
        assert_eq!(w.tabs[2].id, w.active);
        assert_eq!(
            w.tabs[2].editor.read(cx).status_summary(cx).unwrap(),
            "80 × 40 px"
        );
        assert!(!Command::Save.enabled(w, cx));
        assert!(!w.is_dirty(cx));
    });

    visual.simulate_keystrokes("ctrl-shift-tab");
    workspace.read_with(visual, |w, cx| {
        assert_eq!(w.tabs[1].id, w.active);
        let editor = w.tabs[1].editor.text().unwrap().read(cx);
        assert!(editor.is_source_mode());
        assert!(!editor.is_markdown());
        assert!(Command::Save.enabled(w, cx));
        assert!(Command::Search(false).enabled(w, cx));
        assert!(!Command::Edit(editor::Command::Source, None).enabled(w, cx));
    });
    visual.simulate_keystrokes("ctrl-end enter ctrl-/ ctrl-b ctrl-t");
    visual.simulate_input("[");
    visual.simulate_keystrokes("ctrl-s");
    visual.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(text).unwrap(),
        "# Literal heading\r\n- item\r\n["
    );
    assert!(visual.debug_bounds("toggle-outline-panel").is_none());

    visual.simulate_keystrokes("ctrl-tab ctrl-o");
    visual.simulate_path_prompt_response(|_| Some(vec![bad_image]));
    visual.run_until_parked();
    assert!(visual.debug_bounds("image-open-error").is_some());
    visual.simulate_keystrokes("ctrl-w");
    visual.run_until_parked();
    assert!(visual.debug_bounds("image-preview").is_some());
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn image_tab_and_markdown_overlay_share_the_viewer_at_different_bounds(cx: &mut TestAppContext) {
    cx.update(|cx| {
        theme::init(cx);
        settings::update(cx, |settings| settings.source_mode = false);
    });
    let directory = tempfile::tempdir().unwrap();
    let markdown = directory.path().join("note.md");
    let image = directory.path().join("picture.svg");
    let source = "![Picture](picture.svg)\n\ntext";
    std::fs::write(&markdown, source).unwrap();
    std::fs::write(&image, SVG).unwrap();
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::new(vec![directory.path().into(), image, markdown], window, cx)
    });
    visual.simulate_resize(size(px(1100.), px(760.)));
    visual.run_until_parked();
    for _ in 0..2 {
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(40));
        visual.run_until_parked();
    }

    // The first preview is centered, with 12 px vertical padding. Read the
    // document geometry and use the same hover-control hitbox as the editor.
    let surface = visual.debug_bounds("document-surface").unwrap();
    let controls = media::PreviewControls {
        bounds: gpui::Bounds::new(
            point(surface.center().x - px(40.), surface.top() + px(12.)),
            size(px(80.), px(40.)),
        ),
        open: media::PreviewOpen::Expand,
        backdrop: true,
        ui_scale: 1.,
    };
    let expand = controls.button_bounds(media::PreviewButton::Open).center();
    visual.simulate_mouse_move(expand, None, Default::default());
    visual.simulate_click(expand, Default::default());
    visual.run_until_parked();

    let overlay = visual.debug_bounds("media-overlay").unwrap();
    let overlay_stage = visual.debug_bounds("mermaid-inspector-stage").unwrap();
    for covered in ["title-bar", "project-panel", "file-tabs", "status-bar"] {
        let bounds = visual.debug_bounds(covered).unwrap();
        assert!(
            overlay.contains(&bounds.center()),
            "overlay must cover {covered}"
        );
    }
    assert!(overlay_stage.size.width > surface.size.width);
    let other_tab = visual.debug_bounds("file-tab-0").unwrap().center();
    visual.simulate_click(other_tab, Default::default());
    let menu_button = visual.debug_bounds("title-app-icon").unwrap().center();
    visual.simulate_click(menu_button, Default::default());
    visual.simulate_keystrokes("ctrl-shift-p ctrl-alt-n ctrl-w ctrl-shift-tab");
    visual.simulate_input("don't edit the note");
    assert!(visual.debug_bounds("command-palette").is_none());
    visual.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            assert_eq!(workspace.tabs.len(), 2);
            assert_eq!(workspace.active, workspace.tabs[1].id);
            assert!(workspace.app_menu.is_none());
            let editor = workspace.tabs[1].editor.text().unwrap();
            editor.update(cx, |editor, cx| {
                assert_eq!(
                    editor.text_for_range(0..usize::MAX, &mut None, window, cx),
                    Some(source.into())
                );
            });
        });
    });
    let close = visual.debug_bounds("mermaid-close").unwrap().center();
    visual.simulate_click(close, Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("media-overlay").is_none());
    visual.update(|window, cx| {
        assert!(
            workspace.read(cx).tabs[1]
                .editor
                .read(cx)
                .focus_handle()
                .is_focused(window)
        );
    });

    visual.simulate_keystrokes("ctrl-shift-tab");
    visual.run_until_parked();
    let view = visual.debug_bounds("image-view").unwrap();
    let stage = visual.debug_bounds("mermaid-inspector-stage").unwrap();
    assert_eq!(stage, view);
    assert!(stage.top() >= visual.debug_bounds("file-tabs").unwrap().bottom());
    assert!(stage.bottom() <= visual.debug_bounds("status-bar").unwrap().top());
    assert!(visual.debug_bounds("mermaid-close").is_none());
    assert!(visual.debug_bounds("media-overlay").is_none());
    let zoom = visual.debug_bounds("mermaid-zoom-in").unwrap().center();
    assert!(stage.contains(&zoom));
    visual.update(|window, cx| {
        let project = workspace.read(cx).folders.focus.as_ref().unwrap().clone();
        window.focus(&project, cx);
    });
    visual.simulate_click(zoom, Default::default());
    visual.simulate_keystrokes("escape ctrl-tab");
    workspace.read_with(visual, |workspace, _| {
        assert_eq!(workspace.active, workspace.tabs[1].id);
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn restoring_images_uses_disk_paths_without_losing_older_text_drafts(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("session.sqlite");
    let image = directory.path().join("original.svg");
    let dirty_svg = directory.path().join("draft.svg");
    let plain = directory.path().join("script");
    std::fs::write(&image, SVG).unwrap();
    std::fs::write(&dirty_svg, SVG).unwrap();
    std::fs::write(&plain, "# no outline").unwrap();
    let draft = format!("{SVG}\n<!-- draft -->");
    Store::open(database.clone())
        .unwrap()
        .save(&Snapshot {
            roots: Vec::new(),
            active: 2,
            documents: vec![
                DocumentSnapshot::Text(editor::RecoverySnapshot {
                    path: Some(dirty_svg),
                    name: "draft.svg".into(),
                    contents: Some(Rope::from_str(&draft)),
                    baseline: Some(Rope::from_str(SVG)),
                    comments: None,
                    dirty: true,
                    cursor: 0,
                    anchor: 0,
                    source_mode: false,
                    scroll: None,
                    outline_folds: Default::default(),
                }),
                DocumentSnapshot::file_reference(&plain, Default::default()),
                DocumentSnapshot::file_reference(&image, Default::default()),
            ],
            auxiliary: Default::default(),
        })
        .unwrap();
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::with_session(Vec::new(), Ok(database), window, cx)
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("image-preview").is_some());
    visual.update(|window, cx| {
        let workspace = workspace.read(cx);
        let snapshot = workspace.session_snapshot(window, cx).unwrap();
        assert_eq!(snapshot.active, 2);
        assert!(
            snapshot.documents[2] == DocumentSnapshot::file_reference(&image, Default::default())
        );
        let draft_editor = workspace.tabs[0].editor.text().unwrap().read(cx);
        assert!(draft_editor.is_dirty());
        assert_eq!(
            draft_editor
                .recovery_snapshot()
                .unwrap()
                .contents
                .unwrap()
                .to_string(),
            draft,
        );
        let plain_editor = workspace.tabs[1].editor.text().unwrap().read(cx);
        assert!(plain_editor.is_source_mode());
        assert!(!plain_editor.is_markdown());
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn closing_multicursor_document_releases_editor(cx: &mut TestAppContext) {
    // Opt in to repeated 100k-row runs and RSS samples in an isolated process.
    let large = std::env::var_os("NOTE_CLOSE_MEMORY").is_some();
    let sample = |stage: &str| {
        if large && let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status
                .lines()
                .filter(|s| s.starts_with("VmRSS:") || s.starts_with("RssAnon:"))
            {
                println!("close_mem {stage} {line}");
            }
        }
    };
    let directory = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(directory.path().join("settings.json"), cx);
        settings::update(cx, |s| s.vim_mode = true);
    });
    let path = directory.path().join("large.md");
    let rows = if large { 100_000 } else { 256 };
    let line = "fdsdfsafdsafafsafdsaffdsafsafdsaffdsafsafdsaffdsafsafdsafssssfdsfsfsffdsad  ";
    std::fs::write(&path, vec![line; rows].join("\n")).unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));
    visual.simulate_resize(size(px(1000.), px(760.)));
    sample("empty");
    for _ in 0..if large { 3 } else { 1 } {
        workspace.update_in(visual, |w, window, cx| {
            w.open_path(path.clone(), window, cx)
        });
        visual.run_until_parked();
        let editor = workspace.read_with(visual, |w, _| w.tabs[0].editor.text().unwrap().clone());
        let deadline = Instant::now() + Duration::from_secs(10);
        editor.update(visual, |e, cx| e.restore_view(0, 0, false, cx));
        while !editor.update_in(visual, |e, window, cx| {
            e.bounds_for_range(0..0, Default::default(), window, cx)
                .is_some()
        }) {
            assert!(Instant::now() < deadline, "waiting for editor");
            std::thread::sleep(Duration::from_millis(5));
            visual.executor().advance_clock(Duration::from_millis(40));
            visual.run_until_parked();
        }
        let weak = editor.downgrade();
        drop(editor);
        sample("opened");
        visual.simulate_keystrokes("escape v i p g shift-a");
        let rounds = if large { 12 } else { 2 };
        for i in 0..rounds {
            if i != 0 {
                visual.simulate_keystrokes(if i % 2 == 1 { "shift-i" } else { "shift-a" });
            }
            visual.simulate_keystrokes("z z z z z z escape");
            visual.run_until_parked();
        }
        workspace.read_with(visual, |w, cx| {
            let editor = w.tabs[0].editor.text().unwrap().read(cx);
            assert_eq!(
                editor.markdown_snapshot().unwrap().rope.len_bytes(),
                (line.len() + 1 + 6 * rounds) * rows - 1
            );
        });
        sample("edited");
        visual.simulate_keystrokes("escape");
        workspace.update_in(visual, |w, window, cx| w.close_tab(w.active, window, cx));
        visual.simulate_prompt_answer(i18n::t!("files.discard"));
        visual.run_until_parked();
        workspace.read_with(visual, |w, _| assert!(w.tabs.is_empty()));
        sample("closed");
        assert!(weak.upgrade().is_none(), "closed editor retained");
        if large {
            // Allow both the native parser and the GPUI timer to finish.
            for _ in 0..10 {
                std::thread::sleep(Duration::from_millis(100));
                visual.executor().advance_clock(Duration::from_millis(100));
                visual.run_until_parked();
            }
            sample("settled");
        }
    }
}
