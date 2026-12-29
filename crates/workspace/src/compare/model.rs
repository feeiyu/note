//! Source coordinates are shared by both layouts. Project only visible rows
//! to Markdown so hidden syntax never disappears from the comparison itself.
use imara_diff::{Algorithm, Diff, InternedInput};
use language::{ImageEmbed, RichLine};
use mermaid::Diagram;
use std::{collections::HashMap, ops::Range, sync::Arc};
use text::Snapshot;
use unicode_segmentation::UnicodeSegmentation;

pub(super) enum Preview {
    Mermaid(Diagram),
    Formula(String),
    Image(ImageEmbed),
}

pub(super) struct Block {
    pub lines: Range<usize>,
    pub preview: Preview,
}

#[derive(Default)]
pub(super) struct Comparison {
    pub lines: [Vec<RichLine>; 2],
    pub outlines: [Arc<Vec<language::Heading>>; 2],
    blocks: [HashMap<usize, Block>; 2],
    pub counts: [usize; 2],
    raw: Vec<Pair>,
    rendered: Option<Vec<Pair>>,
}

#[derive(Clone, Default)]
pub(super) struct Pair {
    pub rows: [Option<usize>; 2],
    pub hunk: Option<usize>,
    pub marks: [Vec<Range<usize>>; 2],
    pub endings: Option<[&'static str; 2]>,
    pub languages: Option<Box<[String; 2]>>,
}

fn ending(line: &str) -> &'static str {
    if line.ends_with("\r\n") {
        "CRLF"
    } else if line.ends_with('\n') {
        "LF"
    } else {
        "EOF"
    }
}

fn inline(old: &str, new: &str) -> [Vec<Range<usize>>; 2] {
    let mut marks = [vec![], vec![]];
    if old == new || old.len() + new.len() > 64 * 1024 {
        return marks;
    }
    let mut input = InternedInput::default();
    input.update_before(old.graphemes(true));
    input.update_after(new.graphemes(true));
    let offsets = [old, new].map(|line| {
        line.grapheme_indices(true)
            .map(|(i, _)| i)
            .chain([line.len()])
            .collect::<Vec<_>>()
    });
    let mut diff = Diff::compute(Algorithm::Myers, &input);
    diff.postprocess_no_heuristic(&input);
    for hunk in diff.hunks() {
        for (side, range) in [hunk.before, hunk.after].into_iter().enumerate() {
            if !range.is_empty() {
                let bytes = &offsets[side];
                marks[side].push(bytes[range.start as usize]..bytes[range.end as usize]);
            }
        }
    }
    marks
}

// A paragraph can be inserted immediately before a modified paragraph.
// Look ahead only on the longer side and never skip more than the surplus.
// The fixed bounds keep the work linear even for a complete rewrite.
fn align(lines: &[Vec<&str>; 2], mut pos: [usize; 2], end: [usize; 2]) -> Vec<[Option<usize>; 2]> {
    let mut rows = Vec::new();
    while pos != end {
        let remaining = [end[0] - pos[0], end[1] - pos[1]];
        let longer = usize::from(remaining[1] > remaining[0]);
        let shorter = 1 - longer;
        let extra = remaining[longer] - remaining[shorter];
        let skip = if remaining[shorter] == 0 {
            extra
        } else if extra == 0 {
            0
        } else {
            let original = lines[shorter][pos[shorter]];
            let score = |offset: usize| {
                let candidate = lines[longer][pos[longer] + offset];
                let prefix = original
                    .chars()
                    .zip(candidate.chars())
                    .take(80)
                    .take_while(|(a, b)| a == b)
                    .count();
                let suffix = original
                    .chars()
                    .rev()
                    .zip(candidate.chars().rev())
                    .take(80)
                    .take_while(|(a, b)| a == b)
                    .count();
                prefix + suffix
            };
            let best = (0..=extra.min(8)).rev().max_by_key(|&i| score(i)).unwrap();
            if score(best) >= score(0) + 2 { best } else { 0 }
        };
        for _ in 0..skip {
            let mut row = [None, None];
            row[longer] = Some(pos[longer]);
            rows.push(row);
            pos[longer] += 1;
        }
        if remaining[shorter] > 0 {
            rows.push(pos.map(Some));
            pos[0] += 1;
            pos[1] += 1;
        }
    }
    rows
}

