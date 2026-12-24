//! Route local review commands only to an existing, uniquely owned Markdown buffer.
//! The CLI never supplies a destination for a write or controls human acceptance.
use super::*;
use crate::local_history::round::Delta;
use crate::local_history::{
    Store,
    review::{Receipt, ReviewChange},
};
use crate::review_protocol::{
    AddRequest, EditRequest, ReplyRequest, ReviewRequest as Request, ReviewTarget,
};
use editor::ReviewEdit;
use note_comments::{Change, Comment, Status, Uuid};
use serde::Serialize;
use serde_json::{Value, json};
use std::ops::Range;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Kept inside the GUI, never supplied by the CLI.
#[derive(PartialEq)]
pub struct ReviewOwner {
    editor: WeakEntity<Editor>,
    path: PathBuf,
}

fn fingerprint(payload: impl Serialize) -> Result<[u8; 32], String> {
    use sha2::{Digest, Sha256};
    Ok(Sha256::digest(serde_json::to_vec(&payload).map_err(|e| e.to_string())?).into())
}

fn validate_writer(request: Uuid, author: &str) -> Result<(), String> {
    if request.is_nil() {
        return Err("missing_request_id".into());
    }
    if author.trim().is_empty() || author.len() > 1024 {
        return Err("invalid_author".into());
    }
    Ok(())
}

fn revision(snapshot: &text::Snapshot) -> String {
    note_comments::fingerprint(&snapshot.rope)
}

fn failure(error: impl ToString) -> Value {
    json!({"success":false,"error":error.to_string()})
}

fn next_command(session: Uuid, ready_round: Option<Uuid>) -> String {
    match ready_round {
        Some(round) => format!(
            "{} review finish-round {session} --round {round}",
            ui::cli_hint()
        ),
        None => format!("{} review resume {session}", ui::cli_hint()),
    }
}

impl Workspace {
    pub(super) fn finish_review_round(
        &mut self,
        editor: &Entity<Editor>,
        session_id: Uuid,
        round_id: Uuid,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(ToOwned::to_owned) else {
            return;
        };
        let editor = editor.downgrade();
        let request = Request::FinishRound {
            session_id,
            round_id,
        };
        cx.spawn(async move |workspace, cx| {
            if let Err(error) = request
                .run(&workspace, editor, path, Arc::default(), cx)
                .await
            {
                workspace
                    .update(cx, |w, cx| {
                        let message = if error == "document_busy" {
                            i18n::Message::new("comments.not_ready")
                        } else {
                            i18n::Message::new("timeline.failed").arg("error", error)
                        };
                        w.show_transient_notice(message, cx);
                    })
                    .ok();
            }
        })
        .detach();
    }

