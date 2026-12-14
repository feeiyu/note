//! Markdown parsing and fenced-language highlighting, independent of GPUI.
//!
//! One worker owns syntax trees. Its mailbox coalesces viewport requests and
//! retains at most 256 edits. Overflow falls back to a fresh background parse.
mod block_flow;
pub use block_flow::{
    BlockFlow, BlockKind, RowBoundary, blank_row_depth, is_blank_row, is_container_blank,
};
mod code;
use code::Grammar;
pub use code::{code_language, code_language_choices};
#[cfg(test)]
mod code_tests;
mod compact;
mod definitions;
mod display_math;
pub mod front_matter;
mod highlight;
mod image;
pub use definitions::{Definitions, Footnote};
pub use display_math::{DisplayMath, DisplayMathIndex};
mod indent;
#[cfg(test)]
mod markdown_regression_tests;
mod presentation;
mod projection;
mod structure;
use structure::{EffectiveStructure, Scope};
mod list_edit;
pub use list_edit::{ListIndent, code_block_indent, list_indent};
mod table;
mod typing;
pub use image::{ImageEmbed, ImageReference, image_references};
pub use indent::MAX_INDENT_BYTES;
pub use projection::{Link, Projection, external_url, plain_text_body};
pub use table::{
    Alignment, TableAction, TableCell, TableEdit, TableInfo, escape_cell_input, table_cells,
    table_from_header, table_from_tsv, table_line,
};
pub use typing::{closing_pair, code_newline_edit, should_autoclose};
mod blocks;
pub use blocks::{
    AlertKind, BlockContext, BlockPrefix, FenceMarker, FenceRole, LineEdit, newline_edit,
};

use pulldown_cmark::{Event, Options, Parser as InlineParser, Tag, TagEnd};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use text::{Snapshot, chunk_at};
use tree_sitter::{InputEdit, ParseOptions, Parser, QueryCursor, StreamingIterator, Tree};

pub const ROW_CHARS: usize = 2048;
pub const LARGE_DOCUMENT_BYTES: usize = 256 * 1024;
const MAX_INJECTION_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    #[default]
    Text,
    ListMarker,
    Heading,
    Bold,
    Italic,
    Underline,
    Strikethrough,
    Highlight,
    Code,
    Link,
    Comment,
    Keyword,
    Function,
    Type,
    Operator,
    Property,
    Constant,
    Punctuation,
    CommentDoc,
    String,
    Number,
}

#[derive(Clone, Debug)]
pub struct Span {
    pub bytes: Range<usize>,
    pub style: Style,
}

#[derive(Clone, Debug, Default)]
pub struct RichLine {
    pub text: String,
    pub spans: Vec<Span>,
    pub code: bool,
    pub block: BlockContext,
}

#[derive(Clone, Debug, Default)]
pub struct Heading {
    pub line: usize,
    pub level: usize,
    pub title: String,
    /// Inline styles in display bytes, relative to `title` (no section number).
    pub title_spans: Vec<Span>,
    /// Previous source-based title, only stored when different. Persisted
    /// outline fold paths must not depend on how we render the label.
    pub source_key: Option<String>,
}

impl Heading {
    pub fn outline_key(&self) -> &str {
        self.source_key.as_deref().unwrap_or(&self.title)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Viewport {
    /// Source bounds, including folds. Iterate `ranges()` to visit analyzed rows.
    pub lines: Range<usize>,
    pub column: usize,
    // Sorted, disjoint hidden ranges clipped to `lines`. Display rows are
    // packed in source order, so a fold never allocates rows for its body.
    gaps: Vec<Range<usize>>,
}

impl Viewport {
    pub fn new(lines: Range<usize>, column: usize) -> Self {
        Self {
            lines,
            column,
            gaps: Vec::new(),
        }
    }

    pub fn with_folds(lines: Range<usize>, column: usize, folds: &[Range<usize>]) -> Self {
        let mut viewport = Self::new(lines, column);
        let mut gaps: Vec<_> = folds
            .iter()
            .filter_map(|fold| {
                let gap = viewport.lines.start.max(fold.start)..viewport.lines.end.min(fold.end);
                (!gap.is_empty()).then_some(gap)
            })
            .collect();
        gaps.sort_unstable_by_key(|gap| gap.start);
        for gap in gaps {
            if let Some(last) = viewport.gaps.last_mut()
                && gap.start <= last.end
            {
                last.end = last.end.max(gap.end);
            } else {
                viewport.gaps.push(gap);
            }
        }
        viewport
    }

    pub fn ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        let starts = std::iter::once(self.lines.start).chain(self.gaps.iter().map(|gap| gap.end));
        let ends = self
            .gaps
            .iter()
            .map(|gap| gap.start)
            .chain(std::iter::once(self.lines.end));
        starts
            .zip(ends)
            .filter_map(|(start, end)| (start < end).then_some(start..end))
    }

    pub fn covers(&self, other: &Self) -> bool {
        self.column == other.column
            && other.ranges().all(|range| {
                self.lines.start <= range.start
                    && self.lines.end >= range.end
                    && self
                        .gaps
                        .get(self.gaps.partition_point(|gap| gap.end <= range.start))
                        .is_none_or(|gap| gap.start >= range.end)
            })
    }

    /// Number of packed rows before a source boundary, even if it falls in a gap.
    fn offset_before(&self, row: usize) -> usize {
        let end = row.min(self.lines.end);
        end.saturating_sub(self.lines.start)
            - self
                .gaps
                .iter()
                .take_while(|gap| gap.start < end)
                .map(|gap| end.min(gap.end) - gap.start)
                .sum::<usize>()
    }

    fn index(&self, row: usize) -> Option<usize> {
        if self.gaps.is_empty() {
            return self.lines.contains(&row).then(|| row - self.lines.start);
        }
        (self.lines.contains(&row) && !self.gaps.iter().any(|gap| gap.contains(&row)))
            .then(|| self.offset_before(row))
    }
}

pub struct Analysis {
    /// Revision parsed by the worker, distinct from an edit-rebased display.
    pub revision: u64,
    /// Source version that the displayed coordinates have been mapped onto.
    pub display_revision: u64,
    pub viewport: Viewport,
    /// Local-context preview while the authoritative whole-document index runs.
    pub provisional: bool,
    pub outline: Arc<Vec<Heading>>,
    pub rows: Vec<RichLine>,
    /// Whole formula ranges intersecting this viewport, in display coordinates.
    pub formulae: DisplayMathIndex,
    pub elapsed: Duration,
}

struct Request {
    snapshot: Snapshot,
    viewport: Viewport,
    edits: Vec<InputEdit>,
    reset: bool,
    selection: Option<(Range<usize>, std::sync::mpsc::Sender<Range<usize>>)>,
}

#[derive(Clone)]
struct SyntaxSnapshot {
    revision: u64,
    geometry_revision: u64,
    tree: Tree,
    structure: Arc<EffectiveStructure>,
}

impl SyntaxSnapshot {
    fn block(&self, snapshot: &Snapshot, row: usize) -> BlockContext {
        let (mut block, _) = block_context_raw(&self.tree, snapshot, row);
        self.structure.apply(snapshot, row, &mut block);
        block
    }
}

fn needs_table_recovery(block: &BlockContext, snapshot: &Snapshot, row: usize) -> bool {
    !block.in_fence && block.table.is_none() && line_window(snapshot, row, 0).contains('|')
}

struct Shared {
    pending: Mutex<Option<Request>>,
    ready: Condvar,
    result: Mutex<Option<Analysis>>,
    syntax: Mutex<Option<SyntaxSnapshot>>,
    preview_pending: Mutex<Option<(Snapshot, Viewport)>>,
    preview_ready: Condvar,
    preview_result: Mutex<Option<Analysis>>,
    revision: AtomicU64,
    stop: AtomicBool,
}

pub struct LanguageWorker {
    shared: Arc<Shared>,
}

impl Default for LanguageWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl LanguageWorker {
    pub fn new() -> Self {
        let shared = Arc::new(Shared {
            pending: Mutex::new(None),
            ready: Condvar::new(),
            result: Mutex::new(None),
            syntax: Mutex::new(None),
            preview_pending: Mutex::new(None),
            preview_ready: Condvar::new(),
            preview_result: Mutex::new(None),
            revision: AtomicU64::new(0),
            stop: AtomicBool::new(false),
        });
        let background = shared.clone();
        std::thread::Builder::new()
            .name("note-language".into())
            .spawn(move || run(background))
            .expect("start language worker");
        let preview = shared.clone();
        std::thread::Builder::new()
            .name("note-preview".into())
            .spawn(move || run_preview(preview))
            .expect("start preview worker");
        Self { shared }
    }

    pub fn request(
        &self,
        snapshot: Snapshot,
        viewport: Viewport,
        edit: Option<InputEdit>,
        reset: bool,
    ) {
        self.request_edits(snapshot, viewport, edit, reset);
    }

    pub fn request_edits(
        &self,
        snapshot: Snapshot,
        viewport: Viewport,
        edits: impl IntoIterator<Item = InputEdit>,
        reset: bool,
    ) {
        self.shared
            .revision
            .store(snapshot.revision, Ordering::Release);
        *self.shared.preview_pending.lock().unwrap() = Some((snapshot.clone(), viewport.clone()));
        self.shared.preview_ready.notify_one();
        let mut pending = self.shared.pending.lock().unwrap();
        let (mut queued, previous_reset) = pending.take().map_or((Vec::new(), false), |previous| {
            (previous.edits, previous.reset)
        });
        let mut reset = reset || previous_reset;
        if !reset {
            queued.extend(edits.into_iter().take(257 - queued.len()));
            reset = queued.len() > 256;
        }
        if reset {
            queued.clear();
        }
        *pending = Some(Request {
            snapshot,
            viewport,
            edits: queued,
            reset,
            selection: None,
        });
        self.shared.ready.notify_one();
    }

    pub fn take_result(&self) -> Option<Analysis> {
        self.shared.result.lock().unwrap().take()
    }

    /// Returns None until the authoritative tree for this revision is ready.
    /// Clone the cheap tree handle so traversal never holds the worker lock.
    pub fn expand_selection(
        &self,
        snapshot: &Snapshot,
        range: Range<usize>,
    ) -> Option<Range<usize>> {
        let (tree, outline) = {
            let cached = self.shared.syntax.lock().unwrap();
            let syntax = cached.as_ref()?;
            if syntax.revision != snapshot.revision {
                return None;
            }
            (syntax.tree.clone(), syntax.structure.outline.clone())
        };
        Some(expanded_selection(&tree, &outline, snapshot, range))
    }

    /// A clipboard command following an outstanding Select All must use that
    /// selection before later input can run. Reuse the parser's queued edits
    /// or its in-flight tree; don't guess the range from a partial viewport.
    pub fn finish_selection(
        &self,
        snapshot: Snapshot,
        viewport: Viewport,
        range: Range<usize>,
    ) -> Option<Range<usize>> {
        if let Some(ready) = self.expand_selection(&snapshot, range.clone()) {
            return Some(ready);
        }
        let (send, receive) = std::sync::mpsc::channel();
        {
            let mut pending = self.shared.pending.lock().unwrap();
            // The editor has already requested analysis for this revision.
            if self.shared.revision.load(Ordering::Acquire) != snapshot.revision {
                return None;
            }
            let request = pending.get_or_insert_with(|| Request {
                snapshot,
                viewport,
                edits: Vec::new(),
                reset: false,
                selection: None,
            });
            request.selection = Some((range, send));
            self.shared.ready.notify_one();
        }
        receive.recv().ok()
    }

