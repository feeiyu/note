//! Shared read-only text layout for standalone snapshots and comparisons.
//! Only pairs compute a diff or expose comparison commands.
mod model;
mod outline;
mod previews;
mod render;
mod selection;
mod viewport;

use super::*;
use crate::local_history::VersionId;
use gpui::prelude::*;
use i18n::t;
use model::{Comparison, DisplayIndex};
use note_comments::Uuid;
use std::{path::Path, rc::Rc};
use ui::Icon;

struct ReviewTab {
    source: usize,
    file: String,
    round: Option<usize>,
    edit: Option<usize>,
}

impl ReviewTab {
    fn suffix(&self) -> String {
        match (self.round, self.edit) {
            (Some(round), Some(edit)) => format!("({edit}/{round})"),
            (Some(round), None) => format!("({round})"),
            (None, _) => format!("({})", t!("compare.review_session")),
        }
    }

    fn scope(&self) -> String {
        match (self.round, self.edit) {
            (Some(round), Some(edit)) => t!("compare.review_edit", round = round, edit = edit),
            (Some(round), None) => t!("compare.review_round", round = round),
            (None, _) => t!("compare.review_session").into(),
        }
    }
}

#[derive(Clone)]
pub(super) struct Input {
    pub path: PathBuf,
    pub version: Option<(VersionId, String)>,
    pub unsaved: bool,
    pub review_label: Option<&'static str>,
    pub snapshot: text::Snapshot,
}

type Side<'a> = (&'a Path, Option<VersionId>);

impl Input {
    fn side(&self) -> Side<'_> {
        (&self.path, self.version.as_ref().map(|(id, _)| *id))
    }

    fn review_pair(
        stored: local_history::review::Snapshots,
        path: PathBuf,
        current: text::Snapshot,
    ) -> [Self; 2] {
        // Keep real paths for relative media. Labels follow their snapshots
        // when swapping the two sides, independently of the layout.
        let (left, right, after) = match stored.after {
            Some(after) if stored.round_number.is_none() => {
                ("compare.review_start", "compare.review_end", after)
            }
            Some(after) => ("compare.review_before", "compare.review_after", after),
            None => ("compare.review_start", "compare.review_current", current),
        };
        [
            Self {
                path: path.clone(),
                unsaved: false,
                version: None,
                review_label: Some(left),
                snapshot: stored.before,
            },
            Self {
                path,
                unsaved: false,
                version: None,
                review_label: Some(right),
                snapshot: after,
            },
        ]
    }
}

enum Source {
    Open(Input),
    Disk(PathBuf),
}

impl Source {
    fn load(self) -> Result<Input, String> {
        match self {
            Self::Open(input) => Ok(input),
            Self::Disk(path) => {
                if !path.is_file() {
                    return Err(i18n::display_path(&path));
                }
                let buffer = text::Buffer::open(&path)
                    .map_err(|err| format!("{} — {err}", i18n::display_path(&path)))?;
                Ok(Input {
                    path,
                    version: None,
                    review_label: None,
                    unsaved: false,
                    snapshot: buffer.snapshot(),
                })
            }
        }
    }
}

impl Workspace {
    // Match by the two resources, not tab text or current left/right order.
    pub(super) fn comparison_tab(
        &self,
        sides: [Side<'_>; 2],
        cx: &App,
    ) -> Option<(usize, Entity<ReadOnlyText>, bool)> {
        self.tabs.iter().find_map(|tab| {
            let DocumentView::Compare(view) = &tab.editor else {
                return None;
            };
            if view.read(cx).review.is_some() {
                return None;
            }
            let current = view.read(cx).inputs.each_ref().map(Input::side);
            let reversed = current != sides;
            if reversed && current != [sides[1], sides[0]] {
                return None;
            }
            Some((tab.id, view.clone(), reversed))
        })
    }

    pub(super) fn open_comparison(
        &mut self,
        owner: Option<usize>,
        left: Input,
        right: Input,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut inputs = [left, right];
        // Recheck after I/O: another request may have opened or swapped the tab.
        if let Some((id, view, reversed)) =
            self.comparison_tab(inputs.each_ref().map(Input::side), cx)
        {
            if reversed {
                inputs.swap(0, 1);
            }
            view.update(cx, |view, cx| {
                view.history_owner = owner;
                view.refresh(
                    inputs.map(|input| input.version.is_none().then_some(input)),
                    cx,
                )
            });
            self.activate(id, window, cx);
            return;
        }
        let view = cx.new(|cx| {
            let mut view = ReadOnlyText::new(inputs, window, cx);
            view.history_owner = owner;
            view
        });
        self.register_tab(&view, DocumentView::Compare, None, window, cx, |_, _, _| {
            Subscription::new(|| {})
        });
    }

    pub(crate) fn show_review_diff(
        &mut self,
        source: usize,
        session: Uuid,
        change: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self
            .tabs
            .iter()
            .find(|tab| tab.id == source)
            .and_then(|tab| tab.editor.text())
            .map(|editor| editor.read(cx))
        else {
            return;
        };
        let (Some(path), Some(current)) = (
            editor.path().map(ToOwned::to_owned),
            editor.markdown_snapshot(),
        ) else {
            return;
        };
        if !editor.review().sessions.iter().any(|s| s.id == session) {
            return;
        }
        let file = editor.display_name();
        let result = self.timeline.enqueue(move |store| {
            let stored = store.review_snapshots(&path, session, change)?;
            let tab = ReviewTab {
                source,
                file,
                round: stored.round_number,
                edit: stored.edit_number,
            };
            Ok((Input::review_pair(stored, path, current), tab))
        });
        cx.spawn_in(window, async move |workspace, cx| {
            let result = result.await;
            workspace
                .update_in(cx, |this, window, cx| match result {
                    Ok((inputs, tab)) => this.open_review_comparison(inputs, tab, window, cx),
                    Err(error) => {
                        let message = if error.kind() == std::io::ErrorKind::NotFound {
                            t!("compare.review_missing").to_owned()
                        } else {
                            error.to_string()
                        };
                        drop(window.prompt(
                            PromptLevel::Warning,
                            t!("files.open_failed"),
                            Some(&message),
                            &[t!("common.ok")],
                            cx,
                        ));
                    }
                })
                .ok();
        })
        .detach();
    }

    fn open_review_comparison(
        &mut self,
        inputs: [Input; 2],
        review: ReviewTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Snapshots remain usable even if the editor closed while loading.
        let insert_at = self
            .tabs
            .iter()
            .position(|t| t.id == review.source)
            .filter(|i| self.tabs[*i].pane == self.panes.active)
            .map(|index| {
                (index + 1).max(
                    self.tabs
                        .iter()
                        .rposition(|t| t.pane == self.panes.active && t.pinned)
                        .map_or(0, |i| i + 1),
                )
            });
        let view = cx.new(|cx| {
            let mut view = ReadOnlyText::new(inputs, window, cx);
            view.review = Some(review);
            view
        });
        self.register_tab(&view, DocumentView::Compare, None, window, cx, |_, _, _| {
            Subscription::new(|| {})
        });
        if let Some(index) = insert_at {
            self.reposition_tab(self.tabs.len() - 1, index, false, cx);
        }
    }

    pub(super) fn compare_selected(
        &mut self,
        _: &crate::project_actions::CompareSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.folders.menu = None;
        let Some(paths) = self.folders.comparison_paths() else {
            return;
        };
        let previous = self
            .comparison_tab(paths.map(|p| (p.as_path(), None)), cx)
            .map(|(_, view, reversed)| {
                let mut snapshots = view
                    .read(cx)
                    .inputs
                    .each_ref()
                    .map(|input| input.snapshot.clone());
                if reversed {
                    snapshots.swap(0, 1);
                }
                snapshots
            });
        let [Some(left), Some(right)] = paths.map(|path| {
            let path = path.clone();
            let canonical = crate::workspace::canonical_path(path.clone());
            let editor = self
                .tabs
                .iter()
                .find(|tab| tab.path(cx) == Some(canonical.as_path()))
                .and_then(|tab| tab.editor.text());
            match editor {
                Some(editor) => {
                    let editor = editor.read(cx);
                    Some(Source::Open(Input {
                        path,
                        version: None,
                        review_label: None,
                        unsaved: editor.is_dirty(),
                        snapshot: editor.markdown_snapshot()?,
                    }))
                }
                None => Some(Source::Disk(path)),
            }
        }) else {
            // Do not substitute stale disk contents for a pending editor.
            self.show_transient_notice(i18n::Message::new("files.busy"), cx);
            return;
        };
        // Opening a comparison does not open the two documents as editor tabs.
        cx.spawn_in(window, async move |workspace, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut inputs = [left.load()?, right.load()?];
                    // Disk loads create fresh ropes. Compare them off the UI
                    // thread and retain unchanged snapshots and scroll state.
                    if let Some(previous) = previous {
                        for (input, old) in inputs.iter_mut().zip(previous) {
                            if input.snapshot.rope == old.rope {
                                input.snapshot = old;
                            }
                        }
                    }
                    Ok::<_, String>(inputs)
                })
                .await;
            workspace
                .update_in(cx, |this, window, cx| match result {
                    Ok([left, right]) => this.open_comparison(None, left, right, window, cx),
                    Err(error) => {
                        drop(window.prompt(
                            PromptLevel::Warning,
                            t!("files.open_failed"),
                            Some(&error),
                            &[t!("common.ok")],
                            cx,
                        ));
                    }
                })
                .ok();
        })
        .detach();
    }
}

