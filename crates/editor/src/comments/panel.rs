use super::{bubbles::CardReveal, *};
use gpui::prelude::*;
use note_comments::{Binding, ProcessingStatus, Rows, Thread};
use review::{Counts, Menu};
pub(super) use review::{Popup, View};
use ui::Icon;

mod review;

fn message_header(
    message: &Comment,
    actions: Option<Div>,
    status: Option<ProcessingStatus>,
    theme: &theme::Theme,
) -> Div {
    let time = message.created_at.with_timezone(&chrono::Local);
    let author = message.author.trim_start_matches('@');
    let byline = if message.is_agent && !author.eq_ignore_ascii_case("agent") {
        format!("@{author} · {}", i18n::t!("comments.agent"))
    } else {
        format!("@{author}")
    };
    div()
        .flex()
        .items_center()
        .min_w_0()
        .min_h(ui::u(18.))
        .gap_1()
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .items_center()
                .gap(ui::u(6.))
                .overflow_hidden()
                .text_size(ui::u(11.))
                .text_color(rgb(theme.muted))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .rounded(ui::u(5.))
                        .px(ui::u(5.))
                        .bg(Hsla::from(rgb(theme.accent)).opacity(0.10))
                        .text_color(rgb(theme.accent))
                        .font_weight(FontWeight::MEDIUM)
                        .id("comment-author")
                        .when(message.is_agent, |tag| {
                            tag.tooltip(|_, cx| ui::text_tooltip(i18n::t!("comments.agent"), cx))
                        })
                        .child(byline),
                )
                .child(div().flex_none().child(time.format("%H:%M").to_string()))
                .when_some(status, |row, status| {
                    row.child(review::status_dot(status, theme))
                }),
        )
        .children(actions)
}

fn group(id: Uuid) -> SharedString {
    format!("comment-{id}").into()
}

/// Drafts and saved discussions have the same byline, excerpt and body slot.
/// Only a saved discussion has actions and a document navigation target.
fn card(
    id: Uuid,
    suffix: &str,
    header: Div,
    excerpt: Div,
    editing: bool,
    theme: &theme::Theme,
) -> Stateful<Div> {
    let card_id = format!("comment-card-{suffix}");
    let header_id = format!("comment-header-{suffix}");
    let excerpt_id = format!("comment-excerpt-{suffix}");
    div()
        .id(id)
        .debug_selector(move || card_id.clone())
        .group(group(id))
        .flex_none()
        .min_w_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(ui::u(6.))
        .border_1()
        .border_color(rgb(if editing {
            theme.panel_focused_border
        } else {
            theme.border
        }))
        .bg(rgb(theme.background))
        .child(
            header
                .debug_selector(move || header_id.clone())
                .px_2()
                .py_1()
                .bg(rgb(theme.outline_background)),
        )
        .child(
            div()
                .debug_selector(move || excerpt_id.clone())
                .mx_2()
                .mt_1()
                .pl_2()
                .border_l_2()
                .border_color(rgb(theme.quote_border))
                .text_size(ui::u(12.))
                .text_color(rgb(theme.muted))
                .child(excerpt),
        )
}

fn quote_row(text: String, binding: Binding, theme: &theme::Theme) -> Div {
    let hint = match binding {
        Binding::Attached | Binding::Deleted => None,
        Binding::Modified => Some((Icon::Info, theme.muted, i18n::t!("comments.modified"))),
        Binding::Loading => Some((Icon::Info, theme.muted, i18n::t!("common.loading"))),
        Binding::Ambiguous => Some((Icon::Warning, theme.warning, i18n::t!("comments.ambiguous"))),
        Binding::Orphaned => Some((Icon::Warning, theme.warning, i18n::t!("comments.orphaned"))),
    };
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .when(binding == Binding::Deleted, |text| text.line_through())
                .child(text),
        )
        .when_some(hint, |row, (icon, color, label)| {
            row.child(
                div()
                    .id("quote-hint")
                    .debug_selector(move || format!("comment-quote-{binding:?}"))
                    .flex_none()
                    .tooltip(move |_, cx| ui::text_tooltip(label, cx))
                    .child(icon.element(rgb(color).into()).size(ui::u(12.))),
            )
        })
}

#[derive(Clone, Copy)]
enum CardAccess {
    Writable,
    Disabled,
    History,
}

