//! The document has one live comment list. A completed session is an explicit,
//! read-only history selection, independent of the current status filter.
use super::*;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Filter {
    #[default]
    All,
    Pending,
    Awaiting,
    Resolved,
}

impl Filter {
    pub(super) fn includes(self, status: ProcessingStatus) -> bool {
        use ProcessingStatus::*;
        match self {
            Self::All => true,
            Self::Pending => matches!(status, Pending | NeedsFollowUp),
            Self::Awaiting => status == AwaitingReview,
            Self::Resolved => status == Resolved,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => i18n::t!("comments.all"),
            Self::Pending => i18n::t!("comments.pending"),
            Self::Awaiting => i18n::t!("comments.awaiting"),
            Self::Resolved => i18n::t!("comments.resolved"),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::comments) struct View {
    pub(super) filter: Filter,
    pub(super) history: Option<Uuid>,
}

impl View {
    pub(super) fn selected(mut self, review: &Review, reveal: CardReveal) -> Self {
        if self.history.is_some_and(|id| {
            !review
                .sessions
                .iter()
                .any(|s| s.id == id && s.completed_at.is_some())
        }) {
            return Self::default();
        }
        // Revealing an anchor or a new draft must escape a hiding filter.
        if let CardReveal::ScrollTo(id) | CardReveal::Emphasize(id) = reveal {
            let Some(thread) = review.threads.iter().find(|t| t.id == id) else {
                return Self::default();
            };
            self.history = thread
                .session_id
                .filter(|&id| Some(id) != review.active_session().map(|s| s.id));
            if !self.filter.includes(review.processing_status(thread)) {
                self.filter = Filter::All;
            }
        }
        self
    }

    pub(super) fn contains(self, thread: &Thread, active: Option<Uuid>) -> bool {
        match self.history {
            Some(id) => thread.session_id == Some(id),
            None => thread.session_id.is_none() || thread.session_id == active,
        }
    }

    fn session(self, review: &Review) -> Option<Uuid> {
        self.history
            .or_else(|| review.active_session().map(|s| s.id))
    }

    pub(super) fn empty_label(self) -> &'static str {
        match self.filter {
            Filter::Pending => i18n::t!("comments.no_pending"),
            Filter::Awaiting => i18n::t!("comments.no_awaiting"),
            Filter::Resolved => i18n::t!("comments.no_resolved"),
            Filter::All if self.history.is_some() => i18n::t!("comments.empty_session"),
            Filter::All => i18n::t!("comments.empty"),
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Counts {
    pending: usize,
    awaiting: usize,
    resolved: usize,
    session_total: usize,
    session_resolved: usize,
}

impl Counts {
    pub(super) fn add(&mut self, status: ProcessingStatus, in_session: bool) {
        match status {
            ProcessingStatus::Pending | ProcessingStatus::NeedsFollowUp => self.pending += 1,
            ProcessingStatus::AwaitingReview => self.awaiting += 1,
            ProcessingStatus::Resolved => self.resolved += 1,
        }
        if in_session {
            self.session_total += 1;
            self.session_resolved += usize::from(status == ProcessingStatus::Resolved);
        }
    }

    fn count(self, filter: Filter) -> usize {
        match filter {
            Filter::All => self.pending + self.awaiting + self.resolved,
            Filter::Pending => self.pending,
            Filter::Awaiting => self.awaiting,
            Filter::Resolved => self.resolved,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Filter,
    More,
}

pub(in crate::comments) struct Popup {
    pub(super) menu: Menu,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
}

fn review_button(
    id: &'static str,
    icon: Icon,
    label: &'static str,
    tooltip: &'static str,
    color: u32,
    disabled: bool,
) -> Stateful<Div> {
    let ink = Hsla::from(rgb(color));
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(ui::u(4.))
        .pl(ui::u(7.))
        .pr(ui::u(8.))
        .h(ui::u(24.))
        .mr(ui::u(3.))
        .rounded(ui::u(5.))
        .bg(ink.opacity(0.10))
        .text_color(ink)
        .text_size(ui::u(12.))
        .font_weight(FontWeight::MEDIUM)
        .child(icon.element(ink).size(ui::u(14.)))
        .child(ui::menu_label(label))
        .tooltip(move |_, cx| ui::text_tooltip(tooltip, cx))
        .when(disabled, |b| b.opacity(0.4))
        .when(!disabled, |b| {
            b.cursor_pointer().hover(move |s| s.bg(ink.opacity(0.18)))
        })
}

impl Editor {
    fn close_comment_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(popup) = self.comments.menu.take() {
            if popup.focus.is_focused(window) {
                window.focus(popup.previous.as_ref().unwrap_or(&self.focus), cx);
            }
            cx.notify();
        }
    }

    fn toggle_comment_menu(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        let same = self.comments.menu.as_ref().is_some_and(|p| p.menu == menu);
        self.close_comment_menu(window, cx);
        if !same {
            let popup = Popup {
                menu,
                focus: cx.focus_handle(),
                previous: window.focused(cx),
            };
            window.focus(&popup.focus, cx);
            self.comments.menu = Some(popup);
            cx.notify();
        }
    }

    fn switch_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.close_comment_menu(window, cx);
        self.comments.view = view;
        self.comments.reveal = CardReveal::Idle;
        self.comments.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn complete_review(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.close_comment_menu(window, cx);
        if self.comments.draft.is_none() && self.can_write_comments() {
            self.comments.view = View::default();
            self.write_comment(Change::Complete(id), cx);
        }
    }

    pub(super) fn comments_header(
        &self,
        view: View,
        counts: Counts,
        inputs: &PanelInputs,
        theme: &theme::Theme,
        cx: &Context<Self>,
    ) -> Div {
        let review = self.review();
        let session = view.session(review);
        let add_disabled_reason = if view.history.is_some() {
            Some(i18n::t!("comments.history_read_only"))
        } else if !inputs.has_selection {
            Some(i18n::t!("comments.select"))
        } else {
            None
        };
        let title = if let Some(index) = view
            .history
            .and_then(|id| review.sessions.iter().position(|s| s.id == id))
        {
            i18n::t!("comments.session", number = index + 1)
        } else if view.filter == Filter::All {
            i18n::t!("comments.title").to_owned()
        } else {
            view.filter.label().to_owned()
        };
        let title = format!("{} ({})", title, counts.count(view.filter));
        let hover = theme.hover;
        let muted = rgb(theme.muted).into();
        div()
            .debug_selector(|| "comments-panel-header".into())
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .h(ui::u(ui::PANEL_HEADER_HEIGHT))
            .border_b_1()
            .border_color(rgb(theme.border_variant))
            .child(
                div()
                    .id("comments-filter")
                    .debug_selector(|| "comments-filter".into())
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap_1()
                    .px_1()
                    .py(ui::u(2.))
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover)))
                    .when(view.filter != Filter::All, |el| {
                        el.text_color(rgb(theme.accent))
                    })
                    .when(view.history.is_some(), |el| {
                        el.child(Icon::ChevronLeft.element(muted).size(ui::u(12.)))
                            .tooltip(|_, cx| ui::text_tooltip(i18n::t!("comments.current"), cx))
                    })
                    .child(div().truncate().min_w_0().child(title))
                    .child(
                        if view.history.is_some() {
                            Icon::Lock
                        } else {
                            Icon::ChevronDown
                        }
                        .element(muted)
                        .size(ui::u(12.)),
                    )
                    .on_click(cx.listener(move |e, _, w, cx| {
                        if view.history.is_some() {
                            e.switch_view(View::default(), w, cx);
                        } else {
                            e.toggle_comment_menu(Menu::Filter, w, cx);
                        }
                    })),
            )
            .child(div().flex_1())
            .when_some(session.filter(|_| view.history.is_none()), |row, id| {
                if let Some(r) = review.processing() {
                    let outstanding = review.outstanding(r);
                    if outstanding == 0 {
                        let round = r.id;
                        return row.child(
                            review_button(
                                "review-finish-round",
                                Icon::Check,
                                i18n::t!("comments.finish_round_short"),
                                i18n::t!("comments.finish_round"),
                                theme.accent,
                                !inputs.writable,
                            )
                            .when(inputs.writable, |b| {
                                b.on_click(cx.listener(move |e, _, w, cx| {
                                    e.close_comment_menu(w, cx);
                                    cx.emit(EditorEvent::FinishReviewRound { session: id, round });
                                }))
                            }),
                        );
                    }
                    let total = r.requests.len();
                    row.child(
                        div()
                            .text_size(ui::u(12.))
                            .text_color(rgb(theme.muted))
                            .child(i18n::t!(
                                "comments.processing",
                                done = total - outstanding,
                                total = total
                            )),
                    )
                } else if counts.session_total > counts.session_resolved {
                    let ready = inputs.writable && inputs.draft.is_none();
                    row.child(
                        review_button(
                            "review-submit",
                            Icon::Upload,
                            i18n::t!("comments.submit_short"),
                            i18n::t!("comments.submit"),
                            theme.accent,
                            !ready,
                        )
                        .when(ready, |b| {
                            b.on_click(cx.listener(move |e, _, w, cx| {
                                e.close_comment_menu(w, cx);
                                cx.emit(EditorEvent::SubmitReview(id));
                            }))
                        }),
                    )
                } else if inputs.writable && inputs.draft.is_none() {
                    row.child(
                        review_button(
                            "review-complete",
                            Icon::CircleCheck,
                            i18n::t!("comments.complete_short"),
                            i18n::t!("comments.complete"),
                            theme.tip,
                            false,
                        )
                        .on_click(cx.listener(move |e, _, w, cx| e.complete_review(id, w, cx))),
                    )
                } else {
                    row
                }
            })
            .child(
                ui::icon_button(
                    "comment-new",
                    Icon::Plus,
                    add_disabled_reason.unwrap_or(i18n::t!("comments.new")),
                    false,
                    add_disabled_reason.is_some(),
                    theme,
                )
                .when(add_disabled_reason.is_none(), |button| {
                    button.on_click(cx.listener(|e, _, w, cx| {
                        e.close_comment_menu(w, cx);
                        e.begin_comment(Compose::New, cx);
                        e.focus_comment_input(w, cx);
                    }))
                }),
            )
            .when_some(session, |row, id| {
                row.child(
                    ui::icon_button(
                        "review-session-diff",
                        Icon::FileDiff,
                        i18n::t!("comments.session_changes"),
                        false,
                        false,
                        theme,
                    )
                    .on_click(cx.listener(move |e, _, w, cx| {
                        e.close_comment_menu(w, cx);
                        e.request_review_diff(id, None, cx);
                    })),
                )
            })
            .when(!review.sessions.is_empty(), |row| {
                row.child(
                    ui::icon_button(
                        "comments-more",
                        Icon::Ellipsis,
                        i18n::t!("comments.more"),
                        inputs.menu == Some(Menu::More),
                        false,
                        theme,
                    )
                    .on_click(cx.listener(|e, _, w, cx| e.toggle_comment_menu(Menu::More, w, cx))),
                )
            })
    }

    pub(super) fn comments_menu(
        &self,
        view: View,
        counts: Counts,
        inputs: &PanelInputs,
        theme: &theme::Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let popup = self.comments.menu.as_ref()?;
        let review = self.review();
        let muted = theme.muted;
        let row = |id: String, label: String, icon: Option<Icon>, selected: bool| {
            let color = rgb(if selected { theme.accent } else { muted });
            div()
                .id(id.clone())
                .debug_selector(move || id.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .px_2()
                .h(ui::u(27.))
                .rounded_sm()
                .map(ui::menu_item(theme, selected))
                .child(
                    div()
                        .size(ui::u(13.))
                        .flex_none()
                        .when_some(icon, |el, icon| {
                            el.child(icon.element(color.into()).size(ui::u(13.)))
                        }),
                )
                .child(div().min_w_0().truncate().flex_1().child(label))
        };
        let caption = |text: String| {
            div()
                .px_2()
                .py_1()
                .text_color(rgb(muted))
                .text_size(ui::u(11.))
                .child(text)
        };
        let mut menu = div()
            .id("comments-menu")
            .debug_selector(|| "comments-menu".into())
            .occlude()
            .w(ui::u(212.))
            .max_w_full()
            .max_h(ui::u(300.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p_1()
            .bg(rgb(theme.menu))
            .border_1()
            .border_color(rgb(theme.border))
            .rounded(ui::u(6.))
            .shadow_md()
            .text_size(ui::u(12.))
            .track_focus(&popup.focus)
            .on_key_down(cx.listener(|e, key: &KeyDownEvent, w, cx| {
                if key.keystroke.key == "escape" {
                    cx.stop_propagation();
                    e.close_comment_menu(w, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                w.prevent_default();
                cx.stop_propagation();
            });
        if popup.menu == Menu::Filter {
            for (id, filter) in [
                ("review-all", Filter::All),
                ("review-pending", Filter::Pending),
                ("review-awaiting", Filter::Awaiting),
                ("review-resolved", Filter::Resolved),
            ] {
                if filter == Filter::Awaiting && review.active_session().is_none() {
                    continue;
                }
                let selected = filter == view.filter;
                menu = menu.child(
                    row(
                        id.into(),
                        filter.label().into(),
                        selected.then_some(Icon::Check),
                        selected,
                    )
                    .child(
                        div()
                            .text_color(rgb(muted))
                            .child(counts.count(filter).to_string()),
                    )
                    .on_click(cx.listener(move |e, _, w, cx| {
                        e.switch_view(
                            View {
                                filter,
                                history: None,
                            },
                            w,
                            cx,
                        )
                    })),
                );
            }
        } else {
            if view.history.is_some() {
                menu = menu.child(
                    row(
                        "review-current".into(),
                        i18n::t!("comments.current").into(),
                        Some(Icon::ChevronLeft),
                        false,
                    )
                    .on_click(cx.listener(|e, _, w, cx| e.switch_view(View::default(), w, cx))),
                );
            }
            if let Some(id) = view.session(review) {
                let number = review.sessions.iter().position(|s| s.id == id)? + 1;
                let name = i18n::t!("comments.session", number = number);
                let progress = i18n::t!(
                    "comments.resolved_count",
                    resolved = counts.session_resolved,
                    total = counts.session_total
                );
                menu = menu.child(caption(format!("{name}  ·  {progress}")));
                for (i, r) in review.sessions[number - 1].rounds.iter().enumerate().rev() {
                    if r.finished_at.is_none() {
                        continue;
                    }
                    let round_id = r.id;
                    menu = menu.child(
                        row(
                            format!("review-diff-{}", i + 1),
                            i18n::t!("comments.round", number = i + 1),
                            Some(Icon::FileDiff),
                            false,
                        )
                        .on_click(cx.listener(move |e, _, w, cx| {
                            e.close_comment_menu(w, cx);
                            e.request_review_diff(id, Some(round_id), cx);
                        })),
                    );
                }
                if view.history.is_none() {
                    menu = menu.child(
                        row(
                            "review-resume".into(),
                            i18n::t!("comments.resume").into(),
                            Some(Icon::Copy),
                            false,
                        )
                        .on_click(cx.listener(move |e, _, w, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(format!(
                                "{} review resume {id}",
                                ui::cli_hint()
                            )));
                            e.close_comment_menu(w, cx);
                        })),
                    );
                } else if inputs.writable && inputs.draft.is_none() {
                    menu = menu.child(
                        row(
                            "review-delete-session".into(),
                            i18n::t!("comments.delete_session").into(),
                            Some(Icon::Trash),
                            false,
                        )
                        .on_click(cx.listener(move |e, _, w, cx| {
                            e.close_comment_menu(w, cx);
                            e.confirm_delete_comment(Delete::Session(id), w, cx);
                        })),
                    );
                }
            }
            let mut history = review
                .sessions
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, s)| s.completed_at.is_some())
                .peekable();
            if history.peek().is_some() {
                menu = menu.child(caption(i18n::t!("comments.history").into()));
                for (i, session) in history {
                    let id = session.id;
                    menu = menu.child(
                        row(
                            format!("review-history-{i}"),
                            i18n::t!("comments.session", number = i + 1),
                            Some(Icon::Lock),
                            view.history == Some(id),
                        )
                        .on_click(cx.listener(move |e, _, w, cx| {
                            e.switch_view(
                                View {
                                    filter: Filter::All,
                                    history: Some(id),
                                },
                                w,
                                cx,
                            )
                        })),
                    );
                }
            }
        }
        // Include the header in the outside-click boundary so a second click
        // on the same trigger closes its menu instead of immediately reopening it.
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .pt(ui::u(ui::PANEL_HEADER_HEIGHT))
                .px_2()
                .flex()
                .flex_col()
                .when_else(
                    popup.menu == Menu::Filter,
                    |el| el.items_start(),
                    |el| el.items_end(),
                )
                .on_mouse_down_out(cx.listener(|e, _, w, cx| e.close_comment_menu(w, cx)))
                .child(menu),
        )
    }

    pub(super) fn review_change_links(
        &self,
        thread: &Thread,
        message: &Comment,
        theme: &theme::Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let session = thread.session_id?;
        if !message.is_agent || message.change_ids.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .justify_end()
                .max_w(ui::u(90.))
                .children(message.change_ids.iter().enumerate().map(|(i, &change)| {
                    let label = if message.change_ids.len() == 1 {
                        i18n::t!("comments.view_changes").to_owned()
                    } else {
                        i18n::t!("comments.view_change", number = i + 1)
                    };
                    ui::subtle_icon_button(
                        format!("review-change-{}-{i}", message.id),
                        Icon::FileDiff,
                        label,
                        true,
                        false,
                        theme,
                    )
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |e, _, _, cx| {
                        cx.stop_propagation();
                        e.request_review_diff(session, Some(change), cx);
                    }))
                })),
        )
    }
}

