//! Reuse the document editor without giving an embedded buffer file ownership.
use super::*;
use ::media::PreviewButton;
use drawing_ui::markdown::{MarkdownContent, MarkdownProvider, MediaOverlay, PreviewClick};
use std::{borrow::Cow, cell::RefCell, rc::Rc};

pub(crate) struct Embedded {
    pub editable: bool,
    zoom: f64,
    font_size: Option<f64>,
    paper: Option<u32>,
    ink: Option<u32>,
    initial_caret: Option<Point<Pixels>>,
    canvas_bounds: Option<Bounds<Pixels>>,
    palette: RefCell<Option<(theme::Theme, theme::Theme)>>,
    code_palette: RefCell<Option<(theme::Theme, theme::Theme)>>,
    source: Rc<RefCell<String>>,
}

impl Embedded {
    pub(super) fn typography_scale(&self, base_font_size: u8) -> f64 {
        self.zoom
            * self
                .font_size
                .map_or(1., |size| size / f64::from(base_font_size.max(1)))
    }
}

struct Content {
    editor: Entity<Editor>,
    source: Rc<RefCell<String>>,
    _refresh: Subscription,
}

/// Called by the composition root, not by either side of the drawing/editor
/// dependency. A single factory supplies both interactive and read-only views.
pub fn install(cx: &mut App) {
    cx.set_global(MarkdownProvider(|source, path, editable, cx| {
        let snapshot = Rc::new(RefCell::new(source.to_owned()));
        let editor = cx.new(|cx| {
            let mut editor = Editor::with_contents(None, source, cx);
            editor.path = path;
            editor.source_mode = false;
            editor.vim.set_mode(sticky_vim_mode(editable, cx));
            editor.panes.workspace_managed = true;
            editor.panes.outline_visible = false;
            editor.embedded = Some(Embedded {
                editable,
                zoom: 1.,
                font_size: None,
                paper: None,
                ink: None,
                initial_caret: None,
                canvas_bounds: None,
                palette: RefCell::new(None),
                code_palette: RefCell::new(None),
                source: snapshot.clone(),
            });
            editor.caret_reveal = None;
            editor
        });
        // Refresh the read-only canvas and workspace-owned UI as well.
        let refresh = cx.observe(&editor, |_, cx| cx.refresh_windows());
        Rc::new(Content {
            editor,
            source: snapshot,
            _refresh: refresh,
        })
    }));
}

fn sticky_vim_mode(editable: bool, cx: &App) -> Option<vim::Mode> {
    (editable && settings::get(cx).sticky_note_vim_mode).then_some(vim::Mode::Normal)
}

impl Editor {
    /// Code keeps the paper-aware palette, without the host's prose ink override.
    pub(crate) fn code_theme(&self, cx: &App) -> theme::Theme {
        let base = theme::theme(cx);
        let Some(embedded) = &self.embedded else {
            return base;
        };
        let Some(paper) = embedded.paper else {
            return base;
        };
        let mut cached = embedded.code_palette.borrow_mut();
        if let Some((previous, palette)) = *cached
            && previous == base
        {
            return palette;
        }
        let result = theme::on_paper(&base, paper);
        *cached = Some((base, result));
        result
    }

    pub(crate) fn document_theme(&self, cx: &App) -> theme::Theme {
        let base = theme::theme(cx);
        let Some(embedded) = &self.embedded else {
            return base;
        };
        let Some(_) = embedded.paper else {
            return base;
        };
        let mut cached = embedded.palette.borrow_mut();
        if let Some((previous, palette)) = *cached
            && previous == base
        {
            return palette;
        }
        let mut palette = self.code_theme(cx);
        if let Some(ink) = embedded.ink {
            palette.text = ink;
            palette.editor_text = ink;
            palette.caret = ink;
            palette.syntax.heading = ink;
            palette.syntax.bold = ink;
            palette.syntax.italic = ink;
        }
        *cached = Some((base, palette));
        palette
    }

    /// Sticky notes use the drawing's text format; standalone files keep the pasted whitespace.
    pub(super) fn normalized_paste_text<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if self.embedded.is_some() {
            ::drawing::Text::normalize_input(text)
        } else {
            text.into()
        }
    }

    pub(crate) fn publish_embedded(&self) {
        if let Some(embedded) = &self.embedded {
            *embedded.source.borrow_mut() = self.buffer.rope().to_string();
        }
    }

    pub(crate) fn embedded_read_only(&self) -> bool {
        self.embedded
            .as_ref()
            .is_some_and(|embedded| !embedded.editable)
    }

    pub(crate) fn embedded_zoom(&self) -> f64 {
        self.embedded.as_ref().map_or(1., |embedded| embedded.zoom)
    }

    pub(super) fn embedded_canvas_bounds(&self) -> Option<Bounds<Pixels>> {
        self.embedded.as_ref()?.canvas_bounds
    }

    /// Floating tools still anchor to the Markdown content, but fit the host.
    pub(super) fn popup_bounds(&self) -> Option<Bounds<Pixels>> {
        self.embedded_canvas_bounds().or(self.bounds)
    }

    pub(super) fn floating_popup(&self, popup: impl IntoElement) -> AnyElement {
        if self.embedded_canvas_bounds().is_some() {
            // The canvas layer is already deferred.
            popup.into_any_element()
        } else {
            deferred(popup).into_any_element()
        }
    }

    pub(crate) fn place_embedded_caret(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(embedded) = &mut self.embedded else {
            return;
        };
        let Some(position) = embedded.initial_caret.take() else {
            return;
        };
        // Hit-test what the user saw, before editing reveals Markdown markers.
        let editable = std::mem::replace(&mut embedded.editable, false);
        self.painted = self.layout_surface(bounds, window, cx);
        self.embedded.as_mut().unwrap().editable = editable;
        if let Some(hit) = self.mouse_hit(position) {
            self.move_cursor(hit.caret, false, cx);
        }
    }

    fn embedded_typography(&mut self, zoom: f64, cx: &App) {
        self.embedded.as_mut().unwrap().zoom = zoom;
        let typography = self.resolved_typography(cx);
        self.sync_media_fonts(&typography);
        if self.typography != typography {
            self.typography = typography;
            self.layout_width = None;
            self.painted.clear();
            self.scroll_heights
                .set_unit_height(self.line_height() as f64);
            self.scroll_heights.reset(self.buffer.rope().len_lines());
        }
    }
}

impl MarkdownContent for Content {
    fn view(&self) -> AnyView {
        self.editor.clone().into()
    }

    fn set_editable(&self, editable: bool, cx: &mut App) {
        self.editor.update(cx, |editor, cx| {
            let embedded = editor.embedded.as_mut().unwrap();
            if embedded.editable == editable {
                return;
            }
            embedded.editable = editable;
            embedded.initial_caret = None;
            embedded.canvas_bounds = None;
            editor.reconcile_preview_edit();
            // A sticky edit is one drawing transaction; the next session
            // must not undo it inside the Markdown buffer.
            editor.finish_vim_change();
            editor.vim = vim::Vim::default();
            editor.vim.set_mode(sticky_vim_mode(editable, cx));
            editor.vim_session = Default::default();
            editor.vim_yank = None;
            editor.clear_multi_cursor();
            editor.buffer.clear_history();
            editor.fence_history.clear();
            editor.cursor = 0;
            editor.anchor = 0;
            editor.top = 0;
            editor.column = 0;
            editor.top_offset = 0.;
            editor.pending_scroll = None;
            editor.caret_reveal = None;
            editor.marked = None;
            editor.code_language = None;
            editor.switch_fence_draft(None);
            editor.fence_completion = None;
            editor.dismiss_popups(cx);
            editor.dismiss_format_toolbar(cx);
            editor.table_selection = None;
            editor.table_drag = None;
            editor.selection_drag = None;
            editor.status = i18n::t!("status.ready").into();
            editor.painted.clear();
            cx.notify();
        });
    }

    fn set_zoom(&self, zoom: f64, cx: &mut App) {
        self.editor.update(cx, |editor, cx| {
            if editor.embedded.as_ref().unwrap().zoom != zoom {
                editor.embedded_typography(zoom, cx);
                cx.notify();
            }
        });
    }

    fn set_font_size(&self, font_size: f64, cx: &mut App) {
        self.editor.update(cx, |editor, cx| {
            let embedded = editor.embedded.as_mut().unwrap();
            if embedded.font_size != Some(font_size) {
                embedded.font_size = Some(font_size);
                let zoom = embedded.zoom;
                editor.embedded_typography(zoom, cx);
                editor.painted.clear();
                cx.notify();
            }
        });
    }

    fn set_paper_color(&self, color: u32, cx: &mut App) {
        self.editor.update(cx, |editor, cx| {
            let embedded = editor.embedded.as_mut().unwrap();
            if embedded.paper != Some(color) {
                embedded.paper = Some(color);
                *embedded.palette.get_mut() = None;
                *embedded.code_palette.get_mut() = None;
                editor.painted.clear();
                cx.notify();
            }
        });
    }

