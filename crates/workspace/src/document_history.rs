//! The boundary between live editors and file history. Only this layer knows
//! how a document becomes UTF-8, or how to display and apply a stored version.
mod canvas;

use super::*;
use crate::compare::ReadOnlyText;
use crate::local_history::{self, Source, VersionId};
use canvas::CanvasView;
use gpui::prelude::*;
use std::{borrow::Cow, io, path::Path, sync::Arc};

/// Keep actual save results immutable until the background worker needs them.
pub(super) enum SavedContent {
    Text(text::Snapshot),
    Bytes(Arc<Vec<u8>>),
}

impl SavedContent {
    fn limit(&self, path: &Path) -> Option<usize> {
        match (self, DocumentKind::for_path(path)) {
            (Self::Text(_), DocumentKind::Markdown | DocumentKind::PlainText) => {
                Some(local_history::SAVE_LIMIT)
            }
            (Self::Bytes(_), DocumentKind::Drawing) => Some(32 * 1024 * 1024),
            _ => None,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Text(snapshot) => snapshot.rope.len_bytes(),
            Self::Bytes(bytes) => bytes.len(),
        }
    }

    fn body(&self) -> io::Result<Cow<'_, str>> {
        match self {
            Self::Text(snapshot) => Ok(Cow::Owned(snapshot.rope.to_string())),
            Self::Bytes(bytes) => std::str::from_utf8(bytes)
                .map(Cow::Borrowed)
                .map_err(io::Error::other),
        }
    }
}

impl Workspace {
    pub(super) fn record_save(
        &mut self,
        path: PathBuf,
        saved: SavedContent,
        cx: &mut Context<Self>,
    ) {
        let Some(limit) = saved.limit(&path) else {
            return;
        };
        if saved.len() > limit {
            self.show_transient_notice(
                i18n::Message::new("timeline.too_large")
                    .arg("limit", (limit / (1024 * 1024)).to_string()),
                cx,
            );
            return;
        }
        // Queue latency must not change the save coalescing window.
        let now = chrono::Utc::now().timestamp_millis();
        self.write_history(
            move |store| {
                store
                    .record_at(&path, &saved.body()?, Source::Save, None, now)
                    .map(|_| ())
            },
            cx,
        );
    }

    pub(super) fn timeline_owner(&self, cx: &App) -> Option<(usize, PathBuf, DocumentView)> {
        let (owner, origin) = match self.active_menu_document()? {
            DocumentView::Compare(view) => {
                let (id, path) = view.read(cx).history_origin()?;
                (id, Some(path))
            }
            DocumentView::Snapshot(view) => {
                let view = view.read(cx);
                (view.owner, Some(view.path.as_path()))
            }
            _ => (self.active, None),
        };
        let tab = self.tabs.iter().find(|tab| tab.id == owner)?;
        let path = tab.requested_path.as_ref()?;
        // A failed open, a Save As or a legacy recovered draft with an
        // incompatible file format must never receive a restoration.
        if origin.is_some_and(|source| source != path) {
            return None;
        }
        match (&tab.editor, DocumentKind::for_path(path)) {
            (DocumentView::Text(editor), DocumentKind::Markdown | DocumentKind::PlainText)
                if editor.read(cx).path().is_some() => {}
            (DocumentView::Drawing(editor), DocumentKind::Drawing)
                if editor.read(cx).history_available() => {}
            _ => return None,
        }
        Some((owner, path.clone(), tab.editor.clone()))
    }
}

impl DocumentView {
    pub(super) fn can_compare_history(&self, path: &Path, cx: &App) -> bool {
        self.text()
            .is_some_and(|editor| editor.read(cx).is_markdown())
            && DocumentKind::for_path(path) == DocumentKind::Markdown
    }

    pub(super) fn capture_history(
        &self,
        restore: bool,
        window: &Window,
        cx: &App,
    ) -> Result<Capture, i18n::Message> {
        match self {
            Self::Text(editor) => editor
                .read(cx)
                .history_snapshot()
                .map(Capture::Text)
                .ok_or_else(|| i18n::Message::new("files.busy")),
            Self::Drawing(editor) => editor
                .read(cx)
                .history_snapshot(restore, window, cx)
                .map(Capture::Drawing),
            _ => Err(i18n::Message::new("timeline.unavailable")),
        }
    }
}

pub(super) enum Capture {
    Text(text::Snapshot),
    Drawing(drawing_ui::HistorySnapshot),
}

impl Capture {
    pub(super) fn encode(&self, path: &Path) -> io::Result<String> {
        match self {
            Self::Text(snapshot) => Ok(snapshot.rope.to_string()),
            Self::Drawing(snapshot) => snapshot.encode(path),
        }
    }

