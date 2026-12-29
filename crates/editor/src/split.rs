//! A single undoable buffer per document. Views read their own persistent snapshot
//! until the transaction is complete, so no RefCell borrow crosses a GPUI update.
use super::*;
use std::{cell::RefCell, rc::Rc};
use text::{EditSpan, InputEdit, SelectionState, Snapshot};

pub(crate) struct SharedDocument {
    buffer: Buffer,
    views: Vec<WeakEntity<Editor>>,
}

pub(crate) enum ViewBuffer {
    Local(Buffer),
    Shared {
        doc: Rc<RefCell<SharedDocument>>,
        snapshot: Snapshot,
    },
}

impl From<Buffer> for ViewBuffer {
    fn from(value: Buffer) -> Self {
        Self::Local(value)
    }
}

impl ViewBuffer {
    pub fn rope(&self) -> &Rope {
        match self {
            Self::Local(buffer) => buffer.rope(),
            Self::Shared { snapshot, .. } => &snapshot.rope,
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        match self {
            Self::Local(buffer) => buffer.snapshot(),
            Self::Shared { snapshot, .. } => snapshot.clone(),
        }
    }

    fn read<T>(&self, f: impl FnOnce(&Buffer) -> T) -> T {
        match self {
            Self::Local(buffer) => f(buffer),
            Self::Shared { doc, .. } => f(&doc.borrow().buffer),
        }
    }

    pub fn update<T>(&mut self, f: impl FnOnce(&mut Buffer) -> T) -> T {
        match self {
            Self::Local(buffer) => f(buffer),
            Self::Shared { doc, snapshot } => {
                let mut doc = doc.borrow_mut();
                debug_assert_eq!(snapshot.revision, doc.buffer.snapshot().revision);
                let result = f(&mut doc.buffer);
                *snapshot = doc.buffer.snapshot();
                result
            }
        }
    }

    pub fn history_target_revision(&self, redo: bool) -> Option<u64> {
        self.read(|b| b.history_target_revision(redo))
    }
    pub fn needs_history_selection(&self) -> bool {
        self.read(Buffer::needs_history_selection)
    }
    pub fn begin_group(&mut self) {
        self.update(Buffer::begin_group)
    }
    pub fn end_group(&mut self) {
        self.update(Buffer::end_group)
    }
    pub fn clear_history(&mut self) {
        self.update(Buffer::clear_history)
    }
    pub fn compact_history(&mut self) -> Option<impl FnOnce() + Send + 'static> {
        self.update(|b| {
            b.compact_history()
                .map(|pack| Box::new(pack) as Box<dyn FnOnce() + Send>)
        })
    }
    pub fn replace(&mut self, range: Range<usize>, text: &str) -> InputEdit {
        self.update(|b| b.replace(range, text))
    }
    pub fn replace_with_selection(
        &mut self,
        range: Range<usize>,
        text: &str,
        selection: Option<(usize, usize)>,
    ) -> InputEdit {
        self.update(|b| b.replace_with_selection(range, text, selection))
    }
    pub fn replace_with_selections(
        &mut self,
        range: Range<usize>,
        text: &str,
        selection: Option<SelectionState>,
    ) -> InputEdit {
        self.update(|b| b.replace_with_selections(range, text, selection))
    }
    pub fn replace_batch<'a>(
        &mut self,
        edits: impl IntoIterator<Item = (Range<usize>, &'a str)>,
        selection: Option<SelectionState>,
    ) -> Vec<InputEdit> {
        self.update(|b| b.replace_batch(edits, selection))
    }
    pub fn commit_batch(
        &mut self,
        batch: text::PreparedBatch,
        selection: Option<SelectionState>,
    ) -> Option<Vec<InputEdit>> {
        self.update(|b| b.commit_batch(batch, selection))
    }
    #[cfg(test)]
    pub fn undo(&mut self) -> bool {
        self.update(Buffer::undo)
    }
    #[cfg(test)]
    pub fn redo(&mut self) -> bool {
        self.update(Buffer::redo)
    }
}

