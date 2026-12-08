//! Caret-scoped source editing for media blocks. Presentation lives in the media crate.
use super::*;
use crate::display_math::FormulaEdit;
use crate::surface::PaintedRow;
use ::media::{DiagramImage, LoadedImage, PreviewButton, PreviewControls};
use gpui::prelude::*;
use language::DisplayMath;
use settings::{PreviewEditMode, PreviewEditTrigger, PreviewKind};
use std::hash::{DefaultHasher, Hash, Hasher};
use text::Snapshot;

/// A cache owns admission and ticket validation. This only runs an admitted
/// job off-thread and wakes the editor when its displayed result changed.
pub(super) fn spawn_preview_job<T: Send + 'static>(
    cx: &mut Context<Editor>,
    run: impl FnOnce() -> T + Send + 'static,
    finish: impl FnOnce(&mut Editor, T) -> bool + 'static,
) {
    let task = cx.background_spawn(async move { run() });
    cx.spawn(async move |editor, cx| {
        let result = task.await;
        editor
            .update(cx, |editor, cx| {
                if finish(editor, result) {
                    cx.notify();
                }
            })
            .ok();
    })
    .detach();
}

pub(super) enum PreviewBlock {
    Image(Range<usize>),
    Drawing(Range<usize>),
    Mermaid(Range<usize>),
    Formula(FormulaEdit),
    Toc(Range<usize>),
    Properties(Range<usize>),
}

impl PreviewBlock {
    pub(super) fn formula(block: DisplayMath) -> Self {
        Self::Formula(FormulaEdit {
            block,
            last_preview: None,
        })
    }

    fn lines(&self) -> &Range<usize> {
        match self {
            Self::Image(lines)
            | Self::Drawing(lines)
            | Self::Mermaid(lines)
            | Self::Toc(lines)
            | Self::Properties(lines) => lines,
            Self::Formula(edit) => &edit.block.lines,
        }
    }

    fn configurable_kind(&self) -> Option<PreviewKind> {
        match self {
            Self::Image(_) => Some(PreviewKind::Image),
            Self::Drawing(_) => Some(PreviewKind::Drawing),
            Self::Mermaid(_) => Some(PreviewKind::Mermaid),
            Self::Formula(_) => Some(PreviewKind::Formula),
            Self::Toc(_) | Self::Properties(_) => None,
        }
    }
}

/// One caret-scoped edit session. Its presentation is chosen on entry;
/// changing preferences does not move the source under an active caret.
pub(super) struct PreviewEdit {
    pub(super) block: PreviewBlock,
    mode: PreviewEditMode,
}

pub(super) enum PreviewOpenTarget {
    Image(LoadedImage),
    Drawing(PathBuf),
    Mermaid(::mermaid::Diagram, DiagramImage),
}

impl PreviewOpenTarget {
    pub(super) fn open(self, editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
        match self {
            Self::Image(image) => editor.open_image_inspector(image, window, cx),
            Self::Drawing(path) => cx.emit(EditorEvent::OpenFiles(vec![path])),
            Self::Mermaid(diagram, image) => {
                editor.open_mermaid_inspector(diagram, image, window, cx)
            }
        }
    }
}

impl PaintedRow {
    fn preview_controls(&self) -> Option<(PreviewControls, &'static str)> {
        if let Some(diagram) = &self.diagram {
            Some((diagram.controls(), "media.edit_mermaid_source"))
        } else {
            Some((self.image.as_ref()?.controls(), "media.edit_link"))
        }
    }

    pub(super) fn preview_open_target(&self) -> Option<PreviewOpenTarget> {
        if let Some(diagram) = &self.diagram {
            Some(PreviewOpenTarget::Mermaid(
                diagram.diagram.clone(),
                diagram.image()?,
            ))
        } else {
            self.image.as_ref()?.open_target()
        }
    }
}

fn rebase_preview_lines(lines: &mut Range<usize>, edit: &text::InputEdit) -> bool {
    let delta = edit.new_end_position.row as isize - edit.old_end_position.row as isize;
    if edit.old_end_position.row < lines.start {
        lines.start = lines.start.saturating_add_signed(delta);
        lines.end = lines.end.saturating_add_signed(delta);
    } else if edit.start_position.row < lines.end {
        if edit.start_position.row <= lines.start && edit.old_end_position.row >= lines.end {
            return false;
        }
        lines.end = lines.end.saturating_add_signed(delta).max(lines.start + 1);
    }
    true
}