    /// Bounded geometry lookup in an already-built, same-revision syntax tree.
    /// Never parses, highlights injections, waits for a worker lock, or runs
    /// table recovery scans. Ambiguous recovery cases stay on the worker path.
    pub fn display_contexts(
        &self,
        snapshot: &Snapshot,
        viewport: &Viewport,
    ) -> Option<(u64, Vec<BlockContext>, DisplayMathIndex)> {
        if viewport.offset_before(viewport.lines.end) > 512
            || viewport.lines.end > snapshot.rope.len_lines()
        {
            return None;
        }
        let syntax = self.geometry(snapshot.revision)?;
        let formulae = syntax.structure.formulae().in_viewport(viewport);
        let contexts = viewport
            .ranges()
            .flatten()
            .map(|row| {
                if formulae.at(row).is_some() {
                    return Some(syntax.structure.literal_context(snapshot, row));
                }
                let block = syntax.block(snapshot, row);
                // A pipe row under an error node can require a bounded table
                // scan. Don't do that work for every row while painting.
                (!needs_table_recovery(&block, snapshot, row)).then_some(block)
            })
            .collect::<Option<Vec<_>>>()?;
        Some((syntax.revision, contexts, formulae))
    }

    pub fn indexed_formula_at(&self, snapshot: &Snapshot, row: usize) -> Option<DisplayMath> {
        self.geometry(snapshot.revision)?
            .structure
            .formulae()
            .at(row)
            .cloned()
    }

    pub fn indexed_edit_context(&self, snapshot: &Snapshot, row: usize) -> Option<BlockContext> {
        let syntax = self.geometry(snapshot.revision)?;
        let mut block = syntax.block(snapshot, row);
        if needs_table_recovery(&block, snapshot, row) {
            resolve_table_context(&mut block, &mut None, snapshot, row);
        }
        Some(block)
    }

    /// The synthetic final newline also makes draft openers at EOF visible.
    pub fn indexed_fence_input_context(
        &self,
        snapshot: &Snapshot,
        row: usize,
    ) -> Option<BlockContext> {
        let syntax = self.geometry(snapshot.revision)?;
        let block = syntax.block(snapshot, row);
        if !block.in_fence
            && row + 1 == snapshot.rope.len_lines()
            && let Some((source, tree)) = &syntax.structure.normalized
        {
            let normalized = block_context_raw(tree, source, row).0;
            if normalized.fence == Some(FenceRole::Open) {
                return Some(normalized);
            }
        }
        Some(block)
    }

    fn geometry(&self, revision: u64) -> Option<SyntaxSnapshot> {
        self.shared
            .syntax
            .try_lock()
            .ok()?
            .as_ref()
            .filter(|syntax| syntax.geometry_revision == revision)
            .cloned()
    }

    /// The caller proved that the batch leaves line and block boundaries
    /// unchanged. Only advance geometry, never the parsed document revision.
    pub fn advance_plain_text_geometry(&self, before: u64, after: u64) {
        if let Ok(mut cached) = self.shared.syntax.try_lock()
            && let Some(syntax) = cached.as_mut()
            && syntax.geometry_revision == before
            && syntax.structure.normalized.is_none()
            && syntax.structure.definitions.is_empty()
        {
            self.shared.revision.store(after, Ordering::Release);
            syntax.geometry_revision = after;
        }
    }

    /// Keep block geometry available while reparsing ordinary word edits.
    /// This is deliberately narrower than display-row rebasing: no line/prefix,
    /// delimiter, definition, table-header or normalized-structure changes.
    /// Syntax selection still requires the original parsed revision to match.
    pub fn preserve_display_geometry(&self, before: &Snapshot, after: &Snapshot, edit: &InputEdit) {
        let row = edit.start_position.row;
        if edit.old_end_position.row != row
            || edit.new_end_position.row != row
            || before.rope.line(row).len_chars() > ROW_CHARS
            || after.rope.line(row).len_chars() > ROW_CHARS
            || edit.old_end_byte - edit.start_byte > 512
            || edit.new_end_byte - edit.start_byte > 512
        {
            return;
        }
        for (snapshot, end) in [(before, edit.old_end_byte), (after, edit.new_end_byte)] {
            if !snapshot
                .rope
                .byte_slice(edit.start_byte..end)
                .chars()
                .all(char::is_alphanumeric)
            {
                return;
            }
        }
        let old = line_window(before, row, 0);
        let new = line_window(after, row, 0);
        let prefix = BlockPrefix::parse(&old);
        let next_prefix = BlockPrefix::parse(&new);
        if prefix.content_start > edit.start_position.column
            || prefix.content_start != next_prefix.content_start
            || old[..prefix.content_start] != new[..prefix.content_start.min(new.len())]
        {
            return;
        }
        for source in [&old, &new] {
            if !source[prefix.content_start..]
                .chars()
                .any(char::is_alphanumeric)
                || source.contains("]:")
                || source.contains("[^")
                || FenceMarker::parse(source).is_some()
            {
                return;
            }
        }
        let Ok(mut cached) = self.shared.syntax.try_lock() else {
            return;
        };
        let Some(syntax) = cached.as_mut() else {
            return;
        };
        if syntax.geometry_revision != before.revision
            || syntax.structure.normalized.is_some()
            || !syntax.structure.definitions.is_empty()
        {
            return;
        }
        if syntax.structure.formulae().at(row).is_some() {
            return;
        }
        let block = syntax.block(before, row);
        if !block.in_fence && (old.contains('<') || (block.table.is_none() && old.contains('|'))) {
            return;
        }
        if block
            .table
            .as_ref()
            .is_some_and(|table| row <= table.delimiter_row())
        {
            return;
        }
        if block.table.is_some()
            && table_cells(&old).map(|cells| cells.len())
                != table_cells(&new).map(|cells| cells.len())
        {
            // A word deletion can bring a backslash next to a pipe.
            return;
        }
        self.shared
            .revision
            .store(after.revision, Ordering::Release);
        // Geometry queries use row/prefix points. Those cannot move under the
        // checks above, so no tree edit (or O(number-of-included-ranges) update)
        // belongs on the UI thread. Only the parser worker edits syntax trees.
        syntax.geometry_revision = after.revision;
    }

    pub fn take_preview(&self) -> Option<Analysis> {
        self.shared.preview_result.lock().unwrap().take()
    }
}

impl Drop for LanguageWorker {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        // Lock before notification to avoid a lost wakeup at shutdown.
        let _pending = self.shared.pending.lock().unwrap();
        self.shared.ready.notify_one();
        let _preview = self.shared.preview_pending.lock().unwrap();
        self.shared.preview_ready.notify_one();
    }
}

fn run_preview(shared: Arc<Shared>) {
    let mut parser = markdown_parser();
    let mut highlighter = Highlighter::new();
    loop {
        let (snapshot, viewport) = {
            let mut pending = shared.preview_pending.lock().unwrap();
            while pending.is_none() && !shared.stop.load(Ordering::Acquire) {
                pending = shared.preview_ready.wait(pending).unwrap();
            }
            if shared.stop.load(Ordering::Acquire) {
                return;
            }
            pending.take().unwrap()
        };
        let started = Instant::now();
        let mut cancelled = || {
            shared.stop.load(Ordering::Acquire)
                || shared.revision.load(Ordering::Acquire) != snapshot.revision
        };
        let Some(rows) = local_preview_cancellable(
            &snapshot,
            &viewport,
            &mut parser,
            &mut highlighter,
            &mut cancelled,
        ) else {
            parser.reset();
            continue;
        };
        if shared.revision.load(Ordering::Acquire) == snapshot.revision {
            *shared.preview_result.lock().unwrap() = Some(Analysis {
                revision: snapshot.revision,
                display_revision: snapshot.revision,
                viewport,
                provisional: true,
                outline: Arc::new(Vec::new()),
                rows,
                formulae: DisplayMathIndex::default(),
                elapsed: started.elapsed(),
            });
        }
    }
}

/// Bounded-context rendering is deliberately provisional: a fence, list, or
/// reference definition outside this window needs the full document tree.
#[cfg(test)]
fn local_preview(
    snapshot: &Snapshot,
    viewport: &Viewport,
    parser: &mut Parser,
    highlighter: &mut Highlighter,
) -> Vec<RichLine> {
    local_preview_cancellable(snapshot, viewport, parser, highlighter, &mut || false).unwrap()
}

fn local_preview_cancellable(
    snapshot: &Snapshot,
    viewport: &Viewport,
    parser: &mut Parser,
    highlighter: &mut Highlighter,
    cancelled: &mut impl FnMut() -> bool,
) -> Option<Vec<RichLine>> {
    if !viewport.gaps.is_empty() {
        let mut rows = Vec::new();
        for range in viewport.ranges() {
            rows.extend(local_preview_cancellable(
                snapshot,
                &Viewport::new(range, viewport.column),
                parser,
                highlighter,
                cancelled,
            )?);
        }
        return Some(rows);
    }
    let Some(window) = bounded_block_window(snapshot, &viewport.lines, 16, std::iter::empty())
    else {
        // The authoritative worker will supply geometry. Until then, don't
        // hide delimiters or style text based on an unanchored parse.
        return viewport
            .lines
            .clone()
            .map(|row| {
                (!cancelled()).then(|| RichLine {
                    text: line_window(snapshot, row, viewport.column),
                    block: BlockContext::unverified(),
                    ..RichLine::default()
                })
            })
            .collect();
    };
    let start = window.start;
    let local = block_window_snapshot(snapshot, window);
    let tree = parse_markdown(parser, &local, None, cancelled)?;
    highlighter.cache.clear();
    highlighter.structure = None;
    let structure = highlighter.structure(&local, &tree, Scope::Local, cancelled)?;
    let mut rows = render_indexed_rows(
        &tree,
        &local,
        &Viewport::new(
            viewport.lines.start - start..viewport.lines.end - start,
            viewport.column,
        ),
        highlighter,
        &structure,
    );
    let definitions = rows
        .first()
        .map(|row| {
            let mut definitions = (*row.block.definitions).clone();
            definitions.shift_rows(start);
            Arc::new(definitions)
        })
        .unwrap_or_default();
    for row in &mut rows {
        row.block.definitions = definitions.clone();
        row.block.flow.shift_rows(start);
        if let Some(item) = &mut row.block.list_item {
            *item += start;
        }
        if let Some(underline) = &mut row.block.setext_underline_row {
            *underline += start;
        }
        if let Some(lines) = &mut row.block.fence_lines {
            lines.start += start;
            lines.end += start;
        }
        if let Some(table) = &mut row.block.table {
            table.lines.start += start;
            table.lines.end += start;
        }
    }
    Some(rows)
}

pub fn markdown_parser() -> Parser {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_md::LANGUAGE.into())
        .unwrap();
    parser
}

pub fn parse(parser: &mut Parser, snapshot: &Snapshot, old: Option<&Tree>) -> Tree {
    parse_markdown(parser, snapshot, old, &mut || false).expect("parse without cancellation")
}

fn parse_markdown(
    parser: &mut Parser,
    snapshot: &Snapshot,
    old: Option<&Tree>,
    cancelled: &mut impl FnMut() -> bool,
) -> Option<Tree> {
    let plan = compact::ranges(snapshot, cancelled)?;
    parse_markdown_ranges(parser, snapshot, old, cancelled, &plan)
}

