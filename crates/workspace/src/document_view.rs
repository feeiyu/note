//! Suffix routing and the workspace operations common to all document tabs.
use super::compare::ReadOnlyText;
use super::document_history::SnapshotView;
use super::*;
use crate::image_view::ImageView;
use drawing_ui::DrawingEditor;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DocumentKind {
    Markdown,
    Drawing,
    Image,
    PlainText,
}

impl DocumentKind {
    pub fn is_comment_file(path: &Path) -> bool {
        note_comments::storage::document_for(path)
            .is_some_and(|doc| Self::for_path(&doc) == Self::Markdown)
    }

    pub fn for_path(path: &Path) -> Self {
        if drawing::file_format::is_drawing(path) {
            Self::Drawing
        } else if media::is_image_path(path) {
            Self::Image
        } else if note_comments::storage::has_markdown_extension(path) {
            Self::Markdown
        } else {
            Self::PlainText
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DocumentView {
    Text(Entity<Editor>),
    Drawing(Entity<DrawingEditor>),
    Image(Entity<ImageView>),
    Compare(Entity<ReadOnlyText>),
    Snapshot(Entity<SnapshotView>),
}

#[derive(Clone, Copy)]
pub(super) enum DocumentRef<'a> {
    Text(&'a Editor),
    Drawing(&'a DrawingEditor),
    Image(&'a ImageView),
    Compare(&'a ReadOnlyText),
    Snapshot(&'a SnapshotView),
}

impl DocumentView {
    pub fn read<'a>(&self, cx: &'a App) -> DocumentRef<'a> {
        match self {
            Self::Text(entity) => DocumentRef::Text(entity.read(cx)),
            Self::Drawing(entity) => DocumentRef::Drawing(entity.read(cx)),
            Self::Snapshot(entity) => DocumentRef::Snapshot(entity.read(cx)),
            Self::Compare(entity) => DocumentRef::Compare(entity.read(cx)),
            Self::Image(entity) => DocumentRef::Image(entity.read(cx)),
        }
    }
    pub fn text(&self) -> Option<&Entity<Editor>> {
        match self {
            Self::Text(entity) => Some(entity),
            _ => None,
        }
    }
    pub fn drawing(&self) -> Option<&Entity<DrawingEditor>> {
        match self {
            Self::Drawing(entity) => Some(entity),
            _ => None,
        }
    }
    pub fn read_only_text(&self, cx: &App) -> Option<Entity<ReadOnlyText>> {
        match self {
            Self::Compare(view) => Some(view.clone()),
            Self::Snapshot(view) => view.read(cx).text(),
            _ => None,
        }
    }
    pub fn element(&self) -> AnyElement {
        match self {
            Self::Text(entity) => entity.clone().into_any_element(),
            Self::Drawing(entity) => entity.clone().into_any_element(),
            Self::Snapshot(entity) => entity.clone().into_any_element(),
            Self::Compare(entity) => entity.clone().into_any_element(),
            Self::Image(entity) => entity.clone().into_any_element(),
        }
    }
    pub fn media_overlay(&self, cx: &App) -> Option<AnyView> {
        match self {
            Self::Text(entity) => entity.read(cx).workspace_media_overlay().map(Into::into),
            Self::Drawing(entity) => Some(entity.read(cx).markdown_media_overlay(cx)?.view),
            Self::Image(_) | Self::Compare(_) | Self::Snapshot(_) => None,
        }
    }
    pub fn save(&self, save_as: bool, window: &mut Window, cx: &mut App) {
        match self {
            Self::Text(entity) => entity.update(cx, |editor, cx| editor.save_document(save_as, cx)),
            Self::Drawing(entity) => {
                entity.update(cx, |editor, cx| editor.save(save_as, window, cx))
            }
            Self::Image(_) | Self::Compare(_) | Self::Snapshot(_) => {}
        }
    }
    pub fn dismiss_popups(&self, window: &mut Window, cx: &mut App) {
        match self {
            Self::Text(entity) => entity.update(cx, |editor, cx| editor.dismiss_popups(cx)),
            Self::Drawing(entity) => {
                entity.update(cx, |editor, cx| editor.dismiss_markdown_media(window, cx))
            }
            _ => {
                if let Some(view) = self.read_only_text(cx) {
                    view.update(cx, |view, cx| view.dismiss(cx))
                }
            }
        }
    }
    pub fn lock_path_operation(&self, cx: &mut App) {
        match self {
            Self::Text(entity) => entity.update(cx, |editor, cx| editor.lock_path_operation(cx)),
            Self::Drawing(entity) => entity.update(cx, |editor, _| editor.lock_path_operation()),
            Self::Compare(_) | Self::Snapshot(_) => {}
            Self::Image(entity) => entity.update(cx, |view, _| view.lock_path_operation()),
        }
    }
    pub fn finish_path_operation(&self, path: Option<PathBuf>, cx: &mut App) {
        match self {
            Self::Text(entity) => {
                entity.update(cx, |editor, cx| editor.finish_path_operation(path, cx))
            }
            Self::Drawing(entity) => {
                entity.update(cx, |editor, cx| editor.finish_path_operation(path, cx))
            }
            Self::Compare(_) | Self::Snapshot(_) => {}
            Self::Image(entity) => {
                entity.update(cx, |view, cx| view.finish_path_operation(path, cx))
            }
        }
    }
    pub fn close_pending(&self, cx: &App) -> bool {
        matches!(self, Self::Drawing(entity) if entity.read(cx).is_busy())
            || matches!(self, Self::Text(entity) if entity.read(cx).comments_saving() || entity.read(cx).split_close_pending())
    }
    pub fn has_comment_draft(&self, cx: &App) -> bool {
        self.text()
            .is_some_and(|entity| entity.read(cx).has_comment_draft(cx))
    }
}

impl<'a> DocumentRef<'a> {
    pub fn path(self) -> Option<&'a Path> {
        match self {
            Self::Text(e) => e.path(),
            Self::Drawing(e) => e.path(),
            Self::Compare(_) | Self::Snapshot(_) => None,
            Self::Image(e) => Some(e.path()),
        }
    }
    pub fn display_name(self) -> String {
        match self {
            Self::Text(e) => e.display_name(),
            Self::Drawing(e) => e.display_name(),
            Self::Compare(view) => view.display_name(),
            Self::Snapshot(view) => view.title.clone(),
            Self::Image(e) => e.display_name(),
        }
    }
    pub fn is_dirty(self) -> bool {
        match self {
            Self::Text(e) => e.is_dirty(),
            Self::Drawing(e) => e.is_dirty(),
            Self::Image(_) | Self::Compare(_) | Self::Snapshot(_) => false,
        }
    }
    pub fn status_summary(self, cx: &App) -> Option<String> {
        match self {
            Self::Text(e) => Some(e.status_summary()),
            Self::Drawing(e) => e.status_summary(cx),
            Self::Compare(_) | Self::Snapshot(_) => None,
            Self::Image(e) => e.status_summary(cx),
        }
    }
    pub fn focus_handle(self) -> FocusHandle {
        match self {
            Self::Text(e) => e.focus_handle(),
            Self::Drawing(e) => e.focus_handle(),
            Self::Compare(view) => view.focus.clone(),
            Self::Snapshot(view) => view.focus.clone(),
            Self::Image(e) => e.focus_handle(),
        }
    }
    pub fn recovery_pending(self) -> bool {
        match self {
            Self::Text(e) => e.recovery_pending(),
            Self::Drawing(e) => e.recovery_pending(),
            Self::Compare(_) | Self::Snapshot(_) => false,
            Self::Image(e) => e.recovery_pending(),
        }
    }
    pub fn path_operation_ready(self) -> bool {
        match self {
            Self::Text(e) => e.path_operation_ready(),
            Self::Drawing(e) => e.path_operation_ready(),
            Self::Compare(_) | Self::Snapshot(_) => false,
            Self::Image(e) => e.path_operation_ready(),
        }
    }
}
