//! Growing, transparent paragraph field. GPUI's shaped text supplies the same
//! wrapped coordinates for painting, hit-testing, vertical motion and IME.
use super::*;

pub(super) struct Multiline {
    pub(super) layout: Option<gpui::TextLayout>,
    pub(super) goal_x: Option<Pixels>,
    scroll: ScrollHandle,
    revealed: Option<(u64, usize, Pixels)>,
    dragging: bool,
}

impl Multiline {
    pub(super) fn index_at(&self, at: Point<Pixels>) -> Option<usize> {
        Some(
            self.layout
                .as_ref()?
                .index_for_position(at)
                .unwrap_or_else(|i| i),
        )
    }
}

impl TextInput {
    pub fn paragraph(
        placeholder: &'static str,
        scroll: ScrollHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut input = Self::standalone("", cx)
            .localized(placeholder)
            .with_font_size(13.);
        input.multiline = Some(Multiline {
            layout: None,
            goal_x: None,
            scroll,
            revealed: None,
            dragging: false,
        });
        input
    }

    pub fn reveal_paragraph(&mut self, cx: &mut Context<Self>) {
        if let Some(field) = &mut self.multiline {
            field.revealed = None;
        }
        cx.notify();
    }

    pub(super) fn multiline_motion(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let field = self.multiline.as_mut().unwrap();
        let vertical = matches!(key.key.as_str(), "up" | "down");
        if !vertical {
            field.goal_x = None;
        }
        let command = key.modifiers.control || key.modifiers.platform;
        let next = match key.key.as_str() {
            "up" | "down" if !command && !key.modifiers.alt => {
                let Some(layout) = &field.layout else {
                    return false;
                };
                let Some(p) = layout.position_for_index(self.text.char_to_byte(self.cursor)) else {
                    return false;
                };
                let x = *field.goal_x.get_or_insert(p.x);
                let dy = if key.key == "up" { -0.5 } else { 1.5 };
                let byte = field
                    .index_at(point(x, p.y + layout.line_height() * dy))
                    .unwrap();
                self.text.byte_to_char(byte.min(self.text.len_bytes()))
            }
            "home" | "end" if !command => {
                let row = self.text.char_to_line(self.cursor);
                let start = self.text.line_to_char(row);
                if key.key == "home" {
                    start
                } else {
                    let line = self.text.line(row);
                    start + line.len_chars()
                        - line
                            .chars_at(line.len_chars())
                            .reversed()
                            .take_while(|c| matches!(c, '\r' | '\n'))
                            .count()
                }
            }
            _ => return false,
        };
        self.finish_composition();
        self.cursor = next;
        if !key.modifiers.shift {
            self.anchor = next;
        }
        self.caret_visible = true;
        cx.notify();
        true
    }

    fn place_paragraph_cursor(&mut self, at: Point<Pixels>, extend: bool, cx: &mut Context<Self>) {
        let field = self.multiline.as_mut().unwrap();
        if let Some(byte) = field.index_at(at) {
            field.goal_x = None;
            self.cursor = self.text.byte_to_char(byte.min(self.text.len_bytes()));
            if !extend {
                self.anchor = self.cursor;
            }
            self.caret_visible = true;
            cx.notify();
        }
    }

    /// Cache coordinates only after text measurement. Keep a moved caret in
    /// view, but never pull the list back when the reviewer scrolls it by hand.
    fn layout_paragraph(
        &mut self,
        layout: &gpui::TextLayout,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let field = self.multiline.as_mut().unwrap();
        field.layout = Some(layout.clone());
        let caret = layout.position_for_index(self.text.char_to_byte(self.cursor))?;
        let height = layout.line_height();
        let key = (self.revision, self.cursor, width);
        if self.focus.is_focused(window) && field.revealed != Some(key) {
            field.revealed = Some(key);
            let view = field.scroll.bounds();
            let delta = if caret.y < view.top() {
                view.top() - caret.y
            } else {
                (view.bottom() - (caret.y + height)).min(px(0.))
            };
            if view.size.height > px(0.) && delta != px(0.) {
                let scroll = field.scroll.clone();
                window.defer(cx, move |w, _| {
                    scroll.set_offset(scroll.offset() + point(px(0.), delta));
                    w.refresh();
                });
            }
        }
        Some(Bounds::new(caret, size(px(1.), height)))
    }

    pub(super) fn render_multiline(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = theme::theme(cx);
        let empty = self.text.len_chars() == 0;
        let display = if empty {
            self.placeholder_key
                .map_or(self.placeholder, |key| i18n::t!(key))
                .to_string()
        } else {
            self.text.to_string()
        };
        let bytes =
            |r: Range<usize>| self.text.char_to_byte(r.start)..self.text.char_to_byte(r.end);
        let selection = (
            bytes(self.selection()),
            HighlightStyle {
                background_color: Some(rgba(theme.selection).into()),
                ..Default::default()
            },
        );
        let marked = self.marked.clone().map(|r| {
            (
                bytes(r),
                HighlightStyle {
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
        });
        let text =
            StyledText::new(display).with_highlights(combine_highlights([selection], marked));
        let layout = text.layout().clone();
        let entity = cx.entity();
        div()
            .id("paragraph-input")
            .relative()
            .w_full()
            .min_w_0()
            .min_h(ui::u(20.))
            .text_size(ui::u(self.font_size))
            .line_height(ui::u(20.))
            .text_color(rgb(if empty { theme.muted } else { theme.text }))
            .whitespace_normal()
            .cursor_text()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, action: &Edit, _, cx| this.edit(action, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.finish_composition();
                    window.focus(&this.focus, cx);
                    this.multiline.as_mut().unwrap().dragging = true;
                    this.place_paragraph_cursor(ev.position, ev.modifiers.shift, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.multiline.as_ref().unwrap().dragging
                    && ev.pressed_button == Some(MouseButton::Left)
                {
                    this.place_paragraph_cursor(ev.position, true, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.multiline.as_mut().unwrap().dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.multiline.as_mut().unwrap().dragging = false),
            )
            .child(text)
            .child(
                canvas(
                    {
                        let entity = entity.clone();
                        move |bounds, window, cx| {
                            entity.update(cx, |this, cx| {
                                this.layout_paragraph(&layout, bounds.size.width, window, cx)
                            })
                        }
                    },
                    move |bounds, caret, window, cx| {
                        let input = entity.read(cx);
                        if input.focus.is_focused(window) {
                            window.handle_input(
                                &input.focus,
                                ElementInputHandler::new(bounds, entity.clone()),
                                cx,
                            );
                            if input.caret_visible
                                && let Some(rect) = caret
                            {
                                window.paint_quad(fill(rect, rgb(theme.caret)));
                            }
                            window.invalidate_character_coordinates();
                        }
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
    }
}
