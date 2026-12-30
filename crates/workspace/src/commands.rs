use super::*;
use crate::docks::Panel;
use crate::navigation::Navigate;
use crate::tab_menu::{CloseScope, CloseTabs};
use drawing_ui::CanvasCommand;
use editor::{Block, Command as TextCommand, Paragraph, WritingMode};

#[derive(Clone, Copy, Debug, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub(super) enum ViewShortcut {
    Writing(WritingMode),
    Fullscreen,
}

pub(super) fn init(cx: &mut App) {
    use ViewShortcut::*;
    use settings::shortcuts::Shortcut;
    // Register alongside dock shortcuts so a user's workspace binding
    // takes priority over these defaults even with the document focused.
    let workspace = Some("Workspace");
    settings::shortcuts::register(
        cx,
        [
            Shortcut::new(
                "app_menu.focus",
                Writing(WritingMode::Focus),
                workspace,
                &["f8"],
            ),
            Shortcut::new(
                "app_menu.typewriter",
                Writing(WritingMode::Typewriter),
                workspace,
                &["f9"],
            ),
            Shortcut::new(
                "app_menu.immersive",
                Writing(WritingMode::Immersive),
                workspace,
                &["f10"],
            ),
            Shortcut::new(
                "app_menu.fullscreen",
                Fullscreen,
                workspace,
                if cfg!(target_os = "macos") {
                    &["cmd-alt-f"]
                } else {
                    &["f11"]
                },
            ),
        ],
    );
}

/// Build metadata belongs to the Note binary, not the workspace crate.
pub struct BuildInfo {
    pub version: &'static str,
    pub commit: Option<&'static str>,
}

impl Global for BuildInfo {}

pub struct CheckForUpdates;
impl EventEmitter<CheckForUpdates> for Workspace {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallReviewSkill {
    Codex,
    Claude,
    Generic,
}
impl EventEmitter<InstallReviewSkill> for Workspace {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Category {
    File,
    Edit,
    Selection,
    Format,
    Review,
    View,
    Go,
    Window,
    Help,
    Recent,
    Images,
    InstallSkills,
}

impl Category {
    pub const TOP_LEVEL: [Self; 9] = [
        Self::File,
        Self::Edit,
        Self::Selection,
        Self::Format,
        Self::Review,
        Self::View,
        Self::Go,
        Self::Window,
        Self::Help,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::File => "app_menu.file",
            Self::Edit => "app_menu.edit",
            Self::Selection => "app_menu.selection",
            Self::Format => "app_menu.format",
            Self::Review => "app_menu.review",
            Self::InstallSkills => "app_menu.install_skills",
            Self::View => "app_menu.view",
            Self::Go => "app_menu.go",
            Self::Window => "app_menu.window",
            Self::Help => "app_menu.help",
            Self::Recent => "app_menu.open_recent",
            Self::Images => "settings.images",
        }
    }

    pub fn adjacent(self, previous: bool) -> Self {
        let step = if previous {
            Self::TOP_LEVEL.len() - 1
        } else {
            1
        };
        Self::TOP_LEVEL[(self as usize + step) % Self::TOP_LEVEL.len()]
    }

