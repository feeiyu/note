//! Review navigation is per tab. The underlying ordered rows, draft and
//! document anchors are shared with ordinary comments.
use super::*;
use note_comments::ProcessingStatus;

const ALL: u8 = 0;
const PENDING: u8 = 1;
const AWAITING: u8 = 2;
const ORDINARY: u8 = 3;

#[derive(Clone, Copy)]
pub(super) struct Round {
    pub(super) id: Uuid,
    pub(super) completed: bool,
    index: usize,
    filter: u8,
}

impl Round {
    fn at(review: &Review, index: usize) -> Self {
        let session = &review.sessions[index];
        Self {
            id: session.id,
            completed: session.completed_at.is_some(),
            index,
            filter: ALL,
        }
    }

    pub(super) fn selected(review: &Review, inputs: &PanelInputs) -> Option<Self> {
        if review.sessions.is_empty() {
            return None;
        }
        let active = || review.active_session().map(|session| session.id);
        let mut filter = inputs.review_filter;
        let selected = match inputs.reveal {
            // Document bubbles, new drafts and newly posted discussions should
            // navigate into the correct tab even from a filtered history view.
            CardReveal::ScrollTo(id) | CardReveal::Emphasize(id) => {
                if let Some(thread) = review.threads.iter().find(|t| t.id == id) {
                    let id = thread.session_id?;
                    if !matches_filter(filter, thread.processing_status()) {
                        filter = ALL;
                    }
                    id
                } else {
                    filter = ALL;
                    active()?
                }
            }
            _ if filter == ORDINARY => return None,
            _ => inputs.review_round.or_else(active)?,
        };
        let index = review.sessions.iter().position(|s| s.id == selected)?;
        let mut round = Self::at(review, index);
        if !round.completed {
            round.filter = filter;
        }
        Some(round)
    }

    pub(super) fn includes(self, status: ProcessingStatus) -> bool {
        matches_filter(self.filter, status)
    }

    pub(super) fn empty_label(self) -> &'static str {
        match self.filter {
            PENDING => i18n::t!("comments.no_pending"),
            AWAITING => i18n::t!("comments.no_awaiting"),
            _ if self.completed => i18n::t!("comments.empty_round"),
            _ => i18n::t!("comments.empty_active_round"),
        }
    }
}

fn matches_filter(filter: u8, status: ProcessingStatus) -> bool {
    use ProcessingStatus::*;
    match filter {
        PENDING => matches!(status, Pending | NeedsFollowUp),
        AWAITING => matches!(status, AwaitingReview),
        ALL => true,
        _ => false,
    }
}

impl Comments {
    pub(super) fn select_round(&mut self, round: Option<Round>) {
        self.review_round = round.map(|r| r.id);
        self.review_filter = round.map_or(ORDINARY, |r| r.filter);
    }
}

fn tab(id: &'static str, label: String, selected: bool, theme: &theme::Theme) -> Stateful<Div> {
    let hover = theme.toggle_background(selected, true).unwrap();
    div()
        .id(id)
        .debug_selector(move || id.into())
        .min_w_0()
        .truncate()
        .rounded(ui::u(4.))
        .px(ui::u(6.))
        .py(ui::u(3.))
        .text_size(ui::u(12.))
        .text_color(rgb(if selected { theme.accent } else { theme.muted }))
        .when_some(theme.toggle_background(selected, false), |el, color| {
            el.bg(color)
        })
        .hover(move |s| s.bg(hover))
        .cursor_pointer()
        .child(label)
}

