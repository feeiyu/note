//! Route local review commands only to an existing, uniquely owned Markdown buffer.
//! The CLI never supplies a destination for a write or controls human acceptance.
use super::*;
use crate::local_history::{Store, review::Receipt};
use editor::ReviewEdit;
use note_comments::{Change, Comment, ProcessingStatus, Status, Uuid};
use serde::Deserialize;
use serde_json::{Value, json};
use std::ops::Range;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Request {
    op: String,
    path: Option<PathBuf>,
    session_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    request_id: Option<Uuid>,
    document_revision: Option<String>,
    request_revision: Option<u64>,
    pending: bool,
    quote: String,
    prefix: String,
    suffix: String,
    author: Option<String>,
    body: String,
    edits: Vec<ReviewEdit>,
    change_ids: Vec<Uuid>,
}

fn revision(snapshot: &text::Snapshot) -> String {
    note_comments::fingerprint(&snapshot.rope)
}

fn failure(error: impl ToString) -> Value {
    json!({"success":false,"error":error.to_string()})
}

impl Workspace {
    pub fn review_request(
        &mut self,
        request: Value,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Value> {
        let req: Request = match serde_json::from_value(request) {
            Ok(req) => req,
            Err(e) => return Task::ready(failure(e)),
        };
        let by_path = req.op == "start" || (req.op == "probe" && req.path.is_some());
        let matches: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|tab| {
                let editor = tab.editor.text()?;
                let e = editor.read(cx);
                let path = tab.path(cx)?;
                if DocumentKind::for_path(path) != DocumentKind::Markdown {
                    return None;
                }
                let found = if by_path {
                    req.path.as_deref() == Some(path)
                } else {
                    e.review()
                        .sessions
                        .iter()
                        .any(|s| Some(s.id) == req.session_id)
                };
                found.then(|| (editor.downgrade(), path.to_owned()))
            })
            .collect();
        if req.op == "probe" {
            return Task::ready(json!({"success":true,"matches":matches.len()}));
        }
        let [(editor, path)] = matches.as_slice() else {
            return Task::ready(failure(if matches.is_empty() {
                "document_not_open"
            } else {
                "ambiguous_owner"
            }));
        };
        let (editor, path) = (editor.clone(), path.clone());
        cx.spawn(
            async move |workspace, cx| match req.run(&workspace, editor, path, cx).await {
                Ok(mut out) => {
                    out["success"] = true.into();
                    out
                }
                Err(error) => failure(error),
            },
        )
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

impl Request {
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

    fn validate_thread(&self, e: &Editor) -> Result<Uuid, String> {
        let thread = e
            .review()
            .threads
            .iter()
            .find(|t| Some(t.id) == self.thread_id && t.session_id == self.session_id)
            .ok_or("thread_not_found")?;
        if thread.status == Status::Resolved {
            return Err("thread_resolved".into());
        }
        if Some(thread.request_revision) != self.request_revision {
            return Err("request_revision_conflict".into());
        }
        Ok(thread.id)
    }

    fn list(&self, e: &Editor, snapshot: &text::Snapshot, session: Uuid) -> Value {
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
            if self.op == "status" {
                continue;
            }
            let status = match t.processing_status() {
                ProcessingStatus::Pending => "pending",
                ProcessingStatus::NeedsFollowUp => "needs_follow_up",
                ProcessingStatus::AwaitingReview if !self.pending => "awaiting_review",
                ProcessingStatus::Resolved if !self.pending => "resolved",
                _ => continue,
            };
            let current = e
                .review_location(t.id)
                .and_then(|r| snapshot.rope.get_byte_slice(r));
            threads.push(json!({"id":t.id,"status":t.status,"request_revision":t.request_revision,
                "processing_status":status,"original_quote":t.original_quote,"current_quote":current.map(|s|s.to_string()),
                "comments":t.comments}));
        }
        let mut result = json!({"session_id":session,"total":total,"open":open,
            "completed":e.review().active_session().is_none_or(|s|s.id!=session)});
        if self.op == "list" {
            result["document_revision"] = revision(snapshot).into();
            result["threads"] = threads.into();
        }
        result
    }

    fn apply(
        &self,
        e: &mut Editor,
        path: &std::path::Path,
        previous: Option<Uuid>,
        changes: Option<Value>,
        cx: &mut Context<Editor>,
    ) -> Result<Outcome, String> {
        let session = self.session_id.unwrap_or_default();
        if e.path() != Some(path) || !e.review_ready() {
            return Err("document_busy".to_owned());
        }
        let before = e.markdown_snapshot().ok_or("document_busy")?;
        let active = e.review().active_session().map(|s| s.id);
        if self.op == "start" {
            if let Some(id) = active
                && !e
                    .review()
                    .threads
                    .iter()
                    .any(|t| t.session_id.is_none() && t.status == Status::Open)
            {
                e.show_active_review(cx);
                return Ok(Outcome::Done(
                    json!({"session_id":id,"path":path,"reused":true}),
                ));
            }
            let id = active.unwrap_or_else(Uuid::new_v4);
            let before = active.is_none().then_some(before);
            let write = e.submit_comment(Change::Start(id), true, cx);
            return Ok(Outcome::Start { id, before, write });
        }
        if !e.review().sessions.iter().any(|s| s.id == session) {
            return Err("session_not_found".into());
        }
        match self.op.as_str() {
            "list" | "status" => return Ok(Outcome::Done(self.list(e, &before, session))),
            "read" => {
                return Ok(Outcome::Done(
                    json!({"path":path,"text":before.rope.to_string(),"document_revision":revision(&before),"saved":!e.is_dirty()}),
                ));
            }
            "changes" => return Ok(Outcome::Done(json!({"changes":changes}))),
            "add" | "reply" | "edit" => {}
            _ => return Err("unknown_operation".into()),
        }
        if active != Some(session) {
            return Err("session_closed".into());
        }
        let request = self
            .request_id
            .filter(|id| !id.is_nil())
            .ok_or("missing_request_id")?;
        if let Some(id) = previous {
            return Ok(Outcome::Done(
                json!({"change_id":id,"reused":true,"document_revision":revision(&before),"saved":!e.is_dirty()}),
            ));
        }
        if let Some(t) = e
            .review()
            .threads
            .iter()
            .find(|t| t.comments.iter().any(|m| m.id == request))
        {
            let m = t.comments.iter().find(|m| m.id == request).unwrap();
            if t.session_id != Some(session)
                || !m.is_agent
                || m.body != self.body
                || m.author != self.author.as_deref().unwrap_or("Agent")
                || m.change_ids != self.change_ids
                || (self.op == "add" && t.original_quote != self.quote)
                || (self.op == "add" && t.comments[0].id != request)
                || (self.op == "reply"
                    && (Some(t.id) != self.thread_id || m.reply_revision != self.request_revision))
                || self.op == "edit"
            {
                return Err("request_id_conflict".into());
            }
            return Ok(Outcome::Done(
                json!({"thread_id":t.id,"message_id":request,"reused":true}),
            ));
        }
        if self.op != "reply" && self.document_revision.as_ref() != Some(&revision(&before)) {
            return Err("revision_conflict".into());
        }
        if self.op == "edit" {
            if self
                .author
                .as_ref()
                .is_some_and(|a| a.trim().is_empty() || a.len() > 1024)
            {
                return Err("invalid_author".into());
            }
            let thread = self.validate_thread(e)?;
            if !e.review_baseline_current() {
                e.refresh_comments(cx);
                return Err("comments_changed".into());
            }
            e.apply_review_edits(thread, &self.edits, cx)?;
            let after = e
                .markdown_snapshot()
                .expect("editing a ready Markdown document");
            return Ok(Outcome::Edited {
                thread,
                request,
                before,
                after,
                saved: !e.is_dirty(),
            });
        }
        let mut message = Comment::local(self.body.clone());
        message.id = request;
        message.author = self.author.clone().unwrap_or_else(|| "Agent".into());
        message.is_agent = true;
        let change = if self.op == "add" {
            Change::Add(self.selection(&before.rope.to_string())?, message)
        } else {
            let thread = self.validate_thread(e)?;
            for id in &self.change_ids {
                if !changes
                    .as_ref()
                    .and_then(Value::as_array)
                    .is_some_and(|rows| {
                        rows.iter().any(|r| {
                            r["thread_id"] == thread.to_string() && r["change_id"] == id.to_string()
                        })
                    })
                {
                    return Err("change_not_found".into());
                }
            }
            message.reply_revision = self.request_revision;
            message.change_ids = self.change_ids.clone();
            Change::Reply(thread, message)
        };
        Ok(Outcome::Posted(e.submit_comment(change, true, cx)))
    }

    async fn run(
        self,
        workspace: &WeakEntity<Workspace>,
        editor: WeakEntity<Editor>,
        path: PathBuf,
        cx: &mut AsyncApp,
    ) -> Result<Value, String> {
        let closed = |_| "document_closed".to_owned();
        let session = self.session_id.unwrap_or_default();
        // Disk lookups precede the final validation. No await between validating
        // the current buffer/version and applying the text transaction.
        let mut previous = None;
        let mut fingerprint = [0; 32];
        let mut changes = None;
        if self.op == "edit" {
            let key = self.request_id.ok_or("missing_request_id")?;
            use sha2::{Digest, Sha256};
            let payload = serde_json::to_vec(&(
                self.thread_id,
                self.request_revision,
                &self.document_revision,
                &self.author,
                &self.edits,
            ))
            .map_err(|e| e.to_string())?;
            fingerprint = Sha256::digest(payload).into();
            let target = path.clone();
            previous = history_job(workspace, cx, move |store| {
                store.review_lookup(&target, session, key, fingerprint)
            })
            .await?;
        }
        if self.op == "changes" || (self.op == "reply" && !self.change_ids.is_empty()) {
            let target = path.clone();
            changes = Some(
                history_job(workspace, cx, move |store| {
                    store.review_changes(&target, session)
                })
                .await?,
            );
        }

        let outcome = editor
            .update(cx, |e, cx| self.apply(e, &path, previous, changes, cx))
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
                let Some(before) = before else {
                    return Ok(json!({"session_id":id,"path":path,"reused":true}));
                };
                let mut out = json!({"session_id":id,"path":path,"reused":false});
                match history_job(workspace, cx, move |store| {
                    store.record_review(&path, id, &before.rope.to_string(), None)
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
            Outcome::Edited {
                thread,
                request,
                before,
                after,
                saved,
            } => {
                let id = Uuid::new_v4();
                let mut out = json!({"document_revision":revision(&after),"saved":saved,"applied_edits":self.edits.len()});
                let receipt = Receipt {
                    session,
                    thread,
                    request,
                    author: Some(self.author.unwrap_or_else(|| "Agent".into())),
                    revision: self.request_revision,
                    fingerprint: Some(fingerprint),
                };
                let recorded = history_job(workspace, cx, move |store| {
                    store.record_review(
                        &path,
                        id,
                        &before.rope.to_string(),
                        Some((receipt, &after.rope.to_string())),
                    )
                })
                .await;
                // Never tell the caller to replay an already-applied mutation.
                match recorded {
                    Ok(()) => {
                        workspace.update(cx, |w, cx| w.load_timeline(cx)).ok();
                        out["change_id"] = json!(id);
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
        before: Option<text::Snapshot>,
        write: Write,
    },
    Edited {
        thread: Uuid,
        request: Uuid,
        before: text::Snapshot,
        after: text::Snapshot,
        saved: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::{Change, Outcome, Request, Store, Uuid, Value, Workspace, json};
    use gpui::{Entity, TestAppContext, VisualTestContext, px, size};

    #[test]
    fn quoted_selection_needs_unambiguous_context() {
        let mut req = Request {
            quote: "重试".into(),
            ..Default::default()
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
        let task = w.update_in(v, |w, win, cx| w.review_request(r, win, cx));
        let result = v.foreground_executor().block_test(task);
        v.run_until_parked();
        result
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
        let start = json!({"op":"start","path":path});
        let result = call(&w, v, start.clone());
        assert_eq!(result["reused"], false, "{result}");
        assert_eq!(call(&w, v, start)["reused"], true);
        let session: Uuid = serde_json::from_value(result["session_id"].clone()).unwrap();
        let read = call(&w, v, json!({"op":"read","session_id":session}));
        let added = call(
            &w,
            v,
            json!({"op":"add","session_id":session,"request_id":Uuid::new_v4(),
            "quote":"before","body":"Please revise","document_revision":read["document_revision"]}),
        );
        let thread = &added["thread_id"];
        let edit = json!({"op":"edit","session_id":session,"request_id":Uuid::new_v4(),"thread_id":thread,
            "request_revision":1,"document_revision":read["document_revision"],
            "edits":[{"old_text":"before","new_text":"after"}]});
        let edited = call(&w, v, edit.clone());
        assert_eq!(edited["saved"], false, "{edited}");
        let id: Uuid = serde_json::from_value(edited["change_id"].clone()).unwrap();
        assert_eq!(call(&w, v, edit)["reused"], true);
        let changes = call(&w, v, json!({"op":"changes","session_id":session}));
        assert_eq!(changes["changes"][0]["change_id"], id.to_string());
        let reply = call(
            &w,
            v,
            json!({"op":"reply","session_id":session,"request_id":Uuid::new_v4(),
            "thread_id":thread,"request_revision":1,"body":"Done","change_ids":[id]}),
        );
        assert_eq!(reply["success"], true, "{reply}");
        let store = Store::at(root);
        assert_eq!(store.read(session).unwrap(), "before");
        assert_eq!(store.read(id).unwrap(), "after");
        assert_eq!(store.list(&path).unwrap().len(), 2);
        assert!(v.debug_bounds("timeline-entry-1").is_some());
        for (change, title) in [(Some(id), "review.md (1/1)"), (None, "review.md (1)")] {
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
        assert!(!dir.path().join("db/review-history.sqlite").exists());
    }

    #[gpui::test]
    fn agent_writes_keep_human_draft_and_reject_stale_edits(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("review.md");
        std::fs::write(&path, "重试三次").unwrap();
        cx.update(theme::init);
        let (workspace, visual) =
            cx.add_window_view(|w, cx| Workspace::new(vec![path.clone()], w, cx));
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
        let pending = call(
            &workspace,
            visual,
            json!({"op":"list","session_id":session,"pending":true}),
        );
        assert_eq!(pending["threads"].as_array().unwrap().len(), 2);
        let t = &pending["threads"][0];
        let mut req: Request=serde_json::from_value(json!({"op":"edit","session_id":session,
            "request_id":Uuid::new_v4(),"thread_id":t["id"],"request_revision":t["request_revision"],
            "document_revision":"stale","edits":[{"old_text":"三次","new_text":"五次"}]})).unwrap();
        let apply = |req: &Request, v: &mut VisualTestContext| {
            editor.update(v, |e, cx| req.apply(e, &path, None, None, cx))
        };
        assert_eq!(apply(&req, visual).err().unwrap(), "revision_conflict");
        req.document_revision = Some(snapshot["document_revision"].as_str().unwrap().into());
        let version = req.request_revision.take();
        assert_eq!(
            apply(&req, visual).err().unwrap(),
            "request_revision_conflict"
        );
        req.request_revision = version;
        assert!(matches!(
            apply(&req, visual),
            Ok(Outcome::Edited { saved: false, .. })
        ));
        let reply = json!({"op":"reply","session_id":session,"request_id":Uuid::new_v4(),
            "thread_id":t["id"],"request_revision":version,"body":"已改为五次。"});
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
        let list = json!({"op":"list","session_id":id,"pending":true});
        let pending = call(&workspace, visual, list.clone());
        let first = &pending["threads"][0];
        assert_eq!(first["id"], json!(thread.id));
        assert_eq!(first["comments"], json!(thread.comments));
        assert_eq!(first["current_quote"], "r");
        let reply = call(
            &workspace,
            visual,
            json!({"op":"reply","request_id":Uuid::new_v4(),"session_id":id,
        "thread_id":thread.id,"request_revision":first["request_revision"],"body":"checked"}),
        );
        assert_eq!(reply["success"], true, "{reply}");
        assert_eq!(call(&workspace, visual, list)["threads"], json!([]));
        assert!(visual.debug_bounds("comment-reply-row-0-1").is_some());
    }
}
