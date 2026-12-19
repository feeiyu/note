use super::*;

fn document(text: &str) -> (Snapshot, Vec<BlockContext>) {
    let snapshot = text::Buffer::new(text::Rope::from_str(text)).snapshot();
    let blocks = crate::local_block_contexts(&snapshot, 0..snapshot.rope.len_lines(), 256);
    (snapshot, blocks)
}

#[test]
fn split_uses_the_existing_ending_and_keeps_the_next_paragraph_editable() {
    for ending in ["\n", "\r\n"] {
        let (snapshot, blocks) = document(&format!("开头\r\n中🦀{ending}结尾"));
        let line = MarkdownLine::new(&snapshot, 1, "\r\n");
        let end = "中🦀".len();
        let next = end + ending.len();
        let expected = LineEdit::replace(next..next, ending.to_owned());
        assert_eq!(
            line.split(&blocks[1], end, true, |r| blocks[r].clone()),
            Some(expected.clone())
        );
        assert_eq!(
            line.soft_break(&blocks[1], end..end, true, |r| blocks[r].clone()),
            expected
        );
        assert_eq!(
            line.open_line(&blocks[1], false, |r| blocks[r].clone()),
            Some(expected)
        );
    }
}

#[test]
fn adjacent_block_needs_its_own_separator_and_one_neighbor_lookup() {
    let (snapshot, blocks) = document("正文\r\n## 新章");
    let line = MarkdownLine::new(&snapshot, 0, "\r\n");
    let lookups = std::cell::Cell::new(0);
    let lookup = |row: usize| {
        assert_eq!(row, 1);
        lookups.set(lookups.get() + 1);
        blocks[row].clone()
    };
    let end = line.source().len();
    assert!(line.split(&blocks[0], end, true, lookup).is_none());
    let edit = line.paragraph_newline(&blocks[0], end, lookup).unwrap();
    assert_eq!(edit.range, end..end);
    assert_eq!(edit.text, "\r\n\r\n\r\n");
    assert_eq!(edit.caret, 4);
    assert_eq!(lookups.get(), 1);
    let soft = line.soft_break(&blocks[0], end..end, true, lookup);
    assert_eq!(soft.text, "\r\n\r\n");
    assert_eq!(soft.caret, 2);
}

#[test]
fn lazy_quotes_recover_the_outer_marker_and_reuse_a_final_line() {
    let (snapshot, blocks) = document("> 首行\r\n续行\r\n");
    let line = MarkdownLine::new(&snapshot, 1, "\r\n");
    let edit = line
        .paragraph_newline(&blocks[1], "续行".len(), |r| blocks[r].clone())
        .unwrap();
    assert_eq!(edit.range, "续行".len().."续行\r\n".len());
    assert_eq!(edit.text, "\r\n> \r\n> ");
    assert_eq!(edit.caret, edit.text.len());
    let opening = MarkdownLine::new(&snapshot, 0, "\r\n");
    assert!(opening.selected_paragraph_break(&blocks[0], 0).is_none());
    assert_eq!(
        opening.selected_paragraph_break(&blocks[0], 2).as_deref(),
        Some("\r\n> \r\n> ")
    );
}

#[test]
fn exit_quote_only_rewrites_the_hidden_delimiter_in_the_same_container() {
    let (snapshot, blocks) = document("> > 内容\r\n> > \r\n> > ");
    let line = || MarkdownLine::new(&snapshot, 2, "\r\n");
    assert!(
        line()
            .exit_empty_quote(&blocks[2], true, |_| false)
            .is_none()
    );
    let (row, edit) = line()
        .exit_empty_quote(&blocks[2], true, |r| r == 1)
        .unwrap();
    assert_eq!(row, 1);
    assert_eq!(edit.range, 2.."> > \r\n> > ".len());
    assert_eq!(edit.text, "\r\n> ");
}

