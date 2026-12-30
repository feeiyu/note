//! Zed-style directory roots and lazy expansion, without eagerly walking a tree.
use super::{file_icons, *};
use gpui::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

const INDENT: f32 = 20.;
const ROW_HEIGHT: f32 = 26.;
const ROW_INSET: f32 = 8.;
pub(super) const NAME_FONT_SIZE: f32 = 13.;
pub(super) const NAME_LINE_HEIGHT: f32 = 20.;

#[derive(Clone, Copy)]
struct RowStyle {
    ignored: bool,
    panel_focused: bool,
}

fn selection_border(row: usize, color: u32) -> Div {
    // Shared by existing and newly created rows; never changes text geometry.
    div()
        .debug_selector(move || format!("directory-focus-border-{row}"))
        .absolute()
        .inset_0()
        .border_1()
        .border_color(rgb(color))
}

fn entry_icon(path: &std::path::Path, is_dir: bool, expanded: bool) -> ui::Icon {
    if is_dir {
        return if expanded {
            ui::Icon::FolderOpen
        } else {
            ui::Icon::Folder
        };
    }
    file_icons::for_path(path)
}

struct PathTip {
    path: String,
    image_drag_offset: Option<Point<Pixels>>,
}

impl Render for PathTip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::configure(window, cx);
        let theme = theme::theme(cx);
        div()
            .debug_selector(|| "directory-path-tip".into())
            // GPUI anchors the drag preview at the original row, not the pointer.
            // Move the label clear of the Markdown insertion guide.
            .when_some(self.image_drag_offset, |tip, offset| {
                let gap = ui::scaled(16., cx);
                tip.relative().left(offset.x + gap).top(offset.y + gap)
            })
            .p_2()
            .max_w(ui::u(480.))
            .rounded_md()
            .border_1()
            .border_color(rgb(theme.border))
            .bg(rgb(theme.menu))
            .text_color(rgb(theme.text))
            .font(ui::font(cx))
            .text_size(ui::u(12.))
            .child(self.path.clone())
    }
}

actions!(workspace, [OpenFolder]);

pub(super) fn init(cx: &mut App) {
    if cx.has_global::<Initialized>() {
        return;
    }
    cx.set_global(Initialized);
    settings::shortcuts::register(
        cx,
        [settings::shortcuts::Shortcut::new(
            "workspace.open_folder",
            OpenFolder,
            Some("Workspace"),
            &["ctrl-k ctrl-o", "cmd-k cmd-o"],
        )],
    );
    cx.bind_keys([
        KeyBinding::new(
            "f2",
            super::project_actions::RenameEntry,
            Some("ProjectPanel"),
        ),
        KeyBinding::new(
            "delete",
            super::project_actions::TrashEntry,
            Some("ProjectPanel"),
        ),
        KeyBinding::new(
            "backspace",
            super::project_actions::TrashEntry,
            Some("ProjectPanel"),
        ),
        KeyBinding::new(
            "escape",
            super::project_actions::CancelProjectAction,
            Some("ProjectPanel"),
        ),
        KeyBinding::new("f2", NoAction, Some("ProjectNameInput")),
        KeyBinding::new("delete", NoAction, Some("ProjectNameInput")),
        KeyBinding::new("backspace", NoAction, Some("ProjectNameInput")),
    ]);
    // netrw file operations, scoped away from inline name editing.
    cx.bind_keys([
        KeyBinding::new(
            "%",
            super::project_actions::NewEntryFile,
            Some("ProjectPanel && navigating && vim"),
        ),
        KeyBinding::new(
            "d",
            super::project_actions::NewEntryDirectory,
            Some("ProjectPanel && navigating && vim"),
        ),
        KeyBinding::new(
            "shift-r",
            super::project_actions::RenameEntry,
            Some("ProjectPanel && navigating && vim"),
        ),
        KeyBinding::new(
            "shift-d",
            super::project_actions::DeleteEntry,
            Some("ProjectPanel && navigating && vim"),
        ),
    ]);
    for (key, action) in [
        ("down", Navigate::Next),
        ("up", Navigate::Previous),
        ("home", Navigate::First),
        ("end", Navigate::Last),
        ("right", Navigate::Expand),
        ("left", Navigate::Collapse),
        ("enter", Navigate::Open),
    ] {
        cx.bind_keys([KeyBinding::new(
            key,
            action,
            Some("ProjectPanel && navigating"),
        )]);
    }
    for (key, action) in [
        ("j", Navigate::Next),
        ("k", Navigate::Previous),
        ("g g", Navigate::First),
        ("shift-g", Navigate::Last),
        ("l", Navigate::Expand),
        ("h", Navigate::Collapse),
        ("t", Navigate::Open),
        ("-", Navigate::Parent),
    ] {
        cx.bind_keys([KeyBinding::new(
            key,
            action,
            Some("ProjectPanel && navigating && vim"),
        )]);
    }
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, gpui::Action)]
#[action(namespace = project_panel, no_json)]
enum Navigate {
    Next,
    Previous,
    First,
    Last,
    Expand,
    Collapse,
    Open,
    Parent,
}

struct Initialized;
impl Global for Initialized {}

// Only explicit file clicks participate in Ctrl selection. A path revealed
// by activating a tab must not silently become the first comparison input.
enum TreeSelection {
    Focus(PathBuf),
    Files(Vec<PathBuf>),
}

pub(super) struct ProjectMenu {
    pub position: Point<Pixels>,
    pub selected: Option<usize>,
}

impl ProjectMenu {
    pub fn new(position: Point<Pixels>) -> Self {
        Self {
            position,
            selected: None,
        }
    }
}

#[derive(Default)]
pub(super) struct Folders {
    pub(super) roots: Vec<PathBuf>,
    pub(super) expanded: BTreeSet<PathBuf>,
    pub(super) expand_pending: BTreeSet<PathBuf>,
    pub(super) directories: BTreeMap<PathBuf, Directory>,
    dialog_pending: bool,
    pub(super) error: Option<i18n::Message>,
    selection: Option<TreeSelection>,
    // Independent of focus and Ctrl selection, so navigating the tree keeps the base.
    pub(super) comparison_base: Option<PathBuf>,
    pub(super) focus: Option<FocusHandle>,
    pub(super) menu: Option<ProjectMenu>,
    pub(super) editing: Option<super::project_actions::NameEdit>,
    pub(super) busy: bool,
    pub(super) pending_move: Option<(PathBuf, PathBuf)>,
    pub(super) watch: Option<super::fs_watch::FsWatch>,
    pub(super) scan_options: ScanOptions,
    pub(super) scroll: ScrollHandle,
    pub(super) reveal: std::cell::Cell<bool>,
    generation: u64,
    pub(super) reload_requested: BTreeSet<PathBuf>,
}

impl Folders {
    pub(super) fn select_one(&mut self, path: Option<PathBuf>) {
        self.selection = path.map(TreeSelection::Focus);
    }

    pub(super) fn selected(&self) -> Option<&PathBuf> {
        match self.selection.as_ref()? {
            TreeSelection::Focus(path) => Some(path),
            TreeSelection::Files(files) => files.last(),
        }
    }

    pub(super) fn marked(&self) -> &[PathBuf] {
        match &self.selection {
            Some(TreeSelection::Files(files)) => files,
            _ => &[],
        }
    }

