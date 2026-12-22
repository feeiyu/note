//! Source editing and geometry for typeset display math.
use super::*;
use ::media::{FormulaImage, FormulaView};
use language::{DisplayMath, RichLine};
use std::borrow::Cow;
use text::Snapshot;

pub(crate) struct FormulaPaint {
    pub lines: Range<usize>,
    pub edit_byte: usize,
    pub bounds: Bounds<Pixels>,
    mode: Presentation,
    image_bounds: Bounds<Pixels>,
    image: FormulaImage,
}

enum Presentation {
    Collapsed,
    Live,
    Updating,
}

pub(super) struct FormulaEdit {
    pub(super) block: DisplayMath,
    // While the user types, keep only this block's last good image. Ordinary
    // previews always show the current input, not a previous equation.
    pub(super) last_preview: Option<(u8, u32, FormulaImage)>,
}

impl FormulaPaint {
    fn new(
        lines: Range<usize>,
        edit_byte: usize,
        image: FormulaImage,
        origin: Point<Pixels>,
        width: Pixels,
        mode: Presentation,
    ) -> Self {
        let scale = (f32::from(width).max(1.) / image.width)
            .min(480. / image.height)
            .min(1.);
        let image_size = size(px(image.width * scale), px(image.height * scale));
        let padding = px(6.);
        Self {
            lines,
            edit_byte,
            mode,
            bounds: Bounds::new(origin, size(width, image_size.height + padding * 2.)),
            image_bounds: Bounds::new(
                origin + point((width - image_size.width) / 2., padding),
                image_size,
            ),
            image,
        }
    }

    pub fn collapsed(&self) -> bool {
        matches!(self.mode, Presentation::Collapsed)
    }

    pub fn move_to(&mut self, origin: Point<Pixels>) {
        self.image_bounds.origin += origin - self.bounds.origin;
        self.bounds.origin = origin;
    }

    pub fn paint(&self, theme: &theme::Theme, window: &mut Window) {
        window
            .paint_image(
                self.image_bounds,
                self.image_bounds,
                Corners::default(),
                self.image.image.clone(),
                0,
                false,
            )
            .ok();
        if matches!(self.mode, Presentation::Updating) {
            window.paint_quad(fill(self.image_bounds, rgb(theme.background).opacity(0.55)));
        }
    }
}

impl markdown_paint::MarkdownRenderer<'_> {
    pub fn formula(
        &self,
        lines: Range<usize>,
        image: FormulaImage,
        width: Pixels,
        selected: bool,
    ) -> impl IntoElement + use<> {
        let theme = *self.theme;
        let mut preview = FormulaPaint::new(
            lines,
            0,
            image,
            Point::default(),
            width,
            Presentation::Collapsed,
        );
        let height = preview.bounds.size.height;
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                preview.move_to(bounds.origin);
                preview.paint(&theme, window);
                if selected {
                    window.paint_quad(
                        crate::surface::formula_selection_outline(bounds, &theme)
                            .corner_radii(crate::surface::block_corners(true, true)),
                    );
                }
            },
        )
        .w(width)
        .h(height)
    }
}

impl Editor {
    /// In rendered mode, a formula edit owns its source rows even when the
    /// Markdown parser interprets the unfinished body as another block.
    pub(crate) fn display_math_at(&self, snapshot: &Snapshot, row: usize) -> Option<&DisplayMath> {
        if self.source_mode {
            return None;
        }
        self.editing_formula_at(row)
            .or_else(|| self.indexed_formula_at(snapshot, row))
    }