#[test]
fn list_breaks_use_the_owning_item_not_the_continuation_text() {
    let (snapshot, blocks) = document("> 9) [x] 中文\r\n>    续🦀");
    let line = MarkdownLine::new(&snapshot, 1, "\r\n");
    let end = line.source().len();
    let soft = line.soft_break(&blocks[1], end..end, true, |_| unreachable!());
    assert_eq!(soft, LineEdit::replace(end..end, "\r\n>    ".to_owned()));
    let sibling = line
        .split(&blocks[1], end, true, |_| unreachable!())
        .unwrap();
    assert_eq!(
        sibling,
        LineEdit::replace(end..end, "\r\n> 10) [ ] ".to_owned())
    );
    let above = MarkdownLine::new(&snapshot, 0, "\r\n")
        .open_line(&blocks[0], true, |_| unreachable!())
        .unwrap();
    assert_eq!(above.text, "> 9) [ ] \r\n");
    assert_eq!(above.caret, "> 9) [ ] ".len());
}

#[test]
fn list_join_is_in_document_bytes_and_cannot_consume_another_item() {
    let (snapshot, blocks) = document("🦀\r\n\r\n- 中文\r\n  续行\r\n- 同级");
    let lookup = |r: usize| blocks[r].clone();
    let join = list_continuation_join(&snapshot, 2, 2, false, lookup).unwrap();
    assert_eq!(snapshot.rope.byte_slice(join.clone()), "\r\n  ");
    assert_eq!(
        list_continuation_join(&snapshot, 3, 2, true, lookup),
        Some(join)
    );
    assert!(list_continuation_join(&snapshot, 3, 2, false, lookup).is_none());
    assert!(
        list_continuation_join(&snapshot, 2, 2, false, |_| BlockContext::unverified()).is_none()
    );
}

#[test]
fn deletion_maps_a_whole_grapheme_without_consuming_markup() {
    for grapheme in ["e\u{301}", "👩‍💻"] {
        let source = format!("中**{grapheme}**后");
        let projection = Projection::inline(&source);
        let start = "中**".len();
        let end = start + grapheme.len();
        assert_eq!(projection.grapheme_deletion(start, false), Some(start..end));
        assert_eq!(projection.grapheme_deletion(end, true), Some(start..end));
    }
}

#[test]
fn unverified_rows_cannot_trigger_structural_edits_or_neighbor_queries() {
    let (snapshot, mut blocks) = document("> - item\n>   text\n>   next");
    let block = &mut blocks[1];
    block.unverified = true;
    let line = MarkdownLine::new(&snapshot, 1, "\n");
    let end = line.source().len();
    assert!(line.split(block, end, true, |_| unreachable!()).is_none());
    assert!(
        line.paragraph_newline(block, end, |_| unreachable!())
            .is_none()
    );
    assert_eq!(
        line.soft_break(block, end..end, true, |_| unreachable!())
            .text,
        "\n"
    );
    assert!(line.open_line(block, true, |_| unreachable!()).is_none());
}

#[test]
fn quoted_code_uses_body_syntax_but_returns_line_relative_bytes() {
    let (snapshot, blocks) = document("> ```rust\r\n> // 🦀\r\n> fn main() {  }\r\n> ```");
    let line = MarkdownLine::new(&snapshot, 2, "\r\n");
    let column = line.source().find('{').unwrap() + 1;
    let edit = line.code_newline(&blocks[2], column, 4, "\t", "\r\n");
    assert_eq!(edit.range, column..column + 2);
    assert_eq!(edit.text, "\r\n> \t\r\n> ");
    assert_eq!(edit.caret, "\r\n> \t".len());
    let mut unproven = blocks[2].clone();
    unproven.closed_fence = false;
    let fallback = line.code_newline(&unproven, column, 4, "\t", "\r\n");
    assert_eq!(
        fallback,
        LineEdit::replace(column..column, "\r\n> ".to_owned())
    );
}
