//! Paste clipboard text, tables and standalone embeds into Markdown.
use super::*;
use ::drawing::frame_link::{ClipboardFrame, FrameLink};
use ::media::{
    Attachment, MAX_IMAGE_FILE_BYTES, is_image_path, prepare_attachment, read_image_file,
};

enum ImageInput {
    Clipboard(Vec<u8>),
    File(PathBuf),
}

/// Capture both formats together, even if a pending Select All defers the
/// paste. GPUI can return no item when the clipboard only contains HTML.
pub(super) fn read_clipboard(cx: &App) -> Option<(ClipboardItem, Option<String>)> {
    let item = cx.read_from_clipboard();
    let html = ui::clipboard_html(cx);
    let item = item.or_else(|| {
        html.as_ref().map(|_| ClipboardItem {
            entries: Vec::new(),
        })
    })?;
    Some((item, html))
}

impl ImageInput {
    fn from_paths(paths: &[PathBuf]) -> Result<Option<Self>, &'static str> {
        match paths {
            [path] if is_image_path(path) => Ok(Some(Self::File(path.clone()))),
            [_, _, ..] if paths.iter().all(|path| is_image_path(path)) => {
                Err(i18n::t!("paste.single_image"))
            }
            _ => Ok(None),
        }
    }

    // Explorer can advertise both a file and a bitmap. Prefer original bytes
    // over a thumbnail, and either over any accompanying text.
    fn from_clipboard(item: &mut ClipboardItem) -> Result<Option<Self>, &'static str> {
        let mut bitmap = None;
        for entry in &mut item.entries {
            match entry {
                ClipboardEntry::ExternalPaths(paths) => {
                    if let Some(file) = Self::from_paths(paths.paths())? {
                        return Ok(Some(file));
                    }
                }
                ClipboardEntry::Image(image) if bitmap.is_none() => {
                    bitmap = Some(Self::Clipboard(std::mem::take(&mut image.bytes)));
                }
                _ => {}
            }
        }
        Ok(bitmap)
    }
}

struct BlockPaste {
    range: Range<usize>,
    eol: &'static str,
    leading_break: bool,
}

impl BlockPaste {
    fn capture(editor: &Editor) -> Result<Self, &'static str> {
        Self::for_range(editor, editor.selection())
    }

    fn for_range(editor: &Editor, mut range: Range<usize>) -> Result<Self, &'static str> {
        if editor.loading || editor.mermaid_inspector.is_some() || editor.marked.is_some() {
            return Err(i18n::t!("paste.busy"));
        }
        if range.is_empty() && editor.in_media_preview(range.start) {
            return Err(i18n::t!("paste.position"));
        }
        if range.is_empty() {
            let position = editor.rendered_caret(range.start);
            range = position..position;
        }
        let rope = editor.buffer.rope();
        // Only insert standalone blocks in top-level prose.
        for position in [range.start, range.end] {
            let row = rope.char_to_line(position);
            let projection = editor.project_row(row, 0).1;
            let source = language::line_window(&editor.buffer.snapshot(), row, 0);
            let prefix = language::BlockPrefix::parse(&source);
            if projection.rich.code
                || projection.rich.block.in_fence
                || editor.markdown_table_at(row).is_some()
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

    fn table_insertion(&self, editor: &Editor, mut table: String) -> String {
        // Keep adjacent paragraphs out of the table, reusing existing blank
        // lines. The serialized table already ends with one line break.
        let rope = editor.buffer.rope();
        let row = rope.char_to_line(self.range.start);
        if self.leading_break {
            table.insert_str(0, &self.eol.repeat(2));
        } else if row > 0 && !language::is_blank_row(&editor.buffer.snapshot(), row - 1) {
            table.insert_str(0, self.eol);
        }
        if self.range.end < rope.len_chars() && !matches!(rope.char(self.range.end), '\r' | '\n') {
            table.push_str(self.eol);
        }
        table
    }
}

