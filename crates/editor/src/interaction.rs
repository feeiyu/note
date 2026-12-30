//! Transient editor chrome: context menus and contextual table-edge controls.
use super::*;
use crate::formatting::Paragraph;
use crate::insertion::Block;
use gpui::prelude::*;
use i18n::t;
use language::{Alignment, TableAction, TableInfo, TableRect};
use ui::menu::{Command as MenuCommand, Submenu};

pub(crate) const TABLE_HANDLE_HEIGHT: f32 = 16.;
const TABLE_TOOLBAR_DELAY: Duration = Duration::from_millis(200);

pub(crate) struct ContextMenu {
    position: Point<Pixels>,
    target: MenuTarget,
    selected: usize,
    scroll: ScrollHandle,
    submenu: Option<usize>,
    submenu_scroll: ScrollHandle,
}

enum MenuTarget {
    Document(Option<ImageAction>),
    Mermaid(Range<usize>),
}

#[derive(Clone, Copy)]
enum MermaidAction {
    ViewSource,
    Expand,
    CopySource,
    CopyImage,
}

#[derive(Clone, Copy)]
enum MenuGroup {
    Format,
    Paragraph,
    Insert,
    Table(Option<&'static toolbar::Item>),
}

#[derive(Clone, Copy)]
enum MenuAction {
    Command(Command),
    Group(MenuGroup),
    Mermaid(MermaidAction),
}

impl MenuAction {
    fn available(self, has_image: bool) -> bool {
        has_image
            || !matches!(
                self,
                Self::Mermaid(MermaidAction::Expand | MermaidAction::CopyImage)
            )
    }
}

type MenuItem = (&'static str, ui::Icon, MenuAction);

fn menu_separator(index: usize, action: MenuAction, child: bool) -> bool {
    if let MenuAction::Mermaid(action) = action {
        matches!(action, MermaidAction::CopySource)
    } else if !child {
        index == 3 || index == 7
    } else {
        matches!(
            action,
            MenuAction::Command(
                Command::Heading(1)
                    | Command::Paragraph(Paragraph::Quote)
                    | Command::ClearFormat
                    | Command::InsertBlock(Block::Code)
            )
        )
    }
}

/// Offset to a command row, including the separator preceding that row.
fn menu_row_offset(items: &[MenuItem], index: usize, child: bool, cx: &App) -> Pixels {
    let separators = items
        .iter()
        .enumerate()
        .take(index + 1)
        .filter(|(index, (_, _, action))| menu_separator(*index, *action, child))
        .count();
    ui::scaled(index as f32 * 28. + separators as f32 * 8., cx) + px(separators as f32)
}

fn command(label: &'static str, icon: ui::Icon, command: Command) -> MenuItem {
    (label, icon, MenuAction::Command(command))
}

fn group_items(group: MenuGroup) -> Vec<MenuItem> {
    use ui::Icon;
    match group {
        MenuGroup::Format => vec![
            command(t!("editor.bold"), Icon::Bold, Command::Bold),
            command(t!("editor.italic"), Icon::Italic, Command::Italic),
            command(
                t!("editor.strike"),
                Icon::Strikethrough,
                Command::Strikethrough,
            ),
            command(t!("editor.code"), Icon::Code, Command::Code),
            command(
                t!("editor.highlight"),
                Icon::Highlighter,
                Command::Highlight,
            ),
            command(
                t!("editor.clear_format"),
                Icon::RemoveFormatting,
                Command::ClearFormat,
            ),
        ],
        MenuGroup::Paragraph => vec![
            command(
                t!("editor.bullet_list"),
                Icon::List,
                Command::Paragraph(Paragraph::Unordered),
            ),
            command(
                t!("editor.numbered_list"),
                Icon::ListOrdered,
                Command::Paragraph(Paragraph::Ordered),
            ),
            command(
                t!("editor.task_list"),
                Icon::ListTodo,
                Command::Paragraph(Paragraph::Task),
            ),
            command(t!("editor.heading1"), Icon::Heading1, Command::Heading(1)),
            command(t!("editor.heading2"), Icon::Heading2, Command::Heading(2)),
            command(t!("editor.heading3"), Icon::Heading3, Command::Heading(3)),
            command(t!("editor.heading4"), Icon::Heading4, Command::Heading(4)),
            command(t!("editor.heading5"), Icon::Heading5, Command::Heading(5)),
            command(t!("editor.heading6"), Icon::Pilcrow, Command::Heading(6)),
            command(
                t!("editor.body"),
                Icon::AlignLeft,
                Command::Paragraph(Paragraph::Body),
            ),
            command(
                t!("editor.quote"),
                Icon::Quote,
                Command::Paragraph(Paragraph::Quote),
            ),
        ],
        MenuGroup::Insert => vec![
            command(t!("editor.table"), Icon::Table, Command::InsertTable),
            command(
                t!("editor.callout"),
                Icon::Quote,
                Command::InsertBlock(Block::Callout),
            ),
            command(
                t!("editor.rule"),
                Icon::Dash,
                Command::InsertBlock(Block::Rule),
            ),
            command(
                t!("editor.code_block"),
                Icon::Code,
                Command::InsertBlock(Block::Code),
            ),
        ],
        MenuGroup::Table(tool) => tool
            .into_iter()
            .map(|tool| command(t!(tool.label), tool.icon, tool.command))
            .chain(
                [
                    (
                        t!("editor.row_above"),
                        Icon::InsertAbove,
                        TableAction::InsertRowBefore,
                    ),
                    (
                        t!("editor.row_below"),
                        Icon::InsertBelow,
                        TableAction::InsertRow,
                    ),
                    (t!("editor.delete_row"), Icon::Trash, TableAction::DeleteRow),
                    (
                        t!("editor.column_left"),
                        Icon::InsertLeft,
                        TableAction::InsertColumnBefore,
                    ),
                    (
                        t!("editor.column_right"),
                        Icon::InsertRight,
                        TableAction::InsertColumn,
                    ),
                    (
                        t!("editor.delete_column"),
                        Icon::Trash,
                        TableAction::DeleteColumn,
                    ),
                    (
                        t!("editor.align_left"),
                        Icon::AlignLeft,
                        TableAction::Align(Alignment::Left),
                    ),
                    (
                        t!("editor.align_center"),
                        Icon::AlignCenter,
                        TableAction::Align(Alignment::Center),
                    ),
                    (
                        t!("editor.align_right"),
                        Icon::AlignRight,
                        TableAction::Align(Alignment::Right),
                    ),
                ]
                .into_iter()
                .map(|(label, icon, action)| command(label, icon, Command::Table(action))),
            )
            .collect(),
    }
}

/// Window coordinates. Never clamp vertically through the active visual line:
/// use the larger free side and scroll the panel if neither side fits it.
pub(super) fn toolbar_placement(
    pane: Bounds<Pixels>,
    caret: Point<Pixels>,
    line_height: Pixels,
    scale: f32,
    content_size: Size<Pixels>,
) -> Option<Bounds<Pixels>> {
    let margin = px(8. * scale);
    let padding = px(12. * scale + 2.);
    let button = px(28. * scale);
    if !pane.contains(&caret) {
        return None;
    }
    let width = (content_size.width + padding).min(pane.size.width - margin * 2.);
    if width < button + padding {
        return None;
    }
    let height = padding + content_size.height;
    let below = (pane.bottom() - margin - (caret.y + line_height + margin)).max(px(0.));
    let above = (caret.y - margin - (pane.top() + margin)).max(px(0.));
    let use_below = above < height && below > above;
    let available = if use_below { below } else { above };
    if available < button + padding {
        return None;
    }
    let height = height.min(available);
    let x = caret
        .x
        .max(pane.left() + margin)
        .min(pane.right() - margin - width);
    let y = if use_below {
        caret.y + line_height + margin
    } else {
        caret.y - margin - height
    };
    Some(Bounds::new(point(x, y), size(width, height)))
}

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Row,
    Column,
}

#[derive(Clone, PartialEq)]
struct TableHover {
    table: TableInfo,
    row: usize,
    column: usize,
    axis: Axis,
    buttons: Bounds<Pixels>,
    grip: Bounds<Pixels>,
    revision: u64,
}

#[derive(Default)]
pub(super) struct TableInteraction {
    hover: Option<TableHover>,
    toolbar_delay: Option<Task<()>>,
    selection: Option<TableSelection>,
    pub(super) cells: Option<table::CellSelection>,
}

struct TableSelection {
    target: TableHover,
    // A click leaves the row/column selected after the drag ends.
    drag: Option<TableDrag>,
}

struct TableDrag {
    start: Point<Pixels>,
    drop_target: Option<(TableAction, Bounds<Pixels>)>,
}

impl TableInteraction {
    fn set_hover(&mut self, hover: Option<TableHover>, cx: &mut Context<Editor>) {
        if self.hover == hover {
            return;
        }
        self.clear_hover();
        if let Some(target) = hover {
            self.hover = Some(target.clone());
            self.toolbar_delay = Some(cx.spawn(async move |editor, cx| {
                cx.background_executor().timer(TABLE_TOOLBAR_DELAY).await;
                editor
                    .update(cx, |editor, cx| {
                        let state = &mut editor.table_interaction;
                        if state.hover.as_ref() == Some(&target) {
                            state.toolbar_delay = None;
                            cx.notify();
                        }
                    })
                    .ok();
            }));
        }
        cx.notify();
    }