impl Editor {
    pub(crate) fn media_preview_range(&self, position: usize) -> Option<Range<usize>> {
        if self.source_mode {
            return None;
        }
        let rope = self.buffer.rope();
        let row = rope.char_to_line(position);
        if self.preview_edit_mode_at(row).is_some() {
            return None;
        }
        if let Some(p) = self.collapsed_properties_at(&self.buffer.snapshot(), row) {
            return Some(0..rope.line_to_char(p.lines.end));
        }
        if let Some(diagram) = self.mermaid_at(row)
            && diagram.bytes.contains(&rope.char_to_byte(position))
        {
            return Some(
                rope.byte_to_char(diagram.bytes.start)..rope.byte_to_char(diagram.bytes.end),
            );
        }
        let lines = if let Some(formula) = self.painted_formula_preview_at(row) {
            formula.lines.clone()
        } else if self.is_toc_preview(row) || self.image_at(row).is_some() {
            row..row + 1
        } else {
            return None;
        };
        Some(rope.line_to_char(lines.start)..rope.line_to_char(lines.end))
    }

    pub(crate) fn in_media_preview(&self, position: usize) -> bool {
        self.media_preview_range(position).is_some()
    }

    pub(crate) fn media_preview_selected(&self, start: usize, end: usize) -> bool {
        let selection = self.selection();
        if selection.is_empty() {
            self.media_preview_range(self.cursor)
                .is_some_and(|range| range.start == start)
        } else {
            selection.start <= start && selection.end >= end
        }
    }

    pub(crate) fn media_preview_step(&self, forward: bool) -> Option<usize> {
        self.media_preview_step_from(self.cursor, forward)
    }

    pub(super) fn media_preview_step_from(&self, position: usize, forward: bool) -> Option<usize> {
        let range = self.media_preview_range(position)?;
        let rope = self.buffer.rope();
        if forward {
            return Some(
                if range.end == rope.len_chars() && self.in_media_preview(range.end) {
                    position
                } else {
                    range.end
                },
            );
        }
        if range.start == 0 {
            return Some(position);
        }
        let previous = self.skip_block_separators(range.start - 1, false);
        let row = rope.char_to_line(previous);
        Some(
            if !self.in_media_preview(previous)
                && self.project_row(row, 0).1.rich.block.fence == Some(language::FenceRole::Close)
            {
                self.visual_edge(row.saturating_sub(1), true)
            } else {
                previous
            },
        )
    }

    pub(crate) fn surface_cursor(&self, pointer: Point<Pixels>) -> CursorStyle {
        if let Some(action) = self.properties_hit(pointer) {
            return if matches!(action, crate::front_matter::Action::Select) {
                CursorStyle::Arrow
            } else {
                CursorStyle::PointingHand
            };
        }
        if self.table_drag.is_some() {
            return CursorStyle::ClosedHand;
        }
        if self.table_hover.is_some() {
            return CursorStyle::OpenHand;
        }
        if self.media_button_at(pointer).is_some()
            || self.code_copy_at(pointer).is_some()
            || self.code_language_at(pointer).is_some()
            || self.task_at(pointer).is_some()
            || self.link_at(pointer).is_some()
            || self.footnote_at(pointer).is_some()
        {
            CursorStyle::PointingHand
        } else {
            match self.toc_hit(pointer) {
                Some(crate::toc::TocHit::Heading(_)) => CursorStyle::PointingHand,
                Some(crate::toc::TocHit::Block(_)) => CursorStyle::Arrow,
                None => self.section_cursor(pointer),
            }
        }
    }

