//! Paste standalone embeds without splitting structured Markdown blocks.
use super::*;
use ::drawing::frame_link::{ClipboardFrame, FrameLink};
use ::media::{Attachment, MAX_IMAGE_FILE_BYTES, prepare_attachment};

struct BlockPaste {
    range: Range<usize>,
    eol: &'static str,
    leading_break: bool,
}

impl BlockPaste {
    fn capture(editor: &Editor) -> Result<Self, &'static str> {
        if editor.loading || editor.mermaid_inspector.is_some() || editor.marked.is_some() {
            return Err(i18n::t!("paste.busy"));
        }
        if editor.selection().is_empty() && editor.in_media_preview(editor.cursor) {
            return Err(i18n::t!("paste.position"));
        }
        let mut range = editor.selection();
        if range.is_empty() {
            let position = editor.rendered_caret(range.start);
            range = position..position;
        }
        let rope = editor.buffer.rope();
        // The current preview supports top-level standalone images. Do not
        // silently split a table, code block, quote or list to import an image.
        for position in [range.start, range.end] {
            let row = rope.char_to_line(position);
            let projection = editor.project_row(row, 0).1;
            let source = language::line_window(&editor.buffer.snapshot(), row, 0);
            let prefix = language::BlockPrefix::parse(&source);
            if projection.rich.code
                || projection.rich.block.in_fence
                || editor.table_at(row).is_some()
                || projection.quote_depth > 0
                || !prefix.quote_markers.is_empty()
                || prefix.list.is_some()
                || prefix.indent >= 4
            {
                return Err(i18n::t!("paste.body_only"));
            }
        }
        let row = rope.char_to_line(range.start);
        let eol_row = if row + 1 == rope.len_lines() && row > 0 {
            row - 1
        } else {
            row
        };
        let line = rope.line(eol_row);
        let n = line.len_chars();
        let eol = if n >= 2 && line.char(n - 2) == '\r' && line.char(n - 1) == '\n' {
            "\r\n"
        } else {
            "\n"
        };
        Ok(Self {
            leading_break: range.start > 0 && rope.char(range.start - 1) != '\n',
            range,
            eol,
        })
    }

    fn insertion(&self, embed: &str) -> String {
        let before = if self.leading_break { self.eol } else { "" };
        format!("{before}{embed}{}", self.eol)
    }
}

struct PasteRequest {
    path: PathBuf,
    revision: u64,
    anchor: usize,
    cursor: usize,
    source_mode: bool,
    placement: BlockPaste,
}

impl PasteRequest {
    fn capture(editor: &Editor) -> Result<Self, &'static str> {
        let path = editor.path.clone().ok_or(i18n::t!("paste.save_first"))?;
        Ok(Self {
            path,
            revision: editor.buffer.snapshot().revision,
            anchor: editor.anchor,
            cursor: editor.cursor,
            source_mode: editor.source_mode,
            placement: BlockPaste::capture(editor)?,
        })
    }

    fn still_current(&self, editor: &Editor) -> bool {
        editor.path.as_ref() == Some(&self.path)
            && editor.buffer.snapshot().revision == self.revision
            && editor.anchor == self.anchor
            && editor.cursor == self.cursor
            && editor.source_mode == self.source_mode
            && !editor.loading
            && editor.marked.is_none()
            && editor.mermaid_inspector.is_none()
    }

    fn image_insertion(&self, filename: &str) -> String {
        self.placement
            .insertion(&format!("![图片](./assets/{filename})"))
    }
}

impl Editor {
    pub(crate) fn paste_clipboard(&mut self, item: ClipboardItem, cx: &mut Context<Self>) {
        // A copied image may also advertise text (for example its URL).
        // Prefer the image when GPUI supplies one; ordinary text keeps its
        // existing projection, table escaping and undo behavior.
        if self.is_markdown()
            && item
                .entries()
                .iter()
                .any(|entry| matches!(entry, ClipboardEntry::Image(_)))
        {
            let image = item
                .into_entries()
                .find_map(|entry| match entry {
                    ClipboardEntry::Image(image) => Some(image),
                    _ => None,
                })
                .unwrap();
            self.paste_image(image, cx);
        } else if self.is_markdown()
            && let [ClipboardEntry::String(entry)] = item.entries()
            && let Some(ClipboardFrame::NoteFrame { source }) = entry.metadata_json()
        {
            self.paste_frame(source, cx);
        } else if let Some(text) = item.text() {
            let revision = self.buffer.snapshot().revision;
            let text = self.normalized_paste_text(&text);
            self.insert_text(&text, cx);
            if self.buffer.snapshot().revision != revision && self.code_language.is_none() {
                self.reveal_paste_end = true;
            }
        }
    }

