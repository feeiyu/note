//! One annotation session per Markdown tab. Only byte ranges participate in
//! text history: undoing text must never undo somebody's reply or resolution.
use super::*;
use note_comments::{
    Comment, Location, Locations, Review, Status, Uuid,
    storage::{self, Baseline},
};
use std::{
    collections::{HashMap, VecDeque},
    io,
};

mod bubbles;
mod panel;
mod rows;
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
pub(super) struct MessageKey {
    thread: Uuid,
    message: Uuid,
}

impl MessageKey {
    fn get(self, file: &Review) -> Option<&Comment> {
        file.threads
            .iter()
            .find(|t| t.id == self.thread)?
            .comments
            .iter()
            .find(|c| c.id == self.message)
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
    file: Arc<Review>,
    baseline: Baseline,
    locations: Arc<Locations>,
    // Edits outside every quote preserve both quote contents and relative order.
    // This is not the generation used to reject stale sidecar I/O.
    row_revision: u64,
    history: VecDeque<(u64, Arc<Locations>)>,
    open: bubbles::OpenAnchors,
    hover: bubbles::Hover,
    reveal: bubbles::CardReveal<Task<()>>,
    state: SidecarState,
    pub(super) generation: u64,
    notice: Option<Arc<str>>,
    draft: Option<Draft>,
    show_resolved: bool,
    scroll: ScrollHandle,
}

/// One tab's posted discussions and their live locations at a document revision.
#[derive(Clone, PartialEq)]
pub struct CommentSnapshot {
    file: Arc<Review>,
    baseline: Baseline,
    locations: Arc<Locations>,
}

type Saved = (Arc<Review>, Baseline);

impl CommentSnapshot {
    pub(super) fn reset_disk_baseline(&mut self) {
        self.baseline = None;
    }

    fn checkpoint(&self, rope: &Rope) -> io::Result<Review> {
        let mut next = self.file.as_ref().clone();
        next.checkpoint(rope, &self.locations)?;
        Ok(next)
    }

    /// Session I/O runs off the UI thread. Use the same bounded format as a sidecar.
    pub fn encode(&self, rope: &Rope) -> io::Result<String> {
        storage::encode(&self.checkpoint(rope)?)
    }

    pub fn decode(data: &str, rope: &Rope) -> io::Result<Self> {
        let file = storage::decode(data.as_bytes())?;
        Ok(Self {
            locations: Arc::new(file.locate(rope)),
            file: Arc::new(file),
            baseline: None,
        })
    }

    pub(super) fn save(self, path: &std::path::Path, rope: &Rope) -> io::Result<Option<Saved>> {
        let next = self.checkpoint(rope)?;
        // An unchanged untitled review still needs its first companion file.
        if self.baseline.is_some() && next == *self.file {
            return Ok(None);
        }
        let baseline = storage::write(&storage::path_for(path), &next, self.baseline)?;
        Ok(Some((Arc::new(next), baseline)))
    }
}

impl Comments {
    fn snapshot(&self) -> CommentSnapshot {
        CommentSnapshot {
            file: self.file.clone(),
            locations: self.locations.clone(),
            baseline: self.baseline,
        }
    }