    pub fn items(self, workspace: &Workspace, cx: &App) -> Vec<Item> {
        use Command::*;
        use Item as I;
        match self {
            Self::File => {
                let drawing = workspace
                    .active_menu_document()
                    .and_then(DocumentView::drawing)
                    .is_some();
                let mut items = vec![
                    I::new("welcome.new_file", NewFile).key(if drawing { "" } else { "mod+N" }),
                    I::new("files.new_whiteboard", NewWhiteboard).key(if drawing {
                        "mod+N"
                    } else {
                        "mod+Alt+N"
                    }),
                    I::new("welcome.open_file", OpenFile).key("mod+O").group(),
                    I::new("workspace.open_folder", OpenFolder).binding(),
                    I::new(Self::Recent.label(), MenuAction::Submenu(Self::Recent)),
                ];
                items.push(I::new("app_menu.save", Save).key("mod+S").group());
                items.push(I::new("app_menu.save_as", SaveAs));
                items.push(I::new("app_menu.export_pdf", ExportPdf));
                items.push(I::new(
                    Self::Images.label(),
                    MenuAction::Submenu(Self::Images),
                ));
                items.extend(
                    crate::tab_menu::CLOSE_ITEMS
                        .into_iter()
                        .map(|(scope, label, _)| {
                            match scope {
                                CloseScope::Current => I::new("app_menu.close_tab", Close(scope))
                                    .key("mod+W")
                                    .group(),
                                // Close All's binding only works within the tab context menu.
                                CloseScope::All => I::new(label, Close(scope)),
                                _ => I::new(label, Close(scope)).binding(),
                            }
                        }),
                );
                items.extend([
                    Item {
                        label: i18n::Message::new(workspace.pin_label(workspace.active)),
                        ..I::new("tabs.pin", TogglePinTab).binding()
                    },
                    I::new("settings.title", Settings).binding().group(),
                    I::new("app_menu.quit", CloseWindow).group(),
                ]);
                items
            }
            Self::Images => {
                use editor::ImageAction::*;
                [
                    UploadAll,
                    DownloadAll,
                    CopyPublished,
                    ExportPublished,
                    Check,
                    Unused,
                ]
                .into_iter()
                .filter(|action| action.available(settings::get(cx)))
                .map(|action| I::text(action.label_key(), TextCommand::Images(action)))
                .collect()
            }
            Self::Recent => {
                let mut items = vec![I::new("app_menu.reopen_closed", ReopenClosed)];
                for (kind, paths) in [
                    (RecentKind::File, &workspace.recent_files),
                    (RecentKind::Folder, &workspace.recent_folders),
                ] {
                    items.extend(paths.iter().enumerate().map(|(index, path)| Item {
                        id: format!("recent-{kind:?}-{index}"),
                        label: i18n::display_path(path).into(),
                        action: OpenRecent(kind, path.clone()).into(),
                        shortcut: ShortcutHint::None,
                        separator: index == 0,
                    }));
                }
                items.push(I::new("app_menu.clear_recent", ClearRecent).group());
                items
            }
            Self::Edit => vec![
                I::edit("app_menu.undo", TextCommand::Undo, CanvasCommand::Undo).key("mod+Z"),
                I::edit("app_menu.redo", TextCommand::Redo, CanvasCommand::Redo).key("mod+Shift+Z"),
                I::edit("editor.cut", TextCommand::Cut, CanvasCommand::Cut)
                    .key("mod+X")
                    .group(),
                I::edit("editor.copy", TextCommand::Copy, CanvasCommand::Copy).key("mod+C"),
                I::edit("editor.paste", TextCommand::Paste, CanvasCommand::Paste).key("mod+V"),
                I::new("app_menu.find", Search(false)).binding().group(),
                I::new("app_menu.replace", Search(true)).binding(),
                I::new("project_search.title", ProjectSearch).key("mod+Shift+F"),
            ],
            Self::Selection => vec![
                I::edit(
                    "editor.select_all",
                    TextCommand::SelectAll,
                    CanvasCommand::SelectAll,
                )
                .key("mod+A"),
                I::edit(
                    "app_menu.deselect",
                    TextCommand::Deselect,
                    CanvasCommand::Deselect,
                ),
            ],
            Self::Format => vec![
                I::text("editor.bold", TextCommand::Bold).binding(),
                I::text("editor.italic", TextCommand::Italic).binding(),
                I::text("editor.strike", TextCommand::Strikethrough),
                I::text("editor.code", TextCommand::Code),
                I::text("editor.highlight", TextCommand::Highlight),
                I::text("editor.clear_format", TextCommand::ClearFormat),
                I::text("editor.heading1", TextCommand::Heading(1)).group(),
                I::text("editor.heading2", TextCommand::Heading(2)),
                I::text("editor.heading3", TextCommand::Heading(3)),
                I::text("editor.heading4", TextCommand::Heading(4)),
                I::text("editor.heading5", TextCommand::Heading(5)),
                I::text("editor.heading6", TextCommand::Heading(6)),
                I::text("editor.body", TextCommand::Paragraph(Paragraph::Body)),
                I::text(
                    "editor.bullet_list",
                    TextCommand::Paragraph(Paragraph::Unordered),
                )
                .group(),
                I::text(
                    "editor.numbered_list",
                    TextCommand::Paragraph(Paragraph::Ordered),
                ),
                I::text("editor.task_list", TextCommand::Paragraph(Paragraph::Task)),
                I::text("editor.quote", TextCommand::Paragraph(Paragraph::Quote)),
                I::text("editor.table", TextCommand::InsertTable)
                    .binding()
                    .group(),
                I::text("editor.callout", TextCommand::InsertBlock(Block::Callout)),
                I::text("editor.code_block", TextCommand::InsertBlock(Block::Code)),
                I::text("editor.rule", TextCommand::InsertBlock(Block::Rule)),
            ],
            Self::Review => vec![
                I::text("comments.new", TextCommand::AddComment).binding(),
                I::new("comments.current", ShowComments),
                I::new("app_menu.copy_review", CopyReviewInvocation).group(),
                I::new("comments.session_changes", ReviewChanges),
                I::new(
                    Self::InstallSkills.label(),
                    MenuAction::Submenu(Self::InstallSkills),
                )
                .group(),
            ],
            Self::InstallSkills => vec![
                I::new("app_menu.codex", InstallSkill(InstallReviewSkill::Codex)),
                I::new("app_menu.claude", InstallSkill(InstallReviewSkill::Claude)),
                I::new(
                    "app_menu.generic",
                    InstallSkill(InstallReviewSkill::Generic),
                ),
            ],
            Self::View => vec![
                I::new("command_palette.title", ShowPalette).key("mod+Shift+P"),
                I::new("workspace.files", TogglePanel(Panel::Project)).group(),
                I::new("editor.outline", TogglePanel(Panel::Outline)),
                I::new("comments.title", TogglePanel(Panel::Comments)),
                I::new("timeline.title", TogglePanel(Panel::Timeline)),
                I::new("app_menu.drawing_tools", TogglePanel(Panel::DrawingTools)),
                I::text("app_menu.source", TextCommand::Source)
                    .binding()
                    .group(),
                I::text(
                    "app_menu.immersive",
                    TextCommand::Writing(WritingMode::Immersive),
                )
                .binding()
                .group(),
                I::text("app_menu.focus", TextCommand::Writing(WritingMode::Focus)).binding(),
                I::text(
                    "app_menu.typewriter",
                    TextCommand::Writing(WritingMode::Typewriter),
                )
                .binding(),
                I::new("app_menu.fullscreen", Fullscreen).binding(),
                I::new("app_menu.cards", ToggleCards).group(),
                I::text("onboarding.vim", TextCommand::ToggleVim).key("F6"),
            ],
            Self::Go => vec![
                I::new("workspace.file_finder", FileFinder).binding(),
                I::new("app_menu.go_back", Jump(Navigate::Back))
                    .binding()
                    .group(),
                I::new("app_menu.go_forward", Jump(Navigate::Forward)).binding(),
                I::new("app_menu.previous_tab", Cycle(-1))
                    .key("Ctrl+Shift+Tab")
                    .group(),
                I::new("app_menu.next_tab", Cycle(1)).key("Ctrl+Tab"),
                I::text("app_menu.document_start", TextCommand::DocumentEdge(false))
                    .key(if cfg!(target_os = "macos") {
                        "Cmd+↑"
                    } else {
                        "Ctrl+Home"
                    })
                    .group(),
                I::text("app_menu.document_end", TextCommand::DocumentEdge(true)).key(
                    if cfg!(target_os = "macos") {
                        "Cmd+↓"
                    } else {
                        "Ctrl+End"
                    },
                ),
                I::new("app_menu.previous_match", SearchMatch(true))
                    .binding()
                    .group(),
                I::new("app_menu.next_match", SearchMatch(false)).binding(),
            ],
            Self::Window => {
                let mut items = vec![
                    I::new("app_menu.minimize", Minimize),
                    I::new("app_menu.zoom_window", Zoom),
                ];
                items.extend(
                    panes::ACTIONS
                        .iter()
                        .enumerate()
                        .map(|(i, &(action, label, _))| {
                            let item = I::new(label, Pane(action)).binding();
                            if matches!(i, 0 | 4 | 8) {
                                item.group()
                            } else {
                                item
                            }
                        }),
                );
                items.push(I::new("app_menu.close_window", CloseWindow).group());
                items
            }
            Self::Help => vec![
                I::new("app_menu.about", About),
                I::new("update.check", CheckUpdates),
                I::new("welcome.onboarding", Onboarding).group(),
                I::new(
                    "app_menu.docs",
                    Url("https://github.com/feeiyu/note#readme"),
                ),
                I::new(
                    "app_menu.feedback",
                    Url("https://github.com/feeiyu/note/issues"),
                ),
            ],
        }
    }
}

enum ShortcutHint {
    None,
    Fixed(&'static str),
    Configurable,
}

pub(super) struct Item {
    pub id: String,
    pub label: i18n::Message,
    pub action: MenuAction,
    shortcut: ShortcutHint,
    pub separator: bool,
}

impl Item {
    fn new(key: &'static str, action: impl Into<MenuAction>) -> Self {
        Self {
            id: key.to_owned(),
            label: i18n::Message::new(key),
            action: action.into(),
            shortcut: ShortcutHint::None,
            separator: false,
        }
    }

