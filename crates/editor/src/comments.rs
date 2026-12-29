//! Per-tab comment UI, text transaction integration and sidecar task ordering.
use super::*;
use note_comments::{
    Change, Comment, Delete, Location, Locations, MessageKey, Review, SavedReview, Session, Status,
    Uuid, storage,
};
use std::io;

mod bubbles;
mod panel;
#[cfg(test)]
mod tests;

pub(super) fn supports_path(path: &std::path::Path) -> bool {
    storage::has_markdown_extension(path) && !::drawing::file_format::is_drawing(path)
}

/// Check before saving the Markdown; the sidecar write also checks for races.
pub(super) fn check_new_destination(path: &std::path::Path) -> io::Result<()> {
    if !supports_path(path) {
        return Err(io::Error::other(i18n::Message::new(
            "comments.keep_extension",
        )));
    }
    let companion = storage::path_for(path);
    match companion.symlink_metadata() {
        Ok(_) => Err(io::Error::other(
            i18n::Message::new("comments.target_exists").arg("path", i18n::display_path(companion)),
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Compose {
    New,
    Reply(Uuid),
    Edit(MessageKey),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    New {
        start: usize,
        end: usize,
        revision: u64,
    },
    Reply(Uuid),
    Edit(MessageKey),
}

impl Target {
    fn composer(&self) -> Compose {
        match self {
            Self::New { .. } => Compose::New,
            Self::Reply(id) => Compose::Reply(*id),
            Self::Edit(key) => Compose::Edit(*key),
        }
    }

    fn thread(&self) -> Option<Uuid> {
        match self {
            Self::New { .. } => None,
            Self::Reply(id) => Some(*id),
            Self::Edit(key) => Some(key.thread),
        }
    }
}

struct Draft {
    target: Target,
    quote: String,
    /// Identity/byline for a new message, or the unmodified edit baseline.
    message: Comment,
    input: Entity<TextInput>,
}

impl Draft {
    fn has_changes(&self, cx: &App) -> bool {
        self.input.read(cx).text != self.message.body.as_str()
    }

    fn belongs_to(&self, t: &note_comments::Thread) -> bool {
        self.target.thread() == Some(t.id)
            && match self.target {
                Target::Edit(key) => t.comments.iter().any(|c| c.id == key.message),
                _ => true,
            }
    }
}

/// A single-line preview, bounded by user-visible characters rather than bytes.
fn excerpt(quote: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let mut text = quote
        .split_whitespace()
        .flat_map(|word| std::iter::once(" ").chain(word.graphemes(true)))
        .skip(1);
    let mut preview: String = text.by_ref().take(96).collect();
    if text.next().is_some() {
        preview.push('…');
    }
    preview
}

/// A missing sidecar is Ready after a successful read; a failed read is
/// Unavailable, never an invitation to overwrite it with an empty review.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SidecarState {
    #[default]
    Unavailable,
    Ready,
    Writing,
    WritingThenSave {
        save_as: bool,
    },
}

#[derive(Default)]
pub(super) struct Comments {
    #[cfg(any(test, feature = "test-support"))]
    panel_builds: std::cell::Cell<u64>,
    #[cfg(any(test, feature = "test-support"))]
    projected_lists: std::cell::Cell<u64>,
    #[cfg(feature = "benchmarks")]
    rendered_row_count: std::cell::Cell<Option<usize>>,
    session: Session,
    open: bubbles::OpenAnchors,
    hover: bubbles::Hover,
    reveal: bubbles::CardReveal<Task<()>>,
    state: SidecarState,
    pub(super) generation: u64,
    notice: Option<Arc<str>>,
    draft: Option<Draft>,
    view: panel::View,
    menu: Option<panel::Popup>,
    scroll: ScrollHandle,
}

impl Comments {
    // Share immutable review/anchor snapshots, keeping the composer, hover
    // and sidebar scroll position local to each editor.
    pub(super) fn sync_from(&mut self, source: &Self) {
        if !Arc::ptr_eq(self.session.review(), source.session.review())
            || !Arc::ptr_eq(self.session.locations(), source.session.locations())
        {
            self.session = source.session.clone();
            self.rebuild_highlights();
        }
        self.state = source.state;
    }

    pub(super) fn restore(&mut self, snapshot: CommentSnapshot) {
        self.session = Session::restore(snapshot);
        self.state = SidecarState::Ready;
        self.rebuild_highlights();
    }

    pub(super) fn writing(&self) -> bool {
        matches!(
            self.state,
            SidecarState::Writing | SidecarState::WritingThenSave { .. }
        )
    }

    pub(super) fn defer_document_save(&mut self, save_as: bool) -> bool {
        if !self.writing() {
            return false;
        }
        self.state = SidecarState::WritingThenSave { save_as };
        true
    }

    fn rebuild_highlights(&mut self) {
        self.open
            .rebuild(self.session.review(), self.session.locations());
        self.hover.invalidate();
    }

    pub(super) fn highlights(&self, row: Range<usize>) -> &[Range<usize>] {
        self.open.highlights(row)
    }
}

impl Editor {
    #[cfg(any(test, feature = "test-support"))]
    pub fn benchmark_panel_builds(&self) -> u64 {
        self.comments.panel_builds.get()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn benchmark_panel_projections(&self) -> u64 {
        self.comments.projected_lists.get()
    }

    #[cfg(feature = "benchmarks")]
    pub fn benchmark_document_ready(&self, threads: usize, panel_open: bool) -> bool {
        !self.loading
            && !self.waiting_for_first_analysis
            && !self.painted.is_empty()
            && self
                .analysis
                .as_ref()
                .is_some_and(|a| !a.provisional && self.analysis_covers_viewport(a))
            && self.comments.state == SidecarState::Ready
            && (!panel_open || self.comments.rendered_row_count.get() == Some(threads))
            && self.comments.session.review().threads.len() == threads
            && self
                .comments
                .session
                .locations()
                .values()
                .filter(|l| matches!(l, Location::Attached(_)))
                .count()
                == threads
    }

    pub fn comment_path(&self) -> Option<PathBuf> {
        self.path()
            .filter(|_| self.supports_command(Command::AddComment))
            .map(storage::path_for)
    }

    pub(super) fn has_untitled_comments(&self) -> bool {
        self.path.is_none() && !self.comments.session.review().is_empty()
    }

    pub(super) fn untitled_comments(&self) -> Option<CommentSnapshot> {
        self.has_untitled_comments()
            .then(|| self.comments.session.snapshot())
    }

    pub fn comments_saving(&self) -> bool {
        self.comments.writing() || (self.saving && !self.comments.session.review().is_empty())
    }

    fn can_write_comments(&self) -> bool {
        (self.path.is_none() || self.comments.state == SidecarState::Ready)
            && self.supports_command(Command::AddComment)
            && self.path_operation_ready()
    }

    pub fn has_comment_draft(&self, cx: &App) -> bool {
        self.comments
            .draft
            .as_ref()
            .is_some_and(|d| d.has_changes(cx))
    }

    pub(super) fn rebase_comments(
        &mut self,
        before: u64,
        spans: impl Iterator<Item = text::EditSpan>,
        history_target: Option<u64>,
    ) {
        if self.comments.session.rebase(
            before,
            spans,
            history_target,
            self.buffer.history_target_revision(false),
        ) {
            self.comments.rebuild_highlights();
        }
    }

    pub(super) fn comment_checkpoint(&mut self) -> Option<CommentSnapshot> {
        self.comments.generation += 1;
        ((self.path.is_none() || self.comments.state == SidecarState::Ready)
            && !self.comments.session.review().is_empty())
        .then(|| self.comments.session.snapshot())
    }

    pub(super) fn accept_comment_checkpoint(
        &mut self,
        result: io::Result<Option<SavedReview>>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(Some(saved)) => {
                self.comments.session.accept_checkpoint(saved);
                self.comments.notice = None;
            }
            Ok(None) => {}
            Err(error) => {
                self.status = i18n::t!("comments.checkpoint_failed", error = error);
                self.show_comment_error(self.status.clone(), cx);
            }
        }
        self.refresh_comments(cx);
    }

    fn comment_error(&mut self, err: io::Error, cx: &mut Context<Self>) {
        let message = if err.kind() == io::ErrorKind::AlreadyExists {
            i18n::t!("comments.conflict").to_owned()
        } else {
            i18n::t!("comments.error", error = err)
        };
        self.show_comment_error(message, cx);
    }

    pub(super) fn show_comment_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.comments.notice = Some(message.into());
        cx.emit(EditorEvent::ShowComments { focus_draft: true });
        cx.notify();
    }

    /// Called after a whole-document replacement. Do not interpret it as a
    /// user intentionally deleting every single anchor.
    pub(super) fn relocate_comments(&mut self, cx: &mut Context<Self>) {
        self.comments.session.reset_locations();
        self.sync_comments(cx);
        self.comments.rebuild_highlights();
        self.dismiss_comment_navigation();
        self.refresh_comments(cx);
    }

    pub fn refresh_comments(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.comment_path() else {
            return;
        };
        if !self.path_operation_ready() {
            return;
        }
        self.comments.generation += 1;
        let generation = self.comments.generation;
        let request = self
            .comments
            .session
            .read_request(self.comments.state == SidecarState::Ready);
        let snapshot = self.buffer.snapshot();
        let revision = snapshot.revision;
        let read_path = path.clone();
        let task = cx
            .background_executor()
            .spawn(async move { request.read(&read_path, &snapshot.rope) });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            entity
                .update(cx, |editor, cx| {
                    if editor.comments.generation != generation
                        || editor.comment_path().as_ref() != Some(&path)
                    {
                        return;
                    }
                    match result {
                        Ok(Some(refresh)) => {
                            if refresh.relocated() && revision != editor.buffer.snapshot().revision
                            {
                                return editor.refresh_comments(cx);
                            }
                            if editor.comments.state == SidecarState::Ready
                                && refresh.disk_changed
                                && editor.comments.draft.is_some()
                            {
                                editor.comments.notice = Some(i18n::t!("comments.conflict").into());
                            } else if editor.comments.state == SidecarState::Unavailable {
                                editor.comments.notice = None;
                            }
                            let had_reviews = !editor.review().sessions.is_empty();
                            let disk_changed = refresh.disk_changed;
                            if editor.comments.session.apply_refresh(refresh) {
                                editor.comments.rebuild_highlights();
                            }
                            if disk_changed && (had_reviews || !editor.review().sessions.is_empty())
                            {
                                cx.emit(EditorEvent::ReviewHistoryChanged);
                            }
                            editor.comments.state = SidecarState::Ready;
                            editor.sync_comments(cx);
                            cx.notify();
                        }
                        Ok(None) => {}
                        Err(error) => {
                            editor.comments.state = SidecarState::Unavailable;
                            editor.sync_comments(cx);
                            editor.comment_error(error, cx);
                        }
                    }
                })
                .ok();
        })
        .detach();
    }

    pub(super) fn comment_selection_chars(&self) -> Option<Range<usize>> {
        if !self.supports_command(Command::AddComment) || self.has_multi_cursor() {
            return None;
        }
        let selection = self.selection();
        (!selection.is_empty()).then_some(selection)
    }

    fn comment_selection(&self) -> Result<Range<usize>, &'static str> {
        let selection = self
            .comment_selection_chars()
            .ok_or_else(|| i18n::t!("comments.select"))?;
        let rope = self.buffer.rope();
        let range = rope.char_to_byte(selection.start)..rope.char_to_byte(selection.end);
        if range.len() > note_comments::MAX_QUOTE_BYTES {
            return Err(i18n::t!("comments.too_long"));
        }
        Ok(range)
    }

    pub(super) fn begin_comment(&mut self, compose: Compose, cx: &mut Context<Self>) {
        if self.comments.writing() {
            return;
        }
        // An explicit "Add comment" may reselect a stale new-comment target
        // without making the reviewer copy/discard the text already typed.
        let retarget = self.comments.draft.as_ref().is_some_and(|d|
            matches!(d.target, Target::New { revision, .. } if revision != self.buffer.snapshot().revision)
                && compose == Compose::New);
        if let Some(draft) = &self.comments.draft
            && !retarget
        {
            if draft.target.composer() == compose {
                return;
            }
            if draft.has_changes(cx) {
                self.comments.notice = Some(i18n::t!("comments.finish_draft").into());
                cx.notify();
                return;
            }
        }
        let (target, quote, message) = match compose {
            Compose::New => match self.comment_selection() {
                Ok(r) => (
                    Target::New {
                        start: r.start,
                        end: r.end,
                        revision: self.buffer.snapshot().revision,
                    },
                    excerpt(&self.buffer.rope().byte_slice(r).to_string()),
                    Comment::local(String::new()),
                ),
                Err(reason) => {
                    self.comments.notice = Some(reason.into());
                    cx.notify();
                    return;
                }
            },
            Compose::Reply(id) | Compose::Edit(MessageKey { thread: id, .. }) => {
                let Some(t) = self
                    .comments
                    .session
                    .review()
                    .threads
                    .iter()
                    .find(|t| t.id == id)
                else {
                    return;
                };
                let (target, message) = if let Compose::Edit(key) = compose {
                    let Some(message) = t.comments.iter().find(|c| c.id == key.message) else {
                        return;
                    };
                    (Target::Edit(key), message.clone())
                } else {
                    (Target::Reply(id), Comment::local(String::new()))
                };
                (target, excerpt(&t.original_quote), message)
            }
        };
        if retarget && let Some(draft) = &mut self.comments.draft {
            draft.target = target;
            draft.quote = quote;
        } else {
            let input = cx.new(|cx| {
                let mut input = TextInput::paragraph(
                    if matches!(target, Target::Reply(_)) {
                        "comments.reply_placeholder"
                    } else {
                        "comments.placeholder"
                    },
                    self.comments.scroll.clone(),
                    cx,
                );
                if matches!(target, Target::Edit(_)) {
                    input.set(&message.body, cx);
                }
                input
            });
            self.comments.draft = Some(Draft {
                input,
                target,
                quote,
                message,
            });
        }
        if matches!(target, Target::New { .. })
            && let Some(draft) = &self.comments.draft
        {
            // Let the first populated layout reveal it, not an empty list
            // that the asynchronous projection hasn't filled yet.
            self.comments.reveal = bubbles::CardReveal::ScrollTo(draft.message.id);
        }
        if self.path.is_none() || self.comments.state == SidecarState::Ready {
            self.comments.notice = None;
        }
        cx.notify();
    }

    pub fn focus_comment_input(&self, window: &mut Window, cx: &mut App) {
        if let Some(draft) = &self.comments.draft {
            draft.input.update(cx, |field, cx| {
                field.reveal_paragraph(cx);
                window.focus(&field.focus, cx);
            });
        }
    }

    fn post_comment(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.comments.draft else {
            return;
        };
        let body = draft.input.read(cx).text.to_string();
        if body.trim().is_empty() {
            return;
        }
        let target = draft.target;
        if let Target::New { revision, .. } = target
            && revision != self.buffer.snapshot().revision
        {
            self.comments.notice = Some(i18n::t!("comments.selection_changed").into());
            cx.notify();
            return;
        }
        // The watcher may already have adopted a newer sidecar. Its disk
        // baseline alone can't tell us whether the text we began editing changed.
        if let Target::Edit(key) = target
            && key
                .get(self.comments.session.review())
                .is_none_or(|c| c.body != draft.message.body)
        {
            self.comments.notice = Some(i18n::t!("comments.edit_changed").into());
            cx.notify();
            return;
        }
        let message = Comment {
            body,
            ..draft.message.clone()
        };
        let change = match target {
            Target::New { start, end, .. } => Change::Add(start..end, message),
            Target::Reply(id) => Change::Reply(id, message),
            Target::Edit(key) => Change::Edit(key, message.body),
        };
        self.write_comment(change, cx);
    }

    fn confirm_delete_comment(
        &mut self,
        delete: Delete,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.comments.draft.as_ref().is_some_and(|d| match delete {
            Delete::Session(_) => true,
            Delete::Thread(id) => d.target.thread() == Some(id),
            Delete::Reply(key) => d.target.composer() == Compose::Edit(key),
        }) {
            self.comments.notice = Some(i18n::t!("comments.finish_draft").into());
            cx.notify();
            return;
        }
        let review = self.comments.session.review().clone();
        let (title, detail, label) = match delete {
            Delete::Session(_) => (
                i18n::t!("comments.delete_session_title"),
                Some(i18n::t!("comments.delete_session_detail")),
                i18n::t!("comments.delete_session"),
            ),
            Delete::Thread(_) => (
                i18n::t!("comments.delete_title"),
                Some(i18n::t!("comments.delete_detail")),
                i18n::t!("comments.delete"),
            ),
            Delete::Reply(_) => (
                i18n::t!("comments.delete_reply_title"),
                None,
                i18n::t!("comments.delete_reply"),
            ),
        };
        let prompt = window.prompt(
            PromptLevel::Warning,
            title,
            detail,
            &[i18n::t!("common.cancel"), label],
            cx,
        );
        cx.spawn(async move |editor, cx| {
            if prompt.await == Ok(1) {
                editor
                    .update(cx, |editor, cx| {
                        if !Arc::ptr_eq(editor.comments.session.review(), &review) {
                            editor.comments.notice =
                                Some(i18n::t!("comments.delete_changed").into());
                            cx.notify();
                        } else {
                            editor.write_comment(Change::Delete(delete), cx);
                        }
                    })
                    .ok();
            }
        })
        .detach();
    }

    pub fn review(&self) -> &Review {
        self.comments.session.review()
    }

    pub fn review_location(&self, id: Uuid) -> Option<Range<usize>> {
        match self.comments.session.locations().get(&id)? {
            Location::Attached(range) => Some(range.clone()),
            _ => None,
        }
    }

    pub(super) fn set_review_location(&mut self, id: Uuid, range: Option<Range<usize>>) {
        self.comments.session.set_review_location(id, range);
        self.comments.rebuild_highlights();
    }

    fn request_review_diff(&mut self, session: Uuid, change: Option<Uuid>, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::ReviewDiff { session, change });
    }

    pub fn review_ready(&self) -> bool {
        self.path.is_some()
            && self.can_write_comments()
            && self.external.pending.is_none()
            && !self.external.missing
            && self.marked.is_none()
    }

    pub fn review_baseline_current(&self) -> bool {
        self.comment_path()
            .is_some_and(|p| self.comments.session.check_baseline(&p).is_ok())
    }

    pub fn show_active_review(&mut self, cx: &mut Context<Self>) {
        self.comments.view = panel::View::default();
        self.comments.menu = None;
        cx.emit(EditorEvent::ShowComments { focus_draft: false });
        cx.notify();
    }

    fn write_comment(&mut self, change: Change, cx: &mut Context<Self>) {
        self.submit_comment(change, false, cx).detach();
    }

    // All writers share one sidecar baseline. An agent completion must never
    // consume or retarget the user's in-progress comment composer.
    pub fn submit_comment(
        &mut self,
        change: Change,
        agent: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<MessageKey>, String>> {
        if !self.can_write_comments() {
            self.comments
                .notice
                .get_or_insert_with(|| i18n::t!("comments.not_ready").into());
            self.refresh_comments(cx);
            cx.notify();
            return Task::ready(Err("document_busy".into()));
        }
        let path = self.comment_path();
        self.comments.generation += 1;
        self.comments.state = SidecarState::Writing;
        self.sync_comments(cx);
        self.comments.notice = None;
        let draft_revision = self
            .comments
            .draft
            .as_ref()
            .filter(|_| !agent)
            .map(|d| d.input.read(cx).revision());
        let history_changed = matches!(change, Change::Delete(Delete::Session(_)));
        let completed = if let Change::Complete(id) = &change {
            Some((*id, self.buffer.snapshot()))
        } else {
            None
        };
        let request = self.comments.session.begin_write(change);
        let snapshot = self.buffer.snapshot();
        let task = cx
            .background_executor()
            .spawn(async move { request.run(path.as_deref(), &snapshot.rope) });
        cx.notify();
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            entity
                .update(cx, |editor, cx| {
                    let previous =
                        std::mem::replace(&mut editor.comments.state, SidecarState::Ready);
                    let posted = match editor.comments.session.finish_write(result) {
                        Ok((index_changed, posted)) => {
                            if index_changed {
                                editor.comments.rebuild_highlights();
                            }
                            if let (Some(key), Some(rev), Some(draft)) =
                                (posted, draft_revision, &mut editor.comments.draft)
                            {
                                let was_new = matches!(draft.target, Target::New { .. });
                                if draft.input.read(cx).revision() == rev {
                                    let input = draft.input.read(cx).focus.clone();
                                    editor.comments.draft = None;
                                    cx.emit(EditorEvent::CommentPosted(input));
                                } else if let Some(saved) =
                                    key.get(editor.comments.session.review())
                                {
                                    // Continued typing edits the message that just landed.
                                    draft.target = Target::Edit(key);
                                    draft.message.clone_from(saved);
                                }
                                if was_new {
                                    editor.comments.reveal =
                                        bubbles::CardReveal::ScrollTo(key.thread);
                                }
                            }
                            if let Some((id, snapshot)) = completed {
                                cx.emit(EditorEvent::ReviewCompleted(id, snapshot));
                            } else if history_changed {
                                cx.emit(EditorEvent::ReviewHistoryChanged);
                            }
                            Ok(posted)
                        }
                        Err(err) => {
                            let error = err.to_string();
                            editor.comment_error(err, cx);
                            Err(error)
                        }
                    };
                    editor.sync_comments(cx);
                    if let SidecarState::WritingThenSave { save_as } = previous {
                        editor.save_document(save_as, cx);
                    } else {
                        editor.refresh_comments(cx);
                    }
                    cx.notify();
                    posted
                })
                .map_err(|_| "document_closed".to_string())?
        })
    }
}
