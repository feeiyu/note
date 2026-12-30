//! Quick open searches paths only. Its extra roots never become project folders.
mod scan;
mod search;
#[cfg(test)]
mod tests;

use super::*;
use crate::command_palette::{List, Palette};
use crate::commands::RecentKind;
use gpui::prelude::*;
use search::{Hit, Request, Update, parse_query};
use std::sync::Arc;

actions!(file_finder, [Open]);

pub(super) fn init(cx: &mut App) {
    settings::shortcuts::register(
        cx,
        [settings::shortcuts::Shortcut::new(
            "workspace.file_finder",
            Open,
            Some("Workspace || FileFinder"),
            if cfg!(target_os = "macos") {
                &["cmd-p"]
            } else {
                &["ctrl-p"]
            },
        )],
    );
}

pub(super) enum FileAction {
    Open,
    CompletePath,
}

pub(super) struct FileFinder {
    requests: async_channel::Sender<Request>,
    _task: Task<()>,
    results: Update,
    active: Option<PathBuf>,
    confirm_on_release: Option<Modifiers>,
    pending_action: Option<FileAction>,
}

impl Drop for FileFinder {
    fn drop(&mut self) {
        // The directory walk may be running synchronously on another thread.
        // Signal it immediately, without waiting for the async tasks to drop.
        self.requests.close();
    }
}