// Only one navigation intent can own the scroll position at a time.
#[derive(Clone, Copy)]
enum Navigation {
    FollowScroll,
    Heading(usize),
    RevealChange,
}

/// Snapshots reuse the read-only text layout, selection and media caches.
#[derive(Clone)]
enum Inputs {
    Pair([Input; 2]),
    Single { input: Input, markdown: bool },
}

impl Inputs {
    fn each_ref(&self) -> [&Input; 2] {
        match self {
            Self::Pair(pair) => pair.each_ref(),
            Self::Single { input, .. } => [input, input],
        }
    }
}

impl std::ops::Index<usize> for Inputs {
    type Output = Input;
    fn index(&self, index: usize) -> &Input {
        self.each_ref()[index]
    }
}

pub(super) struct ReadOnlyText {
    pub(super) focus: FocusHandle,
    review: Option<ReviewTab>,
    history_owner: Option<usize>,
    viewport: viewport::Viewport,
    outline: outline::Outline,
    inputs: Inputs,
    loading: bool,
    navigation: Navigation,
    generation: usize,
    diff: Rc<Comparison>,
    previews: previews::Previews,
    selection: selection::Selection,
    index: Rc<DisplayIndex>,
    list: ListState,
    current: usize,
    split: bool,
    source: bool,
    typography: settings::Typography,
}

impl ReadOnlyText {
    fn new(inputs: [Input; 2], window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::create(Inputs::Pair(inputs), window, cx)
    }

    pub(super) fn snapshot(
        path: PathBuf,
        snapshot: text::Snapshot,
        markdown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = Input {
            path,
            snapshot,
            unsaved: false,
            version: None,
            review_label: None,
        };
        Self::create(Inputs::Single { input, markdown }, window, cx)
    }

    fn single(&self) -> bool {
        matches!(self.inputs, Inputs::Single { .. })
    }

    fn create(inputs: Inputs, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let split = matches!(inputs, Inputs::Pair(_)) && window.viewport_size().width >= px(860.);
        let source = matches!(
            inputs,
            Inputs::Single {
                markdown: false,
                ..
            }
        );
        let mut view = Self {
            focus,
            review: None,
            history_owner: None,
            viewport: viewport::Viewport::new(window.viewport_size().width),
            outline: Default::default(),
            inputs,
            loading: false,
            navigation: Navigation::FollowScroll,
            generation: 0,
            diff: Rc::default(),
            previews: Default::default(),
            selection: Default::default(),
            index: Rc::default(),
            list: ListState::new(0, ListAlignment::Top, px(160.)),
            current: 0,
            split,
            source,
            typography: settings::get(cx).resolved_typography(&theme::theme(cx)),
        };
        cx.on_release(|this, cx| this.previews.clear(cx)).detach();
        let owner = cx.weak_entity();
        view.list.set_scroll_handler(move |_, _, cx| {
            owner
                .update(cx, |this, cx| {
                    this.navigation = Navigation::FollowScroll;
                    cx.notify();
                })
                .ok();
        });
        view.compute(cx);
        view
    }

    pub(super) fn history_origin(&self) -> Option<(usize, &std::path::Path)> {
        Some((
            self.history_owner.or_else(|| self.review_source())?,
            &self.inputs[0].path,
        ))
    }

    pub(super) fn revisit_history(&mut self, owner: usize, current: Input, cx: &mut Context<Self>) {
        self.history_owner = Some(owner);
        // Historical sides are immutable, including after the source file
        // has been closed and reopened under a new editor tab ID.
        if let Inputs::Pair(inputs) = &self.inputs
            && let Some(side) = inputs.iter().position(|input| input.version.is_none())
        {
            let mut updates = [None, None];
            updates[side] = Some(current);
            self.refresh(updates, cx);
        }
    }

    fn refresh(&mut self, updates: [Option<Input>; 2], cx: &mut Context<Self>) {
        let mut changed = false;
        let Inputs::Pair(inputs) = &mut self.inputs else {
            return;
        };
        for (side, update) in inputs.iter_mut().zip(updates) {
            if let Some(update) = update {
                changed |= !side.snapshot.rope.is_instance(&update.snapshot.rope);
                *side = update;
            }
        }
        if changed {
            self.compute(cx);
        }
    }

