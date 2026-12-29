use super::Workspace;
use super::file_open_tests::wait_for_outline_heading;
use crate::document_view::DocumentView;
use gpui::{
    EntityInputHandler, MouseButton, MouseDownEvent, TestAppContext, VisualTestContext, point, px,
};
use std::time::{Duration, Instant};

const FIXTURE: &str = include_str!("../../../tests/fixtures/drawings/basic.excalidraw");

#[gpui::test]
fn routes_obsidian_drawing_before_markdown(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diagram.excalidraw.md");
    let scene =
        drawing::excalidraw::decode(FIXTURE.as_bytes(), drawing::Limits::default()).unwrap();
    drawing::persistence::save(&scene, &path, drawing::Limits::default()).unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![path], window, cx));
    visual.run_until_parked();
    workspace.read_with(visual, |w, cx| {
        assert!(matches!(w.tabs[0].editor, DocumentView::Drawing(_)));
        assert!(!w.is_dirty(cx));
    });
    assert!(visual.debug_bounds("drawing-editor").is_some());
}

#[gpui::test]
fn imported_font_and_grid_open_without_rewriting_the_scene(cx: &mut TestAppContext) {
    cx.update(|cx| {
        theme::init(cx);
        crate::install_prompt_renderer(cx);
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("custom-font.excalidraw");
    let mut drawing: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    drawing["elements"][3]["fontFamily"] = serde_json::json!(999);
    drawing["appState"]["gridModeEnabled"] = true.into();
    let original = serde_json::to_vec(&drawing).unwrap();
    std::fs::write(&path, &original).unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![path.clone()], window, cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("prompt-content").is_none());
    assert!(visual.debug_bounds("drawing-editor").is_some());
    workspace.read_with(visual, |w, cx| assert!(!w.is_dirty(cx)));
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[gpui::test]
fn unsupported_drawing_uses_the_shared_file_open_prompt(cx: &mut TestAppContext) {
    cx.update(|cx| {
        theme::init(cx);
        crate::install_prompt_renderer(cx);
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unsupported.excalidraw");
    let mut drawing: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    drawing["elements"][3]["type"] = serde_json::json!("future-element");
    let original = serde_json::to_vec(&drawing).unwrap();
    std::fs::write(&path, &original).unwrap();
    let (_, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![path.clone()], window, cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("prompt-content").is_some());
    assert!(visual.debug_bounds("drawing-notice").is_none());
    visual.simulate_keystrokes("enter ctrl-s");
    visual.run_until_parked();
    assert!(visual.debug_bounds("prompt-content").is_none());
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[gpui::test]
fn status_bar_zoom_controls_the_active_drawing(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
    assert!(visual.debug_bounds("drawing-zoom").is_none());
    workspace.update_in(visual, |w, window, cx| w.add_drawing(None, window, cx));
    visual.simulate_resize(gpui::size(px(1000.), px(700.)));
    let trigger = visual.debug_bounds("drawing-zoom").unwrap();
    assert!(
        visual
            .debug_bounds("status-bar")
            .unwrap()
            .contains(&trigger.center())
    );
    assert!(visual.debug_bounds("drawing-document-controls").is_none());
    let click = |visual: &mut VisualTestContext, id| {
        let center = visual.debug_bounds(id).unwrap().center();
        visual.simulate_click(center, Default::default());
    };
    click(visual, "drawing-zoom");
    let menu = visual.debug_bounds("drawing-navigation-popup").unwrap();
    assert!(menu.bottom() <= trigger.top());
    assert!(menu.left() < trigger.right() && trigger.left() < menu.right());
    click(visual, "drawing-fit-selection"); // No selection: the menu stays open.
    for id in ["drawing-fit", "drawing-zoom-out", "drawing-reset-zoom"] {
        assert!(visual.debug_bounds(id).is_some());
    }
    click(visual, "drawing-zoom-in");
    assert!(visual.debug_bounds("drawing-navigation-popup").is_none());
    visual.update(|window, cx| {
        let drawing = workspace.read(cx).active_drawing().unwrap().read(cx);
        assert_eq!(
            drawing.recovery_snapshot(window).unwrap().viewport.zoom,
            1.25
        );
        assert!(!drawing.is_dirty());
    });
    click(visual, "drawing-zoom");
    click(visual, "drawing-zoom");
    assert!(visual.debug_bounds("drawing-navigation-popup").is_none());
    click(visual, "drawing-zoom");
    visual.simulate_keystrokes("escape");
    assert!(visual.debug_bounds("drawing-navigation-popup").is_none());
    visual.simulate_keystrokes("ctrl-tab");
    assert!(visual.debug_bounds("drawing-zoom").is_none());
}

#[gpui::test]
fn sticky_vim_status_lives_in_the_workspace_status_bar(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sticky.excalidraw");
    std::fs::write(
        &path,
        include_bytes!("../../../tests/fixtures/drawings/markdown-sticky.excalidraw"),
    )
    .unwrap();
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![path], window, cx));
    visual.simulate_resize(gpui::size(px(1100.), px(900.)));
    visual.run_until_parked();
    assert!(visual.debug_bounds("status-bar-summary").is_none());

    let surface = visual.debug_bounds("drawing-surface").unwrap();
    visual.simulate_click(
        surface.origin + point(px(220.), px(160.)),
        Default::default(),
    );
    visual.simulate_keystrokes("enter");
    assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
    assert!(visual.debug_bounds("status-bar-summary").is_none());

    for (keys, mode) in [("f6", "NORMAL"), ("i", "INSERT"), ("escape", "NORMAL")] {
        visual.simulate_keystrokes(keys);
        let status = visual.debug_bounds("status-bar").unwrap();
        let summary = visual.debug_bounds("status-bar-summary").unwrap();
        assert!(status.contains(&summary.center()));
        assert!(visual.debug_bounds("sticky-markdown-message").is_none());
        workspace.read_with(visual, |w, cx| {
            let summary = w.tabs[0].editor.read(cx).status_summary(cx).unwrap();
            assert!(summary.starts_with(&format!("{mode} · ")), "{summary}");
        });
    }
    visual.simulate_keystrokes("f6");
    assert!(visual.debug_bounds("status-bar-summary").is_none());
    visual.simulate_keystrokes("f6 ctrl-enter");
    assert!(visual.debug_bounds("sticky-markdown-editor").is_none());
    assert!(visual.debug_bounds("status-bar-summary").is_none());
}

#[gpui::test]
fn sticky_images_and_mermaid_expand_in_the_workspace_viewer(cx: &mut TestAppContext) {
    cx.update(theme::init);
    for media in [
        "![Picture](sticky-image.svg)\n",
        "```mermaid\nflowchart LR\n  A --> B\n```\n",
    ] {
        let source = format!("Above\n\n{media}");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sticky.excalidraw");
        let markdown = dir.path().join("same-media.md");
        std::fs::write(&markdown, &source).unwrap();
        std::fs::write(
            dir.path().join("sticky-image.svg"),
            include_bytes!("../../../tests/fixtures/drawings/sticky-image.svg"),
        )
        .unwrap();
        let limits = drawing::Limits::default();
        let mut scene = drawing::excalidraw::decode(
            include_bytes!("../../../tests/fixtures/drawings/markdown-sticky.excalidraw"),
            limits,
        )
        .unwrap();
        scene.elements.truncate(2);
        let drawing::ElementKind::Text(text) = &mut scene.elements[1].kind else {
            unreachable!()
        };
        text.text.clone_from(&source);
        text.wrapped_text = None;
        drawing::persistence::save(&scene, &path, limits).unwrap();
        let (workspace, visual) = cx
            .add_window_view(|window, cx| Workspace::new(vec![markdown, path.clone()], window, cx));
        visual.simulate_resize(gpui::size(px(1200.), px(900.)));
        visual.run_until_parked();
        let board = visual.debug_bounds("drawing-surface").unwrap();
        visual.simulate_click(board.origin + point(px(220.), px(160.)), Default::default());
        visual.simulate_keystrokes("enter");
        let note = visual.debug_bounds("sticky-markdown-editor").unwrap();

        let expand_button = |visual: &mut VisualTestContext| {
            // The Markdown parser can finish on a native worker thread.
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                visual.run_until_parked();
                if let Some(bounds) = visual.debug_bounds("media.expand_preview") {
                    break bounds.center();
                }
                assert!(
                    Instant::now() < deadline,
                    "missing expand button for {media}"
                );
                visual.executor().advance_clock(Duration::from_millis(33));
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let expand = |visual: &mut VisualTestContext, expand| {
            visual.simulate_mouse_move(expand, None, Default::default());
            visual.simulate_click(expand, Default::default());
            visual.debug_bounds("mermaid-inspector-stage").unwrap()
        };
        let expand_at = expand_button(visual);
        visual.simulate_keystrokes("ctrl-enter");
        let preview_stage = expand(visual, expand_at);
        assert!(visual.debug_bounds("sticky-markdown-editor").is_none());
        let overlay = visual.debug_bounds("media-overlay").unwrap();
        assert!(overlay.contains(&visual.debug_bounds("title-bar").unwrap().center()));

        // Programmatic tab changes must also dismiss a viewer opened from an idle note.
        workspace.update_in(visual, |w, window, cx| w.activate(w.tabs[0].id, window, cx));
        workspace.update_in(visual, |w, window, cx| w.activate(w.tabs[1].id, window, cx));
        assert!(visual.debug_bounds("media-overlay").is_none());
        visual.simulate_keystrokes("enter");
        assert_eq!(visual.debug_bounds("sticky-markdown-editor"), Some(note));

        let expand_at = expand_button(visual);
        let stage = expand(visual, expand_at);
        assert_eq!(stage, preview_stage);
        assert!(stage.size.width > note.size.width);
        assert!(stage.size.height > note.size.height);
        assert_eq!(visual.debug_bounds("media-overlay"), Some(overlay));
        assert!(overlay.contains(&board.bottom_right()));

        visual.simulate_keystrokes("ctrl-= ctrl-shift-p ctrl-w ctrl-shift-tab");
        assert!(visual.debug_bounds("media-overlay").is_some());
        assert!(visual.debug_bounds("command-palette").is_none());
        workspace.read_with(visual, |workspace, _| {
            assert_eq!(workspace.tabs.len(), 2);
            assert_eq!(workspace.active, workspace.tabs[1].id);
        });
        let close = visual.debug_bounds("mermaid-close").unwrap().center();
        visual.simulate_click(close, Default::default());
        assert!(visual.debug_bounds("media-overlay").is_none());
        assert_eq!(visual.debug_bounds("sticky-markdown-editor"), Some(note));
        visual.simulate_input("Still editing: ");
        visual.simulate_keystrokes("ctrl-enter ctrl-s");
        visual.run_until_parked();
        let saved = drawing::excalidraw::decode(&std::fs::read(&path).unwrap(), limits).unwrap();
        assert!(matches!(
            &saved.elements[1].kind,
            drawing::ElementKind::Text(text) if text.text == format!("Still editing: {source}")
        ));

        visual.simulate_keystrokes("ctrl-shift-tab");
        let expand_at = expand_button(visual);
        assert_eq!(
            expand(visual, expand_at),
            stage,
            "same workspace viewer and bounds"
        );
        assert_eq!(visual.debug_bounds("media-overlay"), Some(overlay));
        visual.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
fn docked_sticky_text_properties_keep_markdown_editing(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sticky.excalidraw");
    std::fs::write(
        &path,
        include_bytes!("../../../tests/fixtures/drawings/markdown-sticky.excalidraw"),
    )
    .unwrap();
    let (_, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![path.clone()], window, cx));
    visual.simulate_resize(gpui::size(px(1200.), px(900.)));
    visual.run_until_parked();
    let surface = visual.debug_bounds("drawing-surface").unwrap();
    visual.simulate_click(
        surface.origin + point(px(220.), px(160.)),
        Default::default(),
    );
    visual.simulate_keystrokes("enter");
    for control in [
        "drawing-font-36",
        "drawing-opacity",
        "drawing-stroke-1",
        "drawing-fill-1",
    ] {
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
        let position = visual.debug_bounds(control).unwrap().center();
        visual.simulate_mouse_down(position, MouseButton::Left, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
        visual.simulate_mouse_up(position, MouseButton::Left, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
    }
    for (control, hex) in [("drawing-fill", "a5d8ff"), ("drawing-stroke", "1971c2")] {
        let position = visual.debug_bounds(control).unwrap().center();
        visual.simulate_click(position, Default::default());
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
        assert!(visual.debug_bounds("drawing-hex-input").is_some());
        visual.simulate_input(hex);
        visual.simulate_keystrokes("enter");
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
    }
    visual.simulate_keystrokes("ctrl-enter ctrl-s");
    visual.run_until_parked();
    let scene =
        drawing::excalidraw::decode(&std::fs::read(&path).unwrap(), drawing::Limits::default())
            .unwrap();
    let note = &scene.elements[0];
    let label = drawing::relations::label(&scene, &note.id).unwrap();
    assert_eq!(note.style.background_color, "#a5d8ff");
    assert_eq!(note.style.stroke_color, "#1971c2");
    assert_eq!(label.style.stroke_color, "#1971c2");
    assert_eq!(note.style.opacity, 100.);
    assert_eq!(label.style.opacity, 50.);
    assert!(matches!(&label.kind, drawing::ElementKind::Text(text)
        if text.options.base_font_size == Some(36.)));
}

#[gpui::test]
fn drawing_docks_its_tools_without_restyling_the_document_card(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diagram.excalidraw");
    std::fs::write(&path, FIXTURE).unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
        settings::update(cx, |s| {
            s.project_panel.dock = settings::PanelPosition::Left;
            s.outline_panel.dock = settings::PanelPosition::Right;
            s.drawing_tools_panel.dock = settings::PanelPosition::Right;
        });
    });
    let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
    visual.simulate_resize(gpui::size(px(1200.), px(800.)));
    visual.run_until_parked();
    assert!(visual.debug_bounds("toggle-drawing-tools").is_none());
    let outline = visual
        .debug_bounds("toggle-outline-panel")
        .unwrap()
        .center();
    visual.simulate_input("# Document");
    visual.simulate_click(outline, Default::default());
    wait_for_outline_heading(visual, true);

    let panes = [
        "document-group",
        "file-tabs",
        "project-panel",
        "outline-card",
    ];
    let pane_bounds = |visual: &mut gpui::VisualTestContext| {
        panes.map(|pane| {
            visual
                .debug_bounds(pane)
                .unwrap_or_else(|| panic!("{pane} should be visible"))
        })
    };
    for card_layout in [true, false] {
        visual.update(|_, cx| settings::update(cx, |s| s.interface.card_layout = card_layout));
        visual.run_until_parked();
        let markdown = pane_bounds(visual);
        let docks = workspace.read_with(visual, |w, _| w.docks.snapshot());
        workspace.update_in(visual, |w, window, cx| {
            w.open_path(path.clone(), window, cx);
        });
        visual.run_until_parked();

        assert!(visual.debug_bounds("toggle-outline-panel").is_none());
        assert!(visual.debug_bounds("outline-card").is_none());
        let group = visual.debug_bounds("document-group").unwrap();
        let tabs = visual.debug_bounds("file-tabs").unwrap();
        assert_eq!(group.left(), markdown[0].left());
        assert_eq!(group.top(), markdown[0].top());
        assert_eq!(group.bottom(), markdown[0].bottom());
        assert_eq!(visual.debug_bounds("project-panel").unwrap(), markdown[2]);
        let tools = visual.debug_bounds("drawing-tools-panel").unwrap();
        let canvas = visual.debug_bounds("drawing-surface").unwrap();
        let border = if card_layout { px(1.) } else { px(0.) };
        assert_eq!(
            tools.left(),
            group.right() + if card_layout { px(5.) } else { px(0.) }
        );
        assert_eq!(tools.top(), group.top());
        assert_eq!(tools.bottom(), group.bottom());
        let tools_header = visual.debug_bounds("drawing-tools-header").unwrap();
        assert_eq!(tools_header.top(), tabs.top());
        assert_eq!(tools_header.left(), tools.left() + px(1.));
        assert_eq!(tools_header.right(), tools.right() - px(1.));
        assert_eq!(canvas.left(), group.left() + border);
        assert_eq!(canvas.right(), group.right() - border);
        assert_eq!(canvas.top(), tabs.bottom());
        assert_eq!(canvas.bottom(), group.bottom() - px(1.));
        workspace.read_with(visual, |w, _| assert_eq!(w.docks.snapshot(), docks));
        visual.simulate_keystrokes("ctrl-shift-tab");
        assert!(visual.debug_bounds("drawing-surface").is_none());
        assert_eq!(pane_bounds(visual), markdown);
    }

    visual.simulate_keystrokes("ctrl-tab");
    visual.simulate_keystrokes("ctrl-a");
    let stroke = visual.debug_bounds("drawing-stroke").unwrap().center();
    visual.simulate_click(stroke, Default::default());
    assert!(visual.debug_bounds("drawing-color-popup").is_some());
    let palette = visual.debug_bounds("drawing-palette-4").unwrap().center();
    visual.simulate_click(palette, Default::default());
    assert!(visual.debug_bounds("drawing-color-popup").is_none());
    workspace.read_with(visual, |w, cx| {
        assert!(w.tabs[1].editor.read(cx).is_dirty())
    });

    let toggle = visual
        .debug_bounds("toggle-drawing-tools")
        .unwrap()
        .center();
    let group = visual.debug_bounds("document-group").unwrap();
    visual.simulate_click(toggle, Default::default());
    assert!(visual.debug_bounds("drawing-tools-panel").is_none());
    assert!(visual.debug_bounds("drawing-properties-compact").is_none());
    let expanded = visual.debug_bounds("document-group").unwrap();
    assert!(expanded.right() > group.right());
    assert_eq!(
        visual.debug_bounds("drawing-surface").unwrap().right(),
        expanded.right() - px(1.)
    );
    visual.simulate_click(toggle, Default::default());
    assert!(visual.debug_bounds("drawing-stroke").is_some());

    let toggle = visual
        .debug_bounds("toggle-project-panel")
        .unwrap()
        .center();
    visual.simulate_click(toggle, Default::default());
    assert!(visual.debug_bounds("project-panel").is_none());
    workspace.update_in(visual, |w, window, cx| w.activate(w.tabs[0].id, window, cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("drawing-surface").is_none());
    assert!(visual.debug_bounds("project-panel").is_none());
    assert!(visual.debug_bounds("outline-card").is_some());
    assert!(visual.debug_bounds("toggle-drawing-tools").is_none());
    visual.simulate_keystrokes("ctrl-a backspace");
    wait_for_outline_heading(visual, false);
    assert!(visual.debug_bounds("toggle-outline-panel").is_some());
    assert!(visual.debug_bounds("outline-card").is_some());
    assert!(visual.debug_bounds("pane-divider").is_some());
    assert!(visual.debug_bounds("drawing-tools-panel").is_none());
}

#[gpui::test]
fn docked_stroke_picker_preserves_bound_text_editing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diagram.excalidraw");
    std::fs::write(&path, FIXTURE).unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(dir.path().join("settings.json"), cx);
    });
    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![path.clone()], window, cx));
    visual.simulate_resize(gpui::size(px(1200.), px(800.)));
    visual.run_until_parked();
    let position =
        visual.debug_bounds("drawing-surface").unwrap().origin + point(px(412.), px(262.));
    let double_click = |visual: &mut gpui::VisualTestContext| {
        visual.simulate_click(position, Default::default());
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 2,
            ..Default::default()
        });
        visual.simulate_mouse_up(position, MouseButton::Left, Default::default());
        visual.run_until_parked();
    };
    double_click(visual);
    let header = visual
        .debug_bounds("drawing-tools-header")
        .unwrap()
        .center();
    let panel = visual.debug_bounds("drawing-tools-panel").unwrap();
    let blank = point(panel.center().x, panel.bottom() - px(10.));
    for position in [header, blank] {
        for button in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            visual.simulate_mouse_down(position, button, Default::default());
            visual.run_until_parked();
            workspace.update_in(visual, |w, window, cx| {
                assert!(
                    w.active_drawing()
                        .unwrap()
                        .read(cx)
                        .focus_handle()
                        .is_focused(window)
                );
            });
            visual.simulate_mouse_up(position, button, Default::default());
            visual.run_until_parked();
        }
    }
    // Change the preset on a new, still-empty label before typing anything.
    assert!(visual.debug_bounds("drawing-fill").is_none());
    let red = visual.debug_bounds("drawing-stroke-1").unwrap().center();
    visual.simulate_mouse_down(red, MouseButton::Left, Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("drawing-fill").is_none());
    visual.simulate_mouse_up(red, MouseButton::Left, Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("drawing-fill").is_none());
    visual.simulate_input("Label");
    visual.simulate_keystrokes("escape");
    double_click(visual);
    assert!(visual.debug_bounds("drawing-fill").is_none());
    let stroke = visual.debug_bounds("drawing-stroke").unwrap().center();
    visual.simulate_click(stroke, Default::default());
    assert!(visual.debug_bounds("drawing-hex-input").is_some());
    visual.simulate_input("8844aa");
    visual.simulate_keystrokes("enter");
    assert!(visual.debug_bounds("drawing-fill").is_none());
    for control in ["drawing-font-28", "drawing-align-left", "drawing-opacity"] {
        let position = visual.debug_bounds(control).unwrap().center();
        visual.simulate_mouse_down(position, MouseButton::Left, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("drawing-fill").is_none());
        visual.simulate_mouse_up(position, MouseButton::Left, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("drawing-fill").is_none());
    }
    visual.simulate_keystrokes("end");
    visual.simulate_input(" edited");
    visual.simulate_keystrokes("escape ctrl-s");
    visual.run_until_parked();
    let scene =
        drawing::excalidraw::decode(&std::fs::read(&path).unwrap(), drawing::Limits::default())
            .unwrap();
    assert_eq!(scene.elements[0].style.stroke_color, "#1971c2");
    assert_eq!(scene.elements[0].style.opacity, 100.);
    let label = drawing::relations::label(&scene, "basic-rectangle").unwrap();
    assert_eq!(label.style.stroke_color, "#8844aa");
    assert_eq!(label.style.opacity, 50.);
    assert!(matches!(&label.kind, drawing::ElementKind::Text(text)
        if text.text == "Label edited" && text.align == drawing::TextAlign::Left && text.font_size == 28.));
}

