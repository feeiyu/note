//! The panel follows a live Markdown tab, including while inspecting its
//! immutable comparisons. Queue jobs synchronously to preserve save/move order.
use super::*;
use crate::compare::Input;
use crate::local_history::{self, Entry, Source, Store, VersionId};
use gpui::prelude::*;
use i18n::t;
use std::io;
use ui::Icon;

type Job = Box<dyn FnOnce(&Store) + Send>;

#[derive(Default)]
pub(super) struct Timeline {
    jobs: Option<async_channel::Sender<Job>>,
    pub(super) submitting: std::collections::HashSet<VersionId>,
    menu: Option<VersionMenu>,
    path: Option<PathBuf>,
    generation: u64,
    entries: Vec<Entry>,
    selected: Option<VersionId>,
    base: Option<VersionId>,
    message: Option<&'static str>,
    scroll: ScrollHandle,
}

impl Timeline {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        // Test workspaces never open the user's data directory.
        if cfg!(test) {
            return Self::default();
        }
        match Store::load() {
            Ok(store) => Self::start(store, cx),
            Err(_) => Self::default(),
        }
    }

    pub(super) fn start(store: Store, cx: &mut App) -> Self {
        let (tx, rx) = async_channel::unbounded::<Job>();
        let worker = cx.background_executor().spawn(async move {
            if let Err(err) = store.refresh_review_history() {
                eprintln!("Could not reconcile review history: {err}");
            }
            while let Ok(job) = rx.recv().await {
                job(&store);
            }
        });
        // Closing the sender drains queued writes, including the last save.
        let close = tx.downgrade();
        let mut worker = Some(worker);
        cx.on_app_quit(move |_| {
            if let Some(tx) = close.upgrade() {
                tx.close();
            }
            let task = worker.take();
            async move {
                if let Some(task) = task {
                    task.await;
                }
            }
        })
        .detach();
        Self {
            jobs: Some(tx),
            ..Default::default()
        }
    }

    pub(super) fn enqueue<
        T: Send + 'static,
        F: FnOnce(&Store) -> io::Result<T> + Send + 'static,
    >(
        &self,
        job: F,
    ) -> impl Future<Output = io::Result<T>> + use<T, F> {
        let (send, recv) = async_channel::bounded(1);
        if let Some(queue) = &self.jobs {
            let _ = queue.try_send(Box::new(move |store| {
                let _ = send.try_send(job(store));
            }));
        }
        async move {
            recv.recv()
                .await
                .map_err(|_| io::Error::other(t!("timeline.unavailable")))?
        }
    }
}

