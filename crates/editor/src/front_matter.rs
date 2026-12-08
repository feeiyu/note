//! A YAML header is one selectable preview, but its editable representation
//! is always the original range of source lines.
use super::*;
use language::front_matter::{MAX_LINES, Properties, Value};
use std::cell::RefCell;
mod form;
pub(super) use form::{Draft, EditTarget};

#[derive(Default)]
pub(super) struct Cache(RefCell<Option<CachedProperties>>);

struct CachedProperties {
    rope: Rope,
    parsed: Option<Arc<Properties>>,
}

impl Editor {
    pub(super) fn collapsed_properties_at(
        &self,
        s: &text::Snapshot,
        row: usize,
    ) -> Option<Arc<Properties>> {
        if row >= MAX_LINES
            || self.source_mode
            || !self.is_markdown()
            || self.embedded.is_some()
            || self.editing_properties_at(row)
        {
            return None;
        }
        let mut cache = self.properties.0.borrow_mut();
        if cache
            .as_ref()
            .is_none_or(|cached| !cached.rope.is_instance(&s.rope))
        {
            *cache = Some(CachedProperties {
                rope: s.rope.clone(),
                parsed: Properties::parse(s).map(Arc::new),
            });
        }
        cache
            .as_ref()?
            .parsed
            .as_ref()
            .filter(|p| p.lines.contains(&row))
            .cloned()
    }

    pub(super) fn editing_properties_at(&self, row: usize) -> bool {
        matches!(
            self.preview_edit.as_ref().and_then(|edit| edit.block()),
            Some(media::PreviewBlock::Properties(lines)) if lines.contains(&row)
        )
    }

    pub(super) fn properties_hit(&self, position: Point<Pixels>) -> Option<Action> {
        let card = self.painted.iter().find_map(|r| r.properties.as_ref())?;
        if !card.bounds.contains(&position) {
            return None;
        }
        Some(
            card.hover_buttons
                .iter()
                .find(|b| b.active(position))
                .map(|b| b.action.clone())
                .or_else(|| {
                    card.targets
                        .iter()
                        .find(|(b, _)| b.contains(&position))
                        .map(|(_, a)| a.clone())
                })
                .unwrap_or(Action::Select),
        )
    }