#[gpui::test]
fn drawing_tools_use_the_shared_dock_menu_and_resize_handle(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let settings_path = dir.path().join("settings.json");
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(settings_path.clone(), cx);
    });
    let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
    workspace.update_in(visual, |w, window, cx| w.add_drawing(None, window, cx));
    visual.simulate_resize(gpui::size(px(1200.), px(800.)));
    visual.run_until_parked();
    let tools = visual.debug_bounds("drawing-tools-panel").unwrap();
    let group = visual.debug_bounds("document-group").unwrap();
    assert!(tools.right() < group.left());
    assert!(visual.debug_bounds("project-panel").is_none());
    let left_width = visual.debug_bounds("left-dock").unwrap().size.width;

    let toggle = visual
        .debug_bounds("toggle-drawing-tools")
        .unwrap()
        .center();
    visual.simulate_mouse_down(toggle, MouseButton::Right, Default::default());
    visual.simulate_mouse_up(toggle, MouseButton::Right, Default::default());
    let move_right = visual.debug_bounds("move-panel-right").unwrap().center();
    visual.simulate_click(move_right, Default::default());
    assert!(visual.debug_bounds("panel-position-menu").is_none());
    let right = visual.debug_bounds("drawing-tools-panel").unwrap();
    let group = visual.debug_bounds("document-group").unwrap();
    assert!(right.left() > group.right());
    let right_width = visual.debug_bounds("right-dock").unwrap().size.width;
    assert_eq!(
        visual.debug_bounds("left-dock").unwrap().size.width,
        left_width
    );
    assert!(visual.debug_bounds("project-panel").unwrap().right() < group.left());
    let settings_json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(settings_path).unwrap()).unwrap();
    assert_eq!(settings_json["drawing_tools_panel"]["dock"], "right");

    let divider = visual
        .debug_bounds("drawing-tools-divider")
        .unwrap()
        .center();
    let end = divider - point(px(40.), px(0.));
    visual.simulate_mouse_down(divider, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    let resized = visual.debug_bounds("drawing-tools-panel").unwrap();
    assert_eq!(resized.size.width, right.size.width + px(40.));
    visual.simulate_keystrokes("ctrl-shift-tab");
    assert!(visual.debug_bounds("comments-card").is_some());
    assert_eq!(
        visual.debug_bounds("right-dock").unwrap().size.width,
        right_width + px(40.)
    );
    assert_eq!(
        visual.debug_bounds("left-dock").unwrap().size.width,
        left_width
    );
    visual.simulate_keystrokes("ctrl-tab");
    let toggle = visual
        .debug_bounds("toggle-drawing-tools")
        .unwrap()
        .center();
    assert!(toggle.x > group.right());
    visual.simulate_click(toggle, Default::default());
    assert!(visual.debug_bounds("drawing-tools-divider").is_none());
    visual.simulate_keystrokes("ctrl-shift-tab");
    assert!(visual.debug_bounds("right-dock").is_none());
    assert!(visual.debug_bounds("left-dock").is_some());
    visual.simulate_keystrokes("ctrl-tab");
    assert!(visual.debug_bounds("right-dock").is_none());
    visual.simulate_click(toggle, Default::default());
    assert_eq!(visual.debug_bounds("drawing-tools-panel").unwrap(), resized);

    visual.simulate_mouse_down(toggle, MouseButton::Right, Default::default());
    visual.simulate_mouse_up(toggle, MouseButton::Right, Default::default());
    let move_left = visual.debug_bounds("move-panel-left").unwrap().center();
    visual.simulate_click(move_left, Default::default());
    let left = visual.debug_bounds("drawing-tools-panel").unwrap();
    assert_eq!(left.size.width, tools.size.width);
    assert!(left.right() < visual.debug_bounds("document-group").unwrap().left());
    assert!(visual.debug_bounds("project-panel").is_none());

    let project = visual
        .debug_bounds("toggle-project-panel")
        .unwrap()
        .center();
    visual.simulate_click(project, Default::default());
    assert!(visual.debug_bounds("project-panel").is_some());
    assert!(visual.debug_bounds("drawing-tools-panel").is_none());
}