impl Comparison {
    pub fn new(snapshots: [Snapshot; 2]) -> Self {
        let mut doc = Self::default();
        let mut folded = false;
        for (side, snapshot) in snapshots.iter().enumerate() {
            folded |= doc.load_markdown(side, snapshot);
        }
        // Only folding changes token boundaries. Images on individual lines
        // can share alignment and inline marks with the literal source.
        let text = snapshots.each_ref().map(|s| s.rope.to_string());
        (doc.raw, doc.counts) = doc.compare(&text, &snapshots, true);
        if folded {
            doc.rendered = Some(doc.compare(&text, &snapshots, false).0);
        }
        doc.place_language_changes();
        doc
    }

    /// Single-document reads use only the unified renderer's right column.
    /// No second parse, diff tokens, or hunk computation.
    pub fn single(snapshot: &Snapshot, markdown: bool) -> Self {
        let mut doc = Self::default();
        let folded = if markdown {
            doc.load_markdown(1, snapshot)
        } else {
            doc.lines[1] = snapshot
                .rope
                .lines()
                .map(|line| {
                    let mut text = line.to_string();
                    if text.ends_with('\n') {
                        text.pop();
                        if text.ends_with('\r') {
                            text.pop();
                        }
                    }
                    RichLine {
                        text,
                        ..Default::default()
                    }
                })
                .collect();
            false
        };
        let rows = |source| {
            let mut pairs = Vec::new();
            let mut row = 0;
            while row < doc.lines[1].len() {
                pairs.push(Pair {
                    rows: [None, Some(row)],
                    ..Default::default()
                });
                row = doc.row_end(1, row, source);
            }
            pairs
        };
        let raw = rows(true);
        doc.rendered = folded.then(|| rows(false));
        doc.raw = raw;
        doc
    }

    fn load_markdown(&mut self, side: usize, snapshot: &Snapshot) -> bool {
        let rows = language::document_rows(snapshot);
        self.lines[side] = rows.lines;
        self.outlines[side] = rows.outline;
        let mut folded = false;
        for (row, line) in self.lines[side].iter().enumerate() {
            folded |= line.block.table.is_some();
            let block = if let Some(formula) = rows.formulae.at(row) {
                if formula.lines.start != row {
                    continue;
                }
                let Some((source, _)) = formula.source(snapshot) else {
                    continue;
                };
                Block {
                    lines: formula.lines.clone(),
                    preview: Preview::Formula(source.into_owned()),
                }
            } else if line.block.closed_fence
                && let Some(range) = &line.block.fence_lines
                && range.start == row
                && let Some(diagram) = Diagram::from_lines(snapshot, range.clone())
            {
                Block {
                    lines: range.clone(),
                    preview: Preview::Mermaid(diagram),
                }
            } else if !line.code
                && !line.block.in_fence
                && !line.block.unverified
                && snapshot.rope.line(row).len_chars() <= language::ROW_CHARS
                && let Some(image) = line.block.image_embed(&line.text)
            {
                Block {
                    lines: row..row + 1,
                    preview: Preview::Image(image),
                }
            } else {
                continue;
            };
            folded |= block.lines.len() > 1;
            self.blocks[side].insert(row, block);
        }
        folded
    }