    fn toggle_file(&mut self, path: &PathBuf) {
        let Some(TreeSelection::Files(files)) = &mut self.selection else {
            self.selection = Some(TreeSelection::Files(vec![path.clone()]));
            return;
        };
        if let Some(i) = files.iter().position(|p| p == path) {
            files.remove(i);
        } else {
            files.push(path.clone());
        }
    }

    pub(super) fn comparison_paths(&self) -> Option<[&PathBuf; 2]> {
        let paths = match self.marked() {
            [first, second] => [first, second],
            [] | [_] => {
                let base = self.comparison_base.as_ref()?;
                let target = self.selected()?;
                if base == target || !base.is_file() || !target.is_file() {
                    return None;
                }
                [base, target]
            }
            _ => return None,
        };
        paths
            .iter()
            .all(|p| DocumentKind::for_path(p) == DocumentKind::Markdown)
            .then_some(paths)
    }

    // Match folder_rows' preorder and retain cached entries during refresh.
    // Loading placeholders are not selectable.
    fn visible_entries(&self) -> Vec<(PathBuf, bool)> {
        fn visit(folders: &Folders, path: &PathBuf, is_dir: bool, rows: &mut Vec<(PathBuf, bool)>) {
            rows.push((path.clone(), is_dir));
            if is_dir
                && folders.expanded.contains(path)
                && let Some(Directory::Loaded(entries) | Directory::Loading(_, Some(entries))) =
                    folders.directories.get(path)
            {
                for entry in entries {
                    visit(folders, &entry.path, entry.is_dir, rows);
                }
            }
        }
        let mut rows = Vec::new();
        for root in &self.roots {
            visit(self, root, true, &mut rows);
        }
        rows
    }

    pub(super) fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    pub(super) fn title_root(&self, file: Option<&std::path::Path>) -> Option<&std::path::Path> {
        file.and_then(|file| {
            self.roots
                .iter()
                .filter(|root| file.starts_with(root))
                .max_by_key(|root| root.components().count())
        })
        .map(|path| path.as_path())
    }
}

pub(super) enum Directory {
    Loading(u64, Option<Vec<Entry>>),
    Loaded(Vec<Entry>),
    Failed,
}

pub(super) struct Entry {
    path: PathBuf,
    is_dir: bool,
    is_symlink: bool,
    ignored: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct ScanOptions {
    hide_gitignore: bool,
    exclusions: Vec<String>,
    inclusions: Vec<String>,
}

impl ScanOptions {
    pub(super) fn from_settings(cx: &App) -> Self {
        let settings = settings::get(cx);
        Self {
            hide_gitignore: settings.project_panel.hide_gitignore,
            exclusions: settings.file_scan_exclusions.clone(),
            inclusions: settings.file_scan_inclusions.clone(),
        }
    }

