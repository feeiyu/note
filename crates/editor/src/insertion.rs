//! Block insertion keeps surrounding paragraphs separate and places the caret
//! in the new block's editable body (or after a thematic break). Selected text
//! becomes a fenced code block with the caret in its visible body.
use super::*;

#[derive(Clone, Copy)]
pub enum Block {
    Callout,
    Rule,
    Code,
}

impl Editor {
    pub(crate) fn insert_block(&mut self, block: Block, cx: &mut Context<Self>) {
        let snapshot = self.buffer.snapshot();
        let rope = &snapshot.rope;
        let selection = self.selection();
        let wrap_code = matches!(block, Block::Code) && !selection.is_empty();
        let position = if wrap_code {
            selection.start
        } else {
            self.cursor
        };
        let row = rope.char_to_line(position);
        let blocked = |row| {
            let context = self.edit_block_context(&snapshot, row);
            context.unverified || context.in_fence
        };
        let end_in_block = wrap_code
            && (blocked(rope.char_to_line(selection.end - 1))
                || self.cell_at(selection.end - 1).is_some());
        if blocked(row) || self.cell_at(position).is_some() || end_in_block {
            self.status = i18n::t!("status.insert_outside").into();
            cx.notify();
            return;
        }
        // Reuse the document's newline convention at EOF too.
        let eol = if rope.line(row).to_string().ends_with("\r\n")
            || (row > 0 && rope.line(row - 1).to_string().ends_with("\r\n"))
        {
            "\r\n"
        } else {
            "\n"
        };
        if wrap_code {
            let selected = rope.slice(selection.clone()).to_string();
            // The content must not be able to close its enclosing fence.
            let longest = selected
                .split(|c| c != '`')
                .map(str::len)
                .max()
                .unwrap_or(0);
            let fence = "`".repeat((longest + 1).max(3));
            let prefix = if selection.start > rope.line_to_char(row) {
                eol.repeat(2)
            } else {
                String::new()
            };
            let body_end = if selected.ends_with('\n') { "" } else { eol };
            let suffix = if selection.end < rope.len_chars()
                && !matches!(rope.char(selection.end), '\r' | '\n')
            {
                eol.repeat(2)
            } else {
                eol.to_owned()
            };
            let cursor = selection.start + prefix.chars().count() + fence.len();
            self.replace_at(
                selection,
                &format!("{prefix}{fence}{eol}{selected}{body_end}{fence}{suffix}"),
                cursor,
                cx,
            );
            self.reveal_cursor();
            return;
        }
        // Other block insertions add after the current line, preserving selections.
        let start = self.line_end(row);
        let end = if row + 1 < rope.len_lines() {
            rope.line_to_char(row + 1)
        } else {
            start
        };
        let prefix = if start > rope.line_to_char(row) {
            eol.repeat(2)
        } else {
            String::new()
        };
        let (body, caret) = match block {
            Block::Callout => {
                let body = format!("> [!NOTE]{eol}> {eol}{eol}");
                let caret = "> [!NOTE]".chars().count() + eol.chars().count() + 2;
                (body, caret)
            }
            Block::Rule => {
                // In rendered mode the first blank separates the rule from
                // its neighbor; place the new paragraph after that delimiter.
                let caret_lines = if self.uses_block_spacing() && end < rope.len_chars() {
                    2
                } else {
                    1
                };
                let body = format!("---{}", eol.repeat(caret_lines + 1));
                let caret = 3 + eol.chars().count() * caret_lines;
                (body, caret)
            }
            Block::Code => (
                format!("```{eol}{eol}```{eol}{eol}"),
                3 + eol.chars().count(),
            ),
        };
        let cursor = start + prefix.chars().count() + caret;
        self.replace_at(start..end, &format!("{prefix}{body}"), cursor, cx);
        self.reveal_cursor();
    }
}

#[cfg(test)]
mod tests {
    use super::Block;
    use crate::{Editor, interaction::Command};

