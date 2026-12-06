//! Keep block topology, not millions of unused punctuation nodes inside large
//! code/table bodies. Included ranges retain ORIGINAL byte/row coordinates.
//! The Rope remains untouched; projection, table cells and code injections
//! always read the original source, including omitted parse interiors.
use super::*;

const MIN_BLOCK_BYTES: usize = 1024;

#[derive(Default)]
pub(super) struct Plan {
    pub ranges: Vec<tree_sitter::Range>,
    pub tables: Vec<TableInfo>,
}

pub(super) fn ranges(snapshot: &Snapshot, cancelled: &mut impl FnMut() -> bool) -> Option<Plan> {
    if snapshot.rope.len_bytes() < LARGE_DOCUMENT_BYTES {
        return Some(Plan::default());
    }
    let mut source = String::with_capacity(snapshot.rope.len_bytes());
    for chunk in snapshot.rope.chunks() {
        if cancelled() {
            return None;
        }
        source.push_str(chunk);
    }
    // Use a Markdown parser for block boundaries, not a fence/pipe regex:
    // literals in HTML, nested containers and longer delimiters matter.
    let mut excluded = Vec::new();
    let mut tables = Vec::new();
    for (event, bytes) in InlineParser::new_ext(&source, Options::ENABLE_TABLES).into_offset_iter()
    {
        if cancelled() {
            return None;
        }
        if matches!(event, Event::Start(Tag::Paragraph)) {
            // Inline styling is projected from the original Rope, not this
            // block tree. Keep both ends and a real word at the opening so
            // omission cannot turn a paragraph into a thematic break.
            let first = snapshot.rope.byte_to_char(bytes.start);
            let last = snapshot.rope.byte_to_char(bytes.end);
            if last > first + 256 && snapshot.rope.char(first).is_alphabetic() {
                excluded.push(
                    snapshot.rope.char_to_byte(first + 8)..snapshot.rope.char_to_byte(last - 8),
                );
            }
            continue;
        }
        if bytes.len() < MIN_BLOCK_BYTES {
            continue;
        }
        let keep = match event {
            Event::Start(Tag::CodeBlock(pulldown_cmark::CodeBlockKind::Fenced(_))) => 2,
            Event::Start(Tag::Table(_)) => 3,
            _ => continue,
        };
        let start = snapshot.rope.byte_to_line(bytes.start);
        let last = snapshot.rope.byte_to_line(bytes.end);
        let mut end = last + usize::from(bytes.end > snapshot.rope.line_to_byte(last));
        if end <= start + keep + 2 {
            continue;
        }
        if keep == 2 {
            // Unclosed fences must retain their existing source-mode behavior.
            let open = source
                [snapshot.rope.line_to_byte(start)..snapshot.rope.line_to_byte(start + 1)]
                .trim_end_matches(['\r', '\n']);
            let close = source
                [snapshot.rope.line_to_byte(end - 1)..snapshot.rope.line_to_byte(end)]
                .trim_end_matches(['\r', '\n']);
            let (Some(opening), Some(closing)) =
                (FenceMarker::parse(open), FenceMarker::parse(close))
            else {
                continue;
            };
            if opening.character != closing.character
                || opening.end - opening.start > closing.end - closing.start
                || !close[closing.info.clone()].trim().is_empty()
                || open[..opening.start] != close[..closing.start]
            {
                continue;
            }
        } else {
            // The editor deliberately ends a table at its first pipe-less row,
            // even where the grammar accepts a lazy data-row continuation.
            // Recovery hints must obey that same boundary.
            end = start
                + source[snapshot.rope.line_to_byte(start)..bytes.end]
                    .split_inclusive('\n')
                    .take_while(|line| table_cells(line).is_some())
                    .count();
            if end <= start + keep + 2 {
                continue;
            }
            let Some(table) = TableInfo::from_lines(snapshot, start..end) else {
                continue;
            };
            tables.push(table);
        }
        excluded
            .push(snapshot.rope.line_to_byte(start + keep)..snapshot.rope.line_to_byte(end - 2));
    }
    if excluded.is_empty() {
        return Some(Plan::default());
    }
    let mut included = Vec::with_capacity(excluded.len() + 1);
    let mut start = 0;
    for range in excluded {
        if range.start < start {
            continue;
        }
        if start < range.start {
            included.push(markdown_range(snapshot, start..range.start));
        }
        start = range.end;
    }
    if start < source.len() {
        included.push(markdown_range(snapshot, start..source.len()));
    }
    Some(Plan {
        ranges: included,
        tables,
    })
}

