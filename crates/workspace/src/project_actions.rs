//! File-tree commands share one action path for menus, keys and drag/drop.
use super::*;
use gpui::prelude::*;
use std::path::{Component, Path};
use text_input::TextInput;
use ui::menu::Command as MenuCommand;

type ProjectMenuItem = (&'static str, ui::Icon, &'static str, Box<dyn Action>);

const WHITEBOARD_SUFFIX: &str = ".excalidraw.md";

actions!(
    project_panel,
    [
        NewEntryFile,
        NewEntryDirectory,
        NewEntryWhiteboard,
        CompareSelected,
        SelectForCompare,
        CopyRelativePath,
        CopyAbsolutePath,
        OpenInFileManager,
        RenameEntry,
        TrashEntry,
        DeleteEntry,
        RemoveFolder,
        MoveEntry,
        CancelProjectAction,
        ExpandAll,
        CollapseAll,
    ]
);

pub(super) struct NameEdit {
    input: Entity<TextInput>,
    operation: NameOperation,
    failed_name: Option<String>,
    reveal: std::cell::Cell<bool>,
    _blur: Subscription,
}

impl NameEdit {
    pub(super) fn is_creation(&self) -> bool {
        !matches!(self.operation, NameOperation::Rename(_))
    }

    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus.is_focused(window)
    }

    pub(super) fn renames(&self, path: &Path) -> bool {
        matches!(&self.operation, NameOperation::Rename(target) if target == path)
    }

    pub(super) fn creates_in(&self, path: &Path) -> Option<ui::Icon> {
        match &self.operation {
            NameOperation::File(parent) if parent == path => Some(ui::Icon::File),
            NameOperation::Directory(parent) if parent == path => Some(ui::Icon::Folder),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum NameKind {
    File,
    Directory,
    Rename,
}

#[derive(Clone)]
enum NameOperation {
    File(PathBuf),
    Directory(PathBuf),
    Rename(PathBuf),
}

#[derive(Clone)]
enum Operation {
    File(PathBuf),
    Directory(PathBuf),
    Whiteboard { parent: PathBuf, stem: String },
    Move(PathBuf, PathBuf),
    Trash(PathBuf),
    Delete(PathBuf),
}

impl Operation {
    fn source(&self) -> Option<&Path> {
        match self {
            Self::Move(from, _) | Self::Trash(from) | Self::Delete(from) => Some(from),
            _ => None,
        }
    }

    fn run(&self) -> Result<Option<(PathBuf, Vec<u8>)>, i18n::Message> {
        (|| -> std::io::Result<Option<(PathBuf, Vec<u8>)>> {
            match self {
                Self::File(path) => {
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(path)?;
                }
                Self::Directory(path) => std::fs::create_dir(path)?,
                Self::Whiteboard { parent, stem } => {
                    return create_whiteboard(parent, stem).map(Some);
                }
                Self::Move(from, to) => move_with_comments(from, to)?,
                Self::Trash(path) | Self::Delete(path) => {
                    let companion = comment_companion(path)?;
                    let remove = |path: &Path| {
                        if matches!(self, Self::Trash(_)) {
                            trash::delete(path).map_err(std::io::Error::other)
                        } else if path.symlink_metadata()?.is_dir() {
                            std::fs::remove_dir_all(path)
                        } else {
                            std::fs::remove_file(path)
                        }
                    };
                    remove(path)?;
                    if let Some(sidecar) = companion {
                        let result = if matches!(self, Self::Trash(_)) {
                            trash::delete(&sidecar).map_err(std::io::Error::other)
                        } else {
                            std::fs::remove_file(&sidecar)
                        };
                        result.map_err(|e| {
                            std::io::Error::other(
                                i18n::Message::new("comments.partial_remove")
                                    .arg("path", i18n::display_path(sidecar))
                                    .arg("error", e.to_string()),
                            )
                        })?;
                    }
                }
            }
            Ok(None)
        })()
        .map_err(|error| {
            error
                .get_ref()
                .and_then(|error| error.downcast_ref::<i18n::Message>())
                .cloned()
                .unwrap_or_else(|| error.to_string().into())
        })
    }
}

fn whiteboard_stem(time: chrono::NaiveDateTime) -> String {
    format!("Drawing {}", time.format("%Y-%m-%d %H-%M-%S"))
}

fn create_whiteboard(parent: &Path, stem: &str) -> std::io::Result<(PathBuf, Vec<u8>)> {
    let scene = drawing::Scene::default();
    let limits = drawing::Limits::default();
    for index in 1.. {
        let name = if index == 1 {
            format!("{stem}{WHITEBOARD_SUFFIX}")
        } else {
            format!("{stem} ({index}){WHITEBOARD_SUFFIX}")
        };
        let path = parent.join(name);
        match path.symlink_metadata() {
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        match drawing::persistence::save_checked(&scene, &path, limits, None) {
            Ok(bytes) => return Ok((path, bytes)),
            Err(drawing::Error::Conflict { .. }) => continue,
            Err(error) => return Err(std::io::Error::other(error)),
        }
    }
    unreachable!()
}

fn creation_parent(path: &Path) -> Option<&Path> {
    if path.is_dir() {
        Some(path)
    } else {
        path.parent()
    }
}

fn removal_detail(is_dir: bool, permanent: bool) -> String {
    let mut detail = String::new();
    if is_dir {
        detail.push_str(i18n::t!("files.directory_detail"));
    }
    detail.push_str(i18n::t!("files.keep_detail"));
    if permanent {
        detail.push_str(i18n::t!("files.permanent_detail"));
    }
    detail
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && !name.contains(['/', '\\', '\0'])
        && matches!(
            (
                Path::new(name).components().next(),
                Path::new(name).components().nth(1)
            ),
            (Some(Component::Normal(_)), None)
        )
}

fn relative_entry_path<'a>(path: &'a Path, roots: &[PathBuf]) -> Option<&'a Path> {
    roots
        .iter()
        .filter_map(|root| {
            path.strip_prefix(root)
                .ok()
                .map(|relative| (root.components().count(), relative))
        })
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, relative)| {
            if relative.as_os_str().is_empty() {
                Path::new(".")
            } else {
                relative
            }
        })
}

#[derive(Clone, Copy)]
pub(super) enum PathCopy {
    Relative,
    Absolute,
}

impl PathCopy {
    pub(super) const ALL: [Self; 2] = [Self::Relative, Self::Absolute];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Relative => "files.copy_relative_path",
            Self::Absolute => "files.copy_absolute_path",
        }
    }

    pub(super) fn icon(self) -> ui::Icon {
        match self {
            Self::Relative => ui::Icon::RelativePath,
            Self::Absolute => ui::Icon::AbsolutePath,
        }
    }

    pub(super) fn resolve<'a>(self, path: &'a Path, roots: &[PathBuf]) -> Option<&'a Path> {
        match self {
            Self::Relative => relative_entry_path(path, roots),
            Self::Absolute => Some(path),
        }
    }
}

pub(super) fn path_clipboard_item(path: &Path) -> ClipboardItem {
    ClipboardItem::new_string(i18n::display_path(path))
}

#[cfg(any(windows, test))]
fn explorer_select_command(path: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("explorer.exe");
    command.arg("/select,");
    command.arg(file_paths::windows_shell_path(path).as_os_str());
    command
}

fn rename_selection_end(name: &str, is_directory: bool) -> usize {
    if is_directory {
        name.chars().count()
    } else if drawing::file_format::is_markdown(Path::new(name)) {
        name[..name.len() - WHITEBOARD_SUFFIX.len()].chars().count()
    } else {
        Path::new(name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(name)
            .chars()
            .count()
    }
}

fn path_after_move(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    if DocumentKind::for_path(from) == DocumentKind::Markdown
        && path == note_comments::storage::path_for(from)
        && to.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        return Some(note_comments::storage::path_for(to));
    }
    let suffix = path.strip_prefix(from).ok()?;
    // Joining an empty suffix appends a separator, which is invalid for a file.
    Some(if suffix.as_os_str().is_empty() {
        to.to_owned()
    } else {
        to.join(suffix)
    })
}

