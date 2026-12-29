//! Multiline native text editing. UTF-16 belongs only at the platform IME boundary.
use super::*;
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone)]
struct State {
    text: String,
    align: TextAlign,
    vertical_align: drawing::VerticalAlign,
    anchor: usize,
    cursor: usize,
}

/// Derived, never a second editable document. Rebuild only when the input or
/// immutable source snapshot changes, not on hover, caret movement or repaint.
struct TextLayout {
    source: Arc<Scene>,
    input: Element,
    scene: Scene,
}

pub(crate) struct TextEdit {
    pub element: Element,
    pub(crate) markdown: Option<std::rc::Rc<dyn crate::markdown::MarkdownContent>>,
    pub(crate) markdown_focus_pending: bool,
    original: Option<Element>,
    pub(crate) sticky_background: Option<String>,
    sticky_ink: Option<String>,
    pub anchor: usize,
    pub cursor: usize,
    initial_caret: Option<Point<Pixels>>,
    marked: Option<Range<usize>>,
    composition: Option<State>,
    undo: Vec<State>,
    redo: Vec<State>,
    lines: Vec<ShapedRow>,
    line_height: Pixels,
    layout: Option<TextLayout>,
}

impl TextEdit {
    pub(crate) fn composing(&self, cx: &App) -> bool {
        self.marked.is_some()
            || self
                .markdown
                .as_ref()
                .is_some_and(|content| content.composing(cx))
    }

    pub(crate) fn set_sticky_ink(&mut self, ink: Option<String>) {
        self.sticky_ink = ink;
        self.layout = None;
    }

    pub(crate) fn set_sticky_background(&mut self, background: Option<String>) {
        self.sticky_background = background;
        self.layout = None;
    }

    fn layout_scene(&self, source: &Scene, window: &Window, keep_empty: bool) -> Scene {
        let mut scene = source.clone();
        let mut input = self.element.clone();
        let ElementKind::Text(text) = &mut input.kind else {
            unreachable!();
        };
        if let Some(markdown) = &self.markdown {
            text.text = markdown.source();
            text.wrapped_text = None;
        }
        let empty = text.text.is_empty();
        if let Some(id) = &text.container_id
            && let Some(note) = scene.elements.iter_mut().find(|e| &e.id == id)
            && let ElementKind::StickyNote {
                base_height,
                empty_font,
            } = &mut note.kind
        {
            if let Some(color) = &self.sticky_background {
                note.style.background_color.clone_from(color);
            }
            if let Some(color) = &self.sticky_ink {
                note.style.stroke_color.clone_from(color);
            }
            if !keep_empty {
                // Keep one source of truth: the paper only holds the font
                // until there is a label to carry it.
                let font = sticky_note::label_font(text);
                *empty_font = (empty && font != sticky_note::DEFAULT_FONT).then_some(font);
                if empty {
                    note.geometry.height = base_height.max(75.);
                }
            }
        }
        if !keep_empty && empty {
            scene.elements.retain(|e| e.id != self.element.id);
        } else if let Some(element) = scene.elements.iter_mut().find(|e| e.id == self.element.id) {
            *element = input;
        } else {
            scene.elements.push(input);
        }
        render::layout_labels(
            &mut scene,
            &HashSet::from([self.element.id.clone()]),
            self.markdown.is_some(),
            window,
        );
        drawing::relations::sync_after(source, &mut scene);
        drawing::frames::reconcile(source, &mut scene);
        scene
    }

    pub(crate) fn prepare_layout(&mut self, source: Arc<Scene>, window: &Window) {
        if self.layout.as_ref().is_some_and(|layout| {
            Arc::ptr_eq(&layout.source, &source) && layout.input == self.element
        }) {
            return;
        }
        // An empty draft still needs a centered caret, but commit removes it.
        let scene = self.layout_scene(&source, window, true);
        self.layout = Some(TextLayout {
            source,
            input: self.element.clone(),
            scene,
        });
    }

    pub(crate) fn preview_scene(&self) -> Option<&Scene> {
        self.layout.as_ref().map(|layout| &layout.scene)
    }

    /// Materialize the draft identically for committing and session recovery.
    pub(crate) fn committed_scene(&self, source: &Scene, window: &Window) -> Scene {
        let mut scene = self.layout_scene(source, window, false);
        // As in Document::commit, array order wins over imported fractional indices.
        for element in &mut scene.elements {
            element.metadata.index = None;
        }
        scene
    }