    #[gpui::test]
    fn selected_code_is_wrapped_and_visible_body_receives_input(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            for eol in ["\n", "\r\n"] {
                for reverse in [false, true] {
                    for (original, selected, expected, cursor) in [
                        (
                            format!("中文 🦀{eol}second"),
                            format!("中文 🦀{eol}second"),
                            format!("```{eol}中文 🦀{eol}second{eol}```{eol}"),
                            3,
                        ),
                        (
                            format!("before{eol}body{eol}after"),
                            format!("body{eol}"),
                            format!("before{eol}```{eol}body{eol}```{eol}{eol}after"),
                            6 + eol.chars().count() + 3,
                        ),
                        (
                            format!("before selected after{eol}"),
                            "selected".into(),
                            format!(
                                "before {eol}{eol}```{eol}selected{eol}```{eol}{eol} after{eol}"
                            ),
                            7 + eol.chars().count() * 2 + 3,
                        ),
                        (
                            format!("literal ``` and ````{eol}"),
                            format!("literal ``` and ````{eol}"),
                            format!("`````{eol}literal ``` and ````{eol}`````{eol}"),
                            5,
                        ),
                    ] {
                        let (editor, visual) =
                            cx.add_window_view(|_, cx| Editor::with_contents(None, &original, cx));
                        editor.update(visual, |editor, cx| {
                            editor.source_mode = source_mode;
                            let start = original[..original.find(&selected).unwrap()]
                                .chars()
                                .count();
                            let end = start + selected.chars().count();
                            let select = |editor: &mut Editor| {
                                (editor.anchor, editor.cursor) =
                                    if reverse { (end, start) } else { (start, end) };
                            };
                            select(editor);
                            editor.execute(Command::InsertBlock(Block::Code), cx);
                            assert_eq!(editor.buffer.rope().to_string(), expected);
                            let cursor = cursor + if source_mode { 0 } else { eol.chars().count() };
                            assert_eq!(editor.cursor, cursor);
                            assert!(editor.selection().is_empty());
                            editor.execute(Command::Undo, cx);
                            assert_eq!(editor.buffer.rope().to_string(), original);
                            editor.execute(Command::Redo, cx);
                            assert_eq!(editor.buffer.rope().to_string(), expected);
                            editor.execute(Command::Undo, cx);
                            select(editor);
                            editor.execute(Command::InsertBlock(Block::Code), cx);
                            editor.insert_text("rust", cx);
                            let mut typed = expected.clone();
                            let byte = expected.char_indices().nth(cursor).unwrap().0;
                            typed.insert_str(byte, "rust");
                            assert_eq!(editor.buffer.rope().to_string(), typed);
                        });
                        visual.update(|window, _| window.remove_window());
                    }
                }
            }
        }
    }

    #[gpui::test]
    fn insert_blocks_place_caret_and_undo_in_both_modes(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            for eol in ["\n", "\r\n"] {
                for (block, body, typed) in [
                    (
                        Block::Callout,
                        format!("> [!NOTE]{eol}> {eol}{eol}"),
                        format!("> [!NOTE]{eol}> 内容{eol}{eol}"),
                    ),
                    (
                        Block::Rule,
                        if source_mode {
                            format!("---{eol}{eol}")
                        } else {
                            format!("---{eol}{eol}{eol}")
                        },
                        if source_mode {
                            format!("---{eol}内容{eol}")
                        } else {
                            format!("---{eol}{eol}内容{eol}")
                        },
                    ),
                    (
                        Block::Code,
                        format!("```{eol}{eol}```{eol}{eol}"),
                        format!("```{eol}内容{eol}```{eol}{eol}"),
                    ),
                ] {
                    let original = format!("前文{eol}后文");
                    let (editor, visual) =
                        cx.add_window_view(|_, cx| Editor::with_contents(None, &original, cx));
                    visual.update(|_, cx| {
                        editor.update(cx, |e, cx| {
                            e.source_mode = source_mode;
                            e.cursor = 1;
                            e.anchor = if matches!(block, Block::Code) { 1 } else { 0 };
                            e.execute(Command::InsertBlock(block), cx);
                            let inserted = format!("前文{eol}{eol}{body}后文");
                            assert_eq!(e.buffer.rope().to_string(), inserted);
                            assert!(e.selection().is_empty());
                            e.execute(Command::Undo, cx);
                            assert_eq!(e.buffer.rope().to_string(), original);
                            e.execute(Command::Redo, cx);
                            assert_eq!(e.buffer.rope().to_string(), inserted);
                            // Redo does not restore the caret; insert anew to
                            // exercise the command's actual caret placement.
                            e.execute(Command::Undo, cx);
                            e.cursor = 1;
                            e.anchor = 1;
                            e.execute(Command::InsertBlock(block), cx);
                            e.insert_text("内容", cx);
                            assert_eq!(
                                e.buffer.rope().to_string(),
                                format!("前文{eol}{eol}{typed}后文")
                            );
                        });
                    });
                }
            }
        }
    }

    #[gpui::test]
    fn insert_block_requires_prose_even_near_the_end_of_a_long_fence(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        let fence = format!("```text\n{}literal\n```\n\n", "body\n".repeat(80));
        let source = format!("{fence}paragraph");
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
        visual.update(|_, cx| {
            editor.update(cx, |editor, cx| {
                editor.cursor = source.find("literal").unwrap();
                editor.anchor = editor.cursor;
                editor.execute(Command::InsertBlock(Block::Rule), cx);
                assert_eq!(editor.buffer.rope().to_string(), source);
                editor.cursor = source.len();
                editor.anchor = editor.cursor;
                editor.execute(Command::InsertBlock(Block::Rule), cx);
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    format!("{fence}paragraph\n\n---\n\n")
                );
            });
        });
    }

    #[gpui::test]
    fn empty_document_templates_and_nested_context_guards(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for (block, expected) in [
            (Block::Callout, "> [!NOTE]\n> \n\n"),
            (Block::Rule, "---\n\n"),
            (Block::Code, "```\n\n```\n\n"),
        ] {
            let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, "", cx));
            visual.update(|_, cx| {
                editor.update(cx, |e, cx| {
                    e.execute(Command::InsertBlock(block), cx);
                    assert_eq!(e.buffer.rope().to_string(), expected);
                    let context = language::local_block_context(&e.buffer.snapshot(), 1);
                    match block {
                        Block::Callout => {
                            assert_eq!(context.alert, Some(language::AlertKind::Note))
                        }
                        Block::Code => assert!(context.in_fence && context.closed_fence),
                        Block::Rule => assert!(
                            language::Projection::for_editor(
                                "---",
                                false,
                                &language::BlockContext::default(),
                                false
                            )
                            .rule
                        ),
                    }
                })
            });
        }
        for source in ["```\nbody\n```\n", "| a | b |\n| --- | --- |\n| x | y |\n"] {
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
            visual.update(|_, cx| {
                editor.update(cx, |e, cx| {
                    e.cursor = if source.starts_with('`') { 5 } else { 2 };
                    e.anchor = e.cursor;
                    for block in [Block::Callout, Block::Rule, Block::Code] {
                        e.execute(Command::InsertBlock(block), cx);
                        assert_eq!(e.buffer.rope().to_string(), source);
                    }
                })
            });
        }
    }
}