fn move_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    if from == to {
        return Ok(());
    }
    let parent = to
        .parent()
        .ok_or_else(|| std::io::Error::other(i18n::Message::new("files.missing_target")))?;
    let parent = parent.canonicalize()?;
    if parent.starts_with(from.canonicalize()?) && from.is_dir() {
        return Err(std::io::Error::other(i18n::Message::new(
            "files.move_into_self",
        )));
    }
    if to.symlink_metadata().is_ok() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            i18n::Message::new("files.target_exists"),
        ));
    }
    // Atomic no-clobber rename, including directories. Cross-device moves fail
    // instead of leaving a partially copied tree or deleting the source.
    renamore::rename_exclusive(from, to)
}

/// Never treat a directory or symlink with a reserved suffix as a companion.
fn comment_companion(document: &Path) -> std::io::Result<Option<PathBuf>> {
    if DocumentKind::for_path(document) != DocumentKind::Markdown
        || !document.symlink_metadata()?.is_file()
    {
        return Ok(None);
    }
    let path = note_comments::storage::path_for(document);
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => Ok(Some(path)),
        Ok(_) => Err(std::io::Error::other(
            i18n::Message::new("comments.invalid_companion").arg("path", i18n::display_path(path)),
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn move_with_comments(from: &Path, to: &Path) -> std::io::Result<()> {
    if from == to {
        return Ok(());
    }
    let sidecar = comment_companion(from)?;
    let target = note_comments::storage::path_for(to);
    if DocumentKind::for_path(to) == DocumentKind::Markdown && from.symlink_metadata()?.is_file() {
        match target.symlink_metadata() {
            Ok(_) => {
                return Err(std::io::Error::other(
                    i18n::Message::new("comments.target_exists")
                        .arg("path", i18n::display_path(target)),
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    let Some(source) = sidecar else {
        return move_no_replace(from, to);
    };
    if DocumentKind::for_path(to) != DocumentKind::Markdown {
        return Err(std::io::Error::other(i18n::Message::new(
            "comments.keep_extension",
        )));
    }
    // Move the sidecar first so a failed rollback never leaves the open
    // document tab pointing at a Markdown file that was already moved.
    move_no_replace(&source, &target)?;
    if let Err(error) = move_no_replace(from, to) {
        move_no_replace(&target, &source).map_err(|rollback| {
            std::io::Error::other(
                i18n::Message::new("comments.partial_move")
                    .arg("path", i18n::display_path(&target))
                    .arg("error", rollback.to_string()),
            )
        })?;
        return Err(error);
    }
    Ok(())
}

impl Workspace {
    pub(super) fn reveal_selected(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.folders.selected().cloned() else {
            return;
        };
        let Some(root) = self
            .folders
            .roots
            .iter()
            .filter(|root| path.starts_with(root))
            .max_by_key(|root| root.components().count())
            .cloned()
        else {
            return;
        };
        let mut ancestors: Vec<_> = path
            .ancestors()
            .skip(1)
            .take_while(|parent| parent.starts_with(&root))
            .map(ToOwned::to_owned)
            .collect();
        ancestors.reverse();
        for dir in ancestors {
            self.folders.expanded.insert(dir.clone());
            if !self.folders.directories.contains_key(&dir) {
                self.load_directory(dir, cx);
            }
        }
        self.folders.reveal.set(true);
    }

    pub(super) fn remove_folder(
        &mut self,
        _: &RemoveFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.folders.menu = None;
        if self.folders.busy {
            return;
        }
        let Some(path) = self.folders.selected().cloned() else {
            return;
        };
        if !self.folders.roots.contains(&path) {
            return;
        }
        self.folders.roots.retain(|root| root != &path);
        let roots = &self.folders.roots;
        self.folders
            .comparison_base
            .take_if(|base| !roots.iter().any(|root| base.starts_with(root)));
        self.folders
            .directories
            .retain(|dir, _| roots.iter().any(|root| dir.starts_with(root)));
        self.folders
            .expanded
            .retain(|dir| roots.iter().any(|root| dir.starts_with(root)));
        self.folders
            .reload_requested
            .retain(|dir| roots.iter().any(|root| dir.starts_with(root)));
        self.folders
            .expand_pending
            .retain(|dir| roots.iter().any(|root| dir.starts_with(root)));
        self.folders.select_one(None);
        self.folders.error = None;
        self.focus_workspace(window, cx);
        self.refresh_project_search(false, cx);
        cx.notify();
    }

    pub(super) fn cancel_project_action(
        &mut self,
        _: &CancelProjectAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editing = self.folders.editing.is_some();
        if !self.folders.busy {
            self.folders.editing = None;
        }
        if self.folders.menu.take().is_none() {
            if !editing {
                self.folders.comparison_base = None;
            }
            self.folders.select_one(self.folders.selected().cloned());
        }
        window.focus(self.folders.focus.as_ref().unwrap(), cx);
        cx.notify();
    }

    fn begin_name(&mut self, kind: NameKind, window: &mut Window, cx: &mut Context<Self>) {
        self.folders.menu = None;
        if self.folders.busy || self.folders.marked().len() > 1 {
            return;
        }
        let Some(path) = self.folders.selected().cloned() else {
            return;
        };
        let rename = matches!(kind, NameKind::Rename);
        if rename && self.folders.roots.contains(&path) {
            return;
        }
        let Some(parent) = creation_parent(&path).map(Path::to_owned) else {
            return;
        };
        let input = cx.new(|cx| {
            TextInput::standalone("", cx).with_font_size(super::project_panel::NAME_FONT_SIZE)
        });
        if rename {
            input.update(cx, |input, cx| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                input.set(&name, cx);
                input.select_range(0..rename_selection_end(&name, path.is_dir()), cx);
            });
        }
        if !rename {
            self.folders.expanded.insert(parent.clone());
            if !self.folders.directories.contains_key(&parent) {
                self.load_directory(parent.clone(), cx);
            }
            self.folders.select_one(Some(parent.clone()));
        }
        self.reveal_selected(cx);
        // Like Zed's filename editor, blur confirms a nonempty name without
        // stealing focus back from the user's next interaction.
        let blur = cx.on_blur(
            &input.read(cx).focus.clone(),
            window,
            |workspace, window, cx| {
                if workspace.folders.busy || !window.is_window_active() {
                    return;
                }
                let Some(edit) = &workspace.folders.editing else {
                    return;
                };
                let name = edit.input.read(cx).text.to_string();
                if name.trim().is_empty() {
                    workspace.folders.editing = None;
                    cx.notify();
                } else if edit.failed_name.as_deref() != Some(name.as_str()) {
                    workspace.confirm_name(window, cx);
                }
            },
        );
        window.focus(&input.read(cx).focus.clone(), cx);
        self.folders.editing = Some(NameEdit {
            input,
            operation: match kind {
                NameKind::Rename => NameOperation::Rename(path),
                NameKind::Directory => NameOperation::Directory(parent),
                NameKind::File => NameOperation::File(parent),
            },
            failed_name: None,
            reveal: std::cell::Cell::new(true),
            _blur: blur,
        });
        cx.notify();
    }

    pub(super) fn new_entry_file(
        &mut self,
        _: &NewEntryFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_name(NameKind::File, window, cx);
    }
    pub(super) fn new_entry_directory(
        &mut self,
        _: &NewEntryDirectory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_name(NameKind::Directory, window, cx);
    }
    pub(super) fn new_entry_whiteboard(
        &mut self,
        _: &NewEntryWhiteboard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.folders.menu = None;
        let Some(parent) = self.folders.selected().and_then(|p| creation_parent(p)) else {
            return;
        };
        self.run_operation(
            Operation::Whiteboard {
                parent: parent.to_owned(),
                stem: whiteboard_stem(chrono::Local::now().naive_local()),
            },
            window,
            cx,
        );
    }
    pub(super) fn rename_entry(
        &mut self,
        _: &RenameEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_name(NameKind::Rename, window, cx);
    }

    pub(super) fn select_for_compare(
        &mut self,
        _: &SelectForCompare,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.folders.marked().len() <= 1
            && let Some(path) = self.folders.selected()
            && DocumentKind::for_path(path) == DocumentKind::Markdown
            && path.is_file()
        {
            self.folders.comparison_base = Some(path.clone());
            cx.notify();
        }
    }

    pub(super) fn copy_relative_path(
        &mut self,
        _: &CopyRelativePath,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = self.folders.selected()
            && let Some(relative) = PathCopy::Relative.resolve(path, &self.folders.roots)
        {
            cx.write_to_clipboard(path_clipboard_item(relative));
        }
    }

    pub(super) fn copy_absolute_path(
        &mut self,
        _: &CopyAbsolutePath,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = self.folders.selected() {
            cx.write_to_clipboard(path_clipboard_item(path));
        }
    }

    pub(super) fn open_in_file_manager(
        &mut self,
        _: &OpenInFileManager,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = self.folders.selected().cloned() {
            Self::open_path_in_file_manager(path, cx);
        }
    }

    pub(super) fn open_path_in_file_manager(path: PathBuf, cx: &mut Context<Self>) {
        #[cfg(windows)]
        Self::open_in_explorer(path, cx);
        #[cfg(not(windows))]
        if path.is_dir() {
            cx.open_with_system(&path);
        } else {
            cx.reveal_path(&path);
        }
    }

    #[cfg(any(windows, test))]
    fn open_in_explorer(path: PathBuf, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn(async move {
            if path.metadata()?.is_dir() {
                return Ok(Some(path));
            }
            // Only file selection needs to bypass GPUI's SHOpenFolderAndSelectItems
            // call, which runs on a worker without guaranteed COM initialization.
            explorer_select_command(&path).spawn().map(|_| None)
        });
        cx.spawn(async move |workspace, cx| {
            let result = task.await;
            workspace
                .update(cx, |workspace, cx| match result {
                    Ok(Some(directory)) => cx.open_with_system(&directory),
                    Ok(None) => {}
                    Err(error) => workspace.show_project_error(
                        i18n::Message::new("files.operation_failed")
                            .arg("error", error.to_string()),
                        cx,
                    ),
                })
                .ok();
        })
        .detach();
    }

    fn confirm_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folders.busy {
            return;
        }
        let Some(edit) = &mut self.folders.editing else {
            return;
        };
        let name = edit.input.read(cx).text.to_string();
        if !valid_name(&name) {
            self.operation_error(i18n::t!("files.invalid_name").into(), cx);
            return;
        }
        edit.input.update(cx, |input, cx| {
            input.error = false;
            cx.notify();
        });
        let operation = match &edit.operation {
            NameOperation::File(parent) => Operation::File(parent.join(name)),
            NameOperation::Directory(parent) => Operation::Directory(parent.join(name)),
            NameOperation::Rename(path) => Operation::Move(path.clone(), path.with_file_name(name)),
        };
        edit.failed_name = None;
        self.run_operation(operation, window, cx);
    }

    pub(super) fn trash_entry(
        &mut self,
        _: &TrashEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_removal(false, window, cx);
    }
    pub(super) fn delete_entry(
        &mut self,
        _: &DeleteEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_removal(true, window, cx);
    }

    fn confirm_removal(&mut self, permanent: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.folders.menu = None;
        if self.folders.busy || self.folders.marked().len() > 1 {
            return;
        }
        let Some(path) = self.folders.selected().cloned() else {
            return;
        };
        if self.folders.roots.contains(&path) {
            return;
        }
        let label = if permanent {
            i18n::t!("files.permanent")
        } else {
            i18n::t!("files.trash")
        };
        let kind = std::fs::symlink_metadata(&path);
        let mut detail = removal_detail(kind.as_ref().is_ok_and(|m| m.is_dir()), permanent);
        if kind.is_ok_and(|m| m.is_file())
            && DocumentKind::for_path(&path) == DocumentKind::Markdown
        {
            let sidecar = note_comments::storage::path_for(&path);
            detail.push_str(&i18n::t!(
                "comments.remove_detail",
                path = i18n::display_path(sidecar)
            ));
        }
        let prompt = window.prompt(
            PromptLevel::Warning,
            &i18n::t!(
                "files.confirm",
                action = label,
                path = i18n::display_path(&path)
            ),
            Some(&detail),
            &[i18n::t!("common.cancel"), label],
            cx,
        );
        self.folders.busy = true;
        cx.spawn_in(window, async move |workspace, cx| {
            let confirmed = matches!(prompt.await, Ok(1));
            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.folders.busy = false;
                    if confirmed {
                        workspace.run_operation(
                            if permanent {
                                Operation::Delete(path)
                            } else {
                                Operation::Trash(path)
                            },
                            window,
                            cx,
                        );
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn move_entry(
        &mut self,
        _: &MoveEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((from, directory)) = self.folders.pending_move.take() else {
            return;
        };
        if self.folders.busy || self.folders.roots.contains(&from) {
            return;
        }
        let Some(name) = from.file_name() else { return };
        let to = directory.join(name);
        self.run_operation(Operation::Move(from, to), window, cx);
    }

    fn run_operation(&mut self, operation: Operation, window: &mut Window, cx: &mut Context<Self>) {
        if self.folders.busy {
            return;
        }
        let refocus = self
            .folders
            .editing
            .as_ref()
            .is_none_or(|edit| edit.input.read(cx).focus.is_focused(window));
        let affected: Vec<_> = self
            .documents()
            .filter(|tab| {
                operation.source().is_some_and(|source| {
                    tab.path(cx).is_some_and(|path| {
                        path.starts_with(source)
                            || (DocumentKind::for_path(source) == DocumentKind::Markdown
                                && path == note_comments::storage::path_for(source))
                    })
                })
            })
            .map(|tab| tab.editor.clone())
            .collect();
        if affected
            .iter()
            .any(|editor| !editor.read(cx).path_operation_ready())
        {
            self.operation_error(i18n::t!("files.busy").into(), cx);
            return;
        }
        for editor in &affected {
            editor.lock_path_operation(cx);
        }
        self.folders.busy = true;
        let task_operation = operation.clone();
        self.folders.expand_pending.clear();
        let task = cx
            .background_executor()
            .spawn(async move { task_operation.run() });
        cx.spawn_in(window, async move |workspace, cx| {
            let result = task.await;
            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.folders.busy = false;
                    for editor in affected {
                        let path = if result.is_ok() {
                            if let Operation::Move(from, to) = &operation {
                                editor
                                    .read(cx)
                                    .path()
                                    .and_then(|path| path_after_move(path, from, to))
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        editor.finish_path_operation(path, cx);
                    }
                    let created = match result {
                        Ok(created) => created,
                        Err(error) => {
                            workspace.operation_error(error, cx);
                            return;
                        }
                    };
                    workspace.folders.editing = None;
                    workspace.folders.error = None;
                    // Once the unique filename is known, open it like any new file.
                    let operation = created.map_or(operation, |(path, bytes)| {
                        workspace.record_save(
                            path.clone(),
                            crate::document_history::SavedContent::Bytes(std::sync::Arc::new(
                                bytes,
                            )),
                            cx,
                        );
                        Operation::File(path)
                    });
                    match &operation {
                        Operation::Move(from, to) => {
                            workspace.move_history(from.clone(), to.clone(), cx);
                            for tab in &mut workspace.tabs {
                                if let Some(path) = tab
                                    .requested_path
                                    .as_deref()
                                    .and_then(|path| path_after_move(path, from, to))
                                {
                                    tab.requested_path = Some(path);
                                }
                            }
                            if let Some(base) = &workspace.folders.comparison_base
                                && let Some(new) = path_after_move(base, from, to)
                            {
                                workspace.folders.comparison_base = (DocumentKind::for_path(&new)
                                    == DocumentKind::Markdown)
                                    .then_some(new);
                            }
                            // Explicitly opened nested roots follow a renamed ancestor.
                            for root in &mut workspace.folders.roots {
                                if let Some(path) = path_after_move(root, from, to) {
                                    *root = path;
                                }
                            }
                            workspace.refresh_project_search(false, cx);
                            workspace.folders.select_one(Some(to.clone()));
                        }
                        Operation::File(path) if refocus => {
                            workspace.open_path(path.clone(), window, cx)
                        }
                        Operation::File(path) => {
                            workspace.folders.select_one(Some(path.clone()));
                        }
                        Operation::Directory(path) => {
                            workspace.folders.select_one(Some(path.clone()));
                        }
                        Operation::Trash(path) | Operation::Delete(path) => {
                            let removed = path.clone();
                            workspace.write_history(
                                move |store| store.remove_reviews_under(&removed),
                                cx,
                            );
                            workspace
                                .folders
                                .comparison_base
                                .take_if(|base| base.starts_with(path));
                            workspace.folders.select_one(None);
                        }
                        Operation::Whiteboard { .. } => unreachable!(),
                    }
                    let mut refresh: Vec<_> = workspace.folders.expanded.iter().cloned().collect();
                    refresh.extend(workspace.folders.roots.iter().cloned());
                    workspace.folders.directories.clear();
                    workspace.folders.reload_requested.clear();
                    for dir in refresh {
                        if dir.is_dir() {
                            workspace.load_directory(dir, cx);
                        }
                    }
                    workspace.reveal_selected(cx);
                    if refocus && !matches!(operation, Operation::File(_)) {
                        window.focus(workspace.folders.focus.as_ref().unwrap(), cx);
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn operation_error(&mut self, error: i18n::Message, cx: &mut Context<Self>) {
        if let Some(edit) = &mut self.folders.editing {
            edit.failed_name = Some(edit.input.read(cx).text.to_string());
            edit.input.update(cx, |input, cx| {
                input.error = true;
                cx.notify();
            });
        }
        self.show_project_error(
            i18n::Message::new("files.operation_failed").arg("error", error),
            cx,
        );
    }

    pub(super) fn show_project_error(&mut self, message: i18n::Message, cx: &mut Context<Self>) {
        self.folders.error = Some(message);
        cx.notify();
    }

    pub(super) fn show_transient_notice(&mut self, message: i18n::Message, cx: &mut Context<Self>) {
        // Replacing or dismissing the notice cancels its timer. Persistent
        // errors have their own lifetime and must never be cleared by it.
        let clear = cx.spawn(async move |workspace, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(3))
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    workspace.transient_notice = None;
                    cx.notify();
                })
                .ok();
        });
        self.transient_notice = Some((message, clear));
        cx.notify();
    }

    fn project_menu_items(&self, path: &Path) -> (Vec<ProjectMenuItem>, Vec<usize>) {
        // Never offer a single-entry command for a multi-selection.
        if self.folders.marked().len() > 1 {
            let mut items: Vec<ProjectMenuItem> = Vec::new();
            if self.folders.comparison_paths().is_some() {
                items.push((
                    i18n::t!("files.compare_selected"),
                    ui::Icon::FileDiff,
                    "",
                    Box::new(CompareSelected),
                ));
            }
            return (items, Vec::new());
        }
        let mut items: Vec<ProjectMenuItem> = vec![
            (
                i18n::t!("files.new_file"),
                ui::Icon::FilePlus,
                "",
                Box::new(NewEntryFile),
            ),
            (
                i18n::t!("files.new_directory"),
                ui::Icon::FolderPlus,
                "",
                Box::new(NewEntryDirectory),
            ),
            (
                i18n::t!("files.new_whiteboard"),
                ui::Icon::Paintbrush,
                "",
                Box::new(NewEntryWhiteboard),
            ),
            (
                i18n::t!("files.open_in_file_manager"),
                ui::Icon::ExternalLink,
                "",
                Box::new(OpenInFileManager),
            ),
        ];
        let is_dir = path.is_dir();
        let mut separators = vec![items.len()];
        if !is_dir && DocumentKind::for_path(path) == DocumentKind::Markdown {
            if self.folders.comparison_paths().is_some() {
                items.push((
                    i18n::t!("files.compare_with_selected"),
                    ui::Icon::CompareFiles,
                    "",
                    Box::new(CompareSelected),
                ));
            }
            items.push((
                i18n::t!("files.select_for_compare"),
                ui::Icon::SelectForCompare,
                "",
                Box::new(SelectForCompare),
            ));
            separators.push(items.len());
        }
        items.extend(PathCopy::ALL.map(|kind| {
            let action: Box<dyn Action> = match kind {
                PathCopy::Relative => Box::new(CopyRelativePath),
                PathCopy::Absolute => Box::new(CopyAbsolutePath),
            };
            (i18n::t!(kind.label()), kind.icon(), "", action)
        }));
        separators.push(items.len());
        if self.folders.roots.iter().any(|root| root == path) {
            items.push((
                i18n::t!("files.remove"),
                ui::Icon::FolderMinus,
                "",
                Box::new(RemoveFolder),
            ));
        } else {
            items.extend([
                (
                    i18n::t!("files.rename"),
                    ui::Icon::Rename,
                    "F2",
                    Box::new(RenameEntry) as Box<dyn Action>,
                ),
                (
                    i18n::t!("files.trash"),
                    ui::Icon::Trash,
                    "Del",
                    Box::new(TrashEntry),
                ),
                (
                    i18n::t!("files.delete"),
                    ui::Icon::Trash,
                    "",
                    Box::new(DeleteEntry),
                ),
            ]);
        }
        if is_dir {
            separators.push(items.len());
            items.extend([
                (
                    i18n::t!("files.expand"),
                    ui::Icon::ExpandAll,
                    "",
                    Box::new(ExpandAll) as Box<dyn Action>,
                ),
                (
                    i18n::t!("files.collapse"),
                    ui::Icon::CollapseAll,
                    "",
                    Box::new(CollapseAll),
                ),
            ]);
        }
        (items, separators)
    }

    fn run_project_menu_item(
        &mut self,
        action: &dyn Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.folders.menu = None;
        window.focus(self.folders.focus.as_ref().unwrap(), cx);
        window.dispatch_action(action.boxed_clone(), cx);
        cx.notify();
    }

    pub(super) fn project_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.folders.menu.as_ref()?;
        let path = self.folders.selected()?;
        let theme = theme::theme(cx);
        let (items, separators) = self.project_menu_items(path);
        let count = items.len();
        let selected = menu
            .selected
            .and_then(|i| items.get(i))
            .map(|item| item.3.boxed_clone());
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(ui::scaled(8., cx))
                    .child(
                        ui::icon_menu("project-context-menu", cx)
                            .key_context("ProjectPanel Menu")
                            .track_focus(self.folders.focus.as_ref().unwrap())
                            .on_action(cx.listener(
                                move |workspace, command: &MenuCommand, window, cx| match *command {
                                    MenuCommand::Select(selection) => {
                                        if let Some(menu) = &mut workspace.folders.menu {
                                            menu.selected = selection.index(menu.selected, count);
                                            cx.notify();
                                        }
                                    }
                                    MenuCommand::Confirm => {
                                        if let Some(action) = &selected {
                                            workspace.run_project_menu_item(
                                                action.as_ref(),
                                                window,
                                                cx,
                                            );
                                        }
                                    }
                                    MenuCommand::Cancel => workspace.cancel_project_action(
                                        &CancelProjectAction,
                                        window,
                                        cx,
                                    ),
                                },
                            ))
                            .on_mouse_down_out(cx.listener(|workspace, _, _, cx| {
                                workspace.folders.menu = None;
                                cx.notify();
                            }))
                            .when(items.is_empty(), |menu| {
                                menu.child(
                                    div()
                                        .p_2()
                                        .text_color(rgb(theme.muted))
                                        .child(i18n::t!("files.compare_hint")),
                                )
                            })
                            .children(items.into_iter().enumerate().map(
                                |(index, (label, icon, shortcut, action))| {
                                    div()
                                        .when(separators.contains(&index), |group| {
                                            group.child(
                                                div()
                                                    .h(px(1.))
                                                    .mx(ui::u(4.))
                                                    .my(ui::u(4.))
                                                    .bg(rgb(theme.border_variant)),
                                            )
                                        })
                                        .child(
                                            ui::icon_menu_item(
                                                format!("project-command-{index}"),
                                                icon,
                                                label,
                                                shortcut,
                                                menu.selected == Some(index),
                                                &theme,
                                            )
                                            .on_click(
                                                cx.listener(move |workspace, _, window, cx| {
                                                    cx.stop_propagation();
                                                    workspace.run_project_menu_item(
                                                        action.as_ref(),
                                                        window,
                                                        cx,
                                                    );
                                                }),
                                            ),
                                        )
                                },
                            )),
                    ),
            )
            .priority(2)
            .into_any_element(),
        )
    }

    /// Mounted in the existing row (rename) or a new child row (create).
    pub(super) fn entry_name_editor(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let edit = self.folders.editing.as_ref().expect("inline edit");
        if edit.reveal.replace(false) {
            self.folders.scroll.scroll_to_item(row);
        }
        div()
            .id("project-name-input")
            .debug_selector(|| "project-name-input".into())
            .key_context("ProjectNameInput")
            .flex_1()
            .min_w_0()
            .h(ui::u(super::project_panel::NAME_LINE_HEIGHT))
            .text_size(ui::u(super::project_panel::NAME_FONT_SIZE))
            .line_height(ui::u(super::project_panel::NAME_LINE_HEIGHT))
            .flex()
            .items_center()
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|workspace, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => workspace.confirm_name(window, cx),
                    "escape" => workspace.cancel_project_action(&CancelProjectAction, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .when(!self.folders.busy, |field| field.child(edit.input.clone()))
            .when(self.folders.busy, |field| {
                field.child(div().truncate().child(edit.input.read(cx).text.to_string()))
            })
            .into_any_element()
    }

    /// Shared non-modal notification. Persistent errors take priority.
    pub(super) fn project_notification(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let error = self.folders.error.as_ref().or(self.session_error.as_ref());
        let transient = error.is_none();
        let message =
            error.or_else(|| self.transient_notice.as_ref().map(|(message, _)| message))?;
        let project_error = self.folders.error.is_some();
        let theme = theme::theme(cx);
        let (id, dismiss, icon) = if transient {
            (
                "workspace-notice",
                "dismiss-workspace-notice",
                ui::Icon::Info.element(rgb(theme.accent).into()),
            )
        } else {
            (
                "project-error-notification",
                "dismiss-project-error",
                ui::Icon::Warning.element(rgb(theme.caution).into()),
            )
        };
        Some(
            deferred(
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .absolute()
                    .right(ui::u(12.))
                    .bottom(ui::u(40.))
                    .w(ui::u(360.))
                    .max_w_full()
                    .p_3()
                    .rounded_lg()
                    .shadow_md()
                    .occlude()
                    .bg(rgb(theme.menu))
                    .border_1()
                    .border_color(rgb(theme.border))
                    .text_size(ui::u(13.))
                    .text_color(rgb(theme.text))
                    .flex()
                    .gap_2()
                    .items_start()
                    .child(icon)
                    .child(
                        div()
                            .id("workspace-notification-message")
                            .flex_1()
                            .min_w_0()
                            .max_h(ui::u(160.))
                            .overflow_y_scroll()
                            .child(message.to_string()),
                    )
                    .child(
                        div()
                            .id(dismiss)
                            .debug_selector(move || dismiss.into())
                            .size(ui::u(20.))
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(move |style| style.bg(rgb(theme.menu_selected)))
                            .child(ui::Icon::Close.element(rgb(theme.muted).into()))
                            .on_click(cx.listener(move |workspace, _, _, cx| {
                                if transient {
                                    workspace.transient_notice = None;
                                } else if project_error {
                                    workspace.folders.error = None;
                                } else {
                                    workspace.session_error = None;
                                }
                                cx.notify();
                            })),
                    ),
            )
            .priority(1)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        NameKind, Operation, RemoveFolder, WHITEBOARD_SUFFIX, Workspace, create_whiteboard,
        move_no_replace, relative_entry_path, removal_detail, rename_selection_end, valid_name,
        whiteboard_stem,
    };
    use gpui::{MouseButton, TestAppContext, point, px};
    use std::path::{Path, PathBuf};

    #[gpui::test]
    fn transient_notice_restarts_timeout_and_never_clears_errors(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        for message in ["first", "second"] {
            workspace.update(visual, |w, cx| w.show_transient_notice(message.into(), cx));
            visual.run_until_parked();
            visual
                .executor()
                .advance_clock(std::time::Duration::from_secs(2));
            visual.run_until_parked();
            assert!(visual.debug_bounds("workspace-notice").is_some());
        }
        workspace.update(visual, |w, cx| w.show_project_error("error".into(), cx));
        visual.run_until_parked();
        assert!(visual.debug_bounds("workspace-notice").is_none());
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(2));
        visual.run_until_parked();
        assert!(visual.debug_bounds("project-error-notification").is_some());
        workspace.read_with(visual, |w, _| assert!(w.transient_notice.is_none()));
    }

    #[test]
    fn explorer_selects_files_with_ordinary_windows_paths() {
        for (path, expected) in [
            (r"\\?\C:\我的 笔记\a.md", r"C:\我的 笔记\a.md"),
            (
                r"\\?\UNC\server\share\笔记 1.md",
                r"\\server\share\笔记 1.md",
            ),
        ] {
            let command = super::explorer_select_command(Path::new(path));
            assert_eq!(command.get_program(), "explorer.exe");
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                ["/select,", expected]
            );
        }
    }

    #[gpui::test]
    fn explorer_reports_a_missing_target_in_the_tree(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let (workspace, visual) = cx
            .add_window_view(|window, cx| Workspace::new(vec![dir.path().to_owned()], window, cx));
        visual.run_until_parked();
        workspace.update(visual, |workspace, cx| {
            assert!(workspace.folders.error.is_none());
            Workspace::open_in_explorer(dir.path().join("missing.md"), cx);
        });
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.folders.error.is_some())
        });
        visual.update(|window, _| window.remove_window());
    }

    #[test]
    fn removal_details_match_entry_type_and_operation() {
        i18n::set_language(i18n::Language::SimplifiedChinese);
        for (directory, permanent, expected) in [
            (false, false, "已打开的文档内容会保留。"),
            (false, true, "已打开的文档内容会保留。永久删除不可撤销。"),
            (
                true,
                false,
                "目录操作包含其全部子项。已打开的文档内容会保留。",
            ),
            (
                true,
                true,
                "目录操作包含其全部子项。已打开的文档内容会保留。永久删除不可撤销。",
            ),
        ] {
            assert_eq!(removal_detail(directory, permanent), expected);
        }
        i18n::set_language(i18n::Language::English);
        assert_eq!(
            removal_detail(true, true),
            "The operation includes all items in this folder. Open document contents will be preserved. Permanent deletion cannot be undone."
        );
        i18n::set_language(i18n::Language::System);
    }

    #[test]
    fn names_are_single_components() {
        for name in ["", " ", ".", "..", "a/b", "a\\b", "/tmp"] {
            assert!(!valid_name(name));
        }
        for name in ["笔记.md", ".env", "my note.md"] {
            assert!(valid_name(name));
        }
    }

    #[test]
    fn rename_selects_stem_but_preserves_extensions_and_directory_names() {
        for (name, directory, selected) in [
            ("note.md", false, "note"),
            ("aa.excalidraw.md", false, "aa"),
            ("白板🦀.EXCALIDRAW.MD", false, "白板🦀"),
            ("aa.excalidraw", false, "aa"),
            ("aa.excalidraw.md", true, "aa.excalidraw.md"),
            ("archive.tar.gz", false, "archive.tar"),
            (".env", false, ".env"),
            (".env.local", false, ".env"),
            ("笔记🦀.md", false, "笔记🦀"),
            ("README", false, "README"),
            ("folder.name", true, "folder.name"),
        ] {
            assert_eq!(
                rename_selection_end(name, directory),
                selected.chars().count()
            );
        }
    }

    #[test]
    fn reviewed_files_move_together_without_clobbering_either_target() {
        use note_comments::storage::path_for;
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("a.md");
        let to = dir.path().join("b.markdown");
        fs::write(&from, "doc").unwrap();
        fs::write(path_for(&from), "review").unwrap();
        let op = Operation::Move(from.clone(), to.clone());
        fs::write(path_for(&to), "other review").unwrap();
        assert!(op.run().is_err());
        assert_eq!(fs::read_to_string(path_for(&to)).unwrap(), "other review");
        fs::remove_file(path_for(&to)).unwrap();
        fs::write(&to, "other doc").unwrap();
        assert!(op.run().is_err());
        assert!(!path_for(&to).exists());
        assert_eq!(fs::read_to_string(path_for(&from)).unwrap(), "review");
        fs::remove_file(&to).unwrap();
        op.run().unwrap();
        assert!(!from.exists() && !path_for(&from).exists());
        assert_eq!(fs::read_to_string(&to).unwrap(), "doc");
        assert_eq!(fs::read_to_string(path_for(&to)).unwrap(), "review");
        Operation::Delete(to.clone()).run().unwrap();
        assert!(!to.exists() && !path_for(&to).exists());
    }

    #[test]
    fn moves_never_overwrite_or_move_into_descendants() {
        let root = tempfile::tempdir().unwrap();
        let from = root.path().join("from");
        let to = root.path().join("to");
        std::fs::write(&from, "source").unwrap();
        std::fs::write(&to, "destination").unwrap();
        assert!(move_no_replace(&from, &to).is_err());
        assert_eq!(std::fs::read_to_string(&from).unwrap(), "source");
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "destination");
        let directory = root.path().join("dir");
        std::fs::create_dir(&directory).unwrap();
        assert!(move_no_replace(&directory, &directory.join("child")).is_err());
        let moved = root.path().join("moved");
        move_no_replace(&from, &moved).unwrap();
        assert!(!from.exists());
        assert_eq!(std::fs::read_to_string(moved).unwrap(), "source");
    }

    #[gpui::test]
    fn menu_actions_and_f2_rename_preserve_open_document(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("note.md");
        std::fs::write(&file, "original").unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::new(vec![root.path().into(), file.clone()], window, cx)
        });
        visual.run_until_parked();
        visual.simulate_input("unsaved ");
        let label_bounds = visual.debug_bounds("directory-label-1").unwrap();
        let row = visual.debug_bounds("directory-row-1").unwrap().center();
        visual.simulate_mouse_down(row, MouseButton::Right, Default::default());
        visual.simulate_mouse_up(row, MouseButton::Right, Default::default());
        assert!(visual.debug_bounds("project-context-menu").is_some());
        // The menu dispatches RenameEntry rather than calling an independent path.
        let rename = visual.debug_bounds("project-command-7").unwrap().center();
        visual.simulate_click(rename, Default::default());
        let input_bounds = visual.debug_bounds("project-name-input").unwrap();
        assert_eq!(
            input_bounds, label_bounds,
            "editing must use the label's exact bounds"
        );
        let row_bounds = visual.debug_bounds("directory-row-1").unwrap();
        assert!(input_bounds.left() > row_bounds.left());
        assert!(input_bounds.right() <= row_bounds.right());
        assert!(input_bounds.top() >= row_bounds.top());
        assert!(input_bounds.bottom() <= row_bounds.bottom());
        assert!(visual.debug_bounds("project-name-dialog").is_none());
        visual.simulate_input("renamed");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        let renamed = root.path().join("renamed.md");
        assert!(renamed.exists());
        assert!(!file.exists());
        workspace.read_with(visual, |workspace, cx| {
            let editor = workspace.tabs.last().unwrap().editor.read(cx);
            assert_eq!(editor.path(), Some(renamed.as_path()));
            assert!(editor.is_dirty());
        });
        visual.simulate_keystrokes("f2");
        assert!(visual.debug_bounds("project-name-input").is_some());
        visual.simulate_keystrokes("escape");
        // Removing a root never deletes files or closes dirty tabs.
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.folders.select_one(Some(root.path().into()));
                workspace.remove_folder(&RemoveFolder, window, cx);
                assert!(workspace.folders.roots.is_empty());
                assert!(workspace.is_dirty(cx));
                assert_eq!(workspace.tabs.len(), 1);
            })
        });
        assert!(renamed.exists());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn new_entries_move_and_delete_keep_tab_content(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![root.path().into()], window, cx));
        visual.run_until_parked();
        let row = visual.debug_bounds("directory-row-0").unwrap().center();
        visual.simulate_mouse_down(row, MouseButton::Right, Default::default());
        visual.simulate_mouse_up(row, MouseButton::Right, Default::default());
        let create = visual.debug_bounds("project-command-0").unwrap().center();
        visual.simulate_click(create, Default::default());
        visual.simulate_input("created.md");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        let file = root.path().join("created.md");
        assert!(file.exists());
        let folder = root.path().join("folder");
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.run_operation(Operation::Directory(folder.clone()), window, cx);
            })
        });
        visual.run_until_parked();
        assert!(folder.is_dir());
        let source = visual.debug_bounds("directory-row-2").unwrap().center();
        let destination = visual.debug_bounds("directory-row-1").unwrap().center();
        visual.simulate_mouse_down(source, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(
            source + point(px(20.), px(0.)),
            MouseButton::Left,
            Default::default(),
        );
        visual.simulate_mouse_move(destination, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(destination, MouseButton::Left, Default::default());
        visual.run_until_parked();
        let moved = folder.join("created.md");
        assert!(moved.exists());
        assert!(!file.exists());
        // Del is scoped to the tree and canceling the trash prompt is harmless.
        visual.simulate_keystrokes("delete");
        visual.simulate_prompt_answer(i18n::t!("common.cancel"));
        visual.run_until_parked();
        assert!(moved.exists());
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                assert_eq!(
                    workspace.tabs.last().unwrap().editor.read(cx).path(),
                    Some(moved.as_path())
                );
                workspace.run_operation(Operation::Delete(folder.clone()), window, cx);
            })
        });
        visual.run_until_parked();
        assert!(!folder.exists());
        workspace.read_with(visual, |workspace, cx| {
            assert!(workspace.tabs.last().unwrap().editor.read(cx).is_dirty());
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn file_menu_copies_paths_and_creates_a_whiteboard_beside_the_file(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let folder = root.join("nested");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("note.md");
        std::fs::write(&file, "note").unwrap();
        let history = tempfile::tempdir().unwrap();
        let store = || crate::local_history::Store::at(history.path().to_owned());
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            let mut workspace = Workspace::new(vec![root.clone(), file.clone()], window, cx);
            workspace.timeline = crate::timeline::Timeline::start(store(), cx);
            workspace
        });
        visual.run_until_parked();

        let open_menu = |visual: &mut gpui::VisualTestContext| {
            let row = visual.debug_bounds("directory-row-2").unwrap().center();
            visual.simulate_mouse_down(row, MouseButton::Right, Default::default());
            visual.simulate_mouse_up(row, MouseButton::Right, Default::default());
        };
        for (command, expected) in [
            ("project-command-5", Path::new("nested").join("note.md")),
            ("project-command-6", file.clone()),
        ] {
            open_menu(visual);
            let item = visual.debug_bounds(command).unwrap().center();
            visual.simulate_click(item, Default::default());
            visual.update(|_, cx| {
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().unwrap(),
                    i18n::display_path(expected)
                );
            });
        }
        open_menu(visual);
        let create = visual.debug_bounds("project-command-2").unwrap();
        let file_manager = visual.debug_bounds("project-command-3").unwrap();
        let select = visual.debug_bounds("project-command-4").unwrap();
        let relative = visual.debug_bounds("project-command-5").unwrap();
        let absolute = visual.debug_bounds("project-command-6").unwrap();
        let rename = visual.debug_bounds("project-command-7").unwrap();
        assert_eq!(create.bottom(), file_manager.top());
        assert!(file_manager.bottom() < select.top());
        assert!(select.bottom() < relative.top());
        assert_eq!(relative.bottom(), absolute.top());
        assert!(absolute.bottom() < rename.top());
        visual.simulate_click(create.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("project-name-input").is_none());
        let drawing = workspace.read_with(visual, |workspace, cx| {
            workspace
                .active_drawing()
                .unwrap()
                .read(cx)
                .path()
                .unwrap()
                .to_owned()
        });
        assert_eq!(drawing.parent(), Some(folder.as_path()));
        let timestamp = drawing
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .strip_prefix("Drawing ")
            .unwrap()
            .strip_suffix(WHITEBOARD_SUFFIX)
            .unwrap();
        assert!(chrono::NaiveDateTime::parse_from_str(timestamp, "%Y-%m-%d %H-%M-%S").is_ok());
        assert_eq!(
            drawing::persistence::read(&drawing, drawing::Limits::default()).unwrap(),
            drawing::Scene::default()
        );
        let entries = store().list(&drawing).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source, crate::local_history::Source::Save);
        assert_eq!(
            store().read(entries[0].id).unwrap(),
            std::fs::read_to_string(&drawing).unwrap()
        );
        assert!(visual.debug_bounds("drawing-surface").is_some());
        visual.update(|window, _| window.remove_window());
    }

    #[test]
    fn whiteboards_created_in_the_same_second_get_unique_names() {
        let dir = tempfile::tempdir().unwrap();
        let time = chrono::NaiveDate::from_ymd_opt(2026, 11, 22)
            .unwrap()
            .and_hms_opt(16, 4, 5)
            .unwrap();
        let stem = whiteboard_stem(time);
        assert_eq!(stem, "Drawing 2026-11-22 16-04-05");
        let first = create_whiteboard(dir.path(), &stem).unwrap().0;
        assert_eq!(first, dir.path().join(format!("{stem}{WHITEBOARD_SUFFIX}")));
        let original = std::fs::read(&first).unwrap();
        let second = create_whiteboard(dir.path(), &stem).unwrap().0;
        assert_eq!(
            second,
            dir.path().join(format!("{stem} (2){WHITEBOARD_SUFFIX}"))
        );
        assert_eq!(std::fs::read(&first).unwrap(), original);
    }

    #[gpui::test]
    fn f2_renames_an_open_whiteboard_and_updates_its_path(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let drawing = create_whiteboard(&root, "aa").unwrap().0;
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::new(vec![drawing.clone(), root.clone()], window, cx)
        });
        visual.run_until_parked();
        let row = visual.debug_bounds("directory-row-1").unwrap().center();
        visual.simulate_mouse_down(row, MouseButton::Right, Default::default());
        visual.simulate_mouse_up(row, MouseButton::Right, Default::default());
        assert!(visual.debug_bounds("project-context-menu").is_some());
        visual.simulate_keystrokes("f2");
        assert!(visual.debug_bounds("project-name-input").is_some());
        visual.simulate_input("白板");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();

        assert!(!drawing.exists());
        let renamed = root.join("白板.excalidraw.md");
        assert!(renamed.is_file());
        workspace.read_with(visual, |workspace, cx| {
            let path = workspace.active_drawing().unwrap().read(cx).path().unwrap();
            assert_eq!(path.as_os_str(), renamed.as_os_str());
            assert!(path.is_file());
            let requested = workspace.tabs[0].requested_path.as_ref().unwrap();
            assert_eq!(requested.as_os_str(), renamed.as_os_str());
        });
        visual.update(|window, _| window.remove_window());
    }

    #[cfg(not(windows))]
    #[gpui::test]
    fn menu_deletes_open_whiteboard_with_legacy_timestamp(cx: &mut TestAppContext) {
        cx.update(|cx| {
            theme::init(cx);
            crate::install_prompt_renderer(cx);
        });
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let folder = root.join("01 TODO");
        std::fs::create_dir(&folder).unwrap();
        let drawing = create_whiteboard(&folder, "Drawing 2026-11-22 21:34:12")
            .unwrap()
            .0;
        let (_, visual) = cx.add_window_view(|window, cx| {
            Workspace::new(vec![drawing.clone(), root.clone()], window, cx)
        });
        visual.run_until_parked();
        let open_delete_prompt = |visual: &mut gpui::VisualTestContext| {
            let row = visual.debug_bounds("directory-row-2").unwrap().center();
            visual.simulate_mouse_down(row, MouseButton::Right, Default::default());
            visual.simulate_mouse_up(row, MouseButton::Right, Default::default());
            let delete = visual.debug_bounds("project-command-8").unwrap().center();
            visual.simulate_click(delete, Default::default());
            assert!(visual.debug_bounds("prompt-content").is_some());
        };
        open_delete_prompt(visual);
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        assert!(visual.debug_bounds("prompt-content").is_none());
        assert!(drawing.is_file());

        open_delete_prompt(visual);
        let confirm = visual.debug_bounds("prompt-answer-1").unwrap().center();
        visual.simulate_click(confirm, Default::default());
        visual.run_until_parked();
        assert!(!drawing.exists());
        assert!(visual.debug_bounds("directory-row-2").is_none());
        visual.update(|window, _| window.remove_window());
    }

    #[test]
    fn relative_paths_use_the_nearest_open_root() {
        let outer = PathBuf::from("outer");
        let inner = outer.join("inner");
        let roots = [outer, inner.clone()];
        assert_eq!(relative_entry_path(&inner, &roots), Some(Path::new(".")));
        assert_eq!(
            relative_entry_path(&inner.join("note.md"), &roots),
            Some(Path::new("note.md"))
        );
        assert_eq!(relative_entry_path(Path::new("unrelated.md"), &roots), None);
    }

    #[gpui::test]
    fn selecting_a_tab_loads_ancestors_without_scanning_other_subtrees(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("a/b");
        std::fs::create_dir_all(&nested).unwrap();
        let other = root.path().join("unopened");
        std::fs::create_dir(&other).unwrap();
        let file = nested.join("note.md");
        std::fs::write(&file, "hello").unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::new(vec![root.path().into(), file.clone()], window, cx)
        });
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.folders.expanded.contains(&nested));
            assert!(!workspace.folders.directories.contains_key(&other));
        });
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.folders.expanded.clear();
                workspace.activate(workspace.active, window, cx);
            })
        });
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.folders.expanded.contains(&nested));
            assert_eq!(workspace.folders.selected(), Some(&file));
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn inline_errors_preserve_layout_and_editing_keys_do_not_delete_files(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("note.md");
        let existing = root.path().join("taken.md");
        std::fs::write(&file, "original").unwrap();
        std::fs::write(&existing, "existing").unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![root.path().into()], window, cx));
        visual.run_until_parked();
        let before = visual.debug_bounds("directory-row-2").unwrap();
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.folders.select_one(Some(file.clone()));
                workspace.begin_name(NameKind::Rename, window, cx);
            })
        });
        // These keys must edit the filename, not invoke TrashEntry.
        visual.simulate_keystrokes("delete");
        workspace.read_with(visual, |workspace, cx| {
            assert_eq!(
                workspace
                    .folders
                    .editing
                    .as_ref()
                    .unwrap()
                    .input
                    .read(cx)
                    .text
                    .to_string(),
                ".md"
            );
            assert!(!workspace.folders.busy);
        });
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("taken.md");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        assert!(visual.debug_bounds("project-error-notification").is_some());
        assert_eq!(visual.debug_bounds("directory-row-2").unwrap(), before);
        workspace.read_with(visual, |workspace, cx| {
            assert_eq!(
                workspace
                    .folders
                    .editing
                    .as_ref()
                    .unwrap()
                    .input
                    .read(cx)
                    .text
                    .to_string(),
                "taken.md"
            );
        });
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "original");
        assert_eq!(std::fs::read_to_string(&existing).unwrap(), "existing");
        let dismiss = visual
            .debug_bounds("dismiss-project-error")
            .unwrap()
            .center();
        visual.simulate_click(dismiss, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("project-error-notification").is_none());
        let input = visual.debug_bounds("project-name-input").unwrap().center();
        visual.simulate_click(input, Default::default());
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("fixed.md");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        assert!(root.path().join("fixed.md").exists());
        assert!(visual.debug_bounds("project-name-input").is_none());
        assert!(visual.debug_bounds("project-error-notification").is_none());
        // A failed directory listing is also a notification, never an error row.
        visual.update(|_, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.folders.roots = vec![root.path().join("missing")];
                workspace
                    .folders
                    .expanded
                    .insert(root.path().join("missing"));
                workspace.load_directory(root.path().join("missing"), cx);
            })
        });
        visual.run_until_parked();
        assert!(visual.debug_bounds("directory-row-1").is_none());
        assert!(visual.debug_bounds("project-error-notification").is_some());
        let dismiss = visual
            .debug_bounds("dismiss-project-error")
            .unwrap()
            .center();
        visual.simulate_click(dismiss, Default::default());
        assert!(visual.debug_bounds("project-error-notification").is_none());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn blank_panel_context_menu_targets_the_selected_root(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let child = second.path().join("note.md");
        std::fs::write(&child, "note").unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::new(vec![first.path().into(), second.path().into()], window, cx)
        });
        visual.run_until_parked();
        for (selected, expected) in [
            (None, first.path().to_owned()),
            (Some(child), second.path().to_owned()),
        ] {
            visual.update(|_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.folders.menu = None;
                    workspace.folders.select_one(selected);
                    cx.notify();
                });
            });
            visual.run_until_parked();
            let bounds = visual.debug_bounds("directory-entries").unwrap();
            let blank = point(bounds.center().x, bounds.bottom() - px(10.));
            visual.simulate_mouse_down(blank, MouseButton::Right, Default::default());
            visual.simulate_mouse_up(blank, MouseButton::Right, Default::default());
            visual.run_until_parked();
            workspace.read_with(visual, |workspace, _| {
                assert_eq!(workspace.folders.selected(), Some(&expected));
                assert!(workspace.folders.menu.is_some());
            });
            assert!(visual.debug_bounds("panel-position-menu").is_none());
            visual.simulate_keystrokes("ctrl-n");
            workspace.read_with(visual, |workspace, _| {
                assert_eq!(workspace.folders.menu.as_ref().unwrap().selected, Some(0));
                assert_eq!(workspace.folders.selected(), Some(&expected));
            });
            visual.simulate_keystrokes("escape");
            workspace.read_with(visual, |workspace, _| {
                assert!(workspace.folders.menu.is_none())
            });
        }
        let bounds = visual.debug_bounds("directory-entries").unwrap();
        let blank = point(bounds.center().x, bounds.bottom() - px(10.));
        visual.simulate_mouse_down(blank, MouseButton::Right, Default::default());
        visual.simulate_mouse_up(blank, MouseButton::Right, Default::default());
        visual.simulate_keystrokes("home enter");
        workspace.read_with(visual, |w, _| {
            assert!(w.folders.menu.is_none());
            assert!(w.folders.editing.as_ref().unwrap().is_creation());
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn new_file_row_follows_directories_and_expanded_descendants(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let assets = root.path().join("assets");
        std::fs::create_dir(&assets).unwrap();
        std::fs::write(assets.join("nested.md"), "nested").unwrap();
        std::fs::write(root.path().join("existing.md"), "existing").unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![root.path().into()], window, cx));
        visual.update(|window, _| window.activate_window());
        visual.run_until_parked();
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.folders.expanded.insert(assets.clone());
                workspace.load_directory(assets.clone(), cx);
                workspace.folders.select_one(Some(root.path().into()));
                workspace.begin_name(NameKind::File, window, cx);
            })
        });
        visual.run_until_parked();
        let directory = visual.debug_bounds("directory-row-1").unwrap();
        let descendant = visual.debug_bounds("directory-row-2").unwrap();
        let new_file = visual.debug_bounds("project-new-entry-row").unwrap();
        let existing_file = visual.debug_bounds("directory-row-4").unwrap();
        assert_eq!(directory.bottom(), descendant.top());
        assert_eq!(descendant.bottom(), new_file.top());
        assert_eq!(new_file.bottom(), existing_file.top());
        assert_eq!(
            visual.debug_bounds("directory-focus-border-3"),
            Some(new_file)
        );
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        assert!(visual.debug_bounds("project-new-entry-row").is_none());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn create_rows_expand_parent_and_support_cancel_and_blur(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("parent");
        std::fs::create_dir(&parent).unwrap();
        std::fs::write(parent.join("existing.md"), "existing").unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            let mut workspace = Workspace::new(vec![root.path().into()], window, cx);
            workspace.add_tab(None, window, cx);
            workspace
        });
        visual.update(|window, _| window.activate_window());
        visual.run_until_parked();
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.folders.select_one(Some(parent.clone()));
                workspace.begin_name(NameKind::Directory, window, cx);
            })
        });
        visual.run_until_parked();
        let parent_row = visual.debug_bounds("directory-row-1").unwrap();
        let new_row = visual.debug_bounds("project-new-entry-row").unwrap();
        let input = visual.debug_bounds("project-name-input").unwrap();
        assert_eq!(new_row.top(), parent_row.bottom());
        assert!(input.left() > parent_row.left());
        assert!(input.bottom() <= new_row.bottom());
        assert_eq!(
            visual.debug_bounds("directory-focus-border-2"),
            Some(new_row)
        );
        assert!(visual.debug_bounds("directory-focus-border-1").is_none());
        let parent_guide = visual.debug_bounds("directory-guide-1-0").unwrap();
        let new_guide = visual.debug_bounds("directory-guide-2-0").unwrap();
        let sibling_guide = visual.debug_bounds("directory-guide-3-0").unwrap();
        assert_eq!(parent_guide.bottom(), new_guide.top());
        assert_eq!(new_guide.bottom(), sibling_guide.top());
        assert_eq!(parent_guide.left(), new_guide.left());
        let new_inner = visual.debug_bounds("directory-guide-2-1").unwrap();
        let sibling_inner = visual.debug_bounds("directory-guide-3-1").unwrap();
        assert_eq!(new_inner.bottom(), sibling_inner.top());
        assert_eq!(new_inner.left(), sibling_inner.left());
        visual.simulate_input("cancelled");
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        assert!(!parent.join("cancelled").exists());
        assert!(visual.debug_bounds("project-new-entry-row").is_none());
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.begin_name(NameKind::File, window, cx);
            })
        });
        visual.simulate_input("created.md");
        assert_eq!(
            visual.debug_bounds("directory-focus-border-2"),
            Some(new_row)
        );
        assert!(visual.debug_bounds("directory-guide-2-1").is_some());
        visual.update(|window, cx| {
            let focus = workspace.read(cx).tabs[0].editor.read(cx).focus_handle();
            window.focus(&focus, cx);
        });
        visual.run_until_parked();
        assert!(parent.join("created.md").exists());
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.folders.editing.is_none());
            assert_eq!(
                workspace.tabs.len(),
                1,
                "blur must not switch to a new document"
            );
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn menu_occludes_underlying_hover_and_keeps_icon_shortcut_columns(cx: &mut TestAppContext) {
        use gpui::{prelude::*, *};
        use std::{cell::Cell, rc::Rc};

        struct Harness {
            workspace: Entity<Workspace>,
            hovered: Rc<Cell<bool>>,
        }
        impl Render for Harness {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                ui::configure(window, cx);
                let hovered = self.hovered.clone();
                div()
                    .size_full()
                    .child(
                        div()
                            .id("under-menu")
                            .size_full()
                            .on_hover(move |value, _, _| hovered.set(*value)),
                    )
                    .children(
                        self.workspace
                            .update(cx, |workspace, cx| workspace.project_menu(cx)),
                    )
            }
        }
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(root.path().join("settings.json"), cx);
        });
        let hovered = Rc::new(Cell::new(false));
        let (harness, visual) = cx.add_window_view(|window, cx| Harness {
            workspace: cx.new(|cx| {
                let mut workspace = Workspace::new(Vec::new(), window, cx);
                workspace
                    .folders
                    .select_one(Some(root.path().join("note.md")));
                workspace.folders.menu = Some(crate::project_panel::ProjectMenu::new(point(
                    px(40.),
                    px(60.),
                )));
                workspace
            }),
            hovered: hovered.clone(),
        });
        visual.simulate_resize(size(px(1000.), px(800.)));
        for (scale, appearance) in [
            (100, settings::Appearance::Light),
            (150, settings::Appearance::Dark),
        ] {
            visual.update(|_, cx| {
                settings::update(cx, |settings| {
                    settings.interface.ui_scale = scale;
                    settings.theme = appearance;
                });
                harness.update(cx, |_, cx| cx.notify());
            });
            let menu = visual.debug_bounds("project-context-menu").unwrap();
            assert_eq!(menu.size.width, px(248. * scale as f32 / 100.));
            for (item, icon, shortcut) in [
                (
                    "project-command-0",
                    "project-command-0-icon",
                    "project-command-0-shortcut",
                ),
                (
                    "project-command-1",
                    "project-command-1-icon",
                    "project-command-1-shortcut",
                ),
                (
                    "project-command-2",
                    "project-command-2-icon",
                    "project-command-2-shortcut",
                ),
                (
                    "project-command-3",
                    "project-command-3-icon",
                    "project-command-3-shortcut",
                ),
                (
                    "project-command-4",
                    "project-command-4-icon",
                    "project-command-4-shortcut",
                ),
            ] {
                let item = visual.debug_bounds(item).unwrap();
                let icon = visual.debug_bounds(icon).unwrap();
                let shortcut = visual.debug_bounds(shortcut).unwrap();
                assert_eq!(item.size.height, px(28. * scale as f32 / 100.));
                assert!(icon.left() < shortcut.left());
                assert!(shortcut.right() <= item.right());
            }
            visual.simulate_mouse_move(point(px(800.), px(500.)), None, Default::default());
            assert!(hovered.get());
            visual.simulate_mouse_move(menu.center(), None, Default::default());
            assert!(!hovered.get(), "menu must block hover behind its hitbox");
        }
        visual.update(|window, _| window.remove_window());
    }
}