    fn toolbar(&self) -> Option<&TableHover> {
        self.hover.as_ref().filter(|_| self.toolbar_delay.is_none())
    }

    pub(super) fn clear_hover(&mut self) -> bool {
        // Dropping the task cancels the timer, including on same-target reentry.
        self.toolbar_delay = None;
        self.hover.take().is_some()
    }

    pub(super) fn cursor_style(&self) -> Option<CursorStyle> {
        if self.is_dragging() {
            Some(CursorStyle::ClosedHand)
        } else {
            self.hover.as_ref().map(|_| CursorStyle::OpenHand)
        }
    }

    pub(super) fn has_selection(&self) -> bool {
        self.selection.is_some() || self.cells.is_some()
    }

    pub(super) fn clear_selection(&mut self) -> bool {
        let had_selection = self.has_selection();
        self.selection = None;
        self.cells = None;
        had_selection
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.selection.as_ref().is_some_and(|s| s.drag.is_some())
    }

    pub(super) fn drop_target(&self) -> Option<(TableAction, Bounds<Pixels>)> {
        self.selection.as_ref()?.drag.as_ref()?.drop_target
    }

    pub(super) fn cancel_drag(&mut self) {
        if let Some(selection) = &mut self.selection {
            selection.drag = None;
        }
    }

    /// Scroll and geometry changes invalidate pointer coordinates, not the selection.
    pub(super) fn cancel_pointer(&mut self) {
        self.clear_hover();
        self.cancel_drag();
    }

