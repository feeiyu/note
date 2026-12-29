//! Disk changes never replace dirty buffers without an explicit user choice.
use super::*;

#[derive(Default)]
pub(super) struct ExternalState {
    pub baseline: Option<Rope>,
    pub pending: Option<Buffer>,
    pub missing: bool,
    pub path_operation: bool,
    generation: u64,
}

impl ExternalState {
    pub(super) fn copy_from(&mut self, source: &Self) {
        self.baseline.clone_from(&source.baseline);
        self.missing = source.missing;
        self.path_operation = source.path_operation;
        self.pending = source
            .pending
            .as_ref()
            .map(|b| Buffer::new(b.rope().clone()));
        self.generation += 1;
    }
}

impl Editor {
    pub fn path_operation_ready(&self) -> bool {
        self.pending_lines.is_none()
            && !self.loading
            && !self.saving
            && !self.external.path_operation
            && !self.comments.writing()
    }

    pub fn lock_path_operation(&mut self, cx: &mut Context<Self>) {
        self.external.path_operation = true;
        self.comments.generation += 1;
        self.external.generation += 1;
        self.sync_file_state(cx);
        cx.notify();
    }

    /// Remap a moved document without losing its buffer, undo or selection.
    pub fn finish_path_operation(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.external.path_operation = false;
        if let Some(path) = path {
            self.path = Some(path);
        }
        self.sync_file_state(cx);
        self.refresh_from_disk(cx);
        self.refresh_comments(cx);
        cx.notify();
    }

    pub fn refresh_from_disk(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.saving || self.external.path_operation {
            return;
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        self.external.generation += 1;
        let generation = self.external.generation;
        let read_path = path.clone();
        let task = cx
            .background_executor()
            .spawn(async move { Buffer::open(&read_path) });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            entity
                .update(cx, |editor, cx| {
                    if editor.path.as_ref() != Some(&path)
                        || editor.external.generation != generation
                        || editor.saving
                        || editor.loading
                        || editor.external.path_operation
                    {
                        return;
                    }
                    match result {
                        Ok(buffer) => editor.accept_disk_buffer(buffer, cx),
                        Err(error) => {
                            if error.kind() == std::io::ErrorKind::NotFound {
                                editor.external.missing = true;
                            }
                            editor.status = i18n::t!("status.external_failed", error = error);
                            cx.notify();
                        }
                    }
                    editor.sync_file_state(cx);
                })
                .ok();
        })
        .detach();
    }

    fn accept_disk_buffer(&mut self, buffer: Buffer, cx: &mut Context<Self>) {
        self.external.missing = false;
        if self.external.baseline.as_ref() == Some(buffer.rope()) {
            self.external.pending = None;
            cx.notify();
            return;
        }
        self.finish_lines(cx);
        if self.buffer.rope() == buffer.rope() {
            self.external.baseline = Some(buffer.rope().clone());
            self.saved_revision = self.buffer.snapshot().revision;
            self.external.pending = None;
        } else if self.is_dirty() {
            let prompt = self.external.pending.is_none();
            self.external.pending = Some(buffer);
            self.status = i18n::t!("status.external_preserved").into();
            if prompt {
                cx.emit(EditorEvent::ExternalChange);
            }
        } else {
            self.install_external_buffer(buffer, cx);
        }
        cx.notify();
    }

    pub fn resolve_external_change(&mut self, reload: bool, cx: &mut Context<Self>) {
        if let Some(buffer) = self.external.pending.take() {
            self.external.baseline = Some(buffer.rope().clone());
            if reload {
                self.finish_lines(cx);
                self.install_external_buffer(buffer, cx);
            } else {
                self.status = i18n::t!("status.keep_local").into();
            }
        }
        self.sync_file_state(cx);
        cx.notify();
    }

    fn install_external_buffer(&mut self, buffer: Buffer, cx: &mut Context<Self>) {
        self.external.pending = None;
        self.table_views.clear();
        self.replace_document(&buffer.rope().to_string(), cx);
        self.external.baseline = Some(buffer.rope().clone());
        self.saved_revision = self.buffer.snapshot().revision;
        self.status = i18n::t!("status.refreshed").into();
    }

    /// Apply a backed-up revision as one undoable edit, retaining the disk
    /// baseline so the next save still checks for external modifications.
    pub fn restore_markdown(&mut self, revision: u64, text: &str, cx: &mut Context<Self>) -> bool {
        if !self.path_operation_ready()
            || !self.can_edit_document()
            || self.external.pending.is_some()
            || self.marked.is_some()
            || self
                .markdown_snapshot()
                .is_none_or(|s| s.revision != revision)
        {
            return false;
        }
        self.dismiss_popups(cx);
        self.clear_multi_cursor();
        self.replace_document(text, cx);
        self.adopt_host_selection();
        self.status = i18n::t!("timeline.restored").into();
        cx.notify();
        true
    }

    fn replace_document(&mut self, text: &str, cx: &mut Context<Self>) {
        let before = self.buffer.snapshot();
        let (top, column, offset) = (self.top, self.column, self.top_offset);
        self.buffer.end_group();
        let edit = self.buffer.replace_with_selection(
            0..before.rope.len_chars(),
            text,
            Some((self.cursor, self.anchor)),
        );
        self.cursor = self.cursor.min(self.buffer.rope().len_chars());
        self.anchor = self.anchor.min(self.buffer.rope().len_chars());
        self.marked = None;
        self.pending_fence = None;
        self.pending_select_all = None;
        self.image_paste = None;
        self.transfers = Default::default();
        self.publish_edit(&before, edit, cx);
        self.relocate_comments(cx);
        self.top = top.min(self.buffer.rope().len_lines().saturating_sub(1));
        self.column = column;
        self.top_offset = offset;
        self.caret_reveal = None;
    }
}