    pub(super) fn input_formula_at(
        &self,
        snapshot: &Snapshot,
        row: usize,
    ) -> Option<Cow<'_, DisplayMath>> {
        if self.source_mode {
            return None;
        }
        self.display_math_at(snapshot, row)
            .map(Cow::Borrowed)
            .or_else(|| {
                // A current, authoritative viewport also proves the absence
                // of a formula. Otherwise input may consult the full index.
                if self.display_analysis(snapshot).is_some_and(|analysis| {
                    !analysis.provisional
                        && analysis.revision == snapshot.revision
                        && analysis.row(row).is_some()
                }) {
                    return None;
                }
                self.worker
                    .as_ref()?
                    .indexed_formula_at(snapshot, row)
                    .map(Cow::Owned)
            })
    }

    pub(super) fn display_markdown_row(
        &self,
        snapshot: &Snapshot,
        row: usize,
    ) -> Option<&RichLine> {
        let analysis = self.display_analysis(snapshot)?;
        if self.display_math_at(snapshot, row).is_some() {
            return None;
        }
        analysis.row(row)
    }

    pub(super) fn indexed_formula_at(
        &self,
        snapshot: &Snapshot,
        row: usize,
    ) -> Option<&DisplayMath> {
        self.display_analysis(snapshot)?.formulae.at(row)
    }

    pub(super) fn editing_formula_at(&self, row: usize) -> Option<&DisplayMath> {
        match self.preview_edit.as_ref()?.block()? {
            media::PreviewBlock::Formula(edit) if edit.block.lines.contains(&row) => {
                Some(&edit.block)
            }
            _ => None,
        }
    }

    pub(super) fn formula_edit_overlaps(&self, lines: &Range<usize>) -> bool {
        !self.source_mode
            && self
                .preview_edit
                .as_ref()
                .and_then(|edit| edit.block())
                .is_some_and(|block| {
                    matches!(block, media::PreviewBlock::Formula(edit)
                    if edit.block.lines.start < lines.end && lines.start < edit.block.lines.end)
                })
    }

    /// Pending and failed renders show literal source, not an atomic preview.
    pub(super) fn painted_formula_preview_at(&self, row: usize) -> Option<&FormulaPaint> {
        let math = self.indexed_formula_at(&self.buffer.snapshot(), row)?;
        self.painted
            .iter()
            .filter_map(|row| row.formula.as_deref())
            .find(|preview| preview.collapsed() && preview.lines == math.lines)
    }

    pub(super) fn formula_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(preview) = self
            .painted
            .iter()
            .filter_map(|row| row.formula.as_deref())
            .find(|preview| preview.bounds.contains(&event.position))
        else {
            return false;
        };
        let snapshot = self.buffer.snapshot();
        let Some(block) = self
            .display_math_at(&snapshot, preview.lines.start)
            .cloned()
        else {
            return false;
        };
        self.click_preview(
            media::PreviewBlock::formula(block),
            preview.edit_byte,
            false,
            event,
            window,
            cx,
        );
        true
    }

    pub(super) fn formula_newline(
        &mut self,
        snapshot: &Snapshot,
        row: usize,
        source: &str,
        cursor: usize,
        eol: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.source_mode {
            return false;
        }
        if cursor > source.len() {
            return false;
        }
        if let Some(block) = self.input_formula_at(snapshot, row) {
            let paired = row == block.lines.start
                && DisplayMath::fence_column(source).is_some()
                && cursor == source.len();
            if paired && block.lines.len() > 2 {
                self.move_cursor(snapshot.rope.line_to_char(row + 1), false, cx);
            } else {
                // Formula source follows literal, code-like Enter behavior.
                let indent =
                    source[..cursor].len() - source[..cursor].trim_start_matches([' ', '\t']).len();
                let prefix = if row > block.lines.start && row + 1 < block.lines.end {
                    &source[..indent]
                } else {
                    ""
                };
                self.replace(self.selection(), &format!("{eol}{prefix}"), cx);
            }
            return true;
        }
        let Some(column) = DisplayMath::fence_column(source).filter(|_| cursor == source.len())
        else {
            return false;
        };
        if self.code_language.is_some()
            || !self.fence_input_context(snapshot, row).math_fence_delimiter
        {
            return false;
        }
        let rope = &snapshot.rope;
        let next_is_closer = row + 1 < rope.len_lines()
            && DisplayMath::fence_column(&language::line_window(snapshot, row + 1, 0)).is_some();
        let indent = &source[..column];
        let mut insert = format!("{eol}{indent}");
        let caret = self.cursor + insert.chars().count();
        if !next_is_closer {
            insert.push_str(eol);
            insert.push_str(indent);
            insert.push_str("$$");
            if row + 1 == rope.len_lines() {
                // Like a code block, there must be somewhere to move after
                // the closing delimiter, even when starting from EOF.
                insert.push_str(eol);
            }
        }
        self.replace_at(self.cursor..self.cursor, &insert, caret, cx);
        let after = self.buffer.snapshot();
        if self.cursor == caret
            && let Some(block) = DisplayMath::from_fence_lines(&after, row..row + 3)
        {
            self.install_preview_edit(media::PreviewBlock::formula(block), cx);
        }
        true
    }

    pub(crate) fn formula_paint(
        &mut self,
        formula: DisplayMath,
        snapshot: &Snapshot,
        origin: Point<Pixels>,
        width: Pixels,
        theme: &theme::Theme,
    ) -> Option<FormulaPaint> {
        let (source, edit_byte) = formula.source(snapshot)?;
        let font = self.typography.buffer_font_size;
        let color = theme.editor_text;
        let editing = match self.preview_edit_mode_at(formula.lines.start) {
            Some(settings::PreviewEditMode::SourceOnly) => return None,
            Some(settings::PreviewEditMode::SourceAbove) => true,
            None => false,
        };
        let edit = self.preview_edit.as_mut().and_then(|active| match active {
            media::PreviewEdit::Block {
                block: media::PreviewBlock::Formula(edit),
                ..
            } if edit.block == formula => Some(edit),
            _ => None,
        });
        if source.is_empty() {
            if let Some(edit) = edit {
                edit.last_preview = None;
            }
            return None;
        }
        let (image, mode) = match self.formulae.request(&source, font, color) {
            FormulaView::Ready(image) => {
                if let Some(edit) = edit {
                    edit.last_preview = Some((font, color, image.clone()));
                }
                let mode = if editing {
                    Presentation::Live
                } else {
                    Presentation::Collapsed
                };
                (image, mode)
            }
            FormulaView::Pending => {
                let (_, _, image) = edit?
                    .last_preview
                    .as_ref()
                    .filter(|(size, ink, _)| *size == font && *ink == color)?;
                (image.clone(), Presentation::Updating)
            }
            FormulaView::Failed | FormulaView::Unavailable => return None,
        };
        Some(FormulaPaint::new(
            formula.lines,
            edit_byte,
            image,
            origin,
            width,
            mode,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, Presentation};
    use gpui::{MouseButton, TestAppContext, VisualTestContext, px, size};
    use std::time::{Duration, Instant};

    fn draw(visual: &mut VisualTestContext) {
        visual.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn accept_index(editor: &mut Editor) {
        let start = Instant::now();
        loop {
            if let Some(result) = editor.worker.as_ref().unwrap().take_result()
                && editor.accept_display_analysis(result)
            {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "no Markdown index"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[gpui::test]
    fn display_math_draft_takes_precedence_over_markdown_input_and_layout(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| s.preview_edit.triggers.caret = true);
        });
        let source = "Before\n\n$$\nx\n$$\n\nAfter\n";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, source, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(900.), px(700.)));
        editor.update(visual, |editor, cx| {
            accept_index(editor);
            editor.move_cursor(editor.line_end(3), false, cx);
        });
        draw(visual);
        let draft = "\n\n| a | b |\n| --- | --- |\n| c | d |\n\n![[figure.png]]\n\n```mermaid\nflowchart LR\nA-->B\n```";
        visual.simulate_input(draft);
        editor.update(visual, |editor, cx| {
            editor.request_analysis(true);
            accept_index(editor);
            let analysis = editor.analysis.as_ref().unwrap();
            // A real competing parse, not just a table-shaped line.
            assert!(analysis.row(7).unwrap().block.table.is_some());
            assert!(analysis.row(11).unwrap().block.closed_fence);
            let caret = editor.buffer.rope().line_to_char(7) + 3;
            editor.move_cursor(caret, false, cx);
        });
        draw(visual);
        editor.read_with(visual, |editor, _| {
            assert!(editor.cell_at(editor.cursor).is_none());
            assert!(editor.image_at(9).is_none());
            assert!(editor.mermaid_at(11).is_none());
            for (row, expected) in [(7, "| c | d |"), (9, "![[figure.png]]"), (11, "```mermaid")] {
                let item = editor.painted.iter().find(|item| item.row == row).unwrap();
                assert!(item.formula_source);
                assert!(item.table.is_none() && item.image.is_none() && item.diagram.is_none());
                assert_eq!(item.projection.rich.text, expected);
            }
        });
        visual.simulate_input("|");
        visual.simulate_keystrokes("enter");
        assert_eq!(
            editor.read_with(visual, |editor, _| editor.buffer.rope().to_string()),
            format!(
                "Before\n\n$$\nx{}\n$$\n\nAfter\n",
                draft.replace("| c | d |", "| c|\n | d |")
            )
        );
    }

    #[gpui::test]
    fn display_math_vim_visual_delete_keeps_cursors_in_bounds(cx: &mut TestAppContext) {
        use ::vim::Mode;

        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| s.preview_edit.triggers.caret = true);
        });
        let source = "$$\nx + x + x + x + x + x + x + x\ny^2\nz^2\n$$\n";
        for (keys, mode, remaining) in [
            ("v j", Mode::Visual, "$$\n^2\nz^2\n$$\n"),
            ("shift-v j", Mode::VisualLine, "$$\nz^2\n$$\n"),
            ("shift-v j o", Mode::VisualLine, "$$\nz^2\n$$\n"),
        ] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let mut editor = Editor::with_contents(None, source, cx);
                editor.vim.set_mode(Some(Mode::Normal));
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(900.), px(700.)));
            editor.update(visual, |editor, cx| {
                accept_index(editor);
                editor.move_cursor(editor.buffer.rope().line_to_char(1), false, cx);
                assert!(editor.editing_formula_at(1).is_some());
            });
            draw(visual);
            visual.simulate_keystrokes(keys);
            editor.read_with(visual, |editor, _| {
                let rope = editor.buffer.rope();
                let end = if mode == Mode::VisualLine {
                    rope.line_to_char(3)
                } else {
                    rope.line_to_char(2) + 1
                };
                assert_eq!(editor.vim.mode(), Some(mode));
                assert_eq!(editor.selection(), rope.line_to_char(1)..end);
                // The old selection reaches past the end of the shorter
                // document, whichever endpoint is the active one.
                assert!(editor.cursor.max(editor.anchor) > remaining.chars().count());
            });

            visual.simulate_keystrokes("x");
            draw(visual);
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), remaining);
                assert_eq!(editor.vim.mode(), Some(Mode::Normal));
                assert_eq!(editor.cursor, editor.buffer.rope().line_to_char(1));
                assert_eq!(editor.cursor, editor.anchor);
                assert!(editor.editing_formula_at(1).is_some());
            });
            visual.simulate_keystrokes("u");
            assert_eq!(
                editor.read_with(visual, |editor, _| editor.buffer.rope().to_string()),
                source
            );
            visual.simulate_keystrokes("ctrl-r");
            assert_eq!(
                editor.read_with(visual, |editor, _| editor.buffer.rope().to_string()),
                remaining
            );
        }
    }

    #[gpui::test]
    fn inline_math_shares_layout_with_prose_and_table_text(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let source = "# Test\n\n质能：$E=mc^2$，另一项 $x_1$。\n\n| 公式 |\n| ---: |\n| 比值 $\\frac{a}{b}$。 |\n\n`$code$` 和 $\\frac$";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.simulate_resize(size(px(900.), px(700.)));
        editor.update(visual, |e, _| accept_index(e));
        draw(visual);
        for _ in 0..4 {
            editor.update(visual, |e, cx| e.poll_media(cx));
            visual.run_until_parked();
            draw(visual);
        }
        editor.read_with(visual, |e, _| {
            for (row, count) in [(2, 2), (6, 1), (8, 0)] {
                let painted = e.painted.iter().find(|p| p.row == row).unwrap();
                assert_eq!(painted.layout.inline_preview_count(), count, "row {row}");
                for range in painted.projection.inline_math.iter().take(count) {
                    let start = painted.projection.source_to_display(range.start);
                    let end = start + range.len();
                    let left = painted.layout.position(start);
                    let right = painted.layout.position(end);
                    assert!(left.x < right.x && left.y == right.y);
                    assert_eq!(painted.layout.index_at(left), start);
                    assert_eq!(painted.layout.index_at(right), end);
                }
            }
        });
        editor.update(visual, |e, cx| {
            let byte = source.find("\\frac{a}").unwrap();
            e.move_cursor(e.buffer.rope().byte_to_char(byte), false, cx);
        });
        draw(visual);
        editor.read_with(visual, |e, _| {
            let cell = e.painted.iter().find(|p| p.row == 6).unwrap();
            assert!(
                cell.inline_preview_at_byte(e.buffer.rope().char_to_byte(e.cursor))
                    .is_some()
            );
            assert!(e.inline_edit().is_none());
        });
        editor.update(visual, |e, cx| {
            assert!(e.edit_preview_at_caret(settings::PreviewEditTrigger::Enter, cx))
        });
        draw(visual);
        editor.read_with(visual, |e, _| {
            let cell = e.painted.iter().find(|p| p.row == 6).unwrap();
            assert_eq!(cell.layout.inline_preview_count(), 0);
            assert!(cell.projection.rich.text.contains(r"$\frac{a}{b}$"));
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }

    #[gpui::test]
    fn display_math_replaces_only_the_block_and_is_editable_in_place(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| s.preview_edit.triggers.caret = true);
        });
        let source = "前文\n$$\n\\frac{1}{2}\n$$\n\n$$\\frac$$\n\nAfter $x$.\n";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, source, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(900.), px(700.)));
        editor.update(visual, |editor, _| accept_index(editor));
        draw(visual);
        editor.read_with(visual, |editor, _| {
            assert_eq!(
                editor
                    .painted
                    .iter()
                    .find(|row| row.row == 2)
                    .unwrap()
                    .projection
                    .rich
                    .text,
                r"\frac{1}{2}"
            );
        });
        for _ in 0..2 {
            editor.update(visual, |editor, cx| editor.poll_media(cx));
            visual.run_until_parked();
            draw(visual);
        }
        let position = editor.read_with(visual, |editor, _| {
            let row = editor.painted.iter().find(|row| row.row == 1).unwrap();
            let formula = row.formula.as_ref().unwrap();
            assert_eq!(formula.lines, 1..4);
            assert!((formula.bounds.center().x - formula.image_bounds.center().x).abs() < px(0.01));
            assert!(editor.painted.iter().all(|row| !matches!(row.row, 2 | 3)));
            let invalid = editor.painted.iter().find(|row| row.row == 5).unwrap();
            assert!(invalid.formula.is_none());
            assert_eq!(invalid.projection.rich.text, r"$$\frac$$");
            assert_eq!(
                editor
                    .painted
                    .iter()
                    .find(|row| row.row == 7)
                    .unwrap()
                    .projection
                    .rich
                    .text,
                "After $x$."
            );
            assert_eq!(editor.buffer.rope().to_string(), source);
            formula.image_bounds.center()
        });

        visual.simulate_mouse_down(position, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(position, MouseButton::Left, Default::default());
        draw(visual);
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.cursor, editor.buffer.rope().line_to_char(2));
            let footer = editor.painted.iter().find(|row| row.row == 3).unwrap();
            let preview = footer.formula.as_ref().unwrap();
            assert!(!preview.collapsed());
            assert!(preview.bounds.top() >= footer.origin.y + footer.layout.height());
            assert_eq!(
                editor
                    .painted
                    .iter()
                    .find(|row| row.row == 2)
                    .unwrap()
                    .projection
                    .rich
                    .text,
                r"\frac{1}{2}"
            );
        });
        editor.update(visual, |editor, cx| {
            let after = editor.buffer.rope().line_to_char(7);
            editor.move_cursor(after, false, cx);
        });
        draw(visual);
        editor.read_with(visual, |editor, _| {
            assert!(editor.painted.iter().any(|row| row.formula.is_some()));
            assert_eq!(editor.buffer.rope().to_string(), source);
            assert!(!editor.is_dirty());
        });

        editor.update(visual, |editor, cx| {
            editor.source_mode = true;
            cx.notify();
        });
        draw(visual);
        editor.read_with(visual, |editor, _| {
            assert!(editor.painted.iter().all(|row| row.formula.is_none()));
            assert_eq!(
                editor
                    .painted
                    .iter()
                    .find(|row| row.row == 1)
                    .unwrap()
                    .projection
                    .rich
                    .text,
                "$$"
            );
        });
    }

    #[gpui::test]
    fn display_math_enter_pairs_delimiters_and_updates_the_live_preview(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::empty(cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(900.), px(700.)));
        visual.simulate_input("$$");
        visual.simulate_keystrokes("enter");
        draw(visual);
        editor.read_with(visual, |editor, _| {
            let rope = editor.buffer.rope();
            assert_eq!(rope.to_string(), "$$\n\n$$\n");
            assert_eq!(editor.cursor, rope.line_to_char(1));
            assert!(editor.editing_formula_at(1).is_some());
            assert!(editor.painted.iter().all(|row| row.formula.is_none()));
        });
        visual.simulate_input(r"\frac{1}{2}");
        draw(visual);
        editor.update(visual, |editor, cx| editor.poll_media(cx));
        visual.run_until_parked();
        draw(visual);
        let first_image = editor.read_with(visual, |editor, _| {
            let preview = editor
                .painted
                .iter()
                .find_map(|row| row.formula.as_ref())
                .unwrap();
            assert!(matches!(preview.mode, Presentation::Live));
            preview.image.image.id
        });
        visual.simulate_input(r"+\frac");
        draw(visual);
        editor.read_with(visual, |editor, _| {
            let preview = editor
                .painted
                .iter()
                .find_map(|row| row.formula.as_ref())
                .unwrap();
            assert!(matches!(preview.mode, Presentation::Updating));
            assert_eq!(preview.image.image.id, first_image);
        });
        editor.update(visual, |editor, cx| editor.poll_media(cx));
        visual.run_until_parked();
        draw(visual);
        editor.read_with(visual, |editor, _| {
            // A failed result is no longer waiting. Don't keep a stale
            // equation visible as though a newer image will still arrive.
            assert!(editor.painted.iter().all(|row| row.formula.is_none()));
            assert!(editor.painted.iter().any(|row| row.formula_source));
        });
        visual.simulate_input("{3}{4}");
        draw(visual);
        editor.update(visual, |editor, cx| editor.poll_media(cx));
        visual.run_until_parked();
        draw(visual);
        let current_image = editor.read_with(visual, |editor, _| {
            let preview = editor
                .painted
                .iter()
                .find_map(|row| row.formula.as_ref())
                .unwrap();
            assert!(matches!(preview.mode, Presentation::Live));
            assert_ne!(preview.image.image.id, first_image);
            preview.image.image.id
        });
        visual.simulate_keystrokes("down down");
        draw(visual);
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 3);
            assert!(editor.editing_formula_at(1).is_none());
            let preview = editor.painted[0].formula.as_ref().unwrap();
            assert!(preview.collapsed());
            assert_eq!(preview.image.image.id, current_image);
        });
    }

    #[gpui::test]
    fn repairing_visible_formula_source_keeps_it_open(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, "Before\n\n$$\\frac$$\n\nAfter\n", cx);
            window.focus(&editor.focus, cx);
            editor
        });
        editor.update(visual, |editor, _| accept_index(editor));
        draw(visual);
        editor.update(visual, |editor, cx| editor.poll_media(cx));
        visual.run_until_parked();
        draw(visual);
        editor.update(visual, |editor, cx| {
            assert!(editor.painted.iter().all(|row| row.formula.is_none()));
            let math = editor.buffer.rope().line_to_char(2);
            editor.move_cursor(math + r"$$\frac".len(), false, cx);
            assert!(editor.editing_formula_at(2).is_none());
        });
        visual.simulate_input("{1}{2}");
        draw(visual);
        editor.update(visual, |editor, cx| editor.poll_media(cx));
        visual.run_until_parked();
        draw(visual);
        editor.read_with(visual, |editor, _| {
            let row = editor.painted.iter().find(|row| row.row == 2).unwrap();
            assert_eq!(row.projection.rich.text, r"$$\frac{1}{2}$$");
            assert!(!row.formula.as_ref().unwrap().collapsed());
        });
        visual.simulate_keystrokes("down");
        draw(visual);
        editor.read_with(visual, |editor, _| {
            assert!(editor.editing_formula_at(2).is_none());
            let row = editor.painted.iter().find(|row| row.row == 2).unwrap();
            assert!(row.formula.as_ref().unwrap().collapsed());
        });
    }

    #[gpui::test]
    fn display_math_keeps_its_outer_spacing_when_opened_for_editing(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| {
                let style = s.theme_style_override(theme::LIGHT_NAME);
                style.formula_margin = Some(27);
                style.paragraph_margin = Some(4);
            });
        });
        let source = "Before\n\n$$\nx^2\n$$\n\nAfter";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, source, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(900.), px(700.)));
        editor.update(visual, |editor, _| accept_index(editor));
        draw(visual);
        editor.update(visual, |editor, cx| editor.poll_media(cx));
        visual.run_until_parked();
        draw(visual);
        let check = |editor: &Editor, live: bool| {
            let row = |n| editor.painted.iter().find(|r| r.row == n).unwrap();
            let preview = row(if live { 4 } else { 2 }).formula.as_ref().unwrap();
            assert_eq!(preview.collapsed(), !live);
            assert_eq!(row(2).bounds.top() - row(0).bounds.bottom(), px(27.));
            assert_eq!(row(6).bounds.top() - preview.bounds.bottom(), px(27.));
            assert_eq!(editor.buffer.rope().to_string(), source);
        };
        editor.read_with(visual, |editor, _| check(editor, false));
        editor.update(visual, |editor, cx| {
            editor.move_cursor(editor.buffer.rope().line_to_char(2), false, cx);
        });
        visual.simulate_keystrokes("enter");
        draw(visual);
        editor.read_with(visual, |editor, _| check(editor, true));
    }

    #[gpui::test]
    fn display_math_outside_the_edited_row_does_not_flash_back_to_source(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "before\n\n$$\nx^2\n$$\n\nafter\n";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.simulate_resize(size(px(900.), px(700.)));
        editor.update(visual, |editor, _| accept_index(editor));
        draw(visual);
        editor.update(visual, |editor, cx| editor.poll_media(cx));
        visual.run_until_parked();
        draw(visual);
        let picture = |editor: &Editor| {
            let preview = editor
                .painted
                .iter()
                .find_map(|row| row.formula.as_ref())
                .unwrap();
            assert!(preview.collapsed());
            preview.image.image.id
        };
        let original = editor.read_with(visual, |editor, _| picture(editor));
        // Assert on the immediate display revision, not only after the
        // worker has had time to replace the rebase with a fresh analysis.
        for (target, input) in [("after", "!"), ("before", "\nmore prose")] {
            editor.update(visual, |editor, cx| {
                let text = editor.buffer.rope().to_string();
                let end = editor
                    .buffer
                    .rope()
                    .byte_to_char(text.find(target).unwrap() + target.len());
                editor.move_cursor(end, false, cx);
                editor.insert_text(input, cx);
                assert_ne!(
                    editor.analysis.as_ref().unwrap().revision,
                    editor.buffer.snapshot().revision
                );
            });
            draw(visual);
            assert_eq!(
                editor.read_with(visual, |editor, _| picture(editor)),
                original
            );
        }
    }

    #[gpui::test]
    fn display_math_enter_only_pairs_verified_markdown_and_is_one_undo(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (source, paired, source_mode) in [
            ("before\r\n\r\n$$", true, false),
            ("$$", false, true),
            ("```\n$$\n```\n", false, false),
            ("<pre>\n$$\n</pre>\n", false, false),
            ("- a list\n  $$\n", false, false),
        ] {
            let (editor, visual) =
                cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
            editor.update(visual, |editor, cx| {
                let byte = source.find("$$").unwrap() + 2;
                let caret = editor.buffer.rope().byte_to_char(byte);
                editor.source_mode = source_mode;
                editor.move_cursor(caret, false, cx);
                editor.insert_newline(cx);
                let actual = editor.buffer.rope().to_string();
                if paired {
                    assert_eq!(actual, "before\r\n\r\n$$\r\n\r\n$$\r\n");
                    assert_eq!(editor.buffer.rope().char_to_line(editor.cursor), 3);
                } else {
                    assert_eq!(actual.matches("$$").count(), 1, "{actual:?}");
                }
                assert!(editor.history_step(false, false, cx));
                assert_eq!(editor.buffer.rope().to_string(), source);
            });
        }
    }
}
