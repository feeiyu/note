//! One-shot, keyboard-focused formatting palette.
use super::*;
use crate::{formatting::Paragraph, insertion::Block, interaction::Command};
use gpui::prelude::*;
use ui::Icon;

#[cfg(test)]
#[path = "toolbar_tests.rs"]
mod tests;

const ICON_BUTTON_WIDTH: f32 = 32.;
const ICON_GAP: f32 = 2.;
const ICON_ROW_HEIGHT: f32 = 28.;
const ACTION_ROW_HEIGHT: f32 = 38.;
const ICON_ROWS: usize = 3;
const ROW_GAP: f32 = 2.;

fn row_height(row: usize) -> f32 {
    if row < ICON_ROWS {
        ICON_ROW_HEIGHT
    } else {
        ACTION_ROW_HEIGHT
    }
}

fn content_size(rows: Rows, window: &Window, cx: &App) -> Size<Pixels> {
    let icons = rows[..ICON_ROWS]
        .iter()
        .map(|row| row.len() as f32 * ICON_BUTTON_WIDTH + (row.len() - 1) as f32 * ICON_GAP)
        .fold(0., f32::max);
    let width = rows[ICON_ROWS..].iter().flat_map(|row| row.iter()).fold(
        ui::scaled(icons, cx),
        |width, item| {
            [
                (i18n::t!(item.label), 12.),
                (
                    if item.description.is_empty() {
                        ""
                    } else {
                        i18n::t!(item.description)
                    },
                    10.,
                ),
            ]
            .into_iter()
            .fold(width, |width, (text, font_size)| {
                let line = window.text_system().shape_line(
                    text.into(),
                    ui::scaled(font_size, cx),
                    &[TextRun {
                        len: text.len(),
                        font: ui::font(cx),
                        color: rgb(theme::theme(cx).text).into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                );
                // Two 8px insets, a 16px icon and the 8px icon/text gap.
                width.max(line.width + ui::scaled(40., cx))
            })
        },
    );
    let height = (0..rows.len()).map(row_height).sum::<f32>() + (rows.len() - 1) as f32 * ROW_GAP;
    size(width, ui::scaled(height, cx))
}

pub(super) struct Item {
    pub(super) label: &'static str,
    pub(super) icon: Icon,
    key: &'static str,
    description: &'static str,
    pub(super) command: Command,
}

const fn item(label: &'static str, icon: Icon, key: &'static str, command: Command) -> Item {
    Item {
        label,
        icon,
        key,
        description: "",
        command,
    }
}

type Rows<'a> = &'a [&'static [Item]];

const MERGE_CELLS: Item = Item {
    description: "editor.merge_cells_description",
    ..item(
        "editor.merge_cells",
        Icon::MergeCells,
        "g",
        Command::MergeCells,
    )
};

const SPLIT_CELLS: Item = Item {
    description: "editor.split_cells_description",
    ..item(
        "editor.split_cells",
        Icon::SplitCells,
        "u",
        Command::Table(language::TableAction::Split),
    )
};

const ROWS: Rows = &[
    &[
        item("editor.heading1", Icon::Heading1, "1", Command::Heading(1)),
        item("editor.heading2", Icon::Heading2, "2", Command::Heading(2)),
        item("editor.heading3", Icon::Heading3, "3", Command::Heading(3)),
        item("editor.heading4", Icon::Heading4, "4", Command::Heading(4)),
        item("editor.heading5", Icon::Heading5, "5", Command::Heading(5)),
    ],
    &[
        item(
            "editor.body",
            Icon::AlignLeft,
            "6",
            Command::Paragraph(Paragraph::Body),
        ),
        item(
            "editor.bullet_list",
            Icon::List,
            "7",
            Command::Paragraph(Paragraph::Unordered),
        ),
        item(
            "editor.numbered_list",
            Icon::ListOrdered,
            "8",
            Command::Paragraph(Paragraph::Ordered),
        ),
        item(
            "editor.task_list",
            Icon::ListTodo,
            "9",
            Command::Paragraph(Paragraph::Task),
        ),
        item(
            "editor.quote",
            Icon::Quote,
            "q",
            Command::Paragraph(Paragraph::Quote),
        ),
    ],
    &[
        item("editor.bold", Icon::Bold, "b", Command::Bold),
        item("editor.italic", Icon::Italic, "i", Command::Italic),
        item(
            "editor.strike",
            Icon::Strikethrough,
            "s",
            Command::Strikethrough,
        ),
        item("editor.code", Icon::Code, "c", Command::Code),
        item(
            "editor.highlight",
            Icon::Highlighter,
            "h",
            Command::Highlight,
        ),
    ],
    &[Item {
        description: "editor.table_description",
        ..item("editor.table", Icon::Table, "t", Command::InsertTable)
    }],
    &[Item {
        description: "editor.callout_description",
        ..item(
            "editor.callout",
            Icon::Quote,
            "a",
            Command::InsertBlock(Block::Callout),
        )
    }],
    &[Item {
        description: "editor.code_description",
        ..item(
            "editor.code_block",
            Icon::Code,
            "k",
            Command::InsertBlock(Block::Code),
        )
    }],
    &[Item {
        description: "comments.new_description",
        ..item(
            "comments.new",
            Icon::MessageCircle,
            "m",
            Command::AddComment,
        )
    }],
];

fn visible_rows(show_comment: bool) -> Rows<'static> {
    if show_comment {
        ROWS
    } else {
        &ROWS[..ROWS.len() - 1]
    }
}

pub(crate) struct Toolbar {
    pub focus: FocusHandle,
    selected: (usize, usize),
    hints: bool,
    scroll: ScrollHandle,
    subscriptions: Vec<Subscription>,
}

impl Toolbar {
    pub fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle(),
            selected: (0, 0),
            hints: false,
            scroll: ScrollHandle::new(),
            subscriptions: Vec::new(),
        }
    }

    fn selected(&self, rows: Rows) -> (usize, usize) {
        let (row, col) = self.selected;
        let row = row.min(rows.len() - 1);
        (row, col.min(rows[row].len() - 1))
    }
}