impl Editor {
    pub fn split_view(&mut self, cx: &mut Context<Self>) -> Entity<Self> {
        self.finish_lines(cx);
        self.buffer.end_group();
        let snapshot = self.buffer.snapshot();
        let doc = match &self.buffer {
            ViewBuffer::Local(_) => {
                let ViewBuffer::Local(buffer) =
                    std::mem::replace(&mut self.buffer, Buffer::new(Rope::new()).into())
                else {
                    unreachable!()
                };
                let doc = Rc::new(RefCell::new(SharedDocument {
                    buffer,
                    views: vec![cx.weak_entity()],
                }));
                self.buffer = ViewBuffer::Shared {
                    doc: doc.clone(),
                    snapshot: snapshot.clone(),
                };
                doc
            }
            ViewBuffer::Shared { doc, .. } => doc.clone(),
        };
        let view = cx.new(|cx| {
            let mut view = Self::create(None, "", self.is_markdown(), cx);
            view.manage_chrome();
            view.buffer = ViewBuffer::Shared {
                doc: doc.clone(),
                snapshot,
            };
            view.copy_file_state(self);
            view.comments.sync_from(&self.comments);
            view.document_zoom_percent = self.document_zoom_percent;
            view.source_mode = self.source_mode;
            view.loading = self.loading;
            view.status.clone_from(&self.status);
            view.recovery_selection = self.recovery_selection;
            view.recovery_scroll = self.recovery_scroll;
            view.scroll_heights.reset(view.buffer.rope().len_lines());
            view.reset_language_worker();
            view.outline = self.outline.clone();
            view.folded_sections = self.folded_sections.clone();
            view.panes.tree.restore(self.outline_folds());
            view.restore_cursor_history(self.cursor_history(), false);
            if !self.loading {
                view.restore_scroll(self.recovery_scroll(), cx);
            }
            view
        });
        doc.borrow_mut().views.push(view.downgrade());
        view
    }

    /// A shared read/write belongs to its initiating GPUI entity. Keep it
    /// alive until every view has accepted the completion.
    pub fn split_close_pending(&self) -> bool {
        matches!(self.buffer, ViewBuffer::Shared { .. })
            && (!self.path_operation_ready() || self.external.pending.is_some())
    }

    pub fn leave_view(&mut self, cx: &mut Context<Self>) {
        if matches!(self.buffer, ViewBuffer::Shared { .. }) {
            self.finish_lines(cx);
            self.buffer.end_group();
            self.marked = None;
        }
    }

    fn for_other_views(
        &self,
        cx: &mut Context<Self>,
        mut update: impl FnMut(&mut Self, &mut Context<Self>),
    ) {
        let ViewBuffer::Shared { doc, .. } = &self.buffer else {
            return;
        };
        let peers = {
            let mut doc = doc.borrow_mut();
            doc.views.retain(|v| v.upgrade().is_some());
            doc.views
                .iter()
                .filter_map(WeakEntity::upgrade)
                .filter(|v| v.entity_id() != cx.entity_id())
                .collect::<Vec<_>>()
        };
        for peer in peers {
            peer.update(cx, |view, cx| {
                update(view, cx);
                cx.notify();
            });
        }
    }

    fn copy_file_state(&mut self, source: &Self) {
        self.path.clone_from(&source.path);
        self.untitled_name.clone_from(&source.untitled_name);
        if source.saving || source.external.path_operation {
            self.comments.generation += 1;
        }
        self.saving = source.saving;
        self.saved_revision = source.saved_revision;
        self.external.copy_from(&source.external);
    }

    pub(super) fn sync_file_state(&self, cx: &mut Context<Self>) {
        self.for_other_views(cx, |view, _| view.copy_file_state(self));
    }