    fn value(&self) -> &str {
        match &self.element.kind {
            ElementKind::Text(text) => &text.text,
            _ => unreachable!(),
        }
    }
    fn state(&self) -> State {
        let ElementKind::Text(text) = &self.element.kind else {
            unreachable!()
        };
        State {
            text: self.value().to_owned(),
            align: text.align,
            vertical_align: text.vertical_align,
            anchor: self.anchor,
            cursor: self.cursor,
        }
    }
    fn restore(&mut self, state: State) {
        if let ElementKind::Text(text) = &mut self.element.kind {
            text.text = state.text;
            text.align = state.align;
            text.vertical_align = state.vertical_align;
        }
        self.anchor = state.anchor;
        self.cursor = state.cursor;
        self.marked = None;
    }
    pub fn changed(&self, source: &Scene) -> bool {
        if self.sticky_background.is_some() || self.sticky_ink.is_some() {
            return true;
        }
        let ElementKind::Text(current) = &self.element.kind else {
            return false;
        };
        let markdown = self.markdown.as_ref().map(|content| content.source());
        let value = markdown.as_deref().unwrap_or(&current.text);
        let Some(original) = &self.original else {
            return !value.is_empty()
                || sticky_note::owner(&self.element, source)
                    .and_then(sticky_note::empty_font)
                    .is_some_and(|font| sticky_note::label_font(current) != font);
        };
        original.style.stroke_color != self.element.style.stroke_color
            || original.style.opacity != self.element.style.opacity
            || matches!(&original.kind, ElementKind::Text(text) if text.text != value
                || text.align != current.align || text.vertical_align != current.vertical_align
                || text.font_size != current.font_size
                || text.options.base_font_size != current.options.base_font_size
                || text.options.fixed_font_size != current.options.fixed_font_size)
    }
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
    fn remember(&mut self, before: State) {
        let ElementKind::Text(current) = &self.element.kind else {
            unreachable!()
        };
        if before.text == current.text
            && before.align == current.align
            && before.vertical_align == current.vertical_align
        {
            return;
        }
        self.redo.clear();
        self.undo.push(before);
        if self.undo.len() > 128 {
            self.undo.remove(0);
        }
    }
    pub(crate) fn change_alignment(
        &mut self,
        align: Option<TextAlign>,
        vertical: Option<drawing::VerticalAlign>,
    ) {
        let before = self.state();
        if let ElementKind::Text(text) = &mut self.element.kind {
            if let Some(value) = align {
                text.align = value;
            }
            if let Some(value) = vertical {
                text.vertical_align = value;
            }
        }
        self.remember(before);
    }