    pub(super) fn properties_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = self.properties_hit(event.position) else {
            return false;
        };
        let snapshot = self.buffer.snapshot();
        let Some(p) = self.collapsed_properties_at(&snapshot, 0) else {
            return false;
        };
        if !self
            .painted
            .iter()
            .filter_map(|r| r.properties.as_ref())
            .any(|c| Arc::ptr_eq(&c.properties, &p))
        {
            return false;
        }
        window.focus(&self.focus, cx);
        self.place_preview_caret(0, false, cx);
        if self.can_edit_preview() {
            let block = media::PreviewBlock::Properties(p.lines.clone());
            match action {
                Action::Select if event.click_count == 2 => {
                    self.edit_preview_at_caret(settings::PreviewEditTrigger::DoubleClick, cx);
                }
                Action::Select => {}
                Action::Source => self.begin_preview_edit(block, snapshot.rope.line_to_byte(1), cx),
                Action::Edit(EditTarget::Value(i)) if p.fields[i].source_only => {
                    self.begin_preview_edit(block, p.fields[i].value_bytes.start, cx)
                }
                Action::Edit(target) => self.start_property_draft(target, p, window, cx),
                Action::DeleteField(i) => {
                    self.apply_property_edit(&p, p.fields[i].rows.clone(), "", cx);
                }
                Action::Remove(bytes, replacement) => {
                    self.apply_property_edit(&p, bytes, replacement, cx);
                }
            }
        }
        cx.stop_propagation();
        true
    }

    /// Each card edit replaces one source range in one undo step. Never use
    /// byte offsets from a card that has since been edited or reloaded.
    fn apply_property_edit(
        &mut self,
        properties: &Arc<Properties>,
        bytes: Range<usize>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.buffer.snapshot();
        if !self.can_edit_preview()
            || !self
                .collapsed_properties_at(&snapshot, 0)
                .is_some_and(|current| Arc::ptr_eq(properties, &current))
        {
            return;
        }
        let range = snapshot.rope.byte_to_char(bytes.start)..snapshot.rope.byte_to_char(bytes.end);
        self.install_preview_edit(
            media::PreviewBlock::Properties(properties.lines.clone()),
            cx,
        );
        self.replace_at(range, replacement, 0, cx);
        self.finish_preview_edit();
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Action {
    Select,
    Source,
    Edit(EditTarget),
    DeleteField(usize),
    Remove(Range<usize>, &'static str),
}

pub(super) struct Card {
    pub bounds: Bounds<Pixels>,
    pub properties: Arc<Properties>,
    labels: Vec<(Bounds<Pixels>, ShapedLine)>,
    icons: Vec<(Bounds<Pixels>, ui::Icon)>,
    chips: Vec<Bounds<Pixels>>,
    targets: Vec<(Bounds<Pixels>, Action)>,
    hover_buttons: Vec<HoverButton>,
    form: Option<Bounds<Pixels>>,
}

struct HoverButton {
    reveal: Bounds<Pixels>,
    hit: Bounds<Pixels>,
    icon: ui::Icon,
    action: Action,
}

impl HoverButton {
    fn active(&self, p: Point<Pixels>) -> bool {
        self.reveal.contains(&p) && self.hit.contains(&p)
    }
}

impl Card {
    pub(super) fn layout(
        properties: Arc<Properties>,
        origin: Point<Pixels>,
        width: Pixels,
        editing: Option<EditTarget>,
        theme: &theme::Theme,
        window: &Window,
        cx: &App,
    ) -> Self {
        let u = |v| ui::scaled(v, cx);
        let height = u(25.);
        let gap = u(4.);
        let pad = u(8.).min(width / 8.);
        let left = origin.x + pad;
        let right = origin.x + width - pad;
        let value_x = left + ((right - left) * 0.34).min(u(225.));
        let mut y = origin.y + gap;
        let mut card = Self {
            properties: properties.clone(),
            bounds: Bounds::new(origin, size(width, px(0.))),
            labels: vec![],
            icons: vec![],
            chips: vec![],
            targets: vec![],
            hover_buttons: vec![],
            form: None,
        };
        let font = ui::font(cx);
        let shape = |text: &str, color, limit: Pixels| {
            let text: SharedString = text.replace(['\r', '\n'], " ").into();
            let runs = [TextRun {
                len: text.len(),
                font: font.clone(),
                color: rgb(color).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            let font_size = u(13.);
            let mut wrapper = cx.text_system().line_wrapper(font.clone(), font_size);
            let (text, runs) =
                wrapper.truncate_line(text, limit.max(px(1.)), "…", &runs, TruncateFrom::End);
            window
                .text_system()
                .shape_line(text, font_size, &runs, None)
        };
        let rect = |x, y, w: Pixels| Bounds::new(point(x, y), size(w.max(px(0.)), height));
        let title = rect(left, y, right - left - height);
        card.labels.push((
            title,
            shape(i18n::t!("editor.properties"), theme.muted, title.size.width),
        ));
        let code = rect(right - height, y, height);
        card.icon(code, ui::Icon::PreviewCode, cx);
        card.targets.push((code, Action::Source));
        y += height + gap;
        let button = u(18.).min((right - value_x) / 3.);
        for (index, field) in properties.fields.iter().enumerate() {
            let (key, value) = (&field.key, &field.value);
            let row_y = y;
            let delete_x = right - button;
            let right = delete_x - gap;
            let date = match value {
                Value::Text(s) if s.len() == 10 => {
                    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
                }
                _ => None,
            };
            let icon = match value {
                Value::List { .. } => ui::Icon::Tag,
                _ if date.is_some() => ui::Icon::Calendar,
                _ => ui::Icon::DrawingText,
            };
            card.icon(rect(left, y, height), icon, cx);
            let bounds = rect(left + height + gap, y, value_x - left - height - gap * 2.);
            card.labels
                .push((bounds, shape(key, theme.muted, bounds.size.width)));
            match value {
                Value::Text(value) => {
                    let rect = rect(value_x, y, right - value_x);
                    if editing == Some(EditTarget::Value(index)) {
                        card.form = Some(rect);
                    }
                    card.targets
                        .push((rect, Action::Edit(EditTarget::Value(index))));
                    let display = date.map(|d| d.format("%Y/%m/%d").to_string());
                    card.labels.push((
                        rect,
                        shape(
                            display.as_deref().unwrap_or(value),
                            theme.text,
                            rect.size.width,
                        ),
                    ));
                }
                Value::List { items, .. } => {
                    let mut x = value_x;
                    for (j, item) in items.iter().enumerate() {
                        let edit_item = editing == Some(EditTarget::Item(index, j));
                        let remove_width = if item.remove.is_some() {
                            button
                        } else {
                            px(0.)
                        };
                        let line = shape(
                            &item.label,
                            theme.text,
                            right - value_x - pad * 2. - remove_width,
                        );
                        let w = (if edit_item {
                            u(132.)
                        } else {
                            line.width + pad * 2. + remove_width
                        })
                        .min(right - value_x);
                        if x > value_x && x + w > right {
                            y += height;
                            x = value_x;
                        }
                        let b = rect(x, y, w);
                        if edit_item {
                            card.form = Some(b);
                            x += w + gap;
                            continue;
                        }
                        card.targets
                            .push((b, Action::Edit(EditTarget::Item(index, j))));
                        card.chips.push(Bounds::new(
                            b.origin + point(px(0.), u(2.)),
                            size(w, height - u(4.)),
                        ));
                        card.labels
                            .push((rect(x + pad, y, w - pad - remove_width), line));
                        if let Some(range) = &item.remove {
                            let target = Bounds::new(
                                point(b.right() - button, y + (height - button) / 2.),
                                size(button, button),
                            );
                            card.hover_buttons.push(HoverButton {
                                reveal: b,
                                hit: target,
                                icon: ui::Icon::Close,
                                action: Action::Remove(range.clone(), item.replacement),
                            });
                        }
                        x += w + gap;
                    }
                    let input = editing == Some(EditTarget::AppendItems(index));
                    let w = (if input { u(132.) } else { button }).min(right - value_x);
                    if x > value_x && x + w > right {
                        y += height;
                        x = value_x;
                    }
                    let target = rect(x, y, w);
                    if input {
                        card.form = Some(target);
                    } else {
                        card.hover_buttons.push(HoverButton {
                            reveal: card.bounds, // Expanded to the full card after layout.
                            hit: Bounds::new(
                                point(target.left(), y + (height - w) / 2.),
                                size(w, w),
                            ),
                            icon: ui::Icon::Plus,
                            action: Action::Edit(EditTarget::AppendItems(index)),
                        });
                    }
                }
            }
            y += height;
            let row = Bounds::new(point(origin.x, row_y), size(width, y - row_y));
            card.hover_buttons.push(HoverButton {
                reveal: row,
                hit: Bounds::new(
                    point(delete_x, row_y + (height - button) / 2.),
                    size(button, button),
                ),
                icon: ui::Icon::Trash,
                action: Action::DeleteField(index),
            });
            if matches!(value, Value::List { .. }) {
                card.targets.push((
                    Bounds::new(point(value_x, row_y), size(right - value_x, y - row_y)),
                    Action::Edit(EditTarget::AppendItems(index)),
                ));
            }
        }
        y += gap;
        if editing == Some(EditTarget::NewProperty) {
            card.form = Some(rect(left, y, right - left));
        } else {
            card.icon(rect(left, y, height), ui::Icon::Plus, cx);
            let line = shape(
                i18n::t!("editor.add_property"),
                theme.muted,
                right - left - height,
            );
            card.targets.push((
                rect(left, y, height + line.width + gap),
                Action::Edit(EditTarget::NewProperty),
            ));
            card.labels.push((
                rect(left + height + gap, y, right - left - height - gap),
                line,
            ));
        }
        card.bounds.size.height = y + height + gap - origin.y;
        for button in &mut card.hover_buttons {
            if matches!(button.action, Action::Edit(EditTarget::AppendItems(_))) {
                button.reveal = card.bounds;
            }
        }
        card
    }

    fn icon(&mut self, b: Bounds<Pixels>, icon: ui::Icon, cx: &App) {
        let side = ui::scaled(15., cx).min(b.size.width);
        self.icons.push((
            Bounds::new(b.center() - point(side / 2., side / 2.), size(side, side)),
            icon,
        ));
    }

    pub(super) fn paint(
        &self,
        selected: bool,
        theme: &theme::Theme,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.paint_quad(
            fill(self.bounds, rgb(theme.panel))
                .corner_radii(px(4.))
                .border_widths(if selected {
                    crate::surface::block_selection_border(true, true, true)
                } else {
                    px(1.).into()
                })
                .border_color(rgb(if selected { theme.accent } else { theme.border })),
        );
        window.with_content_mask(
            Some(ContentMask {
                bounds: self.bounds,
            }),
            |window| {
                for &b in &self.chips {
                    window.paint_quad(
                        fill(b, rgb(theme.border_variant))
                            .corner_radii(px(4.))
                            .border_widths(px(1.))
                            .border_color(rgb(theme.border)),
                    );
                }
                for (b, line) in &self.labels {
                    line.paint(b.origin, b.size.height, TextAlign::Left, None, window, cx)
                        .ok();
                }
                for (b, icon) in &self.icons {
                    window
                        .paint_svg(
                            *b,
                            icon.path().into(),
                            None,
                            TransformationMatrix::default(),
                            rgb(theme.muted).into(),
                            cx,
                        )
                        .ok();
                }
                let pointer = window.mouse_position();
                for btn in self
                    .hover_buttons
                    .iter()
                    .filter(|b| b.reveal.contains(&pointer))
                {
                    let b = btn.hit.inset(ui::scaled(2., cx));
                    if btn.active(pointer) {
                        window.paint_quad(fill(b, rgb(theme.hover)).corner_radii(px(3.)));
                    }
                    let side = ui::scaled(14., cx).min(b.size.width);
                    let icon =
                        Bounds::new(b.center() - point(side / 2., side / 2.), size(side, side));
                    window
                        .paint_svg(
                            icon,
                            btn.icon.path().into(),
                            None,
                            TransformationMatrix::default(),
                            rgb(theme.muted).into(),
                            cx,
                        )
                        .ok();
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, EditTarget, Editor};
    use crate::basic_shortcut_tests::focused_editor;
    use crate::vim::Mode;
    use gpui::{
        Entity, IntoElement, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext,
        VisualTestContext, point, px, size,
    };

    const SOURCE: &str =
        "---\r\ntitle: Plain **raw**\r\ndate: 2026-12-03\r\ntags: [alpha, 中文]\r\n---\r\n# Body";

    fn draw(e: &Entity<Editor>, visual: &mut VisualTestContext) {
        let size = size(px(800.), px(600.));
        visual.draw(point(px(0.), px(0.)), size, |_, _| {
            e.clone().into_any_element()
        });
    }

    #[gpui::test]
    fn selecting_then_opening_source_preserves_bytes_and_mode(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for trigger in ["enter", "double", "i", "icon"] {
            let (e, v) = focused_editor(cx, SOURCE, |e| {
                e.vim.set_mode((trigger == "i").then_some(Mode::Normal));
            });
            draw(&e, v);
            let (body, icon) = e.read_with(v, |e, _| {
                let card = e.painted[0].properties.as_ref().unwrap();
                assert_eq!(card.properties.lines, 0..5);
                assert_eq!(e.painted[1].row, 5);
                assert!(
                    card.labels
                        .iter()
                        .any(|(_, s)| s.text.as_ref() == "2026/12/03")
                );
                assert_eq!(card.chips.len(), 2);
                (
                    card.bounds.origin + point(px(16.), px(12.)),
                    card.targets[0].0.center(),
                )
            });
            v.simulate_click(body, Default::default());
            e.read_with(v, |e, _| {
                assert!(e.preview_edit.is_none() && e.in_media_preview(e.cursor));
            });
            match trigger {
                "double" => {
                    v.simulate_event(MouseDownEvent {
                        button: MouseButton::Left,
                        position: body,
                        click_count: 2,
                        ..Default::default()
                    });
                    v.simulate_event(MouseUpEvent {
                        button: MouseButton::Left,
                        position: body,
                        click_count: 2,
                        ..Default::default()
                    });
                }
                "icon" => v.simulate_click(icon, Default::default()),
                key => v.simulate_keystrokes(key),
            }
            draw(&e, v);
            e.read_with(v, |e, _| {
                assert!(e.editing_properties_at(1), "{trigger}");
                assert_eq!(e.painted[1].projection.rich.text, "title: Plain **raw**");
                assert!(!e.source_mode && !e.is_dirty());
                assert_eq!(e.buffer.rope().to_string(), SOURCE);
                if trigger == "i" {
                    assert_eq!(e.vim.mode(), Some(Mode::Insert));
                }
            });
            v.simulate_keystrokes("ctrl-end");
            draw(&e, v);
            e.read_with(v, |e, _| assert!(e.painted[0].properties.is_some()));
            v.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn tag_controls_reveal_by_chip_or_whole_card(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, v) = focused_editor(cx, SOURCE, |_| {});
        draw(&editor, v);
        editor.read_with(v, |e, _| {
            let card = e.painted[0].properties.as_ref().unwrap();
            let plus = card
                .hover_buttons
                .iter()
                .find(|b| matches!(b.action, Action::Edit(EditTarget::AppendItems(_))))
                .unwrap();
            let close: Vec<_> = card
                .hover_buttons
                .iter()
                .filter(|b| matches!(b.action, Action::Remove(..)))
                .collect();
            assert!(plus.reveal.contains(&close[0].hit.center()));
            assert_eq!(plus.reveal, card.bounds);
            assert_eq!(close[0].hit.size.width, close[0].hit.size.height);
            assert!(close[0].active(close[0].hit.center()));
            assert!(!close[1].reveal.contains(&close[0].hit.center()));
            assert!(matches!(
                e.properties_hit(plus.hit.center()),
                Some(Action::Edit(EditTarget::AppendItems(_)))
            ));
        });
    }

    #[gpui::test]
    fn old_card_cannot_apply_a_second_edit(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (e, v) = focused_editor(cx, SOURCE, |_| {});
        draw(&e, v);
        e.update(v, |editor, cx| {
            let old = editor.painted[0]
                .properties
                .as_ref()
                .unwrap()
                .properties
                .clone();
            editor.apply_property_edit(&old, old.fields[0].rows.clone(), "", cx);
            let after = SOURCE.replace("title: Plain **raw**\r\n", "");
            assert_eq!(editor.buffer.rope().to_string(), after);
            editor.apply_property_edit(&old, old.fields[2].rows.clone(), "", cx);
            assert_eq!(editor.buffer.rope().to_string(), after);
        });
        v.simulate_keystrokes("ctrl-z");
        e.read_with(v, |editor, _| {
            assert_eq!(editor.buffer.rope().to_string(), SOURCE)
        });
    }

    #[gpui::test]
    fn edit_and_remove_properties_without_rebuilding_the_header(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for (action, expected) in [
            (
                Action::Edit(EditTarget::Value(0)),
                SOURCE.replace("Plain **raw**", "\"更新,测试\""),
            ),
            (
                Action::Edit(EditTarget::Item(2, 1)),
                SOURCE.replace("中文", "\"更新,测试\""),
            ),
            (
                Action::DeleteField(2),
                SOURCE.replace("tags: [alpha, 中文]\r\n", ""),
            ),
        ] {
            let (e, v) = focused_editor(cx, SOURCE, |_| {});
            draw(&e, v);
            let p = e.read_with(v, |e, _| {
                let c = e.painted[0].properties.as_ref().unwrap();
                c.targets
                    .iter()
                    .map(|(b, a)| (*b, a))
                    .chain(c.hover_buttons.iter().map(|b| (b.hit, &b.action)))
                    .find(|(_, a)| *a == &action)
                    .unwrap()
                    .0
                    .center()
            });
            v.simulate_click(p, Default::default());
            if !matches!(action, Action::DeleteField(_)) {
                draw(&e, v);
                assert!(v.debug_bounds("property-value").is_some());
                v.simulate_input("更新,测试");
                v.simulate_keystrokes("enter");
            }
            e.read_with(v, |e, _| assert_eq!(e.buffer.rope().to_string(), expected));
            v.simulate_keystrokes("ctrl-z");
            e.read_with(v, |e, _| assert_eq!(e.buffer.rope().to_string(), SOURCE));
            v.update(|w, _| w.remove_window());
        }
    }

    #[gpui::test]
    fn a_new_list_can_stage_multiple_values_before_one_commit(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (e, v) = focused_editor(cx, SOURCE, |_| {});
        draw(&e, v);
        let add = e.read_with(v, |e, _| {
            e.painted[0]
                .properties
                .as_ref()
                .unwrap()
                .targets
                .iter()
                .find(|(_, a)| matches!(a, Action::Edit(EditTarget::NewProperty)))
                .unwrap()
                .0
                .center()
        });
        v.simulate_click(add, Default::default());
        draw(&e, v);
        let alias = v.debug_bounds("property-option-aliases").unwrap().center();
        v.simulate_click(alias, Default::default());
        draw(&e, v);
        v.simulate_input("a, b");
        let plus = v.debug_bounds("stage-tag").unwrap().center();
        v.simulate_click(plus, Default::default());
        v.simulate_input(" 别名， , 别名二, ");
        e.read_with(v, |e, _| assert_eq!(e.buffer.rope().to_string(), SOURCE));
        v.simulate_keystrokes("enter");
        e.read_with(v, |e, _| {
            assert_eq!(
                e.buffer.rope().to_string(),
                SOURCE.replace("]\r\n---", "]\r\naliases: [a, b, 别名, 别名二]\r\n---")
            )
        });
    }

    #[gpui::test]
    fn card_controls_edit_source_and_undo(cx: &mut TestAppContext) {
        cx.update(theme::init);
        for action in ["property", "add", "remove", "cancel property", "cancel add"] {
            let (e, v) = focused_editor(cx, SOURCE, |_| {});
            draw(&e, v);
            let button = e.read_with(v, |e, _| {
                let card = e.painted[0].properties.as_ref().unwrap();
                card.hover_buttons
                    .iter()
                    .map(|b| (b.hit, &b.action))
                    .chain(card.targets.iter().map(|(b, a)| (*b, a)))
                    .find(|(_, a)| {
                        matches!(
                            (a, action),
                            (
                                Action::Edit(EditTarget::NewProperty),
                                "property" | "cancel property"
                            ) | (
                                Action::Edit(EditTarget::AppendItems(_)),
                                "add" | "cancel add"
                            ) | (Action::Remove(..), "remove")
                        )
                    })
                    .unwrap()
                    .0
                    .center()
            });
            v.simulate_click(button, Default::default());
            if action != "remove" {
                draw(&e, v);
                assert!(
                    v.debug_bounds("property-value").is_some(),
                    "missing field for {action}"
                );
                if action.ends_with("property") {
                    for id in [
                        "property-option-aliases",
                        "property-option-description",
                        "property-option-author",
                        "property-option-draft",
                        "property-option-cssclasses",
                    ] {
                        assert!(v.debug_bounds(id).is_some(), "{id}");
                    }
                    for id in [
                        "property-option-title",
                        "property-option-tags",
                        "property-option-date",
                    ] {
                        assert!(v.debug_bounds(id).is_none(), "{id}");
                    }
                    let choice = v
                        .debug_bounds("property-option-description")
                        .unwrap()
                        .center();
                    v.simulate_click(choice, Default::default());
                }
                v.simulate_input("含, #冒号: value");
                e.read_with(v, |e, _| assert_eq!(e.buffer.rope().to_string(), SOURCE));
                if action.starts_with("cancel") {
                    v.simulate_keystrokes("escape");
                    e.read_with(v, |e, _| {
                        assert!(!e.is_dirty() && e.property_draft.is_none())
                    });
                    v.update(|window, _| window.remove_window());
                    continue;
                }
                v.simulate_keystrokes("enter");
            }
            let expected = match action {
                "property" => {
                    SOURCE.replace("]\r\n---", "]\r\ndescription: \"含, #冒号: value\"\r\n---")
                }
                "add" => SOURCE.replace("中文]", "中文, 含, \"#冒号: value\"]"),
                _ => SOURCE.replace("alpha, ", ""),
            };
            e.read_with(v, |e, _| assert_eq!(e.buffer.rope().to_string(), expected));
            v.simulate_keystrokes("ctrl-z");
            e.read_with(v, |e, _| assert_eq!(e.buffer.rope().to_string(), SOURCE));
            v.update(|window, _| window.remove_window());
        }
    }
}
