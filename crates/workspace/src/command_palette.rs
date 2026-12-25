//! A one-shot picker over the same commands as the application menu.
use super::*;
use crate::commands::{Category, Command, Item, MenuAction};
use gpui::prelude::*;
use std::ops::Range;
use text_input::TextInput;

actions!(command_palette, [Toggle]);

struct Initialized;
impl Global for Initialized {}

pub(super) fn init(cx: &mut App) {
    if cx.has_global::<Initialized>() {
        return;
    }
    cx.set_global(Initialized);
    cx.bind_keys([KeyBinding::new(toggle_key(), Toggle, None)]);
}

fn toggle_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-shift-p"
    } else {
        "ctrl-shift-p"
    }
}

pub(super) struct Palette {
    input: Entity<TextInput>,
    return_focus: Option<FocusHandle>,
    candidates: Vec<Candidate>,
    query: String,
    matches: Vec<Match>,
    selected: usize,
    scroll: ScrollHandle,
    _input_observer: Subscription,
    _blur: Subscription,
    _activation: Subscription,
}

struct Candidate {
    item: Item,
    primary: Label,
    english: Option<Label>,
}

struct Label {
    text: SharedString,
    name_start: usize,
}

impl Label {
    fn new(locale: i18n::Locale, category: Category, item: &Item) -> Self {
        let category = locale.text(category.label());
        let separator = match locale {
            i18n::Locale::English => ": ",
            i18n::Locale::SimplifiedChinese => "：",
        };
        Self {
            text: format!("{category}{separator}{}", item.label.render(locale)).into(),
            name_start: category.len() + separator.len(),
        }
    }

    fn search(&self, pattern: &[char]) -> Option<(Score, Vec<Range<usize>>)> {
        let (score, mut ranges) =
            if let Some((score, mut ranges)) = fuzzy(&self.text[self.name_start..], pattern) {
                for range in &mut ranges {
                    range.start += self.name_start;
                    range.end += self.name_start;
                }
                (score, ranges)
            } else {
                let (score, ranges) = fuzzy(&self.text, pattern)?;
                // A category prefix should not outrank a literal match in the command name.
                (Score(score.0 + 2, score.1, score.2), ranges)
            };
        ranges.dedup(); // A lowercase expansion can map back to the same source char.
        Some((score, ranges))
    }
}

impl Candidate {
    fn collect(category: Category, workspace: &Workspace, cx: &App, into: &mut Vec<Self>) {
        for item in category.items(workspace, cx) {
            if !item.action.enabled(workspace, cx) {
                continue;
            }
            match item.action {
                MenuAction::Submenu(child) => Self::collect(child, workspace, cx, into),
                MenuAction::Run(Command::ShowPalette) => {}
                MenuAction::Run(_) => {
                    into.push(Self::new(category, item, i18n::__current_locale()))
                }
            }
        }
    }

    fn new(category: Category, item: Item, locale: i18n::Locale) -> Self {
        let primary = Label::new(locale, category, &item);
        let english = (locale != i18n::Locale::English)
            .then(|| Label::new(i18n::Locale::English, category, &item))
            .filter(|label| label.text != primary.text);
        Self {
            item,
            primary,
            english,
        }
    }

    fn search(&self, candidate: usize, pattern: &[char]) -> Option<Match> {
        let primary = self.primary.search(pattern);
        let english = self
            .english
            .as_ref()
            .and_then(|label| label.search(pattern));
        let score = primary
            .iter()
            .chain(&english)
            .map(|(score, _)| *score)
            .min()
            .or_else(|| {
                let (score, _) = fuzzy(&self.item.id, pattern)?;
                Some(Score(score.0 + 4, score.1, score.2))
            })?;
        Some(Match {
            candidate,
            score,
            primary: primary.map(|(_, ranges)| ranges).unwrap_or_default(),
            english: english.map(|(_, ranges)| ranges).unwrap_or_default(),
        })
    }
}