fn parse_markdown_ranges(
    parser: &mut Parser,
    snapshot: &Snapshot,
    old: Option<&Tree>,
    cancelled: &mut impl FnMut() -> bool,
    plan: &compact::Plan,
) -> Option<Tree> {
    let base_ranges = &plan.ranges;
    parser
        .set_included_ranges(base_ranges)
        .expect("ordered block ranges");
    // A recovery tree deliberately excludes source rows. Do not reuse it as
    // a whole-document tree after an edit: reused table nodes can conceal the
    // grammar error and make incremental and fresh parses disagree.
    let whole_document = parser.included_ranges();
    // Rebuild compact topology after edits. Reusing an edited sparse tree could
    // retain a now-invalid block across a changed omission boundary.
    let old = old.filter(|tree| base_ranges.is_empty() && tree.included_ranges() == whole_document);
    let tree = parser.parse_with_options(
        &mut |byte, _| chunk_at(&snapshot.rope, byte),
        old,
        Some(ParseOptions::new().progress_callback(&mut |_| cancelled())),
    )?;
    if !tree.root_node().has_error() {
        return Some(tree);
    }
    // tree-sitter-md 0.5.3 can consume subsequent blocks into ERROR after an
    // all-empty pipe-table body row. Omit only such proven table rows from a
    // recovery parse. Included ranges retain original byte/point coordinates;
    // TableInfo::discover restores the complete table from the untouched rope.
    // Never rewrite cell contents or omit pipe-like lines inside fenced code.
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut table_hint: Option<TableInfo> = None;
    for (row, line) in snapshot.rope.lines().enumerate() {
        if cancelled() {
            return None;
        }
        let mut pipe = false;
        if !line.chars().all(|ch| {
            pipe |= ch == '|';
            ch == '|' || ch.is_whitespace()
        }) || !pipe
        {
            continue;
        }
        if block_context_raw(&tree, snapshot, row).0.in_fence {
            continue;
        }
        let byte = snapshot.rope.line_to_byte(row);
        if !base_ranges.is_empty() {
            let index = base_ranges.partition_point(|range| range.end_byte <= byte);
            if base_ranges
                .get(index)
                .is_none_or(|range| range.start_byte >= byte + line.len_bytes())
            {
                continue; // Already omitted by the compact block plan.
            }
        }
        if !table_hint
            .as_ref()
            .is_some_and(|table| table.lines.contains(&row))
        {
            let index = plan.tables.partition_point(|table| table.lines.end <= row);
            table_hint = plan
                .tables
                .get(index)
                .filter(|table| table.lines.contains(&row))
                .cloned()
                .or_else(|| TableInfo::discover(snapshot, row));
        }
        if !table_hint
            .as_ref()
            .is_some_and(|table| row > table.delimiter_row() && table.lines.contains(&row))
        {
            continue;
        }
        let end = snapshot.rope.line_to_byte(row);
        if start < end {
            ranges.push(markdown_range(snapshot, start..end));
        }
        start = end + line.len_bytes();
    }
    if start == 0 {
        return Some(tree);
    }
    if start < snapshot.rope.len_bytes() {
        ranges.push(markdown_range(snapshot, start..snapshot.rope.len_bytes()));
    }
    let ranges = compact::intersect(snapshot, base_ranges, ranges);
    parser
        .set_included_ranges(&ranges)
        .expect("ordered non-overlapping table recovery ranges");
    let recovered = parser.parse_with_options(
        &mut |byte, _| chunk_at(&snapshot.rope, byte),
        None,
        Some(ParseOptions::new().progress_callback(&mut |_| cancelled())),
    );
    parser
        .set_included_ranges(&[])
        .expect("restore whole document");
    recovered
}

fn markdown_range(snapshot: &Snapshot, bytes: Range<usize>) -> tree_sitter::Range {
    let point = |byte| {
        let row = snapshot.rope.byte_to_line(byte);
        tree_sitter::Point::new(row, byte - snapshot.rope.line_to_byte(row))
    };
    tree_sitter::Range {
        start_byte: bytes.start,
        end_byte: bytes.end,
        start_point: point(bytes.start),
        end_point: point(bytes.end),
    }
}

