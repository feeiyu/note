//! Bounded, cheap snapshots; text flattening belongs on the storage worker.
use super::*;

pub const MAX_RECOVERY_BYTES: usize = 16 * 1024 * 1024;

/// A source-row/chunk anchor plus an intra-row pixel offset, not a caret position.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScrollPosition {
    pub row: usize,
    pub column: usize,
    pub offset: f32,
}

#[derive(Clone, PartialEq)]
pub struct RecoverySnapshot {
    pub path: Option<PathBuf>,
    pub name: String,
    pub contents: Option<Rope>,
    pub baseline: Option<Rope>,
    pub comments: Option<CommentSnapshot>,
    pub dirty: bool,
    pub cursor: usize,
    pub anchor: usize,
    pub source_mode: bool,
    pub scroll: Option<ScrollPosition>,
    pub outline_folds: OutlineFolds,
}

impl Editor {
    pub fn restore_outline_folds(&mut self, folds: OutlineFolds) {
        self.panes.tree.restore(folds);
    }

    pub fn outline_folds(&self) -> OutlineFolds {
        self.panes.tree.folds.clone()
    }

    pub fn recovery_scroll(&self) -> ScrollPosition {
        // Typewriter space above the first line is local to this viewport.
        ScrollPosition {
            offset: self.top_offset.max(0.),
            ..self.scroll_position()
        }
    }

    pub(super) fn scroll_position(&self) -> ScrollPosition {
        ScrollPosition {
            row: self.top,
            column: self.column,
            offset: self.top_offset,
        }
    }

    pub fn restore_scroll(&mut self, scroll: ScrollPosition, cx: &mut Context<Self>) {
        if self.loading {
            self.recovery_scroll = Some(scroll);
            return;
        }
        self.top = scroll
            .row
            .min(self.buffer.rope().len_lines().saturating_sub(1));
        let length = self.line_end(self.top) - self.buffer.rope().line_to_char(self.top);
        self.column =
            scroll.column.min(length.saturating_sub(1)) / language::ROW_CHARS * language::ROW_CHARS;
        self.top_offset = if scroll.offset.is_finite() {
            scroll.offset.clamp(0., 1_000_000.)
        } else {
            0.
        };
        self.pending_scroll = None;
        // The reader may have scrolled away from the caret before closing.
        self.caret_reveal = None;
        self.request_analysis(true);
        cx.notify();
    }

    pub fn recovery_view(&self) -> (usize, usize, bool) {
        (self.cursor, self.anchor, self.source_mode)
    }

    pub fn restore_view(
        &mut self,
        cursor: usize,
        anchor: usize,
        source_mode: bool,
        cx: &mut Context<Self>,
    ) {
        self.source_mode = !self.is_markdown() || source_mode;
        if self.loading {
            self.recovery_selection = Some((cursor, anchor));
        } else {
            self.cursor = cursor.min(self.buffer.rope().len_chars());
            self.anchor = anchor.min(self.buffer.rope().len_chars());
        }
        self.caret_reveal = Some(CaretReveal::Navigate);
        cx.notify();
    }

    pub fn recovery_pending(&self) -> bool {
        !self.path_operation_ready()
    }

    pub fn recovery_snapshot(&self) -> Result<RecoverySnapshot, i18n::Message> {
        if self.recovery_pending() {
            return Err(i18n::Message::new("session.busy"));
        }
        let dirty = self.is_dirty();
        // Untitled welcome documents also need their initial contents restored.
        let contents = (dirty || self.path.is_none()).then(|| self.buffer.rope().clone());
        let baseline = dirty.then(|| self.external.baseline.clone()).flatten();
        if contents.as_ref().map_or(0, Rope::len_bytes)
            + baseline.as_ref().map_or(0, Rope::len_bytes)
            > MAX_RECOVERY_BYTES
        {
            return Err(i18n::Message::new("session.limit"));
        }
        Ok(RecoverySnapshot {
            path: self.path.clone(),
            name: self.untitled_name.clone(),
            contents,
            baseline,
            comments: self.untitled_comments(),
            dirty,
            cursor: self.cursor,
            anchor: self.anchor,
            source_mode: self.source_mode,
            scroll: Some(self.recovery_scroll()),
            outline_folds: self.outline_folds(),
        })
    }