#[cfg(test)]
mod tests {
    use super::Editor;
    use gpui::TestAppContext;

    #[gpui::test]
    fn disk_refresh_preserves_dirty_edits_and_requires_a_choice(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("note.md");
        std::fs::write(&path, "original").unwrap();
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::new(Some(path.clone()), cx));
        visual.run_until_parked();
        std::fs::write(&path, "external clean").unwrap();
        editor.update(visual, |editor, cx| editor.refresh_from_disk(cx));
        visual.run_until_parked();
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), "external clean");
            assert!(!editor.is_dirty());
        });
        editor.update(visual, |editor, cx| editor.replace(0..0, "local ", cx));
        std::fs::write(&path, "external conflict").unwrap();
        editor.update(visual, |editor, cx| editor.refresh_from_disk(cx));
        visual.run_until_parked();
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), "local external clean");
            assert!(editor.external.pending.is_some());
            assert!(editor.is_dirty());
        });
        editor.update(visual, |editor, cx| editor.save(cx));
        visual.run_until_parked();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "external conflict");
        editor.update(visual, |editor, cx| {
            editor.resolve_external_change(false, cx);
            editor.save(cx);
        });
        visual.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "local external clean"
        );
        std::fs::write(&path, "new disk").unwrap();
        editor.update(visual, |editor, cx| {
            editor.refresh_from_disk(cx);
            // An edit made after starting I/O must also survive its completion.
            editor.replace(0..0, "racing ", cx);
        });
        visual.run_until_parked();
        editor.update(visual, |editor, cx| {
            assert!(editor.buffer.rope().to_string().starts_with("racing "));
            editor.resolve_external_change(true, cx);
            assert_eq!(editor.buffer.rope().to_string(), "new disk");
            assert!(!editor.is_dirty());
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn deletion_and_unobserved_changes_do_not_lose_buffers(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("note.md");
        std::fs::write(&path, "original").unwrap();
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::new(Some(path.clone()), cx));
        visual.run_until_parked();
        editor.update(visual, |editor, cx| editor.replace(0..0, "local ", cx));
        std::fs::write(&path, "unobserved").unwrap();
        editor.update(visual, |editor, cx| editor.save(cx));
        visual.run_until_parked();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "unobserved");
        editor.update(visual, |editor, cx| {
            editor.resolve_external_change(true, cx)
        });
        std::fs::remove_file(&path).unwrap();
        editor.update(visual, |editor, cx| editor.refresh_from_disk(cx));
        visual.run_until_parked();
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), "unobserved");
            assert!(editor.is_dirty());
        });
        visual.update(|window, _| window.remove_window());
    }
}