    pub fn finish_composition(&mut self) {
        if let Some(before) = self.composition.take() {
            self.remember(before);
        }
        self.marked = None;
    }
    fn replace(&mut self, range: Range<usize>, value: &str) -> bool {
        let value = Text::normalize_input(value);
        let before = self.composition.is_none().then(|| self.state());
        if let ElementKind::Text(text) = &mut self.element.kind {
            text.text.replace_range(range.clone(), &value);
        }
        self.cursor = range.start + value.len();
        self.anchor = self.cursor;
        self.marked = None;
        if let Some(before) = before {
            self.remember(before);
        }
        true
    }
    fn bytes(&self, range: Range<usize>) -> Range<usize> {
        utf16_to_byte(self.value(), range.start)..utf16_to_byte(self.value(), range.end)
    }
    fn utf16(&self, range: Range<usize>) -> Range<usize> {
        self.value()[..range.start].encode_utf16().count()
            ..self.value()[..range.end].encode_utf16().count()
    }
    pub(super) fn pointer_range(
        &self,
        position: Point<Pixels>,
        clicks: usize,
        dragging: bool,
    ) -> Option<Range<usize>> {
        let (row, origin, line) = if dragging {
            closest_row(&self.lines, self.line_height, position)
        } else {
            self.lines.iter().find(|(_, origin, line)| {
                Bounds::new(*origin, size(line.width.max(px(16.)), self.line_height))
                    .contains(&position)
            })
        }?;
        let x = position.x - origin.x;
        if clicks < 2 {
            let byte = row.start + line.closest_index_for_x(x);
            return Some(byte..byte);
        }
        // Soft wraps don't split words or logical lines. Use the glyph under
        // the pointer rather than the nearest insertion point (next word).
        let value = self.value();
        let start = value.get(..row.start)?.rfind('\n').map_or(0, |i| i + 1);
        let newline = value.get(row.end..)?.find('\n').map(|i| row.end + i);
        if clicks >= 3 {
            return Some(start..newline.map_or(value.len(), |i| i + 1));
        }
        let byte = row.start + line.index_for_x(x).unwrap_or(row.len().saturating_sub(1));
        let word = text::word_range(&value[start..newline.unwrap_or(value.len())], byte - start);
        Some(start + word.start..start + word.end)
    }
    fn vertical_cursor(&self, down: bool, select: bool) -> usize {
        let Some(row) = self
            .lines
            .iter()
            .rposition(|(range, _, _)| (range.start..=range.end).contains(&self.cursor))
        else {
            return self.cursor;
        };
        let (range, origin, line) = &self.lines[row];
        let next = if down {
            self.lines.get(row + 1)
        } else {
            row.checked_sub(1).map(|i| &self.lines[i])
        };
        if let Some((next_range, next_origin, next_line)) = next {
            let x = origin.x + line.x_for_index(self.cursor - range.start);
            next_range.start + next_line.closest_index_for_x(x - next_origin.x)
        } else if select && down {
            self.value().len()
        } else if select {
            0
        } else {
            self.cursor
        }
    }
    pub fn closest_index(&self, position: Point<Pixels>) -> Option<usize> {
        closest_index(&self.lines, self.line_height, position)
    }
    pub fn paint(
        &mut self,
        view: Viewport,
        bounds: Bounds<Pixels>,
        opacity: Option<f64>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let element = self
            .layout
            .as_ref()
            .and_then(|layout| {
                layout
                    .scene
                    .elements
                    .iter()
                    .find(|e| e.id == self.element.id)
            })
            .unwrap_or(&self.element);
        let ElementKind::Text(text) = &element.kind else {
            return;
        };
        self.line_height = shape_lines(element, view, bounds, opacity, window, &mut self.lines);
        if let Some(position) = self.initial_caret.take()
            && let Some(original) = &self.original
        {
            // Map against the text that was visible before editing, including
            // a rotated label and any stored soft wraps.
            let local = drawing::geometry::rotate_point(
                view.to_scene(position, bounds),
                drawing::geometry::center(original),
                -original.angle,
            );
            let position = view.to_screen(local, bounds);
            let mut lines = Vec::new();
            let height = shape_lines(original, view, bounds, None, window, &mut lines);
            if let Some(index) =
                closest_index(&lines, height, position).or_else(|| self.closest_index(position))
            {
                self.cursor = index;
                self.anchor = index;
            }
        }
        // A soft break has one source offset shared by two rows. Use downstream
        // affinity consistently for caret paint, keyboard movement and IME bounds.
        let caret_row = self
            .lines
            .iter()
            .rposition(|(range, _, _)| (range.start..=range.end).contains(&self.cursor));
        for (i, (range, origin, line)) in self.lines.iter().enumerate() {
            let start = range.start;
            let end = range.end;
            let origin = *origin;
            let selection = self.selection();
            let a = selection.start.max(start).min(end);
            let b = selection.end.max(start).min(end);
            if a < b {
                let left = line.x_for_index(a - start);
                let right = line.x_for_index(b - start);
                window.paint_quad(fill(
                    Bounds::new(
                        origin + point(left, px(0.)),
                        size(right - left, self.line_height),
                    ),
                    rgba(0x4c82f755),
                ));
            }
            let _ = line.paint(
                render::text_paint_origin(line, text.font_family, origin, self.line_height),
                self.line_height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
            if caret_row == Some(i) {
                window.paint_quad(fill(
                    Bounds::new(
                        origin + point(line.x_for_index(self.cursor - start), px(0.)),
                        size(px(1.5), self.line_height),
                    ),
                    rgb(0x1971c2),
                ));
            }
            if let Some(marked) = &self.marked {
                let a = marked.start.max(start).min(end);
                let b = marked.end.max(start).min(end);
                if a < b {
                    let left = line.x_for_index(a - start);
                    let right = line.x_for_index(b - start);
                    window.paint_quad(fill(
                        Bounds::new(
                            origin + point(left, self.line_height - px(1.)),
                            size(right - left, px(1.)),
                        ),
                        rgb(0x1971c2),
                    ));
                }
            }
        }
    }
}

type ShapedRow = (Range<usize>, Point<Pixels>, ShapedLine);

fn closest_row(lines: &[ShapedRow], height: Pixels, position: Point<Pixels>) -> Option<&ShapedRow> {
    lines.iter().min_by(|a, b| {
        let distance = |origin: Point<Pixels>| f32::from(position.y - origin.y - height / 2.).abs();
        distance(a.1).total_cmp(&distance(b.1))
    })
}

fn closest_index(lines: &[ShapedRow], height: Pixels, position: Point<Pixels>) -> Option<usize> {
    let (range, origin, line) = closest_row(lines, height, position)?;
    Some((range.start + line.closest_index_for_x(position.x - origin.x)).min(range.end))
}

fn shape_lines(
    element: &Element,
    view: Viewport,
    bounds: Bounds<Pixels>,
    opacity: Option<f64>,
    window: &Window,
    lines: &mut Vec<ShapedRow>,
) -> Pixels {
    let ElementKind::Text(text) = &element.kind else {
        unreachable!()
    };
    let height = px((text.font_size * text.line_height() * view.zoom) as f32);
    let origin = view.to_screen([element.geometry.x, element.geometry.y], bounds);
    let color = render::color(
        &element.style.stroke_color,
        opacity.unwrap_or(element.style.opacity),
    );
    lines.clear();
    let ranges = source_line_ranges(&text.text, text.displayed());
    for (row, (range, value)) in ranges
        .into_iter()
        .zip(text.displayed().split('\n'))
        .enumerate()
    {
        // Imported projections need not consist solely of soft breaks.
        if text.text.get(range.clone()) != Some(value) {
            lines.clear();
            break;
        }
        let line = render::shape(
            value,
            text.font_family,
            (text.font_size * view.zoom) as f32,
            color,
            window,
        );
        let spare = px((element.geometry.width * view.zoom) as f32) - line.width;
        let x = match text.align {
            TextAlign::Left => px(0.),
            TextAlign::Center => spare / 2.,
            TextAlign::Right => spare,
        };
        lines.push((range, origin + point(x, height * row as f32), line));
    }
    height
}

/// Native reflow inserts soft newlines but preserves every source character.
/// Line ranges stay in original UTF-8 bytes: copying, undo and the UTF-16 IME
/// boundary must never see generated breaks as user input.
fn source_line_ranges(source: &str, displayed: &str) -> Vec<Range<usize>> {
    let mut start = 0;
    displayed
        .split('\n')
        .map(|line| {
            let end = start + line.len();
            let range = start..end;
            start = end + usize::from(source.as_bytes().get(end) == Some(&b'\n'));
            range
        })
        .collect()
}

pub(crate) fn utf16_to_byte(text: &str, position: usize) -> usize {
    let mut count = 0;
    for (byte, ch) in text.char_indices() {
        if count + ch.len_utf16() > position {
            return byte;
        }
        count += ch.len_utf16();
    }
    text.len()
}

impl DrawingEditor {
    /// Pointer and keyboard entry resolve a bound label through its owner.
    /// `start_text` below only constructs the draft; it does not choose an editor.
    pub(crate) fn edit_text_target(
        &mut self,
        target: Element,
        point: [f64; 2],
        double_click: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        if drawing::relations::locked_units(self.document.scene()).contains(target.id.as_str()) {
            return;
        }
        let container = if target.is_text_container() {
            Some(target.clone())
        } else {
            target.container_id().and_then(|id| {
                self.document
                    .scene()
                    .elements
                    .iter()
                    .find(|element| element.id == id && element.is_text_container())
                    .cloned()
            })
        };
        if let Some(container) = container {
            let sticky = matches!(container.kind, ElementKind::StickyNote { .. });
            self.start_bound_text(container, point, cx);
            if sticky
                && let Some(position) = double_click
                && let Some(edit) = &mut self.text
            {
                if let Some(markdown) = &edit.markdown {
                    markdown.place_initial_caret(position, cx);
                } else {
                    edit.initial_caret = Some(position);
                }
            }
        } else if matches!(target.kind, ElementKind::Text(_)) {
            self.start_text(Some(target), point, cx);
        }
    }