    pub(super) fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.selection.end_drag();
        self.end_drag();
        cx.notify();
    }

    fn compute(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let inputs = self.inputs.clone();
        self.generation += 1;
        let generation = self.generation;
        self.selection.clear();
        self.navigation = Navigation::FollowScroll;
        self.loading = true;
        cx.spawn(async move |view, cx| {
            let diff = cx
                .background_executor()
                .spawn(async move {
                    match inputs {
                        Inputs::Single { input, markdown } => {
                            Comparison::single(&input.snapshot, markdown)
                        }
                        Inputs::Pair(pair) => Comparison::new(pair.map(|input| input.snapshot)),
                    }
                })
                .await;
            view.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                this.current = 0;
                this.previews.clear(cx);
                this.diff = Rc::new(diff);
                this.rebuild();
                this.jump(0);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn rebuild(&mut self) {
        self.selection.clear();
        self.end_drag();
        self.index = Rc::new(DisplayIndex::new(&self.diff, self.split, self.source));
        self.list.reset_with_uniform_height(
            self.index.len,
            px(f32::from(self.typography.document.line_height)),
        );
    }

    // Use a source line as the anchor across both folding and reordering.
    fn anchor(&self, item: usize) -> Option<(usize, usize)> {
        let (i, only) = self.index.item(item);
        let pair = self.diff.pairs(self.source).get(i)?;
        let side = only.unwrap_or_else(|| usize::from(pair.rows[0].is_none()));
        Some((side, pair.rows[side]?))
    }

    // A language label moves between the closing and opening fence. Map only
    // the active change, leaving the viewport anchored to the same source row.
    fn change_anchor(&self, source: bool) -> Option<(usize, usize)> {
        let item = self.index.changes.get(self.current)?.start;
        let (side, row) = self.anchor(item)?;
        if source != self.source
            && let Some(lines) = &self.diff.lines[side][row].block.fence_lines
        {
            let (open, close) = (lines.start, lines.end - 1);
            let (from, to) = if source { (close, open) } else { (open, close) };
            if row == from
                && self
                    .diff
                    .pairs(false)
                    .iter()
                    .any(|pair| pair.languages.is_some() && pair.rows[side] == Some(close))
            {
                return Some((side, to));
            }
        }
        Some((side, row))
    }

    fn set_layout(&mut self, split: bool, source: bool, cx: &mut Context<Self>) {
        if (split, source) == (self.split, self.source) {
            return;
        }
        if self.split == split && !self.diff.has_rendered_index() {
            self.source = source;
            self.selection.clear();
            self.list.remeasure();
        } else {
            let top = self.anchor(self.list.logical_scroll_top().item_ix);
            let current = self.change_anchor(source);
            self.split = split;
            self.source = source;
            self.rebuild();
            let position = |(side, row)| self.index.position(side, row);
            if let Some(item) = current.and_then(position) {
                self.current = self
                    .index
                    .changes
                    .partition_point(|change| change.end <= item)
                    .min(self.index.changes.len().saturating_sub(1));
            }
            let item = self
                .target_item()
                .or_else(|| top.and_then(position))
                .unwrap_or(0);
            self.scroll_to(item);
        }
        cx.notify();
    }

    fn scroll_to(&self, item_ix: usize) {
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(0.),
        });
    }

    fn jump(&mut self, direction: isize) {
        let count = self.index.changes.len();
        if count == 0 {
            return;
        }
        self.navigation = Navigation::RevealChange;
        self.current = (self.current as isize + direction).rem_euclid(count as isize) as usize;
        self.scroll_to(self.index.changes[self.current].start.saturating_sub(3));
    }

    // The tab can truncate each file name independently while retaining
    // both timestamps and the unsaved marker.
    pub(super) fn tab_parts(&self) -> [(String, String); 2] {
        self.inputs.each_ref().map(|input| {
            let file = input
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let suffix = match input.version.as_ref() {
                Some((_, time)) => format!("({time})"),
                None if self.history_owner.is_some() && input.unsaved => {
                    format!("({})", t!("compare.unsaved"))
                }
                _ => String::new(),
            };
            (file, suffix)
        })
    }

    fn names(&self) -> [String; 2] {
        if let [Some(left), Some(right)] = self.inputs.each_ref().map(|input| input.review_label) {
            return [t!(left).to_owned(), t!(right).to_owned()];
        }
        self.tab_parts().map(|(file, suffix)| file + &suffix)
    }

    pub(super) fn review_source(&self) -> Option<usize> {
        self.review.as_ref().map(|tab| tab.source)
    }

    pub(super) fn review_title(&self) -> Option<(&str, String)> {
        self.review
            .as_ref()
            .map(|tab| (tab.file.as_str(), tab.suffix()))
    }

    pub(super) fn display_name(&self) -> String {
        if let Some((file, suffix)) = self.review_title() {
            return format!("{file} {suffix}");
        }

        let [left, right] = self.names();
        format!("{left} ↔ {right}")
    }

    pub(super) fn tab_tooltip(&self) -> String {
        if let Some(tab) = &self.review {
            return format!(
                "{} · {}\n{}",
                tab.file,
                tab.scope(),
                self.names().join(" <--> ")
            );
        }

        let paths = self.inputs.each_ref().map(|input| {
            let mut path = i18n::display_path(&input.path);
            if let Some((_, label)) = &input.version {
                path.push_str(&format!("  ({label})"));
            } else if input.unsaved {
                path.push_str(&format!("  ({})", t!("compare.unsaved")));
            }
            path
        });
        format!(
            "{}  {}\n{}  {}",
            t!("compare.old"),
            paths[0],
            t!("compare.new"),
            paths[1]
        )
    }

    fn toolbar(&self, ready: bool, cx: &Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let changes = self.index.changes.len();
        let can_jump = ready && changes > 0;
        let button = |key, icon, label, selected, disabled| {
            ui::icon_button(key, icon, label, selected, disabled, &theme).size(ui::u(26.))
        };
        let separator = || div().mx_1().w_px().h(ui::u(16.)).bg(rgb(theme.border));
        div()
            .flex()
            .items_center()
            .gap_1()
            .h(ui::u(36.))
            .flex_none()
            .px_2()
            .bg(rgb(theme.title_bar))
            .border_b_1()
            .border_color(rgb(theme.border))
            .children(
                [
                    ("compare.split", Icon::SplitColumns, true),
                    ("compare.unified", Icon::SplitRows, false),
                ]
                .map(|(key, icon, split)| {
                    button(key, icon, t!(key), self.split == split, false).on_click(
                        cx.listener(move |this, _, _, cx| this.set_layout(split, this.source, cx)),
                    )
                }),
            )
            .child(separator())
            .child(
                button(
                    "compare.source",
                    Icon::PreviewCode,
                    if self.source {
                        t!("compare.rendered")
                    } else {
                        t!("compare.source")
                    },
                    self.source,
                    false,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.set_layout(this.split, !this.source, cx)),
                ),
            )
            .child(separator())
            .child(
                button("compare-swap", Icon::Swap, t!("compare.swap"), false, false).on_click(
                    cx.listener(|this, _, _, cx| {
                        let Inputs::Pair(inputs) = &mut this.inputs else {
                            return;
                        };
                        inputs.swap(0, 1);
                        this.outline.swap();
                        this.compute(cx)
                    }),
                ),
            )
            .child(div().flex_1())
            .when(ready && changes == 0, |el| {
                el.child(div().text_color(rgb(theme.muted)).child(t!("compare.same")))
            })
            .when(ready, |el| {
                el.children([(1, "+"), (0, "-")].map(|(side, sign)| {
                    div()
                        .mx_1()
                        .text_color(render::ink(side, theme))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{sign}{}", self.diff.counts[side]))
                }))
            })
            .children(
                [
                    ("compare.prev", Icon::ArrowUp, -1),
                    ("compare.next", Icon::ArrowDown, 1),
                ]
                .map(|(key, icon, direction)| {
                    button(key, icon, t!(key), false, !can_jump).when(can_jump, |b| {
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            this.jump(direction);
                            cx.notify();
                        }))
                    })
                }),
            )
    }
}

