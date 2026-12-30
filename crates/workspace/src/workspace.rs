//! Each tab owns a text, drawing, comparison, or image view.
//! Text views share a document while keeping independent selection and viewport state.
use super::*;
use crate::commands::RecentKind;
use crate::document_history::SavedContent;
use crate::document_view::DocumentRef;
use crate::image_view::ImageView;
use crate::session::DocumentSnapshot;
use gpui::prelude::*;

#[cfg(test)]
#[path = "drawing_tests.rs"]
mod drawing_tests;
#[cfg(test)]
#[path = "entry_tests.rs"]
mod entry_tests;
#[cfg(test)]
#[path = "file_open_tests.rs"]
mod file_open_tests;

pub(super) struct Tab {
    pub id: usize,
    pub document: usize,
    pub pane: panes::PaneId,
    pub pinned: bool,
    pub editor: DocumentView,
    /// Normalized at open/restore/save time, even before a view finishes loading.
    pub requested_path: Option<PathBuf>,
    _subscription: Subscription,
}

impl Tab {
    fn review_source(&self, cx: &App) -> Option<usize> {
        match &self.editor {
            DocumentView::Compare(view) => view.read(cx).review_source(),
            _ => None,
        }
    }

    pub(super) fn path<'a>(&'a self, cx: &'a App) -> Option<&'a std::path::Path> {
        self.editor
            .read(cx)
            .path()
            .or(self.requested_path.as_deref())
    }
}

enum SessionExit {
    Close,
    Restart(PathBuf),
}

pub struct Workspace {
    pub(super) update_indicator: Entity<UpdateIndicator>,
    pub(super) tabs: Vec<Tab>,
    pub(super) panes: panes::Panes,
    pub(super) active: usize,
    pub(super) history: super::navigation::History,
    empty_focus: FocusHandle,
    empty_open_pending: bool,
    pub(super) exporting_pdf: bool,
    next_id: usize,
    next_untitled: usize,
    pub(super) window_drag_pending: bool,
    pub(super) macos: Option<super::macos::Chrome>,
    pub(super) app_menu_trigger_focus: FocusHandle,
    pub(super) app_menu: Option<super::app_menu::AppMenu>,
    pub(super) palette: Option<super::command_palette::Palette>,
    pub(super) recent_commands: Vec<String>,
    pub(super) tab_menu: Option<super::tab_menu::TabMenu>,
    close_prompt_pending: bool,
    ui_scale: f32,
    pub(super) timeline: super::timeline::Timeline,
    pub(super) folders: super::project_panel::Folders,
    pub(super) docks: super::docks::Docks,
    pub(super) project_search: super::project_search_panel::ProjectSearch,
    session_enabled: bool,
    session_exit: Option<SessionExit>,
    session_discard: bool,
    pub(super) session_error: Option<i18n::Message>,
    pub(super) transient_notice: Option<(i18n::Message, Task<()>)>,
    file_views: Vec<super::session::FileView>,
    onboarding_completed: bool,
    show_onboarding: bool,
    onboarding_presentation: onboarding::Presentation,
    onboarding_exit: Option<(std::time::Instant, Bounds<Pixels>)>,
    pub(super) recent_folders: Vec<PathBuf>,
    pub(super) recent_files: Vec<PathBuf>,
    pub(super) closed_files: Vec<PathBuf>,
    pub(super) recent_open_pending: bool,
}

impl Workspace {
    pub fn new(paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        editor::embedded::install(cx);
        editor::init_shortcuts(cx);
        drawing_ui::init_shortcuts(cx);
        settings_ui::init(cx);
        super::commands::init(cx);
        panes::init(cx);
        super::docks::init(cx);
        super::project_panel::init(cx);
        super::navigation::init(cx);
        super::tab_menu::init(cx);
        super::command_palette::init(cx);
        super::file_finder::init(cx);
        super::project_search_panel::init(cx);
        let update_indicator = cx.new(|_| UpdateIndicator::default());
        cx.subscribe(
            &update_indicator,
            |_, _, _: &super::update_indicator::VisibilityChanged, cx| cx.notify(),
        )
        .detach();
        let mut workspace = Self {
            update_indicator,
            tabs: Vec::new(),
            panes: Default::default(),
            active: panes::EMPTY,
            history: Default::default(),
            empty_focus: cx.focus_handle(),
            empty_open_pending: false,
            exporting_pdf: false,
            next_id: 0,
            next_untitled: 1,
            window_drag_pending: false,
            macos: super::macos::Chrome::new(cx),
            // Keep the welcome page's primary actions first in tab order.
            app_menu_trigger_focus: cx.focus_handle().tab_index(1).tab_stop(true),
            app_menu: None,
            palette: None,
            recent_commands: Vec::new(),
            tab_menu: None,
            close_prompt_pending: false,
            ui_scale: ui::scale(cx),
            timeline: super::timeline::Timeline::new(cx),
            folders: Default::default(),
            docks: super::docks::Docks::new(cx),
            project_search: super::project_search_panel::ProjectSearch::new(cx),
            session_enabled: false,
            session_exit: None,
            session_discard: false,
            session_error: None,
            transient_notice: None,
            file_views: Vec::new(),
            onboarding_completed: true,
            show_onboarding: false,
            onboarding_presentation: Default::default(),
            onboarding_exit: None,
            recent_folders: Vec::new(),
            recent_files: Vec::new(),
            closed_files: Vec::new(),
            recent_open_pending: false,
        };
        workspace.folders.focus = Some(cx.focus_handle());
        let project_focus = workspace.folders.focus.as_ref().unwrap();
        cx.on_focus_in(project_focus, window, |_, _, cx| cx.notify())
            .detach();
        cx.on_focus_out(project_focus, window, |_, _, _, cx| cx.notify())
            .detach();
        workspace.folders.scan_options = super::project_panel::ScanOptions::from_settings(cx);
        workspace.start_fs_watch(window, cx);
        window.focus(&workspace.empty_focus, cx);
        for path in paths {
            workspace.open_path(path, window, cx);
        }
        workspace
    }

    /// Explicit document fixture for tests of editing and workspace chrome.
    #[cfg(test)]
    pub(crate) fn with_empty_document(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut workspace = Self::new(Vec::new(), window, cx);
        workspace.add_tab(None, window, cx);
        workspace
    }

    /// Production entry point; tests using `new` never touch user storage.
    pub fn new_persistent(
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::from_session(paths, super::Session::load(), window, cx)
    }

    #[cfg(test)]
    fn with_session(
        paths: Vec<PathBuf>,
        database: Result<PathBuf, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::from_session(paths, super::Session::at(database), window, cx)
    }