    pub(crate) fn start_text(
        &mut self,
        original: Option<Element>,
        point: [f64; 2],
        cx: &mut Context<Self>,
    ) {
        self.path_edit = None;
        let mut element = original.clone().unwrap_or_else(|| {
            let mut e = Element::new(
                new_id(),
                Geometry {
                    x: point[0],
                    y: point[1],
                    width: 1.,
                    height: self.font_size * drawing::FontFamily::default().line_height(),
                },
                ElementKind::Text(Text {
                    text: String::new(),
                    font_family: Default::default(),
                    font_size: self.font_size,
                    align: self.align,
                    container_id: None,
                    wrapped_text: None,
                    vertical_align: drawing::VerticalAlign::Top,
                    label_position: None,
                    options: Default::default(),
                }),
            );
            e.style = self.style.clone();
            e.style.background_color = "transparent".into();
            e.style.roundness = None;
            e.style.roughness = 0.;
            e.style.stroke_style = drawing::StrokeStyle::Solid;
            e
        });
        if let ElementKind::Text(text) = &mut element.kind {
            // The native input overlay edits original text, not generated soft breaks.
            text.wrapped_text = None;
        }
        let cursor = match &element.kind {
            ElementKind::Text(t) => t.text.len(),
            _ => return,
        };
        self.set_selection(HashSet::from([element.id.clone()]));
        self.text = Some(TextEdit {
            element,
            markdown: None,
            markdown_focus_pending: false,
            original,
            sticky_background: None,
            sticky_ink: None,
            anchor: cursor,
            cursor,
            initial_caret: None,
            marked: None,
            composition: None,
            undo: Vec::new(),
            redo: Vec::new(),
            lines: Vec::new(),
            line_height: px(25.),
            layout: None,
        });
        cx.notify();
    }