    /// Restore into a new editor before it has started loading any file.
    pub fn restore_recovery(&mut self, state: RecoverySnapshot, cx: &mut Context<Self>) {
        self.untitled_name = state.name;
        self.panes.tree.restore(state.outline_folds);
        self.source_mode = !self.is_markdown() || state.source_mode;
        self.vim_yank = None;
        if let Some(contents) = state.contents {
            self.buffer = Buffer::new(contents).into();
            self.edit_contexts.get_mut().take();
            self.path = state.path;
            self.saved_revision = if state.dirty { u64::MAX } else { 0 };
            self.external.baseline = state.baseline;
            if let Some(comments) = state.comments {
                self.comments.restore(comments);
            }
            self.cursor = state.cursor.min(self.buffer.rope().len_chars());
            self.anchor = state.anchor.min(self.buffer.rope().len_chars());
            self.scroll_heights.reset(self.buffer.rope().len_lines());
            self.reset_language_worker();
            self.analysis = None;
            self.request_analysis(true);
            self.refresh_from_disk(cx);
            self.refresh_comments(cx);
        } else if let Some(path) = state.path {
            self.recovery_selection = Some((state.cursor, state.anchor));
            self.load(path, cx);
        }
        if let Some(scroll) = state.scroll {
            self.restore_scroll(scroll, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, MAX_RECOVERY_BYTES, RecoverySnapshot, ScrollPosition};
    use gpui::TestAppContext;
    use text::{Buffer, Rope};

    #[gpui::test]
    fn restored_draft_remains_dirty_and_external_conflict_is_preserved(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("note.md");
        std::fs::write(&path, "new disk").unwrap();
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        editor.update(visual, |editor, cx| {
            editor.restore_recovery(
                RecoverySnapshot {
                    path: Some(path.clone()),
                    name: "note.md".into(),
                    contents: Some(Rope::from_str("local edits")),
                    baseline: Some(Rope::from_str("old disk")),
                    comments: None,
                    dirty: true,
                    cursor: 999,
                    anchor: 0,
                    source_mode: true,
                    scroll: None,
                    outline_folds: Default::default(),
                },
                cx,
            );
        });
        visual.run_until_parked();
        editor.read_with(visual, |editor, _| {
            assert!(editor.is_dirty());
            assert_eq!(editor.buffer.rope().to_string(), "local edits");
            assert_eq!(editor.cursor, 11);
            assert!(editor.external.pending.is_some());
        });
        editor.update(visual, |editor, cx| editor.save(cx));
        visual.run_until_parked();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "new disk");
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn oversized_recovery_is_rejected_before_flattening(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        editor.update(visual, |editor, _| {
            editor.buffer = Buffer::new(Rope::from_str(&"x".repeat(MAX_RECOVERY_BYTES + 1))).into();
            assert!(editor.recovery_snapshot().is_err());
            // Large clean on-disk files need metadata only.
            editor.path = Some("large.md".into());
            assert!(editor.recovery_snapshot().unwrap().contents.is_none());
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn clean_file_restores_selection_after_async_load(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("saved.md");
        std::fs::write(&path, "中文😀\n".repeat(200)).unwrap();
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        editor.update(visual, |editor, cx| {
            editor.restore_recovery(
                RecoverySnapshot {
                    path: Some(path),
                    name: "saved.md".into(),
                    contents: None,
                    baseline: None,
                    comments: None,
                    dirty: false,
                    cursor: 603,
                    anchor: 600,
                    source_mode: true,
                    scroll: None,
                    outline_folds: Default::default(),
                },
                cx,
            );
        });
        visual.run_until_parked();
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.recovery_view(), (603, 600, true));
            assert!(!editor.is_dirty());
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn restore_reading_position_does_not_reveal_offscreen_cursor(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("long.md");
        std::fs::write(&path, "line of text\n".repeat(400)).unwrap();
        let scroll = ScrollPosition {
            row: 200,
            column: 0,
            offset: 7.,
        };
        for (on_disk, source_mode) in [(true, true), (true, false), (false, true), (false, false)] {
            let (editor, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
            editor.update(visual, |editor, cx| {
                editor.restore_recovery(
                    RecoverySnapshot {
                        path: on_disk.then(|| path.clone()),
                        name: "long.md".into(),
                        contents: (!on_disk).then(|| Rope::from_str(&"line of text\n".repeat(400))),
                        baseline: None,
                        comments: None,
                        dirty: !on_disk,
                        cursor: 0,
                        anchor: 0,
                        source_mode,
                        scroll: Some(scroll),
                        outline_folds: Default::default(),
                    },
                    cx,
                );
            });
            visual.run_until_parked();
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.recovery_scroll(), scroll);
                assert_eq!(editor.cursor, 0);
                assert!(editor.painted.iter().any(|row| row.row == 200));
                assert!(!editor.painted.iter().any(|row| row.row == 0));
            });
            visual.simulate_resize(gpui::size(gpui::px(800.), gpui::px(600.)));
            visual.run_until_parked();
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.recovery_scroll(), scroll)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn scroll_restore_clamps_shortened_files_and_invalid_offsets(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::empty(cx));
        editor.update(visual, |editor, cx| {
            editor.restore_scroll(
                ScrollPosition {
                    row: usize::MAX,
                    column: usize::MAX,
                    offset: f32::NAN,
                },
                cx,
            );
            assert_eq!(
                editor.recovery_scroll(),
                ScrollPosition {
                    row: 0,
                    column: 0,
                    offset: 0.
                }
            );
        });
        visual.update(|window, _| window.remove_window());
    }
}