#[gpui::test]
fn drawing_navigation_respects_right_dock_and_open_folder_reveals_it(cx: &mut TestAppContext) {
    let config = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(config.path().join("settings.json"), cx);
    });
    let folder = tempfile::tempdir().unwrap();
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        let mut w = Workspace::new(Vec::new(), window, cx);
        w.add_drawing(None, window, cx);
        w
    });
    visual.update(|_, cx| {
        settings::update(cx, |s| {
            s.project_panel.dock = settings::PanelPosition::Right
        });
    });
    visual.simulate_resize(gpui::size(px(1200.), px(800.)));
    visual.run_until_parked();
    assert!(visual.debug_bounds("right-dock").is_some());
    let toggle = visual
        .debug_bounds("toggle-project-panel")
        .unwrap()
        .center();
    visual.simulate_click(toggle, Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("right-dock").is_none());
    workspace.update(visual, |w, cx| w.add_folder(folder.path().to_owned(), cx));
    visual.run_until_parked();
    let dock = visual.debug_bounds("right-dock").unwrap();
    let canvas = visual.debug_bounds("drawing-surface").unwrap();
    assert!(dock.left() >= canvas.right());
    assert!(visual.debug_bounds("drawing-tools-panel").unwrap().right() <= canvas.left());
}

#[gpui::test]
fn routes_drawing_files_deduplicates_paths_and_preserves_markdown(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let drawing = dir.path().join("diagram.excalidraw");
    let markdown = dir.path().join("note.md");
    std::fs::write(&drawing, FIXTURE).unwrap();
    std::fs::write(&markdown, "# Markdown").unwrap();
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        Workspace::new(vec![markdown, drawing.clone(), drawing.clone()], window, cx)
    });
    visual.run_until_parked();
    workspace.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 2);
        assert!(w.tabs[0].editor.text().unwrap().read(cx).is_markdown());
        assert!(matches!(w.tabs[1].editor, DocumentView::Drawing(_)));
        assert!(!w.is_dirty(cx));
    });
    assert!(visual.debug_bounds("drawing-editor").is_some());
    visual.simulate_keystrokes("ctrl-shift-tab");
    assert!(visual.debug_bounds("drawing-editor").is_none());
    visual.simulate_input("unchanged drawing");
    visual.simulate_keystrokes("ctrl-tab");
    workspace.read_with(visual, |w, cx| {
        assert!(w.tabs[0].editor.read(cx).is_dirty());
        assert!(!w.tabs[1].editor.read(cx).is_dirty());
    });
}

