//! Virtualized GPUI editor. Text storage and language work live in lower crates.
#[cfg(test)]
mod basic_shortcut_tests;
mod block_spacing;
mod code_block;
mod comments;
mod cursor;
mod display_math;
mod drawing;
mod editing;
pub mod embedded;
mod empty_document_hint;
mod external;
mod folding;
mod formatting;
mod front_matter;
mod highlight;
mod history;
mod image_actions;
mod image_paste;
mod images;
mod inline_preview;
mod input;
#[cfg(test)]
mod input_tests;
mod insertion;
mod interaction;
mod list;
#[cfg(test)]
mod list_tests;
pub mod markdown_layout;
mod markdown_link;
pub mod markdown_paint;
mod math_expression;
mod math_prediction;
mod media;
mod media_prefetch;
mod media_tasks;
mod mermaid;
mod mermaid_inspector;
mod multi_cursor;
mod navigation;
mod outline_tree;
mod panes;
#[cfg(any(test, feature = "benchmarks"))]
pub mod performance;
mod recovery;
mod review_edit;
mod scrollbar;
mod search;
mod search_layout;
mod section_numbers;
mod selection;
#[cfg(test)]
mod setext;
mod shortcuts;
mod source_gutter;
mod split;
mod surface;
mod table;
mod toc;
mod toolbar;
#[cfg(test)]
mod typography_tests;
mod vim;
mod vim_block;
mod vim_commands;
mod vim_edit;
mod vim_yank;
mod writing;

pub use formatting::Paragraph;
pub use history::NavigationPoint;
pub use image_hosting::ImageAction;
pub use insertion::Block;
pub use interaction::Command;
pub use note_comments::CommentSnapshot;
pub use outline_tree::{OutlineFolds, OutlineTree};
pub use panes::{MarkdownLabel, OutlineHost};
pub use recovery::{MAX_RECOVERY_BYTES, RecoverySnapshot, ScrollPosition};
pub use review_edit::{AppliedReplacement, ReviewEdit};
pub use search_layout::SearchMatchOption;
pub use shortcuts::init_shortcuts;
pub use text_input::TextInput;
pub use writing::WritingMode;

use editor_layout::HeightIndex;
use gpui::*;
use language::{Analysis, Heading, LanguageWorker, Viewport};
use navigation::CaretReveal;
use std::{ops::Range, path::PathBuf, sync::Arc, time::Duration};
use text::{Buffer, Rope};

#[cfg(test)]
const LINE_HEIGHT: f32 = settings::DEFAULT_LINE_HEIGHT as f32;
pub(crate) const GUTTER: f32 = 72.;

/// A file tree drag remains distinct from an OS file drop so only internal
/// drags can trigger the tree's move command.
pub struct DraggedEntry(pub PathBuf);

/// A Markdown surface consumes the drop in GPUI, even when it isn't an image.
/// Route those paths to the workspace, including from embedded editors.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = editor, no_json)]
pub struct OpenDroppedFiles(pub ExternalPaths);

pub enum EditorEvent {
    Images(ImageAction),
    ImageTransferNotice(i18n::Message),
    ImageTransferFailed(i18n::Message),
    OpenFiles(Vec<PathBuf>),
    OpenMarkdownLink {
        path: PathBuf,
        heading: Option<String>,
    },
    FileLoaded,
    NewFile,
    CloseFile,
    CycleTab(isize),
    Navigation(NavigationPoint),
    ExternalChange,
    ReviewHistoryChanged,
    SubmitReview(note_comments::Uuid),
    FinishReviewRound {
        session: note_comments::Uuid,
        round: note_comments::Uuid,
    },
    ReviewCompleted(note_comments::Uuid, text::Snapshot),
    ReviewDiff {
        session: note_comments::Uuid,
        change: Option<note_comments::Uuid>,
    },
    CommentPosted(FocusHandle),
    ShowComments {
        focus_draft: bool,
    },
    Saved(text::Snapshot),
}

impl EventEmitter<EditorEvent> for Editor {}