    pub(crate) fn start_bound_text(
        &mut self,
        container: Element,
        point: [f64; 2],
        cx: &mut Context<Self>,
    ) {
        let existing = drawing::relations::label(self.document.scene(), &container.id).cloned();
        self.start_text(existing, point, cx);
        let empty_font = sticky_note::empty_font(&container);
        let sticky = empty_font.is_some();
        let markdown = sticky && crate::markdown::enabled(cx);
        if let Some(edit) = &mut self.text {
            if let ElementKind::Text(text) = &mut edit.element.kind {
                text.container_id = Some(container.id.clone());
                if edit.original.is_none() {
                    text.align = TextAlign::Center;
                    text.vertical_align = drawing::VerticalAlign::Middle;
                    if let Some(font) = empty_font {
                        text.font_size = font.size;
                        text.options.base_font_size = Some(font.size);
                        text.options.fixed_font_size = font.fixed;
                        if markdown {
                            text.align = TextAlign::Left;
                            text.vertical_align = drawing::VerticalAlign::Top;
                        }
                        edit.element.style.stroke_color =
                            sticky_note::ink(&container.style.stroke_color).into();
                    }
                }
            }
            edit.element.group_ids = container.group_ids;
            edit.element.angle = container.angle;
            if let ElementKind::Text(text) = &edit.element.kind
                && markdown
            {
                edit.markdown =
                    self.markdown
                        .begin_edit(&edit.element.id, &text.text, self.path.clone(), cx);
                edit.markdown_focus_pending = edit.markdown.is_some();
            }
            if sticky && let Some(&offset) = self.sticky_carets.get(&edit.element.id) {
                if let Some(markdown) = &edit.markdown {
                    markdown.restore_caret(offset, cx);
                } else {
                    edit.cursor = edit.value().floor_char_boundary(offset);
                    edit.anchor = edit.cursor;
                }
            }
        }
    }

