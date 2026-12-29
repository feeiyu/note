//! Validated single-line inputs. Canvas shortcuts cannot consume typing,
//! paste, deletion or selection inside these fields.
use super::*;
use crate::text_input::utf16_to_byte;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) enum PropertyInputEvent {
    Submit(String),
    Cancel,
    NextFocus,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputMode {
    Color,
    Url,
    Embed,
    FrameName,
}

impl InputMode {
    fn normalize(self, value: &str) -> Option<String> {
        match self {
            Self::Color => super::properties::normalize_hex(value),
            Self::Url => drawing::links::normalize(value),
            Self::Embed => embeddable::normalize(value),
            Self::FrameName => Some(value.trim().to_owned()),
        }
    }
}

pub(crate) struct PropertyInput {
    pub focus: FocusHandle,
    value: String,
    anchor: usize,
    cursor: usize,
    invalid: bool,
    mode: InputMode,
    line: Option<ShapedLine>,
    marked: Option<Range<usize>>,
    bounds: Bounds<Pixels>,
}

impl EventEmitter<PropertyInputEvent> for PropertyInput {}

impl PropertyInput {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            value: String::new(),
            anchor: 0,
            cursor: 0,
            invalid: false,
            mode: InputMode::Color,
            line: None,
            marked: None,
            bounds: Bounds::default(),
        }
    }

    pub fn reset(
        &mut self,
        mode: InputMode,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mode = mode;
        self.value = match mode {
            InputMode::Color => value.trim_start_matches('#').to_owned(),
            // Imported links may be inert. Do not turn opening the editor
            // and pressing Enter into an accidental removal of such a link.
            InputMode::Url | InputMode::Embed => mode.normalize(value).unwrap_or_else(|| {
                value
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect()
            }),
            InputMode::FrameName => value.to_owned(),
        };
        self.anchor = 0;
        self.cursor = self.value.len();
        self.invalid = false;
        self.marked = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn bytes(&self, range: Range<usize>) -> Range<usize> {
        utf16_to_byte(&self.value, range.start)
            ..utf16_to_byte(&self.value, range.end.max(range.start))
    }

    fn utf16(&self, range: Range<usize>) -> Range<usize> {
        self.value[..range.start].encode_utf16().count()
            ..self.value[..range.end].encode_utf16().count()
    }

    fn previous(&self, index: usize) -> usize {
        self.value[..index]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next(&self, index: usize) -> usize {
        index
            + self.value[index..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }

    fn replace(&mut self, range: Range<usize>, value: &str, cx: &mut Context<Self>) -> bool {
        let value = if self.mode == InputMode::FrameName {
            value
        } else {
            value.trim()
        };
        let normalized;
        let value = if (self.mode == InputMode::Embed && value.starts_with('<'))
            || (matches!(self.mode, InputMode::Url | InputMode::Embed) && !value.is_ascii())
        {
            let Some(url) = self.mode.normalize(value) else {
                self.invalid = true;
                cx.notify();
                return false;
            };
            normalized = url;
            normalized.as_str()
        } else {
            value
        };
        if (self.mode != InputMode::FrameName && !value.is_ascii())
            || (self.mode == InputMode::Color
                && value.bytes().any(|b| !b.is_ascii_hexdigit() && b != b'#'))
            || value.chars().any(char::is_control)
            || self.value.len() - range.len() + value.len()
                > match self.mode {
                    InputMode::Color => 7,
                    InputMode::Url | InputMode::Embed => 4096,
                    InputMode::FrameName => usize::MAX,
                }
        {
            self.invalid = true;
        } else {
            self.value.replace_range(range.clone(), value);
            self.cursor = range.start + value.len();
            self.anchor = self.cursor;
            self.invalid = false;
            self.marked = None;
        }
        cx.notify();
        !self.invalid
    }

    pub fn submit(&mut self, cx: &mut Context<Self>) {
        if let Some(value) = self.mode.normalize(&self.value) {
            self.invalid = false;
            cx.emit(PropertyInputEvent::Submit(value));
        } else {
            self.invalid = true;
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let command = key.modifiers.control || key.modifiers.platform;
        if self.marked.is_some() && !command {
            return; // The platform owns input until composition ends.
        }
        match key.key.as_str() {
            "enter" => self.submit(cx),
            "escape" => cx.emit(PropertyInputEvent::Cancel),
            "tab" => cx.emit(PropertyInputEvent::NextFocus),
            "a" if command => {
                self.anchor = 0;
                self.cursor = self.value.len();
            }
            "c" | "x" if command => {
                let range = self.selection();
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.value[range.clone()].to_owned(),
                ));
                if key.key == "x" {
                    self.replace(range, "", cx);
                }
            }
            "v" if command => {
                if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace(
                        self.marked.clone().unwrap_or_else(|| self.selection()),
                        &value,
                        cx,
                    );
                }
            }
            "backspace" | "delete" => {
                let mut range = self.selection();
                if range.is_empty() {
                    if key.key == "backspace" {
                        range.start = self.previous(range.start);
                    } else {
                        range.end = self.next(range.end);
                    }
                }
                self.replace(range, "", cx);
            }
            "home" | "end" | "left" | "right" => {
                self.cursor = match key.key.as_str() {
                    "home" => 0,
                    "end" => self.value.len(),
                    "left" => self.previous(self.cursor),
                    _ => self.next(self.cursor),
                };
                if !key.modifiers.shift {
                    self.anchor = self.cursor;
                }
            }
            // Let the platform deliver printable text through EntityInputHandler.
            // The parent's focus guard prevents it from becoming a tool shortcut.
            _ if !command && !key.modifiers.alt => return,
            _ => {}
        }
        // Editing/navigation commands never reach the drawing's history/tools.
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for PropertyInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let id = match self.mode {
            InputMode::Url | InputMode::Embed => "drawing-link-input",
            InputMode::Color => "drawing-hex-input",
            InputMode::FrameName => "drawing-frame-name-input",
        };
        let palette = toolbar::Palette::for_theme(&theme::theme(cx));
        div()
            .id(id)
            .debug_selector(move || id.into())
            .track_focus(&self.focus)
            .key_context("DrawingPropertyInput")
            .w_full()
            .flex_none()
            .h(ui::u(32.))
            .px(ui::u(6.))
            .border_1()
            .rounded(ui::u(6.))
            .bg(rgb(palette.control))
            .border_color(rgb(if self.invalid {
                palette.invalid
            } else {
                palette.accent
            }))
            .cursor_text()
            .overflow_hidden()
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    let index = this.line.as_ref().map_or(0, |line| {
                        line.closest_index_for_x(event.position.x - this.bounds.left())
                    });
                    this.cursor = index.min(this.value.len());
                    if !event.modifiers.shift {
                        this.anchor = this.cursor;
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
                            this.bounds = bounds;
                            let height = ui::scaled(30., cx);
                            let line = window.text_system().shape_line(
                                this.value.clone().into(),
                                ui::scaled(13., cx),
                                &[TextRun {
                                    len: this.value.len(),
                                    font: ui::font(cx),
                                    color: rgb(palette.foreground).into(),
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                }],
                                None,
                            );
                            if this.focus.is_focused(window) {
                                window.handle_input(
                                    &this.focus,
                                    ElementInputHandler::new(bounds, entity.clone()),
                                    cx,
                                );
                                let selection = this.selection();
                                if !selection.is_empty() {
                                    let a = line.x_for_index(selection.start);
                                    let b = line.x_for_index(selection.end);
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            bounds.origin + point(a, px(0.)),
                                            size(b - a, height),
                                        ),
                                        Hsla::from(rgb(palette.accent)).opacity(0.3),
                                    ));
                                }
                                window.paint_quad(fill(
                                    Bounds::new(
                                        bounds.origin
                                            + point(
                                                line.x_for_index(this.cursor),
                                                ui::scaled(4., cx),
                                            ),
                                        size(ui::scaled(1., cx), height - ui::scaled(8., cx)),
                                    ),
                                    rgb(palette.foreground),
                                ));
                            }
                            let _ = line.paint(
                                bounds.origin,
                                height,
                                gpui::TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                            this.line = Some(line);
                        });
                    },
                )
                .size_full(),
            )
    }
}

impl EntityInputHandler for PropertyInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.bytes(range);
        *actual = Some(self.utf16(range.clone()));
        Some(self.value[range].to_owned())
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
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        value: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.bytes(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        self.replace(range, value, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        value: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode != InputMode::FrameName {
            return;
        }
        let range = range
            .map(|range| self.bytes(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let start = range.start;
        if self.replace(range, value, cx) {
            self.marked = Some(start..self.cursor);
            if let Some(selection) = selection {
                self.anchor = start + utf16_to_byte(value, selection.start);
                self.cursor = start + utf16_to_byte(value, selection.end);
            }
        }
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line.as_ref()?;
        let range = self.bytes(range);
        let a = line.x_for_index(range.start);
        Some(Bounds::new(
            self.bounds.origin + point(a, px(0.)),
            size(
                (line.x_for_index(range.end) - a).max(px(1.)),
                self.bounds.size.height,
            ),
        ))
    }
    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let byte = self
            .line
            .as_ref()?
            .closest_index_for_x(point.x - self.bounds.left());
        Some(self.utf16(byte..byte).start)
    }
}