    fn paste_frame(&mut self, source: Option<FrameLink>, cx: &mut Context<Self>) {
        let request = (|| {
            if self.embedded.is_some() {
                return Err(i18n::t!("drawing.markdown_nested"));
            }
            if self.has_multi_cursor() || self.code_language.is_some() {
                return Err(i18n::t!("paste.position"));
            }
            let link = source.ok_or(i18n::t!("drawing.frame_save_first"))?;
            if !link.is_file_source() {
                return Err(i18n::t!("drawing.frame_invalid"));
            }
            let embed = format!("![[{}]]", link.destination(self.path.as_deref()));
            if embed.len() > language::ROW_CHARS {
                return Err(i18n::t!("drawing.frame_invalid"));
            }
            Ok((BlockPaste::capture(self)?, embed))
        })();
        match request {
            Ok((placement, embed)) => {
                let text = placement.insertion(&embed);
                self.replace(placement.range, &text, cx);
                self.reveal_paste_end = true;
            }
            Err(message) => {
                self.status = message.into();
                cx.notify();
            }
        }
    }

    fn paste_image(&mut self, image: gpui::Image, cx: &mut Context<Self>) {
        let request = match PasteRequest::capture(self) {
            Ok(request) => request,
            Err(message) => {
                self.status = message.into();
                cx.notify();
                return;
            }
        };
        if self.image_paste.is_some() {
            self.status = i18n::t!("paste.pending").into();
            cx.notify();
            return;
        }
        if image.bytes().len() > MAX_IMAGE_FILE_BYTES {
            self.status = i18n::t!("paste.too_large").into();
            cx.notify();
            return;
        }
        let token = Arc::new(());
        self.image_paste = Some(token.clone());
        self.status = i18n::t!("paste.saving").into();
        let path = request.path.clone();
        let task = cx.background_spawn(async move { prepare_attachment(&path, image.bytes()) });
        cx.spawn(async move |editor, cx| {
            let result = task.await;
            editor
                .update(cx, |editor, cx| {
                    editor.finish_image_paste(request, token, result, cx);
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn finish_image_paste(
        &mut self,
        request: PasteRequest,
        token: Arc<()>,
        result: Result<Attachment, i18n::Message>,
        cx: &mut Context<Self>,
    ) {
        if !self
            .image_paste
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, &token))
        {
            return;
        }
        self.image_paste = None;
        if !request.still_current(self) {
            self.status = i18n::t!("paste.cancelled").into();
            cx.notify();
            return;
        }
        let file = match result {
            Ok(file) => file,
            Err(error) => {
                self.status = i18n::t!("paste.failed", error = error);
                cx.notify();
                return;
            }
        };
        // The generated name is ASCII and contains no Markdown delimiters.
        let filename = file
            .path()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        let text = request.image_insertion(&filename);
        if let Err(error) = file.commit() {
            self.status = i18n::t!("paste.keep_failed", error = error);
            cx.notify();
            return;
        }
        // Insert raw source in one transaction. Using the inline projection's
        // selection rewrite could retain delimiters around a standalone embed.
        self.replace(request.placement.range, &text, cx);
        self.status = i18n::t!("paste.done").into();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{PasteRequest, prepare_attachment};
    use crate::{Editor, interaction::Command};
    use gpui::{
        AppContext, ClipboardItem, Image, ImageFormat, IntoElement, TestAppContext, point, px, size,
    };
    use std::{io::Cursor, path::Path, sync::Arc};

    fn picture(format: image::ImageFormat) -> Image {
        let mut bytes = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(32, 16, image::Rgb([240, 80, 30]))
            .write_to(&mut bytes, format)
            .unwrap();
        // Deliberately wrong metadata for non-PNG fixtures: sniff the actual bytes.
        Image::from_bytes(ImageFormat::Png, bytes.into_inner())
    }

    fn png() -> Image {
        picture(image::ImageFormat::Png)
    }

    #[gpui::test]
    fn clipboard_paste_inserts_preview_and_undo_redo_retains_attachment(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for eol in ["\n", "\r\n"] {
            let directory = tempfile::tempdir().unwrap();
            let document = directory.path().join("中文 note.md");
            let original = format!("前面{eol}选中{eol}后面");
            let image = png();
            let bytes = image.bytes().to_vec();
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, &original, cx);
                editor.path = Some(document.clone());
                editor.anchor = editor.buffer.rope().line_to_char(1);
                editor.cursor = editor.anchor + 2;
                window.focus(&editor.focus, cx);
                cx.write_to_clipboard(ClipboardItem::new_image(&image));
                editor
            });
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.simulate_keystrokes("ctrl-v");
            visual.run_until_parked();
            let (text, attachment) = editor.update(visual, |editor, cx| {
                assert!(editor.image_paste.is_none());
                let text = editor.buffer.rope().to_string();
                let embed = language::ImageEmbed::from_line(text.lines().nth(1).unwrap()).unwrap();
                let path = directory.path().join(&embed.destination);
                assert_eq!(std::fs::read(&path).unwrap(), bytes);
                assert_eq!(
                    text,
                    format!("前面{eol}![图片]({}){eol}{eol}后面", embed.destination)
                );
                assert!(!editor.in_image_preview(editor.cursor));
                editor.execute(Command::Undo, cx);
                assert_eq!(editor.buffer.rope().to_string(), original);
                assert!(path.exists(), "Undo must preserve the redo attachment");
                editor.execute(Command::Redo, cx);
                assert_eq!(editor.buffer.rope().to_string(), text);
                (text, path)
            });
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            editor.update(visual, |editor, cx| {
                assert!(editor.painted.iter().any(|row| row.image.is_some()));
                editor.poll_images(cx);
            });
            visual.run_until_parked();
            editor.update(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), text);
                assert!(attachment.exists());
            });
        }
    }

    #[gpui::test]
    fn stale_completion_cleans_up_without_touching_document(cx: &mut TestAppContext) {
        for change in 0..7 {
            let directory = tempfile::tempdir().unwrap();
            let editor = cx.new(|cx| {
                let mut editor = Editor::with_contents(None, "before", cx);
                editor.path = Some(directory.path().join("note.md"));
                editor.cursor = 6;
                editor.anchor = 6;
                editor
            });
            editor.update(cx, |editor, cx| {
                let request = PasteRequest::capture(editor).unwrap();
                let token = Arc::new(());
                editor.image_paste = Some(token.clone());
                let file = prepare_attachment(&request.path, png().bytes()).unwrap();
                let path = file.path().to_owned();
                match change {
                    0 => editor.cursor = 0,
                    1 => editor.replace(6..6, "changed", cx),
                    2 => editor.source_mode = true,
                    3 => editor.path = Some(directory.path().join("other.md")),
                    4 => editor.marked = Some(0..1),
                    5 => editor.image_paste = Some(Arc::new(())),
                    _ => editor.loading = true,
                }
                let text = editor.buffer.rope().to_string();
                editor.finish_image_paste(request, token, Ok(file), cx);
                assert_eq!(editor.buffer.rope().to_string(), text);
                assert!(!path.exists(), "stale change {change} must discard file");
            });
        }
    }

    #[gpui::test]
    fn duplicate_pastes_are_bounded_and_closing_cleans_pending_files(cx: &mut TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let editor = cx.new(|cx| {
            let mut editor = Editor::with_contents(None, "", cx);
            editor.path = Some(directory.path().join("note.md"));
            editor
        });
        editor.update(cx, |editor, cx| {
            editor.paste_clipboard(ClipboardItem::new_image(&png()), cx);
            let token = editor.image_paste.clone().unwrap();
            editor.paste_clipboard(ClipboardItem::new_image(&png()), cx);
            assert!(Arc::ptr_eq(editor.image_paste.as_ref().unwrap(), &token));
        });
        cx.run_until_parked();
        let assets = directory.path().join("assets");
        assert_eq!(std::fs::read_dir(&assets).unwrap().count(), 1);
        editor.update(cx, |editor, cx| {
            assert_eq!(
                editor.buffer.rope().to_string().matches("![图片]").count(),
                1
            );
            editor.paste_clipboard(ClipboardItem::new_image(&png()), cx);
        });
        drop(editor);
        cx.run_until_parked();
        assert_eq!(std::fs::read_dir(assets).unwrap().count(), 1);
    }

    #[gpui::test]
    fn text_paste_and_unsaved_image_policy(cx: &mut TestAppContext) {
        let editor = cx.new(|cx| Editor::with_contents(None, "", cx));
        editor.update(cx, |editor, cx| {
            editor.paste_clipboard(ClipboardItem::new_image(&png()), cx);
            assert!(editor.image_paste.is_none());
            assert_eq!(editor.status, i18n::t!("paste.save_first"));
            assert_eq!(editor.buffer.rope().len_chars(), 0);
            let text = "one\r\n\ttwo\rthree";
            editor.paste_clipboard(ClipboardItem::new_string(text.into()), cx);
            assert_eq!(editor.buffer.rope().to_string(), text);
        });
    }

    #[gpui::test]
    fn insertion_boundaries_and_unsupported_contexts(cx: &mut TestAppContext) {
        for (text, cursor, expected) in [
            ("", 0, "![图片](./assets/image.png)\n"),
            ("前后", 1, "\n![图片](./assets/image.png)\n"),
            ("before\n", 7, "![图片](./assets/image.png)\n"),
        ] {
            let editor = cx.new(|cx| Editor::with_contents(None, text, cx));
            editor.update(cx, |editor, _| {
                editor.path = Some(Path::new("note.md").into());
                editor.cursor = cursor;
                editor.anchor = cursor;
                assert_eq!(
                    PasteRequest::capture(editor)
                        .unwrap()
                        .image_insertion("image.png"),
                    expected
                );
            });
        }
        for (source, row) in [
            ("```rust\ncode\n```\n", 1),
            ("> quote\n", 0),
            ("- item\n", 0),
            ("| a |\n| --- |\n| b |\n", 2),
        ] {
            let editor = cx.new(|cx| Editor::with_contents(None, source, cx));
            editor.update(cx, |editor, _| {
                editor.path = Some(Path::new("note.md").into());
                editor.cursor = editor.buffer.rope().line_to_char(row);
                editor.anchor = editor.cursor;
                assert!(PasteRequest::capture(editor).is_err(), "{source}");
            });
        }
    }
}