    pub(super) fn filters(&self) -> std::io::Result<ScanFilters> {
        fn compile(patterns: &[String]) -> std::io::Result<globset::GlobSet> {
            let mut builder = globset::GlobSetBuilder::new();
            for pattern in patterns {
                builder.add(globset::Glob::new(pattern).map_err(std::io::Error::other)?);
            }
            builder.build().map_err(std::io::Error::other)
        }
        Ok(ScanFilters {
            exclusions: compile(&self.exclusions)?,
            inclusions: compile(&self.inclusions)?,
        })
    }
}

pub(super) struct ScanFilters {
    exclusions: globset::GlobSet,
    inclusions: globset::GlobSet,
}

impl ScanFilters {
    pub(super) fn allows(&self, path: &std::path::Path, ignored: bool) -> bool {
        let name = path.file_name().unwrap_or_default();
        !self.exclusions.is_match(path)
            && !self.exclusions.is_match(name)
            && (!ignored || self.inclusions.is_match(path) || self.inclusions.is_match(name))
    }
}

#[cfg(test)]
fn read_directory(path: &std::path::Path) -> std::io::Result<Vec<Entry>> {
    scan_directory(path, &ScanOptions::default())
}

fn scan_directory(path: &std::path::Path, options: &ScanOptions) -> std::io::Result<Vec<Entry>> {
    let filters = options.filters()?;
    // Both passes are shallow. Keep ignored entries visible (muted) by default,
    // independently of exclusions, matching Zed's project-panel policy.
    let visible = ignore::WalkBuilder::new(path)
        .max_depth(Some(1))
        .hidden(false)
        .ignore(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .parents(true)
        .require_git(false)
        .build()
        .map(|entry| {
            entry
                .map(|entry| entry.path().to_owned())
                .map_err(std::io::Error::other)
        })
        .collect::<std::io::Result<BTreeSet<_>>>()?;
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let path = entry.path();
        let ignored = !visible.contains(&path);
        if !filters.allows(&path, options.hide_gitignore && ignored) {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_file() && DocumentKind::is_comment_file(&path) {
            continue;
        }
        entries.push(Entry {
            is_dir: kind.is_dir() || (kind.is_symlink() && path.is_dir()),
            is_symlink: kind.is_symlink(),
            path,
            ignored,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.path.file_name().cmp(&b.path.file_name()))
    });
    Ok(entries)
}

impl Workspace {
    fn navigate_project(&mut self, action: &Navigate, window: &mut Window, cx: &mut Context<Self>) {
        if self.folders.editing.is_some() || self.folders.menu.is_some() || self.folders.busy {
            return;
        }
        let rows = self.folders.visible_entries();
        if rows.is_empty() {
            return;
        }
        let current = rows
            .iter()
            .position(|(path, _)| Some(path) == self.folders.selected());
        let index = match action {
            Navigate::First => 0,
            Navigate::Last => rows.len() - 1,
            Navigate::Next => current.map_or(0, |i| (i + 1).min(rows.len() - 1)),
            Navigate::Previous => current.map_or(0, |i| i.saturating_sub(1)),
            _ => current.unwrap_or(0),
        };
        let (path, is_dir) = &rows[index];
        let mut selected = path.clone();
        match action {
            Navigate::Open if !is_dir => {
                self.folders.select_one(Some(selected));
                self.open_path(path.clone(), window, cx);
                return;
            }
            Navigate::Expand | Navigate::Open if *is_dir => {
                if self.folders.expanded.insert(path.clone()) {
                    self.load_directory(path.clone(), cx);
                } else if matches!(action, Navigate::Open) {
                    self.folders.expanded.remove(path);
                    self.folders
                        .expand_pending
                        .retain(|entry| !entry.starts_with(path));
                } else if let Some((child, _)) = rows.get(index + 1)
                    && child.parent() == Some(path.as_path())
                {
                    selected = child.clone();
                }
            }
            Navigate::Collapse | Navigate::Parent => {
                if matches!(action, Navigate::Collapse) && self.folders.expanded.remove(path) {
                    self.folders
                        .expand_pending
                        .retain(|entry| !entry.starts_with(path));
                } else if !self.folders.roots.contains(path)
                    && let Some((parent, _)) = rows
                        .iter()
                        .find(|(candidate, _)| Some(candidate.as_path()) == path.parent())
                {
                    selected = parent.clone();
                    // Like Zed, left/h collapses the parent if the selected
                    // entry itself cannot be collapsed.
                    if matches!(action, Navigate::Collapse) {
                        self.folders.expanded.remove(parent);
                        self.folders
                            .expand_pending
                            .retain(|entry| !entry.starts_with(parent));
                    }
                }
            }
            _ => {}
        }
        self.folders.select_one(Some(selected));
        self.folders.reveal.set(true);
        cx.notify();
    }

    pub(super) fn expand_all(
        &mut self,
        _: &super::project_actions::ExpandAll,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.folders.menu = None;
        if self.folders.busy {
            return;
        }
        let Some(selected) = self.folders.selected().cloned() else {
            return;
        };
        if !selected.is_dir() {
            return;
        }
        let roots = if self.folders.roots.contains(&selected) {
            self.folders.roots.clone()
        } else {
            vec![selected]
        };
        for path in roots {
            self.folders.expanded.insert(path.clone());
            self.folders.expand_pending.insert(path.clone());
            self.load_directory(path, cx);
        }
        cx.notify();
    }

    pub(super) fn collapse_all(
        &mut self,
        _: &super::project_actions::CollapseAll,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.folders.menu = None;
        if self.folders.busy {
            return;
        }
        let Some(selected) = self.folders.selected().cloned() else {
            return;
        };
        if self.folders.roots.contains(&selected) {
            self.folders.expanded.clear();
            self.folders.expand_pending.clear();
            // Match Zed: keep the only root visible, but collapse multiple roots.
            if self.folders.roots.len() == 1 {
                self.folders.expanded.insert(selected);
            }
        } else if selected.is_dir() {
            self.folders
                .expanded
                .retain(|path| !path.starts_with(&selected));
            self.folders
                .expand_pending
                .retain(|path| !path.starts_with(&selected));
        }
        self.folders.reveal.set(false);
        cx.notify();
    }

    /// Continue only an explicit expand-all request, never ordinary lazy loads.
    /// Clearing pending paths on collapse prevents late reads reopening a branch.
    fn continue_expansion(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        if !self.folders.expand_pending.remove(path) {
            return;
        }
        let Some(Directory::Loaded(entries)) = self.folders.directories.get(path) else {
            return;
        };
        let children: Vec<_> = entries
            .iter()
            .filter(|entry| entry.is_dir && !entry.is_symlink)
            .map(|entry| entry.path.clone())
            .collect();
        for child in children {
            self.folders.expanded.insert(child.clone());
            self.folders.expand_pending.insert(child.clone());
            self.load_directory(child, cx);
        }
    }

    pub(super) fn open_folder(
        &mut self,
        _: &OpenFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_folder_dialog(false, window, cx);
    }

    pub(super) fn open_folder_dialog(
        &mut self,
        keep_search: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.folders.dialog_pending {
            return;
        }
        self.folders.dialog_pending = true;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(i18n::t!("welcome.open_folder").into()),
        });
        cx.spawn_in(window, async move |workspace, cx| {
            let result = dialog.await;
            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.folders.dialog_pending = false;
                    match result {
                        Ok(Ok(Some(paths))) => {
                            workspace.folders.error = None;
                            let resume_search = keep_search && workspace.project_search_visible(cx);
                            for path in paths {
                                workspace.add_folder(path, cx);
                            }
                            if resume_search {
                                workspace.show_project_search(
                                    &super::project_search_panel::ShowProjectSearch,
                                    window,
                                    cx,
                                );
                            } else {
                                workspace.focus_workspace(window, cx);
                            }
                        }
                        Ok(Ok(None)) => {}
                        error => {
                            workspace.show_project_error(
                                i18n::Message::new("files.open_folder_failed")
                                    .arg("error", format!("{error:?}")),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    pub(super) fn add_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.add_resolved_folder(super::workspace::canonical_path(path), cx);
    }

    pub(super) fn add_resolved_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.remember_folder(path.clone());
        self.exit_immersive(cx);
        self.open_project_panel();
        if !self.folders.roots.contains(&path) {
            self.folders.roots.push(path.clone());
            self.refresh_project_search(false, cx);
        }
        self.folders.expanded.insert(path.clone());
        self.load_directory(path, cx);
        self.reveal_selected(cx);
    }

    pub(super) fn load_directory(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if matches!(
            self.folders.directories.get(&path),
            Some(Directory::Loading(_, _))
        ) {
            self.folders.reload_requested.insert(path);
            return;
        }
        self.folders.generation += 1;
        let generation = self.folders.generation;
        let previous = match self.folders.directories.remove(&path) {
            Some(Directory::Loaded(entries)) => Some(entries),
            _ => None,
        };
        self.folders
            .directories
            .insert(path.clone(), Directory::Loading(generation, previous));
        let read_path = path.clone();
        let options = self.folders.scan_options.clone();
        let task = cx
            .background_executor()
            .spawn(async move { scan_directory(&read_path, &options) });
        cx.spawn(async move |workspace, cx| {
            let result = task.await;
            workspace
                .update(cx, |workspace, cx| {
                    if !matches!(workspace.folders.directories.get(&path), Some(Directory::Loading(current, _)) if *current == generation) {
                        return;
                    }
                    let previous = workspace.folders.directories.remove(&path);
                    let state = match result {
                        Ok(entries) => {
                            let folders = &mut workspace.folders;
                            let still_listed = |file: &PathBuf| file.parent() != Some(path.as_path())
                                || entries.iter().any(|entry| !entry.is_dir && entry.path == *file);
                            folders.comparison_base.take_if(|base| !still_listed(base));
                            if let Some(TreeSelection::Files(files)) = &mut folders.selection {
                                let count = files.len();
                                files.retain(still_listed);
                                if count != files.len() { folders.menu = None; }
                            }
                            Directory::Loaded(entries)
                        },
                        Err(error) => {
                            workspace.folders.expand_pending.remove(&path);
                            workspace.show_project_error(
                                i18n::Message::new("files.read_directory_failed").arg("path", i18n::display_path(&path)).arg("error", error.to_string()), cx);
                            match previous {
                                Some(Directory::Loading(_, Some(entries))) => Directory::Loaded(entries),
                                _ => Directory::Failed,
                            }
                        }
                    };
                    workspace.folders.directories.insert(path.clone(), state);
                    workspace.continue_expansion(&path, cx);
                    if workspace.folders.reload_requested.remove(&path) {
                        workspace.load_directory(path, cx);
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn project_panel(
        &self,
        width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = theme::theme(cx);
        let on_right = settings::get(cx).project_panel.dock == settings::PanelPosition::Right;
        let style = RowStyle {
            ignored: false,
            panel_focused: self.folders.menu.is_some()
                || self
                    .folders
                    .editing
                    .as_ref()
                    .is_some_and(|edit| edit.is_focused(window, cx))
                || self
                    .folders
                    .focus
                    .as_ref()
                    .is_some_and(|focus| focus.contains_focused(window, cx)),
        };
        let mut rows = Vec::new();
        for path in &self.folders.roots {
            self.folder_rows(path, true, style, 0, &mut rows, cx);
        }
        let mut context = KeyContext::new_with_defaults(cx.platform_info().os);
        context.add("ProjectPanel");
        if self.folders.editing.is_none() && self.folders.menu.is_none() && !self.folders.busy {
            context.add("navigating");
        }
        if settings::get(cx).vim_mode {
            context.add("vim");
        }
        div()
            .id("project-panel")
            .key_context(context)
            .on_action(cx.listener(Self::navigate_project))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|workspace, event: &MouseDownEvent, window, cx| {
                    let root = workspace
                        .folders
                        .selected()
                        .and_then(|selected| {
                            workspace
                                .folders
                                .roots
                                .iter()
                                .filter(|root| selected.starts_with(root))
                                .max_by_key(|root| root.components().count())
                        })
                        .or_else(|| workspace.folders.roots.first())
                        .cloned();
                    workspace.folders.menu =
                        root.as_ref().map(|_| ProjectMenu::new(event.position));
                    workspace.folders.select_one(root);
                    window.focus(workspace.folders.focus.as_ref().unwrap(), cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .track_focus(self.folders.focus.as_ref().expect("project focus"))
            .debug_selector(|| "project-panel".into())
            .w(width)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .when(on_right, |panel| panel.pr(ui::u(ui::panel_padding(cx))))
            .when(!on_right, |panel| panel.pl(ui::u(ui::panel_padding(cx))))
            .bg(rgb(ui::workspace_background(&theme, cx)))
            .child(
                ui::panel(&theme, theme.outline_background, cx)
                    .id("directory-card")
                    .debug_selector(|| "directory-card".into())
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .debug_selector(|| "project-header".into())
                            .h(ui::u(ui::PANEL_HEADER_HEIGHT))
                            .flex_none()
                            .px_4()
                            .flex()
                            .items_center()
                            .border_b_1()
                            .border_color(gpui::Hsla::from(rgb(theme.border)).opacity(0.35))
                            .text_color(rgb(theme.muted))
                            .child(i18n::t!("workspace.files")),
                    )
                    .child(
                        div()
                            .id("directory-entries")
                            .debug_selector(|| "directory-entries".into())
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.folders.scroll)
                            .py(ui::u(4.))
                            .when(self.folders.is_empty(), |entries| {
                                entries.flex().items_center().justify_center().child(
                                    div()
                                        .id("open-folder-from-panel")
                                        .debug_selector(|| "open-folder-from-panel".into())
                                        .px_3()
                                        .py_2()
                                        .rounded_md()
                                        .hover(move |style| style.bg(rgb(theme.outline_hover)))
                                        .cursor_pointer()
                                        .child(i18n::t!("workspace.open_folder"))
                                        .on_click(cx.listener(|workspace, _, window, cx| {
                                            workspace.open_folder(&OpenFolder, window, cx);
                                        })),
                                )
                            })
                            .children(rows),
                    ),
            )
    }

    fn folder_rows(
        &self,
        path: &PathBuf,
        is_dir: bool,
        style: RowStyle,
        depth: usize,
        rows: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let expanded = self.folders.expanded.contains(path);
        let name = i18n::display_path(path.file_name().unwrap_or(path.as_os_str()));
        let icon = entry_icon(path, is_dir, expanded);
        let creating = self
            .folders
            .editing
            .as_ref()
            .is_some_and(|edit| edit.is_creation());
        let current = self.folders.selected() == Some(path);
        let selected = !creating && (current || self.folders.marked().contains(path));
        let tooltip = i18n::display_path(path);
        let target = path.clone();
        let context_target = path.clone();
        let drop_target = path.clone();
        let theme = theme::theme(cx);
        let row_index = rows.len();
        let renaming = self
            .folders
            .editing
            .as_ref()
            .is_some_and(|edit| edit.renames(path));
        if current && !creating && self.folders.reveal.get() {
            self.folders.scroll.scroll_to_item(row_index);
            self.folders.reveal.set(false);
        }
        rows.push(
            div()
                .id(("directory-row", row_index))
                .debug_selector(move || format!("directory-row-{row_index}"))
                .relative()
                .h(ui::u(ROW_HEIGHT))
                .w_full()
                .flex()
                .items_center()
                .gap(ui::u(6.))
                .pl(ui::u(ROW_INSET + depth as f32 * INDENT))
                .pr_2()
                .overflow_hidden()
                .cursor_pointer()
                .when(style.ignored, |row| row.text_color(rgb(theme.muted)))
                .when(selected, |row| row.bg(rgb(theme.outline_selected)))
                .when(!selected, |row| {
                    row.hover(move |style| style.bg(rgb(theme.outline_hover)))
                })
                .children(self.indent_guides(path, depth, row_index, cx))
                .child(
                    div()
                        .flex_none()
                        .size(ui::u(16.))
                        .debug_selector(move || {
                            format!("directory-icon-{row_index}-{}", icon.path())
                        })
                        .child(icon.element(rgb(theme.muted).into())),
                )
                .child(if renaming {
                    self.entry_name_editor(row_index, cx)
                } else {
                    div()
                        .min_w_0()
                        .flex_1()
                        .h(ui::u(NAME_LINE_HEIGHT))
                        .text_size(ui::u(NAME_FONT_SIZE))
                        .line_height(ui::u(NAME_LINE_HEIGHT))
                        .debug_selector(move || format!("directory-label-{row_index}"))
                        .truncate()
                        .child(name)
                        .into_any_element()
                })
                .when(self.folders.menu.is_none() && !renaming, |row| {
                    row.tooltip(move |_, cx| {
                        cx.new(|_| PathTip {
                            path: tooltip.clone(),
                            image_drag_offset: None,
                        })
                        .into()
                    })
                })
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |workspace, event: &MouseDownEvent, window, cx| {
                        if renaming {
                            return;
                        }
                        if !workspace.folders.marked().contains(&context_target) {
                            workspace.folders.select_one(Some(context_target.clone()));
                        }
                        workspace.folders.menu = Some(ProjectMenu::new(event.position));
                        window.focus(workspace.folders.focus.as_ref().unwrap(), cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .when(!renaming && !self.folders.roots.contains(path), |row| {
                    row.on_drag(
                        editor::DraggedEntry(path.clone()),
                        |entry, offset, _, cx| {
                            cx.new(|_| PathTip {
                                path: i18n::display_path(&entry.0),
                                image_drag_offset: media::is_image_path(&entry.0).then_some(offset),
                            })
                        },
                    )
                })
                .when(is_dir, |row| {
                    row.drag_over::<editor::DraggedEntry>(move |style, _, _, _| {
                        style.bg(rgb(theme.outline_hover))
                    })
                    .on_drop(cx.listener(
                        move |workspace, entry: &editor::DraggedEntry, window, cx| {
                            workspace.folders.pending_move =
                                Some((entry.0.clone(), drop_target.clone()));
                            window.focus(workspace.folders.focus.as_ref().unwrap(), cx);
                            window.dispatch_action(Box::new(super::project_actions::MoveEntry), cx);
                        },
                    ))
                })
                .on_click(
                    cx.listener(move |workspace, event: &ClickEvent, window, cx| {
                        if renaming {
                            return;
                        }
                        workspace.folders.menu = None;
                        workspace.folders.reveal.set(false);
                        let modifiers = event.modifiers();
                        if !is_dir && (modifiers.control || modifiers.platform) {
                            workspace.folders.toggle_file(&target);
                            window.focus(workspace.folders.focus.as_ref().unwrap(), cx);
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        if is_dir {
                            workspace.folders.select_one(Some(target.clone()));
                            window.focus(workspace.folders.focus.as_ref().unwrap(), cx);
                            if !workspace.folders.expanded.remove(&target) {
                                workspace.folders.expanded.insert(target.clone());
                                // Reopening also refreshes externally changed directories.
                                workspace.load_directory(target.clone(), cx);
                            } else {
                                workspace
                                    .folders
                                    .expand_pending
                                    .retain(|path| !path.starts_with(&target));
                            }
                            cx.notify();
                        } else {
                            workspace.open_path(target.clone(), window, cx);
                            workspace.folders.selection =
                                Some(TreeSelection::Files(vec![target.clone()]));
                            // Single click keeps tree commands available; double click
                            // transfers focus to the document for immediate typing.
                            if event.click_count() < 2 {
                                window.focus(workspace.folders.focus.as_ref().unwrap(), cx);
                            }
                        }
                    }),
                )
                .when(selected && style.panel_focused, |row| {
                    // Paint above guides inside the row, without changing its content box.
                    row.child(selection_border(row_index, theme.panel_focused_border))
                })
                .into_any_element(),
        );
        if is_dir && expanded {
            let creation_icon = self
                .folders
                .editing
                .as_ref()
                .and_then(|edit| edit.creates_in(path));
            let creating_file = matches!(creation_icon, Some(ui::Icon::File));
            // A new file belongs after sibling directories and their visible
            // descendants, just like a saved file in the directories-first tree.
            if creating_file
                && let Some(Directory::Loaded(entries) | Directory::Loading(_, Some(entries))) =
                    self.folders.directories.get(path)
            {
                for entry in entries.iter().filter(|entry| entry.is_dir) {
                    self.folder_rows(
                        &entry.path,
                        entry.is_dir,
                        RowStyle {
                            ignored: entry.ignored,
                            ..style
                        },
                        depth + 1,
                        rows,
                        cx,
                    );
                }
            }
            if let Some(icon) = creation_icon {
                let new_row_index = rows.len();
                rows.push(
                    div()
                        .id("project-new-entry-row")
                        .debug_selector(|| "project-new-entry-row".into())
                        .relative()
                        .h(ui::u(ROW_HEIGHT))
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(ui::u(6.))
                        .pl(ui::u(ROW_INSET + (depth + 1) as f32 * INDENT))
                        .pr_2()
                        .bg(rgb(theme.outline_selected))
                        // The transient row has the same ancestry as a real child.
                        // This path is used only for drawing guides, never for I/O.
                        .children(self.indent_guides(
                            &path.join(".new-entry"),
                            depth + 1,
                            new_row_index,
                            cx,
                        ))
                        .child(icon.element(rgb(theme.muted).into()))
                        .child(self.entry_name_editor(new_row_index, cx))
                        .when(style.panel_focused, |row| {
                            row.child(selection_border(new_row_index, theme.panel_focused_border))
                        })
                        .into_any_element(),
                );
            }
            match self.folders.directories.get(path) {
                Some(Directory::Loaded(entries) | Directory::Loading(_, Some(entries))) => {
                    for entry in entries
                        .iter()
                        .filter(|entry| !creating_file || !entry.is_dir)
                    {
                        self.folder_rows(
                            &entry.path,
                            entry.is_dir,
                            RowStyle {
                                ignored: entry.ignored,
                                ..style
                            },
                            depth + 1,
                            rows,
                            cx,
                        );
                    }
                    // Like Zed, an expanded empty directory has no synthetic child.
                }
                Some(Directory::Failed) => {}
                _ => {
                    rows.push(
                        div()
                            .relative()
                            .min_h(ui::u(ROW_HEIGHT))
                            .pl(ui::u(ROW_INSET + (depth + 1) as f32 * INDENT))
                            .pr_2()
                            .text_color(rgb(theme.muted))
                            .children(self.indent_guides(
                                &path.join(".loading"),
                                depth + 1,
                                rows.len(),
                                cx,
                            ))
                            .child(i18n::t!("common.loading"))
                            .into_any_element(),
                    );
                }
            }
        }
    }

    /// One segment per visible row keeps each ancestor's guide continuous,
    /// including through nested subtrees. Collapsed descendants add no segments.
    fn indent_guides(
        &self,
        path: &std::path::Path,
        depth: usize,
        row: usize,
        cx: &App,
    ) -> Vec<AnyElement> {
        let theme = theme::theme(cx);
        let active_parent =
            self.folders
                .selected()
                .map(|path| path.as_path())
                .and_then(|selected| {
                    if self.folders.expanded.contains(selected) {
                        Some(selected)
                    } else {
                        selected.parent()
                    }
                });
        (0..depth)
            .map(|level| {
                let active = path.ancestors().nth(depth - level) == active_parent;
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(ui::u(ROW_INSET + level as f32 * INDENT + 8.))
                    .w(px(1.))
                    .bg(rgb(if active {
                        theme.muted
                    } else {
                        theme.border_variant
                    }))
                    .debug_selector(move || format!("directory-guide-{row}-{level}"))
                    .into_any_element()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Directory, Workspace, entry_icon, read_directory};
    use gpui::TestAppContext;

    #[gpui::test]
    fn netrw_file_operations_respect_vim_and_name_input(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(config.path().join("settings.json"), cx);
        });
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![root.path().into()], window, cx));
        visual.run_until_parked();
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.folders.select_one(Some(root.path().into()));
            window.focus(workspace.folders.focus.as_ref().unwrap(), cx);
            cx.notify();
        });
        visual.simulate_keystrokes("% d shift-r shift-d");
        visual.update(|_, cx| {
            assert!(workspace.read(cx).folders.editing.is_none());
            assert!(!workspace.read(cx).folders.busy);
            settings::update(cx, |settings| settings.vim_mode = true);
        });
        visual.simulate_keystrokes("d");
        visual.simulate_input("docs");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        let directory = root.path().join("docs");
        assert!(directory.is_dir());

        visual.simulate_keystrokes("%");
        // Command characters must be ordinary text inside the name input.
        visual.simulate_keystrokes("d shift-r shift-d %");
        visual.simulate_input(".md");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        let file = directory.join("dRD%.md");
        assert!(file.is_file());

        // Creating a file opens it in the editor; commands require tree focus.
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.folders.select_one(Some(file.clone()));
            window.focus(workspace.folders.focus.as_ref().unwrap(), cx);
            cx.notify();
        });
        visual.simulate_keystrokes("shift-r");
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("renamed.md");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        let renamed = directory.join("renamed.md");
        assert!(!file.exists());
        assert!(renamed.is_file());

        visual.simulate_keystrokes("shift-d");
        visual.simulate_prompt_answer(i18n::t!("common.cancel"));
        visual.run_until_parked();
        assert!(renamed.exists());
        visual.simulate_keystrokes("shift-d");
        visual.simulate_prompt_answer(i18n::t!("files.permanent"));
        visual.run_until_parked();
        assert!(!renamed.exists());
        assert!(directory.is_dir());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn keyboard_navigation_respects_visible_rows_vim_and_editing(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let folder = root.path().join("docs");
        let file = folder.join("a.md");
        let last = root.path().join("z.md");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&file, "nested").unwrap();
        std::fs::write(&last, "last").unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(config.path().join("settings.json"), cx);
        });
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![root.path().into()], window, cx));
        visual.run_until_parked();
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.folders.select_one(None);
            window.focus(workspace.folders.focus.as_ref().unwrap(), cx);
            cx.notify();
        });
        macro_rules! select {
            ($keys:expr, $path:expr) => {{
                visual.simulate_keystrokes($keys);
                visual.run_until_parked();
                visual.update(|_, cx| {
                    assert_eq!(
                        workspace
                            .read(cx)
                            .folders
                            .selected()
                            .map(|path| path.as_path()),
                        Some($path.as_ref()),
                        "keys: {}",
                        $keys
                    );
                });
            }};
        }
        select!("down", root.path());
        select!("up", root.path());
        select!("down", folder);
        select!("j", folder); // Vim is disabled.
        select!("right", folder); // Expand without moving.
        select!("right", file);
        select!("left", folder); // Select and collapse parent, as in Zed.
        visual.update(|_, cx| {
            assert!(!workspace.read(cx).folders.expanded.contains(&folder));
        });
        select!("down", last); // Hidden descendants are skipped.
        select!("down", last); // No wrapping.
        select!("home", root.path());
        select!("end", last);
        visual.update(|_, cx| settings::update(cx, |settings| settings.vim_mode = true));
        select!("g g", root.path());
        select!("j", folder);
        select!("l", folder);
        select!("j", file);
        select!("-", folder);
        select!("h", folder);
        select!("shift-g", last);
        select!("k", folder);
        // The two-key binding and navigation letters must remain ordinary text
        // while the inline name editor owns focus.
        visual.simulate_keystrokes("f2");
        visual.simulate_input("hjklgg");
        select!("home end", folder);
        visual.update(|_, cx| {
            assert!(workspace.read(cx).folders.editing.is_some());
        });
        visual.simulate_keystrokes("escape");
        select!("shift-g", last);
        select!("enter", last);
        visual.update(|window, cx| {
            let workspace = workspace.read(cx);
            assert!(!workspace.folders.focus.as_ref().unwrap().is_focused(window));
        });
    }

    #[test]
    fn navigation_handles_loading_failed_and_multiple_roots() {
        use super::{Entry, Folders};
        use std::path::PathBuf;
        let root = PathBuf::from("/first");
        let second = PathBuf::from("/second");
        let child = root.join("child");
        let mut folders = Folders::default();
        assert!(folders.visible_entries().is_empty());
        folders.roots = vec![root.clone(), second.clone()];
        folders.expanded.insert(root.clone());
        folders
            .directories
            .insert(root.clone(), Directory::Loading(1, None));
        assert_eq!(
            folders.visible_entries(),
            vec![(root.clone(), true), (second.clone(), true)]
        );
        folders.directories.insert(
            root.clone(),
            Directory::Loading(
                2,
                Some(vec![Entry {
                    path: child.clone(),
                    is_dir: false,
                    is_symlink: false,
                    ignored: false,
                }]),
            ),
        );
        assert_eq!(
            folders.visible_entries(),
            vec![(root.clone(), true), (child, false), (second.clone(), true)]
        );
        folders.directories.insert(root.clone(), Directory::Failed);
        assert_eq!(
            folders.visible_entries(),
            vec![(root, true), (second, true)]
        );
    }

    #[test]
    fn directory_named_like_a_file_keeps_its_folder_icon() {
        use std::path::Path;
        use ui::Icon;
        let path = Path::new("docs.md");
        assert_eq!(entry_icon(path, true, false), Icon::Folder);
        assert_eq!(entry_icon(path, true, true), Icon::FolderOpen);
    }

    #[gpui::test]
    fn tree_and_tab_icons_follow_the_current_file_suffix(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("main.JS"), "hello").unwrap();
        let (_, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![root.path().into()], window, cx));
        visual.run_until_parked();
        let row = visual.debug_bounds("directory-row-1").unwrap();
        visual.simulate_click(row.center(), Default::default());
        visual.run_until_parked();