struct Match {
    candidate: usize,
    score: Score,
    primary: Vec<Range<usize>>,
    english: Vec<Range<usize>>,
}

// Prefer exact, prefix and substring matches before a gapped subsequence.
// Within a class, favor fewer gaps and earlier positions.
#[derive(Clone, Copy, Default, Eq, Ord, PartialEq, PartialOrd)]
struct Score(u8, usize, usize);

fn normalized(text: &str) -> impl Iterator<Item = (char, Range<usize>)> + '_ {
    text.char_indices()
        .filter(|(_, ch)| ch.is_alphanumeric())
        .flat_map(|(start, ch)| {
            let end = start + ch.len_utf8();
            ch.to_lowercase().map(move |lower| (lower, start..end))
        })
}

fn fuzzy(text: &str, query: &[char]) -> Option<(Score, Vec<Range<usize>>)> {
    if query.is_empty() {
        return Some((Score::default(), Vec::new()));
    }
    let chars: Vec<_> = normalized(text).collect();
    if query.len() > chars.len() {
        return None;
    }
    if let Some(start) = chars
        .windows(query.len())
        .position(|part| part.iter().map(|(ch, _)| ch).eq(query))
    {
        let class = if chars.len() == query.len() {
            0
        } else if start == 0 {
            1
        } else {
            2
        };
        let ranges = &chars[start..start + query.len()];
        return Some((
            Score(class, 0, start),
            ranges.iter().map(|(_, range)| range.clone()).collect(),
        ));
    }
    let mut remaining = chars.iter().enumerate();
    let mut highlights = Vec::with_capacity(query.len());
    let mut start = 0;
    let mut end = 0;
    for (index, expected) in query.iter().enumerate() {
        let (position, (_, range)) = remaining.find(|(_, (ch, _))| ch == expected)?;
        if index == 0 {
            start = position;
        }
        end = position;
        highlights.push(range.clone());
    }
    Some((Score(3, end + 1 - start - query.len(), start), highlights))
}

impl Palette {
    fn search(&mut self, query: String, recent: &[String]) {
        let pattern: Vec<_> = normalized(&query).map(|(ch, _)| ch).collect();
        self.query = query;
        self.selected = 0;
        self.scroll = ScrollHandle::new();
        self.matches = self
            .candidates
            .iter()
            .enumerate()
            .filter_map(|(index, candidate)| candidate.search(index, &pattern))
            .collect();
        self.matches.sort_by_key(|result| {
            let id = &self.candidates[result.candidate].item.id;
            (
                result.score,
                recent
                    .iter()
                    .position(|key| key == id)
                    .unwrap_or(usize::MAX),
            )
        });
    }
}

impl Workspace {
    pub(super) fn toggle_command_palette(
        &mut self,
        _: &Toggle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.command_palette.is_some() {
            self.dismiss_command_palette(window, cx);
            return;
        }

        self.dismiss_app_menu(window, cx);
        if self.tab_menu.take().is_some() || self.folders.menu.is_some() {
            self.focus_workspace(window, cx);
        }
        self.folders.menu = None;
        self.docks.dismiss();
        self.window_drag_pending = false;
        let return_focus = window.focused(cx);
        let input =
            cx.new(|cx| TextInput::standalone("", cx).localized("command_palette.placeholder"));
        let focus = input.read(cx).focus.clone();
        let input_observer = cx.observe(&input, |workspace, input, cx| {
            let Some(palette) = &mut workspace.command_palette else {
                return;
            };
            let query = input.read(cx).text.to_string();
            if query != palette.query {
                palette.search(query, &workspace.recent_commands);
                cx.notify();
            }
        });
        let blur = cx.on_focus_out(&focus, window, |workspace, _, _, cx| {
            workspace.command_palette = None;
            cx.notify();
        });
        let activation = cx.observe_window_activation(window, |workspace, window, cx| {
            if !window.is_window_active() {
                workspace.dismiss_command_palette(window, cx);
            }
        });
        let mut candidates = Vec::new();
        for category in Category::TOP_LEVEL {
            Candidate::collect(category, self, cx, &mut candidates);
        }
        let mut palette = Palette {
            input,
            return_focus,
            candidates,
            query: String::new(),
            matches: Vec::new(),
            selected: 0,
            scroll: ScrollHandle::new(),
            _input_observer: input_observer,
            _blur: blur,
            _activation: activation,
        };
        palette.search(String::new(), &self.recent_commands);
        self.command_palette = Some(palette);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn dismiss_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.command_palette.take() {
            self.restore_workspace_focus(palette.return_focus, window, cx);
            cx.notify();
        }
    }