    pub(crate) fn prepaint_media_tooltips(
        &self,
        rows: &[PaintedRow],
        surface: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        if self.context_menu.is_some() || self.mermaid_inspector.is_some() || self.dragging {
            return Vec::new();
        }
        let clip = surface.intersect(&window.content_mask().bounds);
        let mut targets = Vec::new();
        for row in rows {
            let Some((controls, edit_label)) = row.preview_controls() else {
                continue;
            };
            for (bounds, label) in controls.tooltip_targets(edit_label) {
                let bounds = bounds.intersect(&clip);
                if bounds.is_empty() {
                    continue;
                }
                // GPUI remembers the bounds at hover time. Reset the tooltip
                // if scrolling or reflow moves or clips its button.
                let mut id = DefaultHasher::new();
                row.source_byte.hash(&mut id);
                [bounds.left(), bounds.top(), bounds.right(), bounds.bottom()]
                    .map(|value| f32::from(value).to_bits())
                    .hash(&mut id);
                let mut target = div()
                    .id((label, id.finish()))
                    .debug_selector(move || label.into())
                    .size_full()
                    .tooltip(move |_, cx| ui::text_tooltip(i18n::t!(label), cx))
                    .into_any_element();
                // Only the tooltip uses this element. Clicks and scrolling
                // still go through the document surface's canvas controls.
                target.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                targets.push(target);
            }
        }
        targets
    }

    pub(super) fn preview_edit_mode_at(&self, row: usize) -> Option<PreviewEditMode> {
        self.preview_edit
            .as_ref()
            .filter(|edit| edit.block.lines().contains(&row))
            .map(|edit| edit.mode)
    }

    fn invalidate_preview_layout(&mut self, row: usize) {
        self.scroll_heights
            .invalidate_from(row, self.buffer.rope().len_lines());
        self.painted.clear();
        self.scrollbar_drag = None;
    }

    pub(super) fn finish_preview_edit(&mut self) {
        let Some(edit) = self.preview_edit.take() else {
            return;
        };
        self.invalidate_preview_layout(edit.block.lines().start);
        if let PreviewBlock::Formula(edit) = edit.block {
            let snapshot = self.buffer.snapshot();
            if let Some(analysis) = &mut self.analysis
                && analysis.display_revision == snapshot.revision
                && edit.block.is_complete(&snapshot)
            {
                analysis.retain_formula(edit.block);
            }
        }
    }

    pub(super) fn reconcile_preview_edit(&mut self) {
        if self.preview_edit.is_some()
            && (self.source_mode
                || self.embedded_read_only()
                || self
                    .preview_edit_mode_at(self.buffer.rope().char_to_line(self.cursor))
                    .is_none())
        {
            self.finish_preview_edit();
        }
    }

    pub(super) fn rebase_preview_edit(
        &mut self,
        before: &Snapshot,
        after: &Snapshot,
        edit: &text::InputEdit,
    ) {
        self.formulae.begin_frame();
        if let Some(active) = &mut self.preview_edit {
            let keep = match &mut active.block {
                PreviewBlock::Image(lines)
                | PreviewBlock::Properties(lines)
                | PreviewBlock::Drawing(lines)
                | PreviewBlock::Mermaid(lines) => rebase_preview_lines(lines, edit),
                PreviewBlock::Toc(lines) => rebase_preview_lines(lines, edit) && lines.len() == 1,
                PreviewBlock::Formula(formula) => {
                    if let Some(block) = formula.block.rebase_editing(before, after, edit) {
                        formula.block = block;
                        true
                    } else {
                        false
                    }
                }
            };
            if !keep {
                self.preview_edit = None;
            }
        }
    }

    pub(super) fn can_edit_preview(&self) -> bool {
        !self.source_mode
            && !self.loading
            && !self.waiting_for_first_analysis
            && !self.embedded_read_only()
            && self.code_language.is_none()
            && self.mermaid_inspector.is_none()
    }

    pub(super) fn install_preview_edit(&mut self, block: PreviewBlock, cx: &App) {
        self.finish_preview_edit();
        self.invalidate_preview_layout(block.lines().start);
        self.preview_edit = Some(PreviewEdit {
            mode: block
                .configurable_kind()
                .map_or(PreviewEditMode::SourceOnly, |kind| {
                    settings::get(cx).preview_edit.modes.get(kind)
                }),
            block,
        });
    }

    /// Formula source is already editable when rendering is pending or failed.
    /// Keep it open if this edit lets the renderer produce a preview again.
    pub(super) fn keep_literal_formula_open(&mut self, snapshot: &Snapshot, at: usize, cx: &App) {
        if self.preview_edit.is_some() || !self.can_edit_preview() {
            return;
        }
        let row = snapshot.rope.char_to_line(self.cursor);
        if let Some(formula) = self.indexed_formula_at(snapshot, row)
            && formula.lines.contains(&snapshot.rope.char_to_line(at))
            && self.painted_formula_preview_at(row).is_none()
        {
            self.install_preview_edit(PreviewBlock::formula(formula.clone()), cx);
        }
    }