        let assert_icons = |visual: &mut gpui::VisualTestContext, tree, tab| {
            assert!(visual.debug_bounds(tree).is_some(), "missing {tree}");
            assert!(visual.debug_bounds(tab).is_some(), "missing {tab}");
        };
        assert_icons(
            visual,
            "directory-icon-1-icons/file_javascript.svg",
            "tab-icon-0-icons/file_javascript.svg",
        );
        for (name, tree, tab) in [
            (
                "main.c++",
                "directory-icon-1-icons/file_cpp.svg",
                "tab-icon-0-icons/file_cpp.svg",
            ),
            (
                "main.txt",
                "directory-icon-1-icons/file_text.svg",
                "tab-icon-0-icons/file_text.svg",
            ),
        ] {
            visual.simulate_keystrokes("f2 ctrl-a");
            visual.simulate_input(name);
            visual.simulate_keystrokes("enter");
            visual.run_until_parked();
            assert_icons(visual, tree, tab);
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn tree_icons_guides_and_selection_follow_expansion(cx: &mut TestAppContext) {
        use gpui::{IntoElement, point, px, size};
        let root = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let folder = root.path().join("docs");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("a-long-file-name-that-should-stay-on-one-line.md");
        std::fs::write(&file, "hello").unwrap();
        std::fs::write(root.path().join("other.txt"), "other").unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(config.path().join("settings.json"), cx);
        });
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![root.path().into()], window, cx));
        visual.run_until_parked();
        visual.draw(point(px(0.), px(0.)), size(px(1200.), px(800.)), |_, _| {
            workspace.clone().into_any_element()
        });
        assert!(
            visual
                .debug_bounds("directory-icon-1-icons/folder.svg")
                .is_some()
        );
        let folder_row = visual.debug_bounds("directory-row-1").unwrap();
        visual.simulate_click(folder_row.center(), Default::default());
        visual.run_until_parked();
        for (cards, scale, appearance) in [
            (true, 100, settings::Appearance::Dark),
            (false, 150, settings::Appearance::Light),
        ] {
            visual.update(|_, cx| {
                settings::update(cx, |settings| {
                    settings.interface.card_layout = cards;
                    settings.interface.ui_scale = scale;
                    settings.theme = appearance;
                })
            });
            visual.draw(point(px(0.), px(0.)), size(px(1200.), px(800.)), |_, _| {
                workspace.clone().into_any_element()
            });
            assert!(
                visual
                    .debug_bounds("directory-icon-1-icons/folder_open.svg")
                    .is_some()
            );
            let leaf = visual.debug_bounds("directory-row-2").unwrap();
            assert_eq!(
                leaf.size.height,
                px(super::ROW_HEIGHT * scale as f32 / 100.)
            );
            let parent_guide = visual.debug_bounds("directory-guide-1-0").unwrap();
            let leaf_guide = visual.debug_bounds("directory-guide-2-0").unwrap();
            let sibling_guide = visual.debug_bounds("directory-guide-3-0").unwrap();
            assert_eq!(parent_guide.bottom(), leaf_guide.top());
            assert_eq!(leaf_guide.bottom(), sibling_guide.top());
            assert_eq!(parent_guide.left(), leaf_guide.left());
            let nested_guide = visual.debug_bounds("directory-guide-2-1").unwrap();
            assert_eq!(
                nested_guide.left() - leaf_guide.left(),
                px(super::INDENT * scale as f32 / 100.)
            );
            assert!(visual.debug_bounds("directory-guide-3-1").is_none());
            assert!(
                visual
                    .debug_bounds("directory-icon-2-icons/book.svg")
                    .is_some()
            );
            visual.simulate_click(leaf.center(), Default::default());
            visual.run_until_parked();
            workspace.read_with(visual, |workspace, _| {
                assert_eq!(workspace.folders.selected(), Some(&file));
                assert_eq!(workspace.tabs.len(), 1);
            });
        }
        let folder_row = visual.debug_bounds("directory-row-1").unwrap();
        visual.simulate_click(folder_row.center(), Default::default());
        assert!(
            visual
                .debug_bounds("directory-icon-1-icons/folder.svg")
                .is_some()
        );
        assert!(visual.debug_bounds("directory-guide-2-1").is_none());
        assert!(visual.debug_bounds("directory-row-3").is_none());
        visual.update(|window, _| window.remove_window());
    }

    #[test]
    fn directory_listing_is_shallow_sorted_and_reports_errors() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("z-dir")).unwrap();
        std::fs::write(root.path().join("z-dir/nested.md"), "nested").unwrap();
        std::fs::write(root.path().join("b.md"), "b").unwrap();
        std::fs::write(root.path().join("a.md"), "a").unwrap();
        let entries = read_directory(root.path()).unwrap();
        let names: Vec<_> = entries
            .iter()
            .map(|e| e.path.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, ["z-dir", "a.md", "b.md"]);
        assert!(entries[0].is_dir);
        assert!(!entries[1].is_dir);
        assert!(read_directory(&root.path().join("missing")).is_err());
    }

    #[gpui::test]
    fn dragging_tree_image_to_markdown_copies_without_opening_or_moving(cx: &mut TestAppContext) {
        use gpui::{MouseButton, point, px};
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let document = root.path().join("note.md");
        let source = root.path().join("diagram.svg");
        let bytes = include_bytes!("../../../tests/fixtures/markdown-basics.svg");
        std::fs::write(&document, "").unwrap();
        std::fs::write(&source, bytes).unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::new(vec![root.path().into(), document], window, cx)
        });
        visual.run_until_parked();
        let start = visual.debug_bounds("directory-label-1").unwrap().center();
        let end = visual.debug_bounds("document-surface").unwrap().center();
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(
            start + point(px(8.), px(0.)),
            Some(MouseButton::Left),
            Default::default(),
        );
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
        let tip = visual.debug_bounds("directory-path-tip").unwrap();
        assert!(tip.left() > end.x && tip.top() > end.y);
        visual.update(|window, cx| {
            let scale = window.scale_factor();
            assert!(
                window.painted_quads().iter().any(|quad| {
                    quad.bounds.size == gpui::size(px(8.), px(2.)).scale(scale)
                        && quad.background == gpui::rgb(theme::theme(cx).accent).into()
                }),
                "missing insertion guide on the empty document"
            );
        });
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, cx| {
            assert_eq!(workspace.tabs.len(), 1);
            let editor = workspace.tabs[0].editor.text().unwrap().read(cx);
            let text = editor.markdown_snapshot().unwrap().rope.to_string();
            let destination = text
                .trim()
                .strip_prefix("![图片](")
                .and_then(|s| s.strip_suffix(')'))
                .unwrap();
            assert!(destination.starts_with("./assets/"));
            assert_eq!(std::fs::read(root.path().join(destination)).unwrap(), bytes);
            assert_eq!(std::fs::read(&source).unwrap(), bytes);
        });
    }

    #[gpui::test]
    fn focused_selection_border_tracks_focus_menu_and_preserves_text_geometry(
        cx: &mut TestAppContext,
    ) {
        use gpui::MouseButton;
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("note.md");
        std::fs::write(&path, "hello").unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::new(vec![root.path().into(), path], window, cx)
        });
        visual.run_until_parked();
        let row = visual.debug_bounds("directory-row-1").unwrap();
        let label = visual.debug_bounds("directory-label-1").unwrap();
        // A: active document is selected in the tree, but the editor has focus.
        assert!(visual.debug_bounds("directory-focus-border-1").is_none());
        visual.simulate_mouse_move(row.center(), None, Default::default());
        assert!(visual.debug_bounds("directory-focus-border-1").is_none());
        // B: clicking the row gives the tree focus without moving the text.
        visual.simulate_click(row.center(), Default::default());
        assert_eq!(visual.debug_bounds("directory-focus-border-1"), Some(row));
        assert_eq!(visual.debug_bounds("directory-label-1"), Some(label));
        // C: hovering an unselected row must not give it a focus border.
        let root_row = visual.debug_bounds("directory-row-0").unwrap();
        visual.simulate_mouse_move(root_row.center(), None, Default::default());
        assert!(visual.debug_bounds("directory-focus-border-0").is_none());
        visual.update(|window, cx| {
            let focus = workspace.read(cx).tabs[0].editor.read(cx).focus_handle();
            window.focus(&focus, cx);
        });
        assert!(visual.debug_bounds("directory-focus-border-1").is_none());
        assert_eq!(visual.debug_bounds("directory-label-1"), Some(label));
        visual.simulate_mouse_down(row.center(), MouseButton::Right, Default::default());
        visual.simulate_mouse_up(row.center(), MouseButton::Right, Default::default());
        assert!(visual.debug_bounds("project-context-menu").is_some());
        assert_eq!(visual.debug_bounds("directory-focus-border-1"), Some(row));
        visual.update(|window, cx| {
            let focus = workspace.read(cx).tabs[0].editor.read(cx).focus_handle();
            window.focus(&focus, cx);
        });
        assert_eq!(
            visual.debug_bounds("directory-focus-border-1"),
            Some(row),
            "open menu keeps B state"
        );
        workspace.update(visual, |workspace, cx| {
            workspace.folders.menu = None;
            cx.notify();
        });
        assert!(visual.debug_bounds("directory-focus-border-1").is_none());
        visual.simulate_click(row.center(), Default::default());
        visual.simulate_keystrokes("f2");
        assert_eq!(visual.debug_bounds("project-name-input"), Some(label));
        assert_eq!(visual.debug_bounds("directory-focus-border-1"), Some(row));
        visual.update(|window, _| window.remove_window());
    }

    #[test]
    fn scanning_distinguishes_exclusions_from_gitignore() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join(".git")).unwrap();
        std::fs::create_dir(root.path().join("nested")).unwrap();
        std::fs::write(root.path().join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(root.path().join("hidden.log"), "").unwrap();
        std::fs::write(root.path().join("guide.md.comments.json"), "").unwrap();
        std::fs::write(root.path().join("ordinary.comments.json"), "").unwrap();
        std::fs::write(root.path().join(".env"), "").unwrap();
        std::fs::write(root.path().join("nested/child.log"), "").unwrap();
        let mut options = super::ScanOptions {
            hide_gitignore: false,
            exclusions: vec!["**/.git".into()],
            inclusions: vec![".env*".into()],
        };
        let entries = super::scan_directory(root.path(), &options).unwrap();
        assert!(!entries.iter().any(|e| e.path.ends_with(".git")));
        assert!(
            !entries
                .iter()
                .any(|e| e.path.ends_with("guide.md.comments.json"))
        );
        assert!(
            entries
                .iter()
                .any(|e| e.path.ends_with("ordinary.comments.json"))
        );
        assert!(entries.iter().any(|e| e.path.ends_with("hidden.log")));
        assert!(entries.iter().any(|e| e.path.ends_with(".env")));
        assert!(!entries.iter().any(|e| e.path.ends_with("child.log")));
        options.hide_gitignore = true;
        let entries = super::scan_directory(root.path(), &options).unwrap();
        assert!(!entries.iter().any(|e| e.path.ends_with("hidden.log")));
        assert!(
            super::scan_directory(&root.path().join("nested"), &options)
                .unwrap()
                .is_empty()
        );
    }

    #[gpui::test]
    fn expand_all_is_recursive_scoped_and_collapse_cancels_pending_reads(cx: &mut TestAppContext) {
        use crate::project_actions::{CollapseAll, ExpandAll};
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("a/b/c");
        let sibling = root.path().join("other/child");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::create_dir(root.path().join(".git")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.path(), root.path().join("a/loop")).unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![root.path().into()], window, cx));
        visual.run_until_parked();
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.folders.select_one(Some(root.path().join("a")));
                workspace.expand_all(&ExpandAll, window, cx);
            })
        });
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.folders.expanded.contains(&nested));
            assert!(!workspace.folders.expanded.contains(&sibling));
            assert!(
                !workspace
                    .folders
                    .expanded
                    .contains(&root.path().join("a/loop"))
            );
            assert!(workspace.folders.expand_pending.is_empty());
        });
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.collapse_all(&CollapseAll, window, cx);
                assert!(!workspace.folders.expanded.contains(&nested));
                workspace.folders.select_one(Some(root.path().into()));
                workspace.expand_all(&ExpandAll, window, cx);
                workspace.collapse_all(&CollapseAll, window, cx);
            })
        });
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert_eq!(
                workspace
                    .folders
                    .expanded
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>(),
                vec![root.path().to_owned()]
            );
            assert!(workspace.folders.expand_pending.is_empty());
        });
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.expand_all(&ExpandAll, window, cx)
            })
        });
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.folders.expanded.contains(&nested));
            assert!(workspace.folders.expanded.contains(&sibling));
            assert!(
                !workspace
                    .folders
                    .expanded
                    .contains(&root.path().join(".git"))
            );
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn folder_dialog_preserves_tabs_and_deduplicates_roots(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("note.md");
        std::fs::write(&file, "hello").unwrap();
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_keystrokes("ctrl-n");
        visual.simulate_input("unsaved");
        visual.simulate_keystrokes("ctrl-m");
        assert!(visual.debug_bounds("format-toolbar").is_some());
        assert!(!visual.did_prompt_for_paths());
        visual.simulate_keystrokes("ctrl-m");
        assert!(visual.debug_bounds("format-toolbar").is_none());
        visual.simulate_keystrokes("ctrl-k ctrl-o");
        assert!(visual.did_prompt_for_paths());
        visual.simulate_path_prompt_response(|options| {
            assert!(options.directories);
            assert!(!options.files);
            assert!(options.multiple);
            Some(vec![root.path().into(), root.path().join(".")])
        });
        visual.run_until_parked();
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                assert_eq!(workspace.folders.roots.len(), 1);
                assert_eq!(workspace.tabs.len(), 2);
                assert!(workspace.is_dirty(cx));
                assert!(matches!(workspace.folders.directories.values().next(), Some(Directory::Loaded(entries)) if entries.len() == 1));
                workspace.open_path(file.clone(), window, cx);
                workspace.open_path(file.clone(), window, cx);
                assert_eq!(workspace.tabs.len(), 3);
            });
        });
        visual.update(|window, cx| {
            let focus = workspace.read(cx).folders.focus.clone().unwrap();
            window.focus(&focus, cx);
        });
        visual.simulate_keystrokes("ctrl-k ctrl-o");
        visual.simulate_path_prompt_response(|_| None);
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert_eq!(workspace.read(cx).folders.roots.len(), 1);
            window.remove_window();
        });
    }

    #[gpui::test]
    fn card_layout_switches_all_panes_without_replacing_state(cx: &mut TestAppContext) {
        use gpui::{EntityInputHandler, IntoElement, point, px, size};
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(root.path().join("settings.json"), cx);
            settings::update(cx, |value| {
                value.outline_panel.dock = settings::PanelPosition::Right
            });
        });
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![root.path().into()], window, cx));
        visual.run_until_parked();
        visual.simulate_keystrokes("ctrl-n");
        visual.simulate_input("# Unsaved card layout");
        visual.run_until_parked();
        let editor = workspace.read_with(visual, |workspace, _| {
            workspace.tabs.last().unwrap().editor.clone()
        });
        let outline = visual
            .debug_bounds("toggle-outline-panel")
            .unwrap()
            .center();
        visual.simulate_click(outline, Default::default());
        visual.run_until_parked();
        for enabled in [true, false, true] {
            visual.update(|_, cx| {
                settings::update(cx, |value| value.interface.card_layout = enabled)
            });
            visual.draw(point(px(0.), px(0.)), size(px(1200.), px(800.)), |_, _| {
                workspace.clone().into_any_element()
            });
            let panel = visual.debug_bounds("project-panel").unwrap();
            let directory = visual.debug_bounds("directory-card").unwrap();
            let outline = visual.debug_bounds("outline-card").unwrap();
            let document = visual.debug_bounds("editor-card").unwrap();
            let padding = px(if enabled { 5. } else { 0. });
            assert_eq!(directory.left() - panel.left(), padding);
            assert_eq!(directory.top(), panel.top());
            assert_eq!(outline.top(), directory.top());
            let tabs = visual.debug_bounds("file-tabs").unwrap();
            for header in ["project-header", "outline-header"] {
                let header = visual.debug_bounds(header).unwrap();
                assert_eq!(header.size.height, tabs.size.height);
                assert_eq!(header.top(), tabs.top());
                assert_eq!(header.bottom(), tabs.bottom());
            }
            assert_eq!(
                visual.debug_bounds("project-header").unwrap().left(),
                directory.left() + px(1.)
            );
            assert_eq!(
                visual.debug_bounds("outline-header").unwrap().right(),
                outline.right() - px(1.)
            );
            let group = visual.debug_bounds("document-group").unwrap();
            let title = visual.debug_bounds("title-bar").unwrap();
            let status = visual.debug_bounds("status-bar").unwrap();
            for card in [directory, outline, group] {
                assert_eq!(card.top(), title.bottom());
                assert_eq!(card.bottom(), status.top());
            }
            let border = px(if enabled { 1. } else { 0. });
            assert_eq!(document.top(), tabs.bottom());
            let scrollbar = visual.debug_bounds("editor-scrollbar-track").unwrap();
            assert_eq!(scrollbar.top(), tabs.bottom());
            assert_eq!(tabs.left(), document.left());
            assert_eq!(tabs.right(), document.right());
            assert_eq!(tabs.left(), group.left() + border);
            assert_eq!(tabs.right(), group.right() - border);
            assert_eq!(tabs.top(), group.top() + px(1.));
            assert_eq!(document.bottom(), group.bottom() - px(1.));
            assert_eq!(outline.left() - group.right(), padding);
            assert_eq!(group.left() - directory.right(), padding);
            visual.update(|window, cx| {
                let current = workspace.read(cx);
                assert_eq!(current.tabs.last().unwrap().editor, editor);
                assert_eq!(current.folders.roots.len(), 1);
                assert_eq!(current.folders.expanded.len(), 1);
                editor.text().unwrap().update(cx, |editor, cx| {
                    assert!(editor.is_dirty());
                    assert_eq!(
                        editor.text_for_range(0..usize::MAX, &mut None, window, cx),
                        Some("# Unsaved card layout".into()),
                    );
                });
            });
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn directory_argument_does_not_become_an_editor_tab(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![root.path().into()], window, cx));
        visual.run_until_parked();
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                assert_eq!(workspace.folders.roots.len(), 1);
                assert!(workspace.tabs.is_empty());
                workspace.close_tab(workspace.active, window, cx);
                assert!(workspace.tabs.is_empty());
                assert_eq!(workspace.folders.roots.len(), 1);
            });
            window.remove_window();
        });
    }
}
