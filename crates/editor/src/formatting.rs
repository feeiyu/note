//! Menu formatting uses one replacement for the affected lines, so each action
//! is a single undo step in both source and rendered modes.
use super::*;
use language::BlockPrefix;

#[derive(Clone, Copy)]
pub enum Paragraph {
    Unordered,
    Ordered,
    Task,
    Heading(usize),
    Body,
    Quote,
}

fn paragraph_line(source: &str, style: Paragraph, number: usize) -> String {
    let prefix = BlockPrefix::parse(source);
    let start = prefix
        .list
        .as_ref()
        .map(|list| list.range.start)
        .or_else(|| prefix.heading.as_ref().map(|range| range.start))
        .unwrap_or(prefix.content_start);
    let marker = match style {
        Paragraph::Unordered => "- ".to_owned(),
        Paragraph::Ordered => format!("{number}. "),
        Paragraph::Task => {
            if prefix.task.as_ref().is_some_and(|(_, checked)| *checked) {
                "- [x] ".to_owned()
            } else {
                "- [ ] ".to_owned()
            }
        }
        Paragraph::Heading(level) => format!("{} ", "#".repeat(level.clamp(1, 6))),
        Paragraph::Body => return source[prefix.content_start..].to_owned(),
        Paragraph::Quote => {
            return if prefix.quote_markers.is_empty() {
                format!("> {source}")
            } else {
                source.to_owned()
            };
        }
    };
    format!(
        "{}{marker}{}",
        &source[..start],
        &source[prefix.content_start..]
    )
}

impl Editor {
    pub(crate) fn paragraph_is_active(&self, style: Paragraph) -> bool {
        let row = self.buffer.rope().char_to_line(self.cursor);
        let line = self.buffer.rope().line(row).to_string();
        let prefix = BlockPrefix::parse(&line);
        match style {
            Paragraph::Heading(level) => prefix.heading.as_ref().is_some_and(|range| {
                line[range.clone()]
                    .bytes()
                    .take_while(|byte| *byte == b'#')
                    .count()
                    == level
            }),
            Paragraph::Unordered => {
                prefix
                    .list
                    .as_ref()
                    .is_some_and(|list| list.number.is_none())
                    && prefix.task.is_none()
            }
            Paragraph::Ordered => prefix
                .list
                .as_ref()
                .is_some_and(|list| list.number.is_some()),
            Paragraph::Task => prefix.task.is_some(),
            Paragraph::Quote => !prefix.quote_markers.is_empty(),
            Paragraph::Body => {
                prefix.heading.is_none() && prefix.list.is_none() && prefix.quote_markers.is_empty()
            }
        }
    }

    fn format_lines(
        &mut self,
        cx: &mut Context<Self>,
        mut transform: impl FnMut(&str, Range<usize>, usize) -> String,
    ) {
        let selection = self.selection();
        let rope = self.buffer.rope();
        let first = rope.char_to_line(selection.start);
        // A selection ending at the next line's start does not include that line.
        let last = rope.char_to_line(if selection.is_empty() {
            selection.end
        } else {
            selection.end - 1
        });
        let start = rope.line_to_char(first);
        let end = if last + 1 < rope.len_lines() {
            rope.line_to_char(last + 1)
        } else {
            rope.len_chars()
        };
        let snapshot = self.buffer.snapshot();
        let mut replacement = String::new();
        let mut number = 0;
        for row in first..=last {
            // Never rewrite Markdown-looking text inside a fenced code block.
            let block = self.edit_block_context(&snapshot, row);
            if block.unverified {
                return;
            }
            let line = rope.line(row).to_string();
            if self.hides_block_separator(row, &block) {
                replacement.push_str(&line);
                continue;
            }
            number += 1;
            if block.in_fence {
                replacement.push_str(&line);
                continue;
            }
            let body = line.trim_end_matches(['\r', '\n']);
            let offset = rope.line_to_char(row);
            let from = selection
                .start
                .saturating_sub(offset)
                .min(body.chars().count());
            let to = selection
                .end
                .saturating_sub(offset)
                .min(body.chars().count());
            let byte_at = |index| {
                body.char_indices()
                    .nth(index)
                    .map_or(body.len(), |(byte, _)| byte)
            };
            let range = if selection.is_empty() {
                0..body.len()
            } else {
                byte_at(from)..byte_at(to)
            };
            replacement.push_str(&transform(body, range, number));
            replacement.push_str(&line[body.len()..]);
        }
        if rope.slice(start..end) == replacement.as_str() {
            return;
        }
        let length = replacement.chars().count();
        let cursor = if selection.is_empty() {
            // Keep the caret's distance from the end when changing a prefix.
            (start + length)
                .saturating_sub(end - self.cursor)
                .max(start)
        } else {
            start + length
        };
        self.replace_at(start..end, &replacement, cursor, cx);
        if !selection.is_empty() {
            self.anchor = start;
        }
        self.adopt_host_selection();
        self.reveal_cursor();
        cx.notify();
    }

    pub(crate) fn format_paragraph(&mut self, style: Paragraph, cx: &mut Context<Self>) {
        self.format_lines(cx, |line, _, number| paragraph_line(line, style, number));
    }