impl Render for ReadOnlyText {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let typography = settings::get(cx).resolved_typography(&theme);
        if self.typography != typography {
            self.typography = typography.clone();
            self.list.remeasure();
        }
        let ready = !self.loading;
        let mut root = div()
            .debug_selector({
                let single = self.single();
                move || {
                    if single {
                        "text-snapshot".into()
                    } else {
                        "compare-view".into()
                    }
                }
            })
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(theme.background))
            .font(ui::font(cx))
            .text_size(ui::u(13.))
            .text_color(rgb(theme.text))
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                if matches!(
                    key.key.as_str(),
                    "home" | "end" | "down" | "up" | "pageup" | "pagedown"
                ) {
                    this.navigation = Navigation::FollowScroll;
                }
                match key.key.as_str() {
                    "escape" => this.selection.clear(),
                    "c" if key.modifiers.control || key.modifiers.platform => {
                        this.execute(editor::Command::Copy, cx)
                    }
                    "a" if key.modifiers.control || key.modifiers.platform => {
                        this.execute(editor::Command::SelectAll, cx)
                    }
                    "/" | "slash"
                        if (key.modifiers.control || key.modifiers.platform)
                            && !key.modifiers.alt
                            && !key.modifiers.shift
                            && !matches!(
                                this.inputs,
                                Inputs::Single {
                                    markdown: false,
                                    ..
                                }
                            ) =>
                    {
                        this.set_layout(this.split, !this.source, cx);
                    }
                    "f7" => this.jump(if key.modifiers.shift { -1 } else { 1 }),
                    "home" => this.scroll_to(0),
                    "end" => this.list.scroll_to_end(),
                    "down" => this.list.scroll_by(px(36.)),
                    "up" => this.list.scroll_by(px(-36.)),
                    "pageup" => this
                        .list
                        .scroll_by(-this.list.viewport_bounds().size.height * 0.9),
                    "pagedown" => this
                        .list
                        .scroll_by(this.list.viewport_bounds().size.height * 0.9),
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .when(!self.single(), |el| el.child(self.toolbar(ready, cx)));
        if ready {
            let diff = self.diff.clone();
            let index = self.index.clone();
            self.previews.begin_frame(&typography, cx);
            let view = render::Layout {
                selection: self.selection.clone(),
                owner: cx.weak_entity(),
                widths: self.widths(cx),
                markers: Default::default(),
                tables: Default::default(),
                snapshots: self.inputs.each_ref().map(|i| i.snapshot.clone()),
                split: self.split,
                single: self.single(),
                source: self.source,
                current: self.current,
                theme,
                typography: Rc::new(typography),
            };
            root = root.child(
                self.viewport(
                    self.selectable_list(
                        list(self.list.clone(), move |i, window, cx| {
                            view.item(i, &diff, index.item(i), window, cx)
                        })
                        .flex_1()
                        .min_h_0()
                        .w_full(),
                        cx,
                    ),
                    cx,
                ),
            );
        } else {
            root = root.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_col()
                    .gap_2()
                    .text_color(rgb(theme.muted))
                    .child(t!("compare.loading")),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::{ReadOnlyText, Workspace};
    use gpui::{TestAppContext, VisualTestContext};

    pub(super) fn input(path: impl Into<std::path::PathBuf>, text: &str) -> super::Input {
        super::Input {
            path: path.into(),
            version: None,
            review_label: None,
            unsaved: false,
            snapshot: text::Buffer::new(text::Rope::from_str(text)).snapshot(),
        }
    }

    fn clipboard(visual: &mut VisualTestContext) -> String {
        visual.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap())
    }

    pub(super) fn click(visual: &mut VisualTestContext, selector: &'static str) {
        let bounds = visual.debug_bounds(selector).unwrap();
        visual.simulate_click(bounds.center(), Default::default());
        visual.run_until_parked();
    }

    #[gpui::test]
    fn review_comparison_uses_the_buffer_only_for_an_active_session(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let pair = |after: Option<text::Snapshot>| {
            super::Input::review_pair(
                crate::local_history::review::Snapshots {
                    round_number: after.is_some().then_some(1),
                    edit_number: after.is_some().then_some(1),
                    before: input("draft.md", "# Original").snapshot,
                    after,
                },
                "renamed.md".into(),
                input("renamed.md", "# Unsaved").snapshot,
            )
        };
        let [left, right] = pair(None);
        assert_eq!(left.review_label, Some("compare.review_start"));
        assert_eq!(right.path, std::path::Path::new("renamed.md"));
        assert_eq!(right.snapshot.rope, "# Unsaved");

        let inputs = pair(Some(input("draft.md", "# Edited").snapshot));
        let (view, visual) = cx.add_window_view(|window, cx| ReadOnlyText::new(inputs, window, cx));
        visual.run_until_parked();
        click(visual, "compare.split");
        view.read_with(visual, |v, _| {
            assert!(v.split && !v.source);
            assert_eq!(v.inputs[1].snapshot.rope, "# Edited");
            assert_eq!(v.inputs[1].path, std::path::Path::new("renamed.md"));
            assert_eq!(v.diff.counts, [1, 1]);
        });
        click(visual, "compare.unified");
        click(visual, "compare.source");
        click(visual, "compare-swap");
        view.read_with(visual, |v, _| {
            assert!(!v.split && v.source);
            assert_eq!(v.inputs[0].review_label, Some("compare.review_after"));
            assert_eq!(v.inputs[0].snapshot.rope, "# Edited");
            assert_eq!(v.inputs[1].snapshot.rope, "# Original");
        });
    }

    #[gpui::test]
    fn review_tabs_and_their_source_close_independently(cx: &mut TestAppContext) {
        cx.update(|cx| {
            theme::init(cx);
            i18n::set_language(i18n::Language::English);
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("draft.md");
        std::fs::write(&path, "original").unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![path], window, cx));
        visual.run_until_parked();
        visual.simulate_input("changed");
        let editor = workspace.read_with(visual, |w, _| w.tabs[0].editor.clone());
        let open = |edit: Option<usize>, visual: &mut VisualTestContext| {
            workspace.update_in(visual, |w, window, cx| {
                let tab = super::ReviewTab {
                    source: 0,
                    file: "draft.md".into(),
                    round: Some(2),
                    edit,
                };
                let pair = super::Input::review_pair(
                    crate::local_history::review::Snapshots {
                        round_number: Some(2),
                        edit_number: edit,
                        before: input("", "before").snapshot,
                        after: Some(input("", "after").snapshot),
                    },
                    "draft.md".into(),
                    input("", "current").snapshot,
                );
                w.open_review_comparison(pair, tab, window, cx);
            });
            visual.run_until_parked();
        };
        open(None, visual);
        workspace.read_with(visual, |w, cx| {
            let super::DocumentView::Compare(diff) = &w.tabs[1].editor else {
                panic!()
            };
            assert_eq!(
                diff.read(cx).tab_tooltip(),
                "draft.md · Round 2 changes\nBefore edit <--> After edit"
            );
        });
        click(visual, "file-tab-0");
        open(Some(3), visual);
        assert!(
            visual
                .debug_bounds("tab-icon-2-icons/file_diff.svg")
                .is_some()
        );
        workspace.read_with(visual, |w, cx| {
            let super::DocumentView::Compare(diff) = &w.tabs[1].editor else {
                panic!()
            };
            assert_eq!(
                diff.read(cx).tab_tooltip(),
                "draft.md · Round 2 · Edit 3\nBefore edit <--> After edit"
            );
        });
        click(visual, "compare-swap");
        workspace.read_with(visual, |w, cx| {
            assert_eq!(w.tabs.iter().map(|t| t.id).collect::<Vec<_>>(), [0, 2, 1]);
            assert_eq!(w.tabs[1].editor.read(cx).display_name(), "draft.md (3/2)");
            assert_eq!(w.tabs[2].editor.read(cx).display_name(), "draft.md (2)");
            let super::DocumentView::Compare(diff) = &w.tabs[1].editor else {
                panic!()
            };
            assert_eq!(
                diff.read(cx).tab_tooltip(),
                "draft.md · Round 2 · Edit 3\nAfter edit <--> Before edit"
            );
        });
        click(visual, "close-tab-0");
        visual.simulate_prompt_answer(i18n::t!("common.cancel"));
        visual.run_until_parked();
        workspace.update_in(visual, |w, window, cx| {
            assert_eq!(w.tabs.len(), 3);
            w.close_tab(2, window, cx);
            assert_eq!(w.active, 0);
            assert_eq!(w.tabs[0].editor, editor);
            assert!(w.tabs[0].editor.read(cx).is_dirty());
            assert_eq!(w.tabs.len(), 2);
        });
        visual.simulate_keystrokes("ctrl-s");
        visual.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("draft.md")).unwrap(),
            "changedoriginal"
        );
        open(Some(4), visual);
        click(visual, "close-tab-0");
        click(visual, "compare-swap");
        workspace.read_with(visual, |w, cx| {
            assert_eq!(w.tabs.iter().map(|t| t.id).collect::<Vec<_>>(), [3, 1]);
            assert_eq!(w.active, 3);
            let super::DocumentView::Compare(diff) = &w.tabs[0].editor else {
                panic!()
            };
            assert_eq!(diff.read(cx).inputs[0].snapshot.rope, "after");
        });
        visual.simulate_keystrokes("ctrl-w");
        visual.run_until_parked();
        workspace.read_with(visual, |w, cx| {
            assert_eq!(w.active, 1);
            let super::DocumentView::Compare(diff) = &w.tabs[0].editor else {
                panic!()
            };
            assert_eq!(diff.read(cx).inputs[1].snapshot.rope, "after");
        });
        i18n::set_language(i18n::Language::System);
    }

    #[gpui::test]
    fn tree_comparison_preserves_click_order_and_is_read_only(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let before = dir.path().join("原稿.md");
        let after = dir.path().join("修订.md");
        let old = "# 中文\n原文\n相同\n末尾\n";
        let new = "# 中文\n新文\n相同\n末尾\n新增\n";
        std::fs::write(&before, old).unwrap();
        std::fs::write(&after, new).unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![dir.path().into()], window, cx));
        visual.run_until_parked();
        // The tree sorts 修订 before 原稿. Compare in click order, not tree order.
        toggle_file(visual, "directory-row-2");
        toggle_file(visual, "directory-row-1");
        right_click(visual, "directory-row-1");
        assert!(visual.debug_bounds("directory-focus-border-1").is_some());
        assert!(visual.debug_bounds("directory-focus-border-2").is_some());
        assert!(visual.debug_bounds("project-command-1").is_none());
        assert!(workspace.read_with(visual, |w, _| w.tabs.is_empty()));
        click(visual, "project-command-0");
        let view = workspace.read_with(visual, |w, _| {
            assert_eq!(w.tabs.len(), 1);
            let super::DocumentView::Compare(view) = &w.tabs[0].editor else {
                panic!()
            };
            view.clone()
        });
        click(visual, "compare.split");
        view.read_with(visual, |v, _| {
            assert_eq!(v.display_name(), "原稿.md ↔ 修订.md");
            assert_eq!(v.diff.counts, [1, 2]);
            assert_eq!(v.index.len, 5);
            assert!(!v.source && v.split);
        });
        click(visual, "compare.next");
        click(visual, "compare.unified");
        click(visual, "compare.source");
        view.read_with(visual, |v, _| {
            assert_eq!(v.current, 1);
            assert!(v.source && !v.split);
            assert_eq!(v.index.len, 6);
        });
        visual.simulate_keystrokes("f7");
        assert_eq!(view.read_with(visual, |v, _| v.current), 0);
        click(visual, "compare.prev");
        assert_eq!(view.read_with(visual, |v, _| v.current), 1);
        click(visual, "compare-swap");
        visual.simulate_keystrokes("a backspace ctrl-s");
        assert_eq!(view.read_with(visual, |v, _| v.diff.counts), [2, 1]);
        assert_eq!(
            view.read_with(visual, |v, _| v.display_name()),
            "修订.md ↔ 原稿.md"
        );
        assert!(visual.debug_bounds("compare-copy").is_none());
        let tooltip = view.read_with(visual, |v, _| v.tab_tooltip());
        let mut lines = tooltip.lines();
        assert!(lines.next().unwrap().ends_with(&i18n::display_path(&after)));
        assert!(
            lines
                .next()
                .unwrap()
                .ends_with(&i18n::display_path(&before))
        );
        visual.simulate_keystrokes("escape");
        assert_eq!(std::fs::read_to_string(before).unwrap(), old);
        assert_eq!(std::fs::read_to_string(after).unwrap(), new);
    }

    #[gpui::test]
    fn outline_follows_the_chosen_file_across_layouts_and_source(cx: &mut TestAppContext) {
        use crate::{commands::Command, docks::Panel};
        use gpui::{px, size};

        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let tail = "普通段落\n\n".repeat(45);
        for (file, title, extra) in [("a.md", "旧版", ""), ("b.md", "新版", "新增说明\n\n")]
        {
            let text = format!(
                "# 文档\n\n```md\n# 示例\n```\n\n| 名称 |\n| --- |\n| 内容 |\n\n{extra}{tail}## **{title}**\n\n### 子标题\n\n{tail}"
            );
            std::fs::write(dir.path().join(file), text).unwrap();
        }
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![dir.path().into()], window, cx));
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.run_until_parked();
        toggle_file(visual, "directory-row-1");
        toggle_file(visual, "directory-row-2");
        right_click(visual, "directory-row-2");
        click(visual, "project-command-0");
        let view = workspace.read_with(visual, |w, cx| {
            assert!(Command::TogglePanel(Panel::Outline).enabled(w, cx));
            assert!(!Command::TogglePanel(Panel::Comments).enabled(w, cx));
            let super::DocumentView::Compare(view) = &w.tabs[0].editor else {
                panic!()
            };
            view.clone()
        });
        assert!(visual.debug_bounds("toggle-comments").is_none());
        visual.simulate_keystrokes("ctrl-shift-o");
        visual.run_until_parked();
        assert!(visual.debug_bounds("outline-card").is_some());
        let check = |visual: &mut VisualTestContext, side: usize, title: &str| {
            view.read_with(visual, |v, _| {
                let top = v.list.logical_scroll_top().item_ix;
                assert_eq!(v.target_item(), Some(top));
                let (index, only) = v.index.item(top);
                assert!(only.is_none_or(|s| s == side));
                let headings = &v.diff.outlines[side];
                assert_eq!(headings.len(), 3);
                assert_eq!(headings[1].title, title);
                assert_eq!(
                    v.diff.pairs(v.source)[index].rows[side],
                    Some(headings[1].line)
                );
            });
        };
        click(visual, "outline-heading-1");
        check(visual, 1, "新版");
        assert!(visual.debug_bounds("outline-heading-2").is_some());
        click(visual, "compare.unified");
        check(visual, 1, "新版");
        visual.simulate_keystrokes("ctrl-/");
        visual.run_until_parked();
        check(visual, 1, "新版");
        let switch_outline = |visual: &mut VisualTestContext| {
            let body = visual.debug_bounds("outline-card").unwrap().center();
            visual.simulate_mouse_move(body, None, Default::default());
            visual.run_until_parked();
            click(visual, "compare-outline-switch");
        };
        switch_outline(visual);
        assert!(visual.debug_bounds("outline-heading-2").is_none());
        click(visual, "outline-heading-1");
        check(visual, 0, "旧版");
        click(visual, "compare.source");
        check(visual, 0, "旧版");
        switch_outline(visual);
        click(visual, "outline-heading-1");
        check(visual, 1, "新版");
        switch_outline(visual);
        click(visual, "compare-swap");
        click(visual, "outline-heading-1");
        check(visual, 0, "新版");
        click(visual, "toggle-outline-panel");
        assert!(visual.debug_bounds("outline-card").is_none());
    }

    #[gpui::test]
    fn copy_uses_the_selected_column_and_rendered_or_literal_bytes(cx: &mut TestAppContext) {
        use gpui::{MouseButton, point, px};
        cx.update(theme::init);
        let sources = ["**中文**初稿\n第二行\n", "**中文**修订\n第二行\n"];
        let tabs = sources.map(|text| input("稿件.md", text));
        let (view, visual) = cx.add_window_view(|window, cx| ReadOnlyText::new(tabs, window, cx));
        visual.run_until_parked();
        click(visual, "compare.split");
        let (start, end) = view.read_with(visual, |v, _| {
            let hits = v.selection.hits.borrow();
            let cell = hits
                .iter()
                .find(|h| h.side == 0 && h.start.item == 0)
                .unwrap();
            let next = hits
                .iter()
                .find(|h| h.side == 0 && h.start.item == 1)
                .unwrap();
            (
                point(cell.bounds.left() + px(1.), cell.bounds.center().y),
                point(next.bounds.right() - px(2.), next.bounds.center().y),
            )
        });
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        visual.simulate_keystrokes("ctrl-c");
        assert_eq!(clipboard(visual), "中文初稿\n第二行");
        click(visual, "compare.source");
        visual.simulate_keystrokes("ctrl-a ctrl-c");
        assert_eq!(clipboard(visual), sources[0]);
        click(visual, "compare.unified");
        visual.simulate_keystrokes("ctrl-/");
        visual.simulate_keystrokes("ctrl-a ctrl-c");
        assert_eq!(clipboard(visual), "中文初稿\n中文修订\n第二行");
    }

    #[gpui::test]
    fn changed_code_blocks_hide_fences_and_keep_body_blank_lines(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "说明\n\n```bash\necho one\n\necho two\n```\n\n结束";
        for side in 0..2 {
            let mut inputs = [input("旧.md", ""), input("新.md", "")];
            inputs[side] = input("示例.md", source);
            let (view, visual) =
                cx.add_window_view(|window, cx| ReadOnlyText::new(inputs, window, cx));
            visual.run_until_parked();
            for mode in ["compare.split", "compare.unified"] {
                click(visual, mode);
                let check = |visual: &mut VisualTestContext, rows: &[&str]| {
                    view.read_with(visual, |v, _| {
                        let hits = v.selection.hits.borrow();
                        let visible: Vec<_> = hits
                            .iter()
                            .filter(|h| h.side == side)
                            .map(|h| h.content.text.as_str())
                            .collect();
                        assert_eq!(visible, rows);
                    });
                };
                check(visual, &["说明", "echo one", "", "echo two", "结束"]);
                if side == 1 || mode == "compare.unified" {
                    visual.simulate_keystrokes("ctrl-a ctrl-c");
                    assert_eq!(clipboard(visual), "说明\n\necho one\n\necho two\n\n结束");
                }
                click(visual, "compare.source");
                check(visual, &source.lines().collect::<Vec<_>>());
                click(visual, "compare.source");
            }
        }
    }

    #[gpui::test]
    fn language_change_shows_both_footers_and_preserves_literal_fences(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let inputs = ["rust", "c++"]
            .map(|lang| input("示例.md", &format!("```{lang}\nstruct Demo {{}}\n```")));
        let (view, visual) = cx.add_window_view(|window, cx| ReadOnlyText::new(inputs, window, cx));
        visual.run_until_parked();
        for mode in ["compare.split", "compare.unified"] {
            click(visual, mode);
            assert!(visual.debug_bounds("compare-language-0").is_some());
            assert!(visual.debug_bounds("compare-language-1").is_some());
            visual.simulate_keystrokes("ctrl-a ctrl-c");
            assert_eq!(clipboard(visual), "struct Demo {}");
            click(visual, "compare.source");
            assert!(visual.debug_bounds("compare-language-1").is_none());
            view.read_with(visual, |v, _| {
                assert!(v.source);
                assert!(
                    v.selection
                        .hits
                        .borrow()
                        .iter()
                        .any(|h| h.content.text == "```c++")
                );
            });
            click(visual, "compare.source");
        }
    }

    #[gpui::test]
    fn copy_uses_displayed_table_columns_even_for_ragged_rows(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let text = "| 名称 | 版本 |\n| --- | --- |\n| 甲 | **乙** | 隐藏 |\n| 丁 |\n| 戊 | 己 |";
        let inputs = ["原稿.md", "修订.md"].map(|name| input(name, text));
        let (_, visual) = cx.add_window_view(|window, cx| ReadOnlyText::new(inputs, window, cx));
        visual.run_until_parked();
        for mode in ["compare.split", "compare.unified"] {
            click(visual, mode);
            visual.simulate_keystrokes("ctrl-a ctrl-c");
            assert_eq!(clipboard(visual), "名称\t版本\n甲\t乙\n丁\t\n戊\t己");
        }
        visual.simulate_keystrokes("ctrl-/ ctrl-a ctrl-c");
        assert_eq!(clipboard(visual), text);
    }

    #[gpui::test]
    fn multi_click_selects_visible_words_and_rows_in_both_layouts(cx: &mut TestAppContext) {
        use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, point, px};

        cx.update(theme::init);
        let inputs = ["原稿", "修订"].map(|name| input(format!("{name}.md"), &format!(
                "- **Python** {name}指南\n\n| 名称 | 版本 | 平台 |\n| --- | --- | --- |\n| Linux | **24** {name} | x86 |"
            )));
        let (view, visual) = cx.add_window_view(|window, cx| ReadOnlyText::new(inputs, window, cx));
        visual.run_until_parked();
        let select = |visual: &mut VisualTestContext, side, line: &str, word: &str, click_count| {
            let position = view.read_with(visual, |v, _| {
                let hits = v.selection.hits.borrow();
                let hit = hits
                    .iter()
                    .find(|h| h.side == side && h.content.text.contains(line))
                    .unwrap();
                // Hit the trailing edge of the word, near the next insertion point.
                let end = hit.content.text.find(word).unwrap() + word.len();
                hit.content.origin + hit.content.layout.position(end) + point(px(-1.), px(5.))
            });
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count,
                modifiers: Default::default(),
                first_mouse: false,
            });
            visual.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position,
                click_count,
                modifiers: Default::default(),
            });
            visual.simulate_keystrokes("ctrl-c");
            clipboard(visual)
        };
        for mode in ["compare.split", "compare.unified"] {
            click(visual, mode);
            assert_eq!(select(visual, 0, "原稿", "Python", 2), "Python");
            assert_eq!(select(visual, 1, "修订", "修", 2), "修");
            assert_eq!(select(visual, 1, "修订", "订", 3), "• Python 修订指南");
            assert_eq!(select(visual, 0, "Linux", "Linux", 3), "Linux");
            assert_eq!(select(visual, 1, "24", "24", 3), "24 修订");
            assert_eq!(select(visual, 0, "24", "24", 3), "24 原稿");
            assert_eq!(select(visual, 1, "x86", "x86", 3), "x86");
            assert_eq!(select(visual, 1, "版本", "版", 3), "版本");
            click(visual, "compare.source");
            assert_eq!(select(visual, 0, "原稿", "Python", 2), "Python");
            assert_eq!(select(visual, 0, "原稿", "原", 3), "- **Python** 原稿指南");
            click(visual, "compare.source");
        }
    }

    #[gpui::test]
    fn relative_images_and_math_render_and_copy_in_both_layouts(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let tabs = ["1", "2"].map(|n| {
            let folder = dir.path().join(n);
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join(format!("plot-{n}.svg")),
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="12"><rect width="20" height="12" fill="blue"/></svg>"#).unwrap();
            let source = format!("参数 $x^{n}$\n\n![图](plot-{n}.svg)\n\n$$\ny = x^{n}\n$$\n");
            input(folder.join("公式.md"), &source)
        });
        let (view, visual) = cx.add_window_view(|window, cx| ReadOnlyText::new(tabs, window, cx));
        visual.run_until_parked();
        for mode in ["compare.split", "compare.unified"] {
            click(visual, mode);
            view.read_with(visual, |v, _| {
                assert_eq!(v.diff.counts, [3, 3]);
                for side in 0..2 {
                    assert!(
                        v.selection
                            .hits
                            .borrow()
                            .iter()
                            .any(|hit| hit.side == side && !hit.objects.is_empty())
                    );
                }
            });
            assert!(visual.debug_bounds("compare-image-0").is_some());
            assert!(visual.debug_bounds("compare-formula-1").is_some());
            for (target, expected) in [
                ("compare-image-1", "![图](plot-2.svg)"),
                ("compare-formula-0", "$$\ny = x^1\n$$"),
            ] {
                click(visual, target);
                visual.simulate_keystrokes("ctrl-c");
                assert_eq!(clipboard(visual), expected);
            }
            click(visual, "compare.source");
            assert!(visual.debug_bounds("compare-image-1").is_none());
            assert!(visual.debug_bounds("compare-formula-0").is_none());
            view.read_with(visual, |v, _| {
                assert_eq!(v.diff.ranges(v.source).last(), Some(&(5..6)));
                assert!(
                    v.selection
                        .hits
                        .borrow()
                        .iter()
                        .all(|hit| hit.objects.is_empty())
                );
            });
            click(visual, "compare.source");
        }
    }

    #[gpui::test]
    fn mermaid_renders_both_versions_and_copies_fenced_source(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let tabs = ["旧版", "新版"].map(|label| {
            let source = format!("```mermaid\nflowchart LR\nA[开始] --> B[{label}]\n```\n\n说明");
            input("图.md", &source)
        });
        let (view, visual) = cx.add_window_view(|window, cx| ReadOnlyText::new(tabs, window, cx));
        visual.run_until_parked();
        for mode in ["compare.split", "compare.unified"] {
            click(visual, mode);
            assert!(visual.debug_bounds("compare-diagram-0").is_some());
            click(visual, "compare-diagram-1");
            visual.simulate_keystrokes("ctrl-c");
            let copied = clipboard(visual);
            assert_eq!(copied, "```mermaid\nflowchart LR\nA[开始] --> B[新版]\n```");
        }
        click(visual, "compare.source");
        assert!(visual.debug_bounds("compare-diagram-1").is_none());
        view.read_with(visual, |v, _| {
            let ranges = v.diff.ranges(v.source);
            assert_eq!(ranges.len(), 1);
            assert_eq!(ranges[0], 2..3);
        });
    }

    fn toggle_file(visual: &mut VisualTestContext, row: &'static str) {
        let center = visual.debug_bounds(row).unwrap().center();
        visual.simulate_click(
            center,
            gpui::Modifiers {
                control: true,
                ..Default::default()
            },
        );
        visual.run_until_parked();
    }

    fn right_click(visual: &mut VisualTestContext, row: &'static str) {
        let center = visual.debug_bounds(row).unwrap().center();
        visual.simulate_mouse_down(center, gpui::MouseButton::Right, Default::default());
        visual.simulate_mouse_up(center, gpui::MouseButton::Right, Default::default());
        visual.run_until_parked();
    }

    #[gpui::test]
    fn repeated_file_comparison_keeps_swapped_layout_and_refreshes_changed_disk_text(
        cx: &mut TestAppContext,
    ) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.md");
        std::fs::write(&a, "old").unwrap();
        std::fs::write(dir.path().join("b.md"), "other").unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![dir.path().into()], window, cx));
        visual.run_until_parked();
        let compare = |v: &mut VisualTestContext| {
            toggle_file(v, "directory-row-1");
            toggle_file(v, "directory-row-2");
            right_click(v, "directory-row-1");
            click(v, "project-command-0");
        };
        compare(visual);
        click(visual, "compare.source");
        click(visual, "compare.unified");
        click(visual, "compare-swap");
        let view = workspace.read_with(visual, |w, _| {
            let super::DocumentView::Compare(view) = w.active_menu_document().unwrap() else {
                panic!()
            };
            view.clone()
        });
        let generation = view.read_with(visual, |view, _| view.generation);
        compare(visual);
        view.read_with(visual, |view, _| assert_eq!(view.generation, generation));
        std::fs::write(&a, "updated").unwrap();
        compare(visual);
        workspace.read_with(visual, |w, cx| {
            assert_eq!(w.tabs.len(), 1);
            let view = view.read(cx);
            assert_eq!(view.display_name(), "b.md ↔ a.md");
            assert_eq!(view.diff.lines[1][0].text, "updated");
            assert!(view.source && !view.split);
        });
    }

    #[gpui::test]
    fn tree_comparison_uses_current_edits_and_preserves_tab_focus(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.md");
        std::fs::write(&file, "原稿").unwrap();
        std::fs::write(dir.path().join("b.md"), "修订").unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::new(vec![dir.path().into(), file.clone()], window, cx)
        });
        visual.run_until_parked();
        visual.simulate_input("未保存");
        click(visual, "directory-row-1");
        toggle_file(visual, "directory-row-2");
        right_click(visual, "directory-row-1");
        click(visual, "project-command-0");
        let compare = workspace.read_with(visual, |workspace, cx| {
            assert_eq!(cx.windows().len(), 1);
            assert_eq!(workspace.tabs.len(), 2);
            let super::DocumentView::Compare(view) = workspace.active_menu_document().unwrap()
            else {
                panic!()
            };
            view.clone()
        });
        compare.read_with(visual, |view, _| {
            assert_eq!(view.diff.lines[0][0].text, "未保存原稿");
            assert_eq!(view.diff.lines[1][0].text, "修订");
            assert!(view.inputs[0].unsaved);
            assert!(!view.inputs[1].unsaved);
        });
        assert!(
            visual
                .debug_bounds("tab-icon-1-icons/file_diff.svg")
                .is_some()
        );
        assert!(visual.debug_bounds("compare-files").is_none());
        click(visual, "toggle-project-panel");
        visual.simulate_keystrokes("ctrl-/");
        assert!(compare.read_with(visual, |view, _| view.source));
        visual.simulate_keystrokes("ctrl-w");
        visual.update(|window, cx| {
            let workspace = workspace.read(cx);
            assert_eq!(workspace.tabs.len(), 1);
            let editor = workspace.tabs[0].editor.read(cx);
            assert!(editor.is_dirty());
            assert!(editor.focus_handle().is_focused(window));
        });
        assert_eq!(std::fs::read_to_string(file).unwrap(), "原稿");
    }

    #[gpui::test]
    fn context_comparison_can_replace_the_base_without_opening_files(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.md", "b.md", "c.md", "d.excalidraw.md"] {
            std::fs::write(dir.path().join(name), name).unwrap();
        }
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![dir.path().into()], window, cx));
        visual.run_until_parked();
        let label = visual.debug_bounds("directory-label-1").unwrap();
        right_click(visual, "directory-row-1");
        assert!(visual.debug_bounds("project-command-10").is_none());
        click(visual, "project-command-4");
        assert_eq!(visual.debug_bounds("directory-label-1").unwrap(), label);
        workspace.read_with(visual, |w, _| {
            assert_eq!(w.folders.comparison_base, Some(dir.path().join("a.md")));
        });
        right_click(visual, "directory-row-1");
        assert!(visual.debug_bounds("project-command-10").is_none());
        visual.simulate_keystrokes("escape");
        right_click(visual, "directory-row-4");
        assert!(visual.debug_bounds("project-command-9").is_none());
        visual.simulate_keystrokes("escape");

        right_click(visual, "directory-row-3");
        let manager = visual.debug_bounds("project-command-3").unwrap();
        let compare = visual.debug_bounds("project-command-4").unwrap();
        let select = visual.debug_bounds("project-command-5").unwrap();
        let copy = visual.debug_bounds("project-command-6").unwrap();
        assert!(manager.bottom() < compare.top());
        assert_eq!(compare.bottom(), select.top());
        assert!(select.bottom() < copy.top());
        click(visual, "project-command-5");
        workspace.read_with(visual, |w, _| {
            assert_eq!(w.folders.comparison_base, Some(dir.path().join("c.md")));
            assert!(w.tabs.is_empty());
        });
        right_click(visual, "directory-row-2");
        click(visual, "project-command-4");
        workspace.read_with(visual, |w, cx| {
            assert_eq!(w.tabs.len(), 1);
            let super::DocumentView::Compare(view) = &w.tabs[0].editor else {
                panic!()
            };
            assert_eq!(view.read(cx).display_name(), "c.md ↔ b.md");
        });

        // Ctrl selection takes precedence without replacing the comparison base.
        toggle_file(visual, "directory-row-2");
        toggle_file(visual, "directory-row-1");
        right_click(visual, "directory-row-1");
        assert!(visual.debug_bounds("project-command-1").is_none());
        click(visual, "project-command-0");
        workspace.read_with(visual, |w, cx| {
            let super::DocumentView::Compare(view) = w.active_menu_document().unwrap() else {
                panic!()
            };
            assert_eq!(view.read(cx).display_name(), "b.md ↔ a.md");
        });
        right_click(visual, "directory-row-3");
        visual.simulate_keystrokes("escape");
        workspace.read_with(visual, |w, _| {
            assert_eq!(w.folders.comparison_base, Some(dir.path().join("c.md")));
        });
        visual.simulate_keystrokes("escape");
        assert!(workspace.read_with(visual, |w, _| w.folders.comparison_base.is_none()));
    }

    #[gpui::test]
    fn comparison_base_follows_rename_and_clears_on_removal(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.md"), "示例").unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![dir.path().into()], window, cx));
        visual.run_until_parked();
        right_click(visual, "directory-row-1");
        click(visual, "project-command-4");
        visual.simulate_keystrokes("f2");
        visual.simulate_input("renamed");
        visual.simulate_keystrokes("enter");
        visual.run_until_parked();
        workspace.read_with(visual, |w, _| {
            assert_eq!(
                w.folders.comparison_base,
                Some(dir.path().join("renamed.md"))
            );
        });
        right_click(visual, "directory-row-1");
        click(visual, "project-command-9");
        visual.simulate_prompt_answer(i18n::t!("files.permanent"));
        visual.run_until_parked();
        assert!(workspace.read_with(visual, |w, _| w.folders.comparison_base.is_none()));
    }

    #[gpui::test]
    fn only_a_pair_of_markdown_files_can_be_compared(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.md", "b.md", "c.md", "d.excalidraw.md"] {
            std::fs::write(dir.path().join(name), name).unwrap();
        }
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![dir.path().into()], window, cx));
        visual.run_until_parked();
        for row in ["directory-row-1", "directory-row-2", "directory-row-3"] {
            toggle_file(visual, row);
        }
        right_click(visual, "directory-row-1");
        assert!(visual.debug_bounds("project-command-0").is_none());
        visual.simulate_keystrokes("escape");
        toggle_file(visual, "directory-row-3");
        assert!(workspace.read_with(visual, |w, _| w.folders.comparison_paths().is_some()));
        toggle_file(visual, "directory-row-2");
        toggle_file(visual, "directory-row-4");
        right_click(visual, "directory-row-4");
        assert!(visual.debug_bounds("project-command-0").is_none());
        visual.simulate_keystrokes("escape");
        right_click(visual, "directory-row-3");
        assert!(visual.debug_bounds("project-command-6").is_some());
        workspace.read_with(visual, |w, _| {
            assert!(w.folders.marked().is_empty());
            assert!(w.tabs.is_empty());
        });
    }
}