#[derive(Clone, Copy)]
enum CardAction {
    Compose(Compose),
    Delete(Delete),
    Status(Uuid, Status),
}

#[derive(Clone, PartialEq, Eq)]
struct PanelInputs {
    writable: bool,
    has_selection: bool,
    view: View,
    menu: Option<Menu>,
    draft: Option<(EntityId, Target)>,
    notice: Option<Arc<str>>,
    reveal: CardReveal,
}

impl Editor {
    fn panel_inputs(&self) -> PanelInputs {
        let c = &self.comments;
        PanelInputs {
            writable: self.can_write_comments(),
            has_selection: self.comment_selection_chars().is_some(),
            view: c.view,
            menu: c.menu.as_ref().map(|popup| popup.menu),
            draft: c.draft.as_ref().map(|d| (d.input.entity_id(), d.target)),
            notice: c.notice.clone(),
            reveal: c.reveal.state(),
        }
    }
}

/// A sibling of the document view, mounted only while this tab's dock is open.
/// The editor remains the owner of drafts and actions. GPUI can
/// reuse layout, hit targets and paint for an unchanged panel as a unit.
struct CommentPanel {
    editor: WeakEntity<Editor>,
    inputs: PanelInputs,
    rows: Option<Rows>,
    job: Option<Task<()>>,
}

impl CommentPanel {
    fn sync(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) -> bool {
        let e = editor.read(cx);
        let inputs = e.panel_inputs();
        let changed = self.inputs != inputs;
        self.inputs = inputs;
        if self.job.is_none()
            && !self
                .rows
                .as_ref()
                .is_some_and(|r| r.current(&e.comments.session))
        {
            let request = e
                .comments
                .session
                .row_request(e.buffer.rope(), self.rows.as_ref());
            #[cfg(any(test, feature = "test-support"))]
            e.comments
                .projected_lists
                .set(e.comments.projected_lists.get() + 1);
            let task = cx
                .background_executor()
                .spawn(async move { request.project() });
            self.job = Some(cx.spawn(async move |panel, cx| {
                let rows = task.await;
                panel.update(cx, |panel, cx| panel.finish(rows, cx)).ok();
            }));
        }
        changed
    }

    fn finish(&mut self, rows: Rows, cx: &mut Context<Self>) {
        self.job = None;
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let e = editor.read(cx);
        let mut redraw = false;
        if rows.current(&e.comments.session) {
            redraw = self
                .rows
                .as_ref()
                .is_none_or(|old| !old.same_contents(&rows))
                || e.comments.reveal.state().needs_layout();
            self.rows = Some(rows);
        }
        // Single flight: while busy, the live editor is our only pending input.
        // On completion capture its latest state, never a backlog of snapshots.
        if self.sync(&editor, cx) || redraw {
            cx.notify();
        }
    }
}

impl Render for CommentPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(editor) = self.editor.upgrade() else {
            return div().into_any_element();
        };
        self.sync(&editor, cx);
        editor.update(cx, |e, cx| {
            // Keep the last geometry during edits, but never apply indices to a
            // different sidecar (external reordering/deletion, tab reload).
            let rows = self
                .rows
                .as_ref()
                .filter(|r| r.matches_review(&e.comments.session));
            e.render_comment_rows(rows, &self.inputs, cx)
        })
    }
}

impl Editor {
    fn jump_to_comment(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_comment_navigation();
        let Some(Location::Attached(r)) = self.comments.session.locations().get(&id) else {
            return;
        };
        let rope = self.buffer.rope();
        let start = rope.byte_to_char(r.start);
        let end = rope.byte_to_char(r.end);
        self.code_language = None;
        let old = self.cursor;
        self.reveal_document_selection(start..end, cx);
        self.record_navigation(old, self.recovery_scroll(), true, cx);
        window.focus(&self.focus, cx);
    }

