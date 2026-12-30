use super::*;
use settings::shortcuts::{self, Overrides, Shortcut};

// Rows are one line with three columns: command, context, keys. The keys sit
// against the right edge in a fixed-width column, so the recorder and its
// controls replace them in place without moving the other columns or rows.
const ROW_HEIGHT: f32 = 34.;
const CONTEXT_WIDTH: f32 = 150.;
const KEYS_WIDTH: f32 = 280.;

pub(super) struct Recorder {
    focus: FocusHandle,
    pub(super) draft: Option<Draft>,
    /// Filters this page by command name, context, or keys.
    pub(super) search: Entity<TextInput>,
    _interceptor: Subscription,
    _search: Subscription,
}

pub(super) struct Draft {
    pub(super) id: &'static str,
    pub(super) keys: Vec<String>,
}

impl Recorder {
    pub(super) fn new(cx: &mut Context<SettingsWindow>) -> Self {
        let focus = cx.focus_handle();
        let recording_focus = focus.clone();
        let weak = cx.weak_entity();
        let interceptor = cx.intercept_keystrokes(move |event, window, cx| {
            if !recording_focus.is_focused(window) {
                return;
            }
            let _ = weak.update(cx, |view, cx| {
                if view.shortcut_recorder.draft.is_none() {
                    return;
                }
                cx.stop_propagation();
                let key = &event.keystroke;
                if key.key == "escape" && !key.modifiers.modified() {
                    view.end_recording(window, cx);
                } else if key.key == "enter" && !key.modifiers.modified() {
                    view.save_recording(window, cx);
                } else if key.key == "backspace" && !key.modifiers.modified() {
                    if let Some(draft) = view.shortcut_recorder.draft.as_mut() {
                        draft.keys.pop();
                    }
                    cx.notify();
                } else {
                    let Some(draft) = view.shortcut_recorder.draft.as_mut() else {
                        return;
                    };
                    if draft.keys.len() >= shortcuts::MAX_STROKES {
                        return;
                    }
                    let key = KeybindingKeystroke::new_with_mapper(
                        key.clone(),
                        false,
                        cx.keyboard_mapper().as_ref(),
                    )
                    .unparse(cx.platform_info().os);
                    if shortcuts::valid_sequence(&key) {
                        draft.keys.push(key);
                        cx.notify();
                    }
                }
            });
        });
        let search = cx.new(|cx| TextInput::standalone("", cx).localized("shortcuts.search"));
        // Observers also fire for caret and focus changes; only a new query
        // should cancel an edit in progress.
        let mut last_query = String::new();
        let search_subscription = cx.observe(&search, move |this, search, cx| {
            let query = search.read(cx).text.to_string();
            if query != last_query {
                last_query = query;
                this.shortcut_recorder.draft = None;
                this.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        Self {
            focus,
            draft: None,
            search,
            _interceptor: interceptor,
            _search: search_subscription,
        }
    }
}

pub(super) fn title_matches(query: &str) -> bool {
    query.is_empty()
        || (query.chars().count() >= 2 && t!("shortcuts.title").to_lowercase().contains(query))
        || ["shortcuts", "key bindings", "keymap", "快捷键"].contains(&query)
}

fn normalize_keys(keys: &str) -> String {
    keys.to_lowercase().replace(['+', ' '], "-")
}

/// `query` is lowercase. Search visible bindings by their saved or display name.
pub(super) fn matches(command: &Shortcut, query: &str, cx: &App) -> bool {
    let keys_query = normalize_keys(query);
    command.id.contains(query)
        || t!(command.id).to_lowercase().contains(query)
        || context_label(command.context)
            .to_lowercase()
            .contains(query)
        || command
            .context
            .is_some_and(|context| context.to_lowercase().contains(query))
        || command
            .visible_keys(&settings::get(cx).key_bindings)
            .into_iter()
            .any(|key| {
                normalize_keys(key).contains(&keys_query)
                    || normalize_keys(&shortcuts::display(key)).contains(&keys_query)
            })
}

fn context_label(context: Option<&str>) -> &str {
    match context {
        None => t!("shortcuts.global"),
        Some("Settings") => t!("settings.title"),
        Some("Workspace") => t!("shortcuts.workspace"),
        Some("Editor") => t!("settings.editor"),
        Some("Editor && VimControl") => t!("shortcuts.vim_control"),
        Some("Editor && DocumentFocus") => t!("shortcuts.document"),
        Some(ui::content_zoom::CONTEXT) => t!("shortcuts.document_and_preview"),
        Some(ui::menu::CONTEXT) => t!("shortcuts.menu"),
        Some(ui::menu::SUBMENU_CONTEXT) => t!("shortcuts.submenu"),
        Some("Editor && SearchOpen") => t!("shortcuts.find_open"),
        Some("TabMenu") => t!("shortcuts.tab_menu"),
        Some("Drawing") => t!("shortcuts.drawing"),
        Some(other) => other,
    }
}

impl SettingsWindow {
    fn end_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shortcut_recorder.draft = None;
        window.focus(&self.search.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn start_recording(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .shortcut_recorder
            .draft
            .as_ref()
            .is_none_or(|draft| draft.id != id)
        {
            self.shortcut_recorder.draft = Some(Draft {
                id,
                keys: Vec::new(),
            });
        }
        window.focus(&self.shortcut_recorder.focus, cx);
        cx.notify();
    }

    pub(super) fn shortcuts_page(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let local = self
            .shortcut_recorder
            .search
            .read(cx)
            .text
            .to_string()
            .trim()
            .to_lowercase();
        let rows = shortcuts::commands(cx)
            .filter(|command| local.is_empty() || matches(command, &local, cx))
            .map(|command| self.shortcut_row(command, cx).into_any_element())
            .collect::<Vec<_>>();
        div()
            .child(
                div()
                    .pb_2()
                    .text_color(rgb(theme.muted))
                    .child(t!("shortcuts.description")),
            )
            .child(
                div()
                    .id("shortcuts-search")
                    .debug_selector(|| "shortcuts-search".into())
                    .h(ui::u(30.))
                    .mb_2()
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(theme.border))
                    .bg(rgb(theme.background))
                    .child(self.shortcut_recorder.search.clone()),
            )
            .when(rows.is_empty(), |page| {
                page.child(
                    div()
                        .py_4()
                        .text_color(rgb(theme.muted))
                        .child(t!("shortcuts.no_results")),
                )
            })
            .children(rows)
    }

    /// Saves the recorded keys for the row being edited. Enter inside the
    /// recorder lands here, so it must behave like the Save button.
    fn save_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.shortcut_recorder.draft.as_ref() else {
            return;
        };
        if draft.keys.is_empty() {
            return;
        }
        let id = draft.id;
        let sequence = draft.keys.join(" ");
        self.write_binding(window, cx, move |overrides| {
            overrides.insert(id.to_owned(), Some(sequence));
        });
    }

    /// Applies a binding change and closes the editor only when the settings
    /// layer accepted it.
    fn write_binding(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Overrides),
    ) {
        settings::update(cx, move |settings| change(&mut settings.key_bindings));
        if settings::error(cx).is_none() {
            self.end_recording(window, cx);
        }
    }

    fn shortcut_row(&self, command: &Shortcut, cx: &Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let colors = ControlColors::new(theme);
        let id = command.id;
        let overrides = &settings::get(cx).key_bindings;
        let keys = command
            .visible_keys(overrides)
            .into_iter()
            .map(shortcuts::display)
            .collect::<Vec<_>>();
        let customized = overrides.contains_key(id);
        let has_keys = !keys.is_empty();
        let capture = self
            .shortcut_recorder
            .draft
            .as_ref()
            .filter(|draft| draft.id == id)
            .map(|draft| draft.keys.join(" "));
        let editing = capture.is_some();
        let capture = capture.unwrap_or_default();
        let shown = shortcuts::display(&capture);
        let conflicts = if capture.is_empty() {
            Vec::new()
        } else {
            shortcuts::conflicts(id, &capture, cx)
        };
        let warning = !conflicts.is_empty();
        let note = warning.then(|| {
            let names = conflicts
                .iter()
                .map(|conflict| match conflict.context.as_deref() {
                    Some(context) => {
                        format!("{} ({})", conflict.name, context_label(Some(context)))
                    }
                    None => conflict.name.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            t!("shortcuts.conflict", commands = names)
        });
        let record_focus = self.shortcut_recorder.focus.clone();
        let row_selector = format!("shortcut-row-{id}");
        let capture_selector = format!("shortcut-capture-{id}");
        div()
            .id(row_selector.clone())
            .debug_selector(move || row_selector.clone())
            .tab_index(0)
            .relative()
            .h(ui::u(ROW_HEIGHT))
            .px_2()
            .flex()
            .items_center()
            .gap_4()
            .rounded_sm()
            .text_size(ui::u(13.))
            .when(editing, |row| row.bg(rgb(colors.hover)))
            .cursor_pointer()
            .hover(move |style| style.bg(rgb(colors.hover)))
            // Double-click to edit; Enter or Space once the row has focus.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let double_click =
                    matches!(event, ClickEvent::Mouse(click) if click.down.click_count >= 2);
                if double_click {
                    this.start_recording(id, window, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let stroke = &event.keystroke;
                if (stroke.key == "enter" || stroke.key == "space") && !stroke.modifiers.modified()
                {
                    this.start_recording(id, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(div().flex_1().min_w_0().text_ellipsis().child(t!(id)))
            // A binding fires only where its context matches, so every row names it.
            .child(
                div()
                    .flex_none()
                    .w(ui::u(CONTEXT_WIDTH))
                    .text_size(ui::u(12.))
                    .text_ellipsis()
                    .text_color(rgb(theme.muted))
                    .child(context_label(command.context).to_owned()),
            )
            .child(
                div()
                    .flex_none()
                    .w(ui::u(KEYS_WIDTH))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .when(!editing, |area| {
                        area.gap_3().child(if has_keys {
                            // Custom keys use the accent color; defaults read as plain text.
                            let color = if customized { theme.accent } else { theme.text };
                            div()
                                .min_w_0()
                                .flex()
                                .gap_2()
                                .overflow_hidden()
                                .text_color(rgb(color))
                                // A muted slash separates alternatives, so they
                                // are not read as one multi-key sequence.
                                .children(keys.into_iter().enumerate().flat_map(|(index, keys)| {
                                    let separator = (index > 0).then(|| {
                                        div()
                                            .flex_none()
                                            .text_color(rgb(theme.muted))
                                            .child("/")
                                            .into_any_element()
                                    });
                                    separator.into_iter().chain([div()
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .child(keys)
                                        .into_any_element()])
                                }))
                                .into_any_element()
                        } else {
                            div()
                                .text_color(rgb(theme.muted))
                                .child(t!("shortcuts.disabled"))
                                .into_any_element()
                        })
                    })
                    .when(editing, |area| {
                        let can_save = !capture.is_empty();
                        area.child(
                            div()
                                .id(capture_selector.clone())
                                .debug_selector(move || capture_selector.clone())
                                .track_focus(&record_focus)
                                .flex_1()
                                .min_w_0()
                                .h(ui::u(24.))
                                .px_2()
                                .flex()
                                .items_center()
                                .justify_end()
                                .rounded_sm()
                                .border_1()
                                .border_color(rgb(if warning {
                                    theme.caution
                                } else {
                                    theme.accent
                                }))
                                .bg(rgb(colors.background))
                                .text_ellipsis()
                                .cursor_text()
                                .child(if shown.is_empty() {
                                    div()
                                        .text_color(rgb(theme.muted))
                                        .child(t!("shortcuts.press_keys"))
                                        .into_any_element()
                                } else {
                                    div()
                                        .whitespace_nowrap()
                                        .text_color(rgb(theme.text))
                                        .child(shown)
                                        .into_any_element()
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    window.focus(&this.shortcut_recorder.focus, cx)
                                })),
                        )
                        .child(
                            ui::compact_icon_button(
                                format!("shortcut-save-{id}"),
                                ui::Icon::Check,
                                t!("shortcuts.save"),
                                !can_save,
                                &theme,
                            )
                            .when(can_save, |button| {
                                button.on_click(cx.listener(|this, _, window, cx| {
                                    this.save_recording(window, cx)
                                }))
                            }),
                        )
                        .child(
                            ui::compact_icon_button(
                                format!("shortcut-cancel-{id}"),
                                ui::Icon::Close,
                                t!("shortcuts.cancel"),
                                false,
                                &theme,
                            )
                            .on_click(
                                cx.listener(|this, _, window, cx| this.end_recording(window, cx)),
                            ),
                        )
                        .when(has_keys, |area| {
                            area.child(
                                ui::compact_icon_button(
                                    format!("shortcut-disable-{id}"),
                                    ui::Icon::Unlink,
                                    t!("shortcuts.disable"),
                                    false,
                                    &theme,
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.write_binding(window, cx, move |overrides| {
                                            overrides.insert(id.to_owned(), None);
                                        })
                                    },
                                )),
                            )
                        })
                        .when(customized, |area| {
                            area.child(
                                ui::compact_icon_button(
                                    format!("shortcut-reset-{id}"),
                                    ui::Icon::Undo,
                                    t!("shortcuts.reset"),
                                    false,
                                    &theme,
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.write_binding(window, cx, move |overrides| {
                                            overrides.remove(id);
                                        })
                                    },
                                )),
                            )
                        })
                    }),
            )
            // A conflict note floats below the row so nothing reflows.
            .when_some(note.filter(|_| editing), |row, note| {
                row.child(
                    deferred(
                        div()
                            .absolute()
                            .top(ui::u(ROW_HEIGHT + 2.))
                            .right(ui::u(8.))
                            .child(
                                div()
                                    .debug_selector(move || format!("shortcut-conflict-{id}"))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(rgb(theme.caution))
                                    .bg(rgb(theme.menu))
                                    .text_size(ui::u(12.))
                                    .text_color(rgb(theme.caution))
                                    .child(note),
                            ),
                    )
                    .with_priority(1),
                )
            })
    }
}