fn next_item(rows: Rows, (row, col): (usize, usize), key: &str, shift: bool) -> (usize, usize) {
    let prev = (row + rows.len() - 1) % rows.len();
    let next = (row + 1) % rows.len();
    let count = rows[row].len();
    match key {
        "tab" if shift && col == 0 => (prev, rows[prev].len() - 1),
        "tab" if shift => (row, col - 1),
        "tab" if col + 1 == count => (next, 0),
        "tab" => (row, col + 1),
        "left" => (row, (col + count - 1) % count),
        "right" => (row, (col + 1) % count),
        "up" => (prev, col.min(rows[prev].len() - 1)),
        "down" => (next, col.min(rows[next].len() - 1)),
        "home" => (0, 0),
        "end" => (rows.len() - 1, rows[rows.len() - 1].len() - 1),
        _ => (row, col),
    }
}

impl Editor {
    /// The table submenu and the formatting palette offer the same action.
    pub(super) fn table_cell_tool(&self) -> Option<&'static Item> {
        match self.cell_span_action()? {
            language::TableAction::Merge(_) => Some(&MERGE_CELLS),
            language::TableAction::Split => Some(&SPLIT_CELLS),
            _ => None,
        }
    }

    fn format_toolbar_rows(&self) -> Vec<&'static [Item]> {
        let mut rows = visible_rows(self.comment_selection_chars().is_some()).to_vec();
        if let Some(tool) = self.table_cell_tool() {
            rows.insert(ICON_ROWS + 1, std::slice::from_ref(tool));
        }
        rows
    }

    pub(super) fn format_toolbar_content_size(&self, window: &Window, cx: &App) -> Size<Pixels> {
        content_size(&self.format_toolbar_rows(), window, cx)
    }

    pub(super) fn dismiss_format_toolbar(&mut self, cx: &mut Context<Self>) {
        self.toolbar_visible = false;
        self.toolbar.hints = false;
        self.toolbar_bounds = None;
        cx.notify();
    }

    pub(crate) fn toggle_format_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_markdown() {
            return;
        }
        if self.toolbar_visible {
            self.dismiss_format_toolbar(cx);
            window.focus(&self.focus, cx);
            return;
        }
        self.toolbar_visible = true;
        if self.format_toolbar_bounds(window, cx).is_none() {
            self.toolbar_visible = false;
            return;
        }
        self.context_menu = None;
        self.table_interaction.clear_hover();
        self.toolbar.selected = (0, 0);
        self.toolbar.hints = false;
        self.toolbar.scroll = ScrollHandle::new();
        self.toolbar.subscriptions = vec![
            cx.on_focus_out(&self.toolbar.focus.clone(), window, |editor, _, _, cx| {
                editor.dismiss_format_toolbar(cx);
            }),
            cx.observe_window_activation(window, |editor, window, cx| {
                if !window.is_window_active() && editor.toolbar_visible {
                    editor.dismiss_format_toolbar(cx);
                    window.focus(&editor.focus, cx);
                }
            }),
        ];
        window.focus(&self.toolbar.focus, cx);
        cx.notify();
    }

    fn confirm_format_toolbar(
        &mut self,
        (row, col): (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading {
            return;
        }
        let rows = self.format_toolbar_rows();
        let Some(item) = rows.get(row).and_then(|items| items.get(col)) else {
            return;
        };
        self.dismiss_format_toolbar(cx);
        window.focus(&self.focus, cx);
        self.execute(item.command, cx);
    }

    pub(crate) fn format_toolbar_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        if key.key == "escape" {
            self.dismiss_format_toolbar(cx);
            window.focus(&self.focus, cx);
        } else if !key.modifiers.control && !key.modifiers.platform {
            let rows = self.format_toolbar_rows();
            let selected = self.toolbar.selected(&rows);
            if key.key == "enter" || key.key == "space" {
                self.confirm_format_toolbar(selected, window, cx);
            } else if let Some(position) = rows.iter().enumerate().find_map(|(row, items)| {
                items
                    .iter()
                    .position(|item| item.key.eq_ignore_ascii_case(&key.key))
                    .map(|col| (row, col))
            }) {
                self.confirm_format_toolbar(position, window, cx);
            } else {
                self.toolbar.selected = next_item(&rows, selected, &key.key, key.modifiers.shift);
                self.toolbar.scroll.scroll_to_item(self.toolbar.selected.0);
                cx.notify();
            }
        }
    }

    pub(crate) fn format_toolbar_view(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let bounds = self.format_toolbar_bounds(window, cx)?;
        let pane = self.popup_bounds()?;
        let rows = self.format_toolbar_rows();
        let selected = self.toolbar.selected(&rows);
        let theme = theme::theme(cx);
        Some(
            self.floating_popup(
                div()
                    .id("format-toolbar")
                    .debug_selector(|| "format-toolbar".into())
                    .track_focus(&self.toolbar.focus)
                    .absolute()
                    .left(bounds.left() - pane.left())
                    .top(bounds.top() - pane.top())
                    .w(bounds.size.width)
                    .h(bounds.size.height)
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.toolbar.scroll)
                    .gap(ui::u(ROW_GAP))
                    .p(ui::u(6.))
                    .border_1()
                    .border_color(rgb(theme.border))
                    .rounded_md()
                    .shadow_md()
                    .bg(rgb(theme.menu))
                    .occlude()
                    .cursor(CursorStyle::Arrow)
                    .on_modifiers_changed(cx.listener(
                        |editor, event: &ModifiersChangedEvent, _, cx| {
                            editor.toolbar.hints = event.modifiers.alt;
                            cx.notify();
                        },
                    ))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down_out(cx.listener(|editor, _, window, cx| {
                        if editor.toolbar_visible {
                            editor.dismiss_format_toolbar(cx);
                            // Other controls may claim focus as the click continues.
                            if editor.toolbar.focus.is_focused(window) {
                                window.focus(&editor.focus, cx);
                            }
                        }
                    }))
                    .on_mouse_move(|_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .children(rows.iter().enumerate().map(|(row, items)| {
                        div()
                            .id(("format-toolbar-row", row))
                            .flex()
                            .flex_none()
                            .when(row < ICON_ROWS, |row| row.justify_center())
                            .gap(ui::u(ICON_GAP))
                            .w_full()
                            .h(ui::u(row_height(row)))
                            .children(items.iter().enumerate().map(|(col, item)| {
                                ui::icon_button(
                                    item.label,
                                    item.icon,
                                    i18n::t!(item.label),
                                    selected == (row, col),
                                    self.loading,
                                    &theme,
                                )
                                .debug_selector(move || format!("format-toolbar-{}", item.label))
                                .relative()
                                .when(row < ICON_ROWS, |button| button.w(ui::u(ICON_BUTTON_WIDTH)))
                                .when(row >= ICON_ROWS, |button| button.flex_1())
                                .min_w_0()
                                .h_full()
                                .when(row >= ICON_ROWS, |button| {
                                    button.justify_start().px(ui::u(8.)).gap(ui::u(8.)).child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(ui::u(12.))
                                                    .truncate()
                                                    .child(i18n::t!(item.label)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(ui::u(10.))
                                                    .text_color(rgb(theme.muted))
                                                    .truncate()
                                                    .child(i18n::t!(item.description)),
                                            ),
                                    )
                                })
                                .when(
                                    self.toolbar.hints || settings::get(cx).toolbar_shortcut_hints,
                                    |button| {
                                        button.child(
                                            div()
                                                .id(item.key)
                                                .debug_selector(move || {
                                                    format!("toolbar-key-{}", item.key)
                                                })
                                                .absolute()
                                                .left(ui::u(23.))
                                                .top(ui::u(row_height(row) / 2. + 3.))
                                                .text_size(ui::u(8.))
                                                .text_color(
                                                    Hsla::from(rgb(theme.muted)).opacity(0.7),
                                                )
                                                .child(item.key),
                                        )
                                    },
                                )
                                .on_click(cx.listener(
                                    move |editor, _, window, cx| {
                                        cx.stop_propagation();
                                        editor.confirm_format_toolbar((row, col), window, cx);
                                    },
                                ))
                            }))
                    })),
            ),
        )
    }
}