    pub(crate) fn clear_format(&mut self, cx: &mut Context<Self>) {
        self.format_lines(cx, |line, range, _| {
            language::Projection::clear_formats(line, range)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Paragraph, paragraph_line};
    use crate::Editor;

    #[test]
    fn paragraph_conversions_preserve_content_and_container() {
        assert_eq!(
            paragraph_line("> - [x] 中文", Paragraph::Heading(6), 1),
            "> ###### 中文"
        );
        assert_eq!(paragraph_line("## 中文", Paragraph::Ordered, 2), "2. 中文");
        assert_eq!(
            paragraph_line("- [x] 中文", Paragraph::Task, 1),
            "- [x] 中文"
        );
        assert_eq!(
            paragraph_line("> - [x] ## 中文", Paragraph::Body, 1),
            "中文"
        );
        assert_eq!(paragraph_line("- 中文", Paragraph::Quote, 1), "> - 中文");
        assert_eq!(paragraph_line("> 中文", Paragraph::Quote, 1), "> 中文");
    }

    #[gpui::test]
    fn clear_and_strike_commands_are_undoable(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            let original = "**中文** *italic* ~~gone~~ `code`";
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, original, cx));
            visual.update(|_, cx| {
                editor.update(cx, |e, cx| {
                    e.source_mode = source_mode;
                    e.execute(crate::interaction::Command::ClearFormat, cx);
                    assert_eq!(e.buffer.rope().to_string(), "中文 italic gone code");
                    e.execute(crate::interaction::Command::Undo, cx);
                    assert_eq!(e.buffer.rope().to_string(), original);
                    e.anchor = 2;
                    e.cursor = 4;
                    e.execute(crate::interaction::Command::Strikethrough, cx);
                    assert_eq!(
                        e.buffer.rope().to_string(),
                        "**~~中文~~** *italic* ~~gone~~ `code`"
                    );
                    e.execute(crate::interaction::Command::Strikethrough, cx);
                    assert_eq!(e.buffer.rope().to_string(), original);
                })
            });
        }
    }

    #[gpui::test]
    fn all_heading_levels_and_body_preserve_code_blocks(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let original = "中文";
        let (editor, visual) =
            cx.add_window_view(|_, cx| Editor::with_contents(None, original, cx));
        visual.update(|_, cx| {
            editor.update(cx, |e, cx| {
                for level in 1..=6 {
                    e.set_heading(level, cx);
                    assert_eq!(
                        e.buffer.rope().to_string(),
                        format!("{} 中文", "#".repeat(level))
                    );
                    assert!(e.paragraph_is_active(Paragraph::Heading(level)));
                }
                e.format_paragraph(Paragraph::Body, cx);
                assert_eq!(e.buffer.rope().to_string(), original);
                assert!(e.paragraph_is_active(Paragraph::Body));
            })
        });
        let source = "```rust\n**literal**\n```\n";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.update(|_, cx| {
            editor.update(cx, |e, cx| {
                e.cursor = "```rust\n**".chars().count();
                e.anchor = e.cursor;
                e.clear_format(cx);
                e.format_paragraph(Paragraph::Unordered, cx);
                assert_eq!(e.buffer.rope().to_string(), source);
            })
        });
    }

    #[gpui::test]
    fn paragraph_formatting_distinguishes_a_long_fence_from_following_prose(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(theme::init);
        let fence = format!("```text\n{}**literal**\n```\n\n", "body\n".repeat(80));
        let source = format!("{fence}paragraph");
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, &source, cx));
        visual.update(|_, cx| {
            editor.update(cx, |editor, cx| {
                editor.cursor = source.find("literal").unwrap();
                editor.anchor = editor.cursor;
                editor.clear_format(cx);
                editor.set_heading(1, cx);
                assert_eq!(editor.buffer.rope().to_string(), source);
                editor.cursor = source.len();
                editor.anchor = editor.cursor;
                editor.set_heading(1, cx);
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    format!("{fence}# paragraph")
                );
            });
        });
    }

    #[gpui::test]
    fn formatting_selection_is_one_undo_step(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        for source_mode in [false, true] {
            for (style, expected) in [
                (Paragraph::Unordered, "- 中文\r\n- second\r\nthird"),
                (Paragraph::Ordered, "1. 中文\r\n2. second\r\nthird"),
                (Paragraph::Task, "- [ ] 中文\r\n- [ ] second\r\nthird"),
                (Paragraph::Heading(3), "### 中文\r\n### second\r\nthird"),
                (Paragraph::Quote, "> 中文\r\n> second\r\nthird"),
            ] {
                let original = "中文\r\nsecond\r\nthird";
                let (editor, visual) =
                    cx.add_window_view(|_, cx| Editor::with_contents(None, original, cx));
                visual.update(|_, cx| {
                    editor.update(cx, |e, cx| {
                        e.source_mode = source_mode;
                        e.anchor = 0;
                        e.cursor = "中文\r\nsecond\r\n".chars().count();
                        e.format_paragraph(style, cx);
                        assert_eq!(e.buffer.rope().to_string(), expected);
                        e.execute(crate::interaction::Command::Undo, cx);
                        assert_eq!(e.buffer.rope().to_string(), original);
                        e.execute(crate::interaction::Command::Redo, cx);
                        assert_eq!(e.buffer.rope().to_string(), expected);
                    })
                });
            }
        }
    }
}