    pub(super) fn sync_comments(&self, cx: &mut Context<Self>) {
        self.for_other_views(cx, |view, _| {
            // Ignore older sidecar reads still running in other views.
            view.comments.generation += 1;
            view.comments.sync_from(&self.comments);
        });
    }

    pub(super) fn start_shared_load(&self, cx: &mut Context<Self>) {
        self.for_other_views(cx, |view, _| view.loading = true);
    }

    pub(super) fn complete_shared_load(&self, cx: &mut Context<Self>) {
        self.for_other_views(cx, |view, cx| {
            view.loading = false;
            view.status.clone_from(&self.status);
            if self.path.is_none() {
                view.navigation.pending = None;
                return;
            }
            view.copy_file_state(self);
            view.comments.sync_from(&self.comments);
            if let ViewBuffer::Shared { snapshot, .. } = &mut view.buffer {
                *snapshot = self.buffer.snapshot();
            }
            view.edit_contexts.get_mut().take();
            view.reset_search_results();
            view.scroll_heights.reset(view.buffer.rope().len_lines());
            view.reset_language_worker();
            view.waiting_for_first_analysis = !view.source_mode
                && view.buffer.rope().len_bytes() >= language::LARGE_DOCUMENT_BYTES;
            view.analysis = None;
            let (head, anchor) = view.recovery_selection.take().unwrap_or_default();
            view.restore_view(head, anchor, view.source_mode, cx);
            let scroll = view.recovery_scroll.take().unwrap_or(ScrollPosition {
                row: 0,
                column: 0,
                offset: 0.,
            });
            view.restore_scroll(scroll, cx);
            view.apply_pending_navigation(cx);
        });
    }

    pub(super) fn broadcast_edit(
        &self,
        edits: &[InputEdit],
        spans: impl Clone + Iterator<Item = EditSpan>,
        cx: &mut Context<Self>,
    ) {
        self.for_other_views(cx, |view, _| {
            let before = view.buffer.snapshot();
            let after = self.buffer.snapshot();
            let map = |ch: usize| {
                let mut byte = before.rope.char_to_byte(ch.min(before.rope.len_chars()));
                for span in spans.clone() {
                    if byte >= span.old_end_byte {
                        byte = span.new_end_byte + (byte - span.old_end_byte);
                    } else if byte > span.start_byte {
                        byte = span.start_byte;
                    }
                }
                after.rope.byte_to_char(byte.min(after.rope.len_bytes()))
            };
            let mut selection = view.cursor_history();
            match &mut selection {
                SelectionState::Single(head, anchor) => {
                    (*head, *anchor) = (map(*head), map(*anchor))
                }
                SelectionState::Multiple {
                    primary,
                    additional,
                } => {
                    for (head, anchor) in std::iter::once(primary).chain(additional) {
                        (*head, *anchor) = (map(*head), map(*anchor));
                    }
                }
            }
            let start = before
                .rope
                .line_to_char(view.top.min(before.rope.len_lines() - 1));
            let top = map(start + view.column);
            let row = after.rope.char_to_line(top);
            let column = top - after.rope.line_to_char(row);
            if let ViewBuffer::Shared { snapshot, .. } = &mut view.buffer {
                *snapshot = after;
            }
            view.comments.sync_from(&self.comments);
            view.marked = None;
            view.pending_fence = None;
            view.fence_completion = None;
            view.clear_multi_cursor();
            view.rebase_navigation(spans.clone());
            view.rebase_block_views(&before, spans.clone());
            view.rebase_history_outline(&before, spans.clone());
            if let [edit] = edits {
                view.rebase_anchors(&before, edit);
            } else {
                view.analysis = None;
                view.preview_edit = None;
                view.code_language = None;
            }
            view.top = row;
            view.column = column / language::ROW_CHARS * language::ROW_CHARS;
            view.restore_cursor_history(selection, false);
            view.invalidate_after_edit(edits);
            view.caret_reveal = None;
            view.request_analysis_edits(edits, false);
        });
    }
}