pub struct Editor {
    embedded: Option<embedded::Embedded>,
    #[cfg(any(test, feature = "benchmarks"))]
    performance: Option<performance::Frame>,
    typography: settings::Typography,
    document_zoom_percent: u16,
    tab_width: usize,
    source_gutter: Pixels,
    markdown_content_width_limit: Option<u16>,
    pub(crate) buffer: split::ViewBuffer,
    pub(crate) focus: FocusHandle,
    pub(crate) anchor: usize,
    pub(crate) cursor: usize,
    navigation: history::Navigation,
    multi_cursor: multi_cursor::MultiCursor,
    pending_lines: Option<multi_cursor::lines::Pending>,
    vim: vim::Vim,
    vim_session: vim_edit::Session,
    vim_yank: Option<vim_yank::Highlight>,
    vim_pending_input_subscription: Option<Subscription>,
    vim_pending_text: Option<String>,
    cursor_manager: cursor::CursorManager,
    cursor_targets: cursor::Targets,
    pub(crate) marked: Option<Range<usize>>,
    pub(crate) source_mode: bool,
    writing: writing::WritingState,
    pub(crate) top: usize,
    pub(crate) column: usize,
    // Negative only in the typewriter margin above the first line.
    top_offset: f32,
    // None when the user controls the viewport independently of the caret.
    caret_reveal: Option<CaretReveal>,
    scroll_heights: HeightIndex,
    layout_width: Option<Pixels>,
    panes: panes::PaneLayout,
    table_views: std::collections::BTreeMap<usize, table::TableView>,
    table_scroll: table::Scroll,
    table_widths: table::WidthCache,
    table_resize: table::Resize,
    table_picker: Option<table::Picker>,
    pending_scroll: Option<ScrollPosition>,
    pub(crate) visible_rows: usize,
    selection_drag: Option<selection::SelectionDrag>,
    pending_select_all: Option<selection::PendingSelectAll>,
    scrollbar_drag: Option<surface::ScrollbarDrag>,
    scrollbar_visibility: scrollbar::Visibility,
    context_menu: Option<interaction::ContextMenu>,
    code_language: Option<code_block::LanguagePicker>,
    toolbar_visible: bool,
    toolbar_bounds: Option<Bounds<Pixels>>,
    toolbar: toolbar::Toolbar,
    dismissed_math_prediction: Option<(u64, usize)>,
    table_interaction: interaction::TableInteraction,
    pending_fence: Option<usize>,
    fence_history: std::collections::VecDeque<(u64, usize)>,
    fence_completion: Option<usize>,
    autoclose: (u64, Vec<(usize, char)>),
    /// An empty bold insertion (`**|**`) is a draft, not a focused thematic break.
    empty_bold: Option<(u64, usize)>,
    pub(crate) painted: Vec<surface::PaintedRow>,
    input_layout: Option<surface::InputLayout>,
    pub(crate) bounds: Option<Bounds<Pixels>>,
    pub(crate) analysis: Option<Analysis>,
    edit_contexts: std::cell::RefCell<Option<editing::EditContextWindow>>,
    pub(crate) outline: Arc<Vec<Heading>>,
    outline_revision: Option<u64>,
    section_numbers: Option<section_numbers::SectionNumbers>,
    folded_sections: Vec<Range<usize>>,
    // Plain text uses the source surface without starting Markdown workers.
    worker: Option<LanguageWorker>,
    mermaid: ::media::MermaidCache,
    formulae: ::media::FormulaCache,
    preview_edit: Option<media::PreviewEdit>,
    properties: front_matter::Cache,
    property_draft: Option<front_matter::Draft>,
    retired_images: ::media::RetiredImages,
    images: ::media::ImageCache,
    drawings: drawing::DrawingCache,
    media_prefetch: media_prefetch::ScrollDirection,
    media_tasks: ::media::PreviewScheduler,
    image_paste: Option<Arc<()>>,
    transfers: image_actions::Transfers,
    mermaid_inspector: Option<mermaid_inspector::Inspection>,
    mermaid_detail_running: bool,
    requested: Option<(u64, Viewport)>,
    requested_fence_mask: Option<text::InputEdit>,
    path: Option<PathBuf>,
    untitled_name: String,
    saved_revision: u64,
    loading: bool,
    waiting_for_first_analysis: bool,
    saving: bool,
    recovery_selection: Option<(usize, usize)>,
    recovery_scroll: Option<ScrollPosition>,
    external: external::ExternalState,
    comments: comments::Comments,
    status: String,
    search: search::Search,
}

impl Editor {
    // An estimate for unmeasured scroll rows, not a bound on shaped text.
    fn line_height(&self) -> f32 {
        self.typography
            .minimum_row_height(self.source_mode, 0)
            .max(self.typography.font_size(self.source_mode, 0) * 1.2)
    }

    fn resolved_typography(&self, cx: &App) -> settings::Typography {
        let mut typography = settings::get(cx).resolved_typography(&theme::theme(cx));
        // Sticky notes inherit the canvas scale instead of a document zoom.
        let zoom = self
            .embedded
            .as_ref()
            .map_or(f64::from(self.document_zoom_percent) / 100., |embedded| {
                embedded.typography_scale(typography.buffer_font_size)
            });
        if zoom == 1. {
            return typography;
        }
        let scale = |value: u8| {
            if value == 0 {
                0
            } else {
                ((f64::from(value) * zoom).round().clamp(1., 255.)) as u8
            }
        };
        typography.buffer_font_size = scale(typography.buffer_font_size);
        typography.code_font_size = scale(typography.code_font_size);
        let style = &mut typography.document;
        style.line_height = scale(style.line_height);
        style.code_line_height = scale(style.code_line_height);
        style.heading_line_height = style.heading_line_height.map(scale);
        style.list_line_height = style.list_line_height.map(scale);
        style.quote_line_height = style.quote_line_height.map(scale);
        style.table_line_height = style.table_line_height.map(scale);
        style.quote_padding = scale(style.quote_padding);
        style.quote_border_width = scale(style.quote_border_width);
        style.code_padding = scale(style.code_padding);
        style.code_vertical_padding = scale(style.code_vertical_padding);
        style.scale_block_margins(scale);
        typography
    }

    fn sync_typography(&mut self, cx: &App) {
        let next = self.resolved_typography(cx);
        self.sync_media_fonts(&next);
        let tab_width = usize::from(settings::get(cx).tab_size);
        if self.typography == next && self.tab_width == tab_width {
            return;
        }
        let old_height = self.line_height();
        self.typography = next;
        self.tab_width = tab_width;
        // Keep the same source/chunk anchor and fractional offset. Font changes
        // are layout changes, not edits or requests to jump to an offscreen caret.
        self.top_offset *= self.line_height() / old_height;
        self.painted.clear();
        self.layout_width = None;
        self.scroll_heights
            .set_unit_height(self.line_height() as f64);
        self.scroll_heights.reset(self.buffer.rope().len_lines());
        self.sync_section_heights();
        self.scrollbar_drag = None;
        self.selection_drag = None;
        self.cancel_table_pointer();
        self.context_menu = None;
        self.pending_scroll = None;
    }

    fn sync_media_fonts(&mut self, typography: &settings::Typography) {
        self.mermaid
            .set_font_family(typography.mermaid_family(), &mut self.retired_images);
        self.images
            .set_svg_font(typography.svg_family(), &mut self.retired_images);
    }

    pub fn new(path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        Self::with_contents(path, "", cx)
    }

    pub fn empty(cx: &mut Context<Self>) -> Self {
        Self::with_contents(None, "", cx)
    }

    pub fn plain_text(path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        Self::create(path, "", false, cx)
    }

    fn with_contents(path: Option<PathBuf>, text: &str, cx: &mut Context<Self>) -> Self {
        Self::create(path, text, true, cx)
    }