    pub fn from_session(
        paths: Vec<PathBuf>,
        session: super::Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut workspace = Self::new(Vec::new(), window, cx);
        let (store, state) = match session.loaded {
            Ok(result) => result,
            Err(error) => {
                workspace.session_error =
                    Some(i18n::Message::new("session.unavailable").arg("error", error));
                for path in paths {
                    workspace.open_path(path, window, cx);
                }
                return workspace;
            }
        };
        workspace.onboarding_completed = state
            .as_ref()
            .is_some_and(|state| state.auxiliary.onboarding_completed.unwrap_or(true));
        if let Some(state) = state {
            workspace.file_views = state.auxiliary.files;
            workspace.tabs.clear();
            window.focus(&workspace.empty_focus, cx);
            for root in state.roots {
                workspace.add_folder(root, cx);
            }
            // Restoring roots must not reorder the persisted MRU list. For older
            // sessions without history, the restored roots seed the list.
            if let Some(history) = state.auxiliary.recent_folders {
                workspace.recent_folders = history;
            }
            workspace.recent_files = state.auxiliary.recent_files;
            for document in state.documents {
                let document = match document {
                    DocumentSnapshot::Drawing(state) => {
                        let path = state.path.clone().map(canonical_path);
                        workspace.add_drawing(
                            if state.contents.is_some() {
                                None
                            } else {
                                path.clone()
                            },
                            window,
                            cx,
                        );
                        let tab = workspace.tabs.last_mut().unwrap();
                        tab.requested_path = path;
                        if let DocumentView::Drawing(editor) = &tab.editor {
                            editor.update(cx, |editor, cx| {
                                if state.contents.is_some() {
                                    editor.restore_recovery(state, cx);
                                } else {
                                    editor.restore_viewport(state.viewport);
                                }
                            });
                        }
                        continue;
                    }
                    DocumentSnapshot::Text(document) => document,
                };
                if document.path.is_none()
                    && let Some(number) = document
                        .name
                        .strip_prefix("Untitled-")
                        .and_then(|s| s.parse::<usize>().ok())
                {
                    workspace.next_untitled = workspace.next_untitled.max(number.saturating_add(1));
                }
                workspace.add_document_tab(
                    document.path.clone().map(canonical_path),
                    Some(document),
                    window,
                    cx,
                );
            }
            for tab in workspace.tabs.iter_mut().take(state.auxiliary.pinned_count) {
                tab.pinned = true;
            }
            if let Some(tab) = workspace.tabs.get(state.active) {
                workspace.activate(tab.id, window, cx);
            }
            if let Some(layout) = state.auxiliary.panes {
                workspace.restore_panes(layout, window, cx);
            }
            workspace.history = Default::default();
            if let Some(docks) = state.auxiliary.docks {
                workspace.docks.restore(docks);
            }
        }
        for path in paths {
            workspace.open_path(path, window, cx);
        }
        if workspace.entry_page().is_some() {
            window.focus(&workspace.empty_focus, cx);
        }
        workspace.session_enabled = true;
        // One sequential worker: an older checkpoint can never overwrite a newer
        // one or race the final close checkpoint. Continuous typing cannot starve it.
        cx.spawn_in(window, async move |entity, cx| {
            let mut saved = None;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(500))
                    .await;
                let state = entity.update_in(cx, |workspace, window, cx| {
                    if workspace
                        .tabs
                        .iter()
                        .any(|tab| tab.editor.read(cx).recovery_pending())
                    {
                        return None;
                    }
                    match workspace.session_snapshot(window, cx) {
                        Ok(mut snapshot) => {
                            snapshot.auxiliary.window =
                                Some(super::session::WindowState::capture(window));
                            if saved.as_ref() == Some(&snapshot) {
                                if workspace.session_error.take().is_some() {
                                    cx.notify();
                                }
                                match workspace.session_exit.take() {
                                    Some(SessionExit::Close) => window.remove_window(),
                                    Some(SessionExit::Restart(path))
                                        if workspace.can_restart(window, cx) =>
                                    {
                                        cx.set_restart_path(path);
                                        cx.restart();
                                    }
                                    _ => {}
                                }
                                return None;
                            }
                            Some(snapshot)
                        }
                        Err(error) => {
                            workspace.session_error = Some(error);
                            workspace.session_exit = None;
                            workspace.session_discard = false;
                            cx.notify();
                            None
                        }
                    }
                });
                let Ok(state) = state else { break };
                let Some(snapshot) = state else { continue };
                let storage = store.clone();
                let copy = snapshot.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { storage.save(&copy) })
                    .await;
                if result.is_ok() {
                    saved = Some(snapshot);
                }
                if entity
                    .update(cx, |workspace, cx| {
                        workspace.session_error = result
                            .err()
                            .map(|e| i18n::Message::new("session.backup_failed").arg("error", e));
                        if workspace.session_error.is_some() {
                            workspace.session_exit = None;
                            workspace.session_discard = false;
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        workspace
    }

    fn session_snapshot(
        &self,
        window: &Window,
        cx: &App,
    ) -> Result<super::session::Snapshot, i18n::Message> {
        let mut documents = Vec::new();
        let mut files = self.file_views.clone();
        let mut active = 0;
        let mut pinned_count = 0;
        let mut indices = std::collections::BTreeMap::new();
        for tab in &self.tabs {
            if let Some(&index) = indices.get(&tab.document) {
                if tab.id == self.active {
                    active = index;
                }
                continue;
            }
            let snapshot = match tab.editor.read(cx) {
                DocumentRef::Drawing(editor) => {
                    let mut snapshot = editor.recovery_snapshot(window)?;
                    if self.session_discard && snapshot.dirty {
                        if snapshot.path.is_none() {
                            continue;
                        }
                        snapshot.contents = None;
                        snapshot.baseline = None;
                        snapshot.dirty = false;
                    }
                    DocumentSnapshot::Drawing(snapshot)
                }
                DocumentRef::Compare(_) | DocumentRef::Snapshot(_) => continue,
                DocumentRef::Image(view) => {
                    DocumentSnapshot::file_reference(view.path(), Default::default())
                }
                DocumentRef::Text(editor) => {
                    if let Some(view) = super::session::FileView::capture(editor) {
                        super::session::FileView::remember(&mut files, view);
                    }
                    if self.session_discard && editor.is_dirty() {
                        let Some(path) = editor.path() else { continue };
                        DocumentSnapshot::file_reference(path, editor.outline_folds())
                    } else {
                        let mut document = editor.recovery_snapshot()?;
                        // Reopen failed requests from disk, not an empty placeholder.
                        if document.path.is_none()
                            && tab.requested_path.is_some()
                            && !document.dirty
                        {
                            document.path = tab.requested_path.clone();
                            document.contents = None;
                        }
                        DocumentSnapshot::Text(document)
                    }
                }
            };
            if tab.id == self.active {
                active = documents.len();
            }
            // Discarding an untitled edit above can omit a pinned document.
            pinned_count += usize::from(tab.pinned);
            indices.insert(tab.document, documents.len());
            documents.push(snapshot);
        }
        Ok(super::session::Snapshot {
            roots: self.folders.roots.clone(),
            active,
            documents,
            auxiliary: super::session::Auxiliary {
                panes: self.pane_snapshot(&indices, cx),
                pinned_count,
                window: None,
                files,
                docks: Some(self.docks.snapshot()),
                onboarding_completed: Some(self.onboarding_completed),
                recent_folders: Some(self.recent_folders.clone()),
                recent_files: self.recent_files.clone(),
            },
        })
    }

    pub(super) fn entry_page(&self) -> Option<onboarding::Page> {
        onboarding::Page::for_workspace(
            self.onboarding_completed && !self.show_onboarding,
            !self.tabs.is_empty(),
            !self.folders.roots.is_empty(),
        )
    }

    /// Entry pages and a folder-only workspace use a stable focus handle rather
    /// than retaining focus on a button or panel that has just disappeared.
    pub(super) fn focus_workspace(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.entry_page().is_none()
            && let Some(tab) = self.tabs.iter().find(|tab| tab.id == self.active)
        {
            window.focus(&tab.editor.read(cx).focus_handle(), cx);
        } else {
            window.focus(&self.empty_focus, cx);
        }
    }

    pub(super) fn restore_workspace_focus(
        &self,
        previous: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Blur can remove the previous target, such as a toolbar or an inline editor.
        if let Some(focus) = previous.filter(|focus| self.empty_focus.contains(focus, window)) {
            window.focus(&focus, cx);
        } else {
            self.focus_workspace(window, cx);
        }
    }

    pub(super) fn entry_intent(
        &mut self,
        intent: onboarding::Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.onboarding_exit.is_some() {
            return;
        }
        match intent {
            onboarding::Intent::Finish => {
                // Only the client title bar has an icon to animate towards.
                if self.macos.is_none()
                    && let Some(bounds) = self.onboarding_presentation.icon_bounds.get()
                {
                    self.onboarding_exit = Some((std::time::Instant::now(), bounds));
                    self.onboarding_presentation.exiting = true;
                    window.focus(&self.empty_focus, cx);
                    cx.spawn_in(window, async move |workspace, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(450))
                            .await;
                        workspace
                            .update_in(cx, |workspace, window, cx| {
                                workspace.onboarding_exit = None;
                                workspace.onboarding_presentation.exiting = false;
                                workspace.onboarding_completed = true;
                                workspace.show_onboarding = false;
                                workspace.focus_workspace(window, cx);
                                cx.notify();
                            })
                            .ok();
                    })
                    .detach();
                } else {
                    self.onboarding_completed = true;
                    self.show_onboarding = false;
                    self.focus_workspace(window, cx);
                }
            }
            onboarding::Intent::ReturnToOnboarding => {
                self.show_onboarding = true;
                self.focus_workspace(window, cx);
            }
            onboarding::Intent::OpenRecent(path) => {
                self.open_recent(RecentKind::Folder, path, window, cx)
            }
            onboarding::Intent::NewFile => self.add_tab(None, window, cx),
            onboarding::Intent::OpenFile => self.open_file_dialog(window, cx),
            onboarding::Intent::OpenFolder => {
                self.open_folder(&super::project_panel::OpenFolder, window, cx);
            }
            onboarding::Intent::OpenSettings => {
                self.open_settings(&settings_ui::OpenSettings, window, cx);
            }
            onboarding::Intent::Language(language) => {
                settings::update(cx, |settings| settings.language = language);
            }
            onboarding::Intent::ThemeFamily(name) => {
                settings::update(cx, |settings| settings.theme_family = name.into());
            }
            onboarding::Intent::Appearance(appearance) => {
                settings::update(cx, |settings| settings.theme = appearance);
            }
            onboarding::Intent::CardLayout(enabled) => {
                settings::update(cx, |settings| settings.interface.card_layout = enabled);
            }
            onboarding::Intent::VimMode(enabled) => {
                settings::update(cx, |settings| settings.vim_mode = enabled);
            }
            onboarding::Intent::CursorAnimation(enabled) => {
                settings::update(cx, |settings| settings.cursor_animation = enabled);
            }
        }
        cx.notify();
    }

    pub(super) fn remember_folder(&mut self, path: PathBuf) {
        remember_path(&mut self.recent_folders, path);
    }

    fn file_loaded(&mut self, id: usize) {
        if let Some(path) = self
            .tabs
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.requested_path.as_ref())
        {
            self.closed_files.retain(|closed| closed != path);
        }
    }

    fn document_saved(
        &mut self,
        id: usize,
        path: PathBuf,
        saved: SavedContent,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let path = if tab.requested_path.as_ref() == Some(&path) {
            path
        } else {
            canonical_path(path)
        };
        if tab.requested_path.as_ref() != Some(&path) {
            let document = tab.document;
            for view in self.tabs.iter_mut().filter(|t| t.document == document) {
                view.requested_path = Some(path.clone());
            }
            if self
                .tabs
                .iter()
                .any(|t| t.id == self.active && t.document == document)
            {
                self.folders.select_one(Some(path.clone()));
                self.reveal_selected(cx);
            }
            self.file_loaded(id);
            remember_path(&mut self.recent_files, path.clone());
        }
        self.record_save(path, saved, cx);
    }

    pub(super) fn open_recent(
        &mut self,
        kind: RecentKind,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_checked_path(kind, path, None, window, cx);
    }