    pub(super) fn submit_review(
        &mut self,
        editor: Entity<Editor>,
        session: Uuid,
        cx: &mut Context<Self>,
    ) {
        let e = editor.read(cx);
        let Some(active) = e
            .review()
            .active_session()
            .filter(|s| s.id == session && s.processing().is_none())
        else {
            return;
        };
        if !e.review_ready() || e.has_comment_draft(cx) {
            return;
        }
        let (Some(path), Some(snapshot)) = (e.path().map(ToOwned::to_owned), e.markdown_snapshot())
        else {
            return;
        };
        // The history job runs before the sidecar enters Writing. Ignore a
        // second click in that window rather than staging two submissions.
        if !self.timeline.submitting.insert(session) {
            return;
        }
        let number = active.rounds.len() + 1;
        let review = e.review().clone();
        let round = Uuid::new_v4();
        let revision = snapshot.revision;
        let target = path.clone();
        let task = self.timeline.enqueue(move |store| {
            store.begin_round(&target, session, round, number, &snapshot.rope.to_string())
        });
        let editor = editor.downgrade();
        cx.spawn(async move |workspace, cx| {
            let result = task.await;
            let mut submitted = false;
            if result.is_ok() {
                let write = editor
                    .update(cx, |e, cx| {
                        (e.review_ready()
                            && e.path() == Some(&path)
                            && e.review() == &review
                            && !e.has_comment_draft(cx)
                            && e.markdown_snapshot()
                                .is_some_and(|s| s.revision == revision))
                        .then(|| e.submit_comment(Change::Submit(session, round), true, cx))
                    })
                    .ok()
                    .flatten();
                if let Some(write) = write {
                    submitted = write.await.is_ok();
                }
            }
            workspace
                .update(cx, |w, cx| {
                    w.timeline.submitting.remove(&session);
                    if let Err(err) = result {
                        w.history_error(err, cx);
                    } else if !submitted {
                        w.write_history(move |store| store.sync_reviews(&path), cx);
                        w.show_transient_notice(i18n::Message::new("comments.not_ready"), cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    pub fn review_owner(
        &self,
        target: &ReviewTarget,
        cx: &App,
    ) -> Result<Option<ReviewOwner>, &'static str> {
        let mut matches = self.tabs.iter().filter_map(|tab| {
            let editor = tab.editor.text()?;
            let e = editor.read(cx);
            let path = tab.path(cx)?;
            if DocumentKind::for_path(path) != DocumentKind::Markdown {
                return None;
            }
            let found = match target {
                ReviewTarget::File { path: target } => target == path,
                ReviewTarget::Session { session_id } => {
                    e.review().sessions.iter().any(|s| s.id == *session_id)
                }
            };
            found.then(|| ReviewOwner {
                editor: editor.downgrade(),
                path: path.to_owned(),
            })
        });
        let first = matches.next();
        if matches.next().is_some() {
            return Err("ambiguous_owner");
        }
        Ok(first)
    }

    pub fn review_request(
        &mut self,
        req: Request,
        expected: Option<ReviewOwner>,
        cancelled: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Task<Value> {
        let owner = match self.review_owner(&req.target(), cx) {
            Ok(Some(owner)) => owner,
            Ok(None) => return Task::ready(failure("document_not_open")),
            Err(error) => return Task::ready(failure(error)),
        };
        if expected.is_some_and(|expected| expected != owner) {
            return Task::ready(failure("document_changed"));
        }
        cx.spawn(async move |workspace, cx| {
            match req
                .run(&workspace, owner.editor, owner.path, cancelled, cx)
                .await
            {
                Ok(mut out) => {
                    out["success"] = true.into();
                    out
                }
                Err(error) => failure(error),
            }
        })
    }
}

async fn history_job<T: Send + 'static>(
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    job: impl FnOnce(&Store) -> std::io::Result<T> + Send + 'static,
) -> Result<T, String> {
    workspace
        .update(cx, |w, _| w.timeline.enqueue(job))
        .map_err(|_| "document_closed")?
        .await
        .map_err(|e| e.to_string())
}

impl AddRequest {
    fn selection(&self, text: &str) -> Result<Range<usize>, String> {
        if self.quote.is_empty() || self.quote.len() > note_comments::MAX_QUOTE_BYTES {
            return Err("invalid_quote".into());
        }
        // Include overlapping occurrences. Picking the first would silently
        // attach a discussion to the wrong paragraph in a repeated section.
        let mut matches = text
            .match_indices(self.quote.chars().next().unwrap())
            .filter_map(|(i, _)| {
                let end = i + self.quote.len();
                (text[i..].starts_with(&self.quote)
                    && text[..i].ends_with(&self.prefix)
                    && text[end..].starts_with(&self.suffix))
                .then_some(i..end)
            });
        let range = matches.next().ok_or("target_missing")?;
        if matches.next().is_some() {
            return Err("ambiguous_target".into());
        }
        Ok(range)
    }
}

fn validate_thread(
    e: &Editor,
    session: Uuid,
    round_id: Uuid,
    id: Uuid,
    revision: u64,
) -> Result<(), String> {
    let thread = e
        .review()
        .threads
        .iter()
        .find(|t| t.id == id && t.session_id == Some(session))
        .ok_or("thread_not_found")?;
    if thread.status == Status::Resolved {
        return Err("thread_resolved".into());
    }
    if thread.request_revision != revision {
        return Err("request_revision_conflict".into());
    }
    let round = e
        .review()
        .processing()
        .filter(|r| r.id == round_id)
        .ok_or("round_not_processing")?;
    if !round.pending(thread) {
        return Err("request_not_pending".into());
    }
    Ok(())
}

impl Request {
    fn list(
        &self,
        e: &Editor,
        snapshot: &text::Snapshot,
        current: &note_comments::ReviewSession,
    ) -> Value {
        let session = current.id;
        let resume = matches!(self, Self::Resume { .. });
        let status_only = matches!(self, Self::Status { .. });
        let pending = resume || matches!(self, Self::List { pending: true, .. });
        let round = current.processing();
        let completed = current.completed_at.is_some();
        let mut result = json!({"session_id":session,"completed":completed,"waiting":!completed&&round.is_none(),
            "state":if completed {"completed"}else if round.is_some(){"processing"}else{"reviewing"},
            "round_number":current.rounds.len(),"round_id":round.map(|r|r.id)});
        let mut ready_round = None;
        if let Some(round) = round {
            let outstanding = e.review().outstanding(round);
            result["outstanding"] = json!(outstanding);
            result["submitted"] = json!(round.requests.len());
            ready_round = (outstanding == 0).then_some(round.id);
        }
        if !completed {
            result["next_command"] = next_command(session, ready_round).into();
        }
        if resume {
            if round.is_none() {
                result["status"] = result["state"].clone();
                return result;
            }
            result["status"] = "submitted".into();
        }
        let mut open = 0;
        let mut total = 0;
        let mut threads = Vec::new();
        for t in e
            .review()
            .threads
            .iter()
            .filter(|t| t.session_id == Some(session))
        {
            total += 1;
            if t.status == Status::Open {
                open += 1;
            }
            if status_only || (pending && !round.is_some_and(|r| r.pending(t))) {
                continue;
            }
            let quote = e
                .review_location(t.id)
                .and_then(|r| snapshot.rope.get_byte_slice(r))
                .map(|s| s.to_string());
            let mut thread = json!({
                "id": t.id, "thread_id": t.id, "status": t.status, "request_revision": t.request_revision,
                "processing_status": e.review().processing_status(t),
                "original_quote": t.original_quote, "current_quote": quote, "comments": t.comments
            });
            if resume {
                thread["quote"] = quote.into();
            }
            threads.push(thread);
        }
        result["total"] = total.into();
        result["open"] = open.into();
        if status_only {
            result["rounds"]=current.rounds.iter().enumerate().map(|(i,r)|json!({
                "round_id":r.id,"round_number":i+1,"submitted_at":r.submitted_at,
                "finished_at":r.finished_at,"after_version_id":r.after_version_id,"submitted":r.requests.len()
            })).collect::<Vec<_>>().into();
        } else {
            result["document_revision"] = revision(snapshot).into();
            result["threads"] = threads.into();
        }
        result
    }

    fn apply(
        self,
        e: &mut Editor,
        path: &std::path::Path,
        history: Prepared,
        cx: &mut Context<Editor>,
    ) -> Result<Outcome, String> {
        if e.path() != Some(path) || !e.review_ready() {
            return Err("document_busy".to_owned());
        }
        let before = e.markdown_snapshot().ok_or("document_busy")?;
        let active = e.review().active_session().map(|s| s.id);
        if matches!(self, Self::Start { .. }) {
            if let Some(id) = active {
                let ready_round = e
                    .review()
                    .processing()
                    .filter(|r| e.review().outstanding(r) == 0)
                    .map(|r| r.id);
                e.show_active_review(cx);
                return Ok(Outcome::Done(
                    json!({"session_id":id,"path":path,"reused":true,"next_command":next_command(id, ready_round)}),
                ));
            }
            let id = Uuid::new_v4();
            let write = e.submit_comment(Change::Start(id), true, cx);
            return Ok(Outcome::Start { id, before, write });
        }
        let ReviewTarget::Session {
            session_id: session,
        } = self.target()
        else {
            return Err("invalid_target".into());
        };
        let current = e
            .review()
            .sessions
            .iter()
            .find(|s| s.id == session)
            .ok_or("session_not_found")?;
        match self {
            Self::List { .. } | Self::Resume { .. } | Self::Status { .. } => {
                Ok(Outcome::Done(self.list(e, &before, current)))
            }
            Self::Read { .. } => Ok(Outcome::Done(
                json!({"path":path,"text":before.rope.to_string(),"document_revision":revision(&before),"saved":!e.is_dirty()}),
            )),
            Self::Changes { .. } => Ok(Outcome::Done(json!({"changes":history.changes}))),
            Self::FinishRound {
                round_id: round, ..
            } => {
                let r = current
                    .rounds
                    .iter()
                    .find(|r| r.id == round)
                    .ok_or("round_not_found")?;
                if let Some(id) = r.after_version_id {
                    return Ok(Outcome::Done(
                        json!({"session_id":session,"round_id":round,"after_version_id":id,"reused":true}),
                    ));
                }
                if e.review().outstanding(r) > 0 {
                    return Err("unanswered_requests".into());
                }
                Ok(Outcome::Finish {
                    session,
                    round,
                    before,
                })
            }
            Self::Start { .. } => Err("invalid_target".into()),
            _ if active != Some(session) => Err("session_closed".into()),
            Self::Reply(reply) => reply.apply(e, history.changes, cx),
            Self::Add(add) => add.apply(e, &before, cx),
            Self::Edit(edit) => edit.apply(e, before, history, cx),
        }
    }
}

impl AddRequest {
    fn apply(
        self,
        e: &mut Editor,
        before: &text::Snapshot,
        cx: &mut Context<Editor>,
    ) -> Result<Outcome, String> {
        let request = self.request_id;
        validate_writer(request, &self.author)?;
        if let Some(t) = e
            .review()
            .threads
            .iter()
            .find(|t| t.comments.iter().any(|m| m.id == request))
        {
            let m = &t.comments[0];
            if t.session_id != Some(self.session_id)
                || !m.is_agent
                || m.id != request
                || m.body != self.body
                || m.author != self.author
                || t.original_quote != self.quote
            {
                return Err("request_id_conflict".into());
            }
            return Ok(Outcome::Done(
                json!({"thread_id":t.id,"message_id":request,"reused":true}),
            ));
        }
        if self.document_revision != revision(before) {
            return Err("revision_conflict".into());
        }
        let selection = self.selection(&before.rope.to_string())?;
        let mut message = Comment::local(self.body);
        message.id = request;
        message.author = self.author;
        message.is_agent = true;
        Ok(Outcome::Posted(e.submit_comment(
            Change::Add(selection, message),
            true,
            cx,
        )))
    }
}

impl EditRequest {
    fn apply(
        self,
        e: &mut Editor,
        before: text::Snapshot,
        history: Prepared,
        cx: &mut Context<Editor>,
    ) -> Result<Outcome, String> {
        let Self {
            session_id: session,
            round_id: round,
            request_id: request,
            author,
            document_revision,
            edits,
        } = self;
        validate_writer(request, &author)?;
        let previous = history.previous;
        if !previous.is_empty() {
            return Ok(Outcome::Done(
                json!({"change_id":previous[0],"change_ids":previous,"reused":true,"document_revision":revision(&before),"saved":!e.is_dirty()}),
            ));
        }
        if e.review()
            .threads
            .iter()
            .any(|t| t.comments.iter().any(|m| m.id == request))
        {
            return Err("request_id_conflict".into());
        }
        if document_revision != revision(&before) {
            return Err("revision_conflict".into());
        }
        let applied_edits = edits.len();
        if applied_edits == 0 {
            return Err("empty_edits".into());
        }
        let mut groups: Vec<(Uuid, u64, Vec<ReviewEdit>)> = vec![];
        for edit in edits {
            let id = edit.thread_id;
            let version = edit.request_revision;
            validate_thread(e, session, round, id, version)?;
            if groups.last().is_none_or(|g| g.0 != id) {
                groups.push((id, version, vec![]));
            }
            groups.last_mut().unwrap().2.push(ReviewEdit {
                old_text: edit.old_text,
                new_text: edit.new_text,
            });
        }
        if !e.review_baseline_current() {
            e.refresh_comments(cx);
            return Err("comments_changed".into());
        }
        let refs = groups
            .iter()
            .map(|(id, _, edits)| (*id, edits.as_slice()))
            .collect::<Vec<_>>();
        let patches = e.apply_review_batch(&refs, cx)?;
        let after = e
            .markdown_snapshot()
            .expect("editing a ready Markdown document");
        let deltas = groups
            .into_iter()
            .zip(patches)
            .map(|((thread, version, _), patches)| Delta {
                id: Uuid::new_v4(),
                gap: None,
                patches,
                receipt: Receipt {
                    session,
                    thread,
                    request,
                    author: author.clone(),
                    revision: version,
                    fingerprint: history.fingerprint,
                },
            })
            .collect();
        Ok(Outcome::Edited {
            round,
            applied_edits,
            deltas,
            before,
            after,
            saved: !e.is_dirty(),
        })
    }
}

impl ReplyRequest {
    fn apply(
        self,
        e: &mut Editor,
        changes: Vec<ReviewChange>,
        cx: &mut Context<Editor>,
    ) -> Result<Outcome, String> {
        let Self {
            session_id: session,
            round_id: round,
            request_id: request,
            author,
            replies: inputs,
        } = self;
        validate_writer(request, &author)?;
        let mut replies = Vec::new();
        for input in inputs {
            let thread = input.thread_id;
            let ids = changes
                .iter()
                .filter(|r| r.thread_id == thread && r.round_id == round)
                .map(|r| r.change_id)
                .collect::<Vec<_>>();
            if input.change_ids.iter().any(|id| !ids.contains(id)) {
                return Err("change_not_found".into());
            }
            let mut message = Comment::local(input.body);
            message.id = if replies.is_empty() {
                request
            } else {
                Uuid::new_v4()
            };
            message.author = author.clone();
            message.is_agent = true;
            message.reply_revision = Some(input.request_revision);
            message.change_ids = if input.change_ids.is_empty() {
                ids
            } else {
                input.change_ids
            };
            replies.push((thread, message));
        }
        // Bind retries to the complete ordered batch, including the round.
        let payload: Vec<_> = replies
            .iter()
            .map(|(id, m)| (id, &m.body, m.reply_revision, &m.change_ids))
            .collect();
        let fingerprint = fingerprint((round, author, payload))?;
        if let Some(t) = e
            .review()
            .threads
            .iter()
            .find(|t| t.comments.iter().any(|m| m.id == request))
        {
            if t.session_id != Some(session)
                || !e
                    .review()
                    .sessions
                    .iter()
                    .filter(|s| s.id == session)
                    .flat_map(|s| &s.rounds)
                    .filter(|r| r.id == round)
                    .flat_map(|r| &r.requests)
                    .any(|q| q.reply_id == Some(request) && q.fingerprint == Some(fingerprint))
            {
                return Err("request_id_conflict".into());
            }
            return Ok(Outcome::Done(
                json!({"thread_id":t.id,"message_id":request,"reused":true}),
            ));
        }
        for (id, m) in &replies {
            validate_thread(e, session, round, *id, m.reply_revision.unwrap())?;
        }
        Ok(Outcome::Posted(e.submit_comment(
            Change::Respond(round, replies, fingerprint),
            true,
            cx,
        )))
    }
}

#[derive(Default)]
struct Prepared {
    changes: Vec<ReviewChange>,
    previous: Vec<Uuid>,
    fingerprint: [u8; 32],
}

impl Request {
    async fn run(
        self,
        workspace: &WeakEntity<Workspace>,
        editor: WeakEntity<Editor>,
        path: PathBuf,
        cancelled: Arc<AtomicBool>,
        cx: &mut AsyncApp,
    ) -> Result<Value, String> {
        let closed = |_| "document_closed".to_owned();
        // All I/O precedes the final in-memory validation and transaction.
        let mut history = Prepared::default();
        match &self {
            Self::Edit(edit) => {
                let digest = fingerprint(edit)?;
                let (session, round, key) = (edit.session_id, edit.round_id, edit.request_id);
                let target = path.clone();
                history.fingerprint = digest;
                history.previous = history_job(workspace, cx, move |store| {
                    store.previous_edits(&target, session, round, key, digest)
                })
                .await?;
            }
            Self::Changes { session_id } | Self::Reply(ReplyRequest { session_id, .. }) => {
                let session = *session_id;
                let target = path.clone();
                history.changes = history_job(workspace, cx, move |store| {
                    store.review_changes(&target, session)
                })
                .await?;
            }
            _ => {}
        }
        // Once apply starts, finish the transaction and its history write even
        // if the CLI disappears. Preparation above may have awaited disk I/O.
        if cancelled.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let outcome = editor
            .update(cx, |e, cx| self.apply(e, &path, history, cx))
            .map_err(closed)??;
        match outcome {
            Outcome::Done(out) => Ok(out),
            Outcome::Posted(write) => {
                let key = write.await?.ok_or("post_failed")?;
                Ok(json!({"thread_id":key.thread,"message_id":key.message}))
            }
            Outcome::Start { id, before, write } => {
                write.await?;
                editor
                    .update(cx, |e, cx| e.show_active_review(cx))
                    .map_err(closed)?;
                let mut out = json!({"session_id":id,"path":path,"reused":false,"next_command":next_command(id, None)});
                match history_job(workspace, cx, move |store| {
                    store.begin_session(&path, id, &before.rope.to_string())
                })
                .await
                {
                    Ok(()) => {
                        workspace.update(cx, |w, cx| w.load_timeline(cx)).ok();
                    }
                    Err(err) => out["history_error"] = err.into(),
                }
                Ok(out)
            }
            Outcome::Finish {
                session,
                round,
                before,
            } => {
                let target = path.clone();
                let version = history_job(workspace, cx, move |store| {
                    store.finish_round(&target, session, round, &before.rope.to_string())
                })
                .await?;
                let write = editor
                    .update(cx, |e, cx| {
                        if e.path() != Some(&path) || !e.review_ready() {
                            return Err("document_busy");
                        }
                        Ok(e.submit_comment(Change::FinishRound(round, version), true, cx))
                    })
                    .map_err(closed)??;
                write.await?;
                workspace.update(cx, |w, cx| w.load_timeline(cx)).ok();
                Ok(
                    json!({"session_id":session,"round_id":round,"after_version_id":version,"reused":false}),
                )
            }
            Outcome::Edited {
                deltas,
                before,
                after,
                saved,
                round,
                applied_edits,
            } => {
                let ids: Vec<_> = deltas.iter().map(|d| d.id).collect();
                let rows: Vec<_> = deltas
                    .iter()
                    .map(|d| json!({"thread_id":d.receipt.thread,"change_id":d.id}))
                    .collect();
                let mut out = json!({"document_revision":revision(&after),"saved":saved,"applied_edits":applied_edits});
                match history_job(workspace, cx, move |store| {
                    store.append_deltas(
                        &path,
                        round,
                        &before.rope.to_string(),
                        &after.rope.to_string(),
                        deltas,
                    )
                })
                .await
                {
                    Ok(()) => {
                        out["change_id"] = json!(ids[0]);
                        out["change_ids"] = json!(ids);
                        out["changes"] = rows.into();
                    }
                    Err(err) => out["history_error"] = err.into(),
                }
                Ok(out)
            }
        }
    }
}
type Write = Task<Result<Option<note_comments::MessageKey>, String>>;

enum Outcome {
    Done(Value),
    Posted(Write),
    Start {
        id: Uuid,
        before: text::Snapshot,
        write: Write,
    },
    Finish {
        session: Uuid,
        round: Uuid,
        before: text::Snapshot,
    },
    Edited {
        round: Uuid,
        applied_edits: usize,
        deltas: Vec<Delta>,
        before: text::Snapshot,
        after: text::Snapshot,
        saved: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::{AddRequest, Change, Request, Store, Uuid, Value, Workspace, json};
    use crate::comments_tests::{click, hover};
    use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
    use std::sync::{Arc, atomic::AtomicBool};

    #[test]
    fn quoted_selection_needs_unambiguous_context() {
        let mut req = AddRequest {
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
            author: "Agent".into(),
            document_revision: String::new(),
            quote: "重试".into(),
            prefix: String::new(),
            suffix: String::new(),
            body: "请修改".into(),
        };
        let text = "请求超时重试，失败重试";
        assert_eq!(req.selection(text).unwrap_err(), "ambiguous_target");
        req.prefix = "失败".into();
        assert_eq!(req.selection(text).unwrap(), text.len() - 6..text.len());
        req.quote = "未找到".into();
        assert_eq!(req.selection(text).unwrap_err(), "target_missing");
        req.prefix.clear();
        req.quote = "aa".into();
        assert_eq!(req.selection("aaa").unwrap_err(), "ambiguous_target");
    }

    fn call(w: &Entity<Workspace>, v: &mut VisualTestContext, r: Value) -> Value {
        let request: Request = serde_json::from_value(r).unwrap();
        let task = w.update(v, |w, cx| {
            w.review_request(request, None, Arc::default(), cx)
        });
        let result = v.foreground_executor().block_test(task);
        v.run_until_parked();
        result
    }

    #[gpui::test]
    fn rejected_requests_do_not_start_a_review(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("review.md");
        let other = dir.path().join("other.md");
        for file in [&path, &other] {
            std::fs::write(file, "text").unwrap();
        }
        cx.update(theme::init);
        let (w, v) = cx
            .add_window_view(|win, cx| Workspace::new(vec![path.clone(), other.clone()], win, cx));
        v.run_until_parked();
        let start = |path| Request::Start {
            path,
            request_id: Uuid::new_v4(),
        };
        let task = w.update(v, |w, cx| {
            let owner = w.review_owner(&start(other).target(), cx).unwrap().unwrap();
            w.review_request(start(path.clone()), Some(owner), Arc::default(), cx)
        });
        assert_eq!(
            v.foreground_executor().block_test(task)["error"],
            "document_changed"
        );
        let task = w.update(v, |w, cx| {
            w.review_request(
                start(path.clone()),
                None,
                Arc::new(AtomicBool::new(true)),
                cx,
            )
        });
        assert_eq!(
            v.foreground_executor().block_test(task)["error"],
            "cancelled"
        );
        assert!(!path.with_extension("md.comments.json").exists());
    }

    #[gpui::test]
    fn deleting_the_last_submitted_thread_allows_finishing_the_round(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("review.md");
        let root = dir.path().join("History");
        std::fs::write(&path, "before").unwrap();
        cx.update(theme::init);
        let (w, v) = cx.add_window_view(|win, cx| {
            let mut w = Workspace::new(vec![path.clone()], win, cx);
            w.timeline = crate::timeline::Timeline::start(Store::at(root.clone()), cx);
            w
        });
        v.simulate_resize(size(px(1100.), px(750.)));
        v.run_until_parked();
        let start = json!({"op":"start","path":path,"request_id":Uuid::new_v4()});
        let started = call(&w, v, start.clone());
        let session = started["session_id"].as_str().unwrap();
        click(v, "title-app-icon");
        click(v, "app_menu.review");
        click(v, "app-menu-item-app_menu.copy_review");
        let copied = v.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
        assert_eq!(
            copied,
            format!("{} review resume {session}", ui::cli_hint())
        );
        let resume = json!({"op":"resume","session_id":session});
        let read = call(&w, v, json!({"op":"read","session_id":session}));
        let added = call(
            &w,
            v,
            json!({"op":"add","session_id":session,
            "request_id":Uuid::new_v4(),"author":"Agent","body":"Please revise",
            "quote":"before","document_revision":read["document_revision"]}),
        );
        click(v, "review-submit");
        let submitted = call(&w, v, resume.clone());
        let round = submitted["round_id"].as_str().unwrap();
        assert_eq!(submitted["outstanding"], 1);
        assert!(v.debug_bounds("review-finish-round").is_none());

        // Deleting the discussion must not discard an edit made before the reply.
        let edit = call(
            &w,
            v,
            json!({"op":"edit","session_id":session,"round_id":round,
            "request_id":Uuid::new_v4(),"author":"Agent","document_revision":read["document_revision"],
            "edits":[{"thread_id":added["thread_id"],"request_revision":1,"old_text":"before","new_text":"after"}]}),
        );
        assert_eq!(edit["success"], true, "{edit}");
        hover(v, "comment-header-0");
        click(v, "comment-delete-0");
        v.simulate_prompt_answer(i18n::t!("comments.delete"));
        v.run_until_parked();
        let pending = call(&w, v, resume.clone());
        assert_eq!(pending["submitted"], 1);
        assert_eq!(pending["total"], 0);
        assert_eq!(pending["outstanding"], 0);
        assert_eq!(pending["threads"], json!([]));
        let finish = format!(
            "{} review finish-round {session} --round {round}",
            ui::cli_hint()
        );
        assert_eq!(pending["next_command"], finish);
        assert_eq!(call(&w, v, start)["next_command"], finish);
        assert!(v.debug_bounds("review-complete").is_none());
        click(v, "review-finish-round");
        let waiting = call(&w, v, resume.clone());
        assert_eq!(waiting["state"], "reviewing");
        assert_eq!(waiting["waiting"], true);
        let retry = call(
            &w,
            v,
            json!({"op":"finish-round","session_id":session,"round_id":round}),
        );
        assert_eq!(retry["reused"], true);
        let version = serde_json::from_value(retry["after_version_id"].clone()).unwrap();
        assert_eq!(Store::at(root).read(version).unwrap(), "after");
        click(v, "review-complete");
        assert_eq!(call(&w, v, resume)["completed"], true);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "before");
    }

    #[gpui::test]
    fn review_cli_and_timeline_share_the_same_versions(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("History");
        let path = dir.path().join("review.md");
        std::fs::write(&path, "before").unwrap();
        cx.update(theme::init);
        let (w, v) = cx.add_window_view(|win, cx| {
            let mut w = Workspace::new(vec![path.clone()], win, cx);
            w.timeline = crate::timeline::Timeline::start(Store::at(root.clone()), cx);
            w
        });
        v.simulate_resize(size(px(1300.), px(800.)));
        v.run_until_parked();
        v.simulate_keystrokes("ctrl-shift-t");
        v.run_until_parked();
        let start = json!({"op":"start","path":path,"request_id":Uuid::new_v4()});
        let result = call(&w, v, start.clone());
        assert_eq!(result["reused"], false, "{result}");
        assert_eq!(call(&w, v, start)["reused"], true);
        let session: Uuid = serde_json::from_value(result["session_id"].clone()).unwrap();
        let read = call(&w, v, json!({"op":"read","session_id":session}));
        let added = call(
            &w,
            v,
            json!({"op":"add","session_id":session,"request_id":Uuid::new_v4(),"author":"Agent",
            "quote":"before","body":"Please revise","document_revision":read["document_revision"]}),
        );
        let thread = &added["thread_id"];
        let resume = json!({"op":"resume","session_id":session});
        assert_eq!(call(&w, v, resume.clone())["waiting"], true);
        click(v, "review-submit");
        let submitted = call(&w, v, resume.clone());
        assert_eq!(submitted["outstanding"], 1, "{submitted}");
        let round: Uuid = serde_json::from_value(submitted["round_id"].clone()).unwrap();
        let finish = json!({"op":"finish-round","session_id":session,"round_id":round});
        assert_eq!(call(&w, v, finish.clone())["error"], "unanswered_requests");
        let edit = json!({"op":"edit","session_id":session,"round_id":round,"request_id":Uuid::new_v4(),"author":"Agent",
            "document_revision":read["document_revision"],
            "edits":[{"thread_id":thread,"request_revision":1,"old_text":"before","new_text":"after"}]});
        let edited = call(&w, v, edit.clone());
        assert_eq!(edited["saved"], false, "{edited}");
        let id: Uuid = serde_json::from_value(edited["change_id"].clone()).unwrap();
        assert_eq!(call(&w, v, edit.clone())["reused"], true);
        let mut conflict = edit;
        conflict["edits"][0]["new_text"] = json!("different");
        assert_eq!(call(&w, v, conflict)["error"], "request_id_conflict");
        let changes = call(&w, v, json!({"op":"changes","session_id":session}));
        assert_eq!(changes["changes"][0]["change_id"], id.to_string());
        let reply = call(
            &w,
            v,
            json!({"op":"reply","session_id":session,"round_id":round,"request_id":Uuid::new_v4(),"author":"Agent","replies":[{
            "thread_id":thread,"request_revision":1,"body":"Done","change_ids":[id]}]}),
        );
        assert_eq!(reply["success"], true, "{reply}");
        let store = Store::at(root);
        assert_eq!(store.read(session).unwrap(), "before");
        assert_eq!(store.list(&path).unwrap().len(), 1);
        assert_eq!(call(&w, v, resume.clone())["outstanding"], 0);
        let published = call(&w, v, finish.clone());
        assert_eq!(published["success"], true, "{published}");
        assert_eq!(call(&w, v, finish)["reused"], true);
        assert_eq!(call(&w, v, resume.clone())["waiting"], true);
        let version = serde_json::from_value(published["after_version_id"].clone()).unwrap();
        assert_eq!(store.read(version).unwrap(), "after");
        // Submitting the same unresolved discussion again is explicit.
        click(v, "review-submit");
        let second = call(&w, v, resume);
        assert_eq!(second["round_number"], 2);
        assert_eq!(second["threads"][0]["id"], *thread);
        let round2 = &second["round_id"];
        let mut reply = json!({"op":"reply","session_id":session,"round_id":round,"request_id":Uuid::new_v4(),"author":"Agent","replies":[{"thread_id":thread,"request_revision":1,"body":"Confirmed"}]});
        assert_eq!(call(&w, v, reply.clone())["error"], "round_not_processing");
        reply["round_id"] = round2.clone();
        assert_eq!(call(&w, v, reply)["success"], true);
        let no_edit = call(
            &w,
            v,
            json!({"op":"finish-round","session_id":session,"round_id":round2}),
        );
        assert_eq!(no_edit["after_version_id"], *round2);

        assert_eq!(store.list(&path).unwrap().len(), 2);
        assert!(v.debug_bounds("timeline-entry-1").is_some());
        let session_title = format!("review.md ({})", i18n::t!("compare.review_session"));
        for (change, title) in [
            (None, session_title.as_str()),
            (Some(id), "review.md (1/1)"),
            (Some(round), "review.md (1)"),
        ] {
            w.update_in(v, |w, win, cx| {
                w.show_review_diff(0, session, change, win, cx)
            });
            v.run_until_parked();
            w.read_with(v, |w, cx| {
                let active = w.tabs.iter().find(|t| t.id == w.active).unwrap();
                assert_eq!(active.editor.read(cx).display_name(), title);
            });
        }
        assert_eq!(std::fs::read_to_string(path).unwrap(), "before");
    }

    #[gpui::test]
    fn agent_writes_keep_human_draft_and_reject_stale_edits(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("review.md");
        std::fs::write(&path, "重试三次").unwrap();
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(|w, cx| {
            let mut ws = Workspace::new(vec![path.clone()], w, cx);
            ws.timeline =
                crate::timeline::Timeline::start(Store::at(dir.path().join("History")), cx);
            ws
        });
        visual.simulate_resize(size(px(1100.), px(750.)));
        visual.run_until_parked();
        let editor = workspace.read_with(visual, |ws, _| ws.tabs[0].editor.text().unwrap().clone());
        let session = Uuid::new_v4();
        let task = editor.update(visual, |e, cx| {
            e.submit_comment(Change::Start(session), true, cx)
        });
        visual.foreground_executor().block_test(task).unwrap();
        visual.run_until_parked();
        visual.simulate_keystrokes("ctrl-home shift-right shift-right ctrl-alt-m");
        visual.simulate_input("人工意见");
        visual.run_until_parked();
        assert!(editor.read_with(visual, |e, cx| e.has_comment_draft(cx)));

        let snapshot = call(
            &workspace,
            visual,
            json!({"op":"read","session_id":session}),
        );
        assert_eq!(snapshot["text"], "重试三次");
        let add = json!({"op":"add","session_id":session,"request_id":Uuid::new_v4(),
            "quote":"三次","body":"请确认上限","author":"Codex","document_revision":snapshot["document_revision"]});
        let added = call(&workspace, visual, add.clone());
        assert_eq!(added["success"], true, "{added}");
        assert_eq!(call(&workspace, visual, add)["reused"], true);
        assert!(editor.read_with(visual, |e, cx| e.has_comment_draft(cx)));
        visual.simulate_keystrokes("ctrl-enter");
        visual.run_until_parked();
        click(visual, "review-submit");
        let pending = call(
            &workspace,
            visual,
            json!({"op":"list","session_id":session,"pending":true}),
        );
        assert_eq!(pending["threads"].as_array().unwrap().len(), 2);
        let t = &pending["threads"][0];
        let round = &pending["round_id"];
        let version = &t["request_revision"];
        let mut req = json!({"op":"edit","session_id":session,"round_id":round,
            "request_id":Uuid::new_v4(),"author":"Agent",
            "document_revision":"stale","edits":[{"thread_id":t["id"],"request_revision":version,"old_text":"三次","new_text":"五次"}]});
        assert_eq!(
            call(&workspace, visual, req.clone())["error"],
            "revision_conflict"
        );
        req["document_revision"] = snapshot["document_revision"].clone();
        req["edits"][0]["request_revision"] = json!(0);
        assert_eq!(
            call(&workspace, visual, req.clone())["error"],
            "request_revision_conflict"
        );
        req["edits"][0]["request_revision"] = version.clone();
        assert_eq!(call(&workspace, visual, req)["saved"], false);
        let reply = json!({"op":"reply","session_id":session,"round_id":round,"request_id":Uuid::new_v4(),"author":"Agent","replies":[{
            "thread_id":t["id"],"request_revision":version,"body":"已改为五次。"}]});
        assert_eq!(call(&workspace, visual, reply)["success"], true);
        let pending = call(
            &workspace,
            visual,
            json!({"op":"list","session_id":session,"pending":true}),
        );
        assert_eq!(pending["threads"].as_array().unwrap().len(), 1);
        assert_eq!(pending["threads"][0]["comments"][0]["body"], "人工意见");
        assert_eq!(
            call(
                &workspace,
                visual,
                json!({"op":"read","session_id":session})
            )["text"],
            "重试五次"
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), "重试三次");
    }

    #[gpui::test]
    fn review_start_adopts_existing_user_comments(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("comments.md");
        std::fs::write(&path, "review this").unwrap();
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            let mut w = Workspace::new(vec![path.clone()], window, cx);
            w.timeline =
                crate::timeline::Timeline::start(Store::at(dir.path().join("History")), cx);
            w
        });
        visual.run_until_parked();
        visual.simulate_keystrokes("ctrl-home shift-right ctrl-alt-m");
        visual.simulate_input("please check");
        visual.simulate_keystrokes("ctrl-enter");
        visual.run_until_parked();
        let sidecar = note_comments::storage::path_for(&path);
        let before = note_comments::storage::read(&sidecar).unwrap().0;
        let thread = &before.threads[0];
        assert_eq!(thread.session_id, None);
        let start = json!({"op":"start", "path":path,"request_id":Uuid::new_v4()});
        let result = call(&workspace, visual, start.clone());
        assert_eq!(result["reused"], false);
        let id = &result["session_id"];
        let again = call(&workspace, visual, start);
        assert_eq!(again["reused"], true);
        assert_eq!(again["session_id"], json!(id));
        click(visual, "review-submit");
        let list = json!({"op":"list","session_id":id,"pending":true});
        let pending = call(&workspace, visual, list.clone());
        let first = &pending["threads"][0];
        assert_eq!(first["id"], json!(thread.id));
        assert_eq!(first["comments"], json!(thread.comments));
        assert_eq!(first["current_quote"], "r");
        let reply = call(
            &workspace,
            visual,
            json!({"op":"reply","request_id":Uuid::new_v4(),"session_id":id,"round_id":pending["round_id"],"author":"Agent","replies":[{
        "thread_id":thread.id,"request_revision":first["request_revision"],"body":"checked"}]}),
        );
        assert_eq!(reply["success"], true, "{reply}");
        assert_eq!(call(&workspace, visual, list)["threads"], json!([]));
        assert!(visual.debug_bounds("comment-reply-row-0-1").is_some());
    }
}