    fn set_text_color(&self, color: u32, cx: &mut App) {
        self.editor.update(cx, |editor, cx| {
            let embedded = editor.embedded.as_mut().unwrap();
            if embedded.ink != Some(color) {
                embedded.ink = Some(color);
                *embedded.palette.get_mut() = None;
                editor.painted.clear();
                cx.notify();
            }
        });
    }

    fn set_canvas_bounds(&self, bounds: Bounds<Pixels>, cx: &mut App) {
        self.editor.update(cx, |editor, cx| {
            let embedded = editor.embedded.as_mut().unwrap();
            if embedded.canvas_bounds != Some(bounds) {
                embedded.canvas_bounds = Some(bounds);
                editor.table_hover = None;
                cx.notify();
            }
        });
    }

    fn focus(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle()
    }

    fn caret_offset(&self, cx: &App) -> usize {
        let editor = self.editor.read(cx);
        editor.buffer.rope().char_to_byte(editor.cursor)
    }

    fn restore_caret(&self, offset: usize, cx: &mut App) {
        self.editor.update(cx, |editor, cx| {
            let rope = editor.buffer.rope();
            editor.cursor = rope.byte_to_char(offset.min(rope.len_bytes()));
            editor.anchor = editor.cursor;
            editor.reveal_cursor();
            cx.notify();
        });
    }

    fn place_initial_caret(&self, position: Point<Pixels>, cx: &mut App) {
        self.editor.update(cx, |editor, cx| {
            editor.embedded.as_mut().unwrap().initial_caret = Some(position);
            cx.notify();
        });
    }

    fn source(&self) -> String {
        self.source.borrow().clone()
    }

    fn composing(&self, cx: &App) -> bool {
        self.editor.read(cx).marked.is_some()
    }

    fn busy(&self, cx: &App) -> bool {
        self.editor.read(cx).image_paste.is_some()
    }

    fn status_summary(&self, cx: &App) -> Option<String> {
        let editor = self.editor.read(cx);
        let vim = editor.vim.mode().map(|_| editor.status_summary());
        let notice = (editor.status != i18n::t!("status.ready")).then_some(&editor.status);
        match (vim, notice) {
            (Some(vim), Some(notice)) => Some(format!("{vim} · {notice}")),
            (vim, notice) => vim.or_else(|| notice.cloned()),
        }
    }

    fn has_preview_control(&self, position: Point<Pixels>, cx: &App) -> bool {
        let editor = self.editor.read(cx);
        editor.task_at(position).is_some()
            || editor.code_copy_at(position).is_some()
            || editor.media_button_at(position).is_some()
    }