    // The editor displays the language at the bottom of a code block. Move the
    // rendered change there too, so navigation lands on its visible label.
    // Keep source coordinates, line counts and literal pairs intact.
    fn place_language_changes(&mut self) {
        let mut moved = false;
        for i in 0..self.pairs(false).len() {
            let pairs = self.pairs(false);
            let pair = &pairs[i];
            let Some(hunk) = pair.hunk else { continue };
            let [Some(a), Some(b)] = pair.rows else {
                continue;
            };
            let header = |side: usize, row: usize| {
                let line = &self.lines[side][row];
                if line.block.fence != Some(language::FenceRole::Open)
                    || !line.block.closed_fence
                    || self.blocks[side].contains_key(&row)
                {
                    return None;
                }
                let end = line.block.fence_lines.as_ref()?.end - 1;
                let info = language::FenceMarker::parse(&line.text)?.info;
                Some((end, &line.text[info]))
            };
            let (Some((left, old)), Some((right, new))) = (header(0, a), header(1, b)) else {
                continue;
            };
            if old == new {
                continue;
            }
            // Body lengths may differ. Only combine matching pairs of blocks.
            let Some(offset) = pairs[i + 1..].iter().position(|p| p.rows[0] == Some(left)) else {
                continue;
            };
            let footer = i + 1 + offset;
            if pairs[footer].rows[1] != Some(right) {
                continue;
            }
            let labels = Box::new([old.to_owned(), new.to_owned()]);
            let pairs = self.rendered.get_or_insert_with(|| self.raw.clone());
            pairs[i].hunk = None;
            pairs[footer].languages = Some(labels);
            pairs[footer].hunk = Some(hunk);
            moved = true;
        }
        if moved && let Some(pairs) = &mut self.rendered {
            let mut next = 0;
            for group in pairs.chunk_by_mut(|a, b| a.hunk.is_some() == b.hunk.is_some()) {
                if group[0].hunk.is_some() {
                    for pair in group {
                        pair.hunk = Some(next);
                    }
                    next += 1;
                }
            }
        }
    }

    pub fn pairs(&self, source: bool) -> &[Pair] {
        if source {
            &self.raw
        } else {
            self.rendered.as_ref().unwrap_or(&self.raw)
        }
    }

    #[cfg(test)]
    pub fn ranges(&self, source: bool) -> Vec<Range<usize>> {
        DisplayIndex::new(self, true, source)
            .changes
            .iter()
            .map(|c| c.start..c.end)
            .collect()
    }

    pub fn has_rendered_index(&self) -> bool {
        self.rendered.is_some()
    }

    pub fn block(&self, side: usize, row: usize, source: bool) -> Option<&Block> {
        if source {
            None
        } else {
            self.blocks[side].get(&row)
        }
    }

    // Keep the delimiter in the diff token so alignment-only changes are
    // navigable, but give it no separate grid row in rendered Markdown.
    fn row_end(&self, side: usize, row: usize, source: bool) -> usize {
        if source {
            return row + 1;
        }
        if let Some(block) = self.blocks[side].get(&row) {
            return block.lines.end;
        }
        if let Some(table) = &self.lines[side][row].block.table
            && table.lines.start == row
        {
            return table.delimiter_row() + 1;
        }
        row + 1
    }