    pub(super) fn open_checked_path(
        &mut self,
        kind: RecentKind,
        path: PathBuf,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.recent_open_pending {
            return;
        }
        self.recent_open_pending = true;
        let check_path = path.clone();
        let check = cx.background_executor().spawn(async move {
            let path = check_path
                .canonicalize()
                .map_err(|e| i18n::Message::from(e.to_string()))?;
            let metadata = path
                .metadata()
                .map_err(|e| i18n::Message::from(e.to_string()))?;
            match kind {
                RecentKind::File if !metadata.is_file() => {
                    Err(i18n::Message::new("files.not_file"))
                }
                RecentKind::Folder if !metadata.is_dir() => {
                    Err(i18n::Message::new("files.not_directory"))
                }
                _ => Ok(path),
            }
        });
        cx.spawn_in(window, async move |workspace, cx| {
            let result = check.await;
            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.recent_open_pending = false;
                    match result {
                        Ok(path) => {
                            match kind {
                                RecentKind::Folder => workspace.add_resolved_folder(path, cx),
                                RecentKind::File => {
                                    workspace.open_file_at_line(path, line, window, cx)
                                }
                            }
                            workspace.focus_workspace(window, cx);
                        }
                        Err(error) => workspace.show_project_error(
                            i18n::Message::new("files.recent_failed")
                                .arg("path", i18n::display_path(path))
                                .arg("error", error),
                            cx,
                        ),
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    pub(super) fn open_file_at_line(
        &mut self,
        path: PathBuf,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.active;
        self.open_file_tab(path, true, window, cx);
        if let Some(line) = line
            && let Some(editor) = self.active_menu_document().and_then(DocumentView::text)
        {
            editor.update(cx, |editor, cx| {
                editor.reveal_search_result(line, 0..0, previous == self.active, cx)
            });
        }
    }

    fn workspace_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
            && event.keystroke.modifiers.alt
            && event.keystroke.key == "n"
        {
            self.add_drawing(None, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.entry_page().is_some() && event.keystroke.key == "tab" {
            if event.keystroke.modifiers.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.entry_page() == Some(onboarding::Page::FirstRun) {
            if event.keystroke.key == "enter" {
                self.entry_intent(onboarding::Intent::Finish, window, cx);
                cx.stop_propagation();
            }
            return;
        }
        // Read-only views delegate workspace shortcuts to the host.
        let readonly_focused = self.active_menu_document().is_some_and(|document| {
            matches!(
                document,
                DocumentView::Image(_) | DocumentView::Compare(_) | DocumentView::Snapshot(_)
            ) && document.read(cx).focus_handle().is_focused(window)
        });
        if (self.active != panes::EMPTY && !readonly_focused)
            || !(event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
            || event.keystroke.modifiers.alt
            || (event.keystroke.modifiers.shift && event.keystroke.key != "tab")
        {
            return;
        }
        match event.keystroke.key.as_str() {
            key if self.entry_page() == Some(onboarding::Page::Welcome)
                && key.parse::<usize>().is_ok_and(|number| {
                    (1..=onboarding::RECENT_FOLDER_LIMIT).contains(&number)
                }) =>
            {
                let index = key.parse::<usize>().unwrap() - 1;
                if let Some(path) = self.recent_folders.get(index).cloned() {
                    self.open_recent(RecentKind::Folder, path, window, cx);
                    cx.stop_propagation();
                }
            }
            "n" => {
                self.add_tab(None, window, cx);
                cx.stop_propagation();
            }
            "o" => {
                cx.stop_propagation();
                self.open_file_dialog(window, cx);
            }
            "w" if self.active == panes::EMPTY && self.panes.entries.len() > 1 => {
                self.panes.remove(self.panes.active);
                self.focus_pane(self.panes.active, window, cx);
                cx.stop_propagation();
            }
            "w" if readonly_focused => {
                self.close_tab(self.active, window, cx);
                cx.stop_propagation();
            }
            "tab" if readonly_focused => {
                self.cycle_tab(
                    if event.keystroke.modifiers.shift {
                        -1
                    } else {
                        1
                    },
                    window,
                    cx,
                );
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    pub(super) fn open_file_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.empty_open_pending {
            return;
        }
        self.empty_open_pending = true;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(i18n::t!("welcome.open_file").into()),
        });
        cx.spawn_in(window, async move |workspace, cx| {
            let result = dialog.await;
            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.empty_open_pending = false;
                    match result {
                        Ok(Ok(Some(paths))) => {
                            for path in paths {
                                workspace.open_path(path, window, cx);
                            }
                        }
                        Ok(Ok(None)) => {}
                        error => {
                            drop(window.prompt(
                                PromptLevel::Warning,
                                i18n::t!("files.open_failed"),
                                Some(&format!("{error:?}")),
                                &[i18n::t!("common.ok")],
                                cx,
                            ));
                        }
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    pub(super) fn open_settings(
        &mut self,
        _: &settings_ui::OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for tab in &self.tabs {
            tab.editor.dismiss_popups(window, cx);
        }
        settings_ui::open(window, cx);
    }

    pub(super) fn add_tab(
        &mut self,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_document_tab(path, None, window, cx);
    }

    fn add_document_tab(
        &mut self,
        path: Option<PathBuf>,
        recovery: Option<editor::RecoverySnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = path
            .as_deref()
            .map_or(DocumentKind::Markdown, DocumentKind::for_path);
        let markdown = kind == DocumentKind::Markdown;
        // Older sessions may contain text drafts for paths now opened by
        // a different view (e.g. an SVG). Do not discard those edits.
        if recovery
            .as_ref()
            .is_none_or(|state| !state.dirty && state.contents.is_none())
        {
            match kind {
                DocumentKind::Drawing => return self.add_drawing(path, window, cx),
                DocumentKind::Image => return self.add_image(path.unwrap(), window, cx),
                _ => {}
            }
        }
        let new_untitled = path.is_none() && recovery.is_none();
        let editor = cx.new(|cx| {
            let open_path = if recovery.is_none() {
                path.clone()
            } else {
                None
            };
            let mut editor = if markdown {
                Editor::new(open_path, cx)
            } else {
                Editor::plain_text(open_path, cx)
            };
            editor.manage_chrome();
            if let Some(recovery) = recovery {
                editor.restore_recovery(recovery, cx);
            } else if new_untitled {
                editor.set_untitled_name(format!("Untitled-{}", self.next_untitled));
            } else if let Some(view) = path
                .as_ref()
                .and_then(|path| self.file_views.iter().find(|view| &view.path == path))
            {
                editor.restore_view(view.cursor, view.anchor, view.source_mode, cx);
                if let Some(scroll) = view.scroll {
                    editor.restore_scroll(scroll, cx);
                }
            }
            editor
        });
        if new_untitled {
            self.next_untitled += 1;
        }
        self.register_text(editor, path, window, cx);
    }

    pub(super) fn duplicate_text(
        &mut self,
        id: usize,
        target: panes::PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else {
            return;
        };
        let Some(source) = tab.editor.text() else {
            return;
        };
        let document = tab.document;
        let path = tab.requested_path.clone();
        let editor = source.update(cx, |e, cx| e.split_view(cx));
        self.panes.active = target;
        self.register_text(editor, path, window, cx);
        self.tabs.last_mut().unwrap().document = document;
    }

    fn register_text(
        &mut self,
        editor: Entity<Editor>,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = cx.weak_entity();
        if editor.read(cx).is_markdown() {
            editor.update(cx, |e, _| {
                e.set_drawing_draft_source(move |path, cx| {
                    workspace
                        .upgrade()?
                        .read(cx)
                        .tabs
                        .iter()
                        .find_map(|t| t.editor.drawing()?.read(cx).draft_for_embed(path))
                })
            });
        }
        let events = |id, window: &Window, cx: &mut Context<Self>| {
            cx.subscribe_in(
                &editor,
                window,
                move |workspace, editor, event, window, cx| match event {
                    EditorEvent::Images(action) => {
                        editor.update(cx, |editor, cx| {
                            editor.run_image_action(*action, window, cx)
                        });
                    }
                    EditorEvent::ImageTransferNotice(message) => {
                        workspace.show_transient_notice(message.clone(), cx);
                    }
                    EditorEvent::ImageTransferFailed(error) => {
                        workspace.show_project_error(error.clone(), cx);
                    }
                    EditorEvent::OpenFiles(paths) => {
                        for path in paths {
                            workspace.open_path(path.clone(), window, cx);
                        }
                    }
                    EditorEvent::OpenMarkdownLink { path, heading } => {
                        workspace.follow_markdown_link(path.clone(), heading.clone(), window, cx)
                    }
                    EditorEvent::Navigation(point) => workspace.record_jump(id, point.clone()),
                    EditorEvent::FileLoaded => workspace.file_loaded(id),
                    EditorEvent::ExternalChange => {
                        let name = editor.read(cx).display_name();
                        let prompt = window.prompt(
                            PromptLevel::Warning,
                            &i18n::t!("files.external_title", name = name),
                            Some(i18n::t!("files.external_detail")),
                            &[i18n::t!("files.keep_local"), i18n::t!("files.load_disk")],
                            cx,
                        );
                        let editor = editor.downgrade();
                        cx.spawn(async move |_, cx| {
                            let reload = matches!(prompt.await, Ok(1));
                            editor
                                .update(cx, |editor, cx| editor.resolve_external_change(reload, cx))
                                .ok();
                        })
                        .detach();
                    }
                    EditorEvent::NewFile => workspace.add_tab(None, window, cx),
                    EditorEvent::SubmitReview(session) => {
                        workspace.submit_review(editor.clone(), *session, cx)
                    }
                    EditorEvent::FinishReviewRound { session, round } => {
                        workspace.finish_review_round(editor, *session, *round, cx)
                    }
                    EditorEvent::ReviewCompleted(session, snapshot) => {
                        if let Some(path) = editor.read(cx).path().map(ToOwned::to_owned) {
                            let (session, snapshot) = (*session, snapshot.clone());
                            workspace.write_history(
                                move |store| {
                                    store.close_review(&path, session, &snapshot.rope.to_string())
                                },
                                cx,
                            );
                        }
                    }
                    EditorEvent::ReviewHistoryChanged => {
                        if let Some(path) = editor.read(cx).path().map(ToOwned::to_owned) {
                            workspace.write_history(move |store| store.sync_reviews(&path), cx);
                        }
                    }
                    EditorEvent::ReviewDiff { session, change } => {
                        workspace.show_review_diff(id, *session, *change, window, cx);
                    }
                    EditorEvent::CommentPosted(input) => {
                        // An asynchronous post must not steal focus from another pane.
                        if workspace.active == id && input.is_focused(window) {
                            workspace.focus_workspace(window, cx);
                        }
                    }
                    EditorEvent::ShowComments { focus_draft } => {
                        if workspace.active == id {
                            workspace.exit_immersive(cx);
                            workspace.docks.show(docks::Panel::Comments, false);
                            if *focus_draft {
                                editor.update(cx, |e, cx| e.focus_comment_input(window, cx));
                            }
                            cx.notify();
                        }
                    }
                    EditorEvent::CloseFile => workspace.close_tab(id, window, cx),
                    EditorEvent::CycleTab(direction) => {
                        workspace.cycle_tab(*direction, window, cx);
                    }
                    EditorEvent::Saved(snapshot) => {
                        if let Some(path) = editor.read(cx).path() {
                            workspace.document_saved(
                                id,
                                path.to_owned(),
                                SavedContent::Text(snapshot.clone()),
                                cx,
                            );
                        }
                        // An untitled text tab can now enter the open-file scope.
                        if workspace.folders.roots.is_empty() {
                            workspace.refresh_project_search(false, cx);
                        }
                    }
                },
            )
        };
        let updates_search_scope = self.folders.roots.is_empty() && path.is_some();
        self.register_tab(&editor, DocumentView::Text, path, window, cx, events);
        if updates_search_scope {
            self.refresh_project_search(false, cx);
        }
    }

    pub(super) fn invalidate_drawing_previews(&self, cx: &mut App) {
        for tab in &self.tabs {
            if let Some(editor) = tab.editor.text()
                && editor.read(cx).is_markdown()
            {
                editor.update(cx, |editor, cx| editor.invalidate_drawing(None, cx));
            }
        }
    }

    pub(super) fn add_drawing(
        &mut self,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.new(|cx| drawing_ui::DrawingEditor::new(path.clone(), window, cx));
        let events = |id, window: &Window, cx: &mut Context<Self>| {
            cx.subscribe_in(
                &editor,
                window,
                move |workspace, drawing_entity, event, window, cx| match event {
                    drawing_ui::DrawingEvent::Close => workspace.close_tab(id, window, cx),
                    drawing_ui::DrawingEvent::FileLoaded => workspace.file_loaded(id),
                    drawing_ui::DrawingEvent::Saved { path, bytes } => {
                        workspace.document_saved(
                            id,
                            path.clone(),
                            SavedContent::Bytes(bytes.clone()),
                            cx,
                        );
                        workspace.invalidate_drawing_previews(cx);
                    }
                    drawing_ui::DrawingEvent::ExternalChange => {
                        if !drawing_entity.update(cx, |editor, _| editor.begin_external_prompt()) {
                            return;
                        }
                        let name = drawing_entity.read(cx).display_name();
                        let prompt = window.prompt(
                            PromptLevel::Warning,
                            &i18n::t!("files.external_title", name = name),
                            Some(i18n::t!("files.external_detail")),
                            &[i18n::t!("files.keep_local"), i18n::t!("files.load_disk")],
                            cx,
                        );
                        let entity = drawing_entity.downgrade();
                        cx.spawn(async move |_, cx| {
                            let reload = matches!(prompt.await, Ok(1));
                            entity
                                .update(cx, |editor, cx| editor.resolve_external_change(reload, cx))
                                .ok();
                        })
                        .detach();
                    }
                    drawing_ui::DrawingEvent::New => workspace.add_drawing(None, window, cx),
                    drawing_ui::DrawingEvent::Open => workspace.open_file_dialog(window, cx),
                    drawing_ui::DrawingEvent::ShowProperties => {
                        if workspace.active == id {
                            workspace.docks.show(docks::Panel::DrawingTools, true);
                            cx.notify();
                        }
                    }
                    drawing_ui::DrawingEvent::Cycle(direction) => {
                        workspace.cycle_tab(*direction, window, cx);
                    }
                },
            )
        };
        self.register_tab(&editor, DocumentView::Drawing, path, window, cx, events);
    }

    fn add_image(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| ImageView::new(path.clone(), cx));
        self.register_tab(
            &view,
            DocumentView::Image,
            Some(path),
            window,
            cx,
            |id, _, cx| cx.subscribe(&view, move |workspace, _, _, _| workspace.file_loaded(id)),
        );
    }

    pub(super) fn register_tab<T: 'static>(
        &mut self,
        view: &Entity<T>,
        document: impl FnOnce(Entity<T>) -> DocumentView,
        requested_path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
        events: impl FnOnce(usize, &Window, &mut Context<Self>) -> Subscription,
    ) {
        let id = self.next_id;
        self.next_id += 1;
        let refresh = cx.observe(view, |_, _, cx| cx.notify());
        let subscription = Subscription::join(refresh, events(id, window, cx));
        self.tabs.push(Tab {
            id,
            document: id,
            pane: self.panes.active,
            pinned: false,
            editor: document(view.clone()),
            requested_path,
            _subscription: subscription,
        });
        self.history.reopen(self.tabs.last().unwrap(), cx);
        self.activate(id, window, cx);
    }

    fn open_dropped_files(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for path in paths.paths() {
            let path = canonical_path(path.clone());
            if matches!(
                DocumentKind::for_path(&path),
                DocumentKind::Markdown | DocumentKind::Drawing
            ) && path.is_file()
            {
                if self.entry_page() == Some(onboarding::Page::FirstRun) {
                    self.entry_intent(onboarding::Intent::Finish, window, cx);
                }
                self.open_file_tab(path, true, window, cx);
            }
        }
    }

    /// Handle a subsequent launch without reloading the session or replacing dirty tabs.
    pub fn reopen(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.session_exit, Some(SessionExit::Close)) {
            self.session_exit = None;
            self.session_discard = false;
        }
        if !paths.is_empty() && self.entry_page() == Some(onboarding::Page::FirstRun) {
            self.entry_intent(onboarding::Intent::Finish, window, cx);
        }
        for path in paths {
            self.open_path(path, window, cx);
        }
        cx.activate(true);
        window.activate_window();
    }

    pub(super) fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let path = canonical_path(path);
        let metadata = path.metadata().ok();
        if metadata.as_ref().is_some_and(std::fs::Metadata::is_dir) {
            self.add_resolved_folder(path, cx);
        } else {
            self.open_file_tab(path, metadata.is_some_and(|m| m.is_file()), window, cx);
        }
    }

    /// `path` and the requested paths in the tab list are already canonical;
    /// tab lookup must not query the filesystem (particularly for network drives).
    pub(super) fn open_file_tab(
        &mut self,
        path: PathBuf,
        regular_file: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if regular_file {
            remember_path(&mut self.recent_files, path.clone());
        }
        if let Some(tab) = self
            .tabs
            .iter()
            .filter(|tab| tab.requested_path.as_ref() == Some(&path))
            .min_by_key(|t| t.pane != self.panes.active)
        {
            if tab.pane != self.panes.active && tab.editor.text().is_some() {
                if let Some(editor) = tab.editor.text() {
                    editor.update(cx, |e, cx| e.retry_open(&path, cx));
                }
                self.duplicate_text(tab.id, self.panes.active, window, cx);
                return;
            }
            match &tab.editor {
                DocumentView::Text(e) => e.update(cx, |e, cx| e.retry_open(&path, cx)),
                DocumentView::Drawing(e) => e.update(cx, drawing_ui::DrawingEditor::retry_open),
                DocumentView::Compare(_) | DocumentView::Snapshot(_) => {
                    unreachable!("history tabs have no file path")
                }
                DocumentView::Image(e) => e.update(cx, ImageView::retry_open),
            }
            self.activate(tab.id, window, cx);
        } else {
            self.add_tab(Some(path), window, cx);
        }
    }

    pub(super) fn active_drawing(&self) -> Option<&Entity<drawing_ui::DrawingEditor>> {
        self.tabs
            .iter()
            .find(|tab| tab.id == self.active)
            .and_then(|tab| tab.editor.drawing())
    }

    pub(super) fn deactivate_current(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(old) = self.tabs.iter().find(|t| t.id == self.active) {
            if let Some(e) = old.editor.text() {
                e.update(cx, |e, cx| e.leave_view(cx));
            }
            old.editor.dismiss_popups(window, cx);
        }
    }

    pub(super) fn activate(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        if self.active != id {
            self.deactivate_current(window, cx);
        }
        self.record_tab_switch(id, cx);
        self.panes.active = self.tabs[index].pane;
        self.panes
            .entries
            .get_mut(&self.panes.active)
            .unwrap()
            .selected = Some(id);
        self.docks.dismiss();
        self.active = id;
        self.folders
            .select_one(self.tabs[index].path(cx).map(ToOwned::to_owned));
        self.reveal_selected(cx);
        self.scroll_to_tab(index);
        window.focus(&self.tabs[index].editor.read(cx).focus_handle(), cx);
        cx.notify();
    }

    pub(super) fn is_tab_pinned(&self, id: usize) -> bool {
        self.tabs.iter().any(|tab| tab.id == id && tab.pinned)
    }

    /// Move to a final vector index and join the destination group, preserving the editor and focus.
    pub(super) fn reposition_tab(
        &mut self,
        from: usize,
        to: usize,
        pinned: bool,
        cx: &mut Context<Self>,
    ) {
        let was_pinned = self.tabs[from].pinned;
        if from == to && was_pinned == pinned {
            return;
        }
        self.tabs[from].pinned = pinned;
        if from != to {
            let tab = self.tabs.remove(from);
            self.tabs.insert(to, tab);
        }
        self.scroll_to_tab(to);
        cx.notify();
    }

    pub(super) fn documents(&self) -> impl Iterator<Item = &Tab> {
        let mut seen = std::collections::HashSet::new();
        self.tabs.iter().filter(move |t| seen.insert(t.document))
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.tabs.iter().any(|t| t.editor.read(cx).is_dirty())
    }

    pub(super) fn cycle_tab(
        &mut self,
        direction: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let indices = self.pane_indices(self.panes.active);
        if let Some(index) = indices.iter().position(|i| self.tabs[*i].id == self.active) {
            let next = (index as isize + direction).rem_euclid(indices.len() as isize) as usize;
            self.activate(self.tabs[indices[next]].id, window, cx);
        }
    }

    /// Never bypass the final recovery checkpoint, even if the user was typing
    /// while the platform installer ran. Unposted comments are not in the snapshot.
    pub fn restart_after_update(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_restart(window, cx) {
            self.session_exit = Some(SessionExit::Restart(path));
        }
    }

    fn can_restart(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if !self.session_enabled
            || window.has_active_prompt()
            || self.exporting_pdf
            || self
                .tabs
                .iter()
                .any(|tab| tab.editor.has_comment_draft(cx) || tab.editor.close_pending(cx))
        {
            self.show_project_error(i18n::Message::new("update.restart_manually"), cx);
            return false;
        }
        true
    }

    pub fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_enabled
            && (self.session_snapshot(window, cx).is_ok()
                || self
                    .tabs
                    .iter()
                    .any(|tab| tab.editor.read(cx).recovery_pending()))
        {
            if self.tabs.iter().any(|tab| tab.editor.has_comment_draft(cx)) {
                // The normal session checkpoint preserves dirty Markdown, not
                // unposted discussion. Discarding a draft must not discard
                // other tabs' recoverable document edits.
                if self.close_prompt_pending {
                    return;
                }
                self.close_prompt_pending = true;
                let answer = window.prompt(
                    PromptLevel::Warning,
                    i18n::t!("comments.discard_drafts"),
                    None,
                    &[i18n::t!("common.cancel"), i18n::t!("files.discard")],
                    cx,
                );
                cx.spawn(async move |workspace, cx| {
                    let discard = answer.await == Ok(1);
                    workspace
                        .update(cx, |w, cx| {
                            w.close_prompt_pending = false;
                            w.session_exit = discard.then_some(SessionExit::Close);
                            cx.notify();
                        })
                        .ok();
                })
                .detach();
            } else {
                self.session_exit = Some(SessionExit::Close);
            }
            cx.notify();
            return;
        }
        self.confirm_close(None, window, cx);
    }

    pub(super) fn close_tab(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_tab_pinned(id) {
            let pane = self.tabs.iter().find(|t| t.id == id).unwrap().pane;
            if let Some(tab) = self.tabs.iter().find(|t| t.pane == pane && !t.pinned) {
                self.activate(tab.id, window, cx);
            }
            return;
        }
        self.confirm_close(Some(vec![id]), window, cx);
    }

    pub(super) fn confirm_close(
        &mut self,
        tabs: Option<Vec<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.close_prompt_pending {
            return;
        }
        let closing = tabs.as_ref().map(|ids| {
            ids.iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
        });
        let will_close = |t: &Tab| closing.as_ref().is_none_or(|ids| ids.contains(&t.id));
        let remaining = self
            .tabs
            .iter()
            .filter(|t| !will_close(t))
            .map(|t| t.document)
            .collect::<std::collections::HashSet<_>>();
        let mut dirty_documents = std::collections::HashSet::new();
        for tab in self.tabs.iter().filter(|t| will_close(t)) {
            if tab.editor.close_pending(cx) {
                self.show_project_error(i18n::Message::new("files.busy"), cx);
                return;
            }
            if tab.editor.has_comment_draft(cx)
                || (!remaining.contains(&tab.document) && tab.editor.read(cx).is_dirty())
            {
                dirty_documents.insert(tab.document);
            }
        }
        let dirty = dirty_documents.len();
        if dirty == 0 {
            if let Some(ids) = tabs {
                for id in ids {
                    self.remove_tab(id, window, cx);
                }
            } else {
                window.remove_window();
            }
            return;
        }
        self.close_prompt_pending = true;
        let answer = window.prompt(
            PromptLevel::Warning,
            &i18n::t!("files.unsaved", count = dirty),
            Some(i18n::t!("files.unsaved_detail")),
            &[i18n::t!("common.cancel"), i18n::t!("files.discard")],
            cx,
        );
        cx.spawn_in(window, async move |workspace, cx| {
            let discard = answer.await == Ok(1);
            cx.update(|window, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.close_prompt_pending = false;
                        if discard {
                            if let Some(ids) = tabs {
                                for id in ids {
                                    workspace.remove_tab(id, window, cx);
                                }
                            } else {
                                if workspace.session_enabled {
                                    workspace.session_discard = true;
                                    workspace.session_exit = Some(SessionExit::Close);
                                } else {
                                    window.remove_window();
                                }
                            }
                        }
                        cx.notify();
                    })
                    .ok();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn remove_tab(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        if let Some(view) = self.tabs[index]
            .editor
            .text()
            .and_then(|editor| super::session::FileView::capture(editor.read(cx)))
        {
            super::session::FileView::remember(&mut self.file_views, view);
        }
        if self.active == id
            && let Some(editor) = self.tabs[index].editor.text()
        {
            editor.update(cx, |e, cx| e.leave_view(cx));
        }
        let tab = self.tabs.remove(index);
        self.history.close(id, tab.editor.read(cx).path());
        self.tab_departed(tab.pane, id, index, false);
        if !self.tabs.iter().any(|t| t.document == tab.document)
            && tab.editor.read(cx).path().is_some()
            && let Some(path) = &tab.requested_path
        {
            remember_path(&mut self.closed_files, path.clone());
        }
        if self.folders.roots.is_empty() && tab.editor.text().is_some() && tab.path(cx).is_some() {
            self.refresh_project_search(false, cx);
        }
        if self.tabs.is_empty() {
            // Closing a document is not a request to close its window.
            self.folders.select_one(None);
            self.active = panes::EMPTY;
            self.panes = Default::default();
            window.focus(&self.empty_focus, cx);
        } else if self.active == id {
            let next = tab
                .review_source(cx)
                .filter(|source| self.tabs.iter().any(|t| t.id == *source))
                .or(self.panes.entries[&self.panes.active].selected);
            if let Some(next) = next {
                self.activate(next, window, cx);
            } else {
                self.focus_pane(self.panes.active, window, cx);
            }
        }
        cx.notify();
    }
}

fn remember_path(history: &mut Vec<PathBuf>, path: PathBuf) {
    history.retain(|old| old != &path);
    history.insert(0, path);
    history.truncate(20);
}

pub(super) fn canonical_path(path: PathBuf) -> PathBuf {
    path.canonicalize()
        .unwrap_or_else(|_| std::path::absolute(&path).unwrap_or(path))
}

/// A short centered pop followed by an accelerating flight into the title bar.
/// Both phases meet at the same center and size, without a visual jump.
fn onboarding_icon_bounds(
    source: Bounds<Pixels>,
    target: Bounds<Pixels>,
    progress: f32,
) -> Bounds<Pixels> {
    const POP_END: f32 = 0.27;
    let peak = source.size.width * 2.;
    let (center, side) = if progress < POP_END {
        let t = (progress / POP_END).clamp(0., 1.);
        // easeOutExpo: enlarge quickly, then settle without overshooting.
        let expansion = if t == 1. {
            1.
        } else {
            1. - 2_f32.powf(-10. * t)
        };
        (
            source.center(),
            source.size.width + (peak - source.size.width) * expansion,
        )
    } else {
        let t = ((progress - POP_END) / (1. - POP_END)).clamp(0., 1.);
        // easeInExpo: hold near the enlarged position, then rapidly fly in.
        // Preserve the exact starting position at the phase boundary.
        let travel = if t == 0. {
            0.
        } else {
            2_f32.powf(10. * t - 10.)
        };
        (
            source.center() + (target.center() - source.center()) * travel,
            peak + (target.size.width - peak) * travel,
        )
    };
    Bounds::new(center - point(side / 2., side / 2.), size(side, side))
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::configure(window, cx);
        if self.ui_scale != ui::scale(cx) {
            self.ui_scale = ui::scale(cx);
            let index = self
                .tabs
                .iter()
                .position(|tab| tab.id == self.active)
                .unwrap_or(0);
            self.scroll_to_tab(index);
            self.window_drag_pending = false;
            self.docks.cancel_drag();
            self.panes.cancel_drag();
        }
        let theme = theme::theme(cx);
        let exit_progress = self
            .onboarding_exit
            .map(|(start, _)| (start.elapsed().as_secs_f32() / 0.45).min(1.));
        if exit_progress.is_some() {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let document = self.active_menu_document().cloned();
        let editor = document.as_ref().and_then(DocumentView::text);
        let media_overlay = document
            .as_ref()
            .and_then(|document| document.media_overlay(cx));
        self.docks.sync(self.menu_panels(cx), cx);
        self.sync_project_search(window, cx);
        if self.macos.is_some() {
            self.sync_macos(window, cx);
        }
        let palette_open = self.palette.is_some();
        let content = div()
            .size_full()
            .relative()
            // A modal input should not trigger workspace chords or entry-page shortcuts.
            .key_context(
                self.palette
                    .as_ref()
                    .map_or("Workspace", |palette| palette.context()),
            )
            .track_focus(&self.empty_focus)
            .on_drop(cx.listener(Self::open_dropped_files))
            .on_action(
                cx.listener(|workspace, action: &editor::OpenDroppedFiles, window, cx| {
                    workspace.open_dropped_files(&action.0, window, cx);
                }),
            )
            .on_action(cx.listener(Self::toggle_command_palette))
            .on_action(cx.listener(Self::show_file_finder))
            .on_action(cx.listener(Self::close_tabs_action))
            .on_action(cx.listener(Self::toggle_pin_action))
            .when(!palette_open, |content| {
                content
                    .on_key_down(cx.listener(Self::workspace_key_down))
                    .on_action(cx.listener(Self::pane_action))
                    .on_action(cx.listener(Self::navigate))
                    .on_mouse_down(
                        MouseButton::Navigate(NavigationDirection::Back),
                        cx.listener(|workspace, _, window, cx| {
                            workspace.navigate(&super::navigation::Navigate::Back, window, cx)
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Navigate(NavigationDirection::Forward),
                        cx.listener(|workspace, _, window, cx| {
                            workspace.navigate(&super::navigation::Navigate::Forward, window, cx)
                        }),
                    )
                    .on_action(cx.listener(Self::open_settings))
                    .on_action(cx.listener(Self::dock_shortcut))
                    .on_action(cx.listener(Self::view_shortcut))
                    .on_action(cx.listener(Self::show_project_search))
            })
            .on_action(cx.listener(Self::open_folder))
            .on_action(cx.listener(Self::new_entry_file))
            .on_action(cx.listener(Self::new_entry_directory))
            .on_action(cx.listener(Self::new_entry_whiteboard))
            .on_action(cx.listener(Self::compare_selected))
            .on_action(cx.listener(Self::select_for_compare))
            .on_action(cx.listener(Self::copy_relative_path))
            .on_action(cx.listener(Self::copy_absolute_path))
            .on_action(cx.listener(Self::open_in_file_manager))
            .on_action(cx.listener(Self::rename_entry))
            .on_action(cx.listener(Self::trash_entry))
            .on_action(cx.listener(Self::delete_entry))
            .on_action(cx.listener(Self::remove_folder))
            .on_action(cx.listener(Self::move_entry))
            .on_action(cx.listener(Self::expand_all))
            .on_action(cx.listener(Self::collapse_all))
            .on_action(cx.listener(Self::cancel_project_action))
            .flex()
            .flex_col()
            .text_color(rgb(theme.text))
            .font(ui::font(cx))
            .text_size(ui::u(13.))
            .when(self.macos.is_some(), |content| {
                content
                    .on_action(cx.listener(Self::macos_command))
                    .on_action(cx.listener(Self::macos_window_command))
                    .on_action(cx.listener(Self::macos_edit))
            })
            .child(self.title_bar(window, cx))
            .children(self.app_menu_backdrop(cx))
            .children(self.palette_view(window, cx));
        if let Some(page) = self.entry_page() {
            let workspace = cx.entity().downgrade();
            let page = onboarding::render(
                page,
                &self.recent_folders,
                self.onboarding_presentation.clone(),
                cx,
                move |intent, window, cx| {
                    workspace
                        .update(cx, |workspace, cx| {
                            workspace.entry_intent(intent, window, cx)
                        })
                        .ok();
                },
            );
            let mut content = content
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .opacity(if self.onboarding_exit.is_some() {
                            1. - exit_progress.unwrap_or(0.)
                        } else {
                            1.
                        })
                        .child(page),
                )
                .children(self.project_notification(cx));
            if let Some((_, bounds)) = self.onboarding_exit {
                let progress = exit_progress.unwrap_or(0.);
                let target = super::title_bar::app_icon_bounds(cx);
                // Canvas bounds are window-relative; the frame may inset content.
                content = content.child(deferred(
                    div()
                        .absolute()
                        .inset_0()
                        .debug_selector(|| "onboarding-transition".into())
                        .child(
                            canvas(
                                move |area, window, cx| {
                                    let destination =
                                        Bounds::new(area.origin + target.origin, target.size);
                                    let animated =
                                        onboarding_icon_bounds(bounds, destination, progress);
                                    let side = animated.size.width;
                                    let mut icon = svg()
                                        .path(ui::Icon::Note.path())
                                        .size(side)
                                        .text_color(rgb(theme.text))
                                        .into_any_element();
                                    icon.layout_as_root(
                                        size(
                                            AvailableSpace::Definite(side),
                                            AvailableSpace::Definite(side),
                                        ),
                                        window,
                                        cx,
                                    );
                                    icon.prepaint_at(animated.origin, window, cx);
                                    icon
                                },
                                |_, mut icon, window, cx| icon.paint(window, cx),
                            )
                            .size_full(),
                        ),
                ));
            }
            return super::window_frame::frame(content, rgb(theme.background), window, cx)
                .into_any_element();
        }
        let content = if let Some(editor) = editor.filter(|editor| {
            editor
                .read(cx)
                .writing_enabled(editor::WritingMode::Immersive)
        }) {
            // Keep the title menu and modal layers reachable. Docks retain
            // their actual state, including the widths used by session recovery.
            content.child(div().flex_1().min_h_0().child(editor.clone()))
        } else {
            self.with_document_panels(content, document.as_ref(), window, cx)
        }
        .children(self.project_notification(cx));
        let content = if let Some(viewer) = media_overlay {
            div()
                .size_full()
                .relative()
                .child(content)
                // A sibling avoids the workspace's action bindings, which
                // GPUI resolves before the viewer can consume raw key events.
                // Above menu and notification layers, but inside the native frame.
                .child(deferred(viewer).with_priority(5))
        } else {
            content
        };
        super::window_frame::frame(
            content,
            rgb(ui::workspace_background(&theme, cx)),
            window,
            cx,
        )
        .into_any_element()
    }
}

impl Workspace {
    fn with_document_panels(
        &mut self,
        content: Div,
        document: Option<&DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let kind = docks::DockDocument::of(document, cx);
        self.sync_timeline(kind, cx);
        if let Some(drawing) = document.and_then(DocumentView::drawing) {
            let visible = self.docks.drawing_tools_visible();
            drawing.update(cx, |editor, cx| {
                editor.set_workspace_properties_visible(visible, cx);
            });
        }
        let left = self.dock(settings::PanelPosition::Left, document, kind, window, cx);
        let right = self.dock(settings::PanelPosition::Right, document, kind, window, cx);
        let flat = !ui::card_layout(cx);
        // In flat layout the dock's border is also the document's side border.
        let shared_left_border = flat && left.is_some();
        let shared_right_border = flat && right.is_some();
        let status = self.status_bar(document, kind, window, cx);
        let menu = self.panel_menu(kind, cx);
        content
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(left)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .px(ui::u(ui::panel_padding(cx)))
                            .child(self.pane_layout(shared_left_border, shared_right_border, cx)),
                    )
                    .children(right)
                    .children(self.dock_handles(kind, window, cx)),
            )
            .child(status)
            .children(menu)
            .children(self.tab_menu_view(cx))
            .children(self.project_menu(cx))
            .children(self.timeline_menu(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::Workspace;
    use gpui::TestAppContext;

    #[gpui::test]
    fn update_restart_waits_for_dirty_document_checkpoint(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note");
        let database = dir.path().join("session.sqlite");
        let mut restart = cx.expect_restart();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            let mut workspace =
                Workspace::with_session(Vec::new(), Ok(database.clone()), window, cx);
            workspace.onboarding_completed = true;
            workspace.add_tab(None, window, cx);
            workspace
        });
        visual.simulate_input("keep this draft");
        workspace.update_in(visual, |workspace, window, cx| {
            assert!(workspace.is_dirty(cx));
            workspace.restart_after_update(path.clone(), window, cx)
        });
        assert!(restart.try_recv().unwrap().is_none());
        for _ in 0..3 {
            visual
                .executor()
                .advance_clock(std::time::Duration::from_secs(1));
            visual.run_until_parked();
        }
        assert_eq!(restart.try_recv().unwrap(), Some((Some(path), vec![])));
        visual.update(|window, _| window.remove_window());
        drop(workspace);
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
        let store = crate::session::Store::open(database).unwrap();
        let snapshot = store.load().unwrap().unwrap();
        assert!(snapshot.documents.iter().any(|doc| matches!(doc,
            crate::session::DocumentSnapshot::Text(document) if document.contents.as_ref().is_some_and(|text| text == "keep this draft")
        )));
    }

    #[gpui::test]
    fn fresh_session_starts_with_onboarding_without_a_document(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("session.sqlite");
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::with_session(Vec::new(), Ok(database), window, cx)
        });
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.tabs.is_empty());
            assert_eq!(workspace.entry_page(), Some(onboarding::Page::FirstRun));
        });
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-page").is_some());
    }

    #[gpui::test]
    fn fresh_session_with_a_file_has_no_extra_document(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("session.sqlite");
        let file = directory.path().join("opened.md");
        std::fs::write(&file, "# Opened").unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::with_session(vec![file.clone()], Ok(database), window, cx)
        });
        workspace.read_with(visual, |workspace, _| {
            assert_eq!(workspace.tabs.len(), 1);
            assert_eq!(workspace.tabs[0].requested_path.as_ref(), Some(&file));
        });
    }

    #[gpui::test]
    fn shared_dock_width_and_active_panel_survive_session_restart(cx: &mut TestAppContext) {
        use gpui::{MouseButton, point, px, size};
        cx.update(theme::init);
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("session.sqlite");
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::with_session(Vec::new(), Ok(database.clone()), window, cx)
        });
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(450));
        visual.run_until_parked();
        visual.simulate_keystrokes("ctrl-n");
        visual.simulate_input("# Document");
        visual.simulate_resize(size(px(1400.), px(900.)));
        visual.run_until_parked();
        let mut width = visual.debug_bounds("left-dock").unwrap().size.width;
        for (panel, divider, toggle, delta) in [
            (
                "project-panel",
                "project-divider",
                "toggle-project-panel",
                80.,
            ),
            ("outline-card", "pane-divider", "toggle-outline-panel", 50.),
            (
                "project-search-panel",
                "project-search-divider",
                "toggle-project-search",
                65.,
            ),
        ] {
            if visual.debug_bounds(panel).is_none() {
                let button = visual.debug_bounds(toggle).unwrap().center();
                visual.simulate_click(button, Default::default());
                visual.run_until_parked();
            }
            assert_eq!(visual.debug_bounds("left-dock").unwrap().size.width, width);
            let start = visual.debug_bounds(divider).unwrap().center();
            visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
            visual.simulate_mouse_move(
                start + point(px(delta), px(0.)),
                MouseButton::Left,
                Default::default(),
            );
            visual.simulate_mouse_up(
                start + point(px(delta), px(0.)),
                MouseButton::Left,
                Default::default(),
            );
            visual.run_until_parked();
            width += px(delta);
            assert_eq!(visual.debug_bounds("left-dock").unwrap().size.width, width);
        }
        let saved = workspace.read_with(visual, |workspace, _| workspace.docks.snapshot());
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.request_close(window, cx)
        });
        // First checkpoint writes, the next confirms the state and closes.
        for _ in 0..3 {
            visual
                .executor()
                .advance_clock(std::time::Duration::from_secs(1));
            visual.run_until_parked();
        }
        drop(workspace);
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::with_session(Vec::new(), Ok(database), window, cx)
        });
        visual.simulate_resize(size(px(1400.), px(900.)));
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.session_error.is_none());
            assert_eq!(workspace.docks.snapshot(), saved);
        });
        assert!(visual.debug_bounds("project-search-panel").is_some());
        assert_eq!(visual.debug_bounds("left-dock").unwrap().size.width, width);
        for toggle in ["toggle-project-panel", "toggle-outline-panel"] {
            let button = visual.debug_bounds(toggle).unwrap().center();
            visual.simulate_click(button, Default::default());
            visual.run_until_parked();
            assert_eq!(visual.debug_bounds("left-dock").unwrap().size.width, width);
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn closing_files_keeps_each_cursor_across_reopen_and_app_restart(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("session.sqlite");
        let first = directory.path().join("first.md");
        let second = directory.path().join("second.md");
        std::fs::write(&first, "first 中文😀\n".repeat(100)).unwrap();
        std::fs::write(&second, "second text\n".repeat(100)).unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::with_session(
                vec![first.clone(), second.clone()],
                Ok(database.clone()),
                window,
                cx,
            )
        });
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(450));
        visual.run_until_parked();
        workspace.update(visual, |workspace, cx| {
            for tab in &workspace.tabs {
                if tab.requested_path.as_ref() == Some(&first) {
                    tab.editor.text().unwrap().update(cx, |editor, cx| {
                        editor.restore_view(703, 700, true, cx);
                        editor.restore_scroll(
                            editor::ScrollPosition {
                                row: 10,
                                column: 0,
                                offset: 7.,
                            },
                            cx,
                        );
                    });
                } else if tab.requested_path.as_ref() == Some(&second) {
                    tab.editor.text().unwrap().update(cx, |editor, cx| {
                        editor.restore_view(803, 800, true, cx);
                        editor.restore_scroll(
                            editor::ScrollPosition {
                                row: 20,
                                column: 0,
                                offset: 9.,
                            },
                            cx,
                        );
                    });
                }
            }
        });
        // Close without waiting for a checkpoint: remove_tab must capture the view.
        visual.simulate_keystrokes("ctrl-w ctrl-w");
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.open_path(first.clone(), window, cx)
        });
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, cx| {
            assert_eq!(
                workspace
                    .tabs
                    .last()
                    .unwrap()
                    .editor
                    .text()
                    .unwrap()
                    .read(cx)
                    .recovery_view(),
                (703, 700, true)
            );
        });
        visual.simulate_keystrokes("ctrl-w");
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.request_close(window, cx)
        });
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
        drop(workspace);
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::with_session(
                vec![first.clone(), second.clone()],
                Ok(database),
                window,
                cx,
            )
        });
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, cx| {
            assert!(workspace.session_error.is_none());
            for (path, expected) in [(first, (703, 700, true)), (second, (803, 800, true))] {
                let tab = workspace
                    .tabs
                    .iter()
                    .find(|tab| tab.requested_path.as_ref() == Some(&path))
                    .unwrap();
                assert_eq!(
                    tab.editor.text().unwrap().read(cx).recovery_view(),
                    expected
                );
                let expected_scroll = if expected.0 == 703 {
                    editor::ScrollPosition {
                        row: 10,
                        column: 0,
                        offset: 7.,
                    }
                } else {
                    editor::ScrollPosition {
                        row: 20,
                        column: 0,
                        offset: 9.,
                    }
                };
                assert_eq!(
                    tab.editor.text().unwrap().read(cx).recovery_scroll(),
                    expected_scroll
                );
            }
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn split_session_restores_shared_draft_and_two_independent_modes(cx: &mut TestAppContext) {
        use crate::session::Store;
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("session.sqlite");
        let (workspace, v) = cx.add_window_view(Workspace::with_empty_document);
        v.simulate_input("共享正文");
        v.simulate_keystrokes("ctrl-k right ctrl-/ ctrl-home");
        workspace.update_in(v, |w, window, cx| {
            w.toggle_pin(0, cx);
            w.add_drawing(None, window, cx);
            w.pane_action(
                &crate::panes::PaneAction::Split(crate::panes::Direction::Down),
                window,
                cx,
            );
            w.activate(1, window, cx);
            let snapshot = w.session_snapshot(window, cx).unwrap();
            assert_eq!(snapshot.documents.len(), 2);
            assert!(snapshot.auxiliary.panes.is_some());
            Store::open(db.clone()).unwrap().save(&snapshot).unwrap();
            window.remove_window();
        });
        let (workspace, v) =
            cx.add_window_view(|window, cx| Workspace::with_session(vec![], Ok(db), window, cx));
        v.run_until_parked();
        workspace.read_with(v, |w, cx| {
            assert_eq!(w.tabs.len(), 3);
            assert_eq!(w.panes.entries.len(), 3);
            assert_eq!(w.panes.active, 1);
            assert!(w.tabs[0].pinned);
            assert_eq!(w.tabs[0].document, w.tabs[1].document);
            let views = w.tabs[..2]
                .iter()
                .map(|t| t.editor.text().unwrap().read(cx).recovery_view())
                .collect::<Vec<_>>();
            assert_eq!(views[0].0, 4);
            assert_eq!(views[1].0, 0);
            assert_ne!(views[0].2, views[1].2);
            assert!(w.tabs[2].editor.drawing().is_some());
        });
        v.simulate_input("新");
        workspace.read_with(v, |w, cx| {
            assert_eq!(
                w.tabs[0]
                    .editor
                    .text()
                    .unwrap()
                    .read(cx)
                    .markdown_snapshot()
                    .unwrap()
                    .rope
                    .to_string(),
                "新共享正文"
            );
        });
        v.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn session_checkpoint_restores_roots_active_tab_and_unsaved_text(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("session.sqlite");
        let root = directory.path().join("notes");
        std::fs::create_dir(&root).unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::with_session(vec![root.clone()], Ok(database.clone()), window, cx)
        });
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(450));
        visual.run_until_parked();
        visual.simulate_keystrokes("ctrl-n");
        visual.simulate_input("recover me");
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.toggle_pin(workspace.active, cx);
            workspace.add_tab(None, window, cx);
        });
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.request_close(window, cx)
        });
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
        // Release the original entity and let the weak checkpoint loop exit.
        drop(workspace);
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::with_session(Vec::new(), Ok(database), window, cx)
        });
        visual.run_until_parked();
        visual.update(|window, cx| {
            let workspace = workspace.read(cx);
            assert!(
                workspace.session_error.is_none(),
                "{:?}",
                workspace.session_error
            );
            let snapshot = workspace.session_snapshot(window, cx).unwrap();
            assert_eq!(snapshot.roots, vec![root]);
            assert_eq!(snapshot.active, 1);
            assert_eq!(snapshot.documents.len(), 2);
            assert_eq!(workspace.pinned_count(workspace.panes.active), 1);
            let super::session::DocumentSnapshot::Text(document) = &snapshot.documents[0] else {
                panic!("expected a text document");
            };
            assert_eq!(
                document.contents.as_ref().unwrap().to_string(),
                "recover me"
            );
            assert!(document.dirty);
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn closing_last_file_leaves_no_tabs_and_allows_new_and_open(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        // Closing again in an empty workspace is harmless.
        for _ in 0..2 {
            visual.simulate_keystrokes("ctrl-w");
            visual.run_until_parked();
            assert!(visual.debug_bounds("welcome-page").is_some());
            assert!(visual.debug_bounds("file-tab-0").is_none());
            visual.update(|window, cx| {
                assert_eq!(cx.windows().len(), 1);
                let current = workspace.read(cx);
                assert!(current.tabs.is_empty());
                assert!(current.empty_focus.is_focused(window));
            });
        }
        visual.simulate_keystrokes("ctrl-o");
        assert!(visual.did_prompt_for_paths());
        visual.simulate_path_prompt_response(|_| None);
        visual.run_until_parked();
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("reopen.md");
        std::fs::write(&file, "# Reopened").unwrap();
        visual.simulate_keystrokes("ctrl-o");
        visual.simulate_path_prompt_response(|options| {
            assert!(options.files);
            Some(vec![file.clone()])
        });
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert_eq!(workspace.tabs.len(), 1);
            assert_eq!(workspace.tabs[0].requested_path.as_ref(), Some(&file));
        });
        visual.simulate_keystrokes("ctrl-w");
        visual.run_until_parked();
        visual.simulate_keystrokes("ctrl-n");
        visual.run_until_parked();
        assert!(visual.debug_bounds("empty-workspace").is_none());
        visual.simulate_input("still editable");
        workspace.read_with(visual, |workspace, cx| assert!(workspace.is_dirty(cx)));
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn status_buttons_toggle_panels_and_dividers_preserve_width(cx: &mut TestAppContext) {
        use crate::{commands::Command, docks::Panel};
        use gpui::{MouseButton, point, px, size};
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("document.md");
        std::fs::write(&path, "A paragraph without a heading.").unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![path], window, cx));
        visual.simulate_resize(size(px(1200.), px(800.)));
        visual.run_until_parked();
        assert!(visual.debug_bounds("toggle-outline-panel").is_some());
        let outline = Command::TogglePanel(Panel::Outline);
        workspace.read_with(visual, |workspace, cx| {
            assert!(outline.enabled(workspace, cx));
            assert!(!outline.checked(workspace, cx));
        });
        assert!(visual.debug_bounds("project-panel").is_some());
        assert!(visual.debug_bounds("outline-card").is_none());
        assert!(visual.debug_bounds("open-folder").is_none());
        let empty = visual.debug_bounds("directory-entries").unwrap();
        let open = visual.debug_bounds("open-folder-from-panel").unwrap();
        assert_eq!(open.center(), empty.center());
        visual.simulate_click(open.center(), Default::default());
        assert!(visual.did_prompt_for_paths());
        visual.simulate_path_prompt_response(|_| None);
        visual.run_until_parked();

        for (panel, divider, button) in [
            ("project-panel", "project-divider", "toggle-project-panel"),
            ("outline-card", "pane-divider", "toggle-outline-panel"),
        ] {
            if visual.debug_bounds(panel).is_none() {
                let toggle = visual.debug_bounds(button).unwrap().center();
                visual.simulate_click(toggle, Default::default());
                visual.run_until_parked();
            }
            let before = visual.debug_bounds(panel).unwrap().size.width;
            let start = visual.debug_bounds(divider).unwrap().center();
            visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
            visual.simulate_mouse_move(
                start + point(px(60.), px(0.)),
                MouseButton::Left,
                Default::default(),
            );
            visual.simulate_mouse_up(
                start + point(px(1000.), px(0.)),
                MouseButton::Left,
                Default::default(),
            );
            visual.run_until_parked();
            let resized = visual.debug_bounds(panel).unwrap().size.width;
            assert_eq!(resized, before + px(60.));
            let toggle = visual.debug_bounds(button).unwrap().center();
            visual.simulate_click(toggle, Default::default());
            visual.run_until_parked();
            assert!(visual.debug_bounds(panel).is_none());
            assert!(visual.debug_bounds(divider).is_none());
            let toggle = visual.debug_bounds(button).unwrap().center();
            visual.simulate_click(toggle, Default::default());
            visual.run_until_parked();
            assert_eq!(visual.debug_bounds(panel).unwrap().size.width, resized);
        }
        assert!(visual.debug_bounds("outline-heading-0").is_none());
        workspace.read_with(visual, |workspace, cx| {
            assert!(outline.checked(workspace, cx));
        });
        let toggle = visual
            .debug_bounds("toggle-outline-panel")
            .unwrap()
            .center();
        visual.simulate_click(toggle, Default::default());
        visual.simulate_keystrokes("ctrl-n");
        visual.run_until_parked();
        assert!(visual.debug_bounds("outline-card").is_none());
        visual.simulate_keystrokes("ctrl-tab");
        visual.run_until_parked();
        assert!(visual.debug_bounds("outline-card").is_none());
        workspace.read_with(visual, |workspace, cx| {
            assert!(!workspace.is_dirty(cx));
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn tabs_keep_independent_edits_undo_and_inactive_close_protection(cx: &mut TestAppContext) {
        use gpui::EntityInputHandler;
        cx.update(|cx| {
            theme::init(cx);
            crate::install_prompt_renderer(cx);
        });
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_keystrokes("ctrl-n");
        let first = workspace.read_with(visual, |w, _| w.tabs.last().unwrap().editor.clone());
        visual.simulate_input("first");
        visual.simulate_keystrokes("ctrl-n");
        let second = workspace.read_with(visual, |w, _| w.tabs.last().unwrap().editor.clone());
        visual.simulate_input("second");
        visual.simulate_keystrokes("ctrl-shift-tab ctrl-z");
        visual.update(|window, cx| {
            for (editor, expected) in [(&first, "firs"), (&second, "second")] {
                editor.text().unwrap().update(cx, |editor, cx| {
                    assert_eq!(
                        editor.text_for_range(0..usize::MAX, &mut None, window, cx),
                        Some(expected.into())
                    );
                });
            }
        });
        visual.simulate_keystrokes("ctrl-shift-z");
        // Leave only the inactive tab dirty. Closing the whole window must
        // inspect every tab, not just the focused editor.
        visual.simulate_keystrokes("ctrl-n");
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.request_close(window, cx);
        });
        assert!(visual.debug_bounds("prompt-content").is_some());
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert_eq!(workspace.read(cx).tabs.len(), 4);
            assert!(!workspace.read(cx).close_prompt_pending);
            assert!(workspace.read(cx).is_dirty(cx));
            first.text().unwrap().update(cx, |editor, cx| {
                assert_eq!(
                    editor.text_for_range(0..usize::MAX, &mut None, window, cx),
                    Some("first".into())
                );
            });
        });
        // Cancellation must reset the guard so subsequent close requests work.
        workspace.update_in(visual, |workspace, window, cx| {
            workspace.request_close(window, cx);
        });
        assert!(visual.debug_bounds("prompt-content").is_some());
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn settings_shortcut_preserves_document_and_restores_focus(cx: &mut TestAppContext) {
        use gpui::{EntityInputHandler, VisualTestContext};
        use settings_ui::SettingsWindow;
        cx.update(theme::init);
        let main = cx.add_window(Workspace::with_empty_document);
        let workspace = main.root(cx).unwrap();
        let visual = &mut VisualTestContext::from_window(main.into(), cx);
        visual.simulate_keystrokes("ctrl-n");
        visual.simulate_input("unsaved settings test");
        let editor = workspace.read_with(visual, |workspace, _| {
            workspace.tabs.last().unwrap().editor.clone()
        });
        visual.simulate_keystrokes("ctrl-,");
        visual.simulate_keystrokes("ctrl-,");
        let settings = cx.read(|cx| {
            assert_eq!(cx.windows().len(), 2);
            cx.windows()
                .into_iter()
                .find_map(|w| w.downcast::<SettingsWindow>())
                .unwrap()
        });
        visual.update(|window, cx| {
            let workspace = workspace.read(cx);
            assert!(editor.read(cx).focus_handle().is_focused(window));
            assert_eq!(workspace.tabs.len(), 2);
        });
        let settings_visual = &mut VisualTestContext::from_window(settings.into(), cx);
        settings_visual.simulate_keystrokes("ctrl-,");
        settings_visual.simulate_input("theme");
        settings_visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            assert_eq!(cx.windows().len(), 1);
            assert!(editor.read(cx).focus_handle().is_focused(window));
            editor.text().unwrap().update(cx, |editor, cx| {
                assert!(editor.is_dirty());
                assert_eq!(
                    editor.text_for_range(0..usize::MAX, &mut None, window, cx),
                    Some("unsaved settings test".into())
                );
            });
        });
        visual.simulate_keystrokes("ctrl-,");
        let settings = cx.read(|cx| {
            cx.windows()
                .into_iter()
                .find_map(|w| w.downcast::<SettingsWindow>())
                .unwrap()
        });
        VisualTestContext::from_window(settings.into(), cx).simulate_keystrokes("ctrl-w");
        visual.update(|window, cx| {
            assert_eq!(cx.windows().len(), 1);
            assert_eq!(workspace.read(cx).tabs.len(), 2);
            window.remove_window();
        });
    }

    #[gpui::test]
    fn editor_commands_create_cycle_and_close_tabs(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        let first = workspace.read_with(visual, |workspace, _| workspace.tabs[0].editor.clone());
        visual.simulate_keystrokes("ctrl-n");
        visual.update(|_, cx| {
            let workspace = workspace.read(cx);
            assert_eq!(workspace.tabs.len(), 2);
            assert_eq!(workspace.active, workspace.tabs[1].id);
        });
        visual.simulate_keystrokes("ctrl-tab");
        visual.update(|window, cx| {
            let workspace = workspace.read(cx);
            assert_eq!(workspace.active, workspace.tabs[0].id);
            assert_eq!(workspace.tabs[0].editor, first);
            assert!(first.read(cx).focus_handle().is_focused(window));
        });
        visual.simulate_keystrokes("ctrl-shift-tab");
        visual.simulate_keystrokes("ctrl-w");
        visual.update(|window, cx| {
            let workspace = workspace.read(cx);
            assert_eq!(workspace.tabs.len(), 1);
            assert_eq!(workspace.tabs[0].editor, first);
            assert!(first.read(cx).focus_handle().is_focused(window));
            window.remove_window();
        });
    }

    #[gpui::test]
    fn duplicate_requested_paths_share_a_tab_before_loading(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let path = std::env::current_dir().unwrap().join("Cargo.toml");
        let alias = path.parent().unwrap().join(".").join("Cargo.toml");
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![path, alias], window, cx));
        visual.update(|window, cx| {
            let workspace = workspace.read(cx);
            assert_eq!(workspace.tabs.len(), 1);
            assert_eq!(workspace.active, workspace.tabs[0].id);
            window.remove_window();
        });
    }
}
