//! Scene attachments share Markdown's standalone-image projection, navigation
//! and controls, but are rendered natively rather than decoded as image bytes.
use super::*;
use ::drawing::{Scene, frame_link::FrameLink};
use std::path::Path;

pub(crate) struct DrawingEmbed {
    pub path: PathBuf,
    frame: Option<String>,
}

impl DrawingEmbed {
    pub(super) fn for_image(
        embed: &language::ImageEmbed,
        document: Option<&Path>,
    ) -> Option<Result<Self, i18n::Message>> {
        if embed.syntax != language::ImageSyntax::Plain {
            return None;
        }
        Self::resolve(&embed.destination, document)
    }

    /// Resolve the file separately from the frame so opening, watching and
    /// caching all use the same path for every reference to the drawing.
    pub fn resolve(
        destination: &str,
        document: Option<&Path>,
    ) -> Option<Result<Self, i18n::Message>> {
        let (path, frame) = match FrameLink::parse(destination) {
            Ok(Some(link)) => (::media::resolve_image(&link.path, document), Some(link.id)),
            Err(_) => return Some(Err(i18n::Message::new("drawing.frame_invalid"))),
            Ok(None) if drawing_ui::is_drawing(Path::new(destination)) => {
                (::media::resolve_image(destination, document), None)
            }
            Ok(None) => return None,
        };
        Some(path.map(|path| Self {
            path: path.components().collect(),
            frame,
        }))
    }
}

enum Content {
    Pending(Arc<()>),
    Disk(Result<drawing_ui::PreviewSource, i18n::Message>),
    Draft(drawing_ui::PreviewSource),
}

struct Entry {
    path: PathBuf,
    content: Content,
}

impl Entry {
    fn source(&self) -> Result<Option<&drawing_ui::PreviewSource>, i18n::Message> {
        match &self.content {
            Content::Pending(_) => Ok(None),
            Content::Disk(result) => result.as_ref().map(Some).map_err(Clone::clone),
            Content::Draft(source) => Ok(Some(source)),
        }
    }
}

type DraftSource = Box<dyn Fn(&Path, &App) -> Option<Arc<Scene>>>;

#[derive(Default)]
pub(crate) struct DrawingCache {
    entries: Vec<Entry>,
    requested: Vec<PathBuf>,
    draft_source: Option<DraftSource>,
    running: Option<Arc<()>>,
}

impl DrawingCache {
    pub fn begin_frame(&mut self) {
        self.requested.clear();
    }

    pub(super) fn request(
        &mut self,
        path: PathBuf,
        cx: &App,
    ) -> Result<Option<&drawing_ui::PreviewSource>, i18n::Message> {
        let index = if let Some(index) = self.entries.iter().position(|entry| entry.path == path) {
            index
        } else {
            if self.entries.len() >= 8 {
                let Some(index) = self
                    .entries
                    .iter()
                    .position(|e| !self.requested.contains(&e.path))
                else {
                    return Err(i18n::Message::new("media.too_many"));
                };
                self.entries.remove(index);
            }
            self.entries.push(Entry {
                path,
                content: Content::Pending(Arc::new(())),
            });
            self.entries.len() - 1
        };
        let entry = &mut self.entries[index];
        // Multiple embeds of the same file get the same source in this pass.
        if !self.requested.contains(&entry.path) {
            self.requested.push(entry.path.clone());
            let draft = self
                .draft_source
                .as_ref()
                .and_then(|source| source(&entry.path, cx));
            match (&mut entry.content, draft) {
                (Content::Draft(source), Some(scene)) => source.update_scene(scene),
                (_, Some(scene)) => {
                    entry.content = Content::Draft(drawing_ui::PreviewSource::new(
                        scene,
                        Some(entry.path.clone()),
                    ));
                }
                (Content::Draft(_), None) => entry.content = Content::Pending(Arc::new(())),
                _ => {}
            }
        }
        entry.source()
    }

    fn invalidate(&mut self, path: Option<&Path>) {
        for entry in &mut self.entries {
            if !matches!(entry.content, Content::Draft(_))
                && path.is_none_or(|p| entry.path.starts_with(p))
            {
                entry.content = Content::Pending(Arc::new(()));
            }
        }
        // Keep the dispatched slot until its completion. Tokens reject stale
        // loads even if the same path is immediately requested again.
    }
}