    fn finish_drag(&mut self) -> Option<(TableHover, TableAction)> {
        let (action, _) = self.selection.as_mut()?.drag.take()?.drop_target?;
        Some((self.selection.take()?.target, action))
    }
}

#[derive(Clone, Copy)]
pub enum Command {
    Images(ImageAction),
    New,
    Open,
    Save,
    AddComment,
    Close,
    Source,
    Writing(WritingMode),
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PastePlainText,
    SelectAll,
    Deselect,
    DocumentEdge(bool),
    ToggleVim,
    Bold,
    Italic,
    Strikethrough,
    Highlight,
    ClearFormat,
    Paragraph(Paragraph),
    Code,
    Heading(usize),
    InsertTable,
    MergeCells,
    InsertBlock(Block),
    Table(TableAction),
}

impl Editor {
    pub(crate) fn format_toolbar_bounds(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<Bounds<Pixels>> {
        if !self.toolbar_visible {
            return None;
        }
        let byte = self.buffer.rope().char_to_byte(self.cursor);
        let row = self.painted.iter().rev().find(|row| row.contains(byte))?;
        let position = row.position(byte);
        if !self.bounds?.contains(&position) {
            return None;
        }
        toolbar_placement(
            self.popup_bounds()?,
            position,
            px(row.layout.line_height()),
            ui::scale(cx),
            self.format_toolbar_content_size(window, cx),
        )
    }

    // Rows are laid out during surface painting. Reposition after scrolling or
    // reflow as well as on input; never keep a stale popup over the editing line.
    pub(crate) fn refresh_format_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = self.format_toolbar_bounds(window, cx);
        if self.toolbar_bounds != bounds {
            self.toolbar_bounds = bounds;
            let dismiss = self.toolbar_visible && bounds.is_none();
            if dismiss {
                self.toolbar_visible = false;
                if self.toolbar.focus.is_focused(window) {
                    window.focus(&self.focus, cx);
                }
            }
            let editor = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = editor.update(cx, |_, cx| cx.notify());
            });
        }
    }

    fn menu_items(&self) -> Vec<MenuItem> {
        use ui::Icon;
        let target = self.context_menu.as_ref().map(|menu| &menu.target);
        if let Some(MenuTarget::Mermaid(..)) = target {
            use MenuAction::Mermaid;
            use MermaidAction::*;
            return vec![
                (
                    t!("media.view_source"),
                    Icon::PreviewCode,
                    Mermaid(ViewSource),
                ),
                (t!("media.expand_preview"), Icon::Maximize, Mermaid(Expand)),
                (t!("media.copy_source"), Icon::Copy, Mermaid(CopySource)),
                (t!("media.copy_image"), Icon::Image, Mermaid(CopyImage)),
            ];
        }

        let mut items = Vec::new();
        if self.is_markdown() {
            items.extend([
                (
                    t!("editor.format"),
                    Icon::Paintbrush,
                    MenuAction::Group(MenuGroup::Format),
                ),
                (
                    t!("editor.paragraph"),
                    Icon::Pilcrow,
                    MenuAction::Group(MenuGroup::Paragraph),
                ),
                (
                    t!("editor.insert"),
                    Icon::Plus,
                    MenuAction::Group(MenuGroup::Insert),
                ),
            ]);
        }
        items.extend([
            command(t!("editor.cut"), Icon::Scissors, Command::Cut),
            command(t!("editor.copy"), Icon::Copy, Command::Copy),
            command(t!("editor.paste"), Icon::Clipboard, Command::Paste),
            command(t!("editor.select_all"), Icon::SelectAll, Command::SelectAll),
        ]);
        if let Some(MenuTarget::Document(Some(action))) = target {
            items.push(command(
                t!(action.label_key()),
                Icon::Image,
                Command::Images(*action),
            ));
        }
        if self.comment_selection_chars().is_some() {
            items.push(command(
                t!("comments.new"),
                Icon::MessageCircle,
                Command::AddComment,
            ));
        }
        if self.cell_at(self.cursor).is_some() {
            items.push((
                t!("editor.table_actions"),
                Icon::Table,
                MenuAction::Group(MenuGroup::Table(self.table_cell_tool())),
            ));
        }
        items
    }

    pub fn supports_command(&self, command: Command) -> bool {
        if matches!(command, Command::Writing(_)) {
            return self.embedded.is_none();
        }
        if matches!(command, Command::Images(_)) {
            return self.markdown_snapshot().is_some();
        }
        if matches!(command, Command::AddComment) {
            return self.is_markdown()
                && self.embedded.is_none()
                && self.path().is_none_or(comments::supports_path);
        }
        self.is_markdown()
            || !matches!(
                command,
                Command::Source
                    | Command::Bold
                    | Command::Italic
                    | Command::Strikethrough
                    | Command::Highlight
                    | Command::ClearFormat
                    | Command::Paragraph(_)
                    | Command::Code
                    | Command::Heading(_)
                    | Command::InsertTable
                    | Command::MergeCells
                    | Command::InsertBlock(_)
                    | Command::Table(_)
            )
    }

    pub fn execute(&mut self, command: Command, cx: &mut Context<Self>) {
        self.finish_lines(cx);
        if !self.supports_command(command) {
            return;
        }
        self.context_menu = None;
        self.table_interaction.clear_hover();
        if matches!(
            command,
            Command::Copy | Command::Cut | Command::Paste | Command::PastePlainText
        ) && self.defer_clipboard(command, cx)
        {
            cx.notify();
            return;
        }
        match command {
            Command::Images(action) => cx.emit(EditorEvent::Images(action)),
            Command::New => cx.emit(EditorEvent::NewFile),
            Command::Open => self.open_dialog(cx),
            Command::Save => self.save(cx),
            Command::AddComment => {
                self.begin_comment(comments::Compose::New, cx);
                cx.emit(EditorEvent::ShowComments { focus_draft: true });
            }
            Command::Close => cx.emit(EditorEvent::CloseFile),
            Command::Source => self.toggle_mode(cx),
            Command::Writing(mode) => self.toggle_writing(mode),
            Command::Undo | Command::Redo => {
                self.finish_vim_change();
                self.history_step(matches!(command, Command::Redo), false, cx);
            }
            Command::Copy if self.copy_table(cx) => {}
            Command::Copy | Command::Cut => {
                self.copy_cursors(cx);
                if matches!(command, Command::Cut) {
                    if self.has_multi_cursor() {
                        self.replace_cursors("", cx);
                    } else if !self.selection().is_empty() {
                        self.replace_user(self.selection(), "", cx);
                    }
                }
            }
            Command::Paste => {
                if let Some((item, html)) = image_paste::read_clipboard(cx) {
                    self.paste_with_html(item, html, cx);
                }
            }
            Command::PastePlainText => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.paste_text(&text, cx);
                }
            }
            Command::SelectAll => {
                self.clear_multi_cursor();
                if let Some(range) = self.code_language_range() {
                    self.anchor = range.start;
                    self.cursor = range.end;
                    self.adopt_host_selection();
                } else {
                    self.select_all();
                }
            }
            Command::Deselect => self.deselect(cx),
            Command::DocumentEdge(end) => {
                let position = if end {
                    self.buffer.rope().len_chars()
                } else {
                    0
                };
                self.move_host_cursor(position, false, cx);
            }
            Command::ToggleVim => self.toggle_vim(cx),
            Command::Bold => self.format_inline("**", cx),
            Command::Italic => self.format_inline("*", cx),
            Command::Strikethrough => self.format_inline("~~", cx),
            Command::Highlight => self.format_highlight(cx),
            Command::ClearFormat => self.clear_format(cx),
            Command::Paragraph(style) => self.format_paragraph(style, cx),
            Command::Code => self.format_inline("`", cx),
            Command::Heading(level) => self.set_heading(level, cx),
            Command::InsertTable => self.open_table_picker(cx),
            Command::MergeCells => {
                if let Some(action @ TableAction::Merge(_)) = self.cell_span_action() {
                    self.table_action(action, cx);
                }
            }
            Command::InsertBlock(block) => self.insert_block(block, cx),
            Command::Table(action) => self.table_action(action, cx),
        }
        cx.notify();
    }

    pub(crate) fn open_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.selection_drag = None;
        self.cancel_table_pointer();
        let diagram = self
            .painted
            .iter()
            .filter_map(|row| row.diagram.as_ref())
            .find(|preview| preview.bounds.contains(&position));
        let target = if let Some(preview) = diagram {
            // Moving the caret here can replace the clicked preview with its source.
            MenuTarget::Mermaid(preview.diagram.bytes.clone())
        } else {
            let image = self
                .image_action_at(position)
                .filter(|action| action.available(settings::get(cx)));
            let inside = self.hit_row(position).is_some_and(|item| {
                item.bounds.contains(&position)
                    && item
                        .table
                        .as_ref()
                        .is_some_and(|(table, col)| self.table_cell_selected(table, item.row, *col))
            });
            if !inside && let Some(hit) = self.mouse_hit(position) {
                self.table_interaction.clear_selection();
                let selection = self.selection();
                if selection.is_empty()
                    || hit.insertion < selection.start
                    || hit.insertion > selection.end
                {
                    self.move_cursor(hit.caret, false, cx);
                }
            }
            MenuTarget::Document(image)
        };
        self.context_menu = Some(ContextMenu {
            position,
            target,
            selected: 0,
            scroll: ScrollHandle::new(),
            submenu: None,
            submenu_scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    // Resolve the same block after a redraw so a render that finishes while
    // the menu is open immediately enables the image actions.
    fn menu_diagram(&self) -> Option<&crate::mermaid::DiagramPaint> {
        let MenuTarget::Mermaid(bytes) = &self.context_menu.as_ref()?.target else {
            return None;
        };
        self.painted
            .iter()
            .filter_map(|row| row.diagram.as_ref())
            .find(|preview| preview.diagram.bytes == *bytes)
    }

    fn activate_menu_item(
        &mut self,
        index: usize,
        action: MenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            MenuAction::Group(_) => {
                if let Some(menu) = self.context_menu.as_mut() {
                    menu.selected = index;
                    menu.submenu = Some(0);
                }
            }
            MenuAction::Command(command) => self.execute(command, cx),
            MenuAction::Mermaid(action) => self.activate_mermaid_item(action, window, cx),
        }
        cx.notify();
    }

    fn activate_mermaid_item(
        &mut self,
        action: MermaidAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(preview) = self.menu_diagram() else {
            self.context_menu = None;
            return;
        };
        let diagram = &preview.diagram;
        match action {
            MermaidAction::ViewSource => {
                if self.can_edit_preview() {
                    self.begin_preview_edit(
                        crate::media::PreviewBlock::Mermaid(diagram.lines.clone()),
                        diagram.content_start,
                        cx,
                    );
                }
            }
            MermaidAction::Expand => {
                let Some(image) = preview.image() else { return };
                self.open_mermaid_inspector(diagram.clone(), image, window, cx);
            }
            MermaidAction::CopySource => {
                let block = self.buffer.rope().byte_slice(diagram.bytes.clone());
                cx.write_to_clipboard(ClipboardItem::new_string(block.to_string()));
            }
            MermaidAction::CopyImage => {
                let Some(image) = preview.image() else { return };
                ui::copy_image(image.image, cx);
            }
        }
        self.context_menu = None;
    }

    pub(super) fn navigate_submenu(
        &mut self,
        command: &Submenu,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.menu_items();
        let Some(menu) = self.context_menu.as_mut() else {
            return;
        };
        match command {
            Submenu::Parent => menu.submenu = None,
            Submenu::Child if matches!(items[menu.selected].2, MenuAction::Group(_)) => {
                menu.submenu = Some(0);
                menu.submenu_scroll.scroll_to_item(0);
            }
            Submenu::Child => return,
        }
        cx.notify();
    }

    pub(super) fn menu_command(
        &mut self,
        command: &MenuCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.menu_items();
        let has_image = self
            .menu_diagram()
            .and_then(|preview| preview.image())
            .is_some();
        let Some(menu) = self.context_menu.as_mut() else {
            return;
        };
        let children = match items[menu.selected].2 {
            MenuAction::Group(group) => group_items(group),
            _ => Vec::new(),
        };
        match *command {
            MenuCommand::Cancel if menu.submenu.is_some() => menu.submenu = None,
            MenuCommand::Cancel => self.context_menu = None,
            MenuCommand::Select(selection) => {
                let (selected, rows, scroll) = if let Some(selected) = menu.submenu.as_mut() {
                    (selected, &children, &menu.submenu_scroll)
                } else {
                    (&mut menu.selected, &items, &menu.scroll)
                };
                if let Some(index) = selection
                    .indices(Some(*selected), rows.len())
                    .find(|&i| rows[i].2.available(has_image))
                {
                    *selected = index;
                    scroll.scroll_to_item(index);
                }
            }
            MenuCommand::Confirm => {
                let action = menu
                    .submenu
                    .map_or(items[menu.selected].2, |i| children[i].2);
                let index = menu.selected;
                self.activate_menu_item(index, action, window, cx);
                return;
            }
        }
        cx.notify();
    }

    pub(crate) fn context_menu_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = theme::theme(cx);
        let menu = self.context_menu.as_ref()?;
        let bounds = self.popup_bounds()?;
        let items = self.menu_items();
        let has_image = self
            .menu_diagram()
            .and_then(|preview| preview.image())
            .is_some();
        let panels = if items
            .iter()
            .any(|item| matches!(item.2, MenuAction::Group(_)))
        {
            2.
        } else {
            1.
        };
        let width = ui::scaled(184., cx)
            .min((bounds.size.width - px(8.)) / panels)
            .max(px(1.));
        let height =
            (menu_row_offset(&items, items.len(), false, cx) + ui::scaled(8., cx) + px(2.))
                .min(bounds.size.height - px(8.))
                .max(px(1.));
        let x = (menu.position.x - bounds.left())
            .max(px(4.))
            .min(bounds.size.width - width - px(4.));
        let x = if menu.submenu.is_some() && x + width * 2. > bounds.size.width - px(4.) {
            x.max(width + px(4.))
        } else {
            x
        };
        let y = (menu.position.y - bounds.top())
            .max(px(4.))
            .min(bounds.size.height - height - px(4.));
        let panel =
            |items: Vec<MenuItem>, child: bool, cx: &mut Context<Self>| {
                let selected = if child {
                    menu.submenu.unwrap_or(0)
                } else {
                    menu.selected
                };
                let panel_height =
                    (menu_row_offset(&items, items.len(), child, cx) + ui::scaled(8., cx) + px(2.))
                        .min(bounds.size.height - px(8.))
                        .max(px(1.));
                let panel_x = if !child {
                    x
                } else if x + width * 2. <= bounds.size.width - px(4.) {
                    x + width
                } else {
                    x - width
                };
                let panel_y = if child {
                    (y + menu_row_offset(&self.menu_items(), menu.selected, false, cx)
                        + menu.scroll.offset().y)
                        .max(px(4.))
                        .min(bounds.size.height - panel_height - px(4.))
                } else {
                    y
                };
                div()
                    .id(if child {
                        "editor-context-submenu"
                    } else {
                        "editor-context-menu"
                    })
                    .debug_selector(move || {
                        if child {
                            "editor-context-submenu"
                        } else {
                            "editor-context-menu"
                        }
                        .into()
                    })
                    .absolute()
                    .left(panel_x)
                    .top(panel_y)
                    .w(width)
                    .h(panel_height)
                    .flex()
                    .flex_col()
                    .p(ui::u(4.))
                    .rounded(ui::u(8.))
                    .shadow_lg()
                    .bg(rgb(theme.menu))
                    .border_1()
                    .border_color(rgb(theme.border))
                    .overflow_y_scroll()
                    .track_scroll(if child {
                        &menu.submenu_scroll
                    } else {
                        &menu.scroll
                    })
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .children(items.into_iter().enumerate().map(
                        |(index, (label, icon, action))| {
                            let checked = match action {
                                MenuAction::Command(Command::Heading(level)) => {
                                    self.paragraph_is_active(Paragraph::Heading(level))
                                }
                                MenuAction::Command(Command::Paragraph(style)) => {
                                    self.paragraph_is_active(style)
                                }
                                _ => false,
                            };
                            let unavailable = !action.available(has_image);
                            let row = div()
                                .id((
                                    if child {
                                        "submenu-command"
                                    } else {
                                        "menu-command"
                                    },
                                    index,
                                ))
                                .debug_selector(move || {
                                    format!(
                                        "{}-{index}",
                                        if child {
                                            "submenu-command"
                                        } else {
                                            "menu-command"
                                        }
                                    )
                                })
                                .h(ui::u(28.))
                                .flex_none()
                                .px(ui::u(8.))
                                .rounded(ui::u(4.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(ui::u(12.))
                                .overflow_hidden()
                                .when(selected == index, |row| row.bg(rgb(theme.menu_selected)))
                                .map(ui::menu_item(&theme, checked))
                                .when(unavailable, |row| row.opacity(0.5).cursor_default())
                                .child(match action {
                                    MenuAction::Command(Command::Heading(level)) => div()
                                        .w(ui::u(16.))
                                        .flex_none()
                                        .child(ui::menu_label(format!("H{level}")))
                                        .into_any_element(),
                                    _ => icon.element(rgb(theme.text).into()).into_any_element(),
                                })
                                .child(div().flex_1().child(ui::menu_label(label)))
                                .when(matches!(action, MenuAction::Group(_)), |row| {
                                    row.child(
                                        ui::Icon::ChevronRight.element(rgb(theme.text).into()),
                                    )
                                })
                                .when(checked, |row| {
                                    row.child(ui::Icon::Check.element(rgb(theme.text).into()))
                                })
                                .on_mouse_move(cx.listener(move |editor, _, _, cx| {
                                    if let Some(menu) = editor.context_menu.as_mut() {
                                        if child {
                                            menu.submenu = Some(index);
                                        } else if menu.selected != index || menu.submenu.is_none() {
                                            menu.selected = index;
                                            menu.submenu =
                                                matches!(action, MenuAction::Group(_)).then_some(0);
                                            menu.submenu_scroll.set_offset(point(px(0.), px(0.)));
                                        }
                                        cx.notify();
                                    }
                                }))
                                .on_click(cx.listener(move |editor, _, window, cx| {
                                    cx.stop_propagation();
                                    window.focus(&editor.focus, cx);
                                    editor.activate_menu_item(index, action, window, cx);
                                }));
                            div()
                                .flex_none()
                                .when(menu_separator(index, action, child), |group| {
                                    group.child(
                                        div()
                                            .debug_selector(move || {
                                                format!(
                                                    "{}-separator-{index}",
                                                    if child { "submenu" } else { "menu" }
                                                )
                                            })
                                            .h(px(1.))
                                            .mx(ui::u(4.))
                                            .my(ui::u(4.))
                                            .bg(rgb(theme.border_variant)),
                                    )
                                })
                                .child(row)
                        },
                    ))
                    .into_any_element()
            };
        let children = if menu.submenu.is_some() {
            match items[menu.selected].2 {
                MenuAction::Group(group) => Some(group_items(group)),
                _ => None,
            }
        } else {
            None
        };
        Some(
            div()
                .id("editor-context-menu-layer")
                .absolute()
                .left_0()
                .top_0()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|editor, _, _, cx| {
                        editor.context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down_out(cx.listener(|editor, _, _, cx| {
                    editor.context_menu = None;
                    cx.notify();
                }))
                .child(panel(items, false, cx))
                .children(children.map(|items| panel(items, true, cx)))
                .into_any_element(),
        )
    }

    pub(crate) fn hover_table(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let p = |value| ui::scaled(value, cx);
        if self.selection_drag.is_some() || self.context_menu.is_some() {
            return;
        }
        if self
            .table_interaction
            .toolbar()
            .is_some_and(|h| h.buttons.dilate(p(4.)).contains(&position))
        {
            return;
        }
        let on_canvas = self.embedded_canvas_bounds().is_some();
        let hover = self.popup_bounds().and_then(|pane| {
            let viewport = self.table_viewport(self.bounds?);
            self.painted.iter().find_map(|item| {
                let (table, column) = item.table.as_ref()?;
                let row_zone = *column == 0
                    && position.x >= viewport.left() - p(28.)
                    && position.x < viewport.left()
                    && position.y >= item.bounds.top()
                    && position.y < item.bounds.bottom();
                let column_zone = item.row == table.lines.start
                    && position.x >= viewport.left()
                    && position.x < viewport.right()
                    && position.x >= item.bounds.left()
                    && position.x < item.bounds.right()
                    && position.y >= item.bounds.top() - p(TABLE_HANDLE_HEIGHT)
                    && position.y < item.bounds.top();
                if !row_zone && !column_zone {
                    return None;
                }
                let axis = if row_zone { Axis::Row } else { Axis::Column };
                let grip_offset = p(TABLE_HANDLE_HEIGHT / 2. + 3.);
                let grip = match axis {
                    Axis::Column => Bounds::new(
                        point(
                            item.bounds.intersect(&viewport).center().x - p(6.),
                            item.bounds.top() - grip_offset,
                        ),
                        size(p(12.), p(6.)),
                    ),
                    Axis::Row => Bounds::new(
                        point(
                            viewport.left() - grip_offset,
                            item.bounds.center().y - p(6.),
                        ),
                        size(p(6.), p(12.)),
                    ),
                };
                let column_height = p(26.);
                let column_y = grip.top() - p(4.) - column_height;
                let (x, y) = match axis {
                    Axis::Column => (
                        grip.center().x - p(126.),
                        // Document toolbars can use space above their text
                        // surface. The canvas clips to its own edges.
                        if on_canvas && column_y < pane.top() {
                            grip.bottom() + p(4.)
                        } else {
                            column_y
                        },
                    ),
                    Axis::Row if grip.left() - p(32.) >= pane.left() => {
                        (grip.left() - p(32.), grip.center().y - p(52.))
                    }
                    Axis::Row => (viewport.left() - p(28.), grip.bottom() + p(4.)),
                };
                let width = p(if axis == Axis::Column { 252. } else { 28. }).min(pane.size.width);
                let x = x.clamp(pane.left(), (pane.right() - width).max(pane.left()));
                let height = if axis == Axis::Column {
                    column_height
                } else {
                    p(104.)
                };
                let y = if on_canvas {
                    y.clamp(pane.top(), pane.bottom() - height.min(pane.size.height))
                } else if axis == Axis::Row {
                    y.max(pane.top())
                } else {
                    y
                };
                let height = height.min((pane.bottom() - y).max(px(0.)));
                Some(TableHover {
                    table: table.clone(),
                    row: item.row,
                    column: *column,
                    axis,
                    buttons: Bounds::new(point(x, y), size(width, height)),
                    grip,
                    revision: self.buffer.snapshot().revision,
                })
            })
        });
        self.table_interaction.set_hover(hover, cx);
    }

    pub(crate) fn begin_table_drag(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.table_interaction.clear_selection();
        self.hover_table(position, cx);
        let Some(hover) = self.table_interaction.hover.clone() else {
            return false;
        };
        if self.over_table_toolbar(position) {
            return false;
        }
        self.select_cell(&hover.table, hover.row, hover.column, false, cx);
        self.table_interaction.selection = Some(TableSelection {
            target: hover,
            drag: Some(TableDrag {
                start: position,
                drop_target: None,
            }),
        });
        cx.notify();
        true
    }

    pub(crate) fn finish_table_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.update_table_drag(position, cx);
        if let Some((selected, action)) = self.table_interaction.finish_drag() {
            self.select_cell(&selected.table, selected.row, selected.column, false, cx);
            self.table_action(action, cx);
        }
    }

    pub(crate) fn update_table_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        cx.notify();
        let Some(TableSelection {
            target: selected,
            drag: Some(drag),
        }) = &mut self.table_interaction.selection
        else {
            return;
        };
        drag.drop_target = None;
        let start = drag.start;
        if (position.x - start.x).abs() + (position.y - start.y).abs() < ui::scaled(5., cx)
            || selected.revision != self.buffer.snapshot().revision
        {
            return;
        }
        drag.drop_target = self.painted.iter().find_map(|item| {
            let (table, column) = item.table.as_ref()?;
            if table != &selected.table {
                return None;
            }
            match selected.axis {
                Axis::Column
                    if position.x >= item.bounds.left()
                        && position.x < item.bounds.right()
                        && position.y
                            >= item.bounds.top() - ui::scaled(TABLE_HANDLE_HEIGHT, cx)
                        && position.y < item.bounds.bottom() =>
                {
                    let after = position.x >= item.bounds.center().x;
                    let boundary = *column + usize::from(after);
                    let target = boundary - usize::from(boundary > selected.column);
                    if target == selected.column {
                        return None;
                    }
                    let x = if after {
                        item.bounds.right()
                    } else {
                        item.bounds.left()
                    };
                    let top = self
                        .painted
                        .iter()
                        .filter(|p| p.table.as_ref().is_some_and(|(t, _)| t == table))
                        .map(|p| p.bounds.top())
                        .min()?;
                    let bottom = self
                        .painted
                        .iter()
                        .filter(|p| p.table.as_ref().is_some_and(|(t, _)| t == table))
                        .map(|p| p.bounds.bottom())
                        .max()?;
                    Some((
                        TableAction::MoveColumn(target),
                        Bounds::new(point(x - px(1.), top), size(px(2.), bottom - top)),
                    ))
                }
                Axis::Row
                    if position.y >= item.bounds.top()
                        && position.y < item.bounds.bottom()
                        && position.x >= item.bounds.left() - ui::scaled(28., cx)
                        && position.x < item.bounds.right() =>
                {
                    if selected.row <= table.lines.start + 1 || item.row <= table.lines.start + 1 {
                        return None;
                    }
                    let after = position.y >= item.bounds.center().y;
                    let boundary = item.row + usize::from(after);
                    let target = boundary - usize::from(boundary > selected.row);
                    if target == selected.row {
                        return None;
                    }
                    let y = if after {
                        item.bounds.bottom()
                    } else {
                        item.bounds.top()
                    };
                    let left = self
                        .painted
                        .iter()
                        .filter(|p| {
                            p.row == item.row && p.table.as_ref().is_some_and(|(t, _)| t == table)
                        })
                        .map(|p| p.bounds.left())
                        .min()?;
                    let right = self
                        .painted
                        .iter()
                        .filter(|p| {
                            p.row == item.row && p.table.as_ref().is_some_and(|(t, _)| t == table)
                        })
                        .map(|p| p.bounds.right())
                        .max()?;
                    Some((
                        TableAction::MoveRow(target),
                        Bounds::new(point(left, y - px(1.)), size(right - left, px(2.))),
                    ))
                }
                _ => None,
            }
        });
        // A press is still a click until it crosses the movement threshold.
        // Only then dismiss both the grip and the pending or visible toolbar.
        self.table_interaction.clear_hover();
    }

    /// Use the same complete rectangle for paint, right-click and copy.
    pub(super) fn table_selection_range(&self) -> Option<(&TableInfo, TableRect)> {
        if let Some(cells) = self.selected_table_cells() {
            return Some((&cells.table, cells.rect));
        }
        let target = &self.table_interaction.selection.as_ref()?.target;
        if target.revision != self.buffer.snapshot().revision {
            return None;
        }
        let mut rect = target.table.rect();
        match target.axis {
            Axis::Column => {
                rect.left = target.column;
                rect.right = target.column;
            }
            Axis::Row => {
                rect.top = target.row;
                rect.bottom = target.row;
            }
        }
        Some((&target.table, self.table_spans(&target.table).expand(rect)))
    }

    pub(crate) fn table_cell_selected(&self, table: &TableInfo, row: usize, column: usize) -> bool {
        self.table_selection_range()
            .is_some_and(|(selected, rect)| table == selected && rect.contains(row, column))
    }

    fn table_copy_range(&self) -> Option<(TableInfo, TableRect)> {
        if self.source_mode || self.has_multi_cursor() || !self.is_markdown() {
            return None;
        }
        if let Some((table, rect)) = self.table_selection_range() {
            return Some((table.clone(), rect));
        }
        let rope = self.buffer.rope();
        let selected = self.selection();
        let table = self.table_at(rope.char_to_line(selected.start))?;
        let rect = table.rect();
        if selected.start != rope.line_to_char(rect.top)
            || !(self.line_end(table.lines.end - 1)..=rope.line_to_char(table.lines.end))
                .contains(&selected.end)
        {
            return None;
        }
        Some((table, rect))
    }

    pub(super) fn copy_table(&self, cx: &mut Context<Self>) -> bool {
        let Some((table, rect)) = self.table_copy_range() else {
            return false;
        };
        let Some((html, text)) = table.clipboard(&self.buffer.snapshot(), rect) else {
            return false;
        };
        ui::copy_html(html, text, cx);
        true
    }

    pub(crate) fn table_grip_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hover = self.table_interaction.hover.as_ref()?;
        let pane = self.bounds?;
        let color = rgb(theme::theme(cx).text);
        Some(
            div()
                .id("table-drag-grip")
                .debug_selector(|| "table-drag-grip".into())
                .absolute()
                .left(hover.grip.left() - pane.left())
                .top(hover.grip.top() - pane.top())
                .w(hover.grip.size.width)
                .h(hover.grip.size.height)
                .flex()
                .flex_col()
                .justify_between()
                .children((0..if hover.axis == Axis::Row { 3 } else { 2 }).map(|_| {
                    div().flex().justify_between().children(
                        (0..if hover.axis == Axis::Row { 2 } else { 3 })
                            .map(|_| div().size(ui::u(2.)).rounded_full().bg(color)),
                    )
                }))
                .into_any_element(),
        )
    }

    pub(crate) fn over_table_toolbar(&self, position: Point<Pixels>) -> bool {
        self.table_interaction
            .toolbar()
            .is_some_and(|hover| hover.buttons.contains(&position))
    }

    pub(crate) fn table_controls_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hover = self.table_interaction.toolbar()?;
        let theme = theme::theme(cx);
        let pane = self.popup_bounds()?;
        use ui::Icon;
        let actions: Vec<_> = match hover.axis {
            Axis::Row => vec![
                (
                    t!("editor.row_above"),
                    Icon::InsertAbove,
                    TableAction::InsertRowBefore,
                ),
                (
                    t!("editor.row_below"),
                    Icon::InsertBelow,
                    TableAction::InsertRow,
                ),
                (t!("editor.copy_row"), Icon::Copy, TableAction::DuplicateRow),
                (t!("editor.delete_row"), Icon::Trash, TableAction::DeleteRow),
            ],
            Axis::Column => vec![
                (
                    t!("editor.sort_ascending"),
                    Icon::SortAscending,
                    TableAction::SortColumn { descending: false },
                ),
                (
                    t!("editor.sort_descending"),
                    Icon::SortDescending,
                    TableAction::SortColumn { descending: true },
                ),
                (
                    t!("editor.column_left"),
                    Icon::InsertLeft,
                    TableAction::InsertColumnBefore,
                ),
                (
                    t!("editor.column_right"),
                    Icon::InsertRight,
                    TableAction::InsertColumn,
                ),
                (
                    t!("editor.align_left"),
                    Icon::AlignLeft,
                    TableAction::Align(Alignment::Left),
                ),
                (
                    t!("editor.align_right"),
                    Icon::AlignRight,
                    TableAction::Align(Alignment::Right),
                ),
                (
                    t!("editor.align_center"),
                    Icon::AlignCenter,
                    TableAction::Align(Alignment::Center),
                ),
                (
                    t!("editor.copy_column"),
                    Icon::Copy,
                    TableAction::DuplicateColumn,
                ),
                (
                    t!("editor.delete_column"),
                    Icon::Trash,
                    TableAction::DeleteColumn,
                ),
            ],
        };
        let row = hover.row;
        let column = hover.column;
        let last = actions.len() - 1;
        Some(
            self.floating_popup(
                div()
                    .id("table-edge-controls")
                    .debug_selector(|| "table-edge-controls".into())
                    .absolute()
                    .left(hover.buttons.left() - pane.left())
                    .top(hover.buttons.top() - pane.top())
                    .w(hover.buttons.size.width)
                    .h(hover.buttons.size.height)
                    .when(hover.axis == Axis::Column, |el| el.overflow_x_scroll())
                    .when(hover.axis == Axis::Row, |el| el.overflow_y_scroll())
                    .flex()
                    .when(hover.axis == Axis::Row, |el| el.flex_col())
                    .rounded_md()
                    .shadow_md()
                    .bg(rgb(theme.button))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .children(actions.into_iter().enumerate().map(
                        |(index, (label, icon, action))| {
                            let disabled = matches!(
                                action,
                                TableAction::DeleteRow | TableAction::InsertRowBefore
                            ) && row == hover.table.lines.start
                                || matches!(action, TableAction::DeleteColumn)
                                    && hover.table.alignments.len() == 1;
                            ui::icon_button(label, icon, label, false, disabled, &theme)
                                .debug_selector(move || format!("table-edge-action-{index}"))
                                .w(ui::u(28.))
                                .h(if hover.axis == Axis::Column {
                                    hover.buttons.size.height
                                } else {
                                    ui::scaled(26., cx)
                                })
                                .rounded_none()
                                .when(index == 0 && hover.axis == Axis::Column, |el| {
                                    el.rounded_l_md()
                                })
                                .when(index == last && hover.axis == Axis::Column, |el| {
                                    el.rounded_r_md()
                                })
                                .when(index == 0 && hover.axis == Axis::Row, |el| {
                                    el.rounded_t_md()
                                })
                                .when(index == last && hover.axis == Axis::Row, |el| {
                                    el.rounded_b_md()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(ui::u(11.))
                                .on_click(cx.listener(move |editor, _, window, cx| {
                                    cx.stop_propagation();
                                    if disabled {
                                        return;
                                    }
                                    if let Some(table) = editor.table_at(row) {
                                        editor.select_cell(&table, row, column, false, cx);
                                        editor.table_action(action, cx);
                                    }
                                    editor.table_interaction.clear_hover();
                                    window.focus(&editor.focus, cx);
                                    cx.notify();
                                }))
                        },
                    )),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Editor;
    use gpui::{TestAppContext, point, px, size};

    #[gpui::test]
    fn mermaid_menu_targets_the_preview_and_preserves_selection(cx: &mut TestAppContext) {
        use gpui::{ClipboardEntry, Focusable, MouseButton, VisualTestContext};

        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| {
                s.language = settings::Language::SimplifiedChinese;
                s.preview_edit.triggers.caret = true;
            });
        });
        let source = "正文\n\n```mermaid\nflowchart LR\nA-->B\n```\n";
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        visual.simulate_resize(size(px(800.), px(600.)));
        editor.update(visual, |editor, cx| {
            editor.cursor = 2;
            editor.poll_media(cx);
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let (center, image) = editor.read_with(visual, |editor, _| {
            let preview = editor
                .painted
                .iter()
                .find_map(|row| row.diagram.as_ref())
                .unwrap();
            (preview.bounds.center(), preview.image().unwrap())
        });
        let open = |visual: &mut VisualTestContext| {
            visual.simulate_mouse_down(center, MouseButton::Right, Default::default());
            visual.simulate_mouse_up(center, MouseButton::Right, Default::default());
        };
        open(visual);
        editor.read_with(visual, |editor, _| {
            let labels: Vec<_> = editor.menu_items().into_iter().map(|item| item.0).collect();
            assert_eq!(labels, ["查看源码", "放大预览", "复制源码", "复制图片"]);
            assert_eq!(editor.selection(), 0..2);
            assert!(editor.preview_edit.is_none());
        });
        visual.simulate_keystrokes("down down enter");
        visual.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "```mermaid\nflowchart LR\nA-->B\n```\n"
            );
        });

        open(visual);
        let copy = visual.debug_bounds("menu-command-3").unwrap();
        visual.simulate_click(copy.center(), Default::default());
        visual.run_until_parked();
        visual.update(|_, cx| {
            let item = cx.read_from_clipboard().unwrap();
            let [ClipboardEntry::Image(png)] = item.entries.as_slice() else {
                panic!("expected a single clipboard image");
            };
            assert_eq!(png.format, gpui::ImageFormat::Png);
            let decoded = png.to_image_data(cx.svg_renderer()).unwrap();
            assert_eq!(decoded.size(0), image.image.size(0));
            assert_eq!(decoded.as_bytes(0), image.image.as_bytes(0));
            assert_eq!(editor.read(cx).selection(), 0..2);
        });

        open(visual);
        let expand = visual.debug_bounds("menu-command-1").unwrap();
        visual.simulate_click(expand.center(), Default::default());
        visual.update(|window, cx| {
            let viewer = editor.read(cx).inspector_view().unwrap();
            assert!(viewer.read(cx).focus_handle(cx).is_focused(window));
        });
        visual.simulate_keystrokes("escape");
        open(visual);
        visual.simulate_keystrokes("enter");
        editor.read_with(visual, |editor, _| {
            assert!(editor.preview_edit_mode_at(2).is_some());
            assert_eq!(editor.cursor, editor.buffer.rope().line_to_char(3));
            assert!(!editor.is_dirty());
        });
    }

    #[gpui::test]
    fn image_menu_translates_actions_and_hides_disabled_uploads(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = Editor::with_contents(
                None,
                "![local](missing.png)\n\n![remote](http://127.0.0.1:1/test.png)",
                cx,
            );
            editor.path = Some(dir.path().join("note.md"));
            editor
        });
        visual.simulate_resize(size(px(800.), px(600.)));
        visual.update(|window, cx| {
            for (language, upload, download) in [
                (
                    settings::Language::SimplifiedChinese,
                    "上传到图床",
                    "下载到本地",
                ),
                (
                    settings::Language::English,
                    "Upload image",
                    "Download image",
                ),
            ] {
                for enabled in [false, true] {
                    settings::update(cx, |s| {
                        s.language = language;
                        s.image_uploader = if enabled {
                            settings::ImageUploader::Picgo
                        } else {
                            settings::ImageUploader::Disabled
                        };
                    });
                    window.draw(cx).clear(cx);
                    editor.update(cx, |editor, cx| {
                        for row in [0, 2] {
                            let center = editor
                                .painted
                                .iter()
                                .find(|r| r.row == row)
                                .unwrap()
                                .image
                                .as_ref()
                                .unwrap()
                                .controls()
                                .bounds
                                .center();
                            editor.open_menu(center, window, cx);
                            let labels: Vec<_> = editor
                                .menu_items()
                                .into_iter()
                                .map(|(label, ..)| label)
                                .collect();
                            assert!(!labels.iter().any(|label| label.starts_with("hosting.")));
                            assert_eq!(labels.contains(&upload), enabled && row == 0);
                            assert_eq!(labels.contains(&download), row == 2);
                        }
                    });
                }
            }
        });
    }

    #[gpui::test]
    fn context_menu_has_selection_actions_but_no_theme_picker(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, "hello", cx));
        visual.simulate_resize(size(px(800.), px(600.)));
        let position = editor.read_with(visual, |editor, _| editor.painted[0].position(2));
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.open_menu(position, window, cx);
                let labels: Vec<_> = editor
                    .menu_items()
                    .into_iter()
                    .map(|(label, ..)| label)
                    .collect();
                assert!(!labels.contains(&i18n::t!("common.theme")));
                assert!(!labels.contains(&i18n::t!("comments.new")));
            });
        });
        let row = visual.debug_bounds("menu-command-6").unwrap(); // Select all
        visual.simulate_click(row.center(), Default::default());
        editor.read_with(visual, |editor, _| {
            assert!(editor.context_menu.is_none());
            assert_eq!(editor.selection(), 0..5);
            assert!(
                editor
                    .menu_items()
                    .iter()
                    .any(|(label, ..)| *label == i18n::t!("comments.new"))
            );
        });
    }

    #[test]
    fn floating_toolbar_stays_inside_pane_and_clear_of_active_line() {
        use gpui::Bounds;
        let content = |scale: f32| size(px(168. * scale), px(208. * scale));
        for scale in [0.75, 1., 1.5, 2.] {
            for width in [160., 300., 800.] {
                for height in [180., 400., 800.] {
                    let pane = Bounds::new(point(px(40.), px(60.)), size(px(width), px(height)));
                    for y in [60., 60. + height / 2., 60. + height - 24.] {
                        let caret = point(pane.right() - px(12.), px(y));
                        if let Some(toolbar) =
                            super::toolbar_placement(pane, caret, px(24.), scale, content(scale))
                        {
                            assert!(toolbar.left() >= pane.left());
                            assert!(toolbar.right() <= pane.right());
                            assert!(toolbar.top() >= pane.top());
                            assert!(toolbar.bottom() <= pane.bottom());
                            assert!(
                                toolbar.bottom() <= caret.y - px(8. * scale)
                                    || toolbar.top() >= caret.y + px(24. + 8. * scale)
                            );
                        }
                    }
                }
            }
        }
        let pane = Bounds::new(point(px(0.), px(0.)), size(px(600.), px(400.)));
        let below =
            super::toolbar_placement(pane, point(px(40.), px(20.)), px(24.), 1., content(1.))
                .unwrap();
        assert_eq!(below.top(), px(52.));
        assert!(below.size.height > px(100.));
        let above =
            super::toolbar_placement(pane, point(px(40.), px(360.)), px(24.), 1., content(1.))
                .unwrap();
        assert_eq!(above.bottom(), px(352.));
        // When both sides fit, prefer above rather than the larger free side.
        let tall = Bounds::new(pane.origin, size(px(600.), px(900.)));
        let preferred =
            super::toolbar_placement(tall, point(px(40.), px(350.)), px(24.), 1., content(1.))
                .unwrap();
        assert_eq!(preferred.bottom(), px(342.));
        let short = Bounds::new(pane.origin, size(px(600.), px(180.)));
        let clipped =
            super::toolbar_placement(short, point(px(40.), px(20.)), px(24.), 1., content(1.))
                .unwrap();
        assert!(clipped.size.height < below.size.height);
        assert!(
            super::toolbar_placement(pane, point(px(20.), px(-1.)), px(24.), 1., content(1.))
                .is_none()
        );
    }

    #[gpui::test]
    fn drag_copy_merge_hit_split_and_undo(cx: &mut TestAppContext) {
        use super::{Command, MenuAction, MenuGroup, TableAction};
        use gpui::MouseButton;
        cx.update(theme::init);
        let source = "| H | V | W |\n| --- | --- | --- |\n| a | b | e |\n| c | d | f |\n";
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = Editor::with_contents(None, source, cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(1000.), px(700.)));
        let [start, end] = editor.read_with(visual, |e, _| {
            ["d", "a"].map(|s| {
                e.painted
                    .iter()
                    .find(|p| p.projection.rich.text == s)
                    .unwrap()
                    .bounds
                    .center()
            })
        });
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        let head = editor.read_with(visual, |e, _| e.cursor);
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        editor.read_with(visual, |e, _| {
            assert_eq!((e.cursor, e.anchor), (head, head));
            assert_eq!(head, e.hit_test(end).unwrap());
        });
        visual.simulate_keystrokes("ctrl-c");
        visual.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "a\tb\r\nc\td"
            )
        });
        for split in [false, true] {
            visual.simulate_mouse_down(end, MouseButton::Right, Default::default());
            visual.simulate_mouse_up(end, MouseButton::Right, Default::default());
            let index = editor.read_with(visual, |e, _| {
                let items = e.menu_items();
                let is_cell_tool = |item: &super::MenuItem| {
                    matches!(
                        item.2,
                        MenuAction::Command(
                            Command::MergeCells | Command::Table(TableAction::Split)
                        )
                    )
                };
                assert!(!items.iter().any(is_cell_tool));
                let (index, group) = items
                    .iter()
                    .enumerate()
                    .find_map(|(index, item)| match item.2 {
                        MenuAction::Group(group @ MenuGroup::Table(_)) => Some((index, group)),
                        _ => None,
                    })
                    .unwrap();
                let children = super::group_items(group);
                assert!(is_cell_tool(&children[0]));
                assert_eq!(
                    children[0].1,
                    if split {
                        ui::Icon::SplitCells
                    } else {
                        ui::Icon::MergeCells
                    }
                );
                index
            });
            for _ in 0..index {
                visual.simulate_keystrokes("down");
            }
            visual.simulate_keystrokes("right enter");
            editor.read_with(visual, |e, _| {
                let merged = e.painted.iter().find(|p| p.row == 2).unwrap();
                assert_eq!(merged.projection.rich.text, "a\nb\nc\nd");
                assert_eq!(merged.merged.is_some(), !split);
                if !split {
                    assert!(merged.bounds.contains(&start));
                    let hit = e.hit_test(start).unwrap();
                    let (table, cell) = e.cell_at(hit).unwrap();
                    assert_eq!((cell.row, cell.column), (2, 0));
                    assert_eq!(
                        e.table_arrow_cell(&table, &cell, true, false)
                            .unwrap()
                            .column,
                        2
                    );
                    assert!(e.table_arrow_cell(&table, &cell, true, true).is_none());
                }
            });
        }
        editor.update(visual, |e, cx| {
            assert!(e.history_step(false, false, cx));
            assert!(e.buffer.rope().to_string().contains("| ^ | ^ | f |"));
            assert!(e.history_step(false, false, cx));
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }

    #[gpui::test]
    fn table_edges_select_and_drag_with_undo(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let original = "| H | V |\n| --- | ---: |\n| a | b |\n| c | d |\n";
        for column in [false, true] {
            let (editor, visual) = cx.add_window_view(|window, cx| {
                let editor = Editor::with_contents(None, original, cx);
                window.focus(&editor.focus, cx);
                editor
            });
            visual.simulate_resize(size(px(1200.), px(800.)));
            let (start, end) = editor.read_with(visual, |editor, _| {
                let cell = |row, col| {
                    editor
                        .painted
                        .iter()
                        .find(|item| {
                            item.row == row && item.table.as_ref().is_some_and(|(_, c)| *c == col)
                        })
                        .unwrap()
                        .bounds
                };
                if column {
                    let (a, b) = (cell(0, 0), cell(0, 1));
                    (
                        point(a.center().x, a.top() - px(8.)),
                        point(b.center().x, b.top() - px(8.)),
                    )
                } else {
                    let (a, b) = (cell(2, 0), cell(3, 0));
                    (
                        point(a.left() - px(8.), a.center().y),
                        point(b.left() - px(8.), b.center().y),
                    )
                }
            });
            visual.simulate_mouse_move(start, None, Default::default());
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.surface_cursor(start), gpui::CursorStyle::OpenHand);
                let header = editor.painted.iter().find(|p| p.row == 0).unwrap();
                assert_eq!(
                    header.bounds.top() - editor.bounds.unwrap().top(),
                    px(super::TABLE_HANDLE_HEIGHT)
                );
            });
            // The hover delay can expire while the handle is pressed.
            visual.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
            visual.executor().run_until_parked();
            visual.executor().advance_clock(super::TABLE_TOOLBAR_DELAY);
            let grip = visual.debug_bounds("table-drag-grip").unwrap();
            let toolbar = visual.debug_bounds("table-edge-controls").unwrap();
            visual.simulate_mouse_up(start, gpui::MouseButton::Left, Default::default());
            assert_eq!(visual.debug_bounds("table-drag-grip"), Some(grip));
            assert_eq!(visual.debug_bounds("table-edge-controls"), Some(toolbar));
            editor.read_with(visual, |editor, _| {
                let table = editor.table_at(0).unwrap();
                assert!(editor.table_cell_selected(&table, 2, 0));
                assert_eq!(editor.table_cell_selected(&table, 3, 0), column);
                assert_eq!(editor.buffer.rope().to_string(), original);
            });
            visual.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
            assert_eq!(visual.debug_bounds("table-drag-grip"), Some(grip));
            assert_eq!(visual.debug_bounds("table-edge-controls"), Some(toolbar));
            visual.simulate_mouse_move(
                start + point(px(1.), px(1.)),
                Some(gpui::MouseButton::Left),
                Default::default(),
            );
            assert_eq!(visual.debug_bounds("table-drag-grip"), Some(grip));
            assert_eq!(visual.debug_bounds("table-edge-controls"), Some(toolbar));
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.surface_cursor(start), gpui::CursorStyle::ClosedHand);
                assert!(editor.table_interaction.drop_target().is_none());
            });
            visual.simulate_mouse_move(end, Some(gpui::MouseButton::Left), Default::default());
            assert!(visual.debug_bounds("table-drag-grip").is_none());
            assert!(visual.debug_bounds("table-edge-controls").is_none());
            editor.read_with(visual, |editor, _| {
                let (action, indicator) = editor
                    .table_interaction
                    .drop_target()
                    .expect("visible insertion target");
                assert_eq!(editor.surface_cursor(end), gpui::CursorStyle::ClosedHand);
                if column {
                    assert!(matches!(action, language::TableAction::MoveColumn(1)));
                    assert_eq!(indicator.size.width, px(2.));
                } else {
                    assert!(matches!(action, language::TableAction::MoveRow(3)));
                    assert_eq!(indicator.size.height, px(2.));
                }
            });
            visual.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
            editor.read_with(visual, |editor, _| {
                assert!(editor.table_interaction.drop_target().is_none());
                assert!(!editor.table_interaction.is_dragging());
                assert_eq!(
                    editor.buffer.rope().to_string(),
                    if column {
                        "| V | H |\n| ---: | --- |\n| b | a |\n| d | c |\n"
                    } else {
                        "| H | V |\n| --- | ---: |\n| c | d |\n| a | b |\n"
                    }
                );
            });
            visual.simulate_keystrokes("ctrl-z");
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.buffer.rope().to_string(), original)
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    fn dismissing_table_controls_cancels_delay_and_pending_drop(cx: &mut TestAppContext) {
        use std::time::Duration;

        cx.update(theme::init);
        let source = "| H | V |\n| --- | --- |\n| a | b |\n| c | d |\n";
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |_| {});
        visual.simulate_resize(size(px(1000.), px(700.)));
        let (start, end) = editor.read_with(visual, |editor, _| {
            let handle = |row| {
                let bounds = editor
                    .painted
                    .iter()
                    .find(|item| {
                        item.row == row && item.table.as_ref().is_some_and(|(_, col)| *col == 0)
                    })
                    .unwrap()
                    .bounds;
                point(bounds.left() - px(8.), bounds.center().y)
            };
            (handle(2), handle(3))
        });
        visual.simulate_mouse_move(start, None, Default::default());
        visual.executor().run_until_parked();
        visual.executor().advance_clock(Duration::from_millis(100));
        visual.update(|_, cx| {
            editor.update(cx, |editor, cx| {
                assert!(editor.table_interaction.toolbar_delay.is_some());
                editor.dismiss_popups(cx);
                assert!(editor.table_interaction.toolbar_delay.is_none());
                editor.hover_table(start, cx);
            });
        });
        visual.executor().run_until_parked();
        visual.executor().advance_clock(Duration::from_millis(100));
        editor.read_with(visual, |editor, _| {
            assert!(editor.table_interaction.hover.is_some());
            assert!(editor.table_interaction.toolbar().is_none());
        });
        visual.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, gpui::MouseButton::Left, Default::default());
        visual.update(|_, cx| {
            editor.update(cx, |editor, cx| {
                assert!(editor.table_interaction.drop_target().is_some());
                editor.dismiss_popups(cx);
                assert!(editor.table_interaction.has_selection());
                assert!(!editor.table_interaction.is_dragging());
                assert!(editor.table_interaction.drop_target().is_none());
            });
        });
        visual.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
        visual.simulate_keystrokes("escape");
        visual.executor().advance_clock(super::TABLE_TOOLBAR_DELAY);
        editor.read_with(visual, |editor, _| {
            assert!(!editor.table_interaction.has_selection());
            assert!(editor.table_interaction.toolbar().is_none());
            assert_eq!(editor.buffer.rope().to_string(), source);
        });
    }

    #[gpui::test]
    fn table_hover_actions_edit_the_target_and_undo(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let original = "| H | V |\n| --- | --- |\n| a | b |\n| c | d |\n";
        for (column, width) in [(false, 600.), (false, 1200.), (true, 600.), (true, 1200.)] {
            for action in 0..if column { 9 } else { 4 } {
                let (editor, visual) = cx.add_window_view(|window, cx| {
                    let editor = Editor::with_contents(None, original, cx);
                    window.focus(&editor.focus, cx);
                    editor
                });
                visual.simulate_resize(size(px(width), px(800.)));
                let target = editor.read_with(visual, |editor, _| {
                    let row = editor
                        .painted
                        .iter()
                        .find(|row| {
                            row.row == if column { 0 } else { 2 }
                                && row.table.as_ref().is_some_and(|(_, column)| *column == 0)
                        })
                        .unwrap();
                    if column {
                        point(row.bounds.center().x, row.bounds.top() - px(8.))
                    } else {
                        point(row.bounds.left() - px(5.), row.bounds.center().y)
                    }
                });
                visual.simulate_mouse_move(target, None, Default::default());
                assert!(visual.debug_bounds("table-drag-grip").is_some());
                editor.read_with(visual, |editor, _| {
                    assert!(editor.table_interaction.toolbar().is_none());
                    let hover = editor.table_interaction.hover.as_ref().unwrap();
                    if column {
                        assert_eq!(hover.grip.size, size(px(12.), px(6.)));
                        assert_eq!(hover.buttons.bottom(), hover.grip.top() - px(4.));
                        let pane = editor.bounds.unwrap();
                        assert_eq!(
                            hover.buttons.left(),
                            (hover.grip.center().x - hover.buttons.size.width / 2.)
                                .clamp(pane.left(), pane.right() - hover.buttons.size.width)
                        );
                        let header = editor.painted.iter().find(|p| p.row == 0).unwrap();
                        assert!(hover.buttons.bottom() <= header.bounds.top());
                        assert_eq!(header.bounds.top() - hover.grip.bottom(), px(5.));
                    } else {
                        assert_eq!(hover.grip.size, size(px(6.), px(12.)));
                        if hover.grip.left() - px(32.) < editor.bounds.unwrap().left() {
                            assert_eq!(hover.buttons.top(), hover.grip.bottom() + px(4.));
                        } else {
                            assert_eq!(hover.buttons.right(), hover.grip.left() - px(4.));
                        }
                    }
                    if !column {
                        let first = editor
                            .painted
                            .iter()
                            .find(|p| p.row == 2 && p.table.as_ref().is_some_and(|(_, c)| *c == 0))
                            .unwrap();
                        assert!(hover.buttons.right() <= first.bounds.left());
                        assert_eq!(first.bounds.left() - hover.grip.right(), px(5.));
                        assert_eq!(hover.buttons.size.width, px(28.));
                    }
                });
                visual.executor().run_until_parked();
                visual
                    .executor()
                    .advance_clock(std::time::Duration::from_millis(199));
                editor.read_with(visual, |editor, _| {
                    assert!(editor.table_interaction.toolbar().is_none())
                });
                visual
                    .executor()
                    .advance_clock(std::time::Duration::from_millis(1));
                let button = visual
                    .debug_bounds(
                        [
                            "table-edge-action-0",
                            "table-edge-action-1",
                            "table-edge-action-2",
                            "table-edge-action-3",
                            "table-edge-action-4",
                            "table-edge-action-5",
                            "table-edge-action-6",
                            "table-edge-action-7",
                            "table-edge-action-8",
                        ][action],
                    )
                    .unwrap();
                visual.simulate_click(button.center(), Default::default());
                let changed =
                    editor.read_with(visual, |editor, _| editor.buffer.rope().to_string());
                if column {
                    let expected = match action {
                        0 => original.to_owned(),
                        1 => original.replace("| a | b |\n| c | d |", "| c | d |\n| a | b |"),
                        2 => {
                            "|  | H | V |\n| --- | --- | --- |\n|  | a | b |\n|  | c | d |\n".into()
                        }
                        3 => {
                            "| H |  | V |\n| --- | --- | --- |\n| a |  | b |\n| c |  | d |\n".into()
                        }
                        4 => original.replace("| --- | --- |", "| :--- | :--- |"),
                        5 => original.replace("| --- | --- |", "| ---: | :--- |"),
                        6 => original.replace("| --- | --- |", "| :---: | :--- |"),
                        7 => "| H | H | V |\n| --- | --- | --- |\n| a | a | b |\n| c | c | d |\n"
                            .into(),
                        _ => "| V |\n| --- |\n| b |\n| d |\n".into(),
                    };
                    assert_eq!(changed, expected);
                } else {
                    let expected = match action {
                        0 => original.replace("| a | b |", "|  |  |\n| a | b |"),
                        1 => original.replace("| a | b |", "| a | b |\n|  |  |"),
                        2 => original.replace("| a | b |", "| a | b |\n| a | b |"),
                        _ => original.replace("| a | b |\n", ""),
                    };
                    assert_eq!(changed, expected);
                }
                visual.simulate_keystrokes("ctrl-z");
                editor.read_with(visual, |editor, _| {
                    assert_eq!(editor.buffer.rope().to_string(), original);
                });
                visual.update(|window, _| window.remove_window());
            }
        }
    }
}
