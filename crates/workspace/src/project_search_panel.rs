//! Workspace search dock: form, navigation and virtualized, file-grouped results.
use super::*;
use crate::docks::Panel;
use crate::project_search::{
    self, MatchIndex, Options, Query, Replace, ReplaceReport, Results, Scope,
};
use editor::SearchMatchOption;
use gpui::prelude::*;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use text_input::TextInput;
use ui::Icon;

#[cfg(test)]
#[path = "project_search_panel_tests.rs"]
mod tests;

actions!(project_search, [ShowProjectSearch]);

struct Initialized;
impl Global for Initialized {}

pub(super) const SHORTCUT: &str = if cfg!(target_os = "macos") {
    "cmd-shift-f"
} else {
    "ctrl-shift-f"
};

pub(super) fn init(cx: &mut App) {
    if !cx.has_global::<Initialized>() {
        cx.set_global(Initialized);
        cx.bind_keys([KeyBinding::new(
            SHORTCUT,
            ShowProjectSearch,
            Some("Workspace"),
        )]);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Row {
    File(usize),
    Hit(MatchIndex),
}

struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

enum SearchState {
    Idle,
    Searching { _task: Task<()>, _cancel: Cancel },
    Ready(ReadySearch),
    Failed(i18n::Message),
}

struct SearchRequest {
    query: Query,
    state: SearchState,
}

struct ReadySearch {
    results: Arc<Results>,
    // The flattened list and cursor indices are only valid for these results.
    rows: Vec<Row>,
    collapsed: HashSet<usize>,
    selected: Option<MatchIndex>,
    scroll: UniformListScrollHandle,
}

impl ReadySearch {
    fn new(results: Results) -> Self {
        let rows = Vec::with_capacity(results.files.len() + results.count);
        let mut ready = Self {
            results: Arc::new(results),
            rows,
            collapsed: HashSet::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
        };
        ready.rebuild_rows();
        ready
    }

    fn rebuild_rows(&mut self) {
        self.rows.clear();
        for (file, group) in self.results.files.iter().enumerate() {
            self.rows.push(Row::File(file));
            if !self.collapsed.contains(&file) {
                self.rows
                    .extend((0..group.hits.len()).map(|hit| Row::Hit(MatchIndex { file, hit })));
            }
        }
    }

    fn selected_rank(&self) -> Option<usize> {
        let index = self.selected?;
        Some(
            self.results.files[..index.file]
                .iter()
                .map(|file| file.hits.len())
                .sum::<usize>()
                + index.hit,
        )
    }
}

pub(super) struct ProjectSearch {
    query: Entity<TextInput>,
    replacement: Entity<TextInput>,
    include: Entity<TextInput>,
    exclude: Entity<TextInput>,
    filters_open: bool,
    replace_open: bool,
    options: Options,
    request: Option<SearchRequest>,
    replacing: bool,
    report: Option<Result<ReplaceReport, i18n::Message>>,
}

impl ProjectSearch {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        let query = cx.new(|cx| search_input("project_search.find", cx));
        let replacement = cx.new(|cx| search_input("project_search.replace", cx));
        let include = cx.new(|cx| search_input("project_search.include", cx));
        let exclude = cx.new(|cx| search_input("project_search.exclude", cx));
        for field in [&query, &include, &exclude] {
            let mut revision = field.read(cx).revision();
            cx.observe(field, move |workspace, input, cx| {
                let next = input.read(cx).revision();
                if next != revision {
                    revision = next;
                    workspace.refresh_project_search(false, cx);
                }
            })
            .detach();
        }
        Self {
            query,
            replacement,
            include,
            exclude,
            filters_open: false,
            replace_open: false,
            options: Options::default(),
            request: None,
            replacing: false,
            report: None,
        }
    }

    fn fields(&self) -> impl Iterator<Item = &Entity<TextInput>> {
        [
            Some(&self.query),
            self.replace_open.then_some(&self.replacement),
            self.filters_open.then_some(&self.include),
            self.filters_open.then_some(&self.exclude),
        ]
        .into_iter()
        .flatten()
    }

    pub(super) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.fields()
            .any(|input| input.read(cx).focus.is_focused(window))
    }

    fn focus_query(&self, window: &mut Window, cx: &mut App) {
        self.query.read(cx).focus.clone().focus(window, cx);
    }

    fn ready(&self) -> Option<&ReadySearch> {
        match &self.request.as_ref()?.state {
            SearchState::Ready(ready) => Some(ready),
            _ => None,
        }
    }

    fn ready_mut(&mut self) -> Option<&mut ReadySearch> {
        match &mut self.request.as_mut()?.state {
            SearchState::Ready(ready) => Some(ready),
            _ => None,
        }
    }

    fn replacement_for(
        &self,
        all: bool,
        files_busy: bool,
    ) -> Option<(Replace, &Query, &Arc<Results>)> {
        if !self.replace_open || self.replacing || files_busy {
            return None;
        }
        let SearchRequest {
            query,
            state: SearchState::Ready(ready),
        } = self.request.as_ref()?
        else {
            return None;
        };
        let target = if all {
            (ready.results.count > 0 && !ready.results.truncated).then_some(Replace::All)?
        } else {
            Replace::One(ready.selected?)
        };
        Some((target, query, &ready.results))
    }
}