    pub(super) fn prepare(self, path: &Path, body: String) -> io::Result<Restore> {
        match self {
            Self::Text(snapshot) => Ok(Restore::Text(snapshot.revision, body)),
            Self::Drawing(snapshot) => Ok(Restore::Drawing(snapshot, decode_scene(path, body)?)),
        }
    }
}

fn decode_scene(path: &Path, body: String) -> io::Result<Box<drawing::Scene>> {
    drawing::file_format::decode_shared(
        path,
        Arc::new(body.into_bytes()),
        drawing::Limits::default(),
    )
    .map(|loaded| Box::new(loaded.scene))
    .map_err(io::Error::other)
}

pub(super) enum Restore {
    Text(u64, String),
    Drawing(drawing_ui::HistorySnapshot, Box<drawing::Scene>),
}

impl Restore {
    pub(super) fn apply(
        self,
        editor: &DocumentView,
        workspace: &Workspace,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        match (editor, self) {
            (DocumentView::Text(editor), Self::Text(revision, body)) => {
                editor.update(cx, |e, cx| e.restore_history(revision, &body, cx))
            }
            (DocumentView::Drawing(editor), Self::Drawing(before, scene)) => {
                let restored =
                    editor.update(cx, |e, cx| e.restore_history(before, *scene, window, cx));
                if restored {
                    workspace.invalidate_drawing_previews(cx);
                }
                restored
            }
            _ => false,
        }
    }
}

/// One tab identity for every kind of read-only version. The content has no
/// save handler, requested file path, or session entry.
pub(super) struct SnapshotView {
    pub owner: usize,
    pub path: PathBuf,
    pub version: VersionId,
    pub title: String,
    pub focus: FocusHandle,
    content: AnyView,
    markdown: bool,
}

pub(super) enum Preview {
    Text(text::Snapshot, bool),
    Drawing(Box<drawing::Scene>),
}

impl Preview {
    pub(super) fn decode(path: &Path, body: String) -> io::Result<Self> {
        match DocumentKind::for_path(path) {
            DocumentKind::Drawing => Ok(Self::Drawing(decode_scene(path, body)?)),
            kind => Ok(Self::Text(
                text::Buffer::new(text::Rope::from_str(&body)).snapshot(),
                kind == DocumentKind::Markdown,
            )),
        }
    }
}

impl SnapshotView {
    pub(super) fn new(
        owner: usize,
        path: PathBuf,
        version: VersionId,
        time: String,
        preview: Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = format!(
            "{} · {time}",
            i18n::display_path(path.file_name().unwrap_or_default())
        );
        let (content, focus, markdown) = match preview {
            Preview::Text(snapshot, markdown) => {
                let view = cx
                    .new(|cx| ReadOnlyText::snapshot(path.clone(), snapshot, markdown, window, cx));
                let focus = view.read(cx).focus.clone();
                (AnyView::from(view), focus, markdown)
            }
            Preview::Drawing(scene) => {
                let source = drawing_ui::PreviewSource::new(Arc::from(scene), Some(path.clone()));
                let view = cx.new(|cx| CanvasView::new(source, cx));
                let focus = view.read(cx).focus.clone();
                (AnyView::from(view), focus, false)
            }
        };
        Self {
            owner,
            path,
            version,
            title,
            focus,
            content,
            markdown,
        }
    }

    pub(super) fn has_outline(&self) -> bool {
        self.markdown
    }

    pub(super) fn text(&self) -> Option<Entity<ReadOnlyText>> {
        self.content.clone().downcast::<ReadOnlyText>().ok()
    }

    pub(super) fn tooltip(&self) -> String {
        format!("{}\n{}", self.title, i18n::display_path(&self.path))
    }
}

impl Render for SnapshotView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.content.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::SavedContent;
    use std::{path::Path, sync::Arc};

    #[test]
    fn automatic_save_limits_follow_the_editor_and_destination() {
        let text = SavedContent::Text(text::Buffer::new(text::Rope::new()).snapshot());
        let drawing = SavedContent::Bytes(Arc::default());
        for name in ["note.md", "file.txt", "app.js", "other.custom"] {
            let path = Path::new(name);
            assert_eq!(text.limit(path), Some(5 * 1024 * 1024));
            assert_eq!(drawing.limit(path), None);
        }
        for name in ["board.excalidraw", "board.excalidraw.md"] {
            let path = Path::new(name);
            assert_eq!(drawing.limit(path), Some(32 * 1024 * 1024));
            assert_eq!(text.limit(path), None);
        }
    }
}