fn stamp(time: i64) -> String {
    chrono::DateTime::from_timestamp_millis(time)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

struct VersionMenu {
    target: VersionId,
    position: Point<Pixels>,
    focus: FocusHandle,
    highlighted: Option<usize>,
}

#[derive(Clone, Copy)]
enum Action {
    CompareCurrent,
    CompareWith(VersionId),
    View,
    Base,
    Restore,
    Delete,
    Create,
}

impl Workspace {
    fn timeline_owner(&self, cx: &App) -> Option<(usize, PathBuf, Entity<Editor>)> {
        let (owner, origin) = match self.active_menu_document()? {
            DocumentView::Compare(view) => {
                let (id, path) = view.read(cx).history_origin()?;
                (id, Some(path))
            }
            _ => (self.active, None),
        };
        let tab = self.tabs.iter().find(|tab| tab.id == owner)?;
        let editor = tab.editor.text()?;
        let path = tab.requested_path.as_ref()?;
        // Failed opens leave a requested path on an untitled placeholder.
        // A comparison must also never target a later Save As destination.
        let document = editor.read(cx);
        (document.path().is_some()
            && origin.is_none_or(|source| source == path)
            && document.is_markdown()
            && DocumentKind::for_path(path) == DocumentKind::Markdown)
            .then(|| (owner, path.clone(), editor.clone()))
    }

    pub(super) fn record_save(
        &mut self,
        path: PathBuf,
        saved: text::Snapshot,
        cx: &mut Context<Self>,
    ) {
        if saved.rope.len_bytes() <= local_history::SAVE_LIMIT {
            // Queue latency must not change the save coalescing window.
            let now = chrono::Utc::now().timestamp_millis();
            self.write_history(
                move |store| {
                    store
                        .record_at(&path, &saved.rope.to_string(), Source::Save, None, now)
                        .map(|_| ())
                },
                cx,
            );
        }
    }

    pub(super) fn move_history(&mut self, from: PathBuf, to: PathBuf, cx: &mut Context<Self>) {
        self.write_history(move |store| store.moved(&from, &to), cx);
    }

    pub(super) fn history_error(&mut self, err: io::Error, cx: &mut Context<Self>) {
        self.show_transient_notice(
            i18n::Message::new("timeline.failed").arg("error", err.to_string()),
            cx,
        );
    }

    pub(super) fn write_history(
        &mut self,
        job: impl FnOnce(&Store) -> io::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.timeline.jobs.is_none() {
            return;
        }
        let result = self.timeline.enqueue(job);
        cx.spawn(async move |this, cx| {
            let result = result.await;
            this.update(cx, |this, cx| match result {
                Ok(()) => this.load_timeline(cx),
                Err(err) => this.history_error(err, cx),
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn load_timeline(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.timeline;
        state.generation += 1;
        let generation = state.generation;
        let Some(path) = state.path.clone() else {
            return;
        };
        if state.jobs.is_none() {
            return;
        }
        if state.entries.is_empty() {
            state.message = Some("timeline.loading");
        }
        let result = state.enqueue(move |store| store.list(&path));
        cx.spawn(async move |this, cx| {
            let result = result.await;
            this.update(cx, |this, cx| {
                let state = &mut this.timeline;
                if state.generation != generation {
                    return;
                }
                match result {
                    Ok(entries) => {
                        state.message = None;
                        let present = |id: &VersionId| entries.iter().any(|e| e.id == *id);
                        state.base = state.base.filter(present);
                        state.selected = state
                            .selected
                            .filter(present)
                            .or_else(|| entries.first().map(|e| e.id));
                        state.entries = entries;
                    }
                    Err(err) => {
                        state.entries.clear();
                        state.selected = None;
                        state.base = None;
                        state.message = Some("timeline.unavailable");
                        this.history_error(err, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn timeline_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some((owner, path, editor)) = self.timeline_owner(cx) else {
            return;
        };
        if self.timeline.path.as_ref() != Some(&path) {
            return;
        }
        let Some(snapshot) = editor.read(cx).markdown_snapshot() else {
            self.show_transient_notice(i18n::Message::new("files.busy"), cx);
            return;
        };
        if matches!(action, Action::Create) {
            let target = path.clone();
            let result = self.timeline.enqueue(move |store| {
                store.record(&target, &snapshot.rope.to_string(), Source::Manual, None)
            });
            cx.spawn(async move |this, cx| {
                let result = result.await;
                this.update(cx, |this, cx| match result {
                    Ok(id) if this.timeline.path.as_ref() == Some(&path) => {
                        this.timeline.selected = id;
                        this.timeline.scroll.set_offset(Default::default());
                        this.load_timeline(cx);
                    }
                    Ok(_) => {}
                    Err(err) => this.history_error(err, cx),
                })
                .ok();
            })
            .detach();
            return;
        }
        let Some(id) = self.timeline.selected else {
            return;
        };
        if matches!(action, Action::Base) {
            self.timeline.base = (self.timeline.base != Some(id)).then_some(id);
            cx.notify();
            return;
        }
        if matches!(action, Action::Delete) {
            let Some(entry) = self
                .timeline
                .entries
                .iter()
                .find(|e| e.id == id && !e.protected())
            else {
                return;
            };
            let detail = format!(
                "{} · {}",
                editor.read(cx).display_name(),
                stamp(entry.timestamp_ms)
            );
            let prompt = window.prompt(
                PromptLevel::Warning,
                t!("timeline.delete_prompt"),
                Some(&detail),
                &[t!("files.delete"), t!("common.cancel")],
                cx,
            );
            cx.spawn(async move |this, cx| {
                if matches!(prompt.await, Ok(0)) {
                    this.update(cx, |this, cx| {
                        this.write_history(move |store| store.delete(id), cx)
                    })
                    .ok();
                }
            })
            .detach();
            return;
        }
        let active = self.active;
        if matches!(action, Action::Restore) {
            let revision = snapshot.revision;
            let target = path.clone();
            let result = self.timeline.enqueue(move |store| {
                store.prepare_restore(&target, id, &snapshot.rope.to_string())
            });
            cx.spawn_in(window, async move |this, cx| {
                let result = result.await;
                this.update_in(cx, |this, window, cx| {
                    this.load_timeline(cx);
                    match result {
                        Ok(body) => {
                            if this.active == active
                                && this.timeline_owner(cx) == Some((owner, path, editor.clone()))
                                && editor
                                    .update(cx, |e, cx| e.restore_markdown(revision, &body, cx))
                            {
                                this.activate(owner, window, cx);
                            } else {
                                this.show_transient_notice(
                                    i18n::Message::new("timeline.changed"),
                                    cx,
                                );
                            }
                        }
                        Err(err) => this.history_error(err, cx),
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        let view = matches!(action, Action::View);
        let base = match action {
            Action::CompareWith(base) => Some(base),
            _ => None,
        };
        let left = base.unwrap_or(id);
        let right = (view || base.is_some()).then_some(id);
        let current = Input {
            review_label: None,
            path: path.clone(),
            version: None,
            unsaved: editor.read(cx).is_dirty(),
            snapshot,
        };
        // Resolve by UUID before queuing I/O. Times are only display labels
        // and two separate snapshots can have the same label and contents.
        if let Some((tab, comparison, _)) =
            self.comparison_tab([(&path, Some(left)), (&path, right)], cx)
        {
            comparison.update(cx, |comparison, cx| {
                comparison.revisit_history(owner, current, cx)
            });
            self.activate(tab, window, cx);
            if base.is_some() {
                self.timeline.base = None;
            }
            return;
        }
        let time = |id| {
            self.timeline
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| stamp(entry.timestamp_ms))
        };
        let (Some(left_label), Some(right_label)) = (time(left), time(id)) else {
            return;
        };
        let target = path.clone();
        let result = self.timeline.enqueue(move |store| {
            let history = |id, label| -> io::Result<Input> {
                Ok(Input {
                    review_label: None,
                    path: target.clone(),
                    version: Some((id, label)),
                    unsaved: false,
                    snapshot: text::Buffer::new(text::Rope::from_str(
                        &store.read_for(&target, id)?,
                    ))
                    .snapshot(),
                })
            };
            let left = history(left, left_label)?;
            let right = if view {
                None
            } else if base.is_some() {
                Some(history(id, right_label)?)
            } else {
                Some(current)
            };
            Ok((left, right))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await;
            this.update_in(cx, |this, window, cx| {
                if this.active != active
                    || this.timeline.selected != Some(id)
                    || this.timeline_owner(cx) != Some((owner, path, editor))
                {
                    return;
                }
                match result {
                    Ok((left, right)) => {
                        this.open_comparison(Some(owner), left, right, window, cx);
                        if base.is_some() && this.timeline.base == base {
                            this.timeline.base = None;
                        }
                    }
                    Err(err) => this.history_error(err, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn sync_timeline(&mut self, kind: docks::DockDocument, cx: &mut Context<Self>) {
        let path = if self.docks.is_panel_visible(docks::Panel::Timeline, kind) {
            self.timeline_owner(cx).map(|(_, path, _)| path)
        } else {
            None
        };
        if self.timeline.path != path {
            self.timeline.menu = None;
            self.timeline.path = path;
            self.timeline.entries.clear();
            self.timeline.base = None;
            self.timeline.selected = None;
            self.timeline.message = None;
            self.timeline.scroll = ScrollHandle::default();
            self.load_timeline(cx);
        }
    }

    pub(super) fn timeline_panel(&self, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.timeline;
        let theme = theme::theme(cx);
        let muted = rgb(theme.muted);
        let available = state.path.is_some() && state.jobs.is_some();
        let header = div()
            .debug_selector(|| "timeline-header".into())
            .h(ui::u(ui::PANEL_HEADER_HEIGHT))
            .flex_none()
            .pl_4()
            .pr_2()
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(Hsla::from(rgb(theme.border)).opacity(0.35))
            .child(div().flex_none().child(t!("timeline.title")))
            .when_some(state.path.as_ref(), |el, path| {
                el.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(ui::u(12.))
                        .child(
                            path.file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        ),
                )
            })
            .when(available, |el| {
                el.child(
                    ui::compact_icon_button(
                        "timeline-create",
                        Icon::Plus,
                        t!("timeline.create"),
                        false,
                        &theme,
                    )
                    .on_click(
                        cx.listener(|this, _, w, cx| this.timeline_action(Action::Create, w, cx)),
                    ),
                )
            });
        let panel = ui::panel(&theme, theme.outline_background, cx)
            .id("timeline-card")
            .debug_selector(|| "timeline-card".into())
            .w(width)
            .h_full()
            .flex()
            .flex_col()
            .min_h_0()
            .text_color(muted)
            .child(header);
        if state.entries.is_empty() {
            let key = if state.path.is_none() {
                "timeline.no_file"
            } else if !available {
                "timeline.unavailable"
            } else {
                state.message.unwrap_or("timeline.empty")
            };
            return panel
                .child(div().p_4().text_size(ui::u(12.)).child(t!(key)))
                .into_any_element();
        }
        let rows = state.entries.iter().enumerate().filter_map(|(i, entry)| {
            let id = entry.id;
            let selected = state.selected == Some(id);
            let base = state.base == Some(id);
            let (icon, source) = match entry.source {
                Source::Save => (Icon::Save, t!("timeline.save").to_owned()),
                Source::Manual => (Icon::Camera, t!("timeline.manual").to_owned()),
                Source::BeforeRestore => (Icon::History, t!("timeline.backup").to_owned()),
                Source::ReviewStart => (Icon::Agent, t!("timeline.review_start").to_owned()),
                Source::RoundResult => (
                    Icon::Agent,
                    t!("timeline.review_round", number = entry.round_number?),
                ),
                Source::RoundBase => return None,
            };
            let time = stamp(entry.timestamp_ms);
            let color = if selected || base {
                theme.accent
            } else {
                theme.muted
            };
            let icon_color = if icon == Icon::Agent {
                theme.important
            } else {
                color
            };
            let row = div()
                .id(("timeline-entry", i))
                .debug_selector(move || format!("timeline-entry-{i}"))
                .flex()
                .items_center()
                .gap(ui::u(6.))
                .px_2()
                .h(ui::u(29.))
                .line_height(ui::u(18.))
                .rounded(ui::u(4.))
                .cursor_pointer()
                .when(selected, |el| {
                    el.bg(theme.toggle_background(true, false).unwrap())
                })
                .hover(move |s| s.bg(rgb(theme.outline_hover)))
                .child(icon.element(rgb(icon_color).into()).size(ui::u(12.)))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_color(rgb(theme.text))
                        .child(ui::menu_label(source)),
                )
                .when(base, |el| {
                    el.child(
                        Icon::SelectForCompare
                            .element(rgb(color).into())
                            .size(ui::u(12.)),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .text_size(ui::u(11.))
                        .child(ui::menu_label(time)),
                )
                // A second click must not take focus back from the new comparison.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.folders.menu = None;
                        this.timeline.selected = Some(id);
                        let focus = cx.focus_handle();
                        window.focus(&focus, cx);
                        this.timeline.menu = Some(VersionMenu {
                            target: id,
                            position: event.position,
                            focus,
                            highlighted: None,
                        });
                        cx.notify();
                    }),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    // The first click of a double-click already opens the diff.
                    if event.click_count() > 1 && this.timeline.selected == Some(id) {
                        return;
                    }
                    this.timeline.selected = Some(id);
                    this.timeline_action(Action::CompareCurrent, window, cx);
                    cx.notify();
                }));
            Some(row)
        });
        panel
            .child(
                div()
                    .id("timeline-list")
                    .text_size(ui::u(12.))
                    .flex_1()
                    .py_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_1()
                    .track_scroll(&state.scroll)
                    .children(rows),
            )
            .into_any_element()
    }

    fn close_timeline_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.timeline.menu.take() {
            if menu.focus.is_focused(window) {
                self.focus_workspace(window, cx);
            }
            cx.notify();
        }
    }

    fn run_timeline_item(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.timeline.menu.as_ref().map(|menu| menu.target) else {
            return;
        };
        self.close_timeline_menu(window, cx);
        // A save may have replaced the row while the menu was open.
        if self.timeline.selected == Some(target)
            && self.timeline.entries.iter().any(|e| e.id == target)
        {
            self.timeline_action(action, window, cx);
        }
    }

    pub(super) fn timeline_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = &self.timeline;
        let menu = state.menu.as_ref()?;
        if !menu.focus.is_focused(window) || state.selected != Some(menu.target) {
            self.close_timeline_menu(window, cx);
            return None;
        }
        let protected = state
            .entries
            .iter()
            .find(|e| e.id == menu.target)?
            .protected();
        let base = state.base == Some(menu.target);
        let (compare_label, compare_action) = match state.base {
            Some(id) if !base => ("timeline.pair", Action::CompareWith(id)),
            _ => ("timeline.current", Action::CompareCurrent),
        };
        let items = [
            (
                "timeline-compare",
                Icon::CompareFiles,
                compare_label,
                compare_action,
            ),
            (
                "timeline-base",
                Icon::SelectForCompare,
                if base {
                    "timeline.cancel_base"
                } else {
                    "files.select_for_compare"
                },
                Action::Base,
            ),
            ("timeline-view", Icon::Eye, "timeline.view", Action::View),
            (
                "timeline-restore",
                Icon::RotateLeft,
                "timeline.restore",
                Action::Restore,
            ),
            (
                "timeline-delete",
                Icon::Trash,
                if protected {
                    "timeline.protected"
                } else {
                    "timeline.delete"
                },
                Action::Delete,
            ),
        ];
        let count = items.len() - usize::from(protected);
        let theme = theme::theme(cx);
        let rows = items
            .into_iter()
            .enumerate()
            .map(|(i, (key, icon, label, action))| {
                let enabled = i < count;
                div()
                    .when(i == 3 || i == 4, |section| {
                        section.child(
                            div()
                                .h(px(1.))
                                .mx(ui::u(4.))
                                .my(ui::u(4.))
                                .bg(rgb(theme.border_variant)),
                        )
                    })
                    .child(
                        div()
                            .id(key)
                            .debug_selector(move || key.into())
                            .h(ui::u(28.))
                            .px(ui::u(8.))
                            .rounded(ui::u(4.))
                            .flex()
                            .items_center()
                            .gap(ui::u(8.))
                            .child(
                                icon.element(rgb(theme.muted).into())
                                    .debug_selector(move || format!("{key}-{}", icon.path())),
                            )
                            .child(ui::menu_label(t!(label)))
                            .when(!enabled, |el| el.text_color(rgb(theme.muted)))
                            .when(enabled, |el| {
                                el.map(ui::menu_item(&theme, menu.highlighted == Some(i)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.run_timeline_item(action, window, cx);
                                    }))
                            }),
                    )
            });
        let popup = div()
            .id("timeline-context-menu")
            .debug_selector(|| "timeline-context-menu".into())
            .track_focus(&menu.focus)
            .occlude()
            .w(ui::u(300.))
            .p(ui::u(4.))
            .rounded(ui::u(8.))
            .shadow_md()
            .text_size(ui::u(13.))
            .text_color(rgb(theme.text))
            .bg(rgb(theme.menu))
            .border_1()
            .border_color(rgb(theme.border))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(
                cx.listener(|this, _, window, cx| this.close_timeline_menu(window, cx)),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let Some(menu) = this.timeline.menu.as_mut() else {
                    return;
                };
                let index = menu.highlighted;
                match event.keystroke.key.as_str() {
                    "escape" => this.close_timeline_menu(window, cx),
                    "up" => menu.highlighted = Some((index.unwrap_or(0) + count - 1) % count),
                    "down" => menu.highlighted = Some(index.map_or(0, |i| (i + 1) % count)),
                    "enter" => {
                        if let Some(i) = index.filter(|i| *i < count) {
                            this.run_timeline_item(items[i].3, window, cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(ui::scaled(8., cx))
                    .child(popup),
            )
            .priority(2)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests;
