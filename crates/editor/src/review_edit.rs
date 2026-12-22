//! Apply a validated review request as one unsaved editor transaction.
use super::{Context, Editor};
use note_comments::{Location, Uuid};
mod plan;
pub use plan::ReviewEdit;

impl Editor {
    pub fn apply_review_edits(
        &mut self,
        thread_id: Uuid,
        edits: &[ReviewEdit],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.can_edit_document()
            || self.marked.is_some()
            || self.code_language.is_some()
            || self.property_draft.is_some()
        {
            return Err("editor is busy".into());
        }
        let before = self
            .markdown_snapshot()
            .ok_or("Markdown document is not ready")?;
        let plan = plan::plan(&before.rope, self.review_location(thread_id), edits)?;

        self.finish_vim_change();
        let mut selection = Some(self.cursor_history());
        self.clear_multi_cursor();
        self.context_menu = None;
        self.table_interaction.cancel_pointer();
        self.selection_drag = None;
        self.pending_fence = None;
        self.fence_completion = None;

        // Each old_text may refer to a preceding replacement. Rebase display
        // geometry against matching snapshot pairs; publish only the final state.
        let mut changes = Vec::new();
        self.buffer.begin_group();
        for batch in plan.batches {
            let draft = self.buffer.snapshot();
            let replacements = batch.into_iter().map(|(bytes, inserted)| {
                let range =
                    draft.rope.byte_to_char(bytes.start)..draft.rope.byte_to_char(bytes.end);
                for position in [&mut self.cursor, &mut self.anchor] {
                    if *position >= range.end {
                        *position = *position - range.len() + inserted.chars().count();
                    } else if *position > range.start {
                        *position = range.start;
                    }
                }
                (range, inserted)
            });
            let edits = self.buffer.replace_batch(replacements, selection.take());
            let merged = text::batch_extent(self.buffer.rope(), &edits).unwrap();
            self.rebase_anchors(&draft, &merged);
            self.rebase_outline(&draft, &edits);
            changes.extend(edits);
        }
        self.buffer.end_group();

        let spans = changes.iter().map(text::EditSpan::from);
        self.rebase_navigation(spans.clone());
        self.rebase_section_folds(&before, spans.clone());
        self.rebase_comments(before.revision, spans, None);
        // First let the session record the original ranges for Undo. The
        // replacement location then becomes part of the snapshot saved for Redo.
        let replacement = match plan.target {
            Location::Attached(range) => Some(range),
            _ => None,
        };
        if self.review_location(thread_id) != replacement {
            self.set_review_location(thread_id, replacement);
        }
        self.finish_document_edit(&changes, cx);
        self.refresh_search(cx);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext;
    use note_comments::{Comment, CommentSnapshot, Review, storage};

    #[gpui::test]
    fn review_edits_are_atomic_and_restore_quotes_with_history(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "重 / 重 / 保留";
        let editor = cx.new(|cx| Editor::with_contents(None, source, cx));
        editor.update(cx, |e, cx| {
            let rope = e.buffer.rope();
            let mut review = Review::default();
            let start = source.rfind('重').unwrap();
            let original = start..start + "重".len();
            let id = review
                .add(rope, original.clone(), Comment::local("rewrite".into()))
                .unwrap();
            let other = review
                .add(rope, 0.."重".len(), Comment::local("keep".into()))
                .unwrap();
            let snapshot =
                CommentSnapshot::decode(&storage::encode(&review).unwrap(), rope).unwrap();
            e.comments.restore(snapshot);

            let edit = |old: &str, new: &str| ReviewEdit {
                old_text: old.into(),
                new_text: new.into(),
            };
            let first = edit("重", "**修改**");
            let bad = [first.clone(), edit("missing", "")];
            assert!(e.apply_review_edits(id, &bad, cx).is_err());
            assert_eq!(e.buffer.snapshot().revision, 0);
            assert_eq!(e.buffer.rope().to_string(), source);
            assert_eq!(e.review_location(id), Some(original.clone()));

            let edits = [
                first,
                edit("**修改**", "🦀"),
                edit("重 / 🦀 / 保留", "前重 / 🦀 / 结尾"),
            ];
            e.apply_review_edits(id, &edits, cx).unwrap();
            let updated = "前重 / 🦀 / 结尾";
            let at = updated.find('🦀').unwrap();
            let replacement = at..at + "🦀".len();
            assert_eq!(e.buffer.rope().to_string(), updated);
            assert_eq!(e.review_location(id), Some(replacement.clone()));
            assert_eq!(e.review_location(other), Some("前".len().."前重".len()));
            assert!(e.history_step(false, false, cx));
            assert_eq!(e.buffer.rope().to_string(), source);
            assert_eq!(e.review_location(id), Some(original));
            assert!(e.history_step(true, false, cx));
            assert_eq!(e.buffer.rope().to_string(), updated);
            assert_eq!(e.review_location(id), Some(replacement.clone()));

            e.apply_review_edits(id, &[edit("🦀", "")], cx).unwrap();
            assert_eq!(e.review_location(id), None);
            assert!(e.history_step(false, false, cx));
            assert_eq!(e.review_location(id), Some(replacement));
            assert!(e.history_step(true, false, cx));
            assert_eq!(e.review_location(id), None);
        });
    }
}
