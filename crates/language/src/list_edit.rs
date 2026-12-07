//! One bounded syntax query supplies list eligibility, parent and item extent.
use super::*;

pub struct ListIndent {
    pub rows: Range<usize>,
    pub columns: isize,
}

fn code_block_indent_with_tree(
    snapshot: &Snapshot,
    rows: Range<usize>,
    tree: &Tree,
) -> Option<ListIndent> {
    let start = rows.start.saturating_sub(64);
    if snapshot.rope.line_to_byte(rows.start) - snapshot.rope.line_to_byte(start) > MAX_BLOCK_BYTES
    {
        return None;
    }
    let previous = (start..rows.start)
        .rev()
        .find(|&row| !line_window(snapshot, row, 0).trim().is_empty())?;
    let source = line_window(snapshot, rows.start, 0);
    let prefix = BlockPrefix::parse(&source);
    // A fence sharing a list marker cannot move independently of that item.
    if prefix.list.is_some() {
        return None;
    }
    let previous_source = line_window(snapshot, previous, 0);
    let byte =
        snapshot.rope.line_to_byte(previous) + BlockPrefix::parse(&previous_source).content_start;
    let mut node = tree.root_node().descendant_for_byte_range(byte, byte);
    let mut columns = None;
    while let Some(current) = node {
        if current.kind() == "list_item" {
            let candidate_source = line_window(snapshot, current.start_position().row, 0);
            let candidate = BlockPrefix::parse(&candidate_source);
            if candidate.quote_markers.len() == prefix.quote_markers.len()
                && candidate.indent >= prefix.indent
                && let Some(marker) = candidate.list
            {
                let width: usize = candidate_source[marker.range]
                    .bytes()
                    .map(|byte| if byte == b'\t' { 4 } else { 1 })
                    .sum();
                columns = Some((candidate.indent + width - prefix.indent) as isize);
            }
        }
        node = current.parent();
    }
    Some(ListIndent {
        rows,
        columns: columns?,
    })
}

/// Nest a selected fence under the preceding list item. No proven parent
/// means no edit, never literal whitespace insertion.
pub fn code_block_indent(snapshot: &Snapshot, rows: Range<usize>) -> Option<ListIndent> {
    let local = bounded_prefix(snapshot, rows.start)?;
    let tree = parse(&mut markdown_parser(), &local, None);
    code_block_indent_with_tree(&local, rows, &tree)
}

impl LanguageWorker {
    pub fn code_block_indent(&self, snapshot: &Snapshot, rows: Range<usize>) -> Option<ListIndent> {
        if let Some(syntax) = self.geometry(snapshot.revision)
            && syntax.revision == snapshot.revision
        {
            return code_block_indent_with_tree(snapshot, rows, &syntax.tree);
        }
        code_block_indent(snapshot, rows)
    }

    pub fn list_indent(
        &self,
        snapshot: &Snapshot,
        row: usize,
        outdent: bool,
    ) -> Option<ListIndent> {
        // Item ends are byte positions, so rebased display geometry is not enough.
        let syntax = self
            .geometry(snapshot.revision)
            .filter(|syntax| syntax.revision == snapshot.revision);
        list_indent_with_syntax(
            snapshot,
            row,
            outdent,
            syntax.as_ref().map(|s| (&s.tree, s.structure.as_ref())),
        )
    }
}

/// None preserves non-list Tab behavior; zero columns consumes a list operation
/// without editing. An empty range means its full extent could not be proven
/// within the synchronous budget, so no partial item may be moved.
pub fn list_indent(snapshot: &Snapshot, row: usize, outdent: bool) -> Option<ListIndent> {
    list_indent_with_syntax(snapshot, row, outdent, None)
}

fn bounded_prefix(snapshot: &Snapshot, row: usize) -> Option<Snapshot> {
    let end = bounded_block_end(snapshot, 0);
    (row < end).then(|| Snapshot {
        rope: snapshot
            .rope
            .byte_slice(..snapshot.rope.line_to_byte(end))
            .into(),
        revision: snapshot.revision,
    })
}

