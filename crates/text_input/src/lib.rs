//! Single-line and paragraph inputs with local selection, history and IME state.
use gpui::prelude::*;
use gpui::*;
use std::{ops::Range, time::Duration};
use text::Rope;

mod multiline;

/// Menu edits follow the focus chain, including search fields and comment drafts.
#[derive(Clone, Copy, Debug, PartialEq, gpui::Action)]
#[action(namespace = text_input, no_json)]
pub enum Edit {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

const TEXT_HEIGHT: f32 = 20.;

/// Ctrl on Windows/Linux, Option on macOS. Do not treat AltGr or combined
/// command modifiers as word editing.
pub fn word_modifier(key: &Keystroke) -> bool {
    word_modifier_for_platform(key, cfg!(target_os = "macos"))
}

fn word_modifier_for_platform(key: &Keystroke, macos: bool) -> bool {
    !key.modifiers.platform
        && if macos {
            key.modifiers.alt && !key.modifiers.control
        } else {
            key.modifiers.control && !key.modifiers.alt
        }
}

/// The unanimated caret and field bounds in window coordinates. Cursor and
/// anchor are Unicode scalar offsets, not platform UTF-16 offsets.
pub struct CaretLayout {
    pub focus: FocusHandle,
    pub caret: Bounds<Pixels>,
    pub bounds: Bounds<Pixels>,
    pub scroll: Point<Pixels>,
    pub revision: u64,
    pub cursor: usize,
    pub anchor: usize,
    pub composing: bool,
}

#[derive(Clone)]
struct InputState {
    text: Rope,
    anchor: usize,
    cursor: usize,
}

pub struct TextInput {
    pub text: Rope,
    pub focus: FocusHandle,
    anchor: usize,
    cursor: usize,
    marked: Option<Range<usize>>,
    layout: Option<ShapedLine>,
    multiline: Option<multiline::Multiline>,
    origin: Point<Pixels>,
    placeholder: &'static str,
    placeholder_key: Option<&'static str>,
    publish_caret: Option<Box<dyn Fn(CaretLayout)>>,
    revision: u64,
    pub error: bool,
    centered: bool,
    font_size: f32,
    caret_visible: bool,
    caret_wake: Option<Task<()>>,
    undo: Vec<InputState>,
    redo: Vec<InputState>,
    composition: Option<InputState>,
}

impl TextInput {
    /// A single-line field whose host paints the caret. Publish on every paint
    /// so the host can resolve focus independently of the fields' paint order.
    pub fn with_external_caret(
        placeholder: &'static str,
        publish: impl Fn(CaretLayout) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            publish_caret: Some(Box::new(publish)),
            ..Self::standalone(placeholder, cx)
        }
    }

    /// Resolve the placeholder at paint time so existing fields follow language changes.
    pub fn localized(mut self, key: &'static str) -> Self {
        self.placeholder_key = Some(key);
        self
    }

    pub fn set_placeholder_key(&mut self, key: &'static str, cx: &mut Context<Self>) {
        if self.placeholder_key != Some(key) {
            self.placeholder_key = Some(key);
            cx.notify();
        }
    }

    /// Center a compact standalone field without changing caret/hit-test geometry.
    pub fn centered(mut self, font_size: f32) -> Self {
        self.centered = true;
        self.font_size = font_size;
        self
    }