    fn compare(
        &self,
        text: &[String; 2],
        snapshots: &[Snapshot; 2],
        source: bool,
    ) -> (Vec<Pair>, [usize; 2]) {
        let mut indices = [vec![], vec![]];
        let tokens: [Vec<&str>; 2] = std::array::from_fn(|side| {
            let mut tokens = Vec::new();
            let mut start = 0;
            let mut row = 0;
            while start < text[side].len() {
                indices[side].push(row);
                row = self.row_end(side, row, source);
                let end = snapshots[side].rope.line_to_byte(row);
                tokens.push(&text[side][start..end]);
                start = end;
            }
            tokens
        });
        let mut input = InternedInput::default();
        input.update_before(tokens[0].iter().copied());
        input.update_after(tokens[1].iter().copied());
        let mut diff = Diff::compute(Algorithm::Histogram, &input);
        diff.postprocess_lines(&input);
        let counts = [
            diff.count_removals() as usize,
            diff.count_additions() as usize,
        ];
        let mut pairs = Vec::with_capacity(tokens[0].len().max(tokens[1].len()));
        let mut pos = [0, 0];
        let equal_until = |pairs: &mut Vec<Pair>, pos: &mut [usize; 2], end| {
            while pos[0] < end {
                pairs.push(Pair {
                    rows: std::array::from_fn(|side| Some(indices[side][pos[side]])),
                    ..Default::default()
                });
                pos[0] += 1;
                pos[1] += 1;
            }
        };
        for (h, hunk) in diff.hunks().enumerate() {
            equal_until(&mut pairs, &mut pos, hunk.before.start as usize);
            let end = [hunk.before.end as usize, hunk.after.end as usize];
            for rows in align(&tokens, pos, end) {
                let mut pair = Pair {
                    rows: std::array::from_fn(|side| rows[side].map(|i| indices[side][i])),
                    hunk: Some(h),
                    ..Default::default()
                };
                if let [Some(a), Some(b)] = rows {
                    let left = indices[0][a];
                    let right = indices[1][b];
                    if self.block(0, left, source).is_none()
                        && self.block(1, right, source).is_none()
                    {
                        pair.marks = inline(&self.lines[0][left].text, &self.lines[1][right].text);
                    }
                    let endings = [
                        ending(input.interner[input.before[a]]),
                        ending(input.interner[input.after[b]]),
                    ];
                    if endings[0] != endings[1] {
                        pair.endings = Some(endings);
                    }
                }
                pairs.push(pair);
            }
            pos = end;
        }
        equal_until(&mut pairs, &mut pos, input.before.len());
        (pairs, counts)
    }
}

pub(super) struct Change {
    pub start: usize,
    pub end: usize,
    pub sides: [bool; 2],
}

/// Split rows map directly to pairs. Only unified replacements need an
/// explicit display order. The reverse map also covers folded source lines.
#[derive(Default)]
pub(super) struct DisplayIndex {
    pub len: usize,
    unified: Vec<(usize, Option<usize>)>,
    rows: [Vec<usize>; 2],
    pub changes: Vec<Change>,
}

impl DisplayIndex {
    pub fn item(&self, item: usize) -> (usize, Option<usize>) {
        self.unified.get(item).copied().unwrap_or((item, None))
    }

    pub fn position(&self, side: usize, row: usize) -> Option<usize> {
        self.rows[side].get(row).copied()
    }