    pub(crate) fn finish_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut edit) = self.text.take() else {
            return;
        };
        if edit
            .markdown
            .as_ref()
            .is_some_and(|markdown| markdown.busy(cx))
        {
            self.text = Some(edit);
            self.error = Some(i18n::t!("drawing.markdown_busy").into());
            cx.notify();
            return;
        }
        if let Some(markdown) = &edit.markdown {
            if let ElementKind::Text(text) = &edit.element.kind {
                markdown.set_font_size(text.options.base_font_size.unwrap_or(text.font_size), cx);
            }
            let width = edit
                .element
                .container_id()
                .and_then(|id| self.document.scene().elements.iter().find(|e| e.id == id))
                .map_or(218., |e| drawing::relations::text_area(e).width);
            edit.element.geometry.height = markdown.height(width, window, cx);
        }
        edit.finish_composition();
        if edit.changed(self.document.scene())
            && !self.commit_prepared(edit.committed_scene(self.document.scene(), window), cx)
        {
            // Failed validation must not discard the text the user just entered.
            self.text = Some(edit);
            return;
        }
        if self.tool == Tool::DrawToShape {
            self.set_selection(HashSet::new());
        } else {
            self.finish_creation();
            // Empty new labels have no scene ID. Keep their owner selected, and
            // never leave a deleted/empty standalone draft as a phantom selection.
            let target = edit.element.container_id().unwrap_or(&edit.element.id);
            let selected = self
                .document
                .scene()
                .elements
                .iter()
                .filter(|element| element.id == target)
                .map(|element| element.id.clone())
                .collect();
            self.set_selection(drawing::relations::selection(
                self.document.scene(),
                &selected,
            ));
        }
        let has_label = self
            .document
            .scene()
            .elements
            .iter()
            .any(|element| element.id == edit.element.id);
        if has_label && sticky_note::owner(&edit.element, self.document.scene()).is_some() {
            let offset = edit
                .markdown
                .as_ref()
                .map_or(edit.cursor, |markdown| markdown.caret_offset(cx));
            self.sticky_carets.insert(edit.element.id.clone(), offset);
        }
        if let Some(markdown) = edit.markdown {
            // Keep the parsed/highlighted document warm as the canvas takes
            // over from the mounted editor. Deleted labels need no cache.
            if has_label {
                self.markdown
                    .end_edit(edit.element.id, self.path.clone(), markdown, cx);
            }
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn text_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let command = key.modifiers.control || key.modifiers.platform;
        if let Some(markdown) = self.text.as_ref().and_then(|edit| edit.markdown.as_ref())
            && (markdown.composing(cx) || !(key.key == "escape" || (key.key == "enter" && command)))
        {
            return;
        }
        // The platform IME owns Escape/Enter until composition ends.
        if self.text.as_ref().is_some_and(|edit| edit.marked.is_some()) && !command {
            return;
        }
        if key.key == "escape" || (key.key == "enter" && command) {
            self.gesture = None;
            self.finish_text(window, cx);
            if key.key == "escape" && self.text.is_none() && self.tool != Tool::DrawToShape {
                self.tool = Tool::Select;
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let Some(edit) = &mut self.text else { return };
        let selection = edit.selection();
        match key.key.as_str() {
            "a" if command => {
                edit.anchor = 0;
                edit.cursor = edit.value().len();
            }
            "c" | "x" if command => {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    edit.value()[selection.clone()].to_owned(),
                ));
                if key.key == "x" {
                    edit.replace(selection, "");
                }
            }
            "v" if command => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    edit.replace(selection, &text);
                }
            }
            "z" | "y" if command => {
                edit.finish_composition();
                let state = edit.state();
                let next = if key.key == "y" || key.modifiers.shift {
                    edit.redo.pop().inspect(|_| edit.undo.push(state))
                } else {
                    edit.undo.pop().inspect(|_| edit.redo.push(state))
                };
                if let Some(next) = next {
                    edit.restore(next);
                }
            }
            "enter" => {
                edit.replace(selection, "\n");
            }
            "tab" => {
                edit.replace(selection, "    ");
            }
            "backspace" | "delete" => {
                let range = if !selection.is_empty() {
                    selection
                } else if key.key == "backspace" {
                    edit.value()[..edit.cursor]
                        .grapheme_indices(true)
                        .next_back()
                        .map_or(0, |(i, _)| i)..edit.cursor
                } else {
                    edit.cursor
                        ..edit.value()[edit.cursor..]
                            .graphemes(true)
                            .next()
                            .map_or(edit.cursor, |g| edit.cursor + g.len())
                };
                edit.replace(range, "");
            }
            "left" | "right" | "home" | "end" | "up" | "down" => {
                edit.finish_composition();
                let previous = edit.value()[..edit.cursor]
                    .grapheme_indices(true)
                    .next_back()
                    .map_or(0, |(i, _)| i);
                let next = edit.value()[edit.cursor..]
                    .graphemes(true)
                    .next()
                    .map_or(edit.cursor, |g| edit.cursor + g.len());
                let start = edit.value()[..edit.cursor].rfind('\n').map_or(0, |i| i + 1);
                let end = edit.value()[edit.cursor..]
                    .find('\n')
                    .map_or(edit.value().len(), |i| edit.cursor + i);
                edit.cursor = match key.key.as_str() {
                    "left" if !key.modifiers.shift && !selection.is_empty() => selection.start,
                    "right" if !key.modifiers.shift && !selection.is_empty() => selection.end,
                    "left" => previous,
                    "right" => next,
                    "home" => {
                        if command {
                            0
                        } else {
                            start
                        }
                    }
                    "end" => {
                        if command {
                            edit.value().len()
                        } else {
                            end
                        }
                    }
                    _ => edit.vertical_cursor(key.key == "down", key.modifiers.shift),
                };
                if !key.modifiers.shift {
                    edit.anchor = edit.cursor;
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl EntityInputHandler for DrawingEditor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let edit = self.text.as_ref()?;
        let range = edit.bytes(range);
        *actual = Some(edit.utf16(range.clone()));
        Some(edit.value()[range].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let edit = self.text.as_ref()?;
        Some(UTF16Selection {
            range: edit.utf16(edit.selection()),
            reversed: edit.cursor < edit.anchor,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let edit = self.text.as_ref()?;
        edit.marked.clone().map(|r| edit.utf16(r))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = &mut self.text {
            edit.finish_composition();
        }
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        value: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(edit) = &mut self.text {
            let range = range
                .map(|r| edit.bytes(r))
                .or(edit.marked.clone())
                .unwrap_or_else(|| edit.selection());
            edit.replace(range, value);
            edit.finish_composition();
        }
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        value: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(edit) = &mut self.text {
            let range = range
                .map(|r| edit.bytes(r))
                .or(edit.marked.clone())
                .unwrap_or_else(|| edit.selection());
            if edit.composition.is_none() {
                edit.composition = Some(edit.state());
            }
            let start = range.start;
            if !edit.replace(range, value) {
                return;
            }
            let end = edit.cursor;
            edit.marked = Some(start..end);
            if let Some(range) = selection {
                let anchor = start + utf16_to_byte(&edit.value()[start..end], range.start);
                let cursor = start + utf16_to_byte(&edit.value()[start..end], range.end);
                edit.anchor = anchor;
                edit.cursor = cursor;
            }
        }
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let edit = self.text.as_ref()?;
        let bytes = edit.bytes(range);
        let (range, origin, line) = edit
            .lines
            .iter()
            .rfind(|(range, _, _)| (range.start..=range.end).contains(&bytes.start))?;
        let x = line.x_for_index(bytes.start - range.start);
        let end = line.x_for_index(bytes.end.min(range.end) - range.start);
        Some(Bounds::new(
            *origin + point(x, px(0.)),
            size((end - x).max(px(1.)), edit.line_height),
        ))
    }
    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let edit = self.text.as_ref()?;
        Some(
            edit.value()[..edit.closest_index(position)?]
                .encode_utf16()
                .count(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{source_line_ranges, utf16_to_byte};

    #[test]
    fn soft_line_ranges_preserve_utf8_and_hard_newlines() {
        for (source, displayed, expected) in [
            ("", "", std::iter::once(0..0).collect()),
            ("ab", "a\nb", vec![0..1, 1..2]),
            ("a\n\nb\n", "a\n\nb\n", vec![0..1, 2..2, 3..4, 5..5]),
            (
                "中😀 e\u{301}x",
                "中\n😀 \ne\u{301}x",
                vec![0..3, 3..8, 8..12],
            ),
        ] {
            let ranges = source_line_ranges(source, displayed);
            assert_eq!(ranges, expected);
            assert_eq!(
                ranges
                    .into_iter()
                    .map(|r| &source[r])
                    .collect::<Vec<_>>()
                    .join("\n"),
                displayed
            );
        }
    }

    #[test]
    fn utf16_boundary_never_splits_a_scalar() {
        assert_eq!(utf16_to_byte("a🦀中", 2), 1);
        assert_eq!(utf16_to_byte("a🦀中", 3), 5);
        assert_eq!(utf16_to_byte("a🦀中", 99), 8);
    }
}