impl FileFinder {
    fn new(workspace: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let scope = Arc::new(scan::Scope::new(workspace, cx));
        let active = workspace
            .tabs
            .iter()
            .find(|t| t.id == workspace.active)
            .and_then(|t| t.requested_path.clone());
        let (requests, rx) = async_channel::unbounded();
        let (tx, updates) = async_channel::unbounded();
        let scan_tx = requests.clone();
        let scan_scope = scope.clone();
        let scan = cx.background_executor().spawn(async move {
            let result = scan_scope.scan(&scan_tx);
            let _ = scan_tx.try_send(Request::Finished(result));
        });
        let search = cx
            .background_executor()
            .spawn(search::run(rx, tx, active.clone(), scope));
        // Dropping the palette cancels both tasks and closes the channels. No
        // completion from this session can update a subsequently opened picker.
        let task = cx.spawn_in(window, async move |workspace, cx| {
            let _workers = (scan, search);
            while let Ok(update) = updates.recv().await {
                if workspace
                    .update_in(cx, |workspace, window, cx| {
                        workspace.update_file_finder(update, window, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            requests,
            _task: task,
            results: Update::default(),
            active,
            confirm_on_release: None,
            pending_action: None,
        }
    }

    pub fn search(&mut self, query: &str) {
        // Keep the rendered snapshot (including its selection and scroll) until
        // the worker can replace it. Stale rows are never actionable.
        self.confirm_on_release = None;
        self.pending_action = None;
        let _ = self.requests.try_send(Request::Query(query.into()));
    }

    pub fn current_matches(&self, query: &str) -> Option<&[Hit]> {
        (self.results.query == query && (self.results.finished || !self.results.matches.is_empty()))
            .then_some(&self.results.matches)
    }

    pub fn empty_message(&self) -> &'static str {
        if !self.results.finished {
            i18n::t!("project_search.searching")
        } else if self.results.query.trim().is_empty() {
            i18n::t!("file_finder.empty")
        } else {
            i18n::t!("file_finder.no_matches")
        }
    }

    pub fn rows(&self, selected: usize, cx: &mut Context<Workspace>) -> Vec<Stateful<Div>> {
        let theme = theme::theme(cx);
        self.results
            .matches
            .iter()
            .enumerate()
            .map(|(index, hit)| {
                let (parent, name) = match hit.label.rsplit_once('/') {
                    Some(("", name)) => ("/", name),
                    Some(parts) => parts,
                    None => ("", hit.label.as_str()),
                };
                let label = |text: &str, offset: usize| {
                    Palette::highlighted(
                        text.to_owned().into(),
                        offset,
                        &hit.highlights,
                        theme.accent,
                    )
                };
                let path = hit.path.clone();
                let full_path = i18n::display_path(&path);
                div()
                    .id(("file-finder-row", index))
                    .debug_selector(move || format!("file-finder-row-{index}"))
                    .h(ui::u(34.))
                    .px(ui::u(12.))
                    .flex()
                    .items_center()
                    .gap(ui::u(8.))
                    .map(ui::menu_item(&theme, selected == index))
                    .child(file_icons::for_path(&path).element(rgb(theme.muted).into()))
                    .child(
                        div()
                            .debug_selector(move || format!("file-finder-name-{index}"))
                            .when(parent.is_empty(), |name| name.flex_1())
                            .when(!parent.is_empty(), |name| name.max_w(relative(0.65)))
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .truncate()
                            .text_ellipsis_middle()
                            .child(label(name, hit.label.len() - name.len())),
                    )
                    .when(!parent.is_empty(), |row| {
                        row.child(
                            div()
                                .debug_selector(move || format!("file-finder-directory-{index}"))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_ellipsis_middle()
                                .text_color(rgb(theme.muted))
                                .text_size(ui::u(11.))
                                .child(label(parent, 0)),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .size(ui::u(14.))
                            .when(hit.is_recent, |slot| {
                                slot.child(
                                    ui::Icon::History
                                        .element(rgb(theme.muted).into())
                                        .size(ui::u(14.))
                                        .debug_selector(move || {
                                            format!("file-finder-history-{index}")
                                        }),
                                )
                            }),
                    )
                    .tooltip(move |_, cx| ui::text_tooltip(full_path.clone(), cx))
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        cx.stop_propagation();
                        workspace.open_finder_path(path.clone(), window, cx);
                    }))
            })
            .collect()
    }
}

impl Workspace {
    pub(super) fn show_file_finder(
        &mut self,
        _: &Open,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.entry_page() == Some(onboarding::Page::FirstRun) {
            return;
        }
        if let Some(palette) = &mut self.palette {
            if let List::Files(files) = &mut palette.list {
                files.confirm_on_release = Some(window.modifiers());
                palette.select_next(false);
                cx.notify();
            }
            return;
        }

        let finder = FileFinder::new(self, window, cx);
        self.show_palette(List::Files(finder), window, cx);
    }

    fn update_file_finder(
        &mut self,
        mut update: Update,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(error) = update.error.take() {
            self.show_project_error(
                i18n::Message::new("files.operation_failed").arg("error", error.to_string()),
                cx,
            );
        }
        let Some(Palette {
            query,
            selected,
            moved,
            scroll,
            list: List::Files(files),
            ..
        }) = &mut self.palette
        else {
            return;
        };
        if *query != update.query || (!update.finished && update.matches.is_empty()) {
            return;
        }
        // New scan batches may improve the ranking, but must not move the
        // selection off a file the user has already chosen with the keyboard.
        let keep = files
            .results
            .matches
            .get(*selected)
            .filter(|_| *moved)
            .and_then(|old| update.matches.iter().position(|hit| hit.path == old.path));
        files.results = update;
        let matches = &files.results.matches;
        *selected = keep.unwrap_or_else(|| {
            let (path, line) = parse_query(query);
            usize::from(
                matches.len() > 1
                    && line.is_none()
                    && !std::path::Path::new(path).is_absolute()
                    && Some(&matches[0].path) == files.active.as_ref(),
            )
        });
        if !matches.is_empty() {
            scroll.scroll_to_item(*selected);
        }
        if (files.results.finished || query.trim().is_empty())
            && let Some(action) = files.pending_action.take()
        {
            self.file_action(action, window, cx);
        }
        cx.notify();
    }

    pub(super) fn file_finder_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Palette {
            list: List::Files(files),
            ..
        }) = &self.palette
            && let Some(held) = files.confirm_on_release
            && (!event.modified() || !held.is_subset_of(event))
        {
            self.file_action(FileAction::Open, window, cx);
        }
    }

    pub(super) fn file_action(
        &mut self,
        action: FileAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(palette) = &mut self.palette else {
            return;
        };
        let List::Files(files) = &mut palette.list else {
            return;
        };
        files.confirm_on_release = None;
        let Some(matches) = files.current_matches(&palette.query) else {
            files.pending_action = Some(action);
            return;
        };
        let Some(hit) = matches.get(palette.selected) else {
            return;
        };
        let path = hit.path.clone();
        match action {
            FileAction::Open => self.open_finder_path(path, window, cx),
            FileAction::CompletePath => palette.fill_path(&path, window, cx),
        }
    }

    fn open_finder_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Palette {
            query,
            list: List::Files(files),
            ..
        }) = &self.palette
        else {
            return;
        };
        if !files
            .current_matches(query)
            .is_some_and(|matches| matches.iter().any(|hit| hit.path == path))
        {
            return;
        }
        let line = parse_query(query).1;
        self.dismiss_palette(window, cx);
        // Switching to an open document must not depend on the backing file
        // still being accessible (e.g. a dirty tab on a disconnected drive).
        if self
            .tabs
            .iter()
            .any(|tab| tab.requested_path.as_ref() == Some(&path))
        {
            self.open_file_at_line(path, line, window, cx);
        } else {
            self.open_checked_path(RecentKind::File, path, line, window, cx);
        }
    }
}
