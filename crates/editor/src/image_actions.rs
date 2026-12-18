//! Image hit testing, user prompts and undoable updates to live Markdown.
use super::*;
use i18n::{Message, t};
use image_hosting::{Prepared, Request, uploader};
use language::ImageReference;
use std::{collections::HashMap, path::Path};

/// Track each original use, not just the path. A deleted/edited occurrence
/// must not be revived, even if the user inserts the same text elsewhere.
struct Pending {
    ticket: Arc<()>,
    ranges: HashMap<usize, Range<usize>>,
}

// Re-parse on a worker only when the user edited during a transfer. Tracking
// offsets alone cannot detect a changed reference definition or a new fence.
async fn complete(
    editor: &WeakEntity<Editor>,
    cx: &mut impl AppContext,
    ticket: &Arc<()>,
    document: &Option<PathBuf>,
    revision: u64,
    changes: Vec<(ImageReference, String)>,
) -> usize {
    let snapshot = editor
        .read_with(cx, |editor, _| editor.buffer.snapshot())
        .ok();
    let current = if let Some(snapshot) = snapshot
        && !changes.is_empty()
        && snapshot.revision != revision
    {
        Some(
            cx.background_spawn(async move {
                (
                    snapshot.revision,
                    language::image_references(&snapshot.rope.to_string()),
                )
            })
            .await,
        )
    } else {
        None
    };
    editor
        .update(cx, |editor, cx| {
            editor.apply_transfers(ticket, document, changes, current, cx)
        })
        .unwrap_or_default()
}

#[derive(Default)]
pub(super) struct Transfers {
    pending: Vec<Pending>,
    manual: bool,
}

impl Transfers {
    fn track<'a>(&mut self, uses: impl Iterator<Item = &'a ImageReference>) -> Arc<()> {
        let ticket = Arc::new(());
        self.pending.push(Pending {
            ticket: ticket.clone(),
            ranges: uses
                .map(|image| (image.bytes.start, image.bytes.clone()))
                .collect(),
        });
        ticket
    }

    pub fn rebase(&mut self, edits: &[text::InputEdit]) {
        for pending in &mut self.pending {
            for edit in edits {
                pending.ranges.retain(|_, bytes| {
                    if edit.old_end_byte <= bytes.start {
                        let delta = edit.new_end_byte as isize - edit.old_end_byte as isize;
                        *bytes = bytes.start.saturating_add_signed(delta)
                            ..bytes.end.saturating_add_signed(delta);
                        true
                    } else {
                        edit.start_byte >= bytes.end
                    }
                });
            }
        }
    }
}

impl Editor {
    pub(super) fn image_action_at(&self, point: Point<Pixels>) -> Option<ImageAction> {
        if self.embedded.is_some() || self.source_mode {
            return None;
        }
        let row = self.painted.iter().find(|row| {
            row.bounds.contains(&point)
                && (row.image.is_some() || !row.projection.cell_images.is_empty())
        })?;
        let (start, dest) = if row.image.is_some() {
            let line = self.buffer.rope().line(row.row).to_string();
            let start =
                self.buffer.rope().line_to_byte(row.row) + line.len() - line.trim_start().len();
            let embed = self.image_at(row.row)?;
            let start = match embed.syntax {
                language::ImageSyntax::Html { .. } => return None,
                // Transfer only the inner image. Preserve the surrounding link.
                language::ImageSyntax::Linked { .. } => start + 1,
                language::ImageSyntax::Plain => start,
            };
            (start, embed.destination)
        } else {
            let (range, _) = row
                .layout
                .inline_preview_bounds(row.origin)
                .find(|(_, bounds)| bounds.contains(&point))?;
            let (_, dest) = row
                .projection
                .cell_images
                .iter()
                .find(|(bytes, _)| bytes == range)?;
            (row.source_byte + range.start, dest.clone())
        };
        ImageAction::for_image(start, &dest, self.path())
    }