    pub(super) fn attachment_preview_at(&self, row: usize) -> Option<PreviewBlock> {
        let embed = self.image_at(row)?;
        Some(
            if crate::drawing::DrawingEmbed::resolve(&embed.destination, self.path.as_deref())
                .is_some()
            {
                PreviewBlock::Drawing(row..row + 1)
            } else {
                PreviewBlock::Image(row..row + 1)
            },
        )
    }

    pub(super) fn edit_preview_at_caret(
        &mut self,
        trigger: PreviewEditTrigger,
        cx: &mut Context<Self>,
    ) -> bool {
        let enabled = settings::get(cx).preview_edit.triggers.enabled(trigger);
        if (!enabled && trigger != PreviewEditTrigger::Enter)
            || !self.can_edit_preview()
            || self.has_multi_cursor()
            || self.marked.is_some()
        {
            return false;
        }
        let snapshot = self.buffer.snapshot();
        let row = snapshot.rope.char_to_line(self.cursor);
        if self.preview_edit_mode_at(row).is_some() {
            return false;
        }
        let selection = self.selection();
        if let Some(p) = self.collapsed_properties_at(&snapshot, row) {
            if trigger == PreviewEditTrigger::Caret || !selection.is_empty() {
                return false;
            }
            if enabled {
                self.begin_preview_edit(
                    PreviewBlock::Properties(p.lines.clone()),
                    snapshot.rope.line_to_byte(1),
                    cx,
                );
            }
            return true;
        }
        let toc = self.is_toc_preview(row);
        if toc && trigger == PreviewEditTrigger::Caret {
            return false; // Selecting a TOC never exposes its marker.
        }
        let whole_toc_selected =
            toc && selection == (snapshot.rope.line_to_char(row)..self.line_end(row));
        if !(selection.is_empty() || whole_toc_selected) {
            return false;
        }
        if !enabled {
            // A disabled Enter must not replace the selected TOC marker with a newline.
            return toc && trigger == PreviewEditTrigger::Enter;
        }
        let (block, byte) = if toc {
            (
                PreviewBlock::Toc(row..row + 1),
                snapshot.rope.line_to_byte(row),
            )
        } else if let Some(diagram) = self.mermaid_at(row) {
            (PreviewBlock::Mermaid(diagram.lines), diagram.content_start)
        } else if let Some(block) = self.attachment_preview_at(row) {
            (block, snapshot.rope.line_to_byte(row))
        } else if let Some(formula) = self.input_formula_at(&snapshot, row)
            && let Some((_, edit_byte)) = formula.source(&snapshot)
        {
            let start = snapshot.rope.line_to_char(formula.lines.start);
            let collapsed = self.painted_formula_preview_at(row).is_some();
            let byte = if !collapsed && self.cursor != start {
                snapshot.rope.char_to_byte(self.cursor)
            } else {
                edit_byte
            };
            (PreviewBlock::formula(formula.into_owned()), byte)
        } else {
            return false;
        };
        self.begin_preview_edit(block, byte, cx);
        true
    }

    pub(super) fn preview_caret_moved(&mut self, old: usize, cx: &mut Context<Self>) -> bool {
        self.reconcile_preview_edit();
        self.cursor != old && self.edit_preview_at_caret(PreviewEditTrigger::Caret, cx)
    }

    fn media_target_at(&self, position: Point<Pixels>) -> Option<(&PaintedRow, PreviewControls)> {
        self.painted.iter().find_map(|row| {
            let (controls, _) = row.preview_controls()?;
            controls
                .bounds
                .contains(&position)
                .then_some((row, controls))
        })
    }

    pub(super) fn media_button_at(
        &self,
        position: Point<Pixels>,
    ) -> Option<(&PaintedRow, PreviewButton)> {
        let (row, controls) = self.media_target_at(position)?;
        Some((row, controls.button_at(position)?))
    }