fn search_input(key: &'static str, cx: &mut Context<TextInput>) -> TextInput {
    TextInput::standalone("", cx)
        .localized(key)
        .with_font_size(13.)
}

impl Workspace {
    pub(super) fn project_search_visible(&self, cx: &App) -> bool {
        let (is_markdown, is_drawing) = self.menu_panels(cx);
        self.entry_page().is_none()
            && !self.immersive(cx)
            && self
                .docks
                .is_panel_visible(Panel::Search, is_markdown, is_drawing)
    }

    pub(super) fn sync_project_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_search_visible(cx) {
            // Rendering handles visibility only. Changes to inputs and scope
            // request their own refresh, without rebuilding a query on redraw.
            if self.project_search.request.is_none() {
                self.refresh_project_search(false, cx);
            }
        } else {
            // Closing or switching the dock can remove the focused field.
            if self.project_search.has_focus(window, cx) {
                self.focus_workspace(window, cx);
            }
            self.project_search.request = None;
        }
    }

    pub(super) fn show_project_search(
        &mut self,
        _: &ShowProjectSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.entry_page().is_some() {
            return;
        }
        self.exit_immersive(cx);
        self.docks
            .show(Panel::Search, self.active_drawing().is_some());
        self.project_search.query.update(cx, |input, cx| {
            input.select_all(cx);
            input.focus.focus(window, cx);
        });
        self.refresh_project_search(false, cx);
        cx.notify();
    }

    fn project_search_query(&self, cx: &App) -> Query {
        let panel = &self.project_search;
        let scope = if self.folders.roots.is_empty() {
            let mut paths: Vec<_> = self
                .tabs
                .iter()
                .filter_map(|tab| {
                    tab.editor.text()?;
                    tab.path(cx).map(ToOwned::to_owned)
                })
                .collect();
            paths.sort_unstable();
            paths.dedup();
            Scope::OpenFiles(paths)
        } else {
            Scope::Folders(self.folders.roots.clone())
        };
        // Hidden filters keep their values, but never silently constrain a search.
        let (include, exclude) = if panel.filters_open {
            (
                panel.include.read(cx).text.to_string(),
                panel.exclude.read(cx).text.to_string(),
            )
        } else {
            (String::new(), String::new())
        };
        Query {
            scope,
            text: panel.query.read(cx).text.to_string(),
            include,
            exclude,
            options: panel.options,
        }
    }

    pub(super) fn refresh_project_search(&mut self, immediate: bool, cx: &mut Context<Self>) {
        if !self.project_search_visible(cx) || self.project_search.replacing {
            return;
        }
        let query = self.project_search_query(cx);
        let panel = &mut self.project_search;
        let changed = panel
            .request
            .as_ref()
            .is_none_or(|request| request.query != query);
        if !changed && !immediate {
            return;
        }
        if changed {
            panel.report = None;
        }
        panel.request = None; // Cancel the previous search and discard its view state.
        let state = if query.text.is_empty() || query.scope.is_empty() {
            SearchState::Idle
        } else {
            let input = query.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let cancel = Cancel(stop.clone());
            let task = cx.spawn(async move |workspace, cx| {
                let executor = cx.background_executor();
                if !immediate {
                    executor.timer(Duration::from_millis(150)).await;
                }
                let result = executor
                    .spawn(async move { project_search::search(&input, &stop) })
                    .await;
                // Dropping the task also drops this completion, so superseded
                // results cannot become interactive again.
                let _ = workspace.update(cx, |workspace, cx| {
                    if let Some(request) = &mut workspace.project_search.request {
                        request.state = match result {
                            Ok(results) => SearchState::Ready(ReadySearch::new(results)),
                            Err(error) => SearchState::Failed(error),
                        };
                        cx.notify();
                    }
                });
            });
            SearchState::Searching {
                _task: task,
                _cancel: cancel,
            }
        };
        panel.request = Some(SearchRequest { query, state });
        cx.notify();
    }

    fn navigate_project_search(
        &mut self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &self.project_search;
        let Some(ready) = panel.ready().filter(|ready| ready.results.count > 0) else {
            return;
        };
        let results = &ready.results;
        let mut rank = match ready.selected_rank() {
            Some(rank) if backwards => (rank + results.count - 1) % results.count,
            Some(rank) => (rank + 1) % results.count,
            None if backwards => results.count - 1,
            None => 0,
        };
        for (file, group) in results.files.iter().enumerate() {
            if rank < group.hits.len() {
                self.open_search_hit(MatchIndex { file, hit: rank }, true, window, cx);
                return;
            }
            rank -= group.hits.len();
        }
    }

    fn open_search_hit(
        &mut self,
        index: MatchIndex,
        keep_query_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &mut self.project_search;
        if panel.replacing {
            return;
        }
        let Some(ready) = panel.ready_mut() else {
            return;
        };
        let Some(file) = ready.results.files.get(index.file) else {
            return;
        };
        let Some(hit) = file.hits.get(index.hit) else {
            return;
        };
        let (path, line, columns) = (file.path.clone(), hit.line, hit.columns.clone());
        ready.selected = Some(index);
        if ready.collapsed.remove(&index.file) {
            ready.rebuild_rows();
        }
        if let Some(row) = ready.rows.iter().position(|row| *row == Row::Hit(index)) {
            ready.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        if path.is_file() {
            let previous = self.active;
            self.open_path(path, window, cx);
            if let Some(editor) = self.active_menu_document().and_then(DocumentView::text) {
                editor.update(cx, |editor, cx| {
                    editor.reveal_search_result(line, columns, self.active == previous, cx)
                });
            }
        } else {
            // Removed or renamed since the scan; don't open an empty tab.
            self.refresh_project_search(true, cx);
        }
        if keep_query_focus {
            self.project_search.focus_query(window, cx);
        }
        cx.notify();
    }

    fn replace_project_search(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_project_search(false, cx);
        let panel = &self.project_search;
        let Some((target, query, results)) = panel.replacement_for(all, self.folders.busy) else {
            return;
        };
        let query = query.clone();
        let results = results.clone();
        let replacement = panel.replacement.read(cx).text.to_string();
        if matches!(target, Replace::One(_)) {
            self.run_project_replace(query, results, target, replacement, cx);
            return;
        }
        let prompt = window.prompt(
            PromptLevel::Warning,
            &i18n::t!(
                "project_search.confirm",
                matches = results.count,
                files = results.files.len()
            ),
            Some(i18n::t!("project_search.confirm_detail")),
            &[
                i18n::t!("common.cancel"),
                i18n::t!("project_search.replace_all"),
            ],
            cx,
        );
        self.project_search.replacing = true;
        cx.spawn_in(window, async move |workspace, cx| {
            let confirmed = matches!(prompt.await, Ok(1));
            let _ = workspace.update_in(cx, |workspace, _, cx| {
                workspace.project_search.replacing = false;
                if confirmed
                    && workspace.project_search_visible(cx)
                    && workspace
                        .project_search
                        .replacement_for(true, workspace.folders.busy)
                        .is_some_and(|(_, _, current)| Arc::ptr_eq(current, &results))
                    && workspace.project_search_query(cx) == query
                {
                    workspace.run_project_replace(query, results, Replace::All, replacement, cx);
                } else {
                    // Input and scope changes are deferred during confirmation.
                    workspace.refresh_project_search(false, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn run_project_replace(
        &mut self,
        query: Query,
        results: Arc<Results>,
        target: Replace,
        replacement: String,
        cx: &mut Context<Self>,
    ) {
        let mut busy = BTreeSet::new();
        let mut locked = Vec::new();
        let mut open_documents = HashMap::<_, Vec<_>>::new();
        for tab in &self.tabs {
            if let Some(path) = tab.path(cx) {
                let path = super::workspace::canonical_path(path.to_owned());
                open_documents.entry(path).or_default().push(&tab.editor);
            }
        }
        for (file_index, file) in results
            .files
            .iter()
            .enumerate()
            .filter(|(i, _)| target.includes(*i))
        {
            let Some(documents) = open_documents.get(&file.path) else {
                continue;
            };
            if documents.iter().any(|view| {
                let document = view.read(cx);
                document.is_dirty() || !document.path_operation_ready()
            }) {
                busy.insert(file_index);
            } else {
                for &view in documents {
                    view.lock_path_operation(cx);
                    locked.push(view.clone());
                }
            }
        }
        self.project_search.replacing = true;
        self.folders.busy = true;
        let task = cx.background_executor().spawn(async move {
            project_search::replace(&query, &results, target, &replacement, busy)
        });
        cx.spawn(async move |workspace, cx| {
            let report = task.await;
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.folders.busy = false;
                for document in locked {
                    // Reuse the normal external-change handling, including
                    // preserving edits made while the disk write was in flight.
                    document.finish_path_operation(None, cx);
                }
                workspace.project_search.replacing = false;
                workspace.refresh_project_search(true, cx);
                workspace.project_search.report = Some(report);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn project_search_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &self.project_search;
        let key = &event.keystroke;
        let command = key.modifiers.control || key.modifiers.platform;
        match key.key.as_str() {
            "enter"
                if panel.replace_open && panel.replacement.read(cx).focus.is_focused(window) =>
            {
                self.replace_project_search(command, window, cx);
            }
            "enter" => self.refresh_project_search(true, cx),
            "up" | "down" if !command && !key.modifiers.alt => {
                self.navigate_project_search(key.key.as_str() == "up", window, cx);
            }
            "tab" if !command && !key.modifiers.alt => {
                let fields: Vec<_> = panel.fields().collect();
                let index = fields
                    .iter()
                    .position(|input| input.read(cx).focus.is_focused(window))
                    .unwrap_or(0);
                let step = if key.modifiers.shift {
                    fields.len() - 1
                } else {
                    1
                };
                let field = fields[(index + step) % fields.len()];
                field.read(cx).focus.clone().focus(window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn project_search_panel(
        &self,
        width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = &self.project_search;
        let theme = theme::theme(cx);
        // Leave room for text and all five buttons in a wide dock. In a narrow
        // dock the match options move below; the two toggles stay beside the input.
        let compact = width < ui::scaled(200., cx);
        let state = panel.request.as_ref().map(|request| &request.state);
        let ready = panel.ready();
        let enabled = !panel.replacing && ready.is_some_and(|ready| ready.results.count > 0);
        let count = ready.map_or_else(
            || {
                if matches!(state, Some(SearchState::Searching { .. })) {
                    "…".into()
                } else {
                    "0/0".into()
                }
            },
            |ready| {
                format!(
                    "{}/{}{}",
                    ready.selected_rank().map_or(0, |n| n + 1),
                    ready.results.count,
                    if ready.results.truncated { "+" } else { "" }
                )
            },
        );
        let button = |id, icon, label, selected, disabled| {
            ui::icon_button(id, icon, label, selected, disabled, &theme)
        };
        let field = |id: &'static str, input: &Entity<TextInput>, error: bool| {
            let focus = input.read(cx).focus.clone();
            let color = if error {
                theme.caution
            } else if focus.is_focused(window) {
                theme.panel_focused_border
            } else {
                theme.border
            };
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex_1()
                .min_w_0()
                .h(ui::u(28.))
                .flex()
                .items_center()
                .gap_1()
                .pl_2()
                .pr_1()
                .rounded_md()
                .border_1()
                .border_color(rgb(color))
                .bg(rgb(theme.background))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    focus.focus(window, cx)
                })
                .child(input.clone())
        };
        let query = field(
            "project-search-query",
            &panel.query,
            matches!(state, Some(SearchState::Failed(_))),
        );
        let options = [
            (
                "project-search-case",
                SearchMatchOption::Case,
                panel.options.case,
                (|o: &mut Options| o.case = !o.case) as fn(&mut Options),
            ),
            (
                "project-search-word",
                SearchMatchOption::Word,
                panel.options.word,
                |o| o.word = !o.word,
            ),
            (
                "project-search-regex",
                SearchMatchOption::Regex,
                panel.options.regex,
                |o| o.regex = !o.regex,
            ),
        ];
        let options = div().flex().flex_none().gap_1().children(options.map(
            |(id, option, selected, toggle)| {
                option.button(id, selected, &theme).on_click(cx.listener(
                    move |workspace, _, window, cx| {
                        toggle(&mut workspace.project_search.options);
                        workspace.project_search.focus_query(window, cx);
                        workspace.refresh_project_search(false, cx);
                    },
                ))
            },
        ));
        let toggles = div()
            .flex()
            .flex_none()
            .gap_1()
            .child(
                button(
                    "project-search-toggle-filter",
                    Icon::SlidersHorizontal,
                    i18n::t!("project_search.toggle_filter"),
                    panel.filters_open,
                    false,
                )
                .on_click(cx.listener(|workspace, _, window, cx| {
                    let panel = &mut workspace.project_search;
                    panel.filters_open = !panel.filters_open;
                    panel.focus_query(window, cx);
                    workspace.refresh_project_search(false, cx);
                    cx.notify();
                })),
            )
            .child(
                button(
                    "project-search-toggle-replace",
                    Icon::Replace,
                    i18n::t!("project_search.toggle_replace"),
                    panel.replace_open,
                    false,
                )
                .on_click(cx.listener(|workspace, _, window, cx| {
                    let panel = &mut workspace.project_search;
                    panel.replace_open = !panel.replace_open;
                    if panel.replace_open {
                        panel.replacement.read(cx).focus.clone().focus(window, cx);
                    } else {
                        panel.focus_query(window, cx);
                    }
                    cx.notify();
                })),
            );
        let query_row = |query| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(query)
                .child(toggles)
        };
        let query = if compact {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(query_row(query))
                .child(options.justify_end())
        } else {
            query_row(query.child(options))
        };
        let nav = [
            (
                "project-search-previous",
                Icon::ChevronLeft,
                i18n::t!("project_search.previous"),
                true,
            ),
            (
                "project-search-next",
                Icon::ChevronRight,
                i18n::t!("project_search.next"),
                false,
            ),
        ];
        let navigation = div()
            .flex()
            .flex_none()
            .items_center()
            .h(ui::u(25.))
            .px_2()
            .gap_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(ui::u(12.))
                    .text_color(rgb(theme.muted))
                    .child(count),
            )
            .children(nav.map(|(id, icon, label, previous)| {
                button(id, icon, label, false, !enabled).when(enabled, |button| {
                    button.on_click(cx.listener(move |workspace, _, window, cx| {
                        workspace.navigate_project_search(previous, window, cx);
                    }))
                })
            }));
        let header =
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(ui::u(ui::PANEL_HEADER_HEIGHT))
                .px_2()
                .gap_1()
                .border_b_1()
                .border_color(Hsla::from(rgb(theme.border)).opacity(0.35))
                .text_color(rgb(theme.muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(i18n::t!("project_search.title")),
                )
                .child(
                    button(
                        "project-search-refresh",
                        Icon::RotateRight,
                        i18n::t!("project_search.refresh"),
                        false,
                        panel.replacing,
                    )
                    .when(!panel.replacing, |button| {
                        button.on_click(cx.listener(|workspace, _, _, cx| {
                            workspace.refresh_project_search(true, cx)
                        }))
                    }),
                );
        let form = div()
            .id("project-search-form")
            .flex()
            .flex_col()
            .flex_none()
            .px_2()
            .py_2()
            .gap_1()
            .max_h(relative(0.72))
            .overflow_y_scroll()
            .child(query.flex_none())
            .when(panel.replace_open, |form| {
                let replacement = field("project-search-replacement", &panel.replacement, false);
                let actions = [
                    (
                        "project-search-replace-one",
                        Icon::ReplaceNext,
                        i18n::t!("project_search.replace_one"),
                        false,
                    ),
                    (
                        "project-search-replace-all",
                        Icon::ReplaceAll,
                        i18n::t!("project_search.replace_all"),
                        true,
                    ),
                ];
                form.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .child(replacement)
                        .children(actions.map(|(id, icon, label, all)| {
                            let enabled = panel.replacement_for(all, self.folders.busy).is_some();
                            button(id, icon, label, false, !enabled).when(enabled, |button| {
                                button.on_click(cx.listener(move |workspace, _, window, cx| {
                                    workspace.replace_project_search(all, window, cx)
                                }))
                            })
                        })),
                )
            })
            .when(panel.filters_open, |form| {
                form.child(div().flex().flex_none().child(field(
                    "project-search-include",
                    &panel.include,
                    false,
                )))
                .child(div().flex().flex_none().child(field(
                    "project-search-exclude",
                    &panel.exclude,
                    false,
                )))
            });
        ui::panel(&theme, theme.outline_background, cx)
            .id("project-search-panel")
            .debug_selector(|| "project-search-panel".into())
            .w(width)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .key_context("ProjectSearch")
            .on_key_down(cx.listener(Self::project_search_key))
            .child(header)
            .child(form)
            .child(
                div()
                    .min_h_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_color(rgb(theme.border))
                    .child(navigation)
                    .children(self.project_search_messages(cx))
                    .when_some(
                        ready.filter(|ready| !ready.rows.is_empty()),
                        |area, ready| {
                            area.child(
                                uniform_list(
                                    "project-search-results",
                                    ready.rows.len(),
                                    cx.processor(Self::project_search_rows),
                                )
                                .track_scroll(&ready.scroll)
                                .flex_1()
                                .min_h_0(),
                            )
                        },
                    ),
            )
            .into_any_element()
    }

    fn project_search_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let Some(ready) = self.project_search.ready() else {
            return Vec::new();
        };
        let results = &ready.results;
        let theme = theme::theme(cx);
        range
            .filter_map(|row| ready.rows.get(row).copied().map(|item| (row, item)))
            .map(|(row, item)| {
                let base = div()
                    .id(("project-search-row", row))
                    .h(ui::u(25.))
                    .w_full()
                    .min_w_0()
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgb(theme.hover)));
                match item {
                    Row::File(index) => {
                        let file = &results.files[index];
                        let name = i18n::display_path(
                            file.label.file_name().unwrap_or(file.label.as_os_str()),
                        );
                        let parent = file
                            .label
                            .parent()
                            .map(i18n::display_path)
                            .unwrap_or_default();
                        let full_path = i18n::display_path(&file.path);
                        let icon = if ready.collapsed.contains(&index) {
                            Icon::ChevronRight
                        } else {
                            Icon::ChevronDown
                        };
                        base.debug_selector(move || format!("project-search-file-{index}"))
                            .bg(rgb(theme.tab_bar))
                            .child(icon.element(rgb(theme.muted).into()))
                            .child(
                                super::file_icons::for_path(&file.path)
                                    .element(rgb(theme.muted).into()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(name),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(ui::u(12.))
                                    .text_color(rgb(theme.muted))
                                    .child(parent),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(ui::u(12.))
                                    .text_color(rgb(theme.muted))
                                    .child(file.hits.len().to_string()),
                            )
                            .tooltip(move |_, cx| ui::text_tooltip(full_path.clone(), cx))
                            .on_click(cx.listener(move |workspace, _, _, cx| {
                                if let Some(ready) = workspace.project_search.ready_mut() {
                                    if !ready.collapsed.remove(&index) {
                                        ready.collapsed.insert(index);
                                    }
                                    ready.rebuild_rows();
                                    cx.notify();
                                }
                            }))
                    }
                    Row::Hit(index) => {
                        let hit = &results.files[index.file].hits[index.hit];
                        let preview = StyledText::new(hit.preview.clone()).with_highlights([(
                            hit.highlight.clone(),
                            HighlightStyle {
                                color: Some(rgb(theme.accent).into()),
                                font_weight: Some(FontWeight::BOLD),
                                ..Default::default()
                            },
                        )]);
                        base.debug_selector(move || {
                            format!("project-search-hit-{}-{}", index.file, index.hit)
                        })
                        .pl(ui::u(26.))
                        .when(ready.selected == Some(index), |row| {
                            row.bg(rgb(theme.menu_selected))
                        })
                        .child(
                            div()
                                .min_w(ui::u(25.))
                                .flex_none()
                                .text_right()
                                .text_size(ui::u(11.))
                                .text_color(rgb(theme.muted))
                                .child((hit.line + 1).to_string()),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(preview))
                        .on_click(cx.listener(
                            move |workspace, _, window, cx| {
                                workspace.open_search_hit(index, false, window, cx);
                            },
                        ))
                    }
                }
            })
            .collect()
    }

    fn project_search_messages(&self, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let panel = &self.project_search;
        let theme = theme::theme(cx);
        let line = |kind: &'static str, message: String, caution: bool| {
            let preview = message.replace('\n', " ");
            div()
                .id(kind)
                .debug_selector(move || kind.into())
                .flex_none()
                .px_2()
                .py_1()
                .text_size(ui::u(12.))
                .text_color(rgb(if caution { theme.caution } else { theme.muted }))
                .tooltip(move |_, cx| ui::text_tooltip(message.clone(), cx))
                .child(div().truncate().child(preview))
        };
        let mut messages = Vec::new();
        if panel.replacing {
            messages.push(line(
                "project-search-replacing",
                i18n::t!("project_search.replacing").into(),
                false,
            ));
        } else if let Some(report) = &panel.report {
            let (text, caution) = match report {
                Ok(report) => {
                    let mut text = i18n::t!(
                        "project_search.replaced",
                        matches = report.matches,
                        files = report.files
                    );
                    for (count, key) in [
                        (report.busy, "project_search.skipped_busy"),
                        (report.changed, "project_search.skipped_changed"),
                        (report.errors.count, "project_search.write_errors"),
                    ] {
                        if count > 0 {
                            text.push_str(" · ");
                            text.push_str(&i18n::t!(key, count = count));
                        }
                    }
                    if let Some(first) = &report.errors.first {
                        text.push('\n');
                        text.push_str(&first.to_string());
                    }
                    (text, report.busy + report.changed + report.errors.count > 0)
                }
                Err(error) => (error.to_string(), true),
            };
            messages.push(line("project-search-report", text, caution));
        }
        let Some(SearchRequest { query, state }) = &panel.request else {
            return messages;
        };
        match state {
            SearchState::Idle if query.scope.is_empty() => {
                messages.push(
                    line(
                        "project-search-no-scope",
                        i18n::t!("project_search.no_scope").into(),
                        false,
                    )
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgb(theme.hover)))
                    .on_click(cx.listener(|workspace, _, window, cx| {
                        workspace.open_folder_dialog(true, window, cx)
                    })),
                );
            }
            SearchState::Idle => messages.push(line(
                "project-search-help",
                i18n::t!("project_search.help").into(),
                false,
            )),
            SearchState::Searching { .. } => messages.push(line(
                "project-search-running",
                i18n::t!("project_search.searching").into(),
                false,
            )),
            SearchState::Failed(error) => {
                messages.push(line("project-search-error", error.to_string(), true))
            }
            SearchState::Ready(ready) => {
                let results = &ready.results;
                let mut warnings = Vec::new();
                if results.truncated {
                    warnings.push(i18n::t!("project_search.truncated", count = results.count));
                }
                if results.oversized > 0 {
                    warnings.push(i18n::t!(
                        "project_search.large_files",
                        count = results.oversized
                    ));
                }
                if let Some(first) = &results.errors.first {
                    warnings.push(i18n::t!(
                        "project_search.read_errors",
                        count = results.errors.count,
                        error = first
                    ));
                }
                if results.count == 0 {
                    messages.push(line(
                        "project-search-no-results",
                        i18n::t!("project_search.no_matches").into(),
                        false,
                    ));
                }
                if !warnings.is_empty() {
                    messages.push(line("project-search-warning", warnings.join(" · "), true));
                }
            }
        }
        messages
    }
}