pub(super) fn intersect(
    snapshot: &Snapshot,
    left: &[tree_sitter::Range],
    right: Vec<tree_sitter::Range>,
) -> Vec<tree_sitter::Range> {
    if left.is_empty() {
        return right;
    }
    let (mut a, mut b) = (0, 0);
    let mut result = Vec::new();
    while a < left.len() && b < right.len() {
        let start = left[a].start_byte.max(right[b].start_byte);
        let end = left[a].end_byte.min(right[b].end_byte);
        if start < end {
            result.push(markdown_range(snapshot, start..end));
        }
        if left[a].end_byte <= right[b].end_byte {
            a += 1;
        } else {
            b += 1;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(source: &str) {
        let snapshot = text::Buffer::new(text::Rope::from_str(source)).snapshot();
        let mut parser = markdown_parser();
        let full = parse_markdown_ranges(
            &mut parser,
            &snapshot,
            None,
            &mut || false,
            &Plan::default(),
        )
        .unwrap();
        let compact = parse(&mut parser, &snapshot, None);
        assert!(compact.included_ranges().len() > 1);
        let mut a = Highlighter::new();
        let mut b = Highlighter::new();
        // Compare every row, including skipped interiors and container edges.
        for row in (0..snapshot.rope.len_lines()).step_by(100) {
            let viewport = Viewport {
                lines: row..(row + 100).min(snapshot.rope.len_lines()),
                column: 0,
            };
            let full_rows = render_rows(&full, &snapshot, &viewport, &mut a);
            let compact_rows = render_rows(&compact, &snapshot, &viewport, &mut b);
            for (offset, (a, b)) in full_rows.iter().zip(&compact_rows).enumerate() {
                assert_eq!(a.code, b.code, "row={}", row + offset);
                let mut a_block = a.block.clone();
                let mut b_block = b.block.clone();
                // Definition maps are rebuilt from the untouched source and
                // have randomized debug ordering, not stable pointer identity.
                a_block.definitions = Default::default();
                b_block.definitions = Default::default();
                assert_eq!(
                    format!("{a_block:?}"),
                    format!("{b_block:?}"),
                    "row={}",
                    row + offset
                );
                assert_eq!(a.text, b.text);
                assert_eq!(
                    format!("{:?}", a.spans),
                    format!("{:?}", b.spans),
                    "row={}",
                    row + offset
                );
            }
        }
        let full_outline = collect_outline(&full, &snapshot);
        let compact_outline = collect_outline(&compact, &snapshot);
        assert_eq!(format!("{full_outline:?}"), format!("{compact_outline:?}"));
        for row in [
            0,
            10,
            snapshot.rope.len_lines() / 2,
            snapshot.rope.len_lines() - 1,
        ] {
            let position = snapshot.rope.line_to_char(row);
            let a = expanded_selection(&full, &full_outline, &snapshot, position..position);
            let b = expanded_selection(&compact, &compact_outline, &snapshot, position..position);
            assert_eq!(a, b, "selection row={row}");
        }
    }

    #[test]
    fn compact_interiors_preserve_context_highlights_and_source_coordinates() {
        let code = format!(
            "```rust\n{}```\n\n",
            "let value = 42; // **literal** | 中文\n".repeat(100)
        );
        let table = format!(
            "| a | b |\n|---|---|\n{}\n",
            "| **bold** | 中文 |\n".repeat(300)
        );
        let prefix = "ordinary paragraph\n\n".repeat(14000);
        compare(&format!("{prefix}# Heading\n\n{code}{table}after\n"));
        compare(&format!(
            "{prefix}- parent\n\n  ```rust\n{}  ```\n\n> quote\n>\n> ```rust\n{}> ```\n",
            "  let value = 42;\n".repeat(100),
            "> let value = 42;\n".repeat(100)
        ));
        compare(&format!(
            "{prefix}````rust\n{}````\n\n```\nunclosed\n",
            "let value = 42;\n```\n".repeat(100)
        ));
        compare(&format!(
            "{prefix}{}\n\n{}\n\n",
            "Wrapped 中文 **bold** and `inline code`. ".repeat(1000),
            ("*".repeat(1000) + "word" + &"*".repeat(1000)),
        ));
        compare(&format!(
            "{prefix}{code}{}",
            include_str!("../../../tests/fixtures/markdown-basics.md")
        ));
        compare(&format!(
            "{prefix}<div>\n```rust\n{}```\n</div>\n\n{code}",
            "literal **not code**\n".repeat(100)
        ));
    }

    #[test]
    fn compact_recovery_handles_empty_rows_in_oversized_tables() {
        let prefix = "ordinary paragraph\n\n".repeat(14000);
        let start = prefix.lines().count();
        let source = format!(
            "{prefix}| a | b |\n|---|---|\n{}\n```rust\nlet value = 1;\n```\n",
            "| | |\n".repeat(6000)
        );
        let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let rows = render_rows(
            &tree,
            &snapshot,
            &Viewport {
                lines: start + 5999..start + 6006,
                column: 0,
            },
            &mut Highlighter::new(),
        );
        assert_eq!(
            rows[0].block.table.as_ref().unwrap().lines,
            start..start + 6002
        );
        assert!(!rows[3].code);
        assert!(rows[5].code);
    }

    #[test]
    fn edited_omissions_rebuild_and_cancel_without_truncating_the_document() {
        let source = format!(
            "{}\n```rust\n{}```\n",
            "ordinary paragraph\n\n".repeat(14000),
            "let value = 1;\n".repeat(1000)
        );
        let mut buffer = text::Buffer::new(text::Rope::from_str(&source));
        let mut parser = markdown_parser();
        let mut tree = parse(&mut parser, &buffer.snapshot(), None);
        let close = buffer.rope().len_chars() - 4;
        let edit = buffer.replace(close..close + 3, "not a fence");
        tree.edit(&edit);
        let after = buffer.snapshot();
        let incremental = parse(&mut parser, &after, Some(&tree));
        let fresh = parse(&mut markdown_parser(), &after, None);
        assert_eq!(
            incremental.root_node().to_sexp(),
            fresh.root_node().to_sexp()
        );
        let row = after.rope.len_lines() - 3;
        assert!(!block_context_raw(&incremental, &after, row).0.closed_fence);
        assert!(ranges(&after, &mut || true).is_none());
    }
}