#[gpui::test]
fn frame_preview_edits_the_reference_and_opens_the_original_drawing(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let drawing = dir.path().join("my drawing.excalidraw");
    let note = dir.path().join("note.md");
    let limits = drawing::Limits::default();
    let mut scene = drawing::excalidraw::decode(FIXTURE.as_bytes(), limits).unwrap();
    scene.elements.push(drawing::frames::new(
        "main-frame".into(),
        drawing::Geometry {
            x: 290.,
            y: 160.,
            width: 180.,
            height: 140.,
        },
    ));
    drawing::frames::capture(&mut scene, "main-frame");
    for element in &mut scene.elements {
        element.metadata.index = None;
    }
    drawing::persistence::save(&scene, &drawing, limits).unwrap();
    let drawing = super::canonical_path(drawing);
    let source = "![[./my%20drawing.excalidraw#frame=main-frame|180x140]]\nafter\n";
    std::fs::write(&note, source).unwrap();

    let (workspace, visual) =
        cx.add_window_view(|window, cx| Workspace::new(vec![note], window, cx));
    visual.simulate_resize(gpui::size(px(1100.), px(760.)));
    visual.run_until_parked();
    for _ in 0..2 {
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(40));
        visual.run_until_parked();
    }

    // The first preview has the embed's explicit size, centered below the
    // image row's 8 px spacing and 12 px content padding.
    let surface = visual.debug_bounds("document-surface").unwrap();
    let controls = media::PreviewControls {
        bounds: gpui::Bounds::new(
            point(surface.center().x - px(90.), surface.top() + px(20.)),
            gpui::size(px(180.), px(140.)),
        ),
        open: media::PreviewOpen::Drawing,
        backdrop: true,
        ui_scale: 1.,
    };
    let edit = controls.button_bounds(media::PreviewButton::Edit).center();
    let open = controls.button_bounds(media::PreviewButton::Open).center();
    let note_contents = |visual: &mut gpui::VisualTestContext| {
        visual.update(|window, cx| {
            let editor = workspace.read(cx).tabs[0].editor.text().unwrap().clone();
            editor.update(cx, |editor, cx| {
                editor
                    .text_for_range(0..usize::MAX, &mut None, window, cx)
                    .unwrap()
            })
        })
    };

    visual.simulate_mouse_move(edit, None, Default::default());
    visual.simulate_click(edit, Default::default());
    workspace.read_with(visual, |w, _| {
        assert_eq!(w.tabs.len(), 1);
        assert_eq!(w.active, w.tabs[0].id);
    });
    assert_eq!(note_contents(visual), source);
    visual.simulate_input("x");
    assert_eq!(note_contents(visual), format!("x{source}"));
    visual.simulate_keystrokes("ctrl-z ctrl-end");
    assert_eq!(note_contents(visual), source);

    for _ in 0..2 {
        visual.simulate_mouse_move(open, None, Default::default());
        visual.simulate_click(open, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("drawing-editor").is_some());
        assert!(visual.debug_bounds("media-overlay").is_none());
        workspace.read_with(visual, |w, cx| {
            assert_eq!(w.tabs.len(), 2);
            assert_eq!(w.active, w.tabs[1].id);
            let editor = w.tabs[1].editor.drawing().unwrap().read(cx);
            assert_eq!(editor.path(), Some(drawing.as_path()));
        });
        visual.simulate_keystrokes("ctrl-shift-tab");
    }
    assert_eq!(note_contents(visual), source);
    visual.update(|window, _| window.remove_window());
}