    fn message_actions(
        &self,
        t: &Thread,
        index: usize,
        reply: Option<usize>,
        access: CardAccess,
        theme: &theme::Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = MessageKey {
            thread: t.id,
            message: t.comments[reply.unwrap_or(0)].id,
        };
        let edit = CardAction::Compose(Compose::Edit(key));
        let message = &t.comments[reply.unwrap_or(0)];
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::u(1.))
            .children(self.review_change_links(t, message, theme, cx));
        // A completed session still offers its recorded diffs.
        let disabled = match access {
            CardAccess::History => return row,
            CardAccess::Disabled => true,
            CardAccess::Writable => false,
        };
        let action = |id: String, icon, label: &'static str, action: CardAction| {
            let checked = matches!(action, CardAction::Status(_, Status::Open));
            let hover = group(if reply.is_some() { key.message } else { t.id });
            div()
                .flex_none()
                .when(!checked, |slot| {
                    slot.invisible().group_hover(hover, |s| s.visible())
                })
                .child(
                    ui::subtle_icon_button(id, icon, label, checked, disabled, theme)
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |editor, _, window, cx| {
                            cx.stop_propagation();
                            if disabled {
                                return;
                            }
                            match action {
                                CardAction::Compose(compose) => {
                                    editor.begin_comment(compose, cx);
                                    editor.focus_comment_input(window, cx);
                                }
                                CardAction::Delete(delete) => {
                                    editor.confirm_delete_comment(delete, window, cx)
                                }
                                CardAction::Status(id, status) => {
                                    editor.write_comment(Change::Status(id, status), cx)
                                }
                            }
                        })),
                )
        };
        if let Some(n) = reply {
            if message.is_agent {
                return row;
            }
            row.child(action(
                format!("reply-edit-{index}-{n}"),
                Icon::Rename,
                i18n::t!("comments.edit_reply"),
                edit,
            ))
            .child(action(
                format!("reply-delete-{index}-{n}"),
                Icon::Trash,
                i18n::t!("comments.delete_reply"),
                CardAction::Delete(Delete::Reply(key)),
            ))
        } else {
            let resolved = t.status == Status::Resolved;
            let row = row
                .child(action(
                    format!("comment-reply-{index}"),
                    Icon::Reply,
                    if t.session_id.is_some()
                        && self.review().processing_status(t) == ProcessingStatus::AwaitingReview
                    {
                        i18n::t!("comments.follow_up")
                    } else {
                        i18n::t!("comments.reply")
                    },
                    CardAction::Compose(Compose::Reply(t.id)),
                ))
                .when(!message.is_agent, |row| {
                    row.child(action(
                        format!("comment-edit-{index}"),
                        Icon::Rename,
                        i18n::t!("comments.edit"),
                        edit,
                    ))
                })
                .child(action(
                    format!("comment-delete-{index}"),
                    Icon::Trash,
                    i18n::t!("comments.delete"),
                    CardAction::Delete(Delete::Thread(t.id)),
                ));
            row.child(
                action(
                    format!("comment-status-{index}"),
                    Icon::Check,
                    if resolved {
                        i18n::t!("comments.reopen")
                    } else {
                        i18n::t!("comments.resolve")
                    },
                    CardAction::Status(
                        t.id,
                        if resolved {
                            Status::Open
                        } else {
                            Status::Resolved
                        },
                    ),
                )
                .ml(ui::u(4.)),
            )
        }
    }

    fn message_body(
        &self,
        message: &Comment,
        draft: Option<&Draft>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(d) =
            draft.filter(|d| matches!(d.target, Target::Edit(k) if k.message == message.id))
        {
            self.comment_composer(d, cx).into_any_element()
        } else {
            div()
                .whitespace_normal()
                .child(message.body.clone())
                .into_any_element()
        }
    }

    fn thread_card(
        &self,
        t: &Thread,
        (index, binding, read_only): (usize, Binding, bool),
        draft: Option<&Draft>,
        inputs: &PanelInputs,
        theme: &theme::Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = t.id;
        let root = &t.comments[0];
        let access = if read_only {
            CardAccess::History
        } else if inputs.writable {
            CardAccess::Writable
        } else {
            CardAccess::Disabled
        };
        let actions = self.message_actions(t, index, None, access, theme, cx);
        // A resolved thread already has a persistent checkmark in the active session.
        let status = t
            .session_id
            .filter(|_| read_only || t.status != Status::Resolved)
            .map(|_| self.review().processing_status(t));
        let quote = quote_row(excerpt(&t.original_quote), binding, theme).when(
            !read_only && matches!(binding, Binding::Ambiguous | Binding::Orphaned),
            |quote| {
                quote.child(
                    ui::subtle_icon_button(
                        format!("comment-reattach-{index}"),
                        Icon::Link,
                        i18n::t!("comments.reattach"),
                        false,
                        !inputs.writable,
                        theme,
                    )
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |e, _, _, cx| {
                        cx.stop_propagation();
                        if !e.can_write_comments() {
                            return;
                        }
                        match e.comment_selection() {
                            Ok(r) => e.write_comment(Change::Reattach(id, r), cx),
                            Err(reason) => {
                                e.comments.notice = Some(reason.into());
                                cx.notify();
                            }
                        }
                    })),
                )
            },
        );
        let hover_border = Hsla::from(rgb(theme.panel_focused_border)).opacity(0.5);
        let revealed =
            matches!(inputs.reveal, CardReveal::Highlighted { thread, .. } if thread == id);
        let reply_row = || {
            div()
                .border_t_1()
                .border_color(rgb(theme.border_variant))
                .px_2()
                .py_2()
                .flex()
                .flex_col()
                .gap_1()
        };
        card(
            id,
            &index.to_string(),
            message_header(root, Some(actions), status, theme),
            quote,
            draft.is_some() || revealed,
            theme,
        )
        .when(revealed, |c| c.bg(rgb(theme.outline_selected)))
        .when(draft.is_none() && !revealed, |c| {
            c.hover(move |s| s.border_color(hover_border))
        })
        .when(binding.attached(), |c| {
            c.cursor_pointer()
                .on_click(cx.listener(move |e, _, w, cx| e.jump_to_comment(id, w, cx)))
        })
        .child(
            div()
                .p_2()
                .when(revealed, |body| {
                    body.debug_selector(move || format!("comment-revealed-{index}"))
                })
                .child(self.message_body(root, draft, cx)),
        )
        .children(t.comments.iter().enumerate().skip(1).map(|(n, msg)| {
            let actions = self.message_actions(t, index, Some(n), access, theme, cx);
            reply_row()
                .id(msg.id)
                .group(group(msg.id))
                .debug_selector(move || format!("comment-reply-row-{index}-{n}"))
                .child(message_header(msg, Some(actions), None, theme))
                .child(self.message_body(msg, draft, cx))
        }))
        .when_some(
            draft.filter(|d| matches!(d.target, Target::Reply(_))),
            |c, d| {
                c.child(
                    reply_row()
                        .child(message_header(&d.message, None, None, theme))
                        .child(self.comment_composer(d, cx)),
                )
            },
        )
    }

    fn comment_composer(&self, draft: &Draft, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("comment-composer")
            .debug_selector(|| "comment-composer".into())
            .cursor_text()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .debug_selector(|| "comment-input".into())
                    .w_full()
                    .child(draft.input.clone()),
            )
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|e, key: &KeyDownEvent, w, cx| {
                let k = &key.keystroke;
                if k.key == "enter"
                    && k.modifiers.number_of_modifiers() == 1
                    && (k.modifiers.control || cfg!(target_os = "macos") && k.modifiers.platform)
                {
                    e.post_comment(cx);
                    cx.stop_propagation();
                } else if k.key == "escape" && k.modifiers.number_of_modifiers() == 0 {
                    if !e.comments.writing() {
                        e.comments.draft = None;
                        w.focus(&e.focus, cx);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
            }))
    }

    pub fn comments_panel(
        &self,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editor = cx.entity();
        let panel = window.use_keyed_state(("comment-panel", editor.entity_id()), cx, |_, cx| {
            cx.observe(&editor, |panel: &mut CommentPanel, editor, cx| {
                if panel.sync(&editor, cx) {
                    cx.notify();
                }
            })
            .detach();
            CommentPanel {
                editor: editor.downgrade(),
                inputs: self.panel_inputs(),
                rows: None,
                job: None,
            }
        });
        panel
            .cached(StyleRefinement::default().w(width).h_full())
            .into_any_element()
    }

    fn render_comment_rows(
        &self,
        projection: Option<&Rows>,
        inputs: &PanelInputs,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        #[cfg(any(test, feature = "test-support"))]
        self.comments
            .panel_builds
            .set(self.comments.panel_builds.get() + 1);
        let theme = theme::theme(cx);
        let review = self.comments.session.review();
        let view = inputs.view.selected(review, inputs.reveal);
        let read_only = view.history.is_some();
        let active = review.active_session().map(|s| s.id);
        let mut counts = Counts::default();
        // A new sidecar can arrive a frame before its sorted rows. Never
        // briefly offer completion or show zero counts while sorting.
        if projection.is_none() {
            for thread in &review.threads {
                if view.contains(thread, active) {
                    counts.add(
                        review.processing_status(thread),
                        thread.session_id.is_some(),
                    );
                }
            }
        }
        // A history visit must neither display an active composer in a locked
        // session nor discard it. The draft remains owned by this tab's editor.
        let mut unhosted = self.comments.draft.as_ref().filter(|_| !read_only);
        let threads = &review.threads;
        let (mut visible, mut scroll_row) = (0, None);
        let mut list = div().flex_1().min_h_0().flex().flex_col().gap_2().p_2();
        for &(index, binding) in projection.map_or(&[][..], Rows::order) {
            let thread = &threads[index];
            if !view.contains(thread, active) {
                continue;
            }
            let composing = unhosted.filter(|d| d.belongs_to(thread));
            let status = review.processing_status(thread);
            counts.add(status, thread.session_id.is_some());
            if !view.filter.includes(status) && composing.is_none() {
                continue;
            }
            if inputs.reveal == CardReveal::ScrollTo(thread.id)
                || (inputs.reveal == CardReveal::Emphasize(thread.id)
                    && thread.status == Status::Open
                    && binding.attached())
            {
                scroll_row = Some(visible);
            }
            visible += 1;
            if composing.is_some() {
                unhosted = None;
            }
            list = list.child(self.thread_card(
                thread,
                (index, binding, read_only),
                composing,
                inputs,
                &theme,
                cx,
            ));
        }
        if let Some(draft) = unhosted
            && inputs.reveal == CardReveal::ScrollTo(draft.message.id)
        {
            scroll_row = Some(visible);
        }
        if visible == 0 && unhosted.is_none() {
            list = list.child(
                div()
                    .text_color(rgb(theme.muted))
                    .child(if projection.is_none() {
                        i18n::t!("common.loading")
                    } else {
                        view.empty_label()
                    }),
            );
        }
        #[cfg(feature = "benchmarks")]
        self.comments.rendered_row_count.set(
            projection
                .filter(|p| p.current(&self.comments.session))
                .map(|_| visible),
        );
        if inputs.reveal.needs_layout()
            && let Some(rows) = projection.filter(|p| p.current(&self.comments.session))
        {
            let rows = rows.clone();
            let expected = inputs.clone();
            let editor = cx.weak_entity();
            list = list.on_children_prepainted(move |_, window, cx| {
                let (editor, rows, expected) = (editor.clone(), rows.clone(), expected.clone());
                window.defer(cx, move |_, cx| {
                    editor
                        .update(cx, |e, cx| {
                            if rows.current(&e.comments.session) && e.panel_inputs() == expected {
                                e.comments.view = view;
                                e.finish_comment_reveal(expected.reveal, scroll_row, cx);
                            }
                        })
                        .ok();
                });
            });
        }
        // A new discussion joins the document-ordered list only after saving.
        // Also keep a draft accessible if an external writer removes its parent.
        if let Some(d) = unhosted {
            list = list.child(
                card(
                    d.message.id,
                    "draft",
                    message_header(&d.message, None, None, &theme),
                    quote_row(d.quote.clone(), Binding::Attached, &theme),
                    true,
                    &theme,
                )
                .mt_auto()
                .child(div().p_2().child(self.comment_composer(d, cx))),
            );
        }
        ui::panel(&theme, theme.outline_background, cx)
            .id("comments-card")
            .debug_selector(|| "comments-card".into())
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .text_size(ui::u(13.))
            .text_color(rgb(theme.text))
            .relative()
            .child(self.comments_header(view, counts, inputs, &theme, cx))
            .child(
                list.id("comment-threads")
                    .track_scroll(&self.comments.scroll)
                    .overflow_y_scroll(),
            )
            .children(inputs.notice.as_ref().map(|notice| {
                div()
                    .debug_selector(|| "comments-notice".into())
                    .p_2()
                    .text_color(rgb(theme.warning))
                    .child(notice.to_string())
            }))
            .children(self.comments_menu(view, counts, inputs, &theme, cx))
            .into_any_element()
    }
}