    pub(super) fn auto_upload(
        &mut self,
        start: usize,
        inserted: &str,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        let Some(mut image) = language::image_references(inserted).into_iter().next() else {
            return;
        };
        let failed = Message::new("hosting.auto_failed").arg("name", image.destination.clone());
        let provider = match uploader(settings::get(cx)) {
            Ok(uploader) => uploader,
            Err(error) => {
                cx.emit(EditorEvent::ImageTransferFailed(failed.arg("error", error)));
                return;
            }
        };
        image.bytes = start + image.bytes.start..start + image.bytes.end;
        let ticket = self.transfers.track(std::iter::once(&image));
        let document = self.path.clone();
        let revision = self.buffer.snapshot().revision;
        let task = cx.background_spawn(async move { provider.upload(&bytes) });
        cx.spawn(async move |editor, cx| {
            let result = task.await;
            let changes = match &result {
                Ok(url) => {
                    let replacement = image.replacement(url.as_str(), false);
                    vec![(image, replacement)]
                }
                Err(_) => Vec::new(),
            };
            let skipped = complete(&editor, cx, &ticket, &document, revision, changes).await;
            editor
                .update(cx, |_, cx| {
                    if let Some(error) = result
                        .err()
                        .map(|error| failed.arg("error", error))
                        .or_else(|| (skipped > 0).then(|| Message::new("hosting.changed")))
                    {
                        cx.emit(EditorEvent::ImageTransferFailed(error));
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    fn apply_transfers(
        &mut self,
        ticket: &Arc<()>,
        document: &Option<PathBuf>,
        changes: Vec<(ImageReference, String)>,
        current: Option<(u64, Vec<ImageReference>)>,
        cx: &mut Context<Self>,
    ) -> usize {
        let count = changes.len();
        let Some(index) = self
            .transfers
            .pending
            .iter()
            .position(|p| Arc::ptr_eq(&p.ticket, ticket))
        else {
            return count;
        };
        let pending = self.transfers.pending.swap_remove(index);
        if count == 0
            || self.path != *document
            || self.loading
            || self.marked.is_some()
            || self.has_multi_cursor()
            || self.code_language.is_some()
            || self.property_draft.is_some()
        {
            return count;
        }
        let before = self.buffer.snapshot();
        let changes = changes
            .into_iter()
            .filter_map(|(mut image, replacement)| {
                let bytes = pending.ranges.get(&image.bytes.start)?;
                if let Some((revision, images)) = &current {
                    image.bytes = bytes.clone();
                    let i = images
                        .binary_search_by_key(&bytes.start, |found| found.bytes.start)
                        .ok()?;
                    if *revision != before.revision || images[i] != image {
                        return None;
                    }
                }
                Some((
                    before.rope.byte_to_char(bytes.start)..before.rope.byte_to_char(bytes.end),
                    replacement,
                ))
            })
            .collect::<Vec<_>>();
        if changes.is_empty() {
            return count;
        }
        self.finish_vim_change();
        let selection = self.cursor_history();
        for (range, replacement) in changes.iter().rev() {
            for position in [&mut self.cursor, &mut self.anchor] {
                if *position >= range.end {
                    *position = *position - range.len() + replacement.chars().count();
                } else if *position > range.start {
                    *position = range.start;
                }
            }
        }
        let edits = self.buffer.replace_batch(
            changes
                .iter()
                .rev()
                .map(|(range, text)| (range.clone(), text.as_str())),
            Some(selection),
        );
        let merged = text::batch_extent(self.buffer.rope(), &edits).unwrap();
        self.publish_changes(&before, merged, &edits, cx);
        count - changes.len()
    }

    pub fn run_image_action(
        &mut self,
        action: ImageAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(snapshot) = self.markdown_snapshot() else {
            return;
        };
        if !action.available(settings::get(cx)) {
            return;
        }
        if self.transfers.manual || !self.transfers.pending.is_empty() {
            cx.emit(EditorEvent::ImageTransferNotice(Message::new(
                "hosting.busy",
            )));
            return;
        }
        let document = self.path.clone();
        let revision = snapshot.revision;
        let request = match Request::new(action, snapshot, document.clone(), settings::get(cx)) {
            Ok(request) => request,
            Err(error) => return cx.emit(EditorEvent::ImageTransferFailed(error)),
        };
        let export = (action == ImageAction::ExportPublished).then(|| {
            let parent = document
                .as_deref()
                .and_then(Path::parent)
                .unwrap_or(Path::new("."));
            let name = PathBuf::from(self.display_name()).with_extension("published.md");
            cx.prompt_for_new_path(parent, name.to_str())
        });
        self.transfers.manual = true;
        cx.notify();
        cx.spawn_in(window, async move |editor, cx| {
            let result = async {
                let target = if let Some(dialog) = export {
                    match dialog.await {
                        Ok(Ok(Some(path))) => Some(path),
                        Ok(Ok(None)) => return Ok(None),
                        _ => return Err(Message::new("hosting.export_failed")),
                    }
                } else {
                    None
                };
                let prepared = cx
                    .background_spawn(async move { request.prepare(target) })
                    .await?;
                finish_action(&editor, action, document, revision, prepared, cx).await
            }
            .await;
            editor
                .update(cx, |editor, cx| {
                    editor.transfers.manual = false;
                    match result {
                        Ok(None) => {}
                        Ok(Some(message)) => cx.emit(EditorEvent::ImageTransferNotice(message)),
                        Err(error) => cx.emit(EditorEvent::ImageTransferFailed(error)),
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }
}

async fn finish_action(
    editor: &WeakEntity<Editor>,
    action: ImageAction,
    document: Option<PathBuf>,
    revision: u64,
    prepared: Prepared,
    cx: &mut AsyncWindowContext,
) -> Result<Option<Message>, Message> {
    let transfer = match prepared {
        Prepared::Ready(transfer) => transfer,
        Prepared::Empty => return Ok(Some(Message::new("hosting.none"))),
        Prepared::Review(paths) => {
            if paths.is_empty() {
                return Ok(Some(Message::new("hosting.none")));
            }
            let list = paths
                .iter()
                .map(i18n::display_path)
                .collect::<Vec<_>>()
                .join("\n");
            let prompt = cx.update(|window, cx| {
                window.prompt(
                    PromptLevel::Info,
                    t!("hosting.unused"),
                    Some(&t!("hosting.review", paths = list)),
                    &[t!("common.cancel"), t!("hosting.reveal")],
                    cx,
                )
            });
            if let Ok(prompt) = prompt
                && matches!(prompt.await, Ok(1))
            {
                cx.update(|_, cx| cx.reveal_path(&paths[0])).ok();
            }
            return Ok(None);
        }
    };
    if let Some(detail) = transfer.confirmation() {
        let Ok(prompt) = cx.update(|window, cx| {
            window.prompt(
                PromptLevel::Warning,
                t!(action.label_key()),
                Some(&detail.to_string()),
                &[t!("common.cancel"), t!("hosting.continue")],
                cx,
            )
        }) else {
            return Ok(None);
        };
        if !matches!(prompt.await, Ok(1)) {
            return Ok(None);
        }
    }
    let ticket = editor
        .update(cx, |editor, _| {
            if editor.path != document || editor.buffer.snapshot().revision != revision {
                return None;
            }
            Some(editor.transfers.track(transfer.references()))
        })
        .ok()
        .flatten()
        .ok_or_else(|| Message::new("hosting.changed"))?;
    let mut report = cx.background_spawn(async move { transfer.run() }).await;
    let changes = report
        .as_mut()
        .map(|r| std::mem::take(&mut r.changes))
        .unwrap_or_default();
    let skipped = complete(editor, cx, &ticket, &document, revision, changes).await;
    let image_hosting::Report {
        clipboard,
        completed,
        failures,
        publishing,
        ..
    } = report?;
    if let Some(text) = clipboard {
        cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(text)))
            .ok();
    }
    if failures.is_empty() && skipped == 0 {
        let key = match action {
            ImageAction::Upload(_) | ImageAction::UploadAll => "hosting.uploaded",
            ImageAction::Download(_) | ImageAction::DownloadAll => "hosting.downloaded",
            ImageAction::Check => "hosting.checked",
            ImageAction::CopyPublished => return Ok(Some(Message::new("hosting.copied"))),
            ImageAction::ExportPublished => return Ok(Some(Message::new("hosting.exported"))),
            ImageAction::Unused => unreachable!("review is handled before transfer"),
        };
        return Ok(Some(Message::new(key).arg("count", completed.to_string())));
    }
    let uploading = matches!(action, ImageAction::Upload(_) | ImageAction::UploadAll);
    if uploading
        && completed == 0
        && skipped == 0
        && let [error] = failures.as_slice()
    {
        return Err(Message::new("hosting.upload_failed").arg("error", error.clone()));
    }
    let mut message = t!(
        if uploading || publishing {
            "hosting.upload_summary"
        } else {
            "hosting.summary"
        },
        completed = completed,
        failed = failures.len(),
        skipped = skipped
    );
    for failure in failures.iter().take(10) {
        message.push('\n');
        message.push_str(&failure.to_string());
    }
    if publishing {
        message.push('\n');
        message.push_str(t!("hosting.not_published"));
    }
    Err(message.into())
}

#[cfg(test)]
mod tests {
    use crate::{Command, Editor};
    use gpui::{AppContext, ClipboardItem, Image, ImageFormat, TestAppContext, VisualTestContext};

    #[gpui::test]
    fn stale_images_are_not_restored_or_redirected(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let original = "![one](a.png)\n\n![two](b.png)\n\n![three][id]\n\n[id]: c.png\n";
        let editor = cx.new(|cx| Editor::with_contents(None, original, cx));
        editor.update(cx, |e, cx| {
            e.source_mode = true;
            let images = language::image_references(original);
            let ticket = e.transfers.track(images.iter());
            let changes = images
                .iter()
                .map(|image| {
                    (
                        image.clone(),
                        image.replacement("https://example.org/x", false),
                    )
                })
                .collect();
            let pos = original.find("c.png").unwrap();
            e.replace(pos..pos + 1, "d", cx);
            e.replace(images[1].bytes.clone(), "", cx);
            e.replace(0..0, "中文\n", cx);
            let before = e.buffer.snapshot();
            let current = language::image_references(&before.rope.to_string());
            let skipped = e.apply_transfers(
                &ticket,
                &None,
                changes,
                Some((before.revision, current)),
                cx,
            );
            assert_eq!(skipped, 2);
            assert_eq!(
                e.buffer.rope().to_string(),
                before
                    .rope
                    .to_string()
                    .replace("a.png", "https://example.org/x")
            );
            assert_eq!(e.cursor, 3);
            e.execute(Command::Undo, cx);
            assert_eq!(e.buffer.rope(), &before.rope);
        });
    }

    #[cfg(unix)]
    #[gpui::test]
    fn only_new_pastes_auto_upload_and_failures_leave_local_links(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("mock.sh");
        std::fs::write(&tool, "echo https://example.invalid/pasted.png\n").unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            assert!(!settings::get(cx).image_auto_upload);
            assert_eq!(
                settings::get(cx).image_uploader,
                settings::ImageUploader::Disabled
            );
            settings::update(cx, |s| {
                s.image_uploader = settings::ImageUploader::Custom;
                s.image_upload_command = format!("sh '{}'", tool.display());
                s.image_auto_upload = true;
            });
        });
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut e = Editor::with_contents(None, "", cx);
            e.path = Some(dir.path().join("note.md"));
            e.source_mode = true;
            window.focus(&e.focus, cx);
            e
        });
        let paste = |visual: &mut VisualTestContext| {
            editor.update(visual, |e, cx| {
                let png = Image::from_bytes(ImageFormat::Png, image_hosting::test_image());
                e.paste_clipboard(ClipboardItem::new_image(&png), cx);
            });
            visual.run_until_parked();
        };
        paste(visual);
        editor.update(visual, |e, cx| {
            assert!(
                e.buffer
                    .rope()
                    .to_string()
                    .contains("https://example.invalid/pasted.png")
            );
            e.execute(Command::Undo, cx);
            assert!(e.buffer.rope().to_string().contains("./assets/"));
        });
        let failed = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let observed = failed.clone();
        let _subscription = visual.update(|_, cx| {
            cx.subscribe(&editor, move |_, event, _| {
                if let crate::EditorEvent::ImageTransferFailed(message) = event {
                    *observed.borrow_mut() = message.render(i18n::Locale::SimplifiedChinese);
                }
            })
        });
        std::fs::write(&tool, "echo 'HTTP 403' >&2\nexit 1\n").unwrap();
        paste(visual);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string().matches("./assets/").count(), 2);
            let feedback = failed.borrow();
            assert!(feedback.contains("已保留本地图片：./assets/"));
            assert!(feedback.contains("退出码 1") && feedback.contains("HTTP 403"));
            assert_eq!(
                std::fs::read_dir(dir.path().join("assets"))
                    .unwrap()
                    .count(),
                2
            );
        });
    }
}