#[gpui::test]
fn copy_frame_from_whiteboard_and_paste_into_markdown(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let drawing = dir.path().join("my drawing.excalidraw");
    let markdown = dir.path().join("note.md");
    std::fs::write(&drawing, FIXTURE).unwrap();
    std::fs::write(&markdown, "Notes\n").unwrap();
    let (workspace, visual) = cx
        .add_window_view(|window, cx| Workspace::new(vec![markdown, drawing.clone()], window, cx));
    visual.simulate_resize(gpui::size(px(1200.), px(900.)));
    visual.run_until_parked();
    let surface = visual.debug_bounds("drawing-surface").unwrap();
    let start = surface.origin + point(px(312.), px(182.));
    let end = start + point(px(210.), px(140.));
    visual.simulate_keystrokes("f");
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    visual.simulate_keystrokes("ctrl-c");
    let frame_id = visual.update(|_, cx| {
        let item = cx.read_from_clipboard().unwrap();
        let copied = drawing::excalidraw::decode_clipboard(
            item.text().unwrap().as_bytes(),
            drawing::Limits::default(),
        )
        .unwrap();
        let frame = copied.elements.iter().find(|e| e.is_frame()).unwrap();
        assert_eq!(copied.elements.len(), 2);
        assert_eq!(copied.elements[0].frame_id(), Some(frame.id.as_str()));
        frame.id.clone()
    });

    visual.simulate_keystrokes("ctrl-tab ctrl-end ctrl-v");
    visual.run_until_parked();
    visual.update(|window, cx| {
        let w = workspace.read(cx);
        assert_eq!(w.active, w.tabs[0].id);
        let editor = w.tabs[0].editor.text().unwrap().clone();
        let drawing = w.tabs[1].editor.drawing().unwrap().clone();
        assert!(drawing.read(cx).is_dirty());
        editor.update(cx, |editor, cx| {
            assert_eq!(
                editor.text_for_range(0..usize::MAX, &mut None, window, cx),
                Some(format!(
                    "Notes\n![[./my%20drawing.excalidraw#frame={frame_id}]]\n"
                ))
            );
            assert_eq!(
                editor.drawing_dependencies(),
                vec![drawing.read(cx).path().unwrap()]
            );
        });
    });
    assert_eq!(std::fs::read_to_string(drawing).unwrap(), FIXTURE);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[gpui::test]
fn session_close_checkpoints_dirty_drawing_before_removing_window(cx: &mut TestAppContext) {
    cx.update(|cx| {
        theme::init(cx);
        crate::install_prompt_renderer(cx);
    });
    let dir = tempfile::tempdir().unwrap();
    let drawing = dir.path().join("diagram.excalidraw");
    std::fs::write(&drawing, FIXTURE).unwrap();
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_session(
            vec![drawing],
            Ok(dir.path().join("session.sqlite")),
            window,
            cx,
        );
        workspace.onboarding_completed = true;
        workspace.focus_workspace(window, cx);
        workspace
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("ctrl-a right");
    workspace.read_with(visual, |w, cx| assert!(w.is_dirty(cx)));
    workspace.update_in(visual, |w, window, cx| w.request_close(window, cx));
    assert!(visual.debug_bounds("prompt-content").is_none());
    workspace.read_with(visual, |w, _| {
        assert!(matches!(w.session_exit, Some(super::SessionExit::Close)))
    });
    visual
        .executor()
        .advance_clock(std::time::Duration::from_secs(1));
    visual.run_until_parked();
    drop(workspace);
    visual
        .executor()
        .advance_clock(std::time::Duration::from_secs(1));
    visual.run_until_parked();
    let store = super::session::Store::open(dir.path().join("session.sqlite")).unwrap();
    let snapshot = store.load().unwrap().unwrap();
    let super::session::DocumentSnapshot::Drawing(drawing) = &snapshot.documents[0] else {
        panic!("expected drawing recovery");
    };
    assert!(drawing.dirty);
    assert!(drawing.contents.is_some());
    assert!(drawing.baseline.is_some());
}

#[gpui::test]
fn unsaved_text_draft_is_protected_and_discarding_tab_does_not_close_window(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        theme::init(cx);
        crate::install_prompt_renderer(cx);
    });
    let (workspace, visual) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(Vec::new(), window, cx);
        workspace.add_drawing(None, window, cx);
        workspace
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("t");
    let bounds = visual.debug_bounds("drawing-surface").unwrap();
    visual.simulate_click(
        bounds.origin + point(px(300.), px(100.)),
        Default::default(),
    );
    visual.simulate_input("尚未提交的文字");
    visual.simulate_keystrokes("ctrl-w");
    assert!(visual.debug_bounds("prompt-content").is_some());
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    workspace.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 1);
        assert!(w.is_dirty(cx));
    });
    visual.simulate_keystrokes("ctrl-w");
    let discard = visual.debug_bounds("prompt-answer-1").unwrap().center();
    visual.simulate_click(discard, Default::default());
    visual.run_until_parked();
    workspace.read_with(visual, |w, _| assert!(w.tabs.is_empty()));
}

#[gpui::test]
fn drawing_save_as_assigns_path_after_success(cx: &mut TestAppContext) {
    cx.update(theme::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved.excalidraw");
    let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
    assert!(visual.debug_bounds("new-drawing").is_none());
    workspace.update_in(visual, |w, window, cx| w.add_drawing(None, window, cx));
    assert!(visual.debug_bounds("drawing-surface").is_some());
    assert!(visual.debug_bounds("drawing-document-menu").is_none());
    visual.simulate_keystrokes("ctrl-s");
    visual.simulate_new_path_selection(|_| Some(path.clone()));
    visual.run_until_parked();
    workspace.read_with(visual, |w, cx| {
        assert_eq!(w.tabs.len(), 2);
        assert_eq!(w.tabs[1].editor.read(cx).path(), Some(path.as_path()));
        assert!(!w.tabs[1].editor.read(cx).is_dirty());
    });
    workspace.update_in(visual, |w, window, cx| w.open_path(path, window, cx));
    workspace.read_with(visual, |w, _| assert_eq!(w.tabs.len(), 2));
}