fn run(shared: Arc<Shared>) {
    let mut parser = markdown_parser();
    let mut tree: Option<Tree> = None;
    let mut parsed_revision = None;
    let mut highlighter = Highlighter::new();
    loop {
        let request = {
            let mut pending = shared.pending.lock().unwrap();
            while pending.is_none() && !shared.stop.load(Ordering::Acquire) {
                pending = shared.ready.wait(pending).unwrap();
            }
            if shared.stop.load(Ordering::Acquire) {
                return;
            }
            pending.take().unwrap()
        };
        let start = Instant::now();
        let revision = request.snapshot.revision;
        let mut cancelled = || {
            shared.stop.load(Ordering::Acquire)
                || shared.revision.load(Ordering::Acquire) != revision
        };
        if request.reset {
            tree = None;
            parsed_revision = None;
            highlighter.cache.clear();
            highlighter.structure = None;
        }
        if let Some(old) = tree.as_mut() {
            for edit in &request.edits {
                old.edit(edit);
            }
        }
        if parsed_revision != Some(revision) {
            let next = parse_markdown(
                &mut parser,
                &request.snapshot,
                tree.as_ref(),
                &mut cancelled,
            );
            let Some(next) = next else {
                parser.reset();
                // The edited old tree remains valid for the next request.
                continue;
            };
            tree = Some(next);
            // Node IDs can be recycled after an old tree is dropped. Keep cached
            // injections only within a single parsed revision.
            highlighter.cache.clear();
            parsed_revision = Some(revision);
        }
        let Some(structure) = highlighter.structure(
            &request.snapshot,
            tree.as_ref().unwrap(),
            Scope::Document,
            &mut cancelled,
        ) else {
            continue;
        };
        let outline = structure.outline.clone();
        if let Some((range, reply)) = request.selection {
            let selection =
                expanded_selection(tree.as_ref().unwrap(), &outline, &request.snapshot, range);
            let _ = reply.send(selection);
        }
        let formulae = structure.formulae().in_viewport(&request.viewport);
        let rows = render_indexed_rows(
            tree.as_ref().unwrap(),
            &request.snapshot,
            &request.viewport,
            &mut highlighter,
            &structure,
        );
        if shared.revision.load(Ordering::Acquire) == revision {
            {
                let mut syntax = shared.syntax.lock().unwrap();
                if shared.revision.load(Ordering::Acquire) == revision {
                    *syntax = Some(SyntaxSnapshot {
                        revision,
                        geometry_revision: revision,
                        tree: tree.as_ref().unwrap().clone(),
                        structure,
                    });
                }
            }
            *shared.result.lock().unwrap() = Some(Analysis {
                revision,
                display_revision: revision,
                viewport: request.viewport,
                provisional: false,
                outline: outline.clone(),
                rows,
                formulae,
                elapsed: start.elapsed(),
            });
        }
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn concurrent_highlighters_share_queries_but_not_parsers_or_caches() {
        let highlighters: Vec<_> = (0..16)
            .map(|_| {
                std::thread::spawn(|| {
                    let mut highlighter = Highlighter::new();
                    assert!(highlighter.grammars.is_empty());
                    highlighter.grammar("rust");
                    highlighter.grammar("typescript");
                    highlighter
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect();
        let first = &highlighters[0];
        assert_eq!(first.grammars.len(), 2);
        for other in &highlighters[1..] {
            assert!(other.cache.is_empty());
            for (name, grammar) in &first.grammars {
                let other = &other.grammars[name];
                assert!(std::ptr::eq(grammar.query, other.query));
                assert!(!std::ptr::eq(&grammar.parser, &other.parser));
            }
        }
    }

    fn expanded_selection(tree: &Tree, snapshot: &Snapshot, range: Range<usize>) -> Range<usize> {
        super::expanded_selection(tree, &collect_outline(tree, snapshot), snapshot, range)
    }

    #[test]
    fn selects_code_body_then_document() {
        let text = "# One\nintro\n## Two\n### Three\n```rust\n中文\n```\n### Next\nend\n## Peer\nend\n# Last\n";
        let snapshot = text::Buffer::new(text::Rope::from_str(text)).snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let offset = |s: &str| text[..text.find(s).unwrap()].chars().count();
        let mut range = offset("中文")..offset("中文");
        for expected in [
            offset("中文")..offset("中文") + "中文\n".chars().count(),
            0..snapshot.rope.len_chars(),
            0..snapshot.rope.len_chars(),
        ] {
            range = expanded_selection(&tree, &snapshot, range);
            assert_eq!(range, expected, "{}", tree.root_node().to_sexp());
        }
    }

    #[test]
    fn tables_adjacent_to_lists_select_table_then_document() {
        let prefix = "## Made for your flow\n\n- WYSIWYG editing with a source-mode switch\n- An outline that follows your headings\n- Incremental parsing, persistent text, and a virtualized viewport\n- 中文输入 · Unicode · 🦀\n";
        for gap in ["", "\n"] {
            for eol in ["\n", "\r\n"] {
                for suffix in ["", "\n## Next\n正文\n"] {
                    let table = "|  name|  age|\n| --- | --- |\n|  li|  12|\n";
                    let text = format!("{prefix}{gap}{table}{suffix}").replace('\n', eol);
                    let snapshot = text::Buffer::new(text::Rope::from_str(&text)).snapshot();
                    let tree = parse(&mut markdown_parser(), &snapshot, None);
                    let start = snapshot.rope.byte_to_char(text.find("|  name").unwrap());
                    let expected = start..start + table.replace('\n', eol).chars().count();
                    for target in ["name", "age", "---", "li|", "12"] {
                        let caret = snapshot.rope.byte_to_char(text.find(target).unwrap());
                        for range in [caret..caret, caret..caret + 1] {
                            let selection = expanded_selection(&tree, &snapshot, range);
                            assert_eq!(selection, expected, "{text}");
                            assert_eq!(
                                expanded_selection(&tree, &snapshot, selection),
                                0..snapshot.rope.len_chars()
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn contextual_blocks_need_at_most_two_presses() {
        let prefix = "# H1\n## H2\n### H3\n#### H4\n##### H5\n###### H6\n";
        for (body, target, block) in [
            ("plain text\n", "text", false),
            ("- first\n  - nested\n", "nested", false),
            ("> first\n> > nested\n", "nested", true),
            ("| a | b |\n| --- | --- |\n| c | d |\n", "c |", true),
        ] {
            let text = format!("{prefix}{body}\n# Peer\n");
            let snapshot = text::Buffer::new(text::Rope::from_str(&text)).snapshot();
            let tree = parse(&mut markdown_parser(), &snapshot, None);
            let position = prefix.len() + body.find(target).unwrap();
            let mut selection = position..position;
            if block {
                selection = expanded_selection(&tree, &snapshot, selection);
                assert_eq!(selection, prefix.len()..prefix.len() + body.len(), "{body}");
            } else {
                selection = expanded_selection(&tree, &snapshot, selection);
                assert_eq!(
                    selection,
                    prefix.find("###### H6").unwrap()..text.find("# Peer").unwrap()
                );
            }
            assert_eq!(
                expanded_selection(&tree, &snapshot, selection),
                0..text.len()
            );
        }
    }

    #[test]
    fn code_body_preserves_line_endings_and_excludes_fences() {
        for body in [
            "```rust\n中文\n```\n",
            "~~~py\r\nx\r\n~~~",
            "```\nx",
            "```\n```\n",
            "```",
        ] {
            let text = format!("before\n\n{body}");
            let snapshot = text::Buffer::new(text::Rope::from_str(&text)).snapshot();
            let tree = parse(&mut markdown_parser(), &snapshot, None);
            let first = expanded_selection(&tree, &snapshot, 8..8);
            let selected = snapshot.rope.slice(first.clone()).to_string();
            if body == "```\n```\n" || body == "```" {
                assert_eq!(selected, text);
            } else {
                let expected = if body.contains("中文") {
                    "中文\n"
                } else if body.contains("\r\n") {
                    "x\r\n"
                } else {
                    "x"
                };
                assert_eq!(selected, expected);
            }
            assert_eq!(
                expanded_selection(&tree, &snapshot, first),
                0..snapshot.rope.len_chars()
            );
        }
    }

    #[test]
    fn supports_setext_crlf_cross_block_selections_and_empty_files() {
        let text = "Top\r\n===\r\n\r\nfirst 中文\r\nsecond\r\n\r\nNext\r\n---\r\nbody\r\n";
        let snapshot = text::Buffer::new(text::Rope::from_str(text)).snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let start = text.find("first").unwrap();
        let end = snapshot
            .rope
            .byte_to_char(text.find("\r\n\r\nNext").unwrap() + 2);
        assert_eq!(
            expanded_selection(&tree, &snapshot, start..start),
            0..snapshot.rope.len_chars()
        );
        assert_eq!(
            expanded_selection(&tree, &snapshot, start..end),
            0..snapshot.rope.len_chars()
        );
        assert_eq!(
            expanded_selection(&tree, &snapshot, start..end + 3),
            0..snapshot.rope.len_chars()
        );
        let empty = text::Buffer::new(text::Rope::new()).snapshot();
        let tree = parse(&mut markdown_parser(), &empty, None);
        assert_eq!(expanded_selection(&tree, &empty, 0..0), 0..0);
    }

    #[test]
    fn current_section_includes_children_but_skips_parent_on_second_press() {
        let text = "intro\n# Parent\n## Current\ntext\n### Child\nchild\n## Peer\nend\n";
        let snapshot = text::Buffer::new(text::Rope::from_str(text)).snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        for (caret, expected) in [
            (0, 0..text.len()),
            (
                text.find("text").unwrap(),
                text.find("## Current").unwrap()..text.find("## Peer").unwrap(),
            ),
            (
                text.find("child\n").unwrap(),
                text.find("### Child").unwrap()..text.find("## Peer").unwrap(),
            ),
        ] {
            let selected = expanded_selection(&tree, &snapshot, caret..caret);
            assert_eq!(selected, expected);
            assert_eq!(
                expanded_selection(&tree, &snapshot, selected),
                0..text.len()
            );
        }
        let text = "First\n=====\ntext\n\nSecond\n======\nbody\n";
        let snapshot = text::Buffer::new(text::Rope::from_str(text)).snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let selected = expanded_selection(&tree, &snapshot, 13..13);
        assert_eq!(
            selected,
            0..text.find("Second").unwrap(),
            "{}",
            tree.root_node().to_sexp()
        );
        assert_eq!(
            expanded_selection(&tree, &snapshot, selected),
            0..text.len()
        );
    }
}

/// Select one contextual block or current section, then the document. Fenced code excludes
/// opening/closing delimiters and the language info string.
fn expanded_selection(
    tree: &Tree,
    outline: &[Heading],
    snapshot: &Snapshot,
    range: Range<usize>,
) -> Range<usize> {
    let rope = &snapshot.rope;
    let start = rope.char_to_byte(range.start);
    let end = rope.char_to_byte(range.end);
    let mut node = tree.root_node().descendant_for_byte_range(start, end);
    while let Some(current) = node {
        let block = matches!(
            current.kind(),
            "fenced_code_block" | "indented_code_block" | "pipe_table"
        );
        let mut ancestor = current.parent();
        let mut in_quote = false;
        while let Some(parent) = ancestor {
            in_quote |= parent.kind() == "block_quote";
            ancestor = parent.parent();
        }
        let quote = current.kind() == "block_quote" && !in_quote;
        if block || quote {
            let mut candidate =
                rope.byte_to_char(current.start_byte())..rope.byte_to_char(current.end_byte());
            if current.kind() == "fenced_code_block" {
                candidate.start = rope.line_to_char(current.start_position().row + 1);
                let mut cursor = current.walk();
                let closing = current
                    .children(&mut cursor)
                    .find(|child| {
                        child.kind() == "fenced_code_block_delimiter"
                            && child.start_position().row > current.start_position().row
                    })
                    .map(|child| child.start_position().row)
                    .or_else(|| eof_fence_close(snapshot, current));
                if let Some(row) = closing {
                    candidate.end = rope.line_to_char(row);
                }
            }
            if !candidate.is_empty()
                && candidate != range
                && (range.is_empty()
                    || (candidate.start <= range.start && candidate.end >= range.end))
                && (!range.is_empty() || start < current.end_byte())
            {
                return candidate;
            }
            // Never introduce a third step via an enclosing quote or heading.
            return 0..rope.len_chars();
        }
        node = current.parent();
    }
    // The editor also recognizes complete pipe tables adjacent to lists or
    // paragraphs, even when the Markdown tree has no pipe_table node.
    // Keep selection consistent with that bounded table discovery.
    let row = rope.char_to_line(range.start);
    if let Some(table) = TableInfo::discover(snapshot, row)
        && table.is_complete(snapshot)
    {
        let candidate = rope.line_to_char(table.lines.start)..rope.line_to_char(table.lines.end);
        if candidate.start <= range.start && candidate.end >= range.end {
            return if candidate != range {
                candidate
            } else {
                0..rope.len_chars()
            };
        }
    }
    // Tree-sitter sections do not split at Setext headings. Use the same
    // authoritative outline as the sidebar, without scanning document text.
    let index = outline.partition_point(|heading| heading.line <= row);
    if let Some(index) = index.checked_sub(1) {
        let heading = &outline[index];
        let end = outline[index + 1..]
            .iter()
            .find(|next| next.level <= heading.level)
            .map_or(rope.len_chars(), |next| rope.line_to_char(next.line));
        let section = rope.line_to_char(heading.line)..end;
        if section != range
            && section.end >= range.end
            && (!range.is_empty() || range.start < section.end)
        {
            return section;
        }
    }
    0..rope.len_chars()
}

fn setext_underline(node: tree_sitter::Node<'_>) -> Option<tree_sitter::Node<'_>> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .find(|child| matches!(child.kind(), "setext_h1_underline" | "setext_h2_underline"))
}

pub fn collect_outline(tree: &Tree, snapshot: &Snapshot) -> Vec<Heading> {
    collect_outline_with_definitions(tree, snapshot, &Definitions::from_rope(&snapshot.rope))
}

fn collect_outline_with_definitions(
    tree: &Tree,
    snapshot: &Snapshot,
    definitions: &Definitions,
) -> Vec<Heading> {
    let mut result = Vec::new();
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        if matches!(node.kind(), "atx_heading" | "setext_heading") {
            let start = node.start_position();
            let line = start.row;
            let source = line_window(snapshot, line, 0);
            // A heading inside a list or block quote starts after its container marker.
            let source = source.get(start.column..).unwrap_or(&source);
            let level = if node.kind() == "atx_heading" {
                source
                    .trim_start()
                    .chars()
                    .take_while(|ch| *ch == '#')
                    .count()
            } else if setext_underline(node).is_some_and(|u| u.kind() == "setext_h1_underline") {
                1
            } else {
                2
            };
            let title = Projection::heading_label(source.trim(), definitions);
            let key = source.trim().trim_matches('#').trim();
            result.push(Heading {
                line,
                level,
                source_key: (key != title.text).then(|| key.to_owned()),
                title: title.text,
                title_spans: title.spans,
            });
        }
        // Descend only through containers, never walk the contents of code blocks.
        let container = matches!(
            node.kind(),
            "document" | "section" | "block_quote" | "list" | "list_item"
        );
        if container && cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return result;
            }
        }
    }
}

pub fn line_window(snapshot: &Snapshot, line: usize, column: usize) -> String {
    if line >= snapshot.rope.len_lines() {
        return String::new();
    }
    let line = snapshot.rope.line(line);
    let start = column.min(line.len_chars());
    let end = (start + ROW_CHARS).min(line.len_chars());
    line.slice(start..end)
        .to_string()
        .trim_end_matches(['\r', '\n'])
        .to_owned()
}

#[cfg(test)]
fn render_rows(
    tree: &Tree,
    snapshot: &Snapshot,
    viewport: &Viewport,
    highlighter: &mut Highlighter,
) -> Vec<RichLine> {
    let structure = highlighter
        .structure(snapshot, tree, Scope::Document, &mut || false)
        .expect("uncancelled rendering");
    render_indexed_rows(tree, snapshot, viewport, highlighter, &structure)
}

fn render_indexed_rows(
    tree: &Tree,
    snapshot: &Snapshot,
    viewport: &Viewport,
    highlighter: &mut Highlighter,
    structure: &EffectiveStructure,
) -> Vec<RichLine> {
    let mut table_hint = None;
    viewport
        .ranges()
        .flatten()
        .map(|row| {
            let text = line_window(snapshot, row, viewport.column);
            if row >= snapshot.rope.len_lines() {
                return RichLine::default();
            }
            if structure.formulae().at(row).is_some() {
                return RichLine {
                    text,
                    block: structure.literal_context(snapshot, row),
                    ..RichLine::default()
                };
            }
            let byte = snapshot.rope.line_to_byte(row);
            let (mut block, fence) = block_context_raw(tree, snapshot, row);
            structure.apply(snapshot, row, &mut block);
            resolve_table_context(&mut block, &mut table_hint, snapshot, row);
            if let Some(fence) =
                fence.filter(|node| node.kind() == "indented_code_block" || block.closed_fence)
            {
                let line = snapshot.rope.line(row);
                let start = byte + line.char_to_byte(viewport.column.min(line.len_chars()));
                let spans = highlighter.spans(fence, snapshot, start..start + text.len());
                RichLine {
                    text,
                    spans,
                    code: true,
                    block,
                }
            } else {
                let mut rich = inline_preview(&text);
                rich.block = block;
                rich
            }
        })
        .collect()
}

#[cfg(test)]
fn block_context<'a>(
    tree: &'a Tree,
    snapshot: &Snapshot,
    row: usize,
) -> (BlockContext, Option<tree_sitter::Node<'a>>) {
    let (mut block, fence) = block_context_raw(tree, snapshot, row);
    EffectiveStructure::build(snapshot, tree, Scope::Document, &mut || false)
        .unwrap()
        .apply(snapshot, row, &mut block);
    (block, fence)
}

fn block_context_raw<'a>(
    tree: &'a Tree,
    snapshot: &Snapshot,
    row: usize,
) -> (BlockContext, Option<tree_sitter::Node<'a>>) {
    let source = line_window(snapshot, row, 0);
    let prefix = BlockPrefix::parse(&source);
    let point = tree_sitter::Point::new(row, prefix.content_start);
    let mut node = tree.root_node().descendant_for_point_range(point, point);
    let mut block = BlockContext::default();
    let mut fence = None;
    let mut list_code_origin = None;
    let mut list_separator_code = false;
    while let Some(current) = node {
        match current.kind() {
            "paragraph" => {
                block.math_fence_delimiter = DisplayMath::fence_column(&source).is_some()
                    && display_math::is_top_level_paragraph(current);
            }
            "list_item" => {
                list_separator_code |= list_code_origin == Some(current.start_position());
            }
            "list" => block.list_depth += 1,
            "setext_heading" => {
                if let Some(underline) = setext_underline(current) {
                    let underline_row = underline.start_position().row;
                    // A completed empty list prefix is an editable item, not
                    // a heading underline that restyles the preceding item.
                    let empty_item = BlockPrefix::parse(&line_window(snapshot, underline_row, 0))
                        .list
                        .is_some();
                    if !empty_item {
                        block.heading = if underline.kind() == "setext_h1_underline" {
                            1
                        } else {
                            2
                        };
                        block.heading_underline = underline_row == row;
                        block.setext_underline_row = Some(underline_row);
                    }
                }
            }
            "pipe_table" => {
                let end = current.end_position();
                let lines = current.start_position().row..end.row + usize::from(end.column > 0);
                block.table = TableInfo::from_lines(snapshot, lines)
                    .filter(|table| table.lines.contains(&row));
            }
            "block_quote" => {
                let opening = line_window(snapshot, current.start_position().row, 0);
                let opening_prefix = BlockPrefix::parse(&opening);
                if let Some(depth) = opening_prefix.quote_depth_at(current.start_position().column)
                {
                    block.quote_depth = block.quote_depth.max(depth);
                    if block.alert.is_none() {
                        block.alert = opening_prefix.alert.map(|(_, kind)| kind);
                    }
                }
            }
            "fenced_code_block" => {
                fence = Some(current);
                block.in_fence = true;
                block.fence_indent =
                    BlockPrefix::parse(&line_window(snapshot, current.start_position().row, 0))
                        .indent;
                let mut cursor = current.walk();
                let markers: Vec<_> = current
                    .children(&mut cursor)
                    .filter(|n| n.kind() == "fenced_code_block_delimiter")
                    .collect();
                let close_row = if markers.len() >= 2 {
                    markers.last().map(|n| n.start_position().row)
                } else {
                    eof_fence_close(snapshot, current)
                };
                block.closed_fence = close_row.is_some();
                if let Some(open) = markers.first() {
                    block.fence_lines = Some(
                        open.start_position().row
                            ..close_row.unwrap_or(open.start_position().row) + 1,
                    );
                }
                if markers
                    .first()
                    .is_some_and(|n| n.start_position().row == row)
                {
                    block.fence = Some(FenceRole::Open);
                }
                if close_row == Some(row) {
                    block.fence = Some(FenceRole::Close);
                }
            }
            "indented_code_block" => {
                fence = Some(current);
                block.indented_code = true;
                block.in_fence = true;
                block.closed_fence = true;
                let opening_row = current.start_position().row;
                let opening = BlockPrefix::parse(&line_window(snapshot, opening_row, 0));
                list_code_origin = opening
                    .list
                    .map(|marker| tree_sitter::Point::new(opening_row, marker.range.start));
            }
            _ => {}
        }
        node = current.parent();
    }
    // The editor treats all whitespace after a list marker as its separator,
    // not as an indented code block (including its trailing blank rows).
    if block.indented_code && list_separator_code {
        block.indented_code = false;
        block.in_fence = false;
        block.closed_fence = false;
        fence = None;
    }
    // In code, only enclosing quote nodes are containers. `>> example`
    // inside the fence is code, not a new nested quote.
    if !block.in_fence {
        block.quote_depth = block.quote_depth.max(prefix.quote_markers.len());
    }
    let prefix = prefix.in_quote(&source, block.quote_depth);
    if !block.in_fence && source[prefix.content_start..].starts_with('>') {
        block.quote_depth = prefix.quote_markers.len();
    }
    if block.quote_depth == 0 {
        block.alert = None;
    }
    (block, fence)
}

/// tree-sitter-md can leave a closing fence without a final newline inside
/// code_fence_content. Validate just the two delimiter lines with the same
/// grammar and a terminating newline, without changing the user's document or
/// reparsing a potentially large code body.
fn eof_fence_close(snapshot: &Snapshot, fence: tree_sitter::Node<'_>) -> Option<usize> {
    let rope = &snapshot.rope;
    let last = rope.len_lines().checked_sub(1)?;
    if fence.end_byte() != rope.len_bytes() || last <= fence.start_position().row {
        return None;
    }
    let closing = line_window(snapshot, last, 0);
    let marker = FenceMarker::parse(&closing)?;
    if !marker.info.is_empty() || rope.line(last).len_bytes() != closing.len() {
        return None;
    }
    let opening = line_window(snapshot, fence.start_position().row, 0);
    let probe = format!("{opening}\n{closing}\n");
    let tree = markdown_parser().parse(&probe, None)?;
    let byte = opening.len() + 1 + marker.start;
    let node = tree.root_node().descendant_for_byte_range(byte, byte + 1)?;
    (node.kind() == "fenced_code_block_delimiter"
        && node.parent().is_some_and(|parent| {
            parent.kind() == "fenced_code_block" && parent.start_position().row == 0
        }))
    .then_some(last)
}

// Parsing from the middle of a fenced block without its opener is ambiguous.
// Use the document start, or immediately after a retained top-level fence.
fn bounded_block_window<'a>(
    snapshot: &Snapshot,
    rows: &Range<usize>,
    lookahead: usize,
    known: impl Iterator<Item = &'a BlockContext>,
) -> Option<Range<usize>> {
    let start = known
        .filter(|block| block.closed_fence && block.quote_depth == 0 && block.list_depth == 0)
        .filter_map(|block| block.fence_lines.as_ref())
        .filter(|lines| {
            lines.end <= rows.start || (lines.start <= rows.start && lines.end < rows.end)
        })
        .map(|lines| lines.end)
        .max()
        .unwrap_or(0);
    let end = (rows.end + lookahead).min(bounded_block_end(snapshot, start));
    (rows.end <= end).then_some(start..end)
}

const MAX_BLOCK_ROWS: usize = 2048;
const MAX_BLOCK_BYTES: usize = 256 * 1024;

fn bounded_block_end(snapshot: &Snapshot, start: usize) -> usize {
    let rope = &snapshot.rope;
    let byte_cap = (rope.line_to_byte(start) + MAX_BLOCK_BYTES).min(rope.len_bytes());
    let end = if byte_cap == rope.len_bytes() {
        rope.len_lines()
    } else {
        rope.byte_to_line(byte_cap)
    };
    end.min(start + MAX_BLOCK_ROWS)
}

fn block_window_snapshot(snapshot: &Snapshot, rows: Range<usize>) -> Snapshot {
    let rope = &snapshot.rope;
    let mut slice: text::Rope = rope
        .byte_slice(rope.line_to_byte(rows.start)..rope.line_to_byte(rows.end))
        .into();
    if rows.end == rope.len_lines() {
        // Recognize draft markers on an unterminated final line.
        slice.insert_char(slice.len_chars(), '\n');
    }
    Snapshot {
        rope: slice,
        revision: snapshot.revision,
    }
}

/// A bounded synchronous fallback for Enter before an async result arrives.
/// It uses the same grammar/context rules as background rendering.
pub fn local_block_context(snapshot: &Snapshot, row: usize) -> BlockContext {
    local_block_contexts(snapshot, row..row + 1, 256).remove(0)
}

pub fn local_block_contexts(
    snapshot: &Snapshot,
    rows: Range<usize>,
    lookahead: usize,
) -> Vec<BlockContext> {
    local_block_contexts_with_fences(snapshot, rows, lookahead, std::iter::empty())
}

fn local_block_contexts_with_fences<'a>(
    snapshot: &Snapshot,
    rows: Range<usize>,
    lookahead: usize,
    known: impl Iterator<Item = &'a BlockContext>,
) -> Vec<BlockContext> {
    let known: Vec<_> = known.collect();
    let Some(window) = bounded_block_window(snapshot, &rows, lookahead, known.iter().copied())
    else {
        return rows.map(|_| BlockContext::unverified()).collect();
    };
    let start = window.start;
    let mut fences: Vec<_> = known
        .iter()
        .filter(|block| block.closed_fence && block.quote_depth == 0 && block.list_depth == 0)
        .filter_map(|block| block.fence_lines.clone())
        .filter(|lines| lines.start < window.end && lines.end >= start)
        .collect();
    fences.sort_unstable_by_key(|lines| (lines.start, lines.end));
    fences.dedup();
    let local = block_window_snapshot(snapshot, window);
    let tree = parse(&mut markdown_parser(), &local, None);
    let mut structure =
        EffectiveStructure::build(&local, &tree, Scope::Local, &mut || false).unwrap();
    structure.restore_flow_window(start, fences);
    let mut definitions = (*structure.definitions).clone();
    definitions.shift_rows(start);
    let definitions = Arc::new(definitions);
    let mut table_hint = None;
    rows.map(|row| {
        if row < start {
            // The retained fence supplies syntax, but its restored flow must
            // still reflect newly inserted paragraphs after the closing fence.
            let mut context = BlockContext::unverified();
            context.flow = structure.flow_at(snapshot, row, 0);
            return context;
        }
        let mut context = block_context_raw(&tree, &local, row - start).0;
        structure.apply_block_context(row - start, &mut context);
        context.flow = structure.flow_at(snapshot, row, context.quote_depth);
        if let Some(item) = &mut context.list_item {
            *item += start;
        }
        context.definitions = definitions.clone();
        if let Some(underline) = &mut context.setext_underline_row {
            *underline += start;
        }
        context.footnote_definition = definitions.footnote_definition_at(row).map(str::to_owned);
        if let Some(lines) = &mut context.fence_lines {
            lines.start += start;
            lines.end += start;
        }
        if let Some(table) = &mut context.table {
            table.lines.start += start;
            table.lines.end += start;
        }
        resolve_table_context(&mut context, &mut table_hint, snapshot, row);
        context
    })
    .collect()
}

fn complete_pipe_table(table: &TableInfo, snapshot: &Snapshot) -> bool {
    table.is_complete(snapshot)
        // The grammar can absorb a pipe-less following paragraph. Keep the
        // editor's existing pipe-row recovery semantics in that case.
        && table_line(snapshot, table.lines.end - 1)
            .is_some_and(|line| table_cells(&line).is_some())
}

fn resolve_table_context(
    context: &mut BlockContext,
    hint: &mut Option<TableInfo>,
    snapshot: &Snapshot,
    row: usize,
) {
    if context.in_fence {
        return;
    }
    if !hint
        .as_ref()
        .is_some_and(|table| table.lines.contains(&row))
    {
        // The parser already gives us a complete table in the normal case.
        // Recovery is for truncated/error nodes only. Scanning up to 4096 rows
        // per visible row of a larger table both repeats work and cannot
        // succeed: discover deliberately rejects oversized structural edits.
        *hint = context
            .table
            .as_ref()
            .filter(|table| table.lines.contains(&row) && complete_pipe_table(table, snapshot))
            .cloned()
            .or_else(|| TableInfo::discover(snapshot, row));
    }
    if let Some(table) = hint.as_ref().filter(|table| table.lines.contains(&row)) {
        context.table = Some(table.clone());
    }
    if context
        .table
        .as_ref()
        .is_some_and(|table| !table.is_complete(snapshot))
    {
        context.table = None;
    }
}

/// Inline styling must agree across editing, preview and export.
pub const INLINE_STYLE_OPTIONS: Options =
    Options::ENABLE_STRIKETHROUGH.union(Options::ENABLE_CJK_FRIENDLY_EMPHASIS);

pub fn inline_preview(source: &str) -> RichLine {
    let parser = InlineParser::new_ext(source, INLINE_STYLE_OPTIONS | Options::ENABLE_TASKLISTS);
    if source.contains("==") {
        let events = highlight::events(source, parser.into_offset_iter().collect());
        preview_events(events.map(|(e, _)| e))
    } else {
        preview_events(parser.map(highlight::Inline::Markdown))
    }
}

fn preview_events<'a>(events: impl Iterator<Item = highlight::Inline<'a>>) -> RichLine {
    let mut result = RichLine::default();
    let mut stack = vec![Style::Text];
    let mut strikes = Vec::new();
    let mut marks = Vec::new();
    for inline in events {
        let Some(event) = inline.into_markdown(&mut result, &mut marks) else {
            continue;
        };
        match event {
            Event::Start(tag) => {
                if matches!(tag, Tag::Strikethrough) {
                    strikes.push(result.text.len());
                }
                let style = match tag {
                    Tag::Heading { .. } => Style::Heading,
                    Tag::Strong => Style::Bold,
                    Tag::Emphasis => Style::Italic,
                    Tag::Link { .. } => Style::Link,
                    Tag::CodeBlock(_) => Style::Code,
                    _ => *stack.last().unwrap(),
                };
                if matches!(tag, Tag::Item) {
                    result.text.push_str("• ");
                }
                stack.push(style);
            }
            Event::End(end) => {
                if matches!(end, TagEnd::Strikethrough)
                    && let Some(start) = strikes.pop()
                {
                    result.spans.push(Span {
                        bytes: start..result.text.len(),
                        style: Style::Strikethrough,
                    });
                }
                if !matches!(end, TagEnd::Paragraph) && stack.len() == 1 {
                    continue;
                }
                if stack.len() > 1 {
                    stack.pop();
                }
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                let start = result.text.len();
                result.text.push_str(&text);
                result.spans.push(Span {
                    bytes: start..result.text.len(),
                    style: *stack.last().unwrap(),
                });
            }
            Event::Code(text) => {
                let start = result.text.len();
                result.text.push_str(&text);
                result.spans.push(Span {
                    bytes: start..result.text.len(),
                    style: Style::Code,
                });
            }
            Event::TaskListMarker(checked) => {
                result.text.push_str(if checked { "☑ " } else { "☐ " })
            }
            Event::SoftBreak | Event::HardBreak => result.text.push(' '),
            Event::Rule => result.text.push_str("────────────────"),
            _ => {}
        }
    }
    result
}

struct Highlighter {
    grammars: HashMap<&'static str, Grammar>,
    structure: Option<Arc<EffectiveStructure>>,
    // Tree-sitter preserves IDs for unchanged subtrees. This cache is bounded.
    cache: HashMap<usize, (usize, Vec<Span>)>,
}

impl Highlighter {
    fn new() -> Self {
        Self {
            grammars: HashMap::new(),
            structure: None,
            cache: HashMap::new(),
        }
    }

    fn grammar(&mut self, language: &'static str) -> &mut Grammar {
        self.grammars
            .entry(language)
            .or_insert_with(|| code::grammar(language).expect("registered code language"))
    }

    fn highlight_source(
        &mut self,
        language: &'static str,
        source: &str,
        offset: usize,
        depth: usize,
        spans: &mut Vec<Span>,
    ) {
        // Nested Markdown fences and embedded HTML/Vue must not recurse forever.
        if depth >= 4 || source.len() > MAX_INJECTION_BYTES {
            return;
        }
        let grammar = self.grammar(language);
        let Some(tree) = grammar.parser.parse(source, None) else {
            return;
        };
        let mut cursor = QueryCursor::new();
        let mut captures = cursor.captures(grammar.query, tree.root_node(), source.as_bytes());
        let mut styled_nodes = std::collections::HashSet::new();
        while let Some((matched, index)) = captures.next() {
            let capture = matched.captures[*index];
            let name = grammar.query.capture_names()[capture.index as usize];
            if let Some(style) = code::capture_style(name) {
                let range = (capture.node.start_byte(), capture.node.end_byte());
                // A generic identifier capture must not erase a function/type
                // capture on that same node. Still emit Text for identifiers
                // inside strings, so interpolation does not inherit string color.
                if style == Style::Text
                    && name.starts_with("variable")
                    && styled_nodes.contains(&range)
                {
                    continue;
                }
                if style != Style::Text {
                    styled_nodes.insert(range);
                }
                spans.push(Span {
                    bytes: offset + range.0..offset + range.1,
                    style,
                });
            }
        }
        let Some(query) = grammar.injections else {
            return;
        };
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(query, tree.root_node(), source.as_bytes());
        let mut injections = std::collections::BTreeMap::new();
        while let Some(matched) = matches.next() {
            let mut language = query
                .property_settings(matched.pattern_index)
                .iter()
                .find(|p| p.key.as_ref() == "injection.language")
                .and_then(|p| p.value.as_deref());
            let mut content = None;
            for capture in matched.captures {
                match query.capture_names()[capture.index as usize] {
                    "injection.language" => language = source.get(capture.node.byte_range()),
                    "injection.content" => content = Some(capture.node.byte_range()),
                    _ => {}
                }
            }
            let language = language.and_then(|name| {
                if name == "markdown_inline" {
                    Some("markdown_inline")
                } else {
                    code_language(name)
                }
            });
            // An explicit unsupported lang still overrides the default. Do not
            // silently parse e.g. CoffeeScript as JavaScript or SCSS as CSS.
            if let Some(range) = content {
                let entry = injections
                    .entry((range.start, range.end))
                    .or_insert((matched.pattern_index, language));
                if matched.pattern_index >= entry.0 {
                    *entry = (matched.pattern_index, language);
                }
            }
        }
        // Embedded spans follow outer spans, so the embedded language wins.
        for ((start, end), (_, language)) in injections {
            let Some(language) = language else { continue };
            self.highlight_source(
                language,
                &source[start..end],
                offset + start,
                depth + 1,
                spans,
            );
        }
    }

    fn spans(
        &mut self,
        fence: tree_sitter::Node<'_>,
        snapshot: &Snapshot,
        visible: Range<usize>,
    ) -> Vec<Span> {
        if fence.byte_range().len() > MAX_INJECTION_BYTES {
            return vec![];
        }
        // Include the absolute start to prevent using shifted cached byte ranges.
        let valid = self
            .cache
            .get(&fence.id())
            .is_some_and(|(start, _)| *start == fence.start_byte());
        if !valid {
            let mut cursor = fence.walk();
            let children: Vec<_> = fence.named_children(&mut cursor).collect();
            let info = children.iter().find(|node| node.kind() == "info_string");
            let content = children
                .iter()
                .find(|node| node.kind() == "code_fence_content");
            let (Some(info), Some(content)) = (info, content) else {
                return vec![];
            };
            let language = snapshot.rope.byte_slice(info.byte_range()).to_string();
            let Some(language) = code_language(&language) else {
                return vec![];
            };
            let source = snapshot.rope.byte_slice(content.byte_range()).to_string();
            let mut spans = Vec::new();
            self.highlight_source(language, &source, content.start_byte(), 0, &mut spans);
            if self.cache.len() >= 16 {
                self.cache.clear();
            }
            self.cache.insert(fence.id(), (fence.start_byte(), spans));
        }
        self.cache[&fence.id()]
            .1
            .iter()
            .filter_map(|span| {
                let start = span.bytes.start.max(visible.start);
                let end = span.bytes.end.min(visible.end);
                (start < end).then_some(Span {
                    bytes: start.saturating_sub(visible.start)..end.saturating_sub(visible.start),
                    style: span.style,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_geometry_handles_large_blocks_without_recovery_or_stale_results() {
        let source = format!(
            "```\n{}```\n\n| a | b |\n|---|---|\n{}\n",
            "code | **literal**\n".repeat(1000),
            "| x | y |\n".repeat(6000),
        );
        let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let structure = Arc::new(
            EffectiveStructure::build(&snapshot, &tree, Scope::Document, &mut || false).unwrap(),
        );
        let worker = LanguageWorker::new();
        *worker.shared.syntax.lock().unwrap() = Some(SyntaxSnapshot {
            revision: snapshot.revision,
            geometry_revision: snapshot.revision,
            tree,
            structure,
        });
        let code = worker
            .display_contexts(&snapshot, &Viewport::new(500..540, 0))
            .unwrap()
            .1;
        assert!(
            code.iter()
                .all(|b| b.in_fence && b.closed_fence && b.fence_lines == Some(0..1002))
        );
        let table = worker
            .display_contexts(&snapshot, &Viewport::new(5000..5040, 0))
            .unwrap()
            .1;
        assert!(
            table
                .iter()
                .all(|b| b.table.as_ref().is_some_and(|t| t.lines == (1003..7005)))
        );
        assert!(
            worker
                .display_contexts(&snapshot, &Viewport::new(0..513, 0))
                .is_none()
        );
        let mut stale = snapshot.clone();
        stale.revision += 1;
        assert!(
            worker
                .display_contexts(&stale, &Viewport::new(500..540, 0))
                .is_none()
        );
        let _lock = worker.shared.syntax.lock().unwrap();
        assert!(
            worker
                .display_contexts(&snapshot, &Viewport::new(500..540, 0))
                .is_none()
        );
    }

    #[test]
    fn table_index_stops_before_pipe_less_text_even_if_later_rows_have_pipes() {
        let snapshot = text::Buffer::new(text::Rope::from_str(
            "| a | b |\n|---|---|\n| x | y |\nnot a table\n| c | d |\n",
        ))
        .snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let rows = render_rows(
            &tree,
            &snapshot,
            &Viewport::new(0..5, 0),
            &mut Highlighter::new(),
        );
        assert_eq!(rows[2].block.table.as_ref().unwrap().lines, 0..3);
        assert!(rows[3].block.table.is_none());
        assert!(rows[4].block.table.is_none());
    }

    #[test]
    fn word_deletions_that_change_structure_do_not_reuse_geometry() {
        for source in [
            "x- item\n",
            "x<script>\nbody\n</script>\n",
            "| a | b |\n|---|---|\n| \\x| y |\n",
            "words x\n\n[label]: /target\n",
            "```x\nbody\n```\n",
        ] {
            let mut buffer = text::Buffer::new(text::Rope::from_str(source));
            let before = buffer.snapshot();
            let tree = parse(&mut markdown_parser(), &before, None);
            let structure = Arc::new(
                EffectiveStructure::build(&before, &tree, Scope::Document, &mut || false).unwrap(),
            );
            let worker = LanguageWorker::new();
            *worker.shared.syntax.lock().unwrap() = Some(SyntaxSnapshot {
                revision: before.revision,
                geometry_revision: before.revision,
                tree,
                structure,
            });
            let position = source.find('x').unwrap();
            let edit = buffer.replace(position..position + 1, "");
            worker.preserve_display_geometry(&before, &buffer.snapshot(), &edit);
            assert!(
                worker
                    .display_contexts(&buffer.snapshot(), &Viewport::new(0..1, 0))
                    .is_none(),
                "{source}"
            );
        }
    }

    #[test]
    fn word_edits_keep_global_geometry_but_not_syntax_selection_authority() {
        let mut buffer = text::Buffer::new(text::Rope::from_str(
            "paragraph words\n\n```\ncode\n```\n\n| a | b |\n|---|---|\n| x | y |\n",
        ));
        let snapshot = buffer.snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let structure = Arc::new(
            EffectiveStructure::build(&snapshot, &tree, Scope::Document, &mut || false).unwrap(),
        );
        let worker = LanguageWorker::new();
        *worker.shared.syntax.lock().unwrap() = Some(SyntaxSnapshot {
            revision: snapshot.revision,
            geometry_revision: snapshot.revision,
            tree,
            structure,
        });
        for (range, text) in [(15..15, "x"), (15..16, ""), (15..15, "文"), (15..16, "")] {
            let before = buffer.snapshot();
            let edit = buffer.replace(range, text);
            let after = buffer.snapshot();
            worker.preserve_display_geometry(&before, &after, &edit);
            let (revision, contexts, _) = worker
                .display_contexts(&after, &Viewport::new(2..9, 0))
                .unwrap();
            assert_eq!(revision, 0);
            assert!(contexts[1].closed_fence);
            assert_eq!(contexts[6].table.as_ref().unwrap().lines, 6..9);
            assert!(worker.expand_selection(&after, 0..0).is_none());
        }
        let before = buffer.snapshot();
        let edit = buffer.replace(0..0, "\n");
        worker.preserve_display_geometry(&before, &buffer.snapshot(), &edit);
        assert!(
            worker
                .display_contexts(&buffer.snapshot(), &Viewport::new(0..3, 0))
                .is_none()
        );
    }
    use text::{Buffer, Rope};

    #[test]
    fn fence_after_empty_table_row_is_one_closed_block() {
        let table = "| Feature | Status | Shortcut |\n| :--- | :---: | ---: |\n| Soft wrapping | Ready | Automatic |\n| Editable tables | Ready | Ctrl/Cmd+T |\n| New table row | Ready | Ctrl/Cmd+Enter |\n|  |  |  |";
        for eol in ["\n", "\r\n"] {
            for (open, body, close) in [
                ("```", "", "```"),
                ("```rust", "let x = 1;", "```"),
                ("~~~", "", "~~~"),
            ] {
                for suffix in ["", "\n", "\n\n# After\n"] {
                    let source =
                        format!("{table}\n\n\n{open}\n{body}\n{close}{suffix}").replace('\n', eol);
                    let snapshot = Buffer::new(Rope::from_str(&source)).snapshot();
                    let tree = parse(&mut markdown_parser(), &snapshot, None);
                    let rows = render_rows(
                        &tree,
                        &snapshot,
                        &Viewport::new(0..11, 0),
                        &mut Highlighter::new(),
                    );
                    let preview = local_block_contexts(&snapshot, 0..11, 256);
                    for row in 8..11 {
                        assert_eq!(
                            rows[row].block.fence_lines,
                            Some(8..11),
                            "row {row}: {}",
                            tree.root_node().to_sexp()
                        );
                        assert!(rows[row].code && rows[row].block.closed_fence);
                        assert_eq!(preview[row].fence_lines, Some(8..11));
                        assert_eq!(preview[row].fence, rows[row].block.fence);
                    }
                    assert_eq!(rows[8].block.fence, Some(FenceRole::Open));
                    assert_eq!(rows[10].block.fence, Some(FenceRole::Close));
                    assert_eq!(rows[5].block.table.as_ref().unwrap().lines, 0..6);
                    assert!(
                        rows[5]
                            .block
                            .table
                            .as_ref()
                            .unwrap()
                            .cells(&snapshot, 5)
                            .unwrap()
                            .iter()
                            .all(|cell| cell.bytes.is_empty())
                    );
                    if suffix.contains('#') {
                        assert_eq!(
                            collect_outline(&tree, &snapshot).last().unwrap().title,
                            "After"
                        );
                    }
                    assert_eq!(snapshot.rope.to_string(), source);
                }
            }
        }
    }

    #[test]
    fn worker_recovers_code_and_outline_after_empty_table_tail() {
        let source = "| A | B |\n| --- | --- |\n|  |  |\n\n```\n\n```\n\n# After\n";
        let snapshot = Buffer::new(Rope::from_str(source)).snapshot();
        let worker = LanguageWorker::new();
        worker.request(snapshot, Viewport::new(0..9, 0), None, true);
        let started = Instant::now();
        loop {
            if let Some(result) = worker.take_result() {
                assert!(!result.provisional);
                assert_eq!(result.rows[4].block.fence, Some(FenceRole::Open));
                assert_eq!(result.rows[6].block.fence, Some(FenceRole::Close));
                assert_eq!(result.rows[5].block.fence_lines, Some(4..7));
                assert_eq!(result.outline[0].line, 8);
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn empty_table_recovery_preserves_offsets_and_incremental_edits() {
        let mut buffer = Buffer::new(Rope::from_str(
            "| 中文 | B |\n| --- | --- |\n|  |  |\n| 中 | x |\n|  |  |\n\n```rust\nlet x = 1;\n```\n\n# After\n",
        ));
        let mut parser = markdown_parser();
        let mut tree = parse(&mut parser, &buffer.snapshot(), None);
        for replacement in ["value", "", "other", ""] {
            let start = buffer.rope().line_to_char(2) + 2;
            let end = start + buffer.rope().line(2).len_chars() - "|  |  |\n".chars().count();
            let edit = buffer.replace(start..end, replacement);
            tree.edit(&edit);
            let snapshot = buffer.snapshot();
            tree = parse(&mut parser, &snapshot, Some(&tree));
            let fresh = parse(&mut markdown_parser(), &snapshot, None);
            assert_eq!(tree.root_node().to_sexp(), fresh.root_node().to_sexp());
            for row in 6..9 {
                let context = block_context(&tree, &snapshot, row).0;
                assert_eq!(context.fence_lines, Some(6..9));
                assert!(context.closed_fence);
            }
            assert_eq!(collect_outline(&tree, &snapshot).last().unwrap().line, 10);
        }
        // A table-looking code body is not a Markdown table, even when its rows are empty.
        let source = "```\n| A | B |\n| --- | --- |\n|  |  |\n```\n";
        let snapshot = Buffer::new(Rope::from_str(source)).snapshot();
        let tree = parse(&mut parser, &snapshot, None);
        assert_eq!(tree.included_ranges().len(), 1);
        assert_eq!(block_context(&tree, &snapshot, 3).0.fence_lines, Some(0..5));
    }

    #[test]
    fn fenced_container_indentation_is_shared_without_consuming_code_spaces() {
        for (source, opening, indent, body) in [
            (
                "- dsaf\n- fdsf\n  - dsafs\n  ```\n  fdsf\n  ```\n  - fdsf\n",
                3,
                2,
                "fdsf",
            ),
            (
                "- outer\n  - inner\n    ```\n        code\n    ```\n",
                2,
                4,
                "    code",
            ),
            ("> - item\n>   ```\n>     code\n>   ```\n", 1, 2, "  code"),
            ("```\n    code\n```\n", 0, 0, "    code"),
        ] {
            let snapshot = Buffer::new(Rope::from_str(source)).snapshot();
            let tree = parse(&mut markdown_parser(), &snapshot, None);
            for row in opening..opening + 3 {
                for context in [
                    block_context(&tree, &snapshot, row).0,
                    local_block_context(&snapshot, row),
                ] {
                    assert!(context.closed_fence, "{source:?}, row {row}");
                    assert_eq!(context.fence_indent, indent);
                    let line = line_window(&snapshot, row, 0);
                    let projected = Projection::for_editor(&line, true, &context, false);
                    assert_eq!(projected.indent, indent);
                    if row == opening + 1 {
                        assert_eq!(projected.rich.text, body);
                    }
                }
            }
        }
    }

    #[test]
    fn eof_fence_context_matches_local_preview() {
        for source in [
            "```rust\n\n```",
            "```rust\nlet x = 1;\n```",
            "~~~text\nhello\n~~~~",
            "```rust\r\n\r\n```",
            "> ```rust\n> hello\n> ```",
            "```rust\n\n```   ",
        ] {
            let buffer = Buffer::new(Rope::from_str(source));
            let snapshot = buffer.snapshot();
            let tree = parse(&mut markdown_parser(), &snapshot, None);
            let rows = render_rows(
                &tree,
                &snapshot,
                &Viewport::new(0..3, 0),
                &mut Highlighter::new(),
            );
            for (row, rich) in rows.iter().enumerate() {
                let preview = local_block_context(&snapshot, row);
                assert!(
                    rich.code && rich.block.closed_fence,
                    "{source:?}, row {row}"
                );
                assert_eq!(rich.block.fence_lines, Some(0..3));
                assert_eq!(rich.block.fence, preview.fence);
            }
        }
    }

    #[test]
    fn eof_fence_recovery_does_not_close_invalid_markers() {
        for source in [
            "```rust",
            "```rust\nhello",
            "````rust\nhello\n```",
            "```rust\nhello\n~~~",
            "```rust\nhello\n```text",
        ] {
            let buffer = Buffer::new(Rope::from_str(source));
            let snapshot = buffer.snapshot();
            let tree = parse(&mut markdown_parser(), &snapshot, None);
            assert!(
                !block_context(&tree, &snapshot, 0).0.closed_fence,
                "{source:?}"
            );
        }
    }

    #[test]
    fn incremental_parse_matches_fresh_parse() {
        let mut buffer = Buffer::new(Rope::from_str(
            "# 中文\n\n```rust\nfn main() {}\n```\n\n## Two\n",
        ));
        let mut parser = markdown_parser();
        let mut tree = parse(&mut parser, &buffer.snapshot(), None);
        for (position, text) in [(2, "🦀"), (12, "`"), (0, "Intro\n\n")] {
            let edit = buffer.replace(position..position, text);
            tree.edit(&edit);
            tree = parse(&mut parser, &buffer.snapshot(), Some(&tree));
            let fresh = parse(&mut markdown_parser(), &buffer.snapshot(), None);
            assert_eq!(tree.root_node().to_sexp(), fresh.root_node().to_sexp());
        }
    }

    #[test]
    fn outline_ignores_fences_and_handles_setext() {
        let buffer = Buffer::new(Rope::from_str(
            "# One\n\n```md\n# Not heading\n```\n\nTwo\n---\n",
        ));
        let tree = parse(&mut markdown_parser(), &buffer.snapshot(), None);
        let outline = collect_outline(&tree, &buffer.snapshot());
        assert_eq!(
            outline
                .iter()
                .map(|h| (&*h.title, h.level))
                .collect::<Vec<_>>(),
            [("One", 1), ("Two", 2)]
        );
    }

    #[test]
    fn outline_projects_inline_markdown_without_changing_heading_anchors() {
        let snapshot = Buffer::new(Rope::from_str(concat!(
            "> ## **中文** · `C#` · [*指南*][ref] ###\r\n",
            "\r\n",
            "==说明== &amp; \\*字面\\*<br>C#\r\n---\r\n",
            "\r\n# 1. 项目 C#\r\n#\r\n",
            "\r\n[ref]: /manual\r\n",
        )))
        .snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let outline = collect_outline(&tree, &snapshot);
        assert_eq!(
            outline
                .iter()
                .map(|h| (h.line, h.level, h.title.as_str()))
                .collect::<Vec<_>>(),
            [
                (0, 2, "中文 · C# · 指南"),
                (2, 2, "说明 & *字面* C#"),
                (5, 1, "1. 项目 C#"),
                (6, 1, "")
            ]
        );
        let has_style = |heading: &Heading, text: &str, style| {
            heading
                .title_spans
                .iter()
                .any(|s| s.style == style && &heading.title[s.bytes.clone()] == text)
        };
        assert!(has_style(&outline[0], "中文", Style::Bold));
        assert!(has_style(&outline[0], "C#", Style::Code));
        assert!(has_style(&outline[0], "指南", Style::Link));
        assert!(has_style(&outline[0], "指南", Style::Italic));
        assert!(has_style(&outline[1], "说明", Style::Highlight));
        assert_eq!(outline[0].outline_key(), "**中文** · `C#` · [*指南*][ref]");
    }

    #[test]
    fn outline_uses_the_heading_inside_markdown_containers() {
        let snapshot = Buffer::new(Rope::from_str(
            "> Quoted\n> ===\n\n> ## Subheading\n\n- ### Listed\n",
        ))
        .snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let outline = collect_outline(&tree, &snapshot);
        assert_eq!(
            outline
                .iter()
                .map(|h| (h.line, h.title.as_str(), h.level))
                .collect::<Vec<_>>(),
            [(0, "Quoted", 1), (3, "Subheading", 2), (5, "Listed", 3)]
        );
    }

    #[test]
    fn unfinished_fences_do_not_paint_the_rest_of_the_document_as_code() {
        let snapshot = Snapshot {
            rope: Rope::from_str("```rust\nlet a = 1;\n# Following\n"),
            revision: 0,
        };
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let rows = render_rows(
            &tree,
            &snapshot,
            &Viewport::new(0..3, 0),
            &mut Highlighter::new(),
        );
        assert!(rows.iter().all(|r| !r.code));
        assert_eq!(rows[0].block.fence, Some(FenceRole::Open));
        let edit = newline_edit("```rust", 7, &rows[0].block, "\n");
        assert_eq!(edit.text, "\n\n```");
    }

    #[test]
    fn quote_context_requires_spaced_markers() {
        for (source, expected) in [
            (">", vec![0]),
            (">text\ncontinued", vec![0, 0]),
            ("> text\ncontinued", vec![1, 1]),
            ("> text\n>no space", vec![1, 0]),
            ("> > nested", vec![2]),
            (
                "> outer\n>> nested\n>>> third\n>>>> fourth",
                vec![1, 2, 3, 4],
            ),
            ("> >nested", vec![1]),
        ] {
            let snapshot = Buffer::new(Rope::from_str(source)).snapshot();
            for (row, depth) in expected.into_iter().enumerate() {
                let context = local_block_context(&snapshot, row);
                assert_eq!(context.quote_depth, depth, "{source:?}, row={row}");
                let line = line_window(&snapshot, row, 0);
                let projection = Projection::for_editor(&line, false, &context, false);
                assert_eq!(projection.quote_depth, depth);
            }
        }
    }

    #[test]
    fn quote_and_alert_context_covers_nested_lists_but_stops_at_block_end() {
        let snapshot = Snapshot {
            rope: Rope::from_str(
                "> [!note]\n> first\n> - one\n>   2. two\n> \n> last\n\noutside\n\n```rust\nfn main() {}\n```\nafter\n",
            ),
            revision: 0,
        };
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let rows = render_rows(
            &tree,
            &snapshot,
            &Viewport::new(0..13, 0),
            &mut Highlighter::new(),
        );
        for row in &rows[..6] {
            assert_eq!(row.block.quote_depth, 1);
            assert_eq!(row.block.alert, Some(AlertKind::Note));
        }
        assert_eq!(rows[7].block.quote_depth, 0);
        assert_eq!(rows[7].block.alert, None);
        assert!(rows[9..12].iter().all(|r| r.code));
        assert_eq!(rows[11].block.fence, Some(FenceRole::Close));
        assert!(!rows[12].code);
        assert_eq!(newline_edit("```", 3, &rows[11].block, "\n").text, "\n");
    }

    #[test]
    fn code_highlighting_and_inline_rendering() {
        let buffer = Buffer::new(Rope::from_str(
            "```rust\nfn main() { let n: i32 = 42; }\n```\n",
        ));
        let tree = parse(&mut markdown_parser(), &buffer.snapshot(), None);
        let rows = render_rows(
            &tree,
            &buffer.snapshot(),
            &Viewport::new(0..3, 0),
            &mut Highlighter::new(),
        );
        assert!(rows[1].code);
        assert!(rows[1].spans.iter().any(|s| s.style == Style::Keyword));
        for style in [Style::Function, Style::Type, Style::Number] {
            assert!(rows[1].spans.iter().any(|s| s.style == style), "{style:?}");
        }
        let line = inline_preview("## Hello **world** and `code`");
        assert_eq!(line.text, "Hello world and code");
        assert!(line.spans.iter().any(|s| s.style == Style::Bold));
    }

    #[test]
    fn new_code_languages_highlight_effective_token_styles() {
        type HighlightCase<'a> = (&'a str, &'a str, &'a [(&'a str, Style)]);
        let cases: &[HighlightCase<'_>] = &[
            (
                "c",
                "#include <stdio.h>\n// comment\nint main(void) { printf(\"你好\"); return 42; }\n",
                &[
                    ("#include", Style::Keyword),
                    ("<stdio.h>", Style::String),
                    ("comment", Style::Comment),
                    ("int", Style::Type),
                    ("main", Style::Function),
                    ("printf", Style::Function),
                    ("你好", Style::String),
                    ("return", Style::Keyword),
                    ("42", Style::Number),
                    (";", Style::Punctuation),
                ],
            ),
            (
                "cpp",
                "// comment\ntemplate <typename T> class Box { public: T value; };\nint main() { auto text = R\"(raw)\"; return 42; }\n",
                &[
                    ("template", Style::Keyword),
                    ("class", Style::Keyword),
                    ("Box", Style::Type),
                    ("int", Style::Type),
                    ("main", Style::Function),
                    ("auto", Style::Type),
                    ("R\"(raw)\"", Style::String),
                    ("return", Style::Keyword),
                    ("42", Style::Number),
                    ("comment", Style::Comment),
                ],
            ),
            (
                "protobuf",
                "syntax = \"proto3\";\n// comment\nmessage Request { string name = 1; repeated int32 ids = 2; }\nservice Greeter { rpc Say (Request) returns (Request); }\n",
                &[
                    ("syntax", Style::Keyword),
                    ("\"proto3\"", Style::String),
                    ("message", Style::Keyword),
                    ("Request", Style::Type),
                    ("string", Style::Type),
                    ("name", Style::Property),
                    ("1", Style::Number),
                    ("repeated", Style::Keyword),
                    ("Say", Style::Function),
                    ("returns", Style::Keyword),
                    ("comment", Style::Comment),
                ],
            ),
            (
                "bash",
                "# comment\nvalue=\"你好\"\nif [ -n \"$value\" ]; then\n  echo \"$value\"\nfi\n",
                &[
                    ("comment", Style::Comment),
                    ("value", Style::Property),
                    ("你好", Style::String),
                    ("if", Style::Keyword),
                    ("then", Style::Keyword),
                    ("echo", Style::Function),
                    ("fi", Style::Keyword),
                ],
            ),
        ];
        for &(language, source, expected) in cases {
            let buffer = Buffer::new(Rope::from_str(&format!("```{language}\n{source}```\n")));
            let snapshot = buffer.snapshot();
            let tree = parse(&mut markdown_parser(), &snapshot, None);
            let mut highlighter = Highlighter::new();
            let rows = render_rows(
                &tree,
                &snapshot,
                &Viewport::new(1..source.lines().count() + 1, 0),
                &mut highlighter,
            );
            assert!(rows.iter().all(|row| row.code));
            for &(token, style) in expected {
                let (row, byte) = rows
                    .iter()
                    .find_map(|row| row.text.find(token).map(|byte| (row, byte)))
                    .unwrap();
                let effective = row
                    .spans
                    .iter()
                    .rev()
                    .find(|span| span.bytes.contains(&byte))
                    .map(|span| span.style);
                assert_eq!(effective, Some(style), "{language}: {token}");
            }
            // Scrolling uses the same cached absolute spans, clipped to rows.
            let scrolled = render_rows(&tree, &snapshot, &Viewport::new(2..3, 0), &mut highlighter);
            assert_eq!(scrolled[0].text, rows[1].text);
            assert_eq!(
                scrolled[0]
                    .spans
                    .iter()
                    .map(|s| (&s.bytes, s.style))
                    .collect::<Vec<_>>(),
                rows[1]
                    .spans
                    .iter()
                    .map(|s| (&s.bytes, s.style))
                    .collect::<Vec<_>>(),
            );
        }
    }

    #[test]
    fn code_language_aliases_and_resource_fallback() {
        for (canonical, aliases) in [
            ("c", &["c", "C"][..]),
            ("cpp", &["cpp", "c++", "cc", "cxx", "C++"][..]),
            ("protobuf", &["proto", "protobuf", "PROTOBUF"][..]),
            ("bash", &["bash", "sh", "shell", "BASH"][..]),
        ] {
            for alias in aliases {
                assert_eq!(
                    code_language(&format!("{alias} extra-info")),
                    Some(canonical)
                );
            }
        }
        assert_eq!(code_language(""), None);
        assert_eq!(code_language("unsupported"), None);
        for (language, source) in [
            ("unsupported", "int main() { return 42; }\n".to_owned()),
            ("cpp", format!("// {}\n", "x".repeat(MAX_INJECTION_BYTES))),
        ] {
            let snapshot =
                Buffer::new(Rope::from_str(&format!("```{language}\n{source}```\n"))).snapshot();
            let tree = parse(&mut markdown_parser(), &snapshot, None);
            let rows = render_rows(
                &tree,
                &snapshot,
                &Viewport::new(1..2, 0),
                &mut Highlighter::new(),
            );
            assert!(rows[0].code);
            assert!(rows[0].spans.is_empty());
        }
    }

    #[test]
    fn repeated_unicode_edits_match_fresh_outline_and_tree() {
        let mut buffer = Buffer::new(Rope::from_str(
            "# Start\r\n\n- item\n\n```js\nconst n = 1;\n```\n\nEnd\n===\n",
        ));
        let mut parser = markdown_parser();
        let mut tree = parse(&mut parser, &buffer.snapshot(), None);
        let mut seed = 47_u64;
        for index in 0..80 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let start = seed as usize % (buffer.rope().len_chars() + 1);
            let end = (start + index % 3).min(buffer.rope().len_chars());
            let text = ["🦀", "\n", "# ", "```", "", "中\u{2028}"][index % 6];
            let edit = buffer.replace(start..end, text);
            tree.edit(&edit);
            tree = parse(&mut parser, &buffer.snapshot(), Some(&tree));
            let fresh = parse(&mut markdown_parser(), &buffer.snapshot(), None);
            assert_eq!(
                tree.root_node().to_sexp(),
                fresh.root_node().to_sexp(),
                "edit {index}"
            );
            let headings = |tree: &Tree| {
                collect_outline(tree, &buffer.snapshot())
                    .into_iter()
                    .map(|h| (h.line, h.level, h.title))
                    .collect::<Vec<_>>()
            };
            assert_eq!(headings(&tree), headings(&fresh));
        }
    }

    #[test]
    fn coalesced_worker_publishes_latest_revision() {
        let worker = LanguageWorker::new();
        let mut buffer = Buffer::new(Rope::from_str("# Heading\n"));
        let viewport = Viewport::new(0..1, 0);
        worker.request(buffer.snapshot(), viewport.clone(), None, true);
        for _ in 0..300 {
            let edit = buffer.replace(2..2, "中");
            worker.request(buffer.snapshot(), viewport.clone(), Some(edit), false);
        }
        let started = Instant::now();
        loop {
            if let Some(result) = worker.take_result()
                && result.revision == 300
            {
                assert!(!result.provisional);
                assert_eq!(result.outline.len(), 1);
                assert_eq!(
                    result.outline[0].title,
                    format!("{}Heading", "中".repeat(300))
                );
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn long_line_window_is_bounded_and_unicode_safe() {
        let snapshot = Snapshot {
            rope: Rope::from_str(&"🦀".repeat(100_000)),
            revision: 0,
        };
        let text = line_window(&snapshot, 0, 99_000);
        assert_eq!(text.chars().count(), 1_000);
        assert_eq!(line_window(&snapshot, 0, 0).chars().count(), ROW_CHARS);
        assert!(line_window(&snapshot, 1, 0).is_empty());
    }
}
