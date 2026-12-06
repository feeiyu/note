//! The format menu and Ctrl+M palette share the same highlight edit.
use super::*;
use language::{Projection, Style};

const MARK: &str = "==";

// Compare the parser's spans directly, allowing it to split or merge adjacent
// runs of the same style when delimiters are added. No per-byte style model.
fn style_ranges(
    projection: &Projection,
    extra_highlight: Option<Range<usize>>,
) -> Vec<(Style, Range<usize>)> {
    let mut ranges: Vec<_> = projection
        .rich
        .spans
        .iter()
        .map(|s| (s.style, s.bytes.clone()))
        .chain(extra_highlight.map(|r| (Style::Highlight, r)))
        .collect();
    ranges.sort_unstable_by_key(|(style, r)| (*style as usize, r.start));
    ranges.dedup_by(|(style, r), (prev_style, prev)| {
        if style == prev_style && r.start <= prev.end {
            prev.end = prev.end.max(r.end);
            true
        } else {
            false
        }
    });
    ranges
}

impl Editor {
    pub(super) fn format_highlight(&mut self, cx: &mut Context<Self>) {
        if self.has_multi_cursor()
            || self.loading
            || self.waiting_for_first_analysis
            || self.embedded_read_only()
            || self.marked.is_some()
            || self.code_language.is_some()
            || self.mermaid_inspector.is_some()
            || self.in_media_preview(self.cursor)
        {
            return;
        }
        let snapshot = self.buffer.snapshot();
        let rope = &snapshot.rope;
        let selection = self.inline_format_range();
        let row = rope.char_to_line(selection.start);
        if rope.char_to_line(selection.end) != row
            || rope.line(row).len_chars() > language::ROW_CHARS
        {
            return;
        }
        let block = self.edit_block_context(&snapshot, row);
        if block.unverified
            || block.in_fence
            || block.indented_code
            || block.heading_underline
            || self.input_formula_at(&snapshot, row).is_some()
        {
            return;
        }
        let bytes = rope.char_to_byte(selection.start)..rope.char_to_byte(selection.end);
        let container = if let Some(table) = &block.table {
            let Some(cell) = table.cell_at(&snapshot, bytes.start) else {
                return;
            };
            cell.bytes
        } else {
            rope.line_to_byte(row)..rope.char_to_byte(self.line_end(row))
        };
        let edit = self.inline_marker_edit(&selection, MARK);
        let replaced = rope.char_to_byte(edit.range.start)..rope.char_to_byte(edit.range.end);
        if replaced.start < container.start || replaced.end > container.end {
            return;
        }
        let mut local = bytes.start - container.start..bytes.end - container.start;
        let offset = replaced.start - container.start;
        let mut source = rope.byte_slice(container).to_string();
        let mut candidate = source.clone();
        candidate.replace_range(offset..offset + replaced.len(), &edit.text);
        // Highlight markers are ASCII; their character and byte widths agree.
        let new_start = offset + edit.caret;
        if selection.is_empty() {
            // At a caret, test the future marker pair with a stand-in for the
            // first typed character. The stand-in never enters the buffer.
            source.insert(local.start, 'x');
            candidate.insert(new_start, 'x');
            local.end += 1;
        }
        let new_local = new_start..new_start + local.len();
        let Some((before, display)) = Projection::project_text_selection(&source, &block, local)
        else {
            return;
        };
        let Some((after, new_display)) =
            Projection::project_text_selection(&candidate, &block, new_local)
        else {
            return;
        };
        let (off, on) = if edit.range == selection {
            (&before, &after)
        } else {
            (&after, &before)
        };
        if display == new_display
            && before.rich.text == after.rich.text
            && before.heading == after.heading
            && before.bullet == after.bullet
            && !off.rich.spans.iter().any(|s| {
                s.style == Style::Highlight
                    && s.bytes.start < display.end
                    && s.bytes.end > display.start
            })
            && style_ranges(off, Some(display)) == style_ranges(on, None)
        {
            self.apply_inline_marker_edit(edit, selection.len(), self.cursor < self.anchor, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Command, Editor};
    use gpui::TestAppContext;

    #[gpui::test]
    fn highlight_only_changes_one_text_element(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "a **bold** b `literal` [url](dest)\n![caption](photo.png) <b>html</b> &amp; https://host/path\n\n| a | b |\n| --- | --- |\n| cell | other |\n\n```\ncode\n```\n";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        editor.update(visual, |e, cx| {
            for text in [
                "a **bold",
                "**",
                "literal",
                "url",
                "dest",
                "caption",
                "html</b>",
                "amp",
                "host/path",
                "code",
                "cell | other",
                "b |\n| ---",
            ] {
                e.anchor = source.find(text).unwrap();
                e.cursor = e.anchor + text.len();
                e.execute(Command::Highlight, cx);
                assert_eq!(e.buffer.rope().to_string(), source, "{text}");
            }
            for text in ["bold", "cell"] {
                e.anchor = source.find(text).unwrap();
                e.cursor = e.anchor + text.len();
                e.execute(Command::Highlight, cx);
                assert_eq!(
                    e.buffer.rope().to_string(),
                    source.replace(text, &format!("=={text}=="))
                );
                e.execute(Command::Highlight, cx);
                assert_eq!(e.buffer.rope().to_string(), source);
            }
            e.cursor = 0;
            e.anchor = 0;
            e.execute(Command::Highlight, cx);
            e.insert_text("new", cx);
            assert_eq!(e.buffer.rope().to_string(), format!("==new=={source}"));
        });
    }

    #[gpui::test]
    fn existing_inline_commands_keep_their_forward_selection(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, "中文", cx));
        editor.update(visual, |e, cx| {
            for command in [
                Command::Bold,
                Command::Italic,
                Command::Strikethrough,
                Command::Code,
            ] {
                e.anchor = 2;
                e.cursor = 0;
                e.execute(command, cx);
                assert!(e.anchor < e.cursor);
                assert_eq!(e.buffer.rope().slice(e.selection()), "中文");
                e.execute(command, cx);
                assert_eq!(e.buffer.rope().to_string(), "中文");
            }
        });
    }
}