impl Editor {
    fn switch_round(&mut self, round: Option<Round>, cx: &mut Context<Self>) {
        self.comments.select_round(round);
        self.comments.reveal = CardReveal::Idle;
        self.comments.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub(super) fn review_tabs(
        &self,
        round: Option<Round>,
        theme: &theme::Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let review = self.comments.session.review();
        let open = review
            .threads
            .iter()
            .filter(|t| t.session_id.is_none() && t.status == Status::Open)
            .count();
        let latest = Round::at(review, review.sessions.len() - 1);
        div()
            .flex()
            .min_w_0()
            .gap_1()
            .child(
                tab(
                    "review-tab",
                    i18n::t!("comments.ai_review").into(),
                    round.is_some(),
                    theme,
                )
                .on_click(cx.listener(move |e, _, _, cx| e.switch_round(Some(latest), cx))),
            )
            .child(
                tab(
                    "review-ordinary",
                    format!("{} ({open})", i18n::t!("comments.title")),
                    round.is_none(),
                    theme,
                )
                .on_click(cx.listener(|e, _, _, cx| e.switch_round(None, cx))),
            )
    }

    pub(super) fn review_controls(
        &self,
        round: Round,
        inputs: &PanelInputs,
        theme: &theme::Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let review = self.comments.session.review();
        let (mut pending, mut awaiting, mut resolved) = (0usize, 0usize, 0usize);
        for thread in review
            .threads
            .iter()
            .filter(|t| t.session_id == Some(round.id))
        {
            match thread.processing_status() {
                ProcessingStatus::Pending | ProcessingStatus::NeedsFollowUp => pending += 1,
                ProcessingStatus::AwaitingReview => awaiting += 1,
                ProcessingStatus::Resolved => resolved += 1,
            }
        }
        let total = pending + awaiting + resolved;
        let navigate = |id, icon, label, index: Option<usize>| {
            let target = index
                .filter(|&i| i < review.sessions.len())
                .map(|i| Round::at(review, i));
            ui::icon_button(id, icon, label, false, target.is_none(), theme).when_some(
                target,
                |el, target| {
                    el.on_click(cx.listener(move |e, _, _, cx| e.switch_round(Some(target), cx)))
                },
            )
        };
        let multiple = review.sessions.len() > 1;
        let filter = |id, label, value, count: usize| {
            tab(id, format!("{label} {count}"), round.filter == value, theme).on_click(cx.listener(
                move |e, _, _, cx| {
                    e.switch_round(
                        Some(Round {
                            filter: value,
                            ..round
                        }),
                        cx,
                    );
                },
            ))
        };
        let can_complete = total == resolved && inputs.writable && inputs.draft.is_none();
        div()
            .debug_selector(|| "review-controls".into())
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .pb_2()
            .border_b_1()
            .border_color(rgb(theme.border_variant))
            .text_size(ui::u(12.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when(multiple, |row| {
                                row.child(navigate(
                                    "review-previous",
                                    Icon::ChevronLeft,
                                    i18n::t!("comments.previous_round"),
                                    round.index.checked_sub(1),
                                ))
                            })
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(i18n::t!("comments.round", number = round.index + 1)),
                            )
                            .child(
                                ui::icon_button(
                                    "review-copy-id",
                                    Icon::Copy,
                                    i18n::t!("comments.copy_session"),
                                    false,
                                    false,
                                    theme,
                                )
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        round.id.to_string(),
                                    ))
                                }),
                            )
                            .when(multiple, |row| {
                                row.child(navigate(
                                    "review-next",
                                    Icon::ChevronRight,
                                    i18n::t!("comments.next_round"),
                                    Some(round.index + 1),
                                ))
                            }),
                    )
                    .child(self.review_diff_button(
                        "review-round-diff",
                        i18n::t!("comments.round_changes").into(),
                        round.id,
                        None,
                        theme,
                        cx,
                    )),
            )
            .when(!round.completed, |panel| {
                panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .child(filter("review-all", i18n::t!("comments.all"), ALL, total))
                        .child(filter(
                            "review-pending",
                            i18n::t!("comments.pending"),
                            PENDING,
                            pending,
                        ))
                        .child(filter(
                            "review-awaiting",
                            i18n::t!("comments.awaiting"),
                            AWAITING,
                            awaiting,
                        )),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .text_color(rgb(theme.muted))
                    .child(i18n::t!(
                        "comments.resolved_count",
                        resolved = resolved,
                        total = total
                    ))
                    .when(round.completed, |row| {
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(Icon::Lock.element(rgb(theme.muted).into()).size(ui::u(12.)))
                                .child(i18n::t!("comments.completed")),
                        )
                    })
                    .when(!round.completed, |row| {
                        row.child(
                            button("review-complete", i18n::t!("comments.complete"), theme)
                                .when(!can_complete, |el| {
                                    let reason = if inputs.draft.is_some() {
                                        i18n::t!("comments.finish_draft")
                                    } else if total != resolved {
                                        i18n::t!("comments.resolve_first")
                                    } else {
                                        i18n::t!("comments.not_ready")
                                    };
                                    el.opacity(0.5)
                                        .cursor_default()
                                        .tooltip(move |_, cx| ui::text_tooltip(reason, cx))
                                })
                                .when(can_complete, |el| {
                                    el.text_color(rgb(theme.accent)).on_click(cx.listener(
                                        move |e, _, _, cx| {
                                            e.comments.select_round(Some(round));
                                            e.write_comment(Change::Complete(round.id), cx);
                                        },
                                    ))
                                }),
                        )
                    }),
            )
    }

    fn review_diff_button(
        &self,
        id: impl Into<ElementId>,
        label: String,
        session: Uuid,
        change: Option<Uuid>,
        theme: &theme::Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        button(
            id,
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    Icon::CompareFiles
                        .element(rgb(theme.accent).into())
                        .size(ui::u(13.)),
                )
                .child(label),
            theme,
        )
        .text_color(rgb(theme.accent))
        .on_click(cx.listener(move |e, _, _, cx| {
            cx.stop_propagation();
            e.request_review_diff(session, change, cx);
        }))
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
        Some(div().flex().flex_wrap().mt_1().gap_1().children(
            message.change_ids.iter().enumerate().map(|(i, &change)| {
                let label = if message.change_ids.len() == 1 {
                    i18n::t!("comments.view_changes").into()
                } else {
                    i18n::t!("comments.view_change", number = i + 1)
                };
                self.review_diff_button(
                    format!("review-change-{}-{i}", message.id),
                    label,
                    session,
                    Some(change),
                    theme,
                    cx,
                )
            }),
        ))
    }

    pub(super) fn review_decisions(
        &self,
        thread: &Thread,
        index: usize,
        writable: bool,
        theme: &theme::Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        use ProcessingStatus::*;
        let id = thread.id;
        let status = thread.processing_status();
        let (label, color) = match status {
            Pending => (i18n::t!("comments.pending"), theme.muted),
            NeedsFollowUp => (i18n::t!("comments.needs_follow_up"), theme.warning),
            AwaitingReview => (i18n::t!("comments.awaiting"), theme.accent),
            Resolved => (i18n::t!("comments.resolved"), theme.tip),
        };
        let resolved = matches!(status, Resolved);
        let (action, next_status) = if resolved {
            (i18n::t!("comments.reopen"), Status::Open)
        } else {
            (i18n::t!("comments.resolve"), Status::Resolved)
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_1()
            .px_2()
            .pb_2()
            .text_size(ui::u(11.))
            .child(div().text_color(rgb(color)).child(label))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .when(!writable, |el| el.opacity(0.5))
                    .when(!resolved, |row| {
                        let label = if matches!(status, AwaitingReview) {
                            i18n::t!("comments.follow_up")
                        } else {
                            i18n::t!("comments.reply")
                        };
                        row.child(
                            button(format!("comment-reply-{index}"), label, theme).on_click(
                                cx.listener(move |e, _, window, cx| {
                                    cx.stop_propagation();
                                    if writable {
                                        e.begin_comment(Compose::Reply(id), cx);
                                        e.focus_comment_input(window, cx);
                                    }
                                }),
                            ),
                        )
                    })
                    .child(
                        button(format!("comment-status-{index}"), action, theme).on_click(
                            cx.listener(move |e, _, _, cx| {
                                cx.stop_propagation();
                                if writable {
                                    e.write_comment(Change::Status(id, next_status), cx);
                                }
                            }),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ALL, AWAITING, CardReveal, Change, Comment, PENDING, PanelInputs, ProcessingStatus, Round,
        Session, Uuid, matches_filter,
    };

    #[test]
    fn follow_ups_are_pending_and_only_all_includes_resolved() {
        use ProcessingStatus::*;
        for (status, pending, awaiting) in [
            (Pending, true, false),
            (NeedsFollowUp, true, false),
            (AwaitingReview, false, true),
            (Resolved, false, false),
        ] {
            assert!(matches_filter(ALL, status));
            assert_eq!(matches_filter(PENDING, status), pending);
            assert_eq!(matches_filter(AWAITING, status), awaiting);
        }
    }

    #[test]
    fn history_shows_all_and_document_reveal_overrides_the_current_tab() {
        let mut session = Session::default();
        let rope = text::Rope::from_str("abc");
        let old = Uuid::new_v4();
        let current = Uuid::new_v4();
        for change in [
            Change::Add(0..1, Comment::local("ordinary".into())),
            Change::Start(old),
            Change::Complete(old),
            Change::Start(current),
            Change::Add(1..2, Comment::local("request".into())),
        ] {
            let write = session.begin_write(change);
            session.finish_write(write.run(None, &rope)).unwrap();
        }
        let review = session.review();
        let mut inputs = PanelInputs {
            writable: true,
            has_selection: false,
            show_resolved: false,
            review_filter: AWAITING,
            review_round: None,
            draft: None,
            notice: None,
            reveal: CardReveal::Idle,
        };
        let active = Round::selected(review, &inputs).unwrap();
        assert_eq!(active.id, current);
        assert_eq!(active.filter, AWAITING);
        inputs.review_round = Some(old);
        let history = Round::selected(review, &inputs).unwrap();
        assert!(history.completed);
        assert_eq!(history.filter, ALL);
        inputs.reveal = CardReveal::Emphasize(review.threads[1].id);
        let revealed = Round::selected(review, &inputs).unwrap();
        assert_eq!(revealed.id, current);
        assert_eq!(revealed.filter, ALL);
        inputs.reveal = CardReveal::Emphasize(review.threads[0].id);
        assert!(Round::selected(review, &inputs).is_none());
    }
}