    fn create(path: Option<PathBuf>, text: &str, markdown: bool, cx: &mut Context<Self>) -> Self {
        vim::init_insert_exit(cx);
        init_shortcuts(cx);
        let buffer = Buffer::new(Rope::from_str(text));
        let cursor_targets = cursor::Targets::default();
        let preferences = settings::get(cx);
        let source_mode = !markdown || preferences.source_mode;
        let typography = preferences.resolved_typography(&theme::theme(cx));
        let mut vim = vim::Vim::default();
        if preferences.vim_mode {
            vim.set_mode(Some(vim::Mode::Normal));
        }
        let mut editor = Self {
            embedded: None,
            #[cfg(any(test, feature = "benchmarks"))]
            performance: None,
            typography,
            document_zoom_percent: 100,
            tab_width: usize::from(preferences.tab_size),
            source_gutter: px(GUTTER),
            markdown_content_width_limit: preferences.markdown_content_width,
            buffer: buffer.into(),
            focus: cx.focus_handle(),
            anchor: 0,
            cursor: 0,
            navigation: Default::default(),
            multi_cursor: multi_cursor::MultiCursor::default(),
            pending_lines: None,
            vim,
            vim_session: vim_edit::Session::default(),
            vim_yank: None,
            vim_pending_input_subscription: None,
            vim_pending_text: None,
            cursor_manager: cursor::CursorManager::default(),
            cursor_targets: cursor_targets.clone(),
            marked: None,
            source_mode,
            writing: Default::default(),
            top: 0,
            column: 0,
            top_offset: 0.,
            caret_reveal: Some(CaretReveal::Navigate),
            scroll_heights: HeightIndex::default(),
            layout_width: None,
            panes: panes::PaneLayout::default(),
            table_views: Default::default(),
            table_scroll: Default::default(),
            table_widths: Default::default(),
            table_resize: Default::default(),
            table_picker: None,
            pending_scroll: None,
            visible_rows: 40,
            selection_drag: None,
            pending_select_all: None,
            scrollbar_drag: None,
            scrollbar_visibility: scrollbar::Visibility::default(),
            context_menu: None,
            code_language: None,
            toolbar_visible: false,
            toolbar_bounds: None,
            toolbar: toolbar::Toolbar::new(cx),
            dismissed_math_prediction: None,
            table_interaction: Default::default(),
            pending_fence: None,
            fence_history: Default::default(),
            fence_completion: None,
            autoclose: (0, Vec::new()),
            empty_bold: None,
            painted: Vec::new(),
            input_layout: None,
            bounds: None,
            analysis: None,
            edit_contexts: Default::default(),
            outline: Arc::new(Vec::new()),
            outline_revision: None,
            section_numbers: None,
            folded_sections: Vec::new(),
            worker: markdown.then(LanguageWorker::new),
            mermaid: ::media::MermaidCache::default(),
            formulae: ::media::FormulaCache::default(),
            preview_edit: None,
            properties: Default::default(),
            property_draft: None,
            retired_images: ::media::RetiredImages::default(),
            images: ::media::ImageCache::default(),
            drawings: Default::default(),
            media_prefetch: Default::default(),
            media_tasks: Default::default(),
            image_paste: None,
            transfers: Default::default(),
            mermaid_inspector: None,
            mermaid_detail_running: false,
            requested: None,
            requested_fence_mask: None,
            path: None,
            untitled_name: "Untitled.md".into(),
            saved_revision: 0,
            loading: false,
            waiting_for_first_analysis: false,
            saving: false,
            recovery_selection: None,
            recovery_scroll: None,
            external: Default::default(),
            comments: Default::default(),
            status: i18n::t!("status.ready").into(),
            search: search::Search::new(cursor_targets, cx),
        };
        editor
            .scroll_heights
            .reset(editor.buffer.rope().len_lines());
        editor
            .scroll_heights
            .set_unit_height(editor.line_height() as f64);
        if editor.is_markdown() {
            editor.start_markdown_tasks(cx);
        }
        if let Some(path) = path {
            editor.load(path, cx);
        }
        editor
    }