pub(super) fn status_dot(status: ProcessingStatus, theme: &theme::Theme) -> Stateful<Div> {
    use ProcessingStatus::*;
    let (label, color) = match status {
        Pending => (i18n::t!("comments.pending"), theme.muted),
        NeedsFollowUp => (i18n::t!("comments.needs_follow_up"), theme.warning),
        AwaitingReview => (i18n::t!("comments.awaiting"), theme.accent),
        Resolved => (i18n::t!("comments.resolved"), theme.tip),
    };
    div()
        .id("review-state")
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .h(ui::u(18.))
        .w(ui::u(10.))
        .tooltip(move |_, cx| ui::text_tooltip(label, cx))
        .child(div().size(ui::u(6.)).rounded_full().bg(rgb(color)))
}

#[cfg(test)]
mod tests {
    use super::{
        CardReveal, Change, Comment, Counts, Filter, ProcessingStatus, Session, Uuid, View,
    };

    #[test]
    fn follow_ups_are_pending_and_resolved_comments_do_not_inflate_session_counts() {
        let mut counts = Counts::default();
        for status in [
            ProcessingStatus::Pending,
            ProcessingStatus::NeedsFollowUp,
            ProcessingStatus::AwaitingReview,
            ProcessingStatus::Resolved,
        ] {
            counts.add(status, true);
        }
        counts.add(ProcessingStatus::Resolved, false);
        assert_eq!(counts.count(Filter::All), 5);
        assert_eq!(counts.count(Filter::Pending), 2);
        assert_eq!(counts.count(Filter::Awaiting), 1);
        assert_eq!(counts.count(Filter::Resolved), 2);
        assert_eq!((counts.session_total, counts.session_resolved), (4, 1));
        assert!(Filter::Pending.includes(ProcessingStatus::NeedsFollowUp));
    }

    #[test]
    fn revealing_a_current_comment_leaves_history_and_clears_a_hiding_filter() {
        let mut session = Session::default();
        let rope = text::Rope::from_str("abc");
        let old = Uuid::new_v4();
        let current = Uuid::new_v4();
        for change in [
            Change::Start(old),
            Change::Complete(old),
            Change::Add(0..1, Comment::local("question".into())),
            Change::Start(current),
        ] {
            let write = session.begin_write(change);
            session.finish_write(write.run(None, &rope)).unwrap();
        }
        let review = session.review();
        let thread = &review.threads[0];
        let history = View {
            filter: Filter::All,
            history: Some(old),
        };
        assert!(!history.contains(thread, Some(current)));
        let revealed = history.selected(review, CardReveal::Emphasize(thread.id));
        assert_eq!(revealed.history, None);
        assert!(revealed.contains(thread, Some(current)));
        let filtered = View {
            filter: Filter::Resolved,
            history: None,
        };
        assert!(
            filtered
                .selected(review, CardReveal::ScrollTo(thread.id))
                .filter
                == Filter::All
        );
    }
}
