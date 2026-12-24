//! Apply a validated review request as one unsaved editor transaction.
use super::{Context, Editor};
use note_comments::{Location, Uuid};
mod plan;
pub use plan::ReviewEdit;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AppliedReplacement {
    pub range: std::ops::Range<usize>,
    pub text: String,
}

impl Editor {
    /// Validate all thread groups against successive drafts. No live edits
    /// or undo records are produced until the last replacement is valid.
    pub fn apply_review_batch(
        &mut self,
        groups: &[(Uuid, &[ReviewEdit])],
        cx: &mut Context<Self>,
    ) -> Result<Vec<Vec<AppliedReplacement>>, String> {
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
        let mut draft = before.rope.to_string();
        let mut targets: std::collections::HashMap<_, _> = groups
            .iter()
            .map(|(id, _)| {
                (
                    *id,
                    self.review_location(*id)
                        .map_or(Location::Orphaned, Location::Attached),
                )
            })
            .collect();
        let mut batches = Vec::new();
        let mut applied = Vec::new();
        for &(id, edits) in groups {
            let location = match &targets[&id] {
                Location::Attached(r) => Some(r.clone()),
                _ => None,
            };
            let plan = plan::plan(&mut draft, location, edits)?;
            for (bytes, inserted) in plan.batches.iter().flatten() {
                for (other, target) in &mut targets {
                    if *other != id {
                        target.apply(text::EditSpan {
                            start_byte: bytes.start,
                            old_end_byte: bytes.end,
                            new_end_byte: bytes.start + inserted.len(),
                        });
                    }
                }
            }
            targets.insert(id, plan.target);
            batches.extend(plan.batches);
            applied.push(plan.patches);
        }
        if before.rope == draft.as_str() {
            return Err("edits do not change the document".into());
        }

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
        for batch in batches {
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
        for (thread_id, target) in targets {
            let replacement = match target {
                Location::Attached(range) => Some(range),
                _ => None,
            };
            if self.review_location(thread_id) != replacement {
                self.set_review_location(thread_id, replacement);
            }
        }
        self.finish_document_edit(&changes, cx);
        self.refresh_search(cx);
        Ok(applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext;
    use note_comments::{Comment, CommentSnapshot, Review, storage};

    #[gpui::test]
    fn cross_thread_edits_validate_together_and_undo_together(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "甲 / 乙";
        let editor = cx.new(|cx| Editor::with_contents(None, source, cx));
        editor.update(cx, |e, cx| {
            let mut review = Review::default();
            let rope = e.buffer.rope();
            let a = review
                .add(rope, 0..3, Comment::local("first".into()))
                .unwrap();
            let b = review
                .add(rope, 6..9, Comment::local("second".into()))
                .unwrap();
            e.comments.restore(
                CommentSnapshot::decode(&storage::encode(&review).unwrap(), rope).unwrap(),
            );
            let edit = |from: &str, to: &str| ReviewEdit {
                old_text: from.into(),
                new_text: to.into(),
            };
            let cancelled = [edit("甲", "X"), edit("X", "甲")];
            assert!(e.apply_review_batch(&[(a, &cancelled)], cx).is_err());
            let first = [edit("甲", "乙乙")];
            let bad = [edit("不存在", "丙")];
            assert!(e.apply_review_batch(&[(a, &first), (b, &bad)], cx).is_err());
            assert_eq!(e.buffer.snapshot().revision, 0);
            // The first replacement shifts the second quote and makes the
            // literal ambiguous. The second group must follow its anchor.
            let second = [edit("乙", "丙")];
            let patches = e
                .apply_review_batch(&[(a, &first), (b, &second)], cx)
                .unwrap();
            assert_eq!(patches[1][0].range, 9..12);
            assert_eq!(e.buffer.rope().to_string(), "乙乙 / 丙");
            assert_eq!(e.review_location(b), Some(9..12));
            assert!(e.history_step(false, false, cx));
            assert_eq!(e.buffer.rope().to_string(), source);
            assert_eq!(e.review_location(a), Some(0..3));
            assert_eq!(e.review_location(b), Some(6..9));
        });
    }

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
            assert!(e.apply_review_batch(&[(id, &bad)], cx).is_err());
            assert_eq!(e.buffer.snapshot().revision, 0);
            assert_eq!(e.buffer.rope().to_string(), source);
            assert_eq!(e.review_location(id), Some(original.clone()));

            let edits = [
                first,
                edit("**修改**", "🦀"),
                edit("重 / 🦀 / 保留", "前重 / 🦀 / 结尾"),
            ];
            e.apply_review_batch(&[(id, &edits)], cx).unwrap();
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

            e.apply_review_batch(&[(id, &[edit("🦀", "")])], cx)
                .unwrap();
            assert_eq!(e.review_location(id), None);
            assert!(e.history_step(false, false, cx));
            assert_eq!(e.review_location(id), Some(replacement));
            assert!(e.history_step(true, false, cx));
            assert_eq!(e.review_location(id), None);
        });
    }
}