struct PasteRequest {
    path: PathBuf,
    directory: PathBuf,
    inserted_at: chrono::NaiveDateTime,
    revision: u64,
    anchor: usize,
    cursor: usize,
    source_mode: bool,
    placement: BlockPaste,
}

impl PasteRequest {
    fn capture(editor: &Editor, cx: &App) -> Result<Self, &'static str> {
        let path = editor.path.clone().ok_or(i18n::t!("paste.save_first"))?;
        if editor.waiting_for_first_analysis || editor.code_language.is_some() {
            return Err(i18n::t!("paste.busy"));
        }
        let inserted_at = chrono::Local::now().naive_local();
        Ok(Self {
            directory: image_hosting::image_directory(&path, settings::get(cx), inserted_at)
                .map_err(|_| i18n::t!("paste.invalid_path"))?,
            inserted_at,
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
            && !editor.waiting_for_first_analysis
            && editor.code_language.is_none()
            && editor.marked.is_none()
            && editor.mermaid_inspector.is_none()
    }

    fn image_insertion(&self, filename: &str) -> Result<String, &'static str> {
        let path = self.directory.join(filename);
        let destination = path.to_str().ok_or(i18n::t!("paste.invalid_path"))?;
        #[cfg(windows)]
        let destination = &destination.replace('\\', "/");
        // Angle destinations allow spaces and unbalanced parentheses. Escape
        // punctuation that Markdown would otherwise treat as markup/entities.
        let escaped = destination
            .replace('\\', "\\\\")
            .replace('&', "\\&")
            .replace('<', "\\<")
            .replace('>', "\\>");
        let embed = if destination.contains([' ', '(', ')', '<', '>']) {
            format!("![图片](<{escaped}>)")
        } else {
            format!("![图片]({escaped})")
        };
        if embed.chars().count() > language::ROW_CHARS {
            return Err(i18n::t!("paste.invalid_path"));
        }
        Ok(self.placement.insertion(&embed))
    }
}

impl Editor {
    // Resolve against the rows just painted, without moving the user's caret or
    // changing the selection. The drop itself goes through the same cursor mapping.
    fn image_drop_caret(&self, pointer: Point<Pixels>) -> Option<Bounds<Pixels>> {
        if self.path.is_none()
            || self.waiting_for_first_analysis
            || self.code_language.is_some()
            || self.image_paste.is_some()
        {
            return None;
        }
        let position = self.cursor_destination(self.cursor, self.hit_test(pointer)?, false);
        let placement = BlockPaste::for_range(self, position..position).ok()?;
        let byte = self.buffer.rope().char_to_byte(placement.range.start);
        let row = self.painted.iter().rfind(|row| row.contains(byte))?;
        Some(Bounds::new(
            row.position(byte) - point(px(1.), px(0.)),
            size(px(2.), px(row.layout.line_height())),
        ))
    }