    pub fn new(doc: &Comparison, split: bool, source: bool) -> Self {
        let pairs = doc.pairs(source);
        let mut index = Self {
            rows: doc
                .lines
                .each_ref()
                .map(|lines| Vec::with_capacity(lines.len())),
            ..Self::default()
        };
        let mut push = |i: usize, only: Option<usize>| {
            let pair = &pairs[i];
            let item = index.len;
            index.len += 1;
            if !split {
                index.unified.push((i, only));
            }
            if pair.hunk == Some(index.changes.len()) {
                index.changes.push(Change {
                    start: item,
                    end: item,
                    sides: [false; 2],
                });
            }
            for (side, row) in pair.rows.into_iter().enumerate() {
                let Some(row) = row else { continue };
                if only.is_some_and(|s| s != side) {
                    continue;
                }
                debug_assert_eq!(index.rows[side].len(), row);
                index.rows[side].resize(doc.row_end(side, row, source), item);
                if let Some(h) = pair.hunk {
                    index.changes[h].end = item + 1;
                    index.changes[h].sides[side] = true;
                }
            }
        };
        let mut start = 0;
        for group in pairs.chunk_by(|a, b| a.hunk == b.hunk) {
            if !split && group[0].hunk.is_some() {
                // Unified mode displays all removals before additions.
                for side in 0..2 {
                    for (offset, pair) in group.iter().enumerate() {
                        if pair.rows[side].is_some() {
                            push(start + offset, Some(side));
                        }
                    }
                }
            } else {
                for i in start..start + group.len() {
                    push(i, None);
                }
            }
            start += group.len();
        }
        index
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(old: &str, new: &str) -> Comparison {
        Comparison::new([old, new].map(|s| text::Buffer::new(text::Rope::from_str(s)).snapshot()))
    }

    #[test]
    fn single_snapshot_has_no_changes_and_only_markdown_folds_tables() {
        let snapshot = text::Buffer::new(text::Rope::from_str(
            "| a | b |\r\n| --- | --- |\r\n| c | d |",
        ))
        .snapshot();
        for markdown in [true, false] {
            let doc = Comparison::single(&snapshot, markdown);
            assert!(doc.lines[0].is_empty());
            assert_eq!(doc.lines[1][0].text, "| a | b |");
            assert_eq!(doc.pairs(true).len(), 3);
            assert_eq!(doc.pairs(false).len(), if markdown { 2 } else { 3 });
            assert!(doc.ranges(true).is_empty());
            assert!(doc.ranges(false).is_empty());
        }
    }

    #[test]
    fn aligned_pairs_and_unified_hunks_keep_both_source_orders() {
        let diff = compare(
            "# 标题\n旧甲\n旧乙\n相同\n删除\n末尾\n",
            "# 标题\n新甲\n新乙\n新增\n相同\n末尾\n",
        );
        assert_eq!(diff.ranges(false), [1..4, 5..6]);
        assert_eq!(diff.raw[3].rows, [None, Some(3)]);
        assert_eq!(diff.raw[4].rows, [Some(3), Some(4)]);
        assert_eq!(diff.raw[5].rows, [Some(4), None]);
        assert_eq!(diff.raw[6].rows, [Some(5), Some(5)]);
        assert_eq!(DisplayIndex::new(&diff, true, false).len, 7);
        assert_eq!(
            DisplayIndex::new(&diff, false, false).unified,
            [
                (0, None),
                (1, Some(0)),
                (2, Some(0)),
                (1, Some(1)),
                (2, Some(1)),
                (3, Some(1)),
                (4, None),
                (5, Some(0)),
                (6, None)
            ]
        );
    }

    #[test]
    fn insertion_next_to_a_replacement_does_not_steal_its_partner() {
        let old = "出发时间为上午九点。\n";
        let new = "集合地点在北门。\n出发时间为上午十点。\n";
        for (a, b, expected) in [(old, new, [None, Some(0)]), (new, old, [Some(0), None])] {
            let diff = compare(a, b);
            assert_eq!(diff.raw[0].rows, expected);
            assert_eq!(diff.raw[1].marks[0][0].len(), 3);
            assert_eq!(diff.raw[1].marks[1][0].len(), 3);
        }
    }

    #[test]
    fn graphemes_and_long_chinese_paragraphs_use_utf8_byte_ranges() {
        let prefix = "这里是中文长段落。".repeat(320);
        let diff = compare(&format!("{prefix}第3位 👨🏽‍💻"), &format!("{prefix}第5位 👩🏽‍💻"));
        for (side, expected) in [["3", "👨🏽‍💻"], ["5", "👩🏽‍💻"]].into_iter().enumerate()
        {
            let source = &diff.lines[side][0].text;
            let words: Vec<_> = diff.raw[0].marks[side]
                .iter()
                .map(|r| &source[r.clone()])
                .collect();
            assert_eq!(words, expected);
        }
    }

    #[test]
    fn inserted_and_deleted_tables_skip_only_the_delimiter_in_preview() {
        let table = "| 清单内容 | 生成与使用规则 |\n| --- | --- |\n| 身份 | 版本 |\n| | |\n";
        for side in 0..2 {
            let mut docs = ["", ""];
            docs[side] = table;
            let doc = Comparison::new(
                docs.map(|text| text::Buffer::new(text::Rope::from_str(text)).snapshot()),
            );
            assert_eq!(doc.counts[side], 4);
            for split in [true, false] {
                let rows = |source| {
                    let index = DisplayIndex::new(&doc, split, source);
                    (0..index.len)
                        .map(|i| doc.pairs(source)[index.item(i).0].rows[side].unwrap())
                        .collect::<Vec<_>>()
                };
                assert_eq!(rows(false), [0, 2, 3]);
                assert_eq!(rows(true), [0, 1, 2, 3]);
            }
        }
    }

    #[test]
    fn single_line_images_share_alignment_and_preserve_source_marks() {
        let doc = compare("![图](old.svg)", "![图](new.svg)");
        assert!(!doc.has_rendered_index());
        assert!(doc.block(0, 0, false).is_some());
        assert!(doc.block(0, 0, true).is_none());
        assert!(!doc.raw[0].marks[0].is_empty());
    }

    #[test]
    fn column_alignment_changes_are_navigable_on_the_header_and_literal_in_source() {
        let doc = Comparison::new(["---", "---:"].map(|align| {
            let text = format!("| 标题 | 数量 |\n| --- | {align} |\n| 包 | 1 |");
            text::Buffer::new(text::Rope::from_str(&text)).snapshot()
        }));
        let preview = doc.ranges(false);
        assert_eq!(preview.len(), 1);
        assert_eq!(preview[0], 0..1);
        assert_eq!(doc.row_end(1, 0, false), 2);
        assert_eq!(doc.pairs(false)[1].rows, [Some(2), Some(2)]);
        let raw = doc.ranges(true);
        assert_eq!(raw.len(), 1);
        assert_eq!(raw[0], 1..2);
        assert_eq!(doc.row_end(1, 0, true), 1);
    }

    #[test]
    fn language_changes_follow_the_block_and_leave_source_hunks_intact() {
        let old = "```rust\nstruct Demo {\n    id1: String,\n    key2: u64,\n}\n```";
        let new = old.replace("rust", "c++") + "\n";
        let doc = compare(old, &new);
        assert_eq!(doc.ranges(true), [0..1, 5..6]);
        let rendered = doc.ranges(false);
        assert_eq!(rendered.len(), 1);
        assert_eq!(rendered[0], 5..6);
        let footer = &doc.pairs(false)[5];
        assert_eq!(
            footer
                .languages
                .as_deref()
                .unwrap()
                .each_ref()
                .map(String::as_str),
            ["rust", "c++"]
        );
        assert_eq!(footer.endings, Some(["EOF", "LF"]));
        assert!(doc.pairs(true).iter().all(|p| p.languages.is_none()));

        let multiple = compare(
            "```rust\nx\nsame\n```\n\n```js\nx\n```\n",
            "```c++\ny\nsame\n```\n\n```\nx\n```\n",
        );
        assert_eq!(multiple.ranges(false), [1..2, 3..4, 7..8]);
        assert_eq!(multiple.pairs(false)[7].languages.as_ref().unwrap()[1], "");
        assert!(!compare(old, &old.replace("u64", "u32")).has_rendered_index());
    }

    #[test]
    fn fenced_examples_remain_code_instead_of_requesting_previews() {
        let source = "```markdown\n![图](sample.png)\n$$\nx^2\n$$\n```";
        let diff = compare(source, source);
        assert!(diff.blocks.iter().all(HashMap::is_empty));
        assert_eq!(diff.raw.len(), 6);
    }

    #[test]
    fn empty_files_equal_files_and_line_endings() {
        assert!(compare("", "").raw.is_empty());
        assert!(compare("相同", "相同").raw[0].hunk.is_none());
        assert_eq!(compare("", "内容").counts, [0, 1]);
        assert_eq!(compare("内容", "").counts, [1, 0]);
        let diff = compare("a\r\nb", "a\nb\n");
        assert_eq!(diff.raw[0].endings, Some(["CRLF", "LF"]));
        assert_eq!(diff.raw[1].endings, Some(["EOF", "LF"]));
    }
}