fn list_indent_with_syntax(
    snapshot: &Snapshot,
    row: usize,
    outdent: bool,
    syntax: Option<(&Tree, &EffectiveStructure)>,
) -> Option<ListIndent> {
    let source = line_window(snapshot, row, 0);
    let prefix = BlockPrefix::parse(&source);
    let marker = prefix.list.as_ref()?;
    let unchanged = || {
        Some(ListIndent {
            rows: row..row,
            columns: 0,
        })
    };
    let owned;
    let (parsed, tree, structure, complete) = if let Some((tree, structure)) = syntax {
        (snapshot, tree, structure, true)
    } else {
        // Without a current tree, a slice starting mid-document can mistake
        // a closing fence for an opener. Parse only a bounded document prefix.
        let Some(local) = bounded_prefix(snapshot, row) else {
            return unchanged();
        };
        let complete = local.rope.len_bytes() == snapshot.rope.len_bytes();
        let tree = parse(&mut markdown_parser(), &local, None);
        let structure = EffectiveStructure::build(&local, &tree, Scope::Local, &mut || false)?;
        owned = (local, tree, structure);
        (&owned.0, &owned.1, &owned.2, complete)
    };
    if block_context_raw(tree, parsed, row).0.in_fence || TableInfo::discover(parsed, row).is_some()
    {
        return None;
    }
    let (effective, tree) = structure
        .normalized
        .as_ref()
        .map_or((parsed, tree), |(s, t)| (s, t));
    let byte = effective.rope.line_to_byte(row) + marker.range.start;
    let mut node = tree.root_node().descendant_for_byte_range(byte, byte);
    let mut last = None;
    while let Some(current) = node {
        if current.kind() == "list_item"
            && current.start_position() == tree_sitter::Point::new(row, marker.range.start)
        {
            last = Some(structure::block_lines(effective, current, prefix.quote_markers.len()).end);
            break;
        }
        node = current.parent();
    }
    let Some(last) = last else {
        return unchanged();
    };
    if !complete && last >= parsed.rope.len_lines().saturating_sub(1) {
        return unchanged();
    }
    let end = last.max(row + 1).min(snapshot.rope.len_lines());
    let start = row.saturating_sub(64);
    if end - start > MAX_BLOCK_ROWS
        || snapshot.rope.line_to_byte(end) - snapshot.rope.line_to_byte(start) > MAX_BLOCK_BYTES
    {
        return unchanged();
    }
    let mut width = if outdent && start == 0 {
        prefix.indent
    } else {
        0
    };
    for previous in (start..row).rev() {
        let line = line_window(snapshot, previous, 0);
        if line.trim().is_empty() {
            continue;
        }
        let candidate = BlockPrefix::parse(&line);
        if candidate.quote_markers.len() != prefix.quote_markers.len() {
            break;
        }
        if outdent && candidate.indent < prefix.indent && candidate.list.is_some() {
            width = prefix.indent - candidate.indent;
            break;
        }
        if candidate.indent < prefix.indent {
            break;
        }
        if candidate.indent > prefix.indent || outdent {
            continue;
        }
        if let Some(marker) = candidate.list
            && !block_context_raw(tree, effective, previous).0.in_fence
        {
            width = line[marker.range]
                .trim_end_matches([' ', '\t'])
                .chars()
                .count()
                + 1;
        }
        break;
    }
    Some(ListIndent {
        rows: row..end,
        columns: if outdent {
            -(width as isize)
        } else {
            width as isize
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_blocks_use_the_nearest_eligible_list_level() {
        for (source, row, columns) in [
            ("> - parent\n> ```\n> body\n> ```", 1, Some(2)),
            ("> - parent\n```\nbody\n```", 1, None),
            ("- parent\n  - child\n```\nbody\n```", 2, Some(2)),
            ("- parent\n  - child\n  ```\n  body\n  ```", 2, Some(2)),
            ("- parent\n  ```\n  body\n  ```", 1, None),
            ("- parent\n\noutside\n```\nbody\n```", 3, None),
            ("- parent\n---\n```\nbody\n```", 2, None),
        ] {
            let snapshot = text::Buffer::new(text::Rope::from_str(source)).snapshot();
            let plan = code_block_indent(&snapshot, row..row + 3);
            assert_eq!(plan.map(|plan| plan.columns), columns, "{source:?}");
        }
    }

    #[test]
    fn code_block_indent_finds_a_list_after_a_long_fence() {
        let source = format!(
            "```text\n{}```\n\n- parent\n\n```text\nchild\n```\n",
            "body\n".repeat(80)
        );
        let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
        let plan = code_block_indent(&snapshot, 85..88).unwrap();
        assert_eq!(plan.rows, 85..88);
        assert_eq!(plan.columns, 2);
    }

    #[test]
    fn current_syntax_distinguishes_code_from_lists_beyond_the_fallback_budget() {
        let source = format!(
            "```text\n{}- code\n```\n\n- parent\n- child\n",
            "body\n".repeat(MAX_BLOCK_ROWS)
        );
        let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let structure =
            EffectiveStructure::build(&snapshot, &tree, Scope::Local, &mut || false).unwrap();
        let syntax = Some((&tree, &structure));
        let code = MAX_BLOCK_ROWS + 1;
        let child = code + 4;

        assert!(list_indent_with_syntax(&snapshot, code, false, syntax).is_none());
        assert_eq!(list_indent(&snapshot, child, false).unwrap().columns, 0);
        let plan = list_indent_with_syntax(&snapshot, child, false, syntax).unwrap();
        assert_eq!(plan.rows, child..child + 1);
        assert_eq!(plan.columns, 2);
    }

    #[test]
    fn nested_item_extent_includes_children_but_not_the_next_sibling() {
        for quote in ["", "> "] {
            let source = [
                "- parent",
                "  - first",
                "  - middle",
                "    - child",
                "  - last",
            ]
            .map(|line| format!("{quote}{line}"))
            .join("\n");
            let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
            for (outdent, columns) in [(false, 2), (true, -2)] {
                let plan = list_indent(&snapshot, 2, outdent).unwrap();
                assert_eq!(plan.rows, 2..4);
                assert_eq!(plan.columns, columns);
            }
        }
    }

    #[test]
    fn oversize_items_are_not_partially_indented() {
        for source in [
            format!("- first\n- second\n{}", "continuation\n".repeat(3000)),
            format!("- first\n- {}\n", "x".repeat(300_000)),
        ] {
            let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
            let plan = list_indent(&snapshot, 1, false).unwrap();
            assert_eq!(plan.columns, 0);
            assert!(plan.rows.is_empty());
        }
    }
}