    fn confirm_palette_command(
        &mut self,
        candidate: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(palette) = &self.command_palette else {
            return;
        };
        let item = &palette.candidates[candidate].item;
        let MenuAction::Run(command) = &item.action else {
            return;
        };
        if !command.enabled(self, cx) {
            return;
        }
        let command = command.clone();
        // History entries use positional IDs; they must not rank a different path later.
        if !matches!(command, Command::OpenRecent(..)) {
            self.recent_commands.retain(|id| id != &item.id);
            self.recent_commands.insert(0, item.id.clone());
            self.recent_commands.truncate(12);
        }
        self.dismiss_command_palette(window, cx);
        self.run_app_menu_command(command, window, cx);
    }

    fn palette_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        if key.modifiers.control || key.modifiers.platform || key.modifiers.alt {
            return;
        }
        match key.key.as_str() {
            "escape" | "tab" => self.dismiss_command_palette(window, cx),
            "enter" => {
                if let Some(result) = self
                    .command_palette
                    .as_ref()
                    .and_then(|palette| palette.matches.get(palette.selected))
                {
                    self.confirm_palette_command(result.candidate, window, cx);
                }
            }
            "up" | "down" => {
                let Some(palette) = &mut self.command_palette else {
                    return;
                };
                let len = palette.matches.len();
                if len > 0 {
                    let step = if key.key == "up" { len - 1 } else { 1 };
                    palette.selected = (palette.selected + step) % len;
                    palette.scroll.scroll_to_item(palette.selected);
                    cx.notify();
                }
            }
            _ => return, // Leave printable characters to GPUI's text input handler.
        }
        cx.stop_propagation();
    }

    pub(super) fn command_palette_view(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let palette = self.command_palette.as_ref()?;
        let theme = theme::theme(cx);
        let height = window.viewport_size().height;
        Some(
            deferred(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .justify_center()
                    .items_start()
                    .px(ui::u(12.))
                    .pt(ui::scaled(80., cx).min(height * 0.16))
                    .on_any_mouse_down(cx.listener(|workspace, _, window, cx| {
                        workspace.dismiss_command_palette(window, cx);
                        cx.stop_propagation();
                    }))
                    .child(
                        div()
                            .id("command-palette")
                            .debug_selector(|| "command-palette".into())
                            .aria_label(i18n::t!("command_palette.title"))
                            .occlude()
                            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                            .on_key_down(cx.listener(Self::palette_key_down))
                            .w_full()
                            .max_w(ui::u(560.))
                            .max_h(ui::scaled(440., cx).min(height * 0.76))
                            .flex()
                            .flex_col()
                            .rounded(ui::u(8.))
                            .overflow_hidden()
                            .shadow_lg()
                            .border_1()
                            .border_color(rgb(theme.border))
                            .bg(rgb(theme.menu))
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .px(ui::u(12.))
                                    .py(ui::u(8.))
                                    .border_b_1()
                                    .border_color(rgb(theme.border))
                                    .child(palette.input.clone()),
                            )
                            .child(
                                div()
                                    .id("command-palette-results")
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .track_scroll(&palette.scroll)
                                    .when(palette.matches.is_empty(), |list| {
                                        list.child(
                                            div()
                                                .debug_selector(|| "command-palette-empty".into())
                                                .p(ui::u(12.))
                                                .text_color(rgb(theme.muted))
                                                .child(i18n::t!("command_palette.no_matches")),
                                        )
                                    })
                                    .children(palette.matches.iter().enumerate().map(
                                        |(ix, result)| Self::palette_row(palette, ix, result, cx),
                                    )),
                            ),
                    ),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }

    fn palette_row(
        palette: &Palette,
        ix: usize,
        result: &Match,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = theme::theme(cx);
        let candidate = result.candidate;
        let row = &palette.candidates[candidate];
        let shortcut = row.item.shortcut(cx);
        let selector = format!("command-palette-item-{}", row.item.id);
        let label = |label: &Label, ranges: &[Range<usize>]| {
            StyledText::new(label.text.clone()).with_highlights(ranges.iter().cloned().map(
                |range| {
                    (
                        range,
                        HighlightStyle {
                            color: Some(rgb(theme.accent).into()),
                            font_weight: Some(FontWeight::BOLD),
                            ..Default::default()
                        },
                    )
                },
            ))
        };
        div()
            .id(("command-palette-row", candidate))
            .debug_selector(move || selector.clone())
            .h(ui::u(if row.english.is_some() { 44. } else { 30. }))
            .px(ui::u(12.))
            .flex()
            .items_center()
            .gap(ui::u(8.))
            .map(ui::menu_item(&theme, ix == palette.selected))
            .on_click(cx.listener(move |workspace, _, window, cx| {
                cx.stop_propagation();
                workspace.confirm_palette_command(candidate, window, cx);
            }))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(label(&row.primary, &result.primary)))
                    .when_some(row.english.as_ref(), |text, english| {
                        let selector = format!("command-palette-english-{}", row.item.id);
                        text.child(
                            div()
                                .debug_selector(move || selector.clone())
                                .truncate()
                                .text_size(ui::u(11.))
                                .text_color(rgb(theme.muted))
                                .child(label(english, &result.english)),
                        )
                    }),
            )
            .when_some(shortcut, |row, shortcut| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(ui::u(11.))
                        .text_color(rgb(theme.muted))
                        .child(shortcut),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Workspace, fuzzy, normalized, toggle_key};
    use gpui::{TestAppContext, VisualTestContext, px};

    fn open(visual: &mut VisualTestContext) {
        visual.simulate_keystrokes(toggle_key());
        let bounds = visual.debug_bounds("command-palette").unwrap();
        assert!(bounds.size.height > px(0.));
    }

    fn click(visual: &mut VisualTestContext, selector: &'static str) {
        let center = visual.debug_bounds(selector).unwrap().center();
        visual.simulate_click(center, Default::default());
    }

    #[test]
    fn fuzzy_ranks_contiguous_matches_and_keeps_unicode_byte_ranges() {
        let query = normalized("s_V").map(|(ch, _)| ch).collect::<Vec<_>>();
        let (gapped, ranges) = fuzzy("Save file", &query).unwrap();
        assert_eq!(ranges, [0..1, 2..3]);
        assert!(fuzzy("SV notes", &query).unwrap().0 < gapped);

        let query = normalized("文板").map(|(ch, _)| ch).collect::<Vec<_>>();
        let (_, ranges) = fuzzy("文件：白板", &query).unwrap();
        assert_eq!(ranges, [0..3, 12..15]);
    }

    #[gpui::test]
    fn keyboard_runs_the_selected_command_and_recent_result_is_first(cx: &mut TestAppContext) {
        cx.update(|cx| {
            theme::init(cx);
            i18n::set_language(i18n::Language::English);
        });
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));
        open(visual);
        assert!(
            visual
                .debug_bounds("command-palette-item-app_menu.save")
                .is_none()
        );
        visual.simulate_input("new");
        visual.simulate_keystrokes("down enter");
        assert!(visual.debug_bounds("command-palette").is_none());
        assert!(workspace.read_with(visual, |workspace, _| {
            workspace
                .active_menu_document()
                .unwrap()
                .drawing()
                .is_some()
        }));

        open(visual);
        workspace.read_with(visual, |workspace, _| {
            let palette = workspace.command_palette.as_ref().unwrap();
            let first = &palette.candidates[palette.matches[0].candidate];
            assert_eq!(first.item.id, "files.new_whiteboard");
            assert!(first.english.is_none());
            assert!(
                !palette
                    .candidates
                    .iter()
                    .any(|candidate| candidate.item.id == "editor.bold")
            );
            assert!(
                palette
                    .candidates
                    .iter()
                    .any(|candidate| candidate.item.id == "editor.copy")
            );
        });
        visual.simulate_keystrokes("escape");
    }

    #[gpui::test]
    fn help_menu_and_palette_both_request_an_update_check(cx: &mut TestAppContext) {
        cx.update(|cx| {
            theme::init(cx);
            i18n::set_language(i18n::Language::SimplifiedChinese);
        });
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        visual.update(|_, cx| {
            let calls = calls.clone();
            cx.subscribe(&workspace, move |_, _: &crate::CheckForUpdates, _| {
                calls.set(calls.get() + 1)
            })
            .detach();
        });
        click(visual, "title-app-icon");
        click(visual, "app_menu.help");
        click(visual, "app-menu-item-update.check");
        assert_eq!(calls.get(), 1);
        for query in ["检查更新", "Check for Updates"] {
            open(visual);
            visual.simulate_input(query);
            assert!(
                visual
                    .debug_bounds("command-palette-item-update.check")
                    .is_some()
            );
            visual.simulate_keystrokes("enter");
        }
        assert_eq!(calls.get(), 3);
    }

    #[gpui::test]
    fn menu_opens_palette_and_click_runs_a_localized_command(cx: &mut TestAppContext) {
        cx.update(|cx| {
            theme::init(cx);
            i18n::set_language(i18n::Language::SimplifiedChinese);
        });
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(Vec::new(), window, cx));
        click(visual, "title-app-icon");
        click(visual, "app_menu.view");
        click(visual, "app-menu-item-command_palette.title");
        assert!(visual.debug_bounds("app-menu").is_none());
        assert!(visual.debug_bounds("command-palette").is_some());

        visual.simulate_input("新建文件");
        click(visual, "command-palette-item-welcome.new_file");
        assert!(visual.debug_bounds("command-palette").is_none());
        assert!(workspace.read_with(visual, |workspace, _| {
            workspace.active_menu_document().unwrap().text().is_some()
        }));

        open(visual);
        visual.simulate_input("zzzxzzxz");
        visual.simulate_keystrokes("enter");
        assert!(visual.debug_bounds("command-palette-empty").is_some());
        click(visual, "title-app-icon"); // The backdrop consumes this click.
        assert!(visual.debug_bounds("command-palette").is_none());
        assert!(visual.debug_bounds("app-menu").is_none());
    }

    #[gpui::test]
    fn chinese_palette_matches_either_label_and_renders_one_bilingual_result(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            theme::init(cx);
            i18n::set_language(i18n::Language::SimplifiedChinese);
        });
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        for (query, english_match) in [
            ("Edit: Find and replace", true),
            ("编辑：查找并替换", false),
        ] {
            open(visual);
            visual.simulate_input(query);
            workspace.read_with(visual, |workspace, _| {
                let palette = workspace.command_palette.as_ref().unwrap();
                assert_eq!(palette.matches.len(), 1);
                let result = &palette.matches[0];
                let candidate = &palette.candidates[result.candidate];
                assert_eq!(candidate.item.id, "app_menu.replace");
                assert_eq!(candidate.primary.text.as_ref(), "编辑：查找并替换…");
                assert_eq!(
                    candidate.english.as_ref().unwrap().text.as_ref(),
                    "Edit: Find and replace…"
                );
                assert_eq!(result.primary.is_empty(), english_match);
                assert_eq!(result.english.is_empty(), !english_match);
            });
            let row = visual
                .debug_bounds("command-palette-item-app_menu.replace")
                .unwrap();
            let english = visual
                .debug_bounds("command-palette-english-app_menu.replace")
                .unwrap();
            assert!(english.top() > row.top() && english.bottom() <= row.bottom());
            if english_match {
                visual.simulate_keystrokes("escape");
            } else {
                visual.simulate_keystrokes("enter");
            }
        }
        assert!(visual.debug_bounds("command-palette").is_none());
        assert!(
            visual
                .debug_bounds("search-replacement-container")
                .is_some()
        );
    }

    #[gpui::test]
    fn table_palette_command_hands_input_to_the_size_picker(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        let editor = workspace.read_with(visual, |w, _| {
            w.active_menu_document().unwrap().text().unwrap().clone()
        });
        open(visual);
        visual.simulate_input("Table");
        click(visual, "command-palette-item-editor.table");
        assert!(visual.debug_bounds("command-palette").is_none());
        assert!(visual.debug_bounds("table-picker").is_some());
        visual.simulate_input("2");
        assert!(!editor.read_with(visual, |e, _| e.is_dirty()));
        click(visual, "table-insert");
        assert!(visual.debug_bounds("table-picker").is_none());
        editor.read_with(visual, |e, _| {
            assert_eq!(
                e.markdown_snapshot().unwrap().rope.to_string(),
                "|  |  |  |  |\n| --- | --- | --- | --- |\n|  |  |  |  |\n"
            );
        });
    }

    #[gpui::test]
    fn palette_owns_input_and_restores_the_search_field(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-f"
        } else {
            "ctrl-f"
        });
        let original_focus = visual.update(|window, cx| window.focused(cx).unwrap());
        open(visual);
        visual.simulate_input("abc");
        visual.simulate_keystrokes("ctrl-w alt-n");
        assert!(visual.debug_bounds("command-palette").is_some());
        assert_eq!(
            workspace.read_with(visual, |workspace, _| workspace.tabs.len()),
            1
        );
        visual.simulate_keystrokes(toggle_key());
        assert!(visual.debug_bounds("command-palette").is_none());
        visual.update(|window, _| assert!(original_focus.is_focused(window)));
    }

    #[gpui::test]
    fn keyboard_scrolls_selection_into_view_and_query_resets_the_list(cx: &mut TestAppContext) {
        cx.update(|cx| {
            theme::init(cx);
            i18n::set_language(i18n::Language::English);
        });
        let (_, visual) = cx.add_window_view(Workspace::with_empty_document);
        open(visual);
        visual.simulate_keystrokes("up");
        let palette = visual.debug_bounds("command-palette").unwrap();
        let last = visual
            .debug_bounds("command-palette-item-app_menu.feedback")
            .unwrap();
        assert!(last.top() >= palette.top() && last.bottom() <= palette.bottom());

        visual.simulate_input("save");
        let result = visual
            .debug_bounds("command-palette-item-app_menu.save")
            .unwrap();
        assert!(result.top() >= palette.top() && result.bottom() <= palette.bottom());
    }

    #[gpui::test]
    fn closing_palette_falls_back_to_workspace_when_original_focus_disappears(
        cx: &mut TestAppContext,
    ) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        open(visual);
        visual.update(|_, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.tabs.clear();
                cx.notify();
            })
        });
        visual.simulate_keystrokes("escape");
        assert!(visual.debug_bounds("command-palette").is_none());
        open(visual); // The detached original handle would not route the shortcut.
    }
}