    pub(super) fn restore(&mut self, snapshot: CommentSnapshot) {
        self.locations = snapshot.locations;
        self.file = snapshot.file;
        self.baseline = None;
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

    fn positions_mut(&mut self) -> impl Iterator<Item = &mut Arc<Locations>> {
        std::iter::once(&mut self.locations)
            .chain(self.history.iter_mut().map(|(_, positions)| positions))
    }

    fn forget_position(&mut self, id: Uuid) {
        for positions in self.positions_mut() {
            if positions.contains_key(&id) {
                Arc::make_mut(positions).remove(&id);
            }
        }
    }

    fn remember(&mut self, revision: u64) {
        if !self.locations.is_empty() {
            self.history.push_back((revision, self.locations.clone()));
            if self.history.len() > text::HISTORY_LIMIT {
                self.history.pop_front();
            }
        }
    }

    fn rebuild_highlights(&mut self) {
        self.open.rebuild(&self.file, &self.locations);
        self.hover.invalidate();
    }

    /// The hover index stores thread indices. Only geometry, membership/order
    /// and resolution affect it; changing message text must not cancel a hover.
    fn install_review(&mut self, file: Review, baseline: Baseline, relocated: bool) {
        let indexed = |t: &note_comments::Thread| (t.id, t.status);
        let rebuild = relocated
            || self
                .file
                .threads
                .iter()
                .map(indexed)
                .ne(file.threads.iter().map(indexed));
        self.file = Arc::new(file);
        self.baseline = baseline;
        if rebuild {
            self.rebuild_highlights();
        }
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
            && self.comments.file.threads.len() == threads
            && self
                .comments
                .locations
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
        self.path.is_none() && !self.comments.file.threads.is_empty()
    }

    pub(super) fn untitled_comments(&self) -> Option<CommentSnapshot> {
        self.has_untitled_comments()
            .then(|| self.comments.snapshot())
    }

    pub fn comments_saving(&self) -> bool {
        self.comments.writing() || (self.saving && !self.comments.file.threads.is_empty())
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
        if self.comments.file.threads.is_empty() && self.comments.locations.is_empty() {
            return;
        }
        let restored = history_target.and_then(|target| {
            let index = self
                .comments
                .history
                .iter()
                .position(|(rev, _)| *rev == target)?;
            Some(self.comments.history.remove(index)?.1)
        });
        if history_target.is_some() || self.buffer.history_target_revision(false) == Some(before) {
            self.comments.remember(before);
        }
        let mut reproject = restored.is_some();
        let locations = Arc::make_mut(&mut self.comments.locations);
        for span in spans {
            for location in locations.values_mut() {
                reproject |= location.apply(span);
            }
        }
        if let Some(restored) = restored {
            locations.extend(Arc::unwrap_or_clone(restored));
        }
        if reproject {
            self.comments.row_revision += 1;
        }
        self.comments.rebuild_highlights();
    }

    pub(super) fn comment_checkpoint(&mut self) -> Option<CommentSnapshot> {
        self.comments.generation += 1;
        ((self.path.is_none() || self.comments.state == SidecarState::Ready)
            && !self.comments.file.threads.is_empty())
        .then(|| self.comments.snapshot())
    }

    pub(super) fn accept_comment_checkpoint(
        &mut self,
        result: io::Result<Option<Saved>>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(Some((file, baseline))) => {
                self.comments.file = file;
                self.comments.baseline = baseline;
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
        self.comments.locations = Arc::default();
        self.comments.row_revision += 1;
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
        let previous = self.comments.baseline;
        let previous_file = self.comments.file.clone();
        let complete = self.comments.state == SidecarState::Ready
            && self.comments.locations.len() == self.comments.file.threads.len();
        let snapshot = self.buffer.snapshot();
        let revision = snapshot.revision;
        let read_path = path.clone();
        let task = cx.background_executor().spawn(async move {
            let (file, baseline) = storage::read(&read_path)?;
            Ok::<_, io::Error>((!complete || previous != baseline).then(|| {
                let (locations, invalidated) =
                    binding_updates(&previous_file, &file, complete, &snapshot.rope);
                (file, baseline, locations, invalidated)
            }))
        });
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
                        Ok(Some((file, baseline, located, invalidated))) => {
                            let relocated = !located.is_empty();
                            if relocated && revision != editor.buffer.snapshot().revision {
                                return editor.refresh_comments(cx);
                            }
                            for id in invalidated {
                                editor.comments.forget_position(id);
                            }
                            for (id, location) in located {
                                Arc::make_mut(&mut editor.comments.locations)
                                    .entry(id)
                                    .or_insert(location);
                            }
                            if editor.comments.state == SidecarState::Ready
                                && editor.comments.baseline != baseline
                                && editor.comments.draft.is_some()
                            {
                                editor.comments.notice = Some(i18n::t!("comments.conflict").into());
                            } else if editor.comments.state == SidecarState::Unavailable {
                                editor.comments.notice = None;
                            }
                            editor.comments.install_review(file, baseline, relocated);
                            editor.comments.state = SidecarState::Ready;
                            cx.notify();
                        }
                        Ok(None) => {}
                        Err(error) => {
                            editor.comments.state = SidecarState::Unavailable;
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
                let Some(t) = self.comments.file.threads.iter().find(|t| t.id == id) else {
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
                .get(&self.comments.file)
                .is_none_or(|c| c.body != draft.message.body)
        {
            self.comments.notice = Some(i18n::t!("comments.edit_changed").into());
            cx.notify();
            return;
        }
        self.write_comment(
            Change::Post(
                target,
                Comment {
                    body,
                    ..draft.message.clone()
                },
                draft.input.read(cx).revision(),
            ),
            cx,
        );
    }

    fn confirm_delete_comment(
        &mut self,
        delete: Delete,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.comments.draft.as_ref().is_some_and(|d| match delete {
            Delete::Thread(id) => d.target.thread() == Some(id),
            Delete::Reply(key) => d.target.composer() == Compose::Edit(key),
        }) {
            self.comments.notice = Some(i18n::t!("comments.finish_draft").into());
            cx.notify();
            return;
        }
        let review = self.comments.file.clone();
        let (title, detail, label) = match delete {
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
                        if !Arc::ptr_eq(&editor.comments.file, &review) {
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

    fn write_comment(&mut self, change: Change, cx: &mut Context<Self>) {
        if !self.can_write_comments() {
            self.comments
                .notice
                .get_or_insert_with(|| i18n::t!("comments.not_ready").into());
            self.refresh_comments(cx);
            cx.notify();
            return;
        }
        let path = self.comment_path();
        self.comments.generation += 1;
        self.comments.state = SidecarState::Writing;
        self.comments.notice = None;
        // Track a proposed binding while its write is in flight, including
        // edits/undo made before it acquires its durable thread ID. A failed
        // reattach must leave the previously committed binding untouched.
        let selection = match &change {
            Change::Post(Target::New { start, end, .. }, _, _) => Some(*start..*end),
            Change::Reattach(_, range) => Some(range.clone()),
            _ => None,
        };
        let provisional = selection.map(|range| {
            let key = Uuid::new_v4();
            Arc::make_mut(&mut self.comments.locations).insert(key, Location::Attached(range));
            key
        });
        let expected = self.comments.baseline;
        let removed = match &change {
            Change::Delete(Delete::Thread(id)) => Some(*id),
            _ => None,
        };
        let previous = self.comments.file.clone();
        let snapshot = self.buffer.snapshot();
        let task = cx.background_executor().spawn(async move {
            let mut file = previous.as_ref().clone();
            let mut rebound = None;
            let mut posted = None;
            match change {
                Change::Post(target, message, draft_revision) => {
                    let message_id = message.id;
                    let thread = match target {
                        Target::New { start, end, .. } => {
                            let id = file.add(&snapshot.rope, start..end, message)?;
                            rebound = Some(id);
                            id
                        }
                        Target::Reply(id) => {
                            file.thread_mut(id)?.comments.push(message);
                            id
                        }
                        Target::Edit(key) => {
                            let existing = file
                                .thread_mut(key.thread)?
                                .comments
                                .iter_mut()
                                .find(|c| c.id == key.message)
                                .ok_or_else(|| io::Error::other("comment no longer exists"))?;
                            existing.body = message.body;
                            key.thread
                        }
                    };
                    posted = Some((
                        draft_revision,
                        MessageKey {
                            thread,
                            message: message_id,
                        },
                    ));
                }
                Change::Delete(Delete::Thread(id)) => file.threads.retain(|t| t.id != id),
                Change::Delete(Delete::Reply(key)) => {
                    let messages = &mut file.thread_mut(key.thread)?.comments;
                    let at = messages
                        .iter()
                        .position(|c| c.id == key.message)
                        .filter(|i| *i > 0)
                        .ok_or_else(|| io::Error::other("reply no longer exists"))?;
                    messages.remove(at);
                }
                Change::Status(id, status) => file.thread_mut(id)?.status = status,
                Change::Reattach(id, range) => {
                    file.reattach(id, &snapshot.rope, range)?;
                    rebound = Some(id);
                }
            }
            let baseline = if let Some(path) = path {
                storage::write(&path, &file, expected)?
            } else {
                // Enforce the same validation and size limit before accepting
                // a post that currently has only session storage.
                storage::encode(&file)?;
                None
            };
            Ok::<_, io::Error>((file, baseline, rebound, posted))
        });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            entity
                .update(cx, |editor, cx| {
                    let previous =
                        std::mem::replace(&mut editor.comments.state, SidecarState::Ready);
                    match result {
                        Ok((file, baseline, rebound, posted)) => {
                            if let Some(id) = removed {
                                editor.comments.forget_position(id);
                            }
                            if let (Some(id), Some(key)) = (rebound, provisional) {
                                for positions in editor
                                    .comments
                                    .positions_mut()
                                    .filter(|p| p.contains_key(&id) || p.contains_key(&key))
                                {
                                    let positions = Arc::make_mut(positions);
                                    positions.remove(&id);
                                    if let Some(location) = positions.remove(&key) {
                                        positions.insert(id, location);
                                    }
                                }
                            }
                            editor
                                .comments
                                .install_review(file, baseline, rebound.is_some());
                            if let (Some((rev, key)), Some(draft)) =
                                (posted, &mut editor.comments.draft)
                            {
                                let was_new = matches!(draft.target, Target::New { .. });
                                if draft.input.read(cx).revision() == rev {
                                    editor.comments.draft = None;
                                } else if let Some(saved) = key.get(&editor.comments.file) {
                                    // Continued typing edits the message that just landed.
                                    draft.target = Target::Edit(key);
                                    draft.message.clone_from(saved);
                                }
                                if was_new {
                                    editor.comments.reveal =
                                        bubbles::CardReveal::ScrollTo(key.thread);
                                }
                            }
                        }
                        Err(err) => {
                            if let Some(key) = provisional {
                                editor.comments.forget_position(key);
                            }
                            editor.comment_error(err, cx);
                        }
                    }
                    if let SidecarState::WritingThenSave { save_as } = previous {
                        editor.save_document(save_as, cx);
                    } else {
                        editor.refresh_comments(cx);
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum Delete {
    Thread(Uuid),
    Reply(MessageKey),
}

enum Change {
    Post(Target, Comment, u64),
    Delete(Delete),
    Status(Uuid, Status),
    Reattach(Uuid, Range<usize>),
}

/// Compare bindings on the I/O worker. Replies, resolutions and reordering
/// neither rescan the Markdown nor replace live positions in an unsaved buffer.
fn binding_updates(
    previous: &Review,
    next: &Review,
    complete: bool,
    rope: &Rope,
) -> (Locations, Vec<Uuid>) {
    let mut old: HashMap<_, _> = previous.threads.iter().map(|t| (t.id, t)).collect();
    let mut invalidated = Vec::new();
    let locations = next.locate_matching(rope, |thread| match old.remove(&thread.id) {
        Some(t) if t.anchor == thread.anchor && t.detached == thread.detached => !complete,
        Some(_) => {
            invalidated.push(thread.id);
            true
        }
        None => true,
    });
    invalidated.extend(old.into_keys()); // Removed threads must also leave undo history.
    (locations, invalidated)
}