    pub(super) fn image_drop_guide(cx: &Context<Self>) -> impl IntoElement + use<> {
        let editor = cx.entity();
        div()
            .absolute()
            .inset_0()
            .invisible()
            .drag_over::<ExternalPaths>(|style, paths, _, _| {
                if matches!(paths.paths(), [path] if is_image_path(path)) {
                    style.visible()
                } else {
                    style
                }
            })
            .drag_over::<DraggedEntry>(|style, entry, _, _| {
                if is_image_path(&entry.0) {
                    style.visible()
                } else {
                    style
                }
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        let editor = editor.read(cx);
                        let Some(caret) = editor.image_drop_caret(window.mouse_position()) else {
                            return;
                        };
                        let color = rgb(editor.document_theme(cx).accent);
                        window.paint_quad(fill(caret, color));
                        // Caps distinguish the non-blinking drop guide from the editing caret.
                        for y in [caret.top(), caret.bottom() - px(2.)] {
                            let cap =
                                Bounds::new(point(caret.left() - px(3.), y), size(px(8.), px(2.)));
                            window.paint_quad(fill(cap, color));
                        }
                    },
                )
                .size_full(),
            )
    }

    pub(super) fn drop_external_paths(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.paths().iter().all(|path| is_image_path(path)) {
            self.drop_image(paths.paths(), window, cx);
        } else {
            window.dispatch_action(Box::new(OpenDroppedFiles(paths.clone())), cx);
        }
    }

    pub(super) fn drop_image(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = match ImageInput::from_paths(paths) {
            Ok(Some(input)) => input,
            Ok(None) => return,
            Err(message) => {
                self.status = message.into();
                cx.notify();
                return;
            }
        };
        if self.marked.is_some() || self.code_language.is_some() || self.image_paste.is_some() {
            self.status = i18n::t!("paste.busy").into();
            cx.notify();
            return;
        }
        if self.painted.is_empty()
            && let Some(bounds) = self.bounds
        {
            self.painted = self.layout_surface(bounds, window, cx);
        }
        let Some(position) = self.hit_test(window.mouse_position()) else {
            self.status = i18n::t!("paste.position").into();
            cx.notify();
            return;
        };
        window.focus(&self.focus, cx);
        self.context_menu = None;
        self.move_host_cursor(position, false, cx);
        self.import_image(input, cx);
    }

    #[cfg(test)]
    pub(crate) fn paste_clipboard(&mut self, item: ClipboardItem, cx: &mut Context<Self>) {
        self.paste_with_html(item, None, cx);
    }

    pub(super) fn paste_with_html(
        &mut self,
        mut item: ClipboardItem,
        html: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let text = item.text();
        if self.is_markdown() {
            if let [ClipboardEntry::String(entry)] = item.entries()
                && let Some(ClipboardFrame::NoteFrame { source }) = entry.metadata_json()
            {
                self.paste_frame(source, cx);
                return;
            }
            // Prefer editable Excel data over its preview bitmap, but leave
            // actual file selections to the image importer.
            if !item
                .entries()
                .iter()
                .any(|entry| matches!(entry, ClipboardEntry::ExternalPaths(_)))
            {
                let tsv = text.as_deref().filter(|t| t.contains('\t'));
                if !self.has_multi_cursor()
                    && self.code_language.is_none()
                    && (tsv.is_some() || html.is_some())
                    && let Ok(placement) = BlockPaste::capture(self)
                    && let Some(table) = html
                        .as_deref()
                        .and_then(|html| language::table_from_html(html, placement.eol))
                        .or_else(|| language::table_from_tsv(tsv?, placement.eol))
                {
                    let insertion = placement.table_insertion(self, table);
                    let start = placement.range.start;
                    self.replace(placement.range, &insertion, cx);
                    self.caret_reveal = Some(CaretReveal::Paste { start });
                    return;
                } else if let Some(text) = tsv {
                    self.paste_text(text, cx);
                    return;
                }
            }
            match ImageInput::from_clipboard(&mut item) {
                Ok(Some(input)) => {
                    self.import_image(input, cx);
                    return;
                }
                Err(message) => {
                    self.status = message.into();
                    cx.notify();
                    return;
                }
                Ok(None) => {}
            }
        }
        if let Some(text) = text {
            self.paste_text(&text, cx);
        }
    }

    pub(super) fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let revision = self.buffer.snapshot().revision;
        let start = self.selection().start;
        let text = self.normalized_paste_text(text);
        self.insert_text(&text, cx);
        if self.buffer.snapshot().revision != revision && self.code_language.is_none() {
            self.caret_reveal = Some(CaretReveal::Paste { start });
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
                let start = placement.range.start;
                self.replace(placement.range, &text, cx);
                self.caret_reveal = Some(CaretReveal::Paste { start });
            }
            Err(message) => {
                self.status = message.into();
                cx.notify();
            }
        }
    }

    fn import_image(&mut self, input: ImageInput, cx: &mut Context<Self>) {
        let request = match PasteRequest::capture(self, cx) {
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
        if matches!(&input, ImageInput::Clipboard(bytes) if bytes.len() > MAX_IMAGE_FILE_BYTES) {
            self.status = i18n::t!("paste.too_large").into();
            cx.notify();
            return;
        }
        let token = Arc::new(());
        self.image_paste = Some(token.clone());
        self.status = i18n::t!("paste.saving").into();
        let path = request.path.clone();
        let directory = request.directory.clone();
        let auto = self.embedded.is_none()
            && settings::get(cx).image_auto_upload
            && settings::get(cx).image_uploader != settings::ImageUploader::Disabled;
        let task = cx.background_spawn(async move {
            let bytes = match input {
                ImageInput::Clipboard(bytes) => bytes,
                ImageInput::File(source) => read_image_file(&source)?,
            };
            let file = prepare_attachment(&path, &directory, request.inserted_at, &bytes)?;
            Ok((file, auto.then_some(bytes)))
        });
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
        result: Result<(Attachment, Option<Vec<u8>>), i18n::Message>,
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
        let (file, upload) = match result {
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
        let text = match request.image_insertion(&filename) {
            Ok(text) => text,
            Err(message) => {
                self.status = message.into();
                cx.notify();
                return;
            }
        };
        if let Err(error) = file.commit() {
            self.status = i18n::t!("paste.keep_failed", error = error);
            cx.notify();
            return;
        }
        // Insert raw source in one transaction. Using the inline projection's
        // selection rewrite could retain delimiters around a standalone embed.
        let start = self
            .buffer
            .rope()
            .char_to_byte(request.placement.range.start);
        self.replace(request.placement.range, &text, cx);
        self.status = i18n::t!("paste.done").into();
        if let Some(bytes) = upload
            && settings::get(cx).image_auto_upload
        {
            self.auto_upload(start, &text, bytes, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{PasteRequest, prepare_attachment};
    use crate::{Editor, interaction::Command};
    use gpui::{
        AppContext, ClipboardEntry, ClipboardItem, ExternalPaths, FileDropEvent, Image,
        ImageFormat, IntoElement, MouseButton, TestAppContext, point, px, size,
    };
    use settings::ImageCopyMode;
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

    fn guide_at(visual: &mut gpui::VisualTestContext, position: gpui::Point<gpui::Pixels>) -> bool {
        visual.update(|window, cx| {
            let scale = window.scale_factor();
            window.painted_quads().iter().any(|quad| {
                quad.bounds.contains(&position.scale(scale))
                    && quad.bounds.size.width == px(2.).scale(scale)
                    && quad.background == gpui::rgb(theme::theme(cx).accent).into()
            })
        })
    }

    #[gpui::test]
    fn file_drop_uses_mouse_position_not_selection_and_copies_original(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.SVG");
        let bytes = include_bytes!("../../../tests/fixtures/markdown-basics.svg");
        std::fs::write(&source, bytes).unwrap();
        let document = dir.path().join("记录 (v2.md");
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| s.image_copy_mode = ImageCopyMode::DocumentAssets);
        });
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, "保留\nbeforeafter", cx);
            editor.path = Some(document.clone());
            editor.cursor = 2;
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        let position = editor.read_with(visual, |e, _| {
            let position = e.painted[1].position("保留\nbefore".len()) + point(px(0.), px(5.));
            assert_eq!(
                e.mouse_hit(position).unwrap().insertion,
                "保留\nbefore".chars().count()
            );
            position
        });
        let start = editor.read_with(visual, |e, _| {
            e.painted[1].position("保留\nbe".len()) + point(px(0.), px(5.))
        });
        visual.simulate_event(FileDropEvent::Entered {
            position: start,
            paths: ExternalPaths([source.clone()].into_iter().collect()),
        });
        assert!(guide_at(visual, start));
        visual.simulate_event(FileDropEvent::Pending { position });
        assert!(!guide_at(visual, start));
        assert!(guide_at(visual, position));
        editor.read_with(visual, |e, _| {
            assert_eq!((e.anchor, e.cursor), (0, 2));
            assert_eq!(e.buffer.rope().to_string(), "保留\nbeforeafter");
        });
        visual.simulate_event(FileDropEvent::Submit { position });
        visual.run_until_parked();
        assert!(!guide_at(visual, position));
        editor.update(visual, |e, cx| {
            let text = e.buffer.rope().to_string();
            assert!(
                text.starts_with("保留\nbefore\n![图片](") && text.ends_with("\nafter"),
                "{text} {}",
                e.status
            );
            let embed = language::ImageEmbed::from_line(text.lines().nth(2).unwrap()).unwrap();
            let path = media::resolve_image(&embed.destination, Some(&document)).unwrap();
            assert_eq!(path.parent().unwrap(), dir.path().join("记录 (v2.assets"));
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            assert_eq!(std::fs::read(&source).unwrap(), bytes);
            e.execute(Command::Undo, cx);
            assert_eq!(e.buffer.rope().to_string(), "保留\nbeforeafter");
        });
    }

    #[gpui::test]
    fn image_drop_guide_hides_outside_body_and_on_cancel(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(None, "text\n- list", cx);
            editor.path = Some(dir.path().join("note.md"));
            editor.source_mode = true;
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        let (body, list) = editor.read_with(visual, |e, _| {
            let offset = point(px(0.), px(5.));
            (
                e.painted[0].position(2) + offset,
                e.painted[1].position(8) + offset,
            )
        });
        let enter = |name: &str| FileDropEvent::Entered {
            position: body,
            paths: ExternalPaths([dir.path().join(name)].into_iter().collect()),
        };
        visual.simulate_event(enter("file.txt"));
        assert!(!guide_at(visual, body));
        visual.simulate_event(FileDropEvent::Exited);
        visual.simulate_event(enter("photo.png"));
        assert!(guide_at(visual, body));
        visual.simulate_event(FileDropEvent::Pending { position: list });
        assert!(!guide_at(visual, list));
        assert!(!guide_at(visual, body));
        visual.simulate_event(FileDropEvent::Pending { position: body });
        assert!(guide_at(visual, body));
        visual.simulate_event(FileDropEvent::Exited);
        assert!(!guide_at(visual, body));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[gpui::test]
    fn right_click_paste_supports_explorer_files_and_windows_bitmaps(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("photo.png");
        std::fs::write(&source, png().bytes()).unwrap();
        let document = dir.path().join("notes.v2.md");
        let bitmap = picture(image::ImageFormat::Bmp);
        let date = chrono::Local::now().format("%Y%m%d").to_string();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        for (mode, template, expected, file) in [
            (
                ImageCopyMode::Current,
                String::new(),
                dir.path().to_owned(),
                false,
            ),
            (
                ImageCopyMode::Custom,
                "图 &amp; 片/${filename}/${YYYYMMDD}".into(),
                dir.path().join("图 &amp; 片/notes.v2").join(&date),
                true,
            ),
            (
                ImageCopyMode::Custom,
                dir.path()
                    .join("absolute/${YYYYMMDD}/${filename}")
                    .to_str()
                    .unwrap()
                    .into(),
                dir.path().join("absolute").join(&date).join("notes.v2"),
                false,
            ),
        ] {
            cx.update(|cx| {
                settings::update(cx, |s| {
                    s.image_copy_mode = mode;
                    s.image_custom_path = template;
                });
                let mut item = ClipboardItem::new_image(&bitmap);
                if file {
                    // A file selection still wins over both text and a thumbnail.
                    item.entries.push("name\tvalue\nx\t1".to_owned().into());
                    item.entries
                        .push(ClipboardEntry::ExternalPaths(ExternalPaths(
                            [source.clone()].into_iter().collect(),
                        )));
                }
                cx.write_to_clipboard(item);
            });
            let (editor, visual) = cx.add_window_view(|_, cx| {
                let mut editor = Editor::with_contents(None, "abcd", cx);
                editor.path = Some(document.clone());
                editor
            });
            visual.simulate_resize(size(px(800.), px(600.)));
            let position = editor.read_with(visual, |e, _| {
                e.painted[0].position(2) + point(px(0.), px(5.))
            });
            visual.simulate_mouse_down(position, MouseButton::Right, Default::default());
            visual.simulate_mouse_up(position, MouseButton::Right, Default::default());
            let paste = visual.debug_bounds("menu-command-5").unwrap();
            visual.simulate_click(paste.center(), Default::default());
            visual.run_until_parked();
            editor.read_with(visual, |e, _| {
                let text = e.buffer.rope().to_string();
                assert!(
                    text.starts_with("ab\n![图片](") && text.ends_with("\ncd"),
                    "{text} {}",
                    e.status
                );
                let embed = language::ImageEmbed::from_line(text.lines().nth(1).unwrap()).unwrap();
                let path = media::resolve_image(&embed.destination, Some(&document)).unwrap();
                assert_eq!(path.parent().unwrap(), expected);
                assert_eq!(path.extension().unwrap(), if file { "png" } else { "bmp" });
                let original = if file { png() } else { bitmap.clone() };
                assert_eq!(std::fs::read(&path).unwrap(), original.bytes());
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn file_paste_rejects_multiple_or_invalid_images_and_preserves_text_paths(
        cx: &mut TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("broken.png");
        std::fs::write(&source, b"not an image").unwrap();
        let editor = cx.new(|cx| {
            let mut editor = Editor::with_contents(None, "keep", cx);
            editor.path = Some(dir.path().join("note.md"));
            editor.cursor = 4;
            editor
        });
        editor.update(cx, |editor, cx| {
            let paths = ExternalPaths([source.clone(), source.clone()].into_iter().collect());
            editor.paste_clipboard(ClipboardEntry::ExternalPaths(paths).into(), cx);
            assert_eq!(editor.status, i18n::t!("paste.single_image"));
            let path = ExternalPaths([source.clone()].into_iter().collect());
            editor.paste_clipboard(ClipboardEntry::ExternalPaths(path).into(), cx);
        });
        cx.run_until_parked();
        editor.update(cx, |editor, cx| {
            assert_eq!(editor.buffer.rope().to_string(), "keep");
            assert!(!dir.path().join("assets").exists());
            let text = source.to_str().unwrap();
            editor.paste_clipboard(ClipboardItem::new_string(text.into()), cx);
            assert_eq!(editor.buffer.rope().to_string(), text);
        });
    }

    #[gpui::test]
    fn spreadsheet_shortcuts_choose_table_or_text_over_a_preview_image(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let data = "名称\t数量\n苹果\t2\n";
        let source = "前文\r\n替换\r\n后文";
        for source_mode in [false, true] {
            for (keys, expected) in [
                (
                    "ctrl-v",
                    "\r\n| 名称 | 数量 |\r\n| --- | --- |\r\n| 苹果 | 2 |\r\n",
                ),
                ("ctrl-shift-v", data),
            ] {
                let (editor, visual) =
                    crate::basic_shortcut_tests::focused_editor(cx, source, |e| {
                        e.source_mode = source_mode;
                        e.anchor = 6;
                        e.cursor = 4;
                    });
                visual.update(|_, cx| {
                    cx.write_to_clipboard(ClipboardItem {
                        entries: vec![png().into(), data.to_owned().into()],
                    });
                });
                visual.simulate_keystrokes(keys);
                editor.read_with(visual, |e, _| {
                    assert_eq!(
                        e.buffer.rope().to_string(),
                        source.replace("替换", expected)
                    );
                    if !source_mode && keys == "ctrl-v" {
                        assert_eq!(e.table_at(2).unwrap().lines, 2..5);
                    }
                });
                visual.simulate_keystrokes("ctrl-z");
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), source)
                });
            }
        }
    }

    #[gpui::test]
    fn excel_html_precedes_tsv_and_bitmap_and_copies_back_as_a_grid(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let html = "<table><tr><td colspan=2>总计</td></tr><tr><td>1</td><td>2</td></tr></table>";
        let editor = cx.new(|cx| Editor::with_contents(None, "", cx));
        editor.update(cx, |e, cx| {
            let mut item = ClipboardItem::new_string("总计\t\r\n1\t2\r\n".into());
            item.entries
                .extend(ClipboardItem::new_image(&png()).entries);
            e.paste_with_html(item, Some(html.into()), cx);
            assert_eq!(
                e.buffer.rope().to_string(),
                "| 总计 | < |\n| --- | --- |\n| 1 | 2 |\n"
            );
            e.anchor = 0;
            e.cursor = e.buffer.rope().len_chars();
            e.execute(Command::Copy, cx);
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "总计\t\r\n1\t2"
            );
        });
    }

    #[gpui::test]
    fn spreadsheet_paste_only_creates_a_block_in_markdown_prose(cx: &mut TestAppContext) {
        let data = "a\tb\r\n1\t2\r\n";
        for source_mode in [false, true] {
            for (source, position, expected) in [
                ("", 0, "| a | b |\n| --- | --- |\n| 1 | 2 |\n".to_owned()),
                (
                    "前后",
                    1,
                    "前\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n后".to_owned(),
                ),
                ("```\n\n```", 4, format!("```\n{data}\n```")),
                (
                    "| x |\n| --- |",
                    2,
                    if source_mode {
                        format!("| {data}x |\n| --- |")
                    } else {
                        "| a\tb<br/>1\t2<br/>x |\n| --- |".to_owned()
                    },
                ),
            ] {
                let editor = cx.new(|cx| Editor::with_contents(None, source, cx));
                editor.update(cx, |e, cx| {
                    e.source_mode = source_mode;
                    (e.anchor, e.cursor) = (position, position);
                    e.paste_clipboard(ClipboardItem::new_string(data.into()), cx);
                    assert_eq!(e.buffer.rope().to_string(), expected, "{source_mode}");
                });
            }
        }
        let editor = cx.new(|cx| Editor::plain_text(None, cx));
        editor.update(cx, |e, cx| {
            e.paste_clipboard(ClipboardItem::new_string(data.into()), cx);
            assert_eq!(e.buffer.rope().to_string(), data);
        });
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
                editor.poll_media(cx);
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
                let request = PasteRequest::capture(editor, cx).unwrap();
                let token = Arc::new(());
                editor.image_paste = Some(token.clone());
                let file = prepare_attachment(
                    &request.path,
                    &request.directory,
                    request.inserted_at,
                    png().bytes(),
                )
                .unwrap();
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
                editor.finish_image_paste(request, token, Ok((file, None)), cx);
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
            editor.update(cx, |editor, cx| {
                editor.path = Some(Path::new("note.md").into());
                editor.cursor = cursor;
                editor.anchor = cursor;
                assert_eq!(
                    PasteRequest::capture(editor, cx)
                        .unwrap()
                        .image_insertion("image.png")
                        .unwrap(),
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
            editor.update(cx, |editor, cx| {
                editor.path = Some(Path::new("note.md").into());
                editor.cursor = editor.buffer.rope().line_to_char(row);
                editor.anchor = editor.cursor;
                assert!(PasteRequest::capture(editor, cx).is_err(), "{source}");
            });
        }
    }
}