    /// Match an inline label's font without adding field chrome or padding.
    pub fn with_font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size;
        self
    }

    /// Text revisions exclude caret, selection and other visual updates.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Select scalar positions with the caret at the start, so entering an
    /// inline rename does not scroll a long filename away from its label origin.
    pub fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.finish_composition();
        self.anchor = range.end.min(self.text.len_chars());
        self.cursor = range.start.min(self.anchor);
        cx.notify();
    }

    /// A single-line field with its own caret, independent of document state.
    pub fn standalone(placeholder: &'static str, cx: &mut Context<Self>) -> Self {
        Self {
            text: Rope::new(),
            focus: cx.focus_handle(),
            anchor: 0,
            cursor: 0,
            marked: None,
            layout: None,
            multiline: None,
            origin: Point::default(),
            placeholder,
            placeholder_key: None,
            publish_caret: None,
            revision: 0,
            error: false,
            centered: false,
            font_size: 14.,
            caret_visible: true,
            caret_wake: None,
            undo: Vec::new(),
            redo: Vec::new(),
            composition: None,
        }
    }

    pub fn set(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = Rope::from_str(text);
        self.revision += 1;
        self.undo.clear();
        self.redo.clear();
        self.composition = None;
        self.select_all(cx);
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.finish_composition();
        self.anchor = 0;
        self.cursor = self.text.len_chars();
        cx.notify();
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn chars(&self, range: Range<usize>) -> Range<usize> {
        let len = self.text.len_utf16_cu();
        self.text.utf16_cu_to_char(range.start.min(len))
            ..self.text.utf16_cu_to_char(range.end.min(len))
    }

    fn utf16(&self, range: Range<usize>) -> Range<usize> {
        self.text.char_to_utf16_cu(range.start)..self.text.char_to_utf16_cu(range.end)
    }

    fn state(&self) -> InputState {
        InputState {
            text: self.text.clone(),
            anchor: self.anchor,
            cursor: self.cursor,
        }
    }

    fn remember(&mut self, state: InputState) {
        if state.text == self.text {
            return;
        }
        self.redo.clear();
        self.undo.push(state);
        if self.undo.len() > 256 {
            self.undo.remove(0);
        }
    }

    fn finish_composition(&mut self) {
        if let Some(before) = self.composition.take() {
            self.remember(before);
        }
        self.marked = None;
    }

    fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        self.finish_composition();
        let current = self.state();
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(next) = from.pop() {
            to.push(current);
            self.text = next.text;
            self.anchor = next.anchor;
            self.cursor = next.cursor;
            self.revision += 1;
            self.caret_visible = true;
            self.caret_wake = None;
            cx.notify();
        }
    }

    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        // Search/rename fields stay single-line. Paragraph fields preserve the
        // exact text, including clipboard line endings.
        let single_line;
        let text = if self.multiline.is_none() && text.contains(['\r', '\n']) {
            single_line = text.replace(['\r', '\n'], "");
            &single_line
        } else {
            text
        };
        let before = self.composition.is_none().then(|| self.state());
        self.text.remove(range.clone());
        self.text.insert(range.start, text);
        if let Some(before) = before {
            self.remember(before);
        }
        self.revision += 1;
        self.cursor = range.start + text.chars().count();
        self.anchor = self.cursor;
        self.marked = None;
        self.caret_visible = true;
        self.caret_wake = None;
        if let Some(field) = &mut self.multiline {
            field.goal_x = None;
        }
        cx.notify();
    }

    fn edit(&mut self, action: &Edit, cx: &mut Context<Self>) {
        self.finish_composition();
        let selection = self.selection();
        match action {
            Edit::SelectAll => self.select_all(cx),
            Edit::Undo | Edit::Redo => self.history(*action == Edit::Redo, cx),
            Edit::Copy | Edit::Cut => {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.text.slice(selection.clone()).to_string(),
                ));
                if *action == Edit::Cut {
                    self.replace(selection, "", cx);
                }
            }
            Edit::Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace(selection, &text, cx);
                }
            }
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let command = key.modifiers.control || key.modifiers.platform;
        if self.marked.is_some() && matches!(key.key.as_str(), "enter" | "escape") {
            // A composition keystroke is not a submit/cancel gesture.
            cx.stop_propagation();
            return;
        }
        if self.multiline.is_some() {
            if key.key == "enter" && !command && !key.modifiers.alt {
                self.replace(self.selection(), "\n", cx);
                cx.stop_propagation();
                return;
            }
            if self.multiline_motion(key, cx) {
                cx.stop_propagation();
                return;
            }
        }
        if self.publish_caret.is_none() && command && matches!(key.key.as_str(), "," | "w") {
            return;
        }
        if matches!(key.key.as_str(), "enter" | "escape" | "tab" | "f3")
            || command && matches!(key.key.as_str(), "f" | "h" | "g")
        {
            self.finish_composition();
            return; // Let the parent handle navigation, submit and cancel.
        }
        if command
            || matches!(
                key.key.as_str(),
                "left" | "right" | "home" | "end" | "backspace" | "delete"
            )
        {
            self.finish_composition();
        }
        let selection = self.selection();
        let word = word_modifier(key);
        let platform = key.modifiers.platform && !key.modifiers.control && !key.modifiers.alt;
        match key.key.as_str() {
            "a" if command => self.edit(&Edit::SelectAll, cx),
            "z" | "y" if command => self.history(key.key == "y" || key.modifiers.shift, cx),
            "c" if command => self.edit(&Edit::Copy, cx),
            "x" if command => self.edit(&Edit::Cut, cx),
            "v" if command => self.edit(&Edit::Paste, cx),
            "left" | "right" | "home" | "end" | "up" | "down"
                if !matches!(key.key.as_str(), "up" | "down")
                    || platform
                    || (self.multiline.is_none() && key.modifiers.shift) =>
            {
                self.cursor = match key.key.as_str() {
                    "home" | "up" => 0,
                    "end" | "down" => self.text.len_chars(),
                    "left" if platform => 0,
                    "right" if platform => self.text.len_chars(),
                    "left" | "right" if word => {
                        text::word_boundary(&self.text, self.cursor, key.key == "right")
                    }
                    "left" if !key.modifiers.shift && !selection.is_empty() => selection.start,
                    "right" if !key.modifiers.shift && !selection.is_empty() => selection.end,
                    _ => text::grapheme_boundary(&self.text, self.cursor, key.key == "right"),
                };
                if !key.modifiers.shift {
                    self.anchor = self.cursor;
                }
                self.marked = None;
                cx.notify();
            }
            "backspace" | "delete" => {
                let range = if selection.is_empty() {
                    let other = if word {
                        text::word_boundary(&self.text, self.cursor, key.key == "delete")
                    } else {
                        text::grapheme_boundary(&self.text, self.cursor, key.key == "delete")
                    };
                    other.min(self.cursor)..other.max(self.cursor)
                } else {
                    selection
                };
                self.replace(range, "", cx);
            }
            _ if !command => return, // Let the OS deliver printable text and IME input.
            _ => {}
        }
        cx.stop_propagation();
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.chars(range);
        *actual = Some(self.utf16(range.clone()));
        Some(self.text.slice(range).to_string())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16(self.selection()),
            reversed: self.cursor < self.anchor,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|range| self.utf16(range))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|r| self.chars(r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.selection());
        self.replace(range, text, cx);
        self.finish_composition();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|r| self.chars(r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.selection());
        if self.composition.is_none() {
            self.composition = Some(self.state());
        }
        let start = range.start;
        self.replace(range, text, cx);
        let inserted = self.text.slice(start..self.cursor).to_string();
        let inserted = Rope::from_str(&inserted);
        self.marked = Some(start..self.cursor);
        if let Some(range) = selection {
            self.anchor =
                start + inserted.utf16_cu_to_char(range.start.min(inserted.len_utf16_cu()));
            self.cursor = start + inserted.utf16_cu_to_char(range.end.min(inserted.len_utf16_cu()));
        }
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let byte = self.text.char_to_byte(self.chars(range).start);
        if let Some(field) = &self.multiline {
            let layout = field.layout.as_ref()?;
            return Some(Bounds::new(
                layout.position_for_index(byte)?,
                size(px(1.), layout.line_height()),
            ));
        }
        Some(Bounds::new(
            self.origin + point(self.layout.as_ref()?.x_for_index(byte), px(0.)),
            size(ui::scaled(2., cx), ui::scaled(TEXT_HEIGHT, cx)),
        ))
    }
    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        if let Some(field) = &self.multiline {
            let byte = field.index_at(position)?.min(self.text.len_bytes());
            return Some(self.text.char_to_utf16_cu(self.text.byte_to_char(byte)));
        }
        let byte = self
            .layout
            .as_ref()?
            .closest_index_for_x(position.x - self.origin.x)
            .min(self.text.len_bytes());
        Some(self.text.char_to_utf16_cu(self.text.byte_to_char(byte)))
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::configure(window, cx);
        if self.publish_caret.is_none() {
            if settings::get(cx).cursor_blink
                && self.marked.is_none()
                && self.focus.is_focused(window)
                && window.is_window_active()
            {
                if self.caret_wake.is_none() {
                    self.caret_wake = Some(cx.spawn(async move |input, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(500))
                            .await;
                        let _ = input.update(cx, |input, cx| {
                            input.caret_visible = !input.caret_visible;
                            input.caret_wake = None;
                            cx.notify();
                        });
                    }));
                }
            } else {
                self.caret_wake = None;
                self.caret_visible = true;
            }
        }
        if self.multiline.is_some() {
            return self.render_multiline(cx).into_any_element();
        }
        let entity = cx.entity();
        let theme = theme::theme(cx);
        div()
            .id("search-input")
            .flex_1()
            .min_w_0()
            .h(ui::u(TEXT_HEIGHT))
            .cursor(CursorStyle::IBeam)
            .track_focus(&self.focus)
            // Bound menu actions run before `key`. Don't submit or dismiss
            // the picker while the input method is composing a candidate.
            .when(self.marked.is_some(), |input| {
                input.on_action(|_: &ui::menu::Command, _, _| {})
            })
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, action: &Edit, _, cx| this.edit(action, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.finish_composition();
                    this.focus.focus(window, cx);
                    if let Some(layout) = &this.layout {
                        let byte = layout
                            .closest_index_for_x(event.position.x - this.origin.x)
                            .min(this.text.len_bytes());
                        match event.click_count {
                            2 => {
                                let range = text::word_range(&this.text.to_string(), byte);
                                this.anchor = this.text.byte_to_char(range.start);
                                this.cursor = this.text.byte_to_char(range.end);
                            }
                            3.. => this.select_all(cx),
                            _ => {
                                this.cursor = this.text.byte_to_char(byte);
                                if !event.modifiers.shift {
                                    this.anchor = this.cursor;
                                }
                            }
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        entity.update(cx, |this, cx| {
                            window.handle_input(
                                &this.focus,
                                ElementInputHandler::new(bounds, entity.clone()),
                                cx,
                            );
                            let empty = this.text.len_chars() == 0;
                            let text: SharedString = if empty {
                                this.placeholder_key
                                    .map_or(this.placeholder, |key| i18n::t!(key))
                                    .into()
                            } else {
                                let text = this.text.to_string();
                                if text.contains(['\r', '\n']) {
                                    text.replace(['\r', '\n'], " ").into()
                                } else {
                                    text.into()
                                }
                            };
                            let line = window.text_system().shape_line(
                                text.clone(),
                                ui::scaled(this.font_size, cx),
                                &[TextRun {
                                    len: text.len(),
                                    font: ui::font(cx),
                                    color: rgb(if empty {
                                        theme.muted
                                    } else if this.error {
                                        theme.caution
                                    } else {
                                        theme.text
                                    })
                                    .into(),
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                }],
                                None,
                            );
                            let cursor_x = if empty {
                                px(0.)
                            } else {
                                line.x_for_index(this.text.char_to_byte(this.cursor))
                            };
                            let centering = if this.centered {
                                ((bounds.size.width - line.width) / 2.).max(px(0.))
                            } else {
                                px(0.)
                            };
                            this.origin = bounds.origin + point(centering, px(0.))
                                - point(
                                    (cursor_x - bounds.size.width + ui::scaled(4., cx)).max(px(0.)),
                                    px(0.),
                                );
                            let caret = Bounds::new(
                                this.origin + point(cursor_x, ui::scaled(1., cx)),
                                size(ui::scaled(2., cx), ui::scaled(18., cx)),
                            );
                            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                                let selection = this.selection();
                                if !selection.is_empty() {
                                    let left =
                                        line.x_for_index(this.text.char_to_byte(selection.start));
                                    let right =
                                        line.x_for_index(this.text.char_to_byte(selection.end));
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            this.origin + point(left, px(0.)),
                                            size(right - left, bounds.size.height),
                                        ),
                                        rgba(theme.selection),
                                    ));
                                }
                                let _ = line.paint(
                                    this.origin,
                                    ui::scaled(TEXT_HEIGHT, cx),
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                );
                                if this.publish_caret.is_none()
                                    && this.caret_visible
                                    && this.focus.is_focused(window)
                                {
                                    window.paint_quad(fill(caret, rgb(theme.caret)));
                                }
                                if let Some(marked) = &this.marked {
                                    let left =
                                        line.x_for_index(this.text.char_to_byte(marked.start));
                                    let right =
                                        line.x_for_index(this.text.char_to_byte(marked.end));
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            this.origin + point(left, ui::scaled(19., cx)),
                                            size(right - left, px(1.)),
                                        ),
                                        rgb(theme.text),
                                    ));
                                }
                            });
                            if let Some(publish) = &this.publish_caret {
                                publish(CaretLayout {
                                    focus: this.focus.clone(),
                                    caret,
                                    bounds,
                                    scroll: bounds.origin - this.origin,
                                    revision: this.revision,
                                    cursor: this.cursor,
                                    anchor: this.anchor,
                                    composing: this.marked.is_some(),
                                });
                            }
                            this.layout = Some(line);
                            // The IME must see the new shaped line and horizontal offset.
                            if this.focus.is_focused(window) {
                                window.invalidate_character_coordinates();
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::TextInput;
    use gpui::{EntityInputHandler, IntoElement, TestAppContext, point, px, size};

    #[test]
    fn word_modifiers_are_platform_specific_and_do_not_capture_altgr() {
        for (key, linux, macos) in [
            ("ctrl-left", true, false),
            ("ctrl-shift-right", true, false),
            ("alt-left", false, true),
            ("alt-shift-right", false, true),
            ("ctrl-alt-left", false, false),
            ("cmd-left", false, false),
            ("cmd-alt-left", false, false),
        ] {
            let key = gpui::Keystroke::parse(key).unwrap();
            assert_eq!(super::word_modifier_for_platform(&key, false), linux);
            assert_eq!(super::word_modifier_for_platform(&key, true), macos);
        }
    }

    #[gpui::test]
    fn paragraph_keeps_clipboard_newlines_and_maps_ime_to_the_active_line(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (input, visual) = cx.add_window_view(|window, cx| {
            let field = TextInput::paragraph("comments.placeholder", Default::default(), cx);
            window.focus(&field.focus, cx);
            field
        });
        visual.update(|_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("a🦀\r\nBC".into()))
        });
        visual.simulate_keystrokes("ctrl-v");
        visual.run_until_parked();
        visual.update(|w, cx| {
            input.update(cx, |field, cx| {
                assert_eq!(field.text, "a🦀\r\nBC");
                let bounds = gpui::Bounds::default();
                let first = field.bounds_for_range(0..0, bounds, w, cx).unwrap();
                let second = field.bounds_for_range(5..5, bounds, w, cx).unwrap();
                assert!(second.top() >= first.bottom());
                assert_eq!(
                    field.character_index_for_point(second.center(), w, cx),
                    Some(5)
                );
                field.replace_and_mark_text_in_range(Some(5..7), "你", None, w, cx);
            })
        });
        // IME confirmation must not insert a second newline or submit a draft.
        visual.simulate_keystrokes("enter");
        input.read_with(visual, |field, _| assert_eq!(field.text, "a🦀\r\n你"));
        visual.update(|w, cx| {
            input.update(cx, |field, cx| {
                field.replace_text_in_range(None, "你", w, cx)
            })
        });
        visual.simulate_keystrokes("home up end enter");
        visual.simulate_input("between");
        input.read_with(visual, |field, _| {
            assert_eq!(field.text, "a🦀\nbetween\r\n你")
        });
    }

    #[gpui::test]
    fn single_line_pointer_and_vertical_selection(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (input, v) = cx.add_window_view(|w, cx| {
            let mut input = TextInput::standalone("", cx);
            input.set("标签 one two", cx);
            w.focus(&input.focus, cx);
            input
        });
        let size = size(px(210.), px(28.));
        v.simulate_resize(size);
        v.draw(point(px(0.), px(0.)), size, |_, _| {
            input.clone().into_any_element()
        });
        let p = input.read_with(v, |f, _| {
            f.origin
                + point(
                    f.layout.as_ref().unwrap().x_for_index("标签 o".len()),
                    px(5.),
                )
        });
        for (click_count, expected) in [(2, 3..6), (3, 0..10)] {
            v.simulate_event(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                click_count,
                position: p,
                ..Default::default()
            });
            v.simulate_event(gpui::MouseUpEvent {
                button: gpui::MouseButton::Left,
                click_count,
                position: p,
                ..Default::default()
            });
            input.read_with(v, |f, _| assert_eq!(f.selection(), expected));
        }
        v.simulate_keystrokes("home right right shift-down");
        input.read_with(v, |f, _| assert_eq!(f.selection(), 2..10));
        v.simulate_keystrokes("shift-up");
        input.read_with(v, |f, _| assert_eq!(f.selection(), 0..2));
    }

    #[gpui::test]
    fn native_shortcuts_and_local_history_restore_text_and_selection(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (input, visual) = cx.add_window_view(|window, cx| {
            let mut input = TextInput::standalone("", cx);
            input.set("alpha 中文 beta", cx);
            window.focus(&input.focus, cx);
            input
        });
        let word = if cfg!(target_os = "macos") {
            "alt"
        } else {
            "ctrl"
        };
        visual.simulate_keystrokes(&format!("home {word}-right {word}-shift-right ctrl-x"));
        input.read_with(visual, |input, _| {
            assert_eq!(input.text.to_string(), "alpha beta")
        });
        visual.simulate_keystrokes("ctrl-z");
        input.read_with(visual, |input, _| {
            assert_eq!(input.text.to_string(), "alpha 中文 beta");
            assert_eq!(input.selection(), 5..8);
        });
        visual.simulate_keystrokes("ctrl-shift-z ctrl-z ctrl-v");
        input.read_with(visual, |input, _| {
            assert_eq!(input.text.to_string(), "alpha 中文 beta")
        });
        // A no-op paste leaves the redo branch intact.
        visual.simulate_keystrokes("ctrl-y");
        input.read_with(visual, |input, _| {
            assert_eq!(input.text.to_string(), "alpha beta")
        });
        visual.simulate_keystrokes("cmd-left cmd-shift-right");
        input.read_with(visual, |input, _| assert_eq!(input.selection(), 0..10));
        visual.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("new".into())));
        visual.simulate_keystrokes("ctrl-v");
        visual.simulate_keystrokes("ctrl-z ctrl-y");
        input.read_with(visual, |input, _| assert_eq!(input.text.to_string(), "new"));
        visual.simulate_keystrokes("ctrl-z");
        visual.simulate_input("other");
        visual.simulate_keystrokes("ctrl-y");
        input.read_with(visual, |input, _| {
            assert_eq!(input.text.to_string(), "other")
        });
        input.update(visual, |input, cx| input.set("reset", cx));
        visual.simulate_keystrokes("ctrl-z ctrl-y");
        input.read_with(visual, |input, _| {
            assert_eq!(input.text.to_string(), "reset")
        });
    }

    #[gpui::test]
    fn ime_updates_form_one_history_entry_and_restore_reversed_selection(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (input, visual) = cx.add_window_view(|window, cx| {
            let mut input = TextInput::standalone("", cx);
            input.set("a🦀z", cx);
            input.select_range(1..2, cx);
            window.focus(&input.focus, cx);
            input
        });
        visual.update(|window, cx| {
            input.update(cx, |input, cx| {
                for text in ["n", "ni", "你"] {
                    input.replace_and_mark_text_in_range(None, text, None, window, cx);
                }
                input.replace_text_in_range(None, "你", window, cx);
                assert_eq!(input.text.to_string(), "a你z");
            });
        });
        visual.simulate_keystrokes("ctrl-z");
        input.read_with(visual, |input, _| {
            assert_eq!(input.text.to_string(), "a🦀z");
            assert_eq!((input.cursor, input.anchor), (1, 2));
            assert!(input.marked.is_none());
        });
        visual.simulate_keystrokes("ctrl-z");
        input.read_with(visual, |input, _| {
            assert_eq!(input.text.to_string(), "a🦀z")
        });
        // Returning to the pre-composition text must preserve the redo branch.
        visual.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "临时", None, window, cx);
                input.replace_text_in_range(None, "🦀", window, cx);
            })
        });
        visual.simulate_keystrokes("ctrl-y");
        input.read_with(visual, |input, _| {
            assert_eq!(input.text.to_string(), "a你z")
        });
        visual.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "中文", None, window, cx);
                input.unmark_text(window, cx);
            });
        });
        visual.simulate_keystrokes("ctrl-z");
        input.read_with(visual, |input, _| {
            assert_eq!(input.text.to_string(), "a你z")
        });
        visual.simulate_keystrokes("ctrl-z ctrl-z");
        input.read_with(visual, |input, _| {
            assert_eq!(input.text.to_string(), "a🦀z")
        });
    }

    #[gpui::test]
    fn centered_input_keeps_text_and_hit_testing_centered(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (input, visual) = cx.add_window_view(|window, cx| {
            let mut input = TextInput::standalone("", cx).centered(13.);
            input.set("14", cx);
            window.focus(&input.focus, cx);
            input
        });
        visual.simulate_resize(size(px(100.), px(20.)));
        visual.draw(point(px(0.), px(0.)), size(px(100.), px(20.)), |_, _| {
            input.clone().into_any_element()
        });
        let origin = visual.update(|_, cx| {
            let input = input.read(cx);
            let line = input.layout.as_ref().unwrap();
            assert!((input.origin.x + line.width / 2. - px(50.)).abs() < px(1.));
            input.origin
        });
        visual.simulate_click(origin + point(px(1.), px(10.)), Default::default());
        visual.update(|_, cx| assert_eq!(input.read(cx).cursor, 0));
        visual.simulate_input("2");
        visual.update(|window, cx| {
            let input = input.read(cx);
            assert_eq!(input.text.to_string(), "214");
            let line = input.layout.as_ref().unwrap();
            assert!((input.origin.x + line.width / 2. - px(50.)).abs() < px(1.));
            window.remove_window();
        });
    }

    #[gpui::test]
    fn standalone_blink_setting_cancels_timer_and_resumes_live(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (input, visual) = cx.add_window_view(|window, cx| {
            let input = TextInput::standalone("query", cx);
            window.focus(&input.focus, cx);
            input
        });
        visual.update(|window, _| window.activate_window());
        visual.draw(point(px(0.), px(0.)), size(px(300.), px(50.)), |_, _| {
            input.clone().into_any_element()
        });
        visual.simulate_input("query");
        visual.update(|_, cx| {
            assert!(input.read(cx).caret_wake.is_some());
            settings::update(cx, |value| value.cursor_blink = false);
        });
        visual.run_until_parked();
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(2));
        visual.run_until_parked();
        visual.update(|_, cx| {
            assert!(input.read(cx).caret_visible);
            assert!(input.read(cx).caret_wake.is_none());
            settings::update(cx, |value| value.cursor_blink = true);
        });
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert!(input.read(cx).caret_wake.is_some());
            window.remove_window();
        });
    }

    #[gpui::test]
    fn scaled_ui_font_keeps_input_hit_testing_and_ime_in_sync(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |value| {
                value.interface.ui_scale = 150;
                value.interface.ui_font_family = "DejaVu Sans".into();
            });
        });
        let (input, visual) = cx.add_window_view(|window, cx| {
            let input = TextInput::standalone("query", cx);
            window.focus(&input.focus, cx);
            input
        });
        visual.simulate_input("ab😀cd");
        visual.update(|window, cx| {
            input.update(cx, |input, cx| {
                let bounds = input
                    .bounds_for_range(4..4, gpui::Bounds::default(), window, cx)
                    .unwrap();
                assert_eq!(bounds.size.height, px(30.));
                assert_eq!(
                    input.character_index_for_point(
                        bounds.origin + point(px(0.), px(1.)),
                        window,
                        cx
                    ),
                    Some(4)
                );
                assert_eq!(ui::font(cx).family.as_ref(), "DejaVu Sans");
                assert_eq!(input.text.to_string(), "ab😀cd");
                window.remove_window();
            })
        });
    }

    #[gpui::test]
    fn utf16_composition_and_commit_preserve_surrogate_pairs(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (input, visual) =
            cx.add_window_view(|_, cx| TextInput::with_external_caret("query", |_| {}, cx));
        visual.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.set("a🦀z", cx);
                let mut actual = None;
                assert_eq!(
                    input.text_for_range(1..3, &mut actual, window, cx),
                    Some("🦀".into())
                );
                assert_eq!(actual, Some(1..3));
                input.replace_and_mark_text_in_range(Some(1..3), "中文", Some(2..2), window, cx);
                assert_eq!(input.text.to_string(), "a中文z");
                assert_eq!(input.marked_text_range(window, cx), Some(1..3));
                input.replace_text_in_range(None, "🦀", window, cx);
                assert_eq!(input.text.to_string(), "a🦀z");
                assert_eq!(
                    input.selected_text_range(false, window, cx).unwrap().range,
                    3..3
                );
                assert_eq!(input.marked_text_range(window, cx), None);
            });
        });
    }
}