    fn start_markdown_tasks(&mut self, cx: &mut Context<Self>) {
        cx.on_release(|editor, cx| {
            editor.discard_mermaid_inspector();
            editor.painted.clear();
            editor.mermaid.clear(&mut editor.retired_images);
            editor.preview_edit = None;
            editor.formulae.clear(&mut editor.retired_images);
            editor.images.clear(&mut editor.retired_images);
            editor.retired_images.collect(cx);
        })
        .detach();
        self.request_analysis(false);
        // Poll Markdown analysis and media without continuously repainting.
        cx.spawn(async move |entity, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                if entity
                    .update(cx, |editor, cx| {
                        editor.retired_images.collect(cx);
                        editor.poll_media(cx);
                        editor.poll_select_all(cx);
                        editor.poll_analysis(cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn is_dirty(&self) -> bool {
        self.pending_lines.is_some()
            || self.buffer.snapshot().revision != self.saved_revision
            || self.external.missing
            || self.has_untitled_comments()
    }

    /// The current document path, absent for an untitled document.
    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    pub fn display_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.untitled_name.to_owned())
    }

    /// Assign a stable name to a new unsaved document without creating a path.
    pub fn set_untitled_name(&mut self, name: String) {
        self.untitled_name = name;
    }

    pub fn is_markdown(&self) -> bool {
        self.worker.is_some()
    }

    /// An immutable copy of the current document, including unsaved edits.
    /// Do not expose the empty placeholder while the file is still opening.
    pub fn markdown_snapshot(&self) -> Option<text::Snapshot> {
        self.is_markdown()
            .then(|| self.history_snapshot())
            .flatten()
    }

    /// Standalone plain text and Markdown share the same versioned buffer.
    pub fn history_snapshot(&self) -> Option<text::Snapshot> {
        (!self.loading && self.pending_lines.is_none() && self.embedded.is_none())
            .then(|| self.buffer.snapshot())
    }

    pub fn is_source_mode(&self) -> bool {
        self.source_mode
    }

    /// End transient interactions when the containing workspace switches tabs.
    pub fn dismiss_popups(&mut self, cx: &mut Context<Self>) {
        self.table_picker = None;
        self.property_draft = None;
        self.discard_mermaid_inspector();
        self.dismiss_comment_navigation();
        self.context_menu = None;
        self.cancel_table_pointer();
        self.selection_drag = None;
        self.scrollbar_drag = None;
        self.table_scroll = Default::default();
        self.scrollbar_visibility.hovered = false;
        cx.notify();
    }

    fn visible_source_lines(&self) -> Range<usize> {
        let snapshot = self.buffer.snapshot();
        let len = snapshot.rope.len_lines();
        let mut end = (self.top + self.visible_rows).min(len);
        if !self.source_mode {
            let mut row = self.top;
            while row < end {
                if let Some(hidden) = self.hidden_section(row) {
                    // Layout skips a folded body without spending a display row.
                    let next = hidden.end.min(len);
                    end = end.saturating_add(next - row).min(len);
                    row = next;
                    continue;
                }
                let preview_end = self
                    .collapsed_properties_at(&snapshot, row)
                    .map(|p| p.lines.end)
                    .or_else(|| {
                        self.mermaid_at(row)
                            .filter(|diagram| {
                                self.preview_edit_mode_at(diagram.lines.start).is_none()
                            })
                            .map(|diagram| diagram.lines.end)
                    })
                    .or_else(|| {
                        // Coverage is an upper bound, not a paint decision. During an
                        // edit rebase, the caret can still refer to the previous rope.
                        self.indexed_formula_at(&snapshot, row)
                            .filter(|_| self.editing_formula_at(row).is_none())
                            .map(|formula| formula.lines.end)
                    });
                if let Some(preview_end) = preview_end {
                    // One painted preview replaces many source rows. Keep
                    // analysis coverage for the text below it as well.
                    end = (end + preview_end - row - 1).min(len);
                    row = preview_end;
                } else {
                    row += 1;
                }
            }
        }
        self.top..end
    }

    fn viewport(&self) -> Viewport {
        self.source_viewport(self.visible_source_lines())
    }

    fn source_viewport(&self, lines: Range<usize>) -> Viewport {
        if self.source_mode || self.folded_sections.is_empty() {
            Viewport::new(lines, self.column)
        } else {
            Viewport::with_folds(lines, self.column, &self.folded_sections)
        }
    }

    fn analysis_viewport(&self) -> Viewport {
        let lines = self.visible_source_lines();
        let page = self.visible_rows.max(1);
        // Page-aligned overscan retains rows above the screen and prefetches
        // below it. Small scrolls neither evict their highlights nor enqueue a
        // different request on every frame.
        self.source_viewport(
            (lines.start / page * page).saturating_sub(page)
                ..(lines.end.div_ceil(page) * page + page).min(self.buffer.rope().len_lines()),
        )
    }

    /// Only query display data for the snapshot being edited or painted.
    /// Missing-row parsing and pending-fence handling belong to the caller.
    fn display_analysis(&self, snapshot: &text::Snapshot) -> Option<&Analysis> {
        self.analysis
            .as_ref()
            .filter(|analysis| analysis.display_revision == snapshot.revision)
    }

    fn fence_input_context(&self, snapshot: &text::Snapshot, row: usize) -> language::BlockContext {
        if self.input_formula_at(snapshot, row).is_some() {
            return language::BlockContext::default();
        }
        let Some(worker) = &self.worker else {
            return language::BlockContext::default();
        };
        if let Some(block) = worker.indexed_fence_input_context(snapshot, row) {
            return block;
        }
        let syntax = self.syntax_snapshot(snapshot);
        self.display_analysis(snapshot).map_or_else(
            || language::local_block_context(&syntax, row),
            |analysis| analysis.fence_input_context(&syntax, row),
        )
    }

    fn analysis_covers_viewport(&self, analysis: &Analysis) -> bool {
        let viewport = self.viewport();
        analysis.display_revision == self.buffer.snapshot().revision
            && analysis.viewport.covers(&viewport)
    }

    fn accept_display_analysis(&mut self, mut result: Analysis) -> bool {
        if result.revision != self.buffer.snapshot().revision
            || !self.analysis_covers_viewport(&result)
        {
            return false;
        }
        if result.provisional
            && let Some(previous) = &self.analysis
        {
            // A wider preview is not an upgrade over authoritative rows
            // that still cover the screen, especially inside long fences.
            if !previous.provisional && self.analysis_covers_viewport(previous) {
                return false;
            }
            result.preserve_context_from(previous);
        }
        let row = self.buffer.rope().char_to_line(self.cursor);
        let hidden = result.row(row).is_some_and(|rich| {
            crate::code_block::hidden_fence(&rich.block)
                || self.hides_block_separator(row, &rich.block)
        });
        self.analysis = Some(result);
        if !self.has_multi_cursor()
            && !self.source_mode
            && self.selection().is_empty()
            && hidden
            && !self.in_media_preview(self.cursor)
        {
            self.cursor = self.rendered_caret(self.cursor);
            self.anchor = self.cursor;
        }
        true
    }

    fn reset_language_worker(&mut self) {
        self.pending_select_all = None;
        self.requested = None;
        self.requested_fence_mask = None;
        self.preview_edit = None;
        self.formulae.clear(&mut self.retired_images);
        if self.is_markdown() {
            self.worker = Some(LanguageWorker::new());
        }
    }

    fn switch_fence_draft(&mut self, draft: Option<usize>) {
        if self.pending_fence != draft {
            // Mode switches do not advance the buffer revision. Results from
            // the other mode were parsed with a different opening marker.
            self.pending_fence = draft;
            self.analysis = None;
            self.edit_contexts.get_mut().take();
            self.reset_language_worker();
            self.request_analysis(true);
        }
    }

    fn request_analysis(&mut self, reset: bool) {
        self.request_analysis_edits(&[], reset);
    }

    fn request_analysis_edits(&mut self, edits: &[text::InputEdit], reset: bool) {
        let Some(worker) = &self.worker else { return };
        let mut snapshot = self.buffer.snapshot();
        let viewport = self.analysis_viewport();
        if reset
            || !edits.is_empty()
            || self.requested.as_ref() != Some(&(snapshot.revision, viewport.clone()))
        {
            self.requested = Some((snapshot.revision, viewport.clone()));
            let mask = self.mask_pending_fence(&mut snapshot);
            // Incremental parsing must see the marker change too, even when
            // the actual edit (e.g. Enter) starts after the opening marker.
            let previous = std::mem::replace(&mut self.requested_fence_mask, mask);
            let changed = previous != mask;
            let changes = previous
                .filter(|_| changed)
                .into_iter()
                .chain(edits.iter().copied())
                .chain(mask.filter(|_| changed));
            worker.request_edits(snapshot, viewport, changes, reset);
        }
    }

    pub(crate) fn poll_analysis(&mut self, cx: &mut Context<Self>) {
        if let Some(result) = self.worker.as_ref().and_then(LanguageWorker::take_result)
            && result.revision == self.buffer.snapshot().revision
        {
            let outline_changed = !Arc::ptr_eq(&self.outline, &result.outline);
            self.outline = result.outline.clone();
            self.outline_revision = Some(result.revision);
            if outline_changed {
                self.refresh_section_numbers(cx);
            }
            self.reconcile_section_folds();
            if self.accept_display_analysis(result) && self.waiting_for_first_analysis {
                self.waiting_for_first_analysis = false;
            }
            self.apply_pending_navigation(cx);
            cx.notify();
        }
        if let Some(preview) = self.worker.as_ref().and_then(LanguageWorker::take_preview)
            && self.accept_display_analysis(preview)
        {
            cx.notify();
        }
    }

    fn selection(&self) -> Range<usize> {
        let range = self.primary_block_range().unwrap_or_else(|| {
            self.primary_endpoints()
                .range(&self.vim, self.buffer.rope())
        });
        self.language_clip(range)
    }

    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let cursor = range.start + text.chars().count();
        self.replace_at(range, text, cursor, cx);
    }

    fn replace_at(
        &mut self,
        range: Range<usize>,
        text: &str,
        cursor: usize,
        cx: &mut Context<Self>,
    ) {
        self.replace_at_recording(range, text, cursor, vim_edit::InputKind::Edit, cx);
    }

    fn can_edit_document(&self) -> bool {
        !self.loading && !self.waiting_for_first_analysis && self.mermaid_inspector.is_none()
    }

    fn replace_at_recording(
        &mut self,
        range: Range<usize>,
        text: &str,
        cursor: usize,
        input_kind: vim_edit::InputKind,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit_document() {
            return;
        }
        let range = self.language_clip(range);
        let text = self.input_text(text);
        let text = text.as_ref();
        let cursor = if self.code_language.is_some() {
            cursor.clamp(range.start, range.start + text.chars().count())
        } else {
            cursor
        };
        if self.code_language.is_none()
            && self.selection().is_empty()
            && self.in_media_preview(self.cursor)
        {
            self.status = i18n::t!("status.preview").into();
            cx.notify();
            return;
        }
        self.clear_multi_cursor();
        self.context_menu = None;
        self.table_interaction.clear_hover();
        self.record_vim_input_as(input_kind, &range, text, cursor);
        // Native cut/paste and formatting also end a Vim visual selection.
        // The caller has already captured the inclusive range.
        if self.vim.is_visual() {
            self.vim.set_mode(Some(vim::Mode::Normal));
        }
        let before = self.buffer.snapshot();
        self.keep_literal_formula_open(&before, range.start, cx);
        if self.autoclose.0 != before.revision {
            self.autoclose.1.clear();
        }
        self.rebase_autoclose(&range, text.chars().count());
        let edit = self.buffer.replace_with_selection(
            range.clone(),
            text,
            Some((self.cursor, self.anchor)),
        );
        self.autoclose.0 = self.buffer.snapshot().revision;
        self.update_pending_fence(&before, &[edit]);
        self.cursor = cursor.min(self.buffer.rope().len_chars());
        self.anchor = self.cursor;
        self.marked = None;
        self.publish_edit(&before, edit, cx);
    }

    // Keep a newly typed opening as source until Enter. There is only one
    // draft field; a structural batch isn't a language-field edit.
    fn update_pending_fence(&mut self, before: &text::Snapshot, edits: &[text::InputEdit]) {
        self.fence_completion = None;
        let previous = self.pending_fence.take();
        if let [edit] = edits
            && !self.source_mode
            && edit.old_end_position.row == edit.start_position.row
            && edit.new_end_position.row == edit.start_position.row
        {
            let row = edit.start_position.row;
            let start = before.rope.line_to_char(row);
            if language::FenceMarker::parse(&language::line_window(&self.buffer.snapshot(), row, 0))
                .is_some()
                && self.input_formula_at(before, row).is_none()
                && (previous == Some(start)
                    || language::FenceMarker::parse(&language::line_window(before, row, 0))
                        .is_none()
                        && {
                            let block = self.fence_input_context(before, row);
                            !block.unverified && !block.in_fence
                        })
            {
                self.pending_fence = Some(start);
            }
        }
    }

    fn rebase_autoclose(&mut self, range: &Range<usize>, inserted: usize) {
        self.autoclose.1.retain_mut(|(position, _)| {
            if range.contains(position) {
                return false;
            }
            if *position >= range.end {
                *position = *position - range.len() + inserted;
            }
            true
        });
    }

    fn publish_edit(
        &mut self,
        before: &text::Snapshot,
        edit: text::InputEdit,
        cx: &mut Context<Self>,
    ) {
        self.publish_changes(before, edit, &[edit], cx);
    }

    fn publish_changes(
        &mut self,
        before: &text::Snapshot,
        merged: text::InputEdit,
        edits: &[text::InputEdit],
        cx: &mut Context<Self>,
    ) {
        self.clear_multi_cursor();
        self.rebase_anchors(before, &merged);
        self.rebase_navigation(edits.iter().map(text::EditSpan::from));
        self.rebase_comments(
            before.revision,
            edits.iter().map(text::EditSpan::from),
            None,
        );
        self.rebase_block_views(before, edits.iter().map(text::EditSpan::from));
        self.rebase_outline(before, edits);
        self.finish_document_edit(edits, cx);
    }

    // Use the individual edits, not the enclosing parser range: tables and
    // folds between disjoint replacements are still the same blocks.
    fn rebase_block_views(
        &mut self,
        before: &text::Snapshot,
        spans: impl Clone + Iterator<Item = text::EditSpan>,
    ) {
        self.rebase_section_folds(before, spans.clone());
        self.rebase_table_views(before, spans);
    }

    /// Rebase viewport and local display state from a matching snapshot pair.
    fn rebase_anchors(&mut self, before: &text::Snapshot, edit: &text::InputEdit) {
        let mut snapshot = self.buffer.snapshot();
        self.rebase_code_language(before, edit);
        self.mermaid.rebase(edit);
        self.rebase_preview_edit(before, &snapshot, edit);
        (self.top, self.column) =
            navigation::map_view_anchor(&before.rope, &snapshot.rope, edit, self.top, self.column);
        // Caret reveal can expose rows above the pre-edit viewport. Preserve
        // the same overscan as scrolling instead of dropping those contexts
        // on every keystroke (especially in long fences and large tables).
        self.mask_pending_fence(&mut snapshot);
        if self.analysis.is_some() {
            let viewport = self.analysis_viewport();
            let analysis = self.analysis.as_mut().unwrap();
            if analysis.display_revision == before.revision {
                analysis.rebase_edit(before, &snapshot, edit, viewport);
            } else {
                self.analysis = None;
            }
        }
        if let Some(worker) = &self.worker {
            worker.preserve_display_geometry(before, &snapshot, edit);
        }
    }

    /// No line or Markdown block boundaries moved. Update the cached text
    /// from the final rope; avoid rebuilding the same viewport for every edit.
    fn rebase_stable_text_batch(&mut self, before: &text::Snapshot, edits: &[text::InputEdit]) {
        let after = self.buffer.snapshot();
        self.formulae.begin_frame();
        for edit in edits {
            // Block sessions track rows, which stay fixed in a stable batch.
            if let Some(media::PreviewEdit::Inline(bytes)) = &mut self.preview_edit
                && !inline_preview::rebase_inline_bytes(bytes, edit)
            {
                self.preview_edit = None;
            }
            self.mermaid.rebase(edit);
        }
        // Batch edits are in descending source order. Restrict display
        // work to the cached viewport, even for document-wide edits.
        let row_index = |row| edits.partition_point(|edit| edit.start_position.row >= row);
        if let Some(edit) = edits.get(row_index(self.top + 1))
            && edit.start_position.row == self.top
        {
            // The viewport is scalar-indexed, whereas parser points use UTF-8.
            let base = before.rope.line_to_char(self.top);
            let start = before.rope.byte_to_char(edit.start_byte) - base;
            let end = before.rope.byte_to_char(edit.old_end_byte) - base;
            if self.column > start {
                self.column = if self.column >= end {
                    let new_end = after
                        .rope
                        .line(self.top)
                        .byte_to_char(edit.new_end_position.column);
                    new_end + self.column - end
                } else {
                    start
                };
            }
        }
        if let Some(analysis) = &mut self.analysis {
            if analysis.display_revision == before.revision {
                let rows = &analysis.viewport.lines;
                analysis
                    .refresh_plain_text(&after, &edits[row_index(rows.end)..row_index(rows.start)]);
            } else {
                self.analysis = None;
            }
        }
        if let Some(worker) = &self.worker {
            worker.advance_plain_text_geometry(before.revision, after.revision);
        }
    }

    fn compact_history(&mut self, cx: &mut Context<Self>) {
        if let Some(pack) = self.buffer.compact_history() {
            cx.background_executor()
                .spawn(async move { pack() })
                .detach();
        }
    }

    fn finish_document_edit(&mut self, edits: &[text::InputEdit], cx: &mut Context<Self>) {
        self.broadcast_edit(edits, edits.iter().map(text::EditSpan::from), cx);
        self.finish_local_edit(edits, cx);
    }

    fn invalidate_after_edit(&mut self, edits: &[text::InputEdit]) {
        self.pending_select_all = None;
        self.transfers.rebase(edits);
        // All editor-facing invalidations are for the final document. During
        // a batch only source anchors and cached syntax need intermediate edits.
        self.outline_revision = None;
        if let Some(row) = edits.iter().map(|edit| edit.start_position.row).min() {
            self.scroll_heights
                .invalidate_from(row, self.buffer.rope().len_lines());
        }
        self.sync_section_heights();
        self.invalidate_edited_rows(edits);
        self.pending_scroll = None;
        self.scrollbar_drag = None;
        self.table_scroll.invalidate();
        self.table_resize.cancel_pointer();
        self.table_interaction.clear_selection();
        self.publish_embedded();
        self.vim_yank = None;
        self.reconcile_preview_edit();
    }

    fn finish_local_edit(&mut self, edits: &[text::InputEdit], cx: &mut Context<Self>) {
        self.compact_history(cx);
        self.invalidate_after_edit(edits);
        let snapshot = self.buffer.snapshot();
        // Undoing confirmation restores an editable opening, not a hidden header.
        if !self.source_mode
            && self.pending_fence.is_none()
            && let [edit] = edits
            && edit.old_end_position.row > edit.new_end_position.row
            && edit.new_end_position.row == edit.start_position.row
        {
            let row = edit.start_position.row;
            let block = self.fence_input_context(&snapshot, row);
            if !block.closed_fence && block.fence == Some(language::FenceRole::Open) {
                self.pending_fence = Some(snapshot.rope.line_to_char(row));
                self.fence_completion = None;
            }
        }
        // The same Markdown can be a draft or a real block. Preserve that
        // distinction across undo/redo instead of guessing from later fences.
        if let Some(start) = self.pending_fence {
            self.fence_history.push_back((snapshot.revision, start));
            if self.fence_history.len() > text::HISTORY_LIMIT {
                self.fence_history.pop_front();
            }
        }
        if !self.has_multi_cursor()
            && !self.source_mode
            && self.selection().is_empty()
            && (self.in_image_preview(self.cursor)
                || self
                    .project_row(self.buffer.rope().char_to_line(self.cursor), 0)
                    .1
                    .rich
                    .block
                    .fence
                    .is_some())
        {
            self.cursor = self.rendered_caret(self.cursor);
            self.anchor = self.cursor;
        }
        self.request_analysis_edits(edits, false);
        self.reveal_cursor();
        cx.notify();
    }

    fn reveal_cursor(&mut self) {
        self.unfold_position(self.cursor);
        // Schedule vertical reveal against the next layout, never stale
        // pre-edit painted ranges (a newline changes every following byte).
        // Horizontal reveal also uses the next layout's measured column widths.
        self.caret_reveal = Some(CaretReveal::Navigate);
    }

    fn move_cursor(&mut self, position: usize, select: bool, cx: &mut Context<Self>) {
        let old = self.cursor;
        self.place_cursor(position, select, Some(CaretReveal::Navigate), cx);
        self.record_navigation(old, self.recovery_scroll(), false, cx);
    }

    fn place_cursor(
        &mut self,
        position: usize,
        select: bool,
        reveal: Option<CaretReveal>,
        cx: &mut Context<Self>,
    ) {
        self.clear_multi_cursor();
        self.pending_select_all = None;
        let old = self.cursor;
        self.cursor = self.cursor_destination(old, position, select);
        if !select {
            self.anchor = self.cursor;
        }
        self.marked = None;
        if select {
            self.reconcile_preview_edit();
        } else if self.preview_caret_moved(old, cx) {
            return;
        }
        if reveal.is_some() {
            self.unfold_position(self.cursor);
        }
        self.caret_reveal = reveal;
        self.request_analysis(false);
        cx.notify();
    }

    fn cursor_destination(&self, old: usize, position: usize, select: bool) -> usize {
        let rope = self.buffer.rope();
        let mut position = position.min(rope.len_chars());
        if let Some(range) = self.code_language_range() {
            let end = if self.vim.mode() == Some(vim::Mode::Normal) && !range.is_empty() {
                text::grapheme_boundary(rope, range.end, false)
            } else {
                range.end
            };
            return position.clamp(range.start, end);
        }
        if self.source_mode {
            return position;
        }
        position = self.skip_block_separators(position, position >= old);
        if let Some(range) = self.inline_preview_range(position) {
            // A mouse insertion hit on the leading edge stays on that edge.
            // Snapping it past the formula based on the previous head makes
            // identical drag events alternately select and deselect the image.
            if !select || self.vim.is_visual() || position == range.start || position <= old {
                return range.start;
            }
            return range.end;
        }
        if let Some(range) = self.block_preview_range(position) {
            if !select {
                return range.start;
            }
            position = if self.in_image_preview(position) {
                self.skip_image_previews(position, position >= old)
                    .unwrap_or(position)
            } else if position < old {
                range.start.saturating_sub(1)
            } else {
                range.end
            };
        }
        if !self.in_image_preview(position) {
            position = self.rendered_caret(position);
        }
        position
    }

    fn line_end(&self, row: usize) -> usize {
        let rope = self.buffer.rope();
        let start = rope.line_to_char(row);
        let line = rope.line(row);
        let mut len = line.len_chars();
        while len > 0 && matches!(line.char(len - 1), '\n' | '\r') {
            len -= 1;
        }
        start + len
    }

    /// A failed open leaves an untitled placeholder. Retrying it must never
    /// replace a draft the user has since started in that tab.
    pub fn retry_open(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        if self.path.is_none()
            && self.path_operation_ready()
            && !self.is_dirty()
            && !self.has_comment_draft(cx)
        {
            self.load(path.to_owned(), cx);
        }
    }

    fn load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.loading || self.is_dirty() || self.saving {
            self.status = i18n::t!("status.save_first").into();
            cx.notify();
            return;
        }
        self.clear_multi_cursor();
        self.loading = true;
        self.start_shared_load(cx);
        self.pending_select_all = None;
        self.waiting_for_first_analysis = false;
        self.painted.clear();
        self.vim_yank = None;
        self.image_paste = None;
        self.transfers = Default::default();
        self.status = i18n::t!("status.opening", path = i18n::display_path(&path));
        let io_path = path.clone();
        let task = cx
            .background_executor()
            .spawn(async move { Buffer::open(&io_path) });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            entity
                .update(cx, |editor, cx| {
                    editor.loading = false;
                    match result {
                        Ok(buffer) => {
                            editor.external.baseline = Some(buffer.rope().clone());
                            editor.buffer.update(|b| *b = buffer);
                            editor.edit_contexts.get_mut().take();
                            editor.reset_search_results();
                            editor.path = Some(path);
                            cx.emit(EditorEvent::FileLoaded);
                            editor.comments = Default::default();
                            editor.refresh_comments(cx);
                            editor.saved_revision = 0;
                            editor.cursor = 0;
                            editor.anchor = 0;
                            if let Some((cursor, anchor)) = editor.recovery_selection.take() {
                                editor.cursor = cursor.min(editor.buffer.rope().len_chars());
                                editor.anchor = anchor.min(editor.buffer.rope().len_chars());
                            }
                            editor.top = 0;
                            editor.column = 0;
                            editor.top_offset = 0.;
                            editor.caret_reveal = Some(CaretReveal::Navigate);
                            editor.pending_scroll = None;
                            editor
                                .scroll_heights
                                .reset(editor.buffer.rope().len_lines());
                            editor.scrollbar_drag = None;
                            editor.table_views.clear();
                            editor.table_scroll = Default::default();
                            editor.table_resize.cancel_pointer();
                            editor.marked = None;
                            editor.pending_fence = None;
                            editor.fence_history.clear();
                            editor.analysis = None;
                            editor.outline = Arc::new(Vec::new());
                            editor.outline_revision = None;
                            if let Some(numbers) = &mut editor.section_numbers {
                                numbers.clear();
                            }
                            editor.clear_section_folds();
                            editor.painted.clear();
                            // A new worker is a new document generation. Revisions may
                            // restart at zero without accepting the old file's result.
                            editor.reset_language_worker();
                            if let Some(scroll) = editor.recovery_scroll.take() {
                                editor.restore_scroll(scroll, cx);
                            }
                            editor.request_analysis(true);
                            // Do not expose incorrectly classified long fences
                            // or truncated tables as the first editable frame.
                            // Parsing stays on the worker; the window keeps
                            // drawing a loading indicator rather than blocking.
                            editor.waiting_for_first_analysis = !editor.source_mode
                                && editor.buffer.rope().len_bytes()
                                    >= language::LARGE_DOCUMENT_BYTES;
                            editor.status = i18n::t!("status.opened").into();
                            editor.apply_pending_navigation(cx);
                        }
                        Err(error) => {
                            editor.navigation.pending = None;
                            editor.status = i18n::t!("status.open_failed", error = error);
                        }
                    }
                    editor.complete_shared_load(cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn open_dialog(&mut self, cx: &mut Context<Self>) {
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(i18n::t!("welcome.open_file").into()),
        });
        cx.spawn(async move |entity, cx| match dialog.await {
            Ok(Ok(Some(paths))) => {
                entity
                    .update(cx, |_, cx| cx.emit(EditorEvent::OpenFiles(paths)))
                    .ok();
            }
            Ok(Ok(None)) => {}
            error => {
                entity
                    .update(cx, |editor, cx| {
                        editor.status =
                            i18n::t!("status.file_dialog_failed", error = format!("{error:?}"));
                        cx.notify();
                    })
                    .ok();
            }
        })
        .detach();
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.save_document(false, cx);
    }

    pub fn save_document(&mut self, save_as: bool, cx: &mut Context<Self>) {
        // The path of embedded content is only an attachment base, never a
        // destination for writing Markdown over the owning drawing.
        if self.embedded.is_some() {
            return;
        }
        if self.comments.defer_document_save(save_as) {
            self.sync_comments(cx);
            return;
        }
        if self.saving || self.loading || self.external.path_operation {
            return;
        }
        if !save_as && self.external.pending.is_some() {
            self.status = i18n::t!("status.disk_changed").into();
            cx.notify();
            return;
        }
        if save_as || self.path.is_none() {
            self.saving = true;
            self.sync_file_state(cx);
            let source = self.path.as_deref();
            let dialog = cx.prompt_for_new_path(
                source
                    .and_then(std::path::Path::parent)
                    .unwrap_or(std::path::Path::new(".")),
                source
                    .and_then(std::path::Path::file_name)
                    .and_then(|s| s.to_str())
                    .or(Some("Untitled.md")),
            );
            cx.spawn(async move |entity, cx| {
                let result = dialog.await;
                entity
                    .update(cx, |editor, cx| {
                        editor.saving = false;
                        editor.sync_file_state(cx);
                        match result {
                            Ok(Ok(Some(path))) => editor.save_to(path, cx),
                            Ok(Ok(None)) => {}
                            error => {
                                editor.status = i18n::t!(
                                    "status.save_dialog_failed",
                                    error = format!("{error:?}")
                                )
                            }
                        }
                        cx.notify();
                    })
                    .ok();
            })
            .detach();
            cx.notify();
            return;
        }
        self.save_to(self.path.clone().unwrap(), cx);
    }

    fn save_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.finish_lines(cx);
        let source = self.path.clone();
        self.saving = true;
        self.sync_file_state(cx);
        self.status = i18n::t!("status.saving").into();
        let snapshot = self.buffer.snapshot();
        let revision = snapshot.revision;
        let saved = snapshot.clone();
        let baseline = self.external.baseline.clone();
        let mut checkpoint = self.comment_checkpoint();
        let task = cx.background_executor().spawn(async move {
            let same_file = file_paths::same_save_target(source.as_deref(), &path)?;
            if !same_file && (checkpoint.is_some() || comments::supports_path(&path)) {
                comments::check_new_destination(&path)?;
            }
            if !same_file && let Some(comments) = &mut checkpoint {
                comments.reset_disk_baseline();
            }
            if same_file && let Some(baseline) = baseline {
                match Buffer::open(&path) {
                    Ok(disk) if disk.rope() != &baseline => {
                        return Err(std::io::Error::other(i18n::Message::new(
                            "status.not_overwritten",
                        )));
                    }
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(error);
                    }
                    _ => {}
                }
            }
            text::save(&snapshot, &path)?;
            let comments =
                checkpoint.map_or(Ok(None), |comments| comments.save(&path, &snapshot.rope));
            Ok((path, comments, same_file))
        });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            entity
                .update(cx, |editor, cx| {
                    editor.saving = false;
                    match result {
                        Ok((_, Err(error), false)) => {
                            // The Markdown copy exists, but this tab still owns
                            // unpublished comments. Preserve it for recovery/retry.
                            editor.accept_comment_checkpoint(Err(error), cx);
                        }
                        Ok((path, comments, _)) => {
                            editor.path = Some(path);
                            editor.saved_revision = revision;
                            editor.external.baseline = Some(saved.rope.clone());
                            editor.external.missing = false;
                            editor.external.pending = None;
                            editor.status = i18n::t!("status.saved").into();
                            editor.accept_comment_checkpoint(comments, cx);
                            cx.emit(EditorEvent::Saved(saved));
                        }
                        Err(error) => {
                            editor.status = i18n::t!("status.save_failed", error = error);
                            if editor.has_untitled_comments() {
                                editor.show_comment_error(editor.status.clone(), cx);
                            }
                            editor.refresh_comments(cx);
                        }
                    }
                    editor.sync_file_state(cx);
                    editor.sync_comments(cx);
                    editor.refresh_from_disk(cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }
}