    fn click_preview_control(
        &self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<PreviewClick> {
        self.editor.update(cx, |editor, cx| {
            if let Some((bytes, marker)) = editor.task_at(position) {
                let mut source = self.source();
                source.replace_range(bytes, marker);
                return Some(PreviewClick::TaskToggled(source));
            }
            if let Some(lines) = editor.code_copy_at(position) {
                editor.copy_code(lines, cx);
                return Some(PreviewClick::Handled);
            }
            let (row, button) = editor.media_button_at(position)?;
            match button {
                PreviewButton::Open => {
                    row.preview_open_target()?.open(editor, window, cx);
                    Some(PreviewClick::Handled)
                }
                PreviewButton::Edit => {
                    let (block, byte) = editor.media_source(row)?;
                    let entity = cx.entity();
                    Some(PreviewClick::EditSource(Box::new(move |cx| {
                        entity.update(cx, |editor, cx| editor.begin_preview_edit(block, byte, cx));
                    })))
                }
            }
        })
    }

    fn media_overlay(&self, cx: &App) -> Option<MediaOverlay> {
        let view = self.editor.read(cx).inspector_view()?;
        let focus = view.read(cx).focus_handle(cx);
        Some(MediaOverlay {
            view: view.into(),
            focus,
        })
    }

    fn dismiss_media_overlay(&self, cx: &mut App) {
        self.editor.update(cx, Editor::dismiss_popups);
    }

    fn height(&self, width: f64, window: &mut Window, cx: &mut App) -> f64 {
        self.editor.update(cx, |editor, cx| {
            let zoom = editor.embedded.as_ref().unwrap().zoom;
            editor.embedded_typography(1., cx);
            editor.top = 0;
            editor.column = 0;
            editor.top_offset = 0.;
            editor.pending_scroll = None;
            editor.caret_reveal = None;
            editor.source_mode = false;
            editor.visible_rows = editor.buffer.rope().len_lines().min(8192);
            let editable = editor.embedded.as_ref().unwrap().editable;
            editor.embedded.as_mut().unwrap().editable = false;
            // Size the paper for what it will show after the draft closes.
            let preview_edit = editor.preview_edit.take();
            let bounds = Bounds::new(Point::default(), size(px(width as f32), px(100_000.)));
            let rows = editor.layout_surface(bounds, window, cx);
            editor.preview_edit = preview_edit;
            editor.embedded.as_mut().unwrap().editable = editable;
            editor.embedded_typography(zoom, cx);
            rows.iter()
                .map(|row| f32::from(row.bounds.bottom()) as f64)
                .fold(34., f64::max)
        })
    }

    fn paint(&self, bounds: Bounds<Pixels>, zoom: f64, window: &mut Window, cx: &mut App) {
        self.editor.update(cx, |editor, cx| {
            editor.embedded_typography(zoom, cx);
            // The host owns the paper color, both on canvas and in previews.
            // Only Markdown blocks with their own styling paint a background.
            editor.paint_surface(bounds, window, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, MarkdownProvider, install};
    use drawing_ui::DrawingEditor;
    use gpui::{
        AppContext, ClipboardItem, Global, IntoElement, Styled, TestAppContext, WeakEntity, point,
        px, size,
    };

    struct CapturedPreview {
        factory: MarkdownProvider,
        editor: Option<WeakEntity<Editor>>,
    }
    impl Global for CapturedPreview {}

    fn capture_preview(cx: &mut gpui::App) {
        install(cx);
        let factory = cx.global::<MarkdownProvider>().0;
        cx.set_global(CapturedPreview {
            factory: MarkdownProvider(factory),
            editor: None,
        });
        cx.set_global(MarkdownProvider(|source, path, editable, cx| {
            let factory = cx.global::<CapturedPreview>().factory.0;
            let content = factory(source, path, editable, cx);
            let editor = content.view().downcast::<Editor>().unwrap();
            cx.global_mut::<CapturedPreview>().editor = Some(editor.downgrade());
            content
        }));
    }

    #[gpui::test]
    fn idle_sticky_note_tasks_toggle_in_drawing_history(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(capture_preview);
        let (drawing, visual) = cx.add_window_view(|window, cx| {
            let drawing = DrawingEditor::new(None, window, cx);
            window.focus(&drawing.focus_handle(), cx);
            drawing
        });
        visual.simulate_resize(size(px(1100.), px(900.)));
        let origin = visual.debug_bounds("drawing-surface").unwrap().origin;
        visual.simulate_keystrokes("n");
        visual.simulate_click(origin + point(px(350.), px(200.)), Default::default());
        let source = "- [ ] 第一项\n- [ ] 第二项";
        visual.simulate_input(source);
        visual.simulate_keystrokes("escape");
        visual.simulate_click(origin + point(px(950.), px(700.)), Default::default());
        let target = visual.update(|_, cx| {
            let preview = cx
                .global::<CapturedPreview>()
                .editor
                .as_ref()
                .unwrap()
                .upgrade()
                .unwrap();
            let editor = preview.read(cx);
            assert!(editor.embedded_read_only());
            let row = &editor.painted[1];
            row.origin
                + point(
                    px(5.) - row.marker_width(),
                    px(row.layout.line_height() / 2.),
                )
        });
        let assert_source = |visual: &mut gpui::VisualTestContext, expected: &str| {
            assert!(visual.debug_bounds("sticky-markdown-editor").is_none());
            drawing.update_in(visual, |drawing, window, _| {
                let scene = drawing.recovery_snapshot(window).unwrap().contents.unwrap();
                let drawing::ElementKind::Text(label) = &scene.elements[1].kind else {
                    unreachable!()
                };
                assert_eq!(label.text, expected);
                assert_eq!(label.displayed(), expected);
            });
        };
        let checked = "- [ ] 第一项\n- [x] 第二项";
        visual.simulate_click(target, Default::default());
        assert_source(visual, checked);
        visual.simulate_keystrokes("ctrl-z");
        assert_source(visual, source);
        visual.simulate_keystrokes("ctrl-shift-z");
        assert_source(visual, checked);
        visual.simulate_click(target, Default::default());
        assert_source(visual, source);
    }

    #[gpui::test]
    fn idle_sticky_note_controls_copy_expand_and_open_source(cx: &mut TestAppContext) {
        use ::media::{PreviewButton, PreviewOpen};
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("sticky-image.svg"),
            include_bytes!("../../../tests/fixtures/drawings/sticky-image.svg"),
        )
        .unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |settings| {
                settings.preview_edit.triggers = settings::PreviewEditTriggers {
                    caret: false,
                    vim_i: false,
                    enter: false,
                    double_click: false,
                };
            });
            capture_preview(cx);
        });

        let code = "  let 中文 = 1;\n\n";
        let image = "![Picture](sticky-image.svg)";
        for (attachment, media_source, rotated) in [
            (image, image, false),
            (
                "```mermaid\nflowchart LR\n  A --> B\n```",
                "flowchart LR",
                true,
            ),
        ] {
            let source = format!("Above\n\n```rust\n{code}```\n\n{attachment}\n\nAfter\n");
            let limits = drawing::Limits::default();
            let mut scene = drawing::excalidraw::decode(
                include_bytes!("../../../tests/fixtures/drawings/markdown-sticky.excalidraw"),
                limits,
            )
            .unwrap();
            scene.elements.truncate(2);
            let drawing::ElementKind::Text(label) = &mut scene.elements[1].kind else {
                unreachable!()
            };
            label.text.clone_from(&source);
            label.wrapped_text = None;
            if rotated {
                // Imported notes can be rotated, but their Markdown remains screen-aligned.
                scene.elements[0].geometry.width = 760.;
                scene.elements[0].angle = std::f64::consts::FRAC_PI_2;
                drawing::relations::sync(&mut scene);
            }
            let path = dir.path().join("sticky.excalidraw");
            drawing::persistence::save(&scene, &path, limits).unwrap();
            let (drawing, visual) = cx.add_window_view(|window, cx| {
                let drawing = DrawingEditor::new(Some(path), window, cx);
                window.focus(&drawing.focus_handle(), cx);
                drawing
            });
            visual.simulate_resize(size(px(1100.), px(900.)));

            // Inspect the actual painted hit regions without entering the note.
            let deadline = Instant::now() + Duration::from_secs(3);
            let (editor, copy, expand, edit) = loop {
                visual.run_until_parked();
                if let Some(controls) = visual.update(|_, cx| {
                    let editor = cx.global::<CapturedPreview>().editor.as_ref()?.upgrade()?;
                    let markdown = editor.read(cx);
                    let copy = markdown
                        .painted
                        .iter()
                        .find_map(|row| row.code_copy_bounds(&markdown.typography.document))?;
                    let media = markdown.painted.iter().find_map(|row| {
                        row.diagram
                            .as_ref()
                            .map(|preview| preview.controls())
                            .or_else(|| row.image.as_ref().map(|image| image.controls()))
                    })?;
                    (media.open == PreviewOpen::Expand).then(|| {
                        (
                            editor,
                            copy.center(),
                            media.button_bounds(PreviewButton::Open).center(),
                            media.button_bounds(PreviewButton::Edit).center(),
                        )
                    })
                }) {
                    break controls;
                }
                assert!(
                    Instant::now() < deadline,
                    "missing controls for {attachment}"
                );
                visual.executor().advance_clock(Duration::from_millis(33));
                std::thread::sleep(Duration::from_millis(1));
            };

            if rotated {
                let board = visual.debug_bounds("drawing-surface").unwrap();
                let offset = copy - board.origin;
                let point = [f32::from(offset.x).into(), f32::from(offset.y).into()];
                assert!(
                    scene
                        .elements
                        .iter()
                        .all(|element| !drawing::geometry::hit(element, point, 5.)),
                    "the rendered button should be outside the rotated scene geometry"
                );
            }
            visual.simulate_mouse_move(copy, None, Default::default());
            visual.simulate_click(copy, Default::default());
            visual.update(|_, cx| {
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().as_deref(),
                    Some(code)
                );
                assert!(!drawing.read(cx).is_dirty());
            });
            // Copy should not even select the paper.
            visual.simulate_keystrokes("enter");
            assert!(visual.debug_bounds("sticky-markdown-editor").is_none());

            visual.simulate_mouse_move(expand, None, Default::default());
            visual.simulate_click(expand, Default::default());
            assert!(visual.debug_bounds("mermaid-inspector-stage").is_some());
            assert!(visual.debug_bounds("sticky-markdown-editor").is_none());
            visual.simulate_keystrokes("escape");
            assert!(visual.debug_bounds("media-overlay").is_none());
            visual.update(|window, cx| {
                assert!(drawing.read(cx).focus_handle().is_focused(window));
                assert!(!drawing.read(cx).is_dirty());
            });

            visual.simulate_mouse_move(edit, None, Default::default());
            visual.simulate_click(edit, Default::default());
            assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
            visual.update(|window, cx| {
                let editor = editor.read(cx);
                let rope = editor.buffer.rope();
                assert!(editor.focus.is_focused(window));
                assert_eq!(
                    rope.char_to_byte(editor.cursor),
                    source.find(media_source).unwrap()
                );
                assert!(
                    editor
                        .preview_edit_mode_at(rope.char_to_line(editor.cursor))
                        .is_some()
                );
                assert!(
                    editor
                        .painted
                        .iter()
                        .any(|row| row.projection.rich.text == media_source)
                );
                assert!(!drawing.read(cx).is_dirty());
            });
            visual.simulate_keystrokes("ctrl-enter");
            assert!(visual.debug_bounds("sticky-markdown-editor").is_none());
            visual.update(|window, cx| {
                assert!(editor.read(cx).preview_edit.is_none());
                assert!(!drawing.read(cx).is_dirty());
                window.remove_window();
            });
        }
    }

    #[gpui::test]
    fn sticky_code_keeps_analysis_and_scales_the_language_field(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let (_, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        let source = "```cpp\nvoid static main() {\n  if(true) {}\n}\n```\n";
        let content =
            visual.update(|_, cx| cx.global::<MarkdownProvider>().0(source, None, false, cx));
        let model = content.view().downcast::<Editor>().unwrap();
        model.update(visual, |editor, _| {
            let started = std::time::Instant::now();
            loop {
                if let Some(result) = editor.worker.as_ref().unwrap().take_result()
                    && editor.accept_display_analysis(result)
                {
                    break;
                }
                assert!(started.elapsed() < std::time::Duration::from_secs(5));
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        for zoom in [0.25, 1., 2.] {
            visual.update(|window, cx| {
                content.set_editable(true, cx);
                content.set_zoom(zoom, cx);
                window.focus(&content.focus(cx), cx);
            });
            model.update(visual, |editor, _| {
                editor.cursor = editor.buffer.rope().line_to_char(1);
                editor.anchor = editor.cursor;
            });
            let origin = point(px(30.), px(40.));
            let dimensions = size(px(360. * zoom as f32), px(500. * zoom as f32));
            visual.draw(origin, dimensions, |_, _| content.view().into_any_element());
            let code_geometry = |editor: &Editor| {
                editor
                    .painted
                    .iter()
                    .filter(|row| row.projection.rich.code)
                    .map(|row| {
                        (
                            row.origin,
                            row.code_background_bounds(&editor.typography.document),
                            row.projection
                                .rich
                                .spans
                                .iter()
                                .map(|span| (span.bytes.clone(), span.style))
                                .collect::<Vec<_>>(),
                        )
                    })
                    .collect::<Vec<_>>()
            };
            let editing = model.read_with(visual, |editor, _| {
                let code = code_geometry(editor);
                assert_eq!(code.len(), 3);
                let field = editor
                    .painted
                    .iter()
                    .find(|row| row.language.is_some())
                    .unwrap();
                let last = code.last().unwrap().1;
                assert_eq!(field.bounds.right(), last.right());
                assert_eq!(field.bounds.top(), last.bottom() + px(2. * zoom as f32));
                assert_eq!(field.bounds.size.height, px(20. * zoom as f32));
                assert_eq!(editor.code_language_at(field.bounds.center()), Some(0));
                code
            });
            visual.update(|_, cx| content.set_editable(false, cx));
            let preview = content.clone();
            visual.draw(origin, dimensions, |_, _| {
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| preview.paint(bounds, zoom, window, cx),
                )
                .size_full()
                .into_any_element()
            });
            model.read_with(visual, |editor, _| {
                assert_eq!(code_geometry(editor), editing, "zoom {zoom}");
                assert!(editor.painted.iter().all(|row| row.language.is_none()));
            });
        }
        assert_eq!(content.source(), source);
    }

    #[gpui::test]
    fn sticky_text_color_updates_cached_palette_without_changing_document_theme(
        cx: &mut TestAppContext,
    ) {
        cx.update(theme::init);
        cx.update(install);
        cx.update(|cx| {
            let factory = cx.global::<MarkdownProvider>().0;
            let content = factory("# Title\n\n**Bold** and plain text", None, true, cx);
            content.set_paper_color(0xffdf6b, cx);
            let editor = content.view().downcast::<Editor>().unwrap();
            let global = theme::theme(cx);
            let code_palette = editor.read(cx).code_theme(cx);
            for ink in [0x1971c2, 0xe03131, 0x2f9e44] {
                content.set_text_color(ink, cx);
                let palette = editor.read(cx).document_theme(cx);
                assert_eq!(palette.text, ink);
                assert_eq!(palette.editor_text, ink);
                assert_eq!(palette.syntax.heading, ink);
                assert_eq!(palette.syntax.bold, ink);
                assert_eq!(palette.syntax.italic, ink);
                assert!(editor.read(cx).code_theme(cx) == code_palette);
                assert!(theme::theme(cx) == global);
            }
        });
    }

    #[gpui::test]
    fn sticky_font_size_scales_edit_and_preview_typography(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        cx.update(|cx| {
            let factory = cx.global::<MarkdownProvider>().0;
            let preview = factory("# Title\n\ntext\n\n```\ncode\n```", None, false, cx);
            let editing = factory("# Title\n\ntext\n\n```\ncode\n```", None, true, cx);
            let global = settings::get(cx).resolved_typography(&theme::theme(cx));
            for size in [16., 20., 28., 36.] {
                for zoom in [0.5, 1., 2.] {
                    for content in [&preview, &editing] {
                        content.set_font_size(size, cx);
                        content.set_zoom(zoom, cx);
                    }
                    let preview = preview.view().downcast::<Editor>().unwrap();
                    let editing = editing.view().downcast::<Editor>().unwrap();
                    let typography = preview.read(cx).resolved_typography(cx);
                    assert_eq!(typography, editing.read(cx).resolved_typography(cx));
                    assert_eq!(typography.buffer_font_size, (size * zoom).round() as u8);
                    let scale = size * zoom / f64::from(global.buffer_font_size);
                    assert_eq!(
                        typography.code_font_size,
                        (f64::from(global.code_font_size) * scale).round() as u8
                    );
                    assert_eq!(
                        typography.document.line_height,
                        (f64::from(global.document.line_height) * scale).round() as u8
                    );
                }
            }
            assert_eq!(
                settings::get(cx).resolved_typography(&theme::theme(cx)),
                global
            );
        });
    }

    #[gpui::test]
    fn sticky_paper_theme_is_live_local_and_shared_by_edit_and_preview(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let source = "| a | b |\n| --- | --- |\n| x | y |\n\n```rust\nlet x = 1;\n```\n";
        cx.update(|cx| {
            let factory = cx.global::<MarkdownProvider>().0;
            let preview = factory(source, None, false, cx);
            let editing = factory(source, None, true, cx);
            let normal = cx.new(Editor::empty);
            for mode in [theme::ThemeMode::Light, theme::ThemeMode::Dark] {
                theme::set_mode(mode, cx);
                let global = theme::theme(cx);
                for paper in [0xffdf6b, 0xfcc2d7, 0x202020] {
                    preview.set_paper_color(paper, cx);
                    editing.set_paper_color(paper, cx);
                    preview.set_text_color(0x1971c2, cx);
                    editing.set_text_color(0x1971c2, cx);
                    let preview = preview.view().downcast::<Editor>().unwrap();
                    let active = editing.view().downcast::<Editor>().unwrap();
                    let palette = active.read(cx).document_theme(cx);
                    assert_eq!(palette.editor_text, 0x1971c2);
                    assert_eq!(palette.syntax.heading, 0x1971c2);
                    assert!(palette == preview.read(cx).document_theme(cx));
                    assert_eq!(palette.background, paper);
                    assert_eq!(palette.table_body, paper);
                    assert_eq!(palette.table_alternate, paper);
                    assert_ne!(palette.table_header, paper);
                    assert_ne!(palette.code_block, paper);
                    assert_eq!(active.read(cx).diagram_theme(&palette).code_block, paper);
                    assert_eq!(editing.source(), source);
                    assert!(!active.read(cx).is_dirty());
                    assert!(theme::theme(cx) == global);
                    assert!(normal.read(cx).document_theme(cx) == global);
                }
            }
        });
    }

    #[gpui::test]
    fn sticky_block_gaps_match_the_document_and_its_theme_overrides(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            install(cx);
        });
        let source = "# Heading\n\nOne\n\nTwo\n\n- Item\n- Next\n\n```text\nCode\n```\n\nEnd";
        let (document, visual) =
            cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        let content = visual.update(|_, cx| {
            let factory = cx.global::<MarkdownProvider>().0;
            let content = factory(source, None, false, cx);
            content.set_font_size(16., cx);
            content
        });
        let note = content.view().downcast::<Editor>().unwrap();
        for (paragraph, heading, code) in [(12, 16, 16), (19, 23, 27)] {
            visual.update(|window, cx| {
                if paragraph != 12 {
                    settings::update(cx, |value| {
                        let style = value.theme_style_override(theme::LIGHT.name);
                        style.paragraph_margin = Some(paragraph);
                        style.heading_margin = Some(heading);
                        style.code_margin = Some(code);
                    });
                }
                let measure =
                    |editor: &mut Editor, width, window: &mut gpui::Window, cx: &mut _| {
                        editor.sync_typography(cx);
                        let bounds =
                            gpui::Bounds::new(point(px(0.), px(0.)), size(px(width), px(1000.)));
                        let rows = editor.layout_surface(bounds, window, cx);
                        assert_eq!(
                            rows.iter().map(|row| row.row).collect::<Vec<_>>(),
                            [0, 2, 4, 6, 7, 10, 13]
                        );
                        let gap = |a: usize, b: usize| rows[b].origin.y - rows[a].bounds.bottom();
                        assert_eq!(gap(0, 1), px(f32::from(heading)));
                        for (a, b) in [(1, 2), (2, 3), (3, 4)] {
                            assert_eq!(gap(a, b), px(f32::from(paragraph)));
                        }
                        let code_bounds =
                            rows[5].code_background_bounds(&editor.typography.document);
                        assert_eq!(
                            code_bounds.top() - rows[4].bounds.bottom(),
                            px(f32::from(code))
                        );
                        assert_eq!(rows[6].origin.y - code_bounds.bottom(), px(f32::from(code)));
                        assert_eq!(editor.buffer.rope().to_string(), source);
                        assert!(!editor.is_dirty());
                        f64::from(rows[6].bounds.bottom())
                    };
                // Both surfaces have 300 px of usable text width.
                let expected = document.update(cx, |editor, cx| measure(editor, 364., window, cx));
                assert_eq!(
                    note.update(cx, |editor, cx| measure(editor, 300., window, cx)),
                    expected
                );
                assert_eq!(content.height(300., window, cx), expected);
            });
        }
    }

    #[gpui::test]
    fn sticky_edit_and_preview_keep_identical_layout_at_canvas_zoom(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let (_, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        for zoom in [0.5, 0.75, 1., 1.5, 2.] {
            let (preview, editing) = visual.update(|_, cx| {
                let factory = cx.global::<MarkdownProvider>().0;
                let source =
                    "# Heading\n\nPlain paragraph that wraps at the note boundary.\n\nAnother paragraph.\n\n- First\n- Next";
                (
                    factory(source, None, false, cx),
                    factory(source, None, true, cx),
                )
            });
            visual.update(|window, cx| {
                editing.set_zoom(zoom, cx);
                window.focus(&editing.focus(cx), cx);
            });
            let origin = point(px(20.4), px(30.5));
            let dimensions = size(px((218. * zoom) as f32), px((400. * zoom) as f32));
            visual.draw(origin, dimensions, |_, _| editing.view().into_any_element());
            let editor = editing.view().downcast::<Editor>().unwrap();
            let expected = editor.read_with(visual, |editor, _| {
                let rows = &editor.painted;
                assert_eq!(
                    rows.iter().map(|row| row.row).collect::<Vec<_>>(),
                    [0, 2, 4, 6, 7]
                );
                let gap = |a: usize, b: usize| rows[b].origin.y - rows[a].bounds.bottom();
                assert_eq!(gap(0, 1), px((16. * zoom).round() as f32));
                for (a, b) in [(1, 2), (2, 3), (3, 4)] {
                    assert_eq!(gap(a, b), px((12. * zoom).round() as f32));
                }
                (
                    editor.typography.clone(),
                    editor.bounds.unwrap(),
                    editor
                        .painted
                        .iter()
                        .map(|row| (row.origin, row.bounds.size, row.layout.line_height()))
                        .collect::<Vec<_>>(),
                )
            });
            assert!(!expected.2.is_empty());
            let content = preview.clone();
            visual.draw(origin, dimensions, |_, _| {
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        content.paint(bounds, zoom, window, cx);
                    },
                )
                .size_full()
                .into_any_element()
            });
            let editor = preview.view().downcast::<Editor>().unwrap();
            let actual = editor.read_with(visual, |editor, _| {
                (
                    editor.typography.clone(),
                    editor.bounds.unwrap(),
                    editor
                        .painted
                        .iter()
                        .map(|row| (row.origin, row.bounds.size, row.layout.line_height()))
                        .collect::<Vec<_>>(),
                )
            });
            assert_eq!(actual, expected, "canvas zoom {zoom}");
        }
    }

    #[gpui::test]
    fn sticky_source_numbers_fit_the_line_count_and_leave_the_rest_for_text(
        cx: &mut TestAppContext,
    ) {
        cx.update(theme::init);
        cx.update(install);
        let (_, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        for lines in [7, 12] {
            // Each source line repeats its own number, giving an independent glyph measurement.
            let source = (1..=lines)
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            let content =
                visual.update(|_, cx| cx.global::<MarkdownProvider>().0(&source, None, true, cx));
            let note = content.view().downcast::<Editor>().unwrap();
            note.update(visual, |e, cx| e.toggle_mode(cx));
            for zoom in [0.5, 1., 2.] {
                visual.update(|_, cx| content.set_zoom(zoom, cx));
                let dimensions = size(px(218. * zoom as f32), px(480. * zoom as f32));
                visual.draw(point(px(30.), px(40.)), dimensions, |_, _| {
                    content.view().into_any_element()
                });
                visual.update(|window, cx| {
                    let e = note.read(cx);
                    let pane = e.bounds.unwrap();
                    let last = e.painted.last().unwrap();
                    assert_eq!(last.row + 1, lines);
                    let gap = px(f32::from(e.typography.code_font_size) / 2.);
                    for row in [&e.painted[0], last] {
                        let (label, origin) =
                            e.source_line_number(row, pane.left(), window, &e.document_theme(cx));
                        assert_eq!(label.unwrapped_width(), row.layout.unwrapped_width());
                        assert_eq!(origin.x + label.unwrapped_width() + gap, row.origin.x);
                        assert_eq!(row.bounds.right(), pane.right());
                        assert_eq!(
                            e.hit_test(row.origin + point(px(0.), px(1.))),
                            Some(row.source_byte)
                        );
                        if row.row == last.row {
                            assert!((origin.x - pane.left()).abs() < px(1.), "zoom {zoom}");
                        }
                    }
                });
            }
            assert_eq!(content.source(), source);
        }
    }

    #[gpui::test]
    fn measuring_sticky_paper_agrees_with_editing_after_a_single_newline(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let (_, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        let source = "Text\n";
        let content = visual.update(|window, cx| {
            let factory = cx.global::<MarkdownProvider>().0;
            let content = factory(source, None, true, cx);
            content.restore_caret(source.len(), cx);
            window.focus(&content.focus(cx), cx);
            content
        });
        visual.draw(point(px(0.), px(0.)), size(px(300.), px(200.)), |_, _| {
            content.view().into_any_element()
        });
        visual.update(|window, cx| {
            let editor = content.view().downcast::<Editor>().unwrap();
            assert_eq!(editor.read(cx).painted[1].leading_gap, px(0.));
            assert_eq!(content.height(300., window, cx), 48.);
            editor.update(cx, |e, cx| e.insert_text("p", cx));
            assert_eq!(content.height(300., window, cx), 48.);
            assert_eq!(content.source(), "Text\np");
        });
    }

    #[gpui::test]
    fn sticky_edit_uses_full_paper_body_not_stale_text_measurements(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let config = tempfile::tempdir().unwrap();
        cx.update(|cx| settings::init_at(config.path().join("settings.json"), cx));
        let mut scene = drawing::excalidraw::decode(
            include_bytes!("../../../tests/fixtures/drawings/markdown-sticky.excalidraw"),
            drawing::Limits::default(),
        )
        .unwrap();
        scene.elements.truncate(2);
        let label = &mut scene.elements[1];
        label.geometry.width = 100.;
        label.geometry.height = 68.;
        if let drawing::ElementKind::Text(text) = &mut label.kind {
            text.text = "Aligned text".into();
            text.vertical_align = drawing::VerticalAlign::Bottom;
        }
        drawing::relations::sync(&mut scene);
        let body = drawing::relations::text_area(&scene.elements[0]);
        let (drawing, visual) = cx.add_window_view(|window, cx| {
            let mut drawing = DrawingEditor::new(None, window, cx);
            drawing.restore_recovery(
                drawing_ui::RecoverySnapshot {
                    path: None,
                    contents: Some(std::sync::Arc::new(scene)),
                    container: Default::default(),
                    baseline: None,
                    dirty: false,
                    viewport: Default::default(),
                },
                cx,
            );
            window.focus(&drawing.focus_handle(), cx);
            drawing
        });
        visual.simulate_resize(size(px(1100.), px(900.)));
        let surface = visual.debug_bounds("drawing-surface").unwrap();
        visual.simulate_click(
            surface.origin + point(px(220.), px(160.)),
            Default::default(),
        );
        visual.simulate_keystrokes("enter");
        let bounds = visual.debug_bounds("sticky-markdown-editor").unwrap();
        assert_eq!(
            bounds.origin,
            surface.origin + point(px(body.x as f32 + 32.), px(body.y as f32 + 32.))
        );
        assert_eq!(
            bounds.size,
            size(px(body.width as f32), px(body.height as f32))
        );
        assert_eq!(visual.debug_bounds("document-surface"), Some(bounds));
        for mode in ["source", "rich"] {
            visual.simulate_keystrokes("ctrl-/");
            assert!(
                visual.debug_bounds("sticky-markdown-message").is_none(),
                "switching to {mode} mode should not add a message to the note"
            );
            assert_eq!(visual.debug_bounds("document-surface"), Some(bounds));
        }
        visual.update(|_, cx| {
            let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, Vec::new());
            cx.write_to_clipboard(ClipboardItem::new_image(&image));
        });
        visual.simulate_keystrokes("ctrl-v");
        drawing.read_with(visual, |drawing, cx| {
            assert_eq!(
                drawing.status_summary(cx).as_deref(),
                Some(i18n::t!("paste.save_first")),
            );
        });
        assert!(visual.debug_bounds("sticky-markdown-message").is_none());
        assert_eq!(visual.debug_bounds("document-surface"), Some(bounds));

        visual.simulate_keystrokes("escape");
        visual.update(|_, cx| settings::update(cx, |value| value.sticky_note_markdown = false));
        visual.simulate_keystrokes("enter");
        assert!(visual.debug_bounds("sticky-markdown-editor").is_none());
        assert!(visual.debug_bounds("drawing-align-center").is_some());
        assert!(visual.debug_bounds("drawing-markdown-off").is_none());
        visual.simulate_keystrokes("escape");
        visual.update(|_, cx| settings::update(cx, |value| value.sticky_note_markdown = true));
        visual.simulate_keystrokes("enter");
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());

        // F6 enables Vim without changing the default. Escape stays in the
        // note, while Ctrl+Enter commits the edit to the drawing.
        visual.simulate_keystrokes("f6 i");
        let click = |visual: &mut gpui::VisualTestContext, selector| {
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Default::default());
        };
        let label = |window: &gpui::Window, cx: &gpui::App| {
            let snapshot = drawing.read(cx).recovery_snapshot(window).unwrap();
            let drawing::ElementKind::Text(text) = &snapshot.contents.unwrap().elements[1].kind
            else {
                panic!()
            };
            text.clone()
        };
        click(visual, "drawing-font-16");
        visual.update(|window, cx| {
            assert_eq!(label(window, cx).options.base_font_size, Some(16.));
        });
        visual.simulate_resize(size(px(800.), px(900.)));
        click(visual, "drawing-section-text");
        click(visual, "drawing-font-36");
        click(visual, "drawing-popup-close");
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
        visual.simulate_input("X");
        visual.simulate_keystrokes("escape");
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
        visual.simulate_keystrokes("ctrl-enter");
        assert!(visual.debug_bounds("sticky-markdown-editor").is_none());
        visual.update(|window, cx| {
            let text = label(window, cx);
            assert_eq!(text.options.base_font_size, Some(36.));
            assert!(text.options.fixed_font_size);
            assert_eq!(text.text, "XAligned text");
        });

        visual.update(|_, cx| settings::update(cx, |value| value.sticky_note_vim_mode = true));
        visual.simulate_keystrokes("enter 0 x ctrl-enter");
        visual.update(|window, cx| {
            assert_eq!(label(window, cx).text, "Aligned text");
        });
    }

    #[gpui::test]
    fn sticky_markdown_height_can_shrink_after_widening(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let (drawing, visual) = cx.add_window_view(|window, cx| {
            let drawing = DrawingEditor::new(None, window, cx);
            window.focus(&drawing.focus_handle(), cx);
            drawing
        });
        visual.simulate_resize(size(px(1280.), px(960.)));
        visual.simulate_keystrokes("n");
        let surface = visual.debug_bounds("drawing-surface").unwrap();
        visual.simulate_click(
            surface.origin + point(px(230.), px(175.)),
            Default::default(),
        );
        let source = "A long paragraph wraps into fewer lines on wider paper. ".repeat(2);
        visual.simulate_input(&source);
        visual.simulate_keystrokes("ctrl-enter");
        assert!(visual.debug_bounds("sticky-markdown-editor").is_none());

        let snapshot = |visual: &mut gpui::VisualTestContext| {
            drawing.update_in(visual, |drawing, window, _| {
                drawing.recovery_snapshot(window).unwrap()
            })
        };
        let drag = |visual: &mut gpui::VisualTestContext, from, delta| {
            visual.simulate_mouse_down(from, gpui::MouseButton::Left, Default::default());
            visual.simulate_mouse_move(from + delta, gpui::MouseButton::Left, Default::default());
            visual.simulate_mouse_up(from + delta, gpui::MouseButton::Left, Default::default());
        };
        let before = snapshot(visual);
        let original = before.contents.unwrap();
        let note = &original.elements[0].geometry;
        let right = before
            .viewport
            .to_screen([note.x + note.width + 4., note.y + 75.], surface);
        drag(visual, right, point(px(560.), px(0.)));

        let wide = snapshot(visual);
        let widened = wide.contents.unwrap();
        let note = &widened.elements[0].geometry;
        assert_eq!(note.width, original.elements[0].geometry.width + 560.);
        let bottom = wide.viewport.to_screen(
            [note.x + note.width / 2., note.y + note.height + 4.],
            surface,
        );
        assert!(surface.contains(&bottom));
        let height = 225.;
        assert!(note.height > height);
        drag(
            visual,
            bottom,
            point(px(0.), px((height - note.height) as f32)),
        );

        let shrunk = snapshot(visual).contents.unwrap();
        let resized = &shrunk.elements[0].geometry;
        assert!((resized.height - height).abs() < 0.001, "{resized:?}");
        assert_eq!((resized.y, resized.width), (note.y, note.width));
        assert!(widened.elements[1].geometry.height < original.elements[1].geometry.height);
        assert_eq!(
            shrunk.elements[1].geometry.height,
            widened.elements[1].geometry.height
        );
        assert!(resized.height >= shrunk.elements[1].geometry.height + 52.);
        assert!(
            matches!(&shrunk.elements[1].kind, drawing::ElementKind::Text(text) if text.text == source)
        );
        visual.simulate_keystrokes("ctrl-z");
        assert_eq!(snapshot(visual).contents.unwrap(), widened);
        visual.simulate_keystrokes("ctrl-y");
        assert_eq!(snapshot(visual).contents.unwrap(), shrunk);
    }

    #[gpui::test]
    fn sticky_markdown_resize_clamps_to_rendered_content_and_anchors_rotated_paper(
        cx: &mut TestAppContext,
    ) {
        use drawing::geometry::{center, rotate_point};

        cx.update(theme::init);
        cx.update(install);
        let mut scene = drawing::excalidraw::decode(
            include_bytes!("../../../tests/fixtures/drawings/markdown-sticky.excalidraw"),
            drawing::Limits::default(),
        )
        .unwrap();
        scene.elements.truncate(2);
        // Imported text can occupy less than its stored bounds without any edit.
        let drawing::ElementKind::Text(text) = &mut scene.elements[1].kind else {
            unreachable!()
        };
        text.text = "Short note".into();
        text.wrapped_text = None;
        scene.elements[0].angle = std::f64::consts::FRAC_PI_6;
        drawing::relations::sync(&mut scene);
        let note = scene.elements[0].clone();
        let (drawing, visual) = cx.add_window_view(|window, cx| {
            let mut drawing = DrawingEditor::new(None, window, cx);
            drawing.restore_recovery(
                drawing_ui::RecoverySnapshot {
                    path: None,
                    contents: Some(std::sync::Arc::new(scene)),
                    container: Default::default(),
                    baseline: None,
                    dirty: false,
                    viewport: Default::default(),
                },
                cx,
            );
            window.focus(&drawing.focus_handle(), cx);
            drawing
        });
        visual.simulate_resize(size(px(1100.), px(900.)));
        let surface = visual.debug_bounds("drawing-surface").unwrap();
        let viewport = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap().viewport
        });
        visual.simulate_click(
            viewport.to_screen(center(&note), surface),
            Default::default(),
        );
        let edge = |note: &drawing::Element, distance: f64| {
            let [x, y] = center(note);
            rotate_point([x, y + distance], [x, y], note.angle)
        };
        let start = viewport.to_screen(edge(&note, -note.geometry.height / 2. - 4.), surface);
        let end = viewport.to_screen(edge(&note, note.geometry.height / 2. - 64.), surface);
        visual.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
        let resized = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap().contents.unwrap()
        });
        let paper = &resized.elements[0];
        assert_eq!(paper.geometry.width, note.geometry.width);
        let height = paper.geometry.height;
        assert!(height < 150., "{height}");
        assert_eq!(height, resized.elements[1].geometry.height + 52.);
        let [x, y] = edge(paper, height / 2.);
        let [old_x, old_y] = edge(&note, note.geometry.height / 2.);
        assert!((x - old_x).hypot(y - old_y) < 0.001);
    }

    #[gpui::test]
    fn sticky_scrolls_only_when_content_exceeds_the_body(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let (_, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        let content = visual.update(|_, cx| {
            let factory = cx.global::<MarkdownProvider>().0;
            factory("", None, true, cx)
        });
        let editor = content.view().downcast::<Editor>().unwrap();
        let dimensions = size(px(438.), px(588.));
        for (source, overflow) in [
            ("a".repeat(120), false),
            ("- 你好\n- hello\n\n100 * 100".into(), false),
            ("long content\n".repeat(100), true),
            ("short again".into(), false),
        ] {
            editor.update(visual, |editor, cx| {
                editor.replace(0..editor.buffer.rope().len_chars(), &source, cx);
            });
            visual.draw(point(px(0.), px(0.)), dimensions, |_, _| {
                content.view().into_any_element()
            });
            editor.update(visual, |editor, _| {
                assert_eq!(editor.bounds.unwrap().size, dimensions);
                assert_eq!(
                    editor.max_scroll_offset(dimensions.height) > 0.,
                    overflow,
                    "{source}"
                );
                editor.scroll_vertical(100_000.);
                let offset = editor.scroll_offset_at(editor.recovery_scroll());
                assert!(offset <= editor.max_scroll_offset(dimensions.height) + 0.01);
                if !overflow {
                    assert_eq!(offset, 0.);
                }
            });
        }
    }

    #[gpui::test]
    fn sticky_double_click_label_and_paper_use_the_enter_editor(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let (drawing, visual) = cx.add_window_view(|window, cx| {
            let drawing = DrawingEditor::new(None, window, cx);
            window.focus(&drawing.focus_handle(), cx);
            drawing
        });
        visual.simulate_resize(size(px(1100.), px(900.)));
        let surface = visual.debug_bounds("drawing-surface").unwrap();
        visual.simulate_keystrokes("n");
        visual.simulate_click(
            surface.origin + point(px(350.), px(200.)),
            Default::default(),
        );
        visual.update(|_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("# Hello\n\n**Markdown**".into()));
        });
        visual.simulate_keystrokes("ctrl-v");
        visual.simulate_keystrokes("escape");
        let before = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap().contents.unwrap()
        });
        visual.simulate_keystrokes("enter");
        let expected = visual.debug_bounds("sticky-markdown-editor").unwrap();
        visual.simulate_keystrokes("escape");
        for offset in [point(px(380.), px(230.)), point(px(590.), px(380.))] {
            let position = surface.origin + offset;
            visual.simulate_event(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position,
                click_count: 2,
                ..Default::default()
            });
            visual.simulate_mouse_up(position, gpui::MouseButton::Left, Default::default());
            visual.run_until_parked();
            assert_eq!(
                visual.debug_bounds("sticky-markdown-editor"),
                Some(expected)
            );
            visual.simulate_keystrokes("escape");
            let after = drawing.update_in(visual, |drawing, window, _| {
                drawing.recovery_snapshot(window).unwrap().contents.unwrap()
            });
            assert_eq!(
                after, before,
                "opening an editor must not rewrite the label"
            );
        }

        let drawing::ElementKind::Text(label) = &before.elements[1].kind else {
            unreachable!();
        };
        let preview = visual.update(|_, cx| {
            let factory = cx.global::<MarkdownProvider>().0;
            let preview = factory(&label.text, None, false, cx);
            preview.set_font_size(label.font_size, cx);
            preview
        });
        let content = preview.clone();
        visual.draw(expected.origin, expected.size, |_, _| {
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| content.paint(bounds, 1., window, cx),
            )
            .size_full()
            .into_any_element()
        });
        let editor = preview.view().downcast::<Editor>().unwrap();
        let position = editor.read_with(visual, |editor, _| {
            let row = editor.painted.iter().find(|row| row.row == 2).unwrap();
            let byte = label.text.find("down").unwrap();
            row.position(byte) + point(px(0.), px(2.))
        });
        visual.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position,
            click_count: 2,
            ..Default::default()
        });
        visual.simulate_mouse_up(position, gpui::MouseButton::Left, Default::default());
        visual.simulate_input("|");
        visual.simulate_keystrokes("escape");
        let after = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap().contents.unwrap()
        });
        assert!(matches!(
            &after.elements[1].kind,
            drawing::ElementKind::Text(label) if label.text == "# Hello\n\n**Mark|down**"
        ));

        // Panning culls the read-only editor; restoring the caret must not
        // depend on that cached view or on the previous session changing text.
        visual.simulate_keystrokes("enter left ctrl-enter");
        drawing.update_in(visual, |drawing, window, cx| {
            let mut viewport = drawing.recovery_snapshot(window).unwrap().viewport;
            viewport.offset[0] = -2000.;
            drawing.restore_viewport(viewport);
            cx.notify();
        });
        visual.run_until_parked();
        drawing.update(visual, |drawing, cx| {
            drawing.restore_viewport(Default::default());
            cx.notify();
        });
        visual.run_until_parked();
        visual.simulate_keystrokes("n");
        visual.simulate_click(
            surface.origin + point(px(700.), px(200.)),
            Default::default(),
        );
        visual.simulate_input("另一张便签");
        visual.simulate_keystrokes("ctrl-enter");
        visual.simulate_click(
            surface.origin + point(px(360.), px(210.)),
            Default::default(),
        );
        visual.simulate_keystrokes("enter");
        visual.simulate_input("✓");
        visual.simulate_keystrokes("ctrl-enter");
        drawing.update_in(visual, |drawing, window, _| {
            let scene = drawing.recovery_snapshot(window).unwrap().contents.unwrap();
            assert!(matches!(
                &scene.elements[1].kind,
                drawing::ElementKind::Text(label) if label.text == "# Hello\n\n**Mark✓|down**"
            ));
        });
    }

    #[gpui::test]
    fn sticky_markdown_menus_and_toolbar_fit_the_drawing_not_the_note(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let (drawing, visual) = cx.add_window_view(|window, cx| {
            let drawing = DrawingEditor::new(None, window, cx);
            window.focus(&drawing.focus_handle(), cx);
            drawing
        });
        visual.simulate_resize(size(px(1180.), px(860.)));
        let board = visual.debug_bounds("drawing-surface").unwrap();
        let start = board.origin + point(px(890.), px(600.));
        let end = start + point(px(150.), px(115.));
        visual.simulate_keystrokes("n");
        visual.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, Some(gpui::MouseButton::Left), Default::default());
        visual.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
        visual.simulate_input("A word");

        let note = visual.debug_bounds("sticky-markdown-editor").unwrap();
        let check = |visual: &mut gpui::VisualTestContext, selector| {
            let panel = visual.debug_bounds(selector).expect(selector);
            assert_eq!(panel.intersect(&board), panel, "{selector} outside {board}");
            assert!(panel.size.width > note.size.width);
            panel
        };
        let right_click = note.origin + point(px(5.), px(10.));
        visual.simulate_mouse_down(right_click, gpui::MouseButton::Right, Default::default());
        visual.simulate_mouse_up(right_click, gpui::MouseButton::Right, Default::default());
        assert!(check(visual, "editor-context-menu").size.height > note.size.height);
        visual.simulate_keystrokes("right");
        check(visual, "editor-context-submenu");
        visual.simulate_keystrokes("escape escape");
        assert!(visual.debug_bounds("editor-context-menu").is_none());
        assert_eq!(visual.debug_bounds("sticky-markdown-editor"), Some(note));

        visual.simulate_keystrokes("ctrl-m");
        assert!(check(visual, "format-toolbar").size.height > note.size.height);
        visual.simulate_keystrokes("right enter");
        assert!(visual.debug_bounds("format-toolbar").is_none());
        visual.simulate_keystrokes("ctrl-m");
        let heading = visual
            .debug_bounds("format-toolbar-editor.heading1")
            .unwrap()
            .center();
        assert!(!note.contains(&heading));
        visual.simulate_click(heading, Default::default());
        assert!(visual.debug_bounds("format-toolbar").is_none());
        assert_eq!(visual.debug_bounds("sticky-markdown-editor"), Some(note));
        visual.simulate_keystrokes("ctrl-enter");
        drawing.update_in(visual, |drawing, window, _| {
            let scene = drawing.recovery_snapshot(window).unwrap().contents.unwrap();
            assert!(matches!(
                &scene.elements[1].kind,
                drawing::ElementKind::Text(label) if label.text == "# A word"
            ));
        });

        visual.simulate_keystrokes("enter ctrl-a backspace");
        visual.simulate_input("```");
        visual.simulate_input("p");
        check(visual, "pending-code-language");

        visual.update(|_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(
                "| H | V |\n| --- | --- |\n| a | b |\n".into(),
            ));
        });
        visual.simulate_keystrokes("ctrl-a ctrl-v ctrl-home");
        visual.simulate_mouse_move(
            note.origin + point(px(32.), px(8.)),
            None,
            Default::default(),
        );
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(400));
        visual.run_until_parked();
        let table = check(visual, "table-edge-controls");
        assert!(table.top() < note.top());
        let insert = visual.debug_bounds("table-edge-action-2").unwrap().center();
        assert!(!note.contains(&insert));
        visual.simulate_click(insert, Default::default());
        visual.simulate_keystrokes("ctrl-enter");
        drawing.update_in(visual, |drawing, window, _| {
            let scene = drawing.recovery_snapshot(window).unwrap().contents.unwrap();
            assert!(matches!(
                &scene.elements[1].kind,
                drawing::ElementKind::Text(label) if label.text.lines().next() == Some("|  | H | V |")
            ));
        });
    }

    #[gpui::test]
    fn sticky_zoom_shortcuts_scale_the_board_without_finishing_text(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            install(cx);
        });
        for markdown in [true, false] {
            cx.update(|cx| settings::update(cx, |s| s.sticky_note_markdown = markdown));
            let (drawing, visual) = cx.add_window_view(|window, cx| {
                let drawing = DrawingEditor::new(None, window, cx);
                window.focus(&drawing.focus_handle(), cx);
                drawing
            });
            visual.simulate_resize(size(px(1100.), px(900.)));
            let origin = visual.debug_bounds("drawing-surface").unwrap().origin;
            visual.simulate_keystrokes("n");
            visual.simulate_click(origin + point(px(350.), px(200.)), Default::default());
            visual.simulate_input("甲乙");
            visual.simulate_keystrokes("left");
            let snapshot = |visual: &mut gpui::VisualTestContext| {
                drawing.update_in(visual, |drawing, window, _| {
                    drawing.recovery_snapshot(window).unwrap()
                })
            };
            let before = snapshot(visual);
            for (key, zoom) in [
                ("ctrl-+", 1.25),
                ("ctrl--", 1.),
                ("ctrl-shift-=", 1.25),
                ("cmd--", 1.),
                ("ctrl-=", 1.25),
            ] {
                visual.simulate_keystrokes(key);
                let after = snapshot(visual);
                assert_eq!(after.viewport.zoom, zoom, "{key}, markdown={markdown}");
                assert_eq!(after.contents, before.contents);
                assert_eq!(
                    visual.debug_bounds("sticky-markdown-editor").is_some(),
                    markdown
                );
            }
            visual.simulate_keystrokes("+ - = ctrl-enter");
            let after = snapshot(visual);
            assert_eq!(after.viewport.zoom, 1.25);
            let scene = after.contents.unwrap();
            let drawing::ElementKind::Text(label) = &scene.elements[1].kind else {
                unreachable!()
            };
            assert_eq!(label.text, "甲+-=乙");
            visual.simulate_keystrokes("ctrl--");
            assert_eq!(snapshot(visual).viewport.zoom, 1.);
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn sticky_markdown_input_recovery_commit_and_scene_undo(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let (drawing, visual) = cx.add_window_view(|window, cx| {
            let drawing = DrawingEditor::new(None, window, cx);
            window.focus(&drawing.focus_handle(), cx);
            drawing
        });
        visual.simulate_resize(size(px(1100.), px(900.)));
        visual.simulate_keystrokes("n");
        let surface = visual.debug_bounds("drawing-surface").unwrap();
        visual.simulate_click(
            surface.origin + point(px(350.), px(200.)),
            Default::default(),
        );
        let inline = visual.debug_bounds("sticky-markdown-editor").unwrap();
        assert_eq!(inline.size, size(px(218.), px(198.)));
        assert_eq!(inline.origin, surface.origin + point(px(366.), px(216.)));
        assert!(visual.debug_bounds("drawing-tool-select").is_some());
        visual.simulate_input("First");
        visual.simulate_keystrokes("enter");
        visual.simulate_input("Second");
        let draft = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap()
        });
        assert!(draft.contents.as_ref().unwrap().elements.iter().any(|element| {
            matches!(&element.kind, drawing::ElementKind::Text(text) if text.text == "First\n\nSecond")
        }));
        visual.simulate_keystrokes("ctrl-a");
        let source = "# 便签\n\n| A | B |\n| --- | --- |\n| 一 | 二 |\n\n```rust\nfn main() {\n    let x = 1;\n}\n```\n\n```mermaid\nflowchart LR\n A --> B\n```\n\n![image](./image.png)\n";
        let copied = source
            .replace("    let", "\tlet")
            .replace('\n', "\r\n")
            .replacen("\r\n", "\r", 1);
        visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied)));
        visual.simulate_keystrokes("ctrl-v");
        let draft = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap()
        });
        let source_in = |scene: &drawing::Scene| -> String {
            scene
                .elements
                .iter()
                .find_map(|e| match &e.kind {
                    drawing::ElementKind::Text(text) => Some(text.text.clone()),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(source_in(draft.contents.as_ref().unwrap()), source);
        visual.simulate_keystrokes("ctrl-z");
        visual.simulate_keystrokes("ctrl-shift-z");
        visual.simulate_keystrokes("escape");
        assert!(visual.debug_bounds("sticky-markdown-editor").is_none());
        let committed = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap()
        });
        assert_eq!(source_in(committed.contents.as_ref().unwrap()), source);
        let bytes = drawing::excalidraw::encode(
            committed.contents.as_ref().unwrap(),
            drawing::Limits::default(),
        )
        .unwrap();
        let decoded = drawing::excalidraw::decode(&bytes, drawing::Limits::default()).unwrap();
        assert_eq!(source_in(&decoded), source);
        visual.simulate_keystrokes("ctrl-z");
        let undone = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap()
        });
        assert_eq!(undone.contents.as_ref().unwrap().elements.len(), 1);
        visual.simulate_keystrokes("ctrl-shift-z");
        let redone = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap()
        });
        assert_eq!(source_in(redone.contents.as_ref().unwrap()), source);
        visual.simulate_click(
            surface.origin + point(px(360.), px(210.)),
            Default::default(),
        );
        visual.simulate_keystrokes("enter");
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
        visual.simulate_keystrokes("ctrl-end");
        visual.simulate_input("Inline edit");
        visual.simulate_click(
            surface.origin + point(px(950.), px(700.)),
            Default::default(),
        );
        assert!(visual.debug_bounds("sticky-markdown-editor").is_none());
        let outside_commit = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap()
        });
        assert!(source_in(outside_commit.contents.as_ref().unwrap()).contains("Inline edit"));
    }

    #[gpui::test]
    fn sticky_markdown_vim_paste_uses_normalized_newlines(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let content = cx.update(|cx| {
            let factory = cx.global::<MarkdownProvider>().0;
            factory("first\nlast", None, true, cx)
        });
        let editor = content.view().downcast::<Editor>().unwrap();
        editor.update(cx, |editor, cx| {
            editor.vim.set_mode(Some(vim::Mode::Normal));
            cx.write_to_clipboard(ClipboardItem::new_string("one\r\n\ttwo\r".into()));
            editor.execute_vim_command(
                ::vim::Command::Edit {
                    action: ::vim::EditAction::Paste { before: false },
                    count: 1,
                },
                cx,
            );
            assert_eq!(content.source(), "first\none\n    two\nlast");
        });
    }

    #[gpui::test]
    fn embedded_attachment_path_never_becomes_a_save_target(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("scene.excalidraw");
        std::fs::write(&path, "do not overwrite the drawing").unwrap();
        let content = cx.update(|cx| {
            let factory = cx.global::<MarkdownProvider>().0;
            factory("# note", Some(path.clone()), true, cx)
        });
        let editor = content.view().downcast::<Editor>().unwrap();
        editor.update(cx, |editor, cx| {
            editor.replace(0..0, "new ", cx);
            assert_eq!(content.source(), "new # note");
            editor.save(cx);
            assert!(!editor.saving);
        });
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "do not overwrite the drawing"
        );
    }

    #[gpui::test]
    fn empty_markdown_sticky_note_font_is_saved_before_typing(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("note.excalidraw");
        let limits = drawing::Limits::default();
        std::fs::write(
            &path,
            drawing::excalidraw::encode(&drawing::Scene::default(), limits).unwrap(),
        )
        .unwrap();
        let open = |window: &mut gpui::Window, cx: &mut gpui::Context<DrawingEditor>| {
            let drawing = DrawingEditor::new(Some(path.clone()), window, cx);
            window.focus(&drawing.focus_handle(), cx);
            drawing
        };
        let (drawing, visual) = cx.add_window_view(open);
        let at = point(px(350.), px(200.));
        visual.run_until_parked();
        visual.simulate_resize(size(px(1100.), px(900.)));
        visual.simulate_keystrokes("n");
        let surface = visual.debug_bounds("drawing-surface").unwrap();
        visual.simulate_click(surface.origin + at, Default::default());
        visual.simulate_keystrokes("ctrl-s");
        visual.run_until_parked();
        visual.simulate_keystrokes("enter");
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
        assert!(!drawing.read_with(visual, |drawing, _| drawing.is_dirty()));

        let large = visual.debug_bounds("drawing-font-36").unwrap();
        visual.simulate_click(large.center(), Default::default());
        let draft = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap()
        });
        assert!(draft.dirty);
        assert_eq!(draft.contents.unwrap().elements.len(), 1);
        visual.simulate_keystrokes("ctrl-s");
        visual.run_until_parked();
        assert!(!drawing.read_with(visual, |drawing, _| drawing.is_dirty()));
        let scene = drawing::excalidraw::decode(&std::fs::read(&path).unwrap(), limits).unwrap();
        assert_eq!(scene.elements.len(), 1);

        let (reopened, visual) = cx.add_window_view(open);
        visual.run_until_parked();
        visual.simulate_resize(size(px(1100.), px(900.)));
        let surface = visual.debug_bounds("drawing-surface").unwrap();
        visual.simulate_click(
            surface.origin + at + point(px(80.), px(80.)),
            Default::default(),
        );
        visual.simulate_keystrokes("enter");
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
        visual.simulate_input("Hello");
        visual.simulate_keystrokes("ctrl-enter");
        let scene = reopened.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap().contents.unwrap()
        });
        assert!(
            matches!(&scene.elements[1].kind, drawing::ElementKind::Text(text)
            if text.font_size == 36. && text.options.fixed_font_size)
        );
    }

    #[gpui::test]
    fn sticky_image_paste_saves_attachment_and_drawing_then_reopens(cx: &mut TestAppContext) {
        cx.update(theme::init);
        cx.update(install);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("note.excalidraw");
        std::fs::write(
            &path,
            drawing::excalidraw::encode(&drawing::Scene::default(), drawing::Limits::default())
                .unwrap(),
        )
        .unwrap();
        let (drawing, visual) = cx.add_window_view(|window, cx| {
            let drawing = DrawingEditor::new(Some(path.clone()), window, cx);
            window.focus(&drawing.focus_handle(), cx);
            drawing
        });
        visual.run_until_parked();
        visual.simulate_resize(size(px(1000.), px(800.)));
        visual.simulate_keystrokes("n");
        let surface = visual.debug_bounds("drawing-surface").unwrap();
        visual.simulate_click(
            surface.origin + point(px(350.), px(200.)),
            Default::default(),
        );
        assert!(visual.debug_bounds("sticky-markdown-editor").is_some());
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(40, 20, image::Rgba([40, 120, 240, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes.into_inner());
        visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_image(&image)));
        visual.simulate_keystrokes("ctrl-v");
        visual.run_until_parked();
        let draft = drawing.update_in(visual, |drawing, window, _| {
            drawing.recovery_snapshot(window).unwrap()
        });
        let source = draft
            .contents
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .find_map(|e| match &e.kind {
                drawing::ElementKind::Text(text) => Some(text.text.clone()),
                _ => None,
            })
            .unwrap();
        let embed = language::ImageEmbed::from_line(source.trim()).unwrap();
        assert!(directory.path().join(&embed.destination).is_file());
        visual.simulate_keystrokes("ctrl-s");
        visual.run_until_parked();
        assert!(visual.debug_bounds("sticky-markdown-editor").is_none());
        assert!(!drawing.read_with(visual, |drawing, _| drawing.is_dirty()));
        let bytes = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("noteMarkdown"));
        let decoded = drawing::excalidraw::decode(&bytes, drawing::Limits::default()).unwrap();
        assert!(decoded.elements.iter().any(|e| {
            matches!(&e.kind, drawing::ElementKind::Text(text) if text.text == source)
        }));
        let (reopened, reopened_visual) =
            cx.add_window_view(|window, cx| DrawingEditor::new(Some(path.clone()), window, cx));
        reopened_visual.run_until_parked();
        assert!(!reopened.read_with(reopened_visual, |drawing, _| drawing.is_dirty()));
        assert!(reopened_visual.debug_bounds("drawing-notice").is_none());
    }
}