    fn text(key: &'static str, command: TextCommand) -> Self {
        Self::new(key, Command::Edit(command, None))
    }

    fn edit(key: &'static str, text: TextCommand, canvas: CanvasCommand) -> Self {
        Self::new(key, Command::Edit(text, Some(canvas)))
    }

    fn key(mut self, key: &'static str) -> Self {
        self.shortcut = if key.is_empty() {
            ShortcutHint::None
        } else {
            ShortcutHint::Fixed(key)
        };
        self
    }

    fn binding(mut self) -> Self {
        self.shortcut = ShortcutHint::Configurable;
        self
    }

    fn group(mut self) -> Self {
        self.separator = true;
        self
    }

    pub fn mac_key(&self, cx: &App) -> Option<String> {
        match self.shortcut {
            ShortcutHint::None => None,
            ShortcutHint::Configurable => {
                settings::shortcuts::primary(&self.id, cx).map(str::to_owned)
            }
            ShortcutHint::Fixed(keys) => Some(
                keys.to_ascii_lowercase()
                    .replace("mod", "cmd")
                    .replace('+', "-")
                    .replace('↑', "up")
                    .replace('↓', "down"),
            ),
        }
    }

    pub fn shortcut(&self, cx: &App) -> Option<String> {
        match self.shortcut {
            ShortcutHint::None => None,
            ShortcutHint::Configurable => settings::shortcuts::hint(&self.id, cx),
            ShortcutHint::Fixed(keys) => Some(keys.replace(
                "mod",
                if cfg!(target_os = "macos") {
                    "Cmd"
                } else {
                    "Ctrl"
                },
            )),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum RecentKind {
    File,
    Folder,
}

#[derive(Clone)]
pub(super) enum MenuAction {
    Run(Command),
    Submenu(Category),
}

impl From<Command> for MenuAction {
    fn from(command: Command) -> Self {
        Self::Run(command)
    }
}

impl MenuAction {
    pub fn submenu(&self) -> Option<Category> {
        match self {
            Self::Submenu(child) => Some(*child),
            Self::Run(_) => None,
        }
    }

    pub fn enabled(&self, workspace: &Workspace, cx: &App) -> bool {
        match self {
            Self::Run(command) => command.enabled(workspace, cx),
            Self::Submenu(Category::Images) => workspace
                .active_menu_document()
                .and_then(DocumentView::text)
                .is_some_and(|editor| editor.read(cx).markdown_snapshot().is_some()),
            Self::Submenu(_) => workspace.entry_page() != Some(onboarding::Page::FirstRun),
        }
    }
}

#[derive(Clone)]
pub(super) enum Command {
    Settings,
    NewFile,
    NewWhiteboard,
    OpenFile,
    FileFinder,
    OpenFolder,
    ReopenClosed,
    OpenRecent(RecentKind, PathBuf),
    ClearRecent,
    Save,
    SaveAs,
    ExportPdf,
    Close(CloseScope),
    TogglePinTab,
    Edit(TextCommand, Option<CanvasCommand>),
    Search(bool),
    SearchMatch(bool),
    ProjectSearch,
    TogglePanel(Panel),
    ShowComments,
    CopyReviewInvocation,
    ReviewChanges,
    InstallSkill(InstallReviewSkill),
    ShowPalette,
    ToggleCards,
    Fullscreen,
    Jump(Navigate),
    Cycle(isize),
    Pane(panes::PaneAction),
    Minimize,
    Zoom,
    CloseWindow,
    About,
    CheckUpdates,
    Onboarding,
    Url(&'static str),
}

impl Command {
    pub fn enabled(&self, workspace: &Workspace, cx: &App) -> bool {
        use Command::*;
        let document = workspace.active_menu_document();
        let text = || {
            document
                .and_then(DocumentView::text)
                .map(|editor| editor.read(cx))
        };
        match self {
            NewFile | NewWhiteboard | OpenFile | OpenFolder | FileFinder => {
                workspace.entry_page() != Some(onboarding::Page::FirstRun)
            }
            OpenRecent(..) => {
                !workspace.recent_open_pending
                    && workspace.entry_page() != Some(onboarding::Page::FirstRun)
            }
            ReopenClosed => {
                !workspace.recent_open_pending
                    && !workspace.closed_files.is_empty()
                    && workspace.entry_page() != Some(onboarding::Page::FirstRun)
            }
            ClearRecent => {
                !workspace.recent_open_pending
                    && (!workspace.recent_files.is_empty()
                        || !workspace.recent_folders.is_empty()
                        || !workspace.closed_files.is_empty())
            }
            Save | SaveAs => document.is_some_and(|document| {
                matches!(document, DocumentView::Text(_) | DocumentView::Drawing(_))
            }),
            ExportPdf => {
                !workspace.exporting_pdf && text().and_then(Editor::markdown_snapshot).is_some()
            }
            Close(scope) => {
                document.is_some()
                    && !workspace
                        .tab_targets(workspace.active, *scope, cx)
                        .is_empty()
            }
            Jump(direction) => workspace.can_navigate(*direction, cx),
            Cycle(_) => {
                document.is_some() && workspace.pane_indices(workspace.panes.active).len() > 1
            }
            Pane(action) => workspace.pane_action_enabled(*action, cx),
            TogglePinTab => document.is_some(),
            Edit(command, canvas) => {
                document
                    .and_then(|doc| doc.read_only_text(cx))
                    .is_some_and(|view| view.read(cx).supports(*command))
                    || text().is_some_and(|editor| editor.supports_command(*command))
                    || (canvas.is_some()
                        && document
                            .and_then(DocumentView::drawing)
                            .is_some_and(|drawing| drawing.read(cx).can_run_canvas_command()))
            }
            Search(_) => text().is_some(),
            SearchMatch(_) => text().is_some_and(Editor::can_navigate_search),
            ProjectSearch => workspace.entry_page().is_none(),
            ShowComments => text().is_some_and(Editor::is_markdown),
            CopyReviewInvocation => text()
                .is_some_and(|e| e.is_markdown() && e.path().and_then(|p| p.to_str()).is_some()),
            ReviewChanges => text().is_some_and(|e| e.review().active_session().is_some()),
            TogglePanel(panel) => {
                let kind = workspace.menu_panels(cx);
                workspace.entry_page().is_none() && panel.available(kind)
            }
            _ => true,
        }
    }

    pub fn checked(&self, workspace: &Workspace, cx: &App) -> bool {
        match self {
            Self::TogglePanel(panel) => {
                let kind = workspace.menu_panels(cx);
                !workspace.immersive(cx) && workspace.docks.is_panel_visible(*panel, kind)
            }
            Self::Edit(TextCommand::Writing(mode), _) => workspace
                .active_menu_document()
                .and_then(DocumentView::text)
                .is_some_and(|editor| editor.read(cx).writing_enabled(*mode)),
            Self::ToggleCards => ui::card_layout(cx),
            Self::Edit(command @ (TextCommand::Source | TextCommand::ToggleVim), _) => workspace
                .active_menu_document()
                .and_then(DocumentView::text)
                .is_some_and(|editor| match command {
                    TextCommand::Source => {
                        editor.read(cx).is_markdown() && editor.read(cx).is_source_mode()
                    }
                    _ => editor.read(cx).vim_enabled(),
                }),
            _ => false,
        }
    }
}

impl Workspace {
    pub(super) fn view_shortcut(
        &mut self,
        action: &ViewShortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = match *action {
            ViewShortcut::Writing(mode) => Command::Edit(TextCommand::Writing(mode), None),
            ViewShortcut::Fullscreen => Command::Fullscreen,
        };
        if command.enabled(self, cx) && self.app_menu.is_none() {
            self.run_app_menu_command(command, window, cx);
        } else {
            cx.propagate();
        }
    }

    pub(super) fn immersive(&self, cx: &App) -> bool {
        self.active_menu_document()
            .and_then(DocumentView::text)
            .is_some_and(|editor| editor.read(cx).writing_enabled(WritingMode::Immersive))
    }

    pub(super) fn exit_immersive(&self, cx: &mut Context<Self>) -> bool {
        if let Some(editor) = self.active_menu_document().and_then(DocumentView::text)
            && editor.read(cx).writing_enabled(WritingMode::Immersive)
        {
            editor.update(cx, |editor, cx| {
                editor.execute(TextCommand::Writing(WritingMode::Immersive), cx)
            });
            return true;
        }
        false
    }

    pub(super) fn active_menu_document(&self) -> Option<&DocumentView> {
        if self.entry_page().is_some() {
            return None;
        }
        self.tabs
            .iter()
            .find(|tab| tab.id == self.active)
            .map(|tab| &tab.editor)
    }

    pub(super) fn menu_panels(&self, cx: &App) -> docks::DockDocument {
        docks::DockDocument::of(self.active_menu_document(), cx)
    }

    pub(super) fn run_app_menu_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use Command::*;
        match command {
            Pane(action) => self.pane_action(&action, window, cx),
            Settings => self.open_settings(&settings_ui::OpenSettings, window, cx),
            NewFile => self.add_tab(None, window, cx),
            NewWhiteboard => self.add_drawing(None, window, cx),
            OpenFile => self.open_file_dialog(window, cx),
            FileFinder => self.show_file_finder(&crate::file_finder::Open, window, cx),
            OpenFolder => self.open_folder(&crate::project_panel::OpenFolder, window, cx),
            OpenRecent(kind, path) => self.open_recent(kind, path, window, cx),
            ReopenClosed => {
                if let Some(path) = self.closed_files.first().cloned() {
                    self.open_recent(RecentKind::File, path, window, cx);
                }
            }
            ClearRecent => {
                self.recent_files.clear();
                self.recent_folders.clear();
                self.closed_files.clear();
                cx.notify();
            }
            Save | SaveAs => {
                if let Some(document) = self.active_menu_document() {
                    document.save(matches!(command, SaveAs), window, cx);
                }
            }
            ExportPdf => self.export_pdf(window, cx),
            InstallSkill(agent) => cx.emit(agent),
            ShowComments => {
                if let Some(editor) = self.active_menu_document().and_then(DocumentView::text) {
                    editor.update(cx, |e, cx| e.show_active_review(cx));
                }
            }
            CopyReviewInvocation => {
                if let Some(editor) = self.active_menu_document().and_then(DocumentView::text) {
                    let e = editor.read(cx);
                    let target = if let Some(session) = e.review().active_session() {
                        format!("resume {}", session.id)
                    } else if let Some(path) = e.path().and_then(|p| p.to_str()) {
                        format!("start {}", release_channel::shell_argument(path))
                    } else {
                        return;
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(format!(
                        "{} review {target}",
                        ui::cli_hint()
                    )));
                    self.show_transient_notice(i18n::Message::new("app_menu.review_copied"), cx);
                }
            }
            ReviewChanges => {
                if let Some(session) = self
                    .active_menu_document()
                    .and_then(DocumentView::text)
                    .and_then(|e| e.read(cx).review().active_session())
                {
                    self.show_review_diff(self.active, session.id, None, window, cx);
                }
            }
            Close(CloseScope::Current) => self.close_tab(self.active, window, cx),
            Close(scope) => self.close_tabs_action(&CloseTabs { scope }, window, cx),
            TogglePinTab => self.toggle_pin(self.active, cx),
            Edit(text, canvas) => match self.active_menu_document() {
                Some(DocumentView::Text(editor)) => {
                    editor.update(cx, |editor, cx| editor.execute(text, cx));
                    if matches!(text, TextCommand::Writing(_)) {
                        self.focus_workspace(window, cx);
                    }
                }
                Some(DocumentView::Drawing(editor)) => {
                    if let Some(command) = canvas {
                        editor.update(cx, |editor, cx| {
                            editor.run_canvas_command(command, window, cx)
                        });
                    }
                }
                other => {
                    if let Some(view) = other.and_then(|doc| doc.read_only_text(cx)) {
                        view.update(cx, |view, cx| view.execute(text, cx))
                    }
                }
            },
            Search(replace) | SearchMatch(replace) => {
                if let Some(editor) = self.active_menu_document().and_then(DocumentView::text) {
                    editor.update(cx, |editor, cx| match command {
                        Search(_) => editor.open_search(replace, window, cx),
                        _ => editor.navigate_search(replace, cx),
                    });
                }
            }
            ProjectSearch => self.show_project_search(
                &crate::project_search_panel::ShowProjectSearch,
                window,
                cx,
            ),
            TogglePanel(panel) => {
                let kind = self.menu_panels(cx);
                if self.exit_immersive(cx) {
                    self.docks.show(panel, kind == docks::DockDocument::Drawing);
                } else {
                    self.docks.toggle(panel, kind);
                }
                cx.notify();
            }
            ShowPalette => self.toggle_command_palette(&crate::command_palette::Toggle, window, cx),
            Fullscreen => window.toggle_fullscreen(),
            ToggleCards => settings::update(cx, |settings| {
                settings.interface.card_layout = !settings.interface.card_layout;
            }),
            Jump(direction) => self.navigate(&direction, window, cx),
            Cycle(direction) => self.cycle_tab(direction, window, cx),
            Minimize => window.minimize_window(),
            Zoom => {
                window.zoom_window();
                cx.refresh_windows();
            }
            CloseWindow => self.request_close(window, cx),
            About => show_about(window, cx),
            CheckUpdates => {
                self.update_indicator
                    .update(cx, |indicator, cx| indicator.reveal(cx));
                cx.emit(CheckForUpdates);
            }
            Onboarding => self.entry_intent(onboarding::Intent::ReturnToOnboarding, window, cx),
            Url(url) => cx.open_url(url),
        }
    }
}

fn about_details(cx: &App) -> String {
    let info = cx.try_global::<BuildInfo>();
    let unavailable = i18n::t!("app_menu.unavailable");
    let version = info.map_or(unavailable, |info| info.version);
    let commit = info.and_then(|info| info.commit).unwrap_or(unavailable);
    let channel = release_channel::CHANNEL.name();
    let platform = format!("{} / {}", std::env::consts::OS, std::env::consts::ARCH);
    i18n::t!(
        "app_menu.about_details",
        version = version,
        commit = commit,
        channel = channel,
        platform = platform
    )
}

fn show_about(window: &mut Window, cx: &mut App) {
    let title = i18n::t!("app_menu.about_title", app = ui::APP_NAME);
    let details = about_details(cx);
    drop(window.prompt(
        PromptLevel::Info,
        &title,
        Some(&details),
        &[i18n::t!("common.ok")],
        cx,
    ));
}