impl Editor {
    /// Resolve a visible attachment against the host window's open documents.
    /// Standalone editors use only their disk cache.
    pub fn set_drawing_draft_source(
        &mut self,
        source: impl Fn(&Path, &App) -> Option<Arc<Scene>> + 'static,
    ) {
        self.drawings.draft_source = Some(Box::new(source));
    }

    pub(crate) fn drawing_preview(
        &mut self,
        drawing: DrawingEmbed,
        cx: &App,
    ) -> Result<Option<drawing_ui::Preview>, i18n::Message> {
        let Some(source) = self.drawings.request(drawing.path, cx)? else {
            return Ok(None);
        };
        match drawing.frame {
            Some(id) => source
                .frame_preview(&id)
                .map(Some)
                .ok_or_else(|| i18n::Message::new("drawing.frame_missing").arg("id", id)),
            None => Ok(Some(source.preview())),
        }
    }

    pub fn drawing_dependencies(&self) -> Vec<PathBuf> {
        self.drawings
            .entries
            .iter()
            .map(|e| e.path.clone())
            .collect()
    }

    pub fn invalidate_drawing(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        self.drawings.invalidate(path);
        cx.notify();
    }

    pub(crate) fn poll_drawings(&mut self, cx: &mut Context<Self>) {
        if self.source_mode || self.drawings.running.is_some() {
            return;
        }
        let Some((path, token)) = self
            .drawings
            .requested
            .iter()
            .filter_map(|path| {
                self.drawings
                    .entries
                    .iter()
                    .find(|entry| &entry.path == path)
            })
            .find_map(|entry| match &entry.content {
                Content::Pending(token) => Some((entry.path.clone(), token.clone())),
                _ => None,
            })
        else {
            return;
        };
        self.drawings.running = Some(token.clone());
        let task = cx.background_spawn(async move {
            ::drawing::persistence::read(&path, ::drawing::Limits::default())
        });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            entity
                .update(cx, |this, cx| {
                    if this
                        .drawings
                        .running
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(t, &token))
                    {
                        this.drawings.running = None;
                        if let Some(entry) = this.drawings.entries.iter_mut().find(|entry| {
                            matches!(&entry.content, Content::Pending(current) if Arc::ptr_eq(current, &token))
                        }) {
                            entry.content = Content::Disk(
                                result
                                    .map(|scene| drawing_ui::PreviewSource::new(Arc::new(scene), Some(entry.path.clone())))
                                    .map_err(|error| i18n::Message::from(error.to_string())),
                            );
                            cx.notify();
                        }
                    }
                })
                .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Content, DrawingCache, DrawingEmbed, Editor, FrameLink, Scene};
    use ::drawing::{Geometry, Limits, frame_link::ClipboardFrame, frames};
    use drawing_ui::{CanvasCommand, DrawingEditor};
    use gpui::{AppContext, ClipboardItem, IntoElement, TestAppContext, point, px, size};
    use std::{cell::Cell, rc::Rc, sync::Arc};

    const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw");

    fn framed_scene() -> Scene {
        let mut scene = ::drawing::excalidraw::decode(FIXTURE, Limits::default()).unwrap();
        scene.elements.push(frames::new(
            "main-frame".into(),
            Geometry {
                x: 290.,
                y: 160.,
                width: 180.,
                height: 140.,
            },
        ));
        frames::capture(&mut scene, "main-frame");
        for element in &mut scene.elements {
            element.metadata.index = None;
        }
        scene
    }

    #[gpui::test]
    fn obsidian_markdown_embed_loads_as_a_native_preview(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagram.excalidraw.md");
        let scene = ::drawing::excalidraw::decode(FIXTURE, ::drawing::Limits::default()).unwrap();
        ::drawing::persistence::save(&scene, &path, ::drawing::Limits::default()).unwrap();
        let source = "![[./diagram.excalidraw.md|200]]\n";
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut e = Editor::with_contents(None, source, cx);
            e.path = Some(dir.path().join("note.md"));
            e
        });
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.update(visual, |e, cx| {
            assert_eq!(e.drawing_dependencies(), vec![path]);
            e.poll_drawings(cx);
        });
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            assert!(e.drawings.entries[0].source().unwrap().is_some());
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }

    #[gpui::test]
    fn prefetch_reverses_direction_without_dispatching_old_requests(cx: &mut TestAppContext) {
        use std::time::{Duration, Instant};
        cx.update(theme::init);
        let source = (0..65)
            .map(|i| match i {
                12 | 15 | 22 | 32 | 45 => format!("![[{i}.excalidraw]]\n"),
                _ => "body\n".into(),
            })
            .collect::<String>();
        let dir = tempfile::tempdir().unwrap();
        let editor = cx.new(|cx| Editor::with_contents(None, &source, cx));
        editor.update(cx, |e, cx| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while e.outline_revision.is_none() {
                e.poll_analysis(cx);
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
            let file = |i| dir.path().join(format!("{i}.excalidraw"));
            e.path = Some(dir.path().join("note.md"));
            e.scroll_heights.reset(65);
            let page = px(10. * e.line_height());
            e.top = 20;
            e.prefetch_media(page, cx);
            assert_eq!(e.drawings.requested, [file(32)]);
            e.top = 19;
            // 15 is inside a folded section, not part of either screen.
            e.folded_sections.push(15..16);
            e.sync_section_heights();
            for _ in 0..2 {
                e.drawings.begin_frame();
                e.drawings.request(file(22), cx).unwrap();
                e.prefetch_media(page, cx);
                assert_eq!(e.drawings.requested, [file(22), file(12)]);
            }
            e.poll_drawings(cx);
            let token = e.drawings.running.as_ref().unwrap();
            assert!(e.drawings.entries.iter().any(|entry| entry.path == file(22)
                && matches!(&entry.content, Content::Pending(t) if Arc::ptr_eq(t, token))));
            e.source_mode = true;
            e.drawings.begin_frame();
            e.prefetch_media(page, cx);
            assert!(e.drawings.requested.is_empty());
        });
    }

    #[gpui::test]
    fn preview_budget_never_evicts_visible_entries_or_releases_a_running_load(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            let mut cache = DrawingCache::default();
            for index in 0..8 {
                assert!(
                    cache
                        .request(format!("{index}.excalidraw").into(), cx)
                        .unwrap()
                        .is_none()
                );
            }
            assert!(cache.request("overflow.excalidraw".into(), cx).is_err());
            assert_eq!(cache.entries.len(), 8);
            let Content::Pending(old) = &cache.entries[0].content else {
                panic!("new entries must be queued");
            };
            let old = old.clone();
            cache.running = Some(old.clone());
            cache.begin_frame();
            cache.request("next.excalidraw".into(), cx).unwrap();
            assert_eq!(cache.entries.len(), 8);
            assert!(!cache.entries.iter().any(|entry| {
                matches!(&entry.content, Content::Pending(token) if Arc::ptr_eq(token, &old))
            }));
            cache.invalidate(None);
            assert!(Arc::ptr_eq(cache.running.as_ref().unwrap(), &old));
            assert!(cache.entries.iter().all(|e| e.source().unwrap().is_none()));
        });
    }

    #[gpui::test]
    fn previews_load_natively_and_invalidation_rejects_old_results(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagram.excalidraw");
        std::fs::write(&path, FIXTURE).unwrap();
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut e = Editor::with_contents(None, "![[./diagram.excalidraw|200]]\nafter\n", cx);
            e.path = Some(dir.path().join("note.md"));
            e
        });
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.update(visual, |e, cx| {
            assert_eq!(e.drawing_dependencies(), vec![path.clone()]);
            e.poll_drawings(cx);
            assert!(e.drawings.running.is_some());
            e.invalidate_drawing(None, cx);
            // Invalidating does not allow a second concurrent job.
            e.poll_drawings(cx);
        });
        visual.run_until_parked();
        editor.update(visual, |e, cx| {
            assert!(e.drawings.entries[0].source().unwrap().is_none());
            assert!(e.drawings.running.is_none());
            e.poll_drawings(cx);
        });
        visual.run_until_parked();
        let original_size = editor.read_with(visual, |e, _| {
            e.drawings.entries[0]
                .source()
                .unwrap()
                .unwrap()
                .preview()
                .natural_size()
        });
        let mut scene =
            ::drawing::excalidraw::decode(FIXTURE, ::drawing::Limits::default()).unwrap();
        scene.elements[0].geometry.x += 2000.;
        ::drawing::persistence::save(&scene, &path, ::drawing::Limits::default()).unwrap();
        editor.update(visual, |e, cx| {
            e.invalidate_drawing(Some(&path), cx);
            e.poll_drawings(cx);
        });
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            let preview = e.drawings.entries[0].source().unwrap().unwrap().preview();
            assert_ne!(preview.natural_size(), original_size);
        });
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.read_with(visual, |e, _| {
            assert!(e.painted[0].image.is_some());
            assert_eq!(
                e.buffer.rope().to_string(),
                "![[./diagram.excalidraw|200]]\nafter\n"
            );
        });
    }

    #[gpui::test]
    fn pasting_a_frame_keeps_one_source_file_and_one_undo_step(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("白板 [v2] #1%.excalidraw.md");
        ::drawing::persistence::save(&framed_scene(), &path, Limits::default()).unwrap();
        let link = FrameLink::for_file(&path, "main-frame".into()).unwrap();
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut e = Editor::with_contents(None, "before", cx);
            e.path = Some(dir.path().join("note.md"));
            e.cursor = 6;
            e.anchor = 6;
            e
        });
        let inserted = editor.update(visual, |e, cx| {
            e.paste_clipboard(
                ClipboardItem::new_string_with_json_metadata(
                    "editable clipboard".into(),
                    ClipboardFrame::NoteFrame { source: Some(link) },
                ),
                cx,
            );
            let inserted = e.buffer.rope().to_string();
            assert!(inserted.starts_with("before\n![[./%"));
            assert!(inserted.ends_with("#frame=main-frame]]\n"));
            e.execute(crate::interaction::Command::Undo, cx);
            assert_eq!(e.buffer.rope().to_string(), "before");
            e.execute(crate::interaction::Command::Redo, cx);
            assert_eq!(e.buffer.rope().to_string(), inserted);
            inserted
        });
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.update(visual, |e, cx| {
            assert_eq!(e.drawing_dependencies(), vec![path.clone()]);
            e.poll_drawings(cx);
        });
        visual.run_until_parked();
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), inserted);
            let paint = e.painted[1].image.as_ref().unwrap();
            assert!(paint.controls().backdrop, "the native preview loaded");
            assert_eq!(paint.controls().bounds.size, size(px(180.), px(140.)));
        });
    }

    #[gpui::test]
    fn frame_paste_accepts_untitled_notes_but_not_code_or_unsaved_whiteboards(
        cx: &mut TestAppContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let link = FrameLink::for_file(&directory.path().join("drawing.excalidraw"), "test".into())
            .unwrap();
        let destination = link.destination(None);
        for (original, cursor, source, expected, status) in [
            (
                "before",
                6,
                Some(link.clone()),
                format!("before\n![[{destination}]]\n"),
                None,
            ),
            (
                "```\ncode\n```",
                8,
                Some(link),
                "```\ncode\n```".into(),
                Some("paste.body_only"),
            ),
            (
                "before",
                6,
                None,
                "before".into(),
                Some("drawing.frame_save_first"),
            ),
            (
                "before",
                6,
                Some(FrameLink {
                    path: "relative.excalidraw".into(),
                    id: "test".into(),
                }),
                "before".into(),
                Some("drawing.frame_invalid"),
            ),
        ] {
            let editor = cx.new(|cx| Editor::with_contents(None, original, cx));
            editor.update(cx, |e, cx| {
                e.cursor = cursor;
                e.anchor = cursor;
                e.paste_clipboard(
                    ClipboardItem::new_string_with_json_metadata(
                        "editable clipboard".into(),
                        ClipboardFrame::NoteFrame { source },
                    ),
                    cx,
                );
                assert_eq!(e.buffer.rope().to_string(), expected);
                if let Some(key) = status {
                    assert_eq!(e.status, i18n::t!(key));
                }
            });
        }
    }

    #[gpui::test]
    fn frame_and_full_scene_share_cache_across_disk_and_open_draft(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagram.excalidraw");
        let scene = framed_scene();
        ::drawing::persistence::save(&scene, &path, Limits::default()).unwrap();
        let original_size = drawing_ui::PreviewSource::new(Arc::new(scene), None)
            .preview()
            .natural_size();
        let frame_size = (180, 140);
        let note = dir.path().join("note.md");
        let frame = || {
            DrawingEmbed::resolve("./diagram.excalidraw#frame=main-frame", Some(&note))
                .unwrap()
                .unwrap()
        };
        let full = || {
            DrawingEmbed::resolve("./diagram.excalidraw", Some(&note))
                .unwrap()
                .unwrap()
        };
        let (canvas, visual) =
            cx.add_window_view(|window, cx| DrawingEditor::new(Some(path.clone()), window, cx));
        visual.run_until_parked();
        let canvas_source = canvas.downgrade();
        let calls = Rc::new(Cell::new(0));
        let editor = visual.new(|cx| {
            let mut e = Editor::with_contents(None, "", cx);
            let calls = calls.clone();
            e.set_drawing_draft_source(move |path, cx| {
                calls.set(calls.get() + 1);
                canvas_source.upgrade()?.read(cx).draft_for_embed(path)
            });
            e
        });
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                assert!(e.drawing_preview(frame(), cx).unwrap().is_none());
                assert!(e.drawing_preview(full(), cx).unwrap().is_none());
                assert_eq!(calls.get(), 1);
                assert_eq!(e.drawing_dependencies(), vec![path.clone()]);
                e.poll_drawings(cx);
            });
            canvas.update(cx, |drawing, cx| {
                drawing.run_canvas_command(CanvasCommand::SelectAll, window, cx);
                drawing.run_canvas_command(CanvasCommand::Cut, window, cx);
                assert!(drawing.is_dirty());
            });
            // While the saved scene is still loading, the open draft already
            // knows that the frame has been deleted.
            editor.update(cx, |e, cx| {
                e.drawings.begin_frame();
                assert!(e.drawing_preview(frame(), cx).is_err());
                assert_ne!(
                    e.drawing_preview(full(), cx)
                        .unwrap()
                        .unwrap()
                        .natural_size(),
                    original_size
                );
                assert_eq!(calls.get(), 2);
                assert!(matches!(e.drawings.entries[0].content, Content::Draft(_)));
            });
        });
        visual.run_until_parked();
        editor.read_with(visual, |e, _| {
            let entry = &e.drawings.entries[0];
            assert!(e.drawings.running.is_none());
            assert!(matches!(entry.content, Content::Draft(_)));
        });
        canvas.update_in(visual, |drawing, window, cx| {
            drawing.run_canvas_command(CanvasCommand::Undo, window, cx);
            assert!(!drawing.is_dirty());
        });
        editor.update(visual, |e, cx| {
            // Undo returned to the saved scene. A previous disk job cannot
            // fill this new entry or overwrite an in-memory draft.
            e.drawings.begin_frame();
            assert!(e.drawing_preview(frame(), cx).unwrap().is_none());
            e.poll_drawings(cx);
        });
        visual.run_until_parked();
        editor.update(visual, |e, cx| {
            assert_eq!(
                e.drawing_preview(full(), cx)
                    .unwrap()
                    .unwrap()
                    .natural_size(),
                original_size
            );
            assert_eq!(
                e.drawing_preview(frame(), cx)
                    .unwrap()
                    .unwrap()
                    .natural_size(),
                frame_size
            );
            assert_eq!(e.drawing_dependencies(), vec![path.clone()]);
        });
        // A disk edit at the same ID changes the frame's layout, not the link.
        let mut changed = framed_scene();
        let element = changed
            .elements
            .iter_mut()
            .find(|e| e.id == "main-frame")
            .unwrap();
        element.geometry.width = 260.;
        element.geometry.height = 160.;
        element.kind = ::drawing::ElementKind::Frame {
            name: Some("Renamed".into()),
        };
        ::drawing::persistence::save(&changed, &path, Limits::default()).unwrap();
        editor.update(visual, |e, cx| {
            e.invalidate_drawing(Some(&path), cx);
            e.poll_drawings(cx);
        });
        visual.run_until_parked();
        editor.update(visual, |e, cx| {
            assert_eq!(
                e.drawing_preview(frame(), cx)
                    .unwrap()
                    .unwrap()
                    .natural_size(),
                (260, 160)
            );
        });
    }
}