    pub(super) fn media_source(&self, row: &PaintedRow) -> Option<(PreviewBlock, usize)> {
        if let Some(diagram) = &row.diagram {
            Some((
                PreviewBlock::Mermaid(diagram.diagram.lines.clone()),
                diagram.diagram.content_start,
            ))
        } else {
            Some((self.attachment_preview_at(row.row)?, row.source_byte))
        }
    }

    pub(super) fn media_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((row, controls)) = self.media_target_at(event.position) else {
            return false;
        };
        let button = controls.button_at(event.position);
        if button == Some(PreviewButton::Open) {
            if let Some(target) = row.preview_open_target() {
                target.open(self, window, cx);
            }
            cx.stop_propagation();
        } else if let Some((block, byte)) = self.media_source(row) {
            self.click_preview(
                block,
                byte,
                button == Some(PreviewButton::Edit),
                event,
                window,
                cx,
            );
        } else {
            return false;
        }
        true
    }

    pub(super) fn click_preview(
        &mut self,
        block: PreviewBlock,
        edit_byte: usize,
        explicit: bool,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let start = block.lines().start;
        let editing = self.preview_edit_mode_at(start).is_some();
        let triggers = settings::get(cx).preview_edit.triggers;
        let activate = explicit
            || (event.modifiers.number_of_modifiers() == 0
                && (triggers.caret || (event.click_count == 2 && triggers.double_click)));
        if !editing && activate && self.can_edit_preview() {
            self.begin_preview_edit(block, edit_byte, cx);
        } else {
            let rope = self.buffer.rope();
            let position = if editing {
                rope.byte_to_char(edit_byte)
            } else {
                rope.line_to_char(start)
            };
            self.place_preview_caret(position, false, cx);
        }
        cx.stop_propagation();
    }

    pub(super) fn begin_preview_edit(
        &mut self,
        block: PreviewBlock,
        byte: usize,
        cx: &mut Context<Self>,
    ) {
        self.install_preview_edit(block, cx);
        self.dragging = false;
        self.selection_drag = None;
        self.context_menu = None;
        self.table_hover = None;
        self.place_preview_caret(self.buffer.rope().byte_to_char(byte), true, cx);
    }

    pub(super) fn place_preview_caret(
        &mut self,
        position: usize,
        reveal: bool,
        cx: &mut Context<Self>,
    ) {
        self.clear_multi_cursor();
        self.cursor = position;
        self.anchor = position;
        // Cancel pending Vim keys, but keep the mode on both clicks of a
        // double-click. Adopting this collapsed selection would exit Visual.
        self.vim.set_mode(self.vim.mode());
        self.cursor_set_changed(reveal, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, PreviewEditMode, PreviewEditTrigger, PreviewKind, rebase_preview_lines};
    use crate::vim::Mode;
    use ::media::PreviewButton;
    use gpui::{
        Entity, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, ScrollDelta,
        ScrollWheelEvent, TestAppContext, TouchPhase, VisualTestContext, point, px, size,
    };
    use std::time::{Duration, Instant};
    use text::{Buffer, Rope};

    const PREVIEWS: [(PreviewKind, &str); 4] = [
        (PreviewKind::Image, "![Picture](picture.png)"),
        (PreviewKind::Drawing, "![[board.excalidraw#frame=frame]]"),
        (PreviewKind::Formula, "$$x^2$$"),
        (PreviewKind::Mermaid, "```mermaid\nflowchart LR\nA-->B\n```"),
    ];
    const TRIGGERS: [PreviewEditTrigger; 4] = [
        PreviewEditTrigger::Caret,
        PreviewEditTrigger::VimI,
        PreviewEditTrigger::Enter,
        PreviewEditTrigger::DoubleClick,
    ];

    fn draw(visual: &mut VisualTestContext) {
        visual.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn rendered_editor<'a>(
        cx: &'a mut TestAppContext,
        source: &str,
    ) -> (Entity<Editor>, &'a mut VisualTestContext) {
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, source, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(900.), px(750.)));
        editor.update(visual, |editor, _| {
            editor.request_analysis(true);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(result) = editor.worker.as_ref().unwrap().take_result()
                    && editor.accept_display_analysis(result)
                {
                    break;
                }
                assert!(Instant::now() < deadline, "no Markdown index");
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        draw(visual);
        editor.update(visual, |editor, cx| editor.poll_formulae(cx));
        visual.run_until_parked();
        draw(visual);
        (editor, visual)
    }

    fn preview_center(editor: &Editor) -> Point<Pixels> {
        let row = editor.painted.iter().find(|row| row.row == 2).unwrap();
        assert!(row.is_preview());
        if let Some(image) = &row.image {
            image.controls().bounds.center()
        } else {
            row.bounds.center()
        }
    }

    fn activate(
        editor: &Entity<Editor>,
        visual: &mut VisualTestContext,
        vim_mode: Option<Mode>,
        key: &str,
        clicks: usize,
    ) {
        editor.update(visual, |editor, cx| {
            editor.vim.set_mode(vim_mode);
            editor.move_cursor(0, false, cx);
        });
        draw(visual);
        if clicks > 0 {
            let position = editor.read_with(visual, |editor, _| preview_center(editor));
            for click_count in 1..=clicks {
                visual.simulate_event(MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    click_count,
                    ..Default::default()
                });
                visual.simulate_event(MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    click_count,
                    ..Default::default()
                });
            }
        } else {
            visual.simulate_keystrokes(if vim_mode == Some(Mode::Normal) {
                "j"
            } else {
                "down"
            });
            if !key.is_empty() {
                assert!(editor.read_with(visual, |editor, _| editor.preview_edit.is_none()));
                visual.simulate_keystrokes(key);
            }
        }
        draw(visual);
    }

    #[gpui::test]
    fn all_previews_share_configurable_edit_triggers(cx: &mut TestAppContext) {
        use PreviewEditTrigger::{Caret, DoubleClick, Enter, VimI};

        let directory = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(directory.path().join("settings.json"), cx);
        });
        for (kind, body) in PREVIEWS {
            let source = format!("Before\n\n{body}\n\nAfter\n");
            let (editor, visual) = rendered_editor(cx, &source);
            for (trigger, vim_mode, key, clicks) in [
                (Caret, None, "", 0),
                (Caret, Some(Mode::Normal), "", 0),
                (Caret, None, "", 1),
                (VimI, Some(Mode::Normal), "i", 0),
                (Enter, None, "enter", 0),
                (Enter, Some(Mode::Normal), "enter", 0),
                (Enter, Some(Mode::Insert), "enter", 0),
                (Enter, Some(Mode::Replace), "enter", 0),
                (DoubleClick, None, "", 2),
                (DoubleClick, Some(Mode::Normal), "", 2),
                (DoubleClick, Some(Mode::Insert), "", 2),
                (DoubleClick, Some(Mode::Replace), "", 2),
                (DoubleClick, Some(Mode::Visual), "", 2),
                (DoubleClick, Some(Mode::VisualLine), "", 2),
            ] {
                for enabled in [false, true] {
                    visual.update(|_, cx| {
                        settings::update(cx, |value| {
                            for item in TRIGGERS {
                                value
                                    .preview_edit
                                    .triggers
                                    .set(item, item == trigger && enabled);
                            }
                        });
                    });
                    activate(&editor, visual, vim_mode, key, clicks);
                    if !enabled && trigger == VimI {
                        visual.simulate_input("unintended input");
                    }
                    editor.read_with(visual, |editor, _| {
                        assert_eq!(
                            editor
                                .preview_edit
                                .as_ref()
                                .and_then(|edit| edit.block.configurable_kind()),
                            enabled.then_some(kind),
                            "{kind:?}, {trigger:?}, vim={vim_mode:?}, clicks={clicks}"
                        );
                        assert_eq!(
                            editor.vim.mode(),
                            if trigger == VimI {
                                Some(Mode::Insert)
                            } else {
                                vim_mode
                            },
                            "{kind:?}, {trigger:?}, enabled={enabled}"
                        );
                    });
                    if enabled
                        && vim_mode == Some(Mode::Normal)
                        && matches!(trigger, Enter | DoubleClick)
                    {
                        visual.simulate_keystrokes("i");
                        editor.read_with(visual, |editor, _| {
                            assert_eq!(editor.vim.mode(), Some(Mode::Insert));
                            assert!(editor.preview_edit.is_some());
                        });
                    }
                    editor.update(visual, |editor, cx| {
                        assert_eq!(editor.buffer.rope().to_string(), source);
                        assert!(!editor.is_dirty() && !editor.source_mode);
                        let after = editor.buffer.rope().len_lines() - 2;
                        editor.move_cursor(editor.buffer.rope().line_to_char(after), false, cx);
                        assert!(editor.preview_edit.is_none());
                    });
                    draw(visual);
                    assert!(editor.read_with(visual, |editor, _| {
                        editor
                            .painted
                            .iter()
                            .any(|row| row.row == 2 && row.is_preview())
                    }));
                }
            }
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn preview_modes_are_independent_and_source_precedes_the_live_preview(cx: &mut TestAppContext) {
        use PreviewEditMode::{SourceAbove, SourceOnly};

        let directory = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(directory.path().join("settings.json"), cx);
        });
        for modes in [
            [SourceOnly, SourceAbove, SourceOnly, SourceAbove],
            [SourceAbove, SourceOnly, SourceAbove, SourceOnly],
        ] {
            cx.update(|cx| {
                settings::update(cx, |value| {
                    for ((kind, _), mode) in PREVIEWS.into_iter().zip(modes) {
                        value.preview_edit.modes.set(kind, mode);
                    }
                });
            });
            for ((kind, body), mode) in PREVIEWS.into_iter().zip(modes) {
                let source = format!("Before\n\n{body}\n\nAfter\n");
                let (editor, visual) = rendered_editor(cx, &source);
                activate(&editor, visual, None, "enter", 0);
                editor.read_with(visual, |editor, _| {
                    let source_row = if kind == PreviewKind::Mermaid { 4 } else { 2 };
                    let row = editor
                        .painted
                        .iter()
                        .find(|row| row.row == source_row)
                        .unwrap();
                    let text = if kind == PreviewKind::Mermaid {
                        "A-->B"
                    } else {
                        body
                    };
                    assert_eq!(row.projection.rich.text, text);
                    assert!(!row.is_preview());
                    let preview_bounds = row
                        .image
                        .as_ref()
                        .map(|image| image.bounds)
                        .or_else(|| row.formula.as_ref().map(|formula| formula.bounds))
                        .or_else(|| row.diagram.as_ref().map(|diagram| diagram.bounds));
                    assert_eq!(preview_bounds.is_some(), mode == SourceAbove, "{kind:?}");
                    if let Some(bounds) = preview_bounds {
                        assert!(
                            bounds.top() >= row.origin.y + row.layout.height(),
                            "{kind:?}"
                        );
                    }
                });
                visual.simulate_keystrokes(if kind == PreviewKind::Mermaid {
                    "down down"
                } else {
                    "down"
                });
                draw(visual);
                editor.read_with(visual, |editor, _| {
                    assert!(editor.preview_edit.is_none(), "{kind:?}, {mode:?}");
                    assert!(
                        editor
                            .painted
                            .iter()
                            .any(|row| row.row == 2 && row.is_preview())
                    );
                    assert_eq!(editor.buffer.rope().to_string(), source);
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn live_mermaid_tracks_source_edits_and_caret_can_enter_the_next_preview(
        cx: &mut TestAppContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(directory.path().join("settings.json"), cx);
            settings::update(cx, |value| {
                value.preview_edit.triggers.caret = true;
                value.preview_edit.modes.mermaid = PreviewEditMode::SourceAbove;
            });
        });
        let source = "Before\n\n```mermaid\nflowchart LR\nA-->B\n```\n![[picture.png]]\nAfter\n";
        let (editor, visual) = rendered_editor(cx, source);
        activate(&editor, visual, None, "", 0);
        visual.update(|_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("%% comment\n".into()));
        });
        visual.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-v"
        } else {
            "ctrl-v"
        });
        draw(visual);
        editor.read_with(visual, |editor, _| {
            let diagram = editor
                .painted
                .iter()
                .find_map(|row| row.diagram.as_ref())
                .unwrap();
            assert!(!diagram.collapsed);
            assert_eq!(
                &*diagram.diagram.source,
                "%% comment\nflowchart LR\nA-->B\n"
            );
        });
        visual.simulate_keystrokes("down down");
        draw(visual);
        editor.read_with(visual, |editor, _| {
            assert!(
                editor
                    .painted
                    .iter()
                    .any(|row| row.row == 2 && row.is_preview())
            );
            assert_eq!(
                editor
                    .preview_edit
                    .as_ref()
                    .unwrap()
                    .block
                    .configurable_kind(),
                Some(PreviewKind::Image)
            );
            assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 7);
        });
        visual.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        });
        assert_eq!(
            editor.read_with(visual, |editor, _| editor.buffer.rope().to_string()),
            source
        );
    }

    #[gpui::test]
    fn media_button_tooltips_follow_the_visible_controls(cx: &mut TestAppContext) {
        cx.update(|cx| {
            theme::init(cx);
            i18n::set_language(i18n::Language::English);
        });
        let directory = tempfile::tempdir().unwrap();
        image::RgbaImage::new(180, 100)
            .save(directory.path().join("picture.png"))
            .unwrap();
        let scene = drawing::Scene {
            elements: vec![drawing::frames::new(
                "frame".into(),
                drawing::Geometry {
                    x: 0.,
                    y: 0.,
                    width: 180.,
                    height: 100.,
                },
            )],
            ..Default::default()
        };
        drawing::persistence::save(
            &scene,
            &directory.path().join("board.excalidraw"),
            drawing::Limits::default(),
        )
        .unwrap();
        let source = format!(
            "![Picture](picture.png)\n\n![[board.excalidraw#frame=frame]]\n\n```mermaid\nflowchart LR\nA-->B\n```\n\n{}",
            "After\n".repeat(80)
        );
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, &source, cx);
            editor.path = Some(directory.path().join("note.md"));
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(1000.), px(600.)));
        visual.run_until_parked();
        editor.update(visual, |editor, cx| editor.poll_images(cx));
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));

        // The diagram may finish rendering during the test. It is last so its
        // height change cannot move either of the other previews.
        let mut previous_tip = None;
        for (row, button, tip) in [
            (0, PreviewButton::Edit, "tooltip:Edit link"),
            (0, PreviewButton::Open, "tooltip:Expand preview"),
            (4, PreviewButton::Edit, "tooltip:Edit Mermaid source"),
            (2, PreviewButton::Edit, "tooltip:Edit link"),
            (2, PreviewButton::Open, "tooltip:Open original drawing"),
        ] {
            let position = editor.read_with(visual, |editor, _| {
                let row = editor.painted.iter().find(|item| item.row == row).unwrap();
                let controls = if let Some(diagram) = &row.diagram {
                    diagram.controls()
                } else {
                    row.image.as_ref().unwrap().controls()
                };
                controls.button_bounds(button).center()
            });
            visual.simulate_mouse_move(position, None, Default::default());
            assert!(visual.debug_bounds(tip).is_none(), "{tip} appeared early");
            if let Some(previous) = previous_tip {
                assert!(
                    visual.debug_bounds(previous).is_none(),
                    "{previous} lingered"
                );
            }
            visual.run_until_parked();
            visual.executor().advance_clock(Duration::from_secs(1));
            visual.run_until_parked();
            visual.update(|window, cx| window.draw(cx).clear(cx));
            assert!(
                visual.debug_bounds(tip).is_some(),
                "{tip} did not appear for row {row}"
            );
            previous_tip = Some(tip);
        }

        let position = visual.update(|window, _| window.mouse_position());
        visual.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-500.))),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        visual.run_until_parked();
        assert!(
            visual
                .debug_bounds("tooltip:Open original drawing")
                .is_none()
        );
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), source);
            assert!(!editor.is_dirty());
        });
    }

    #[test]
    fn attachment_and_diagram_edit_ranges_follow_edits() {
        let mut lines = 1..4;
        let mut buffer = Buffer::new(Rope::from_str("before\n```mermaid\nA\n```\nafter\n"));
        assert!(rebase_preview_lines(
            &mut lines,
            &buffer.replace(0..0, "\n")
        ));
        assert_eq!(lines, 2..5);
        let pos = buffer.rope().line_to_char(3);
        assert!(rebase_preview_lines(
            &mut lines,
            &buffer.replace(pos..pos, "B\n")
        ));
        assert_eq!(lines, 2..6);
        let start = buffer.rope().line_to_char(lines.start);
        let end = buffer.rope().line_to_char(lines.end);
        assert!(!rebase_preview_lines(
            &mut lines,
            &buffer.replace(start..end, "")
        ));
    }
}
