//! In-card fields own their text and IME state. Only confirmation edits the
//! document, and only if the parsed header is still the one we opened.
use super::*;
use crate::surface::PaintedRow;
use gpui::prelude::*;
use language::front_matter::{list_property, string_literal};

fn new_items(text: &str) -> impl Iterator<Item = &str> {
    text.split([',', '，'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
}

pub(super) const NAMES: [&str; 8] = [
    "aliases",
    "title",
    "description",
    "author",
    "date",
    "draft",
    "tags",
    "cssclasses",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditTarget {
    NewProperty,
    AppendItems(usize),
    Value(usize),
    Item(usize, usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputMode {
    Text,
    SingleItem,
    AppendItems,
    StagedList,
}

impl InputMode {
    /// A scalar (including an existing chip) keeps commas literally. Only
    /// batch entry splits them; a new list can also contain staged chips.
    fn list_values<'a>(
        self,
        staged: &'a [String],
        text: &'a str,
    ) -> Option<impl Iterator<Item = &'a str>> {
        let staged = match self {
            Self::StagedList => staged,
            Self::AppendItems => &[],
            Self::Text | Self::SingleItem => return None,
        };
        Some(staged.iter().map(String::as_str).chain(new_items(text)))
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::Text => "editor.property_value",
            Self::SingleItem => "editor.add_tag",
            Self::AppendItems | Self::StagedList => "editor.list_values_hint",
        }
    }
}

impl EditTarget {
    fn mode(self, properties: &Properties, new_name: &str) -> InputMode {
        let key = match self {
            Self::AppendItems(_) => return InputMode::AppendItems,
            Self::Item(..) => return InputMode::SingleItem,
            Self::Value(i) => &properties.fields[i].key,
            Self::NewProperty => new_name,
        };
        if list_property(key) {
            InputMode::StagedList
        } else {
            InputMode::Text
        }
    }

    fn initial_value(self, properties: &Properties) -> Option<&str> {
        match self {
            Self::Value(i) if let Value::Text(text) = &properties.fields[i].value => Some(text),
            Self::Item(i, j) if let Value::List { items, .. } = &properties.fields[i].value => {
                Some(&items[j].label)
            }
            _ => None,
        }
    }
}

pub(crate) struct Draft {
    pub(crate) target: EditTarget,
    properties: Arc<Properties>,
    group: FocusHandle,
    name: Option<Entity<TextInput>>,
    value: Entity<TextInput>,
    staged: Vec<String>,
    highlighted: Option<&'static str>,
    _subscriptions: Vec<Subscription>,
}

impl Draft {
    fn available(&self, key: &str) -> bool {
        !self.properties.fields.iter().any(|f| f.key == key)
    }

    fn choices(&self, cx: &App) -> Vec<&'static str> {
        let query = self
            .name
            .as_ref()
            .map(|f| f.read(cx).text.to_string().trim().to_lowercase())
            .unwrap_or_default();
        NAMES
            .into_iter()
            .filter(|key| key.starts_with(&query) && self.available(key))
            .collect()
    }

    fn selected(&self, choices: &[&'static str]) -> Option<&'static str> {
        self.highlighted
            .filter(|key| choices.contains(key))
            .or_else(|| choices.first().copied())
    }

    fn mode(&self, cx: &App) -> InputMode {
        let name = self
            .name
            .as_ref()
            .map(|f| f.read(cx).text.to_string())
            .unwrap_or_default();
        self.target.mode(&self.properties, &name)
    }

    fn edit(&self, cx: &App) -> Option<(Range<usize>, String)> {
        let value = self.value.read(cx).text.to_string();
        let list_values = || self.mode(cx).list_values(&self.staged, &value);
        let literal = || {
            if let Some(values) = list_values() {
                let values = values.map(string_literal).collect::<Vec<_>>();
                format!("[{}]", values.join(", "))
            } else {
                string_literal(&value)
            }
        };
        match self.target {
            EditTarget::AppendItems(index) => {
                let Value::List { append, .. } = &self.properties.fields.get(index)?.value else {
                    return None;
                };
                Some((append.byte..append.byte, append.items(list_values()?)?))
            }
            EditTarget::Item(i, j) => {
                let Value::List { items, .. } = &self.properties.fields.get(i)?.value else {
                    return None;
                };
                let item = items.get(j)?;
                Some((item.value_bytes.clone(), literal()))
            }
            EditTarget::Value(i) => {
                let f = self.properties.fields.get(i)?;
                let prefix = if f.value_bytes.is_empty() { " " } else { "" };
                Some((f.value_bytes.clone(), format!("{prefix}{}", literal())))
            }
            EditTarget::NewProperty => {
                let key = self.name.as_ref()?.read(cx).text.to_string();
                if !NAMES.contains(&key.as_str()) || !self.available(&key) {
                    return None;
                }
                let (pos, text) = self.properties.append_field(&key, &literal());
                Some((pos..pos, text))
            }
        }
    }
}

impl Editor {
    pub(super) fn start_property_draft(
        &mut self,
        target: EditTarget,
        properties: Arc<Properties>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = |key, cx: &mut Context<Self>| {
            cx.new(|cx| {
                TextInput::standalone("", cx)
                    .localized(key)
                    .with_font_size(13.)
            })
        };
        let name = (target == EditTarget::NewProperty).then(|| input("editor.property_name", cx));
        let value = input(target.mode(&properties, "").placeholder(), cx);
        if let Some(s) = target.initial_value(&properties) {
            value.update(cx, |f, cx| f.set(s, cx));
        }
        let group = cx.focus_handle();
        let mut subscriptions = vec![cx.on_focus_out(&group, window, |e, _, _, cx| {
            e.property_draft = None;
            cx.notify();
        })];
        if let Some(field) = &name {
            let mut revision = field.read(cx).revision();
            subscriptions.push(cx.observe(field, move |e, field, cx| {
                let current = field.read(cx).revision();
                if revision != current {
                    revision = current;
                    if let Some(d) = &mut e.property_draft {
                        d.highlighted = None;
                        let mode = d.mode(cx);
                        if mode != InputMode::StagedList {
                            d.staged.clear();
                        }
                        d.value
                            .update(cx, |f, cx| f.set_placeholder_key(mode.placeholder(), cx));
                    }
                    cx.notify();
                }
            }));
        }
        window.focus(&name.as_ref().unwrap_or(&value).read(cx).focus.clone(), cx);
        self.property_draft = Some(Draft {
            target,
            properties,
            group,
            name,
            value,
            staged: Vec::new(),
            highlighted: None,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    fn choose_property_name(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = &self.property_draft else {
            return;
        };
        if !d.available(key) {
            return;
        }
        if let Some(name) = &d.name {
            name.update(cx, |f, cx| f.set(key, cx));
            window.focus(&d.value.read(cx).focus.clone(), cx);
            cx.notify();
        }
    }

    fn property_form_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = &mut self.property_draft else {
            return;
        };
        let naming = d
            .name
            .as_ref()
            .is_some_and(|n| n.read(cx).focus.is_focused(window));
        match event.keystroke.key.as_str() {
            "escape" => {
                self.property_draft = None;
                window.focus(&self.focus, cx);
            }
            "up" | "down" if naming => {
                let choices = d.choices(cx);
                if !choices.is_empty() {
                    let i = d
                        .selected(&choices)
                        .and_then(|key| choices.iter().position(|k| *k == key))
                        .unwrap_or(0);
                    let step = if event.keystroke.key == "down" {
                        1
                    } else {
                        choices.len() - 1
                    };
                    d.highlighted = Some(choices[(i + step) % choices.len()]);
                }
            }
            "enter" | "tab" if naming => {
                if let Some(key) = d.selected(&d.choices(cx)) {
                    self.choose_property_name(key, window, cx);
                }
            }
            "tab" if d.name.is_some() => {
                window.focus(&d.name.as_ref().unwrap().read(cx).focus.clone(), cx)
            }
            "enter" => {
                if d.staged.is_empty()
                    && d.target
                        .initial_value(&d.properties)
                        .is_some_and(|original| d.value.read(cx).text == original)
                {
                    // Merely visiting a value must not normalize its YAML spelling.
                    self.property_draft = None;
                    window.focus(&self.focus, cx);
                    cx.notify();
                    return cx.stop_propagation();
                }
                let Some((bytes, insert)) = d.edit(cx) else {
                    return cx.stop_propagation();
                };
                let p = d.properties.clone();
                self.property_draft = None;
                window.focus(&self.focus, cx);
                self.apply_property_edit(&p, bytes, &insert, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Mount fields using *this frame's* measured card geometry, so wrapped
    /// tags, scrolling and pane resizing never detach the field from its row.
    pub(crate) fn prepaint_property_draft(
        &mut self,
        rows: &[PaintedRow],
        pane: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let draft = self.property_draft.as_ref()?;
        let bounds = rows
            .iter()
            .find_map(|r| r.properties.as_ref())
            .filter(|card| Arc::ptr_eq(&card.properties, &draft.properties))
            .and_then(|c| c.form);
        let Some(b) = bounds.filter(|b| !b.intersect(&pane).is_empty()) else {
            self.property_draft = None;
            window.focus(&self.focus, cx);
            cx.notify();
            return None;
        };
        let theme = self.document_theme(cx);
        let naming = draft
            .name
            .as_ref()
            .is_some_and(|f| f.read(cx).focus.is_focused(window));
        let field = |id: &'static str, input: &Entity<TextInput>| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .h_full()
                .min_w_0()
                .flex()
                .items_center()
                .px(ui::u(4.))
                .bg(rgb(theme.background))
                .border_1()
                .rounded(ui::u(3.))
                .border_color(rgb(if input.read(cx).focus.is_focused(window) {
                    theme.accent
                } else {
                    theme.border
                }))
                .child(input.clone())
        };
        let name_width = (b.size.width * 0.34).min(ui::scaled(225., cx));
        let list_input = draft.mode(cx) == InputMode::StagedList;
        let mut row = div()
            .id("property-form")
            .size_full()
            .relative()
            .flex()
            .items_center()
            .gap(ui::u(4.))
            .track_focus(&draft.group)
            .on_key_down(cx.listener(Self::property_form_key))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(draft.name.as_ref(), |r, n| {
                r.child(field("property-name", n).w(name_width))
            })
            .when(list_input && !draft.staged.is_empty(), |r| {
                r.child(
                    div()
                        .id("pending-tags")
                        .flex()
                        .min_w_0()
                        .max_w(b.size.width * 0.35)
                        .overflow_x_scroll()
                        .gap(ui::u(2.))
                        .children(draft.staged.iter().enumerate().map(|(index, text)| {
                            let group: SharedString = format!("pending-tag-{index}").into();
                            div()
                                .id(("pending-tag", index))
                                .group(group.clone())
                                .flex()
                                .items_center()
                                .flex_none()
                                .rounded(ui::u(3.))
                                .px(ui::u(4.))
                                .bg(rgb(theme.border_variant))
                                .text_size(ui::u(13.))
                                .child(text.clone())
                                .child(
                                    div()
                                        .id(("remove-pending-tag", index))
                                        .size(ui::u(16.))
                                        .rounded(ui::u(3.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .opacity(0.)
                                        .group_hover(group, |s| s.opacity(1.))
                                        .hover(|s| s.bg(rgb(theme.hover)))
                                        .child(
                                            ui::Icon::Close
                                                .element(rgb(theme.muted).into())
                                                .size(ui::u(12.)),
                                        )
                                        .on_mouse_down(MouseButton::Left, |_, w, cx| {
                                            w.prevent_default();
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |e, _, _, cx| {
                                            if let Some(d) = &mut e.property_draft
                                                && index < d.staged.len()
                                            {
                                                d.staged.remove(index);
                                                cx.notify();
                                            }
                                        })),
                                )
                        })),
                )
            })
            .child(field("property-value", &draft.value).flex_1())
            .when(list_input, |r| {
                r.child(
                    div()
                        .id("stage-tag")
                        .debug_selector(|| "stage-tag".into())
                        .size(ui::u(20.))
                        .rounded(ui::u(3.))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(rgb(theme.hover)))
                        .child(ui::Icon::Plus.element(rgb(theme.muted).into()))
                        .on_mouse_down(MouseButton::Left, |_, w, cx| {
                            w.prevent_default();
                            cx.stop_propagation()
                        })
                        .on_click(cx.listener(|e, _, w, cx| {
                            if let Some(d) = &mut e.property_draft {
                                let text = d.value.read(cx).text.to_string();
                                if !text.trim().is_empty() {
                                    d.staged.extend(new_items(&text).map(str::to_owned));
                                    d.value.update(cx, |f, cx| f.set("", cx));
                                }
                                w.focus(&d.value.read(cx).focus.clone(), cx);
                                cx.notify();
                            }
                        })),
                )
            });
        if naming
            && let choices = draft.choices(cx)
            && !choices.is_empty()
        {
            let h = ui::scaled(24., cx);
            let above = (b.top() - pane.top()).max(px(0.));
            let below = (pane.bottom() - b.bottom()).max(px(0.));
            let desired = h * choices.len() as f32 + px(2.);
            let up = below < desired && above > below;
            let height = desired.min(if up { above } else { below });
            let selected = draft.selected(&choices);
            let menu = div()
                .id("property-names")
                .absolute()
                .left_0()
                .top(if up { -height } else { b.size.height })
                .w(name_width)
                .h(height)
                .border_1()
                .border_color(rgb(theme.border))
                .bg(rgb(theme.menu))
                .rounded(ui::u(3.))
                .shadow_md()
                .overflow_y_scroll()
                .occlude()
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .children(choices.into_iter().map(|key| {
                    let item = div()
                        .id(key)
                        .debug_selector(move || format!("property-option-{key}"))
                        .h(h)
                        .px(ui::u(6.))
                        .flex()
                        .items_center()
                        .text_size(ui::u(13.))
                        .text_color(rgb(theme.text))
                        .when(selected == Some(key), |s| s.bg(rgb(theme.menu_selected)))
                        .child(key)
                        .on_mouse_down(MouseButton::Left, |_, w, cx| {
                            w.prevent_default();
                            cx.stop_propagation();
                        });
                    item.cursor_pointer()
                        .hover(|s| s.bg(rgb(theme.button_hover)))
                        .on_click(
                            cx.listener(move |e, _, w, cx| e.choose_property_name(key, w, cx)),
                        )
                }));
            row = row.child(menu);
        }
        let mut element = row.into_any_element();
        element.prepaint_as_root(b.origin, b.size.into(), window, cx);
        Some(element)
    }
}
