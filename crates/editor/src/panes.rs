//! Card layout and bounded outline resizing. Resizing changes layout only;
//! it never moves the caret, changes selection, or requests caret reveal.
use super::*;
use gpui::prelude::*;

pub(super) const DIVIDER: f32 = 6.;
pub(super) const EDITOR_VERTICAL_PADDING: f32 = 16.;

pub(super) struct PaneLayout {
    pub outline_visible: bool,
    pub workspace_managed: bool,
    preferred: f32,
    scale: f32,
    padding: f32,
    bounds: Option<Bounds<Pixels>>,
    drag: Option<(Pixels, f32)>,
    pub outline_scroll: gpui::UniformListScrollHandle,
    outline_caret: Option<(usize, Option<usize>)>,
    pub tree: outline_tree::OutlineTree,
}

impl Default for PaneLayout {
    fn default() -> Self {
        Self {
            outline_visible: true,
            workspace_managed: false,
            preferred: 224.,
            scale: 1.,
            padding: 5.,
            bounds: None,
            drag: None,
            outline_scroll: gpui::UniformListScrollHandle::new(),
            outline_caret: None,
            tree: Default::default(),
        }
    }
}

impl PaneLayout {
    pub fn vertical_padding(&self) -> Pixels {
        px(EDITOR_VERTICAL_PADDING * self.scale)
    }

    pub fn set_layout(&mut self, scale: f32, padding: f32) -> bool {
        if self.scale == scale && self.padding == padding {
            return false;
        }
        self.scale = scale;
        self.padding = padding;
        self.drag = None;
        true
    }

    #[cfg(test)]
    fn clamp(width: f32, available: f32) -> f32 {
        Self::clamp_scaled(width, available, 1., 5.)
    }

    fn clamp_scaled(width: f32, available: f32, scale: f32, padding: f32) -> f32 {
        let max = (available - (2. * padding + DIVIDER) * scale - 240.).max(0.);
        width.clamp((140. * scale).min(max), max)
    }

    pub(super) fn available_width(&self, fallback: Pixels) -> Pixels {
        self.bounds.map_or(fallback, |bounds| bounds.size.width)
    }

    pub fn width(&self, fallback: Pixels) -> Pixels {
        px(Self::clamp_scaled(
            self.preferred * self.scale,
            f32::from(self.available_width(fallback)),
            self.scale,
            self.padding,
        ))
    }
}

/// Read-only Markdown for compact UI surfaces. Only explicitly allowed links
/// are interactive; labels never fetch images or take editor focus.
pub struct MarkdownLabel {
    label: StyledLabel,
    heading: bool,
    bullet: Option<String>,
    links: std::rc::Rc<[language::Link]>,
}

impl MarkdownLabel {
    pub fn parse_line(source: &str, allow_link: impl Fn(&str) -> bool) -> Option<Self> {
        let mut line = language::Projection::markdown(source, false);
        line.links
            .retain(|link| link.external_url().is_some_and(&allow_link));
        (!line.rich.text.trim().is_empty()).then(|| Self {
            label: StyledLabel {
                text: line.rich.text.into(),
                spans: line.rich.spans,
            },
            heading: line.heading > 0,
            bullet: line.bullet,
            links: line.links.into(),
        })
    }

    pub fn element(&self, id: impl Into<ElementId>, cx: &App) -> Div {
        let text = self.label.text.clone();
        let label = self.label.styled_text(cx);
        let content = if self.links.is_empty() {
            label.into_any_element()
        } else {
            let ranges = self.links.iter().map(|link| link.display.clone()).collect();
            let links = self.links.clone();
            InteractiveText::new(id, label)
                .on_click(ranges, move |index, _, cx| {
                    cx.stop_propagation();
                    cx.open_url(&links[index].destination);
                })
                .into_any_element()
        };
        div()
            .flex()
            .items_start()
            .mb(ui::u(4.))
            .when(self.heading, |row| {
                row.mt(ui::u(8.))
                    .text_size(ui::u(13.))
                    .text_color(rgb(theme::theme(cx).accent))
                    .font_weight(FontWeight::BOLD)
            })
            .when_some(self.bullet.clone(), |row, bullet| {
                row.child(div().flex_none().mr(ui::u(6.)).child(bullet))
            })
            .child(
                div()
                    .debug_selector(move || format!("markdown-label:{text}"))
                    .flex_1()
                    .min_w_0()
                    .child(content),
            )
    }
}

#[derive(Clone)]
struct StyledLabel {
    text: SharedString,
    spans: Vec<language::Span>,
}

impl StyledLabel {
    fn from_heading(heading: &Heading, number: Option<&str>) -> Self {
        let mut spans = heading.title_spans.clone();
        let text = if let Some(number) = number {
            for span in &mut spans {
                span.bytes.start += number.len() + 1;
                span.bytes.end += number.len() + 1;
            }
            format!("{number} {}", heading.title)
        } else {
            heading.title.clone()
        };
        Self {
            text: text.into(),
            spans,
        }
    }

    fn styled_text(&self, cx: &App) -> StyledText {
        use language::Style;
        let label = StyledText::new(self.text.clone());
        if self.spans.is_empty() {
            return label;
        }
        let theme = theme::theme(cx);
        let mut fonts = Vec::new();
        let highlights = self.spans.iter().filter_map(|span| {
            let mut style = HighlightStyle::default();
            match span.style {
                Style::Bold => style.font_weight = Some(FontWeight::BOLD),
                Style::Italic => style.font_style = Some(FontStyle::Italic),
                Style::Link | Style::Underline => {
                    style.underline = Some(UnderlineStyle {
                        thickness: px(1.),
                        ..Default::default()
                    });
                    if span.style == Style::Link {
                        style.color = Some(rgb(theme.accent).into());
                    }
                }
                Style::Code => {
                    fonts.push((
                        span.bytes.clone(),
                        settings::get(cx).typography.code_family().to_owned().into(),
                    ));
                    style.background_color = Some(rgb(theme.syntax.inline_code_background).into());
                }
                Style::Strikethrough => {
                    style.strikethrough = Some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    })
                }
                Style::Highlight => {
                    style.background_color = Some(Hsla::from(rgb(theme.warning)).opacity(0.38))
                }
                _ => return None,
            }
            Some((span.bytes.clone(), style))
        });
        label
            .with_highlights(combine_highlights(highlights, []))
            .with_font_family_overrides(fonts)
    }
}

impl Render for StyledLabel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Use the ordinary tooltip metrics, but keep exceptionally long Markdown
        // headings readable without letting the popup cover the whole outline.
        ui::tooltip_container(self.text.clone(), window, cx)
            .id("outline-tooltip")
            .max_h(ui::scaled(80., cx).min(window.viewport_size().height - px(16.)))
            .overflow_y_scroll()
            .child(self.styled_text(cx))
    }
}

/// Shared outline presentation for editable documents and read-only comparisons.
pub trait OutlineHost: Sized + 'static {
    fn outline_tree(&mut self) -> &mut OutlineTree;
    fn outline_heading(&self, index: usize) -> (&Heading, Option<&str>);
    fn open_heading(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>);
}

impl OutlineHost for Editor {
    fn outline_tree(&mut self) -> &mut OutlineTree {
        &mut self.panes.tree
    }

    fn outline_heading(&self, index: usize) -> (&Heading, Option<&str>) {
        let heading = &self.outline[index];
        (heading, self.section_number(heading.line))
    }

    fn open_heading(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.jump_to_heading(line, window, cx);
    }
}

impl OutlineTree {
    pub fn panel<T: OutlineHost>(
        &self,
        width: Pixels,
        controls: impl IntoElement,
        scroll: &gpui::UniformListScrollHandle,
        active: Option<usize>,
        cx: &mut Context<T>,
    ) -> AnyElement {
        let theme = theme::theme(cx);
        ui::panel(&theme, theme.outline_background, cx)
            .id("outline-card")
            .group("outline-card")
            .debug_selector(|| "outline-card".into())
            .w(width)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("outline-header")
                    .group("outline-header")
                    .debug_selector(|| "outline-header".into())
                    .h(ui::u(ui::PANEL_HEADER_HEIGHT))
                    .flex_none()
                    .px_4()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(Hsla::from(rgb(theme.border)).opacity(0.35))
                    .text_color(rgb(theme.muted))
                    .child(i18n::t!("editor.outline"))
                    .child(controls),
            )
            .child(
                uniform_list(
                    "outline",
                    self.rows.len(),
                    cx.processor(move |editor, range: Range<usize>, _, cx| {
                        let theme = theme::theme(cx);
                        range
                            .map(|position| {
                                let item = editor.outline_tree().rows[position].clone();
                                let index = item.index;
                                let (heading, number) = editor.outline_heading(index);
                                let row = heading.line;
                                let collapsed_path = item
                                    .branch
                                    .as_ref()
                                    .and_then(|(path, expanded)| (!expanded).then(|| path.clone()));
                                let title = StyledLabel::from_heading(heading, number);
                                div()
                                    .id(("heading", index))
                                    .debug_selector(move || format!("outline-heading-{index}"))
                                    .h(ui::u(30.))
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .pl(ui::u(4. + item.depth as f32 * 12.))
                                    .pr_2()
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .when(active == Some(position), |row| {
                                        row.bg(rgb(theme.outline_selected))
                                    })
                                    .when(active != Some(position), |row| {
                                        row.hover(move |style| style.bg(rgb(theme.outline_hover)))
                                    })
                                    .child(outline_disclosure(&item, rgb(theme.muted).into(), cx))
                                    .child(
                                        div()
                                            .debug_selector(move || {
                                                format!("outline-title-{index}")
                                            })
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(title.styled_text(cx)),
                                    )
                                    .tooltip(move |_, cx| cx.new(|_| title.clone()).into())
                                    .on_click(cx.listener(move |editor, _, window, cx| {
                                        if let Some(path) = &collapsed_path {
                                            editor.outline_tree().set_expanded(path, true);
                                        }
                                        editor.open_heading(row, window, cx);
                                    }))
                            })
                            .collect()
                    }),
                )
                .track_scroll(scroll)
                .flex_1(),
            )
            .into_any_element()
    }
}

fn outline_disclosure<T: OutlineHost>(
    item: &outline_tree::Row,
    color: Hsla,
    cx: &mut Context<T>,
) -> Div {
    let slot = div().w(ui::u(18.)).flex_none();
    let Some((path, expanded)) = &item.branch else {
        return slot;
    };
    let path = path.clone();
    let index = item.index;
    let expand_on_click = !expanded;
    let icon = if *expanded {
        ui::Icon::ChevronDown
    } else {
        ui::Icon::ChevronRight
    };
    slot.child(
        div()
            .id(("outline-toggle", index))
            .debug_selector(move || format!("outline-toggle-{index}"))
            .h(ui::u(30.))
            .flex()
            .items_center()
            .justify_center()
            .child(icon.element(color).size(ui::u(12.)))
            .on_click(cx.listener(move |editor, _, _, cx| {
                cx.stop_propagation();
                editor.outline_tree().set_expanded(&path, expand_on_click);
                cx.notify();
            })),
    )
}

impl Editor {
    /// A workspace owns docks and the window-wide status bar.
    pub fn manage_chrome(&mut self) {
        self.panes.workspace_managed = true;
    }

    pub fn status_summary(&self) -> String {
        let line = self.buffer.rope().char_to_line(self.cursor);
        let column = self.cursor - self.buffer.rope().line_to_char(line);
        let position = i18n::t!(
            "editor.position",
            line = line + 1,
            column = column + 1,
            total = self.buffer.rope().len_lines()
        );
        match self.vim.mode() {
            None => position,
            Some(mode) => {
                let label = match mode {
                    vim::Mode::Normal => "NORMAL",
                    vim::Mode::Insert => "INSERT",
                    vim::Mode::Replace => "REPLACE",
                    vim::Mode::Visual => "VISUAL",
                    vim::Mode::VisualLine => "VISUAL LINE",
                    vim::Mode::VisualBlock if let Some(cells) = self.cell_block() => {
                        let rows = cells.table.visible_rows(cells.rect);
                        let cols = cells.rect.right - cells.rect.left + 1;
                        return format!("VISUAL BLOCK · CELL · {rows}×{cols} · {position}");
                    }
                    vim::Mode::VisualBlock => "VISUAL BLOCK",
                };
                format!("{label} · {position}")
            }
        }
    }

    /// Render the active document's outline in either workspace dock.
    pub fn outline_panel(&mut self, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        self.sync_section_number_depth(cx);
        self.panes.tree.refresh(&self.outline);
        self.reveal_outline_caret();
        let theme = theme::theme(cx);
        let numbered = self.section_numbers.is_some();
        let controls = ui::icon_button(
            "outline-section-numbers",
            ui::Icon::ListOrdered,
            if numbered {
                i18n::t!("editor.hide_section_numbers")
            } else {
                i18n::t!("editor.show_section_numbers")
            },
            numbered,
            false,
            &theme,
        )
        .when(!numbered, |button| {
            button
                .invisible()
                .group_hover("outline-header", |style| style.visible())
        })
        .on_click(cx.listener(|editor, _, _, cx| {
            editor.toggle_section_numbers(cx);
        }));
        self.panes.tree.panel(
            width,
            controls,
            &self.panes.outline_scroll,
            self.active_outline_position(),
            cx,
        )
    }

    pub(super) fn jump_to_heading(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reveal_heading_row(row, true, cx);
        window.focus(&self.focus, cx);
    }

    pub(super) fn reveal_heading_row(&mut self, row: usize, record: bool, cx: &mut Context<Self>) {
        let old = self.cursor;
        let scroll = self.recovery_scroll();
        let row = row.min(self.buffer.rope().len_lines() - 1);
        self.top = row;
        self.column = 0;
        self.top_offset = 0.;
        self.place_cursor(
            self.visual_edge(row, false),
            false,
            Some(CaretReveal::Navigate),
            cx,
        );
        if record {
            self.record_navigation(old, scroll, true, cx);
        }
    }

    pub(super) fn toggle_outline_panel(&mut self, cx: &mut Context<Self>) {
        self.panes.outline_visible = !self.panes.outline_visible;
        self.panes.drag = None;
        cx.notify();
    }

    /// The nearest preceding heading owns the caret, including nested sections.
    /// Derive this from the caret rather than keeping a separate outline selection.
    pub(super) fn active_heading(&self) -> Option<usize> {
        let line = self.buffer.rope().char_to_line(self.cursor);
        self.outline
            .partition_point(|heading| heading.line <= line)
            .checked_sub(1)
    }

    fn active_outline_position(&self) -> Option<usize> {
        self.panes.tree.visible_position(self.active_heading()?)
    }

    fn reveal_outline_caret(&mut self) {
        let active = self.active_outline_position();
        let caret = (self.cursor, active);
        // Preserve manual outline scrolling across unrelated redraws. Moving
        // the caret (even within a section) or updating its heading reveals it.
        if self.panes.outline_caret != Some(caret) {
            self.panes.outline_caret = Some(caret);
            if let Some(index) = active {
                self.panes
                    .outline_scroll
                    .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
            }
        }
    }

    pub(super) fn pane_observer(&self, cx: &Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                entity
                    .update(cx, |editor, cx| {
                        if editor.panes.bounds != Some(bounds) {
                            editor.panes.bounds = Some(bounds);
                            cx.notify();
                        }
                    })
                    .ok();
                ui::observe_drag(window, entity, move |editor, event, _, _| {
                    let Some((start, width)) = editor.panes.drag else {
                        return false;
                    };
                    if let ui::DragEvent::Move(pos) = event {
                        editor.panes.preferred = PaneLayout::clamp_scaled(
                            width + f32::from(pos.x - start),
                            f32::from(bounds.size.width),
                            editor.panes.scale,
                            editor.panes.padding,
                        ) / editor.panes.scale;
                    } else {
                        editor.panes.drag = None;
                    }
                    true
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    pub(super) fn pane_divider(&self, width: Pixels, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        div()
            .id("pane-divider")
            .group("pane-divider")
            .debug_selector(|| "pane-divider".into())
            .w(ui::u(DIVIDER))
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::ResizeLeftRight)
            .when(!ui::card_layout(cx), |divider| {
                divider.bg(rgb(theme.border_variant))
            })
            .child(
                div()
                    .w(ui::u(2.))
                    .h_full()
                    .rounded_full()
                    .bg(rgb(theme.accent))
                    .opacity(if self.panes.drag.is_some() { 1. } else { 0. })
                    .group_hover("pane-divider", |style| style.opacity(1.)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |editor, event: &MouseDownEvent, _, cx| {
                    editor.panes.drag = Some((event.position.x, f32::from(width)));
                    editor.selection_drag = None;
                    editor.context_menu = None;
                    editor.cancel_table_pointer();
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::PaneLayout;
    use gpui::{AppContext, px};

    #[gpui::test]
    fn language_switch_preserves_document_and_editor_state(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let source = "# 用户文档\nbody text\n";
        let editor = cx.new(|cx| super::Editor::with_contents(None, source, cx));
        editor.update(cx, |editor, cx| {
            editor.move_cursor(3, true, cx);
            let before = (
                editor.cursor,
                editor.anchor,
                editor.top,
                editor.top_offset,
                editor.is_dirty(),
            );
            for (language, expected) in [
                (settings::Language::English, "Line 1, column 4 · 3 lines"),
                (
                    settings::Language::SimplifiedChinese,
                    "行 1，列 4 · 共 3 行",
                ),
            ] {
                settings::update(cx, |value| value.language = language);
                assert_eq!(editor.status_summary(), expected);
                assert_eq!(editor.buffer.rope().to_string(), source);
                assert_eq!(
                    (
                        editor.cursor,
                        editor.anchor,
                        editor.top,
                        editor.top_offset,
                        editor.is_dirty()
                    ),
                    before
                );
            }
        });
    }

    #[gpui::test]
    fn status_only_shows_position_and_enabled_vim_mode(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) =
            cx.add_window_view(|_, cx| super::Editor::with_contents(None, "你好\nsecond", cx));
        editor.update(visual, |editor, cx| {
            editor.move_cursor(1, false, cx);
            assert_eq!(
                editor.status_summary(),
                i18n::t!("editor.position", line = 1, column = 2, total = 2)
            );
        });
        visual.update(|window, cx| window.focus(&editor.read(cx).focus_handle(), cx));
        visual.simulate_keystrokes("f6");
        editor.read_with(visual, |editor, _| {
            assert_eq!(
                editor.status_summary(),
                format!(
                    "NORMAL · {}",
                    i18n::t!("editor.position", line = 1, column = 2, total = 2)
                )
            );
        });
        visual.simulate_keystrokes("f6");
        editor.read_with(visual, |editor, _| {
            assert_eq!(
                editor.status_summary(),
                i18n::t!("editor.position", line = 1, column = 2, total = 2)
            );
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn outline_reveals_offscreen_selection_without_moving_visible_items(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::{IntoElement, point, size};
        cx.update(theme::init);
        let source = (0..60)
            .map(|index| format!("# Section {index}\n"))
            .collect::<String>();
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = super::Editor::with_contents(None, &source, cx);
            editor.source_mode = true;
            editor.outline = std::sync::Arc::new(
                (0..60)
                    .map(|line| language::Heading {
                        line,
                        level: 1,
                        title: format!("Section {line}"),
                        ..Default::default()
                    })
                    .collect(),
            );
            editor
        });
        visual.simulate_resize(size(px(1000.), px(400.)));
        let mut previous_offset = px(0.);
        // Scroll down, keep a fully visible neighbor stationary, then back up.
        for (line, should_scroll) in [(0, false), (50, true), (49, false), (0, true)] {
            editor.update(visual, |editor, cx| {
                editor.move_cursor(editor.buffer.rope().line_to_char(line), false, cx);
            });
            for _ in 0..2 {
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(400.)), |_, _| {
                    editor.clone().into_any_element()
                });
            }
            let selector = match line {
                0 => "outline-heading-0",
                49 => "outline-heading-49",
                50 => "outline-heading-50",
                _ => unreachable!(),
            };
            let row = visual.debug_bounds(selector).unwrap();
            let card = visual.debug_bounds("outline-card").unwrap();
            assert!(row.top() >= visual.debug_bounds("outline-header").unwrap().bottom());
            assert!(row.bottom() <= card.bottom());
            let offset = visual.update(|_, cx| {
                editor
                    .read(cx)
                    .panes
                    .outline_scroll
                    .0
                    .borrow()
                    .base_handle
                    .offset()
                    .y
            });
            if should_scroll {
                assert_ne!(offset, previous_offset);
            } else {
                assert_eq!(offset, previous_offset);
            }
            previous_offset = offset;
        }
        // Manually browsing away must not snap back on an unrelated redraw.
        editor.update(visual, |editor, cx| {
            editor
                .panes
                .outline_scroll
                .scroll_to_item(50, gpui::ScrollStrategy::Nearest);
            cx.notify();
        });
        for _ in 0..2 {
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(400.)), |_, _| {
                editor.clone().into_any_element()
            });
        }
        let offset = visual.update(|_, cx| {
            editor
                .read(cx)
                .panes
                .outline_scroll
                .0
                .borrow()
                .base_handle
                .offset()
                .y
        });
        assert!(offset < px(0.));
        // A move within the same section reveals the selected item again.
        editor.update(visual, |editor, cx| editor.move_cursor(3, false, cx));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(400.)), |_, _| {
            editor.clone().into_any_element()
        });
        let row = visual.debug_bounds("outline-heading-0").unwrap();
        let card = visual.debug_bounds("outline-card").unwrap();
        assert!(row.top() >= visual.debug_bounds("outline-header").unwrap().bottom());
        assert!(row.bottom() <= card.bottom());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn outline_selection_follows_the_active_caret(cx: &mut gpui::TestAppContext) {
        let source = "前言\n# 第一章\n正文\n## 子章节\n子正文\n# 第二章\n末尾\n";
        let editor = cx.new(|cx| super::Editor::with_contents(None, source, cx));
        editor.update(cx, |editor, cx| {
            assert_eq!(editor.active_heading(), None);
            editor.outline = std::sync::Arc::new(
                [(1, 1), (3, 2), (5, 1)]
                    .into_iter()
                    .map(|(line, level)| language::Heading {
                        line,
                        level,
                        title: String::new(),
                        ..Default::default()
                    })
                    .collect(),
            );
            editor.source_mode = true;
            for (line, expected) in [
                (0, None),
                (1, Some(0)),
                (2, Some(0)),
                (3, Some(1)),
                (4, Some(1)),
                (5, Some(2)),
                (7, Some(2)),
                (2, Some(0)),
                (0, None),
            ] {
                let position = editor.buffer.rope().line_to_char(line);
                editor.move_cursor(position, false, cx);
                assert_eq!(editor.active_heading(), expected, "line {line}");
            }
            // Extending a selection follows its active end, not its anchor.
            let position = editor.buffer.rope().line_to_char(4);
            editor.move_cursor(position, true, cx);
            assert_eq!(editor.anchor, 0);
            assert_eq!(editor.active_heading(), Some(1));
            editor.outline = std::sync::Arc::new(Vec::new());
            assert_eq!(editor.active_heading(), None);
        });
    }

    #[gpui::test]
    fn divider_resizes_cards_without_changing_reading_position(cx: &mut gpui::TestAppContext) {
        use gpui::{IntoElement, MouseButton, point, size};
        cx.update(theme::init);
        let title = "完整的长标题 Long heading with enough text to overflow a narrow outline";
        let source = format!("# {title}\n\n{}", "body text\n".repeat(100));
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut editor = super::Editor::with_contents(None, &source, cx);
            editor.outline = std::sync::Arc::new(vec![language::Heading {
                line: 0,
                level: 1,
                title: title.into(),
                ..Default::default()
            }]);
            editor.top = 20;
            editor.top_offset = 5.;
            editor.caret_reveal = None;
            editor
        });
        visual.simulate_resize(size(px(1000.), px(600.)));
        for _ in 0..2 {
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
        }
        let row = visual.debug_bounds("outline-heading-0").unwrap();
        let text = visual.debug_bounds("outline-title-0").unwrap();
        assert_eq!(row.size.height, px(30.));
        assert!(text.size.height <= row.size.height);
        assert!(text.right() <= row.right());
        let before = visual.debug_bounds("outline-card").unwrap();
        let divider = visual.debug_bounds("pane-divider").unwrap();
        assert_eq!(divider.size.width, px(6.));
        let start = divider.origin + point(divider.size.width / 2., px(80.));
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(
            start + point(px(100.), px(0.)),
            MouseButton::Left,
            Default::default(),
        );
        visual.simulate_mouse_up(
            start + point(px(2000.), px(0.)),
            MouseButton::Left,
            Default::default(),
        );
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        let after = visual.debug_bounds("outline-card").unwrap();
        assert_eq!(after.size.width, before.size.width + px(100.));
        let document = visual.debug_bounds("editor-card").unwrap();
        assert!(document.size.width >= px(240.));
        assert_eq!(document.left() - after.right(), px(super::DIVIDER));
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            let surface = editor.bounds.unwrap();
            assert_eq!(
                surface.top() - document.top(),
                px(1. + super::EDITOR_VERTICAL_PADDING)
            );
            assert_eq!(
                document.bottom() - surface.bottom(),
                px(1. + super::EDITOR_VERTICAL_PADDING)
            );
            assert_eq!(
                (editor.top, editor.top_offset, editor.cursor, editor.anchor),
                (20, 5., 0, 0)
            );
            assert_eq!(editor.outline[0].title, title);
            assert!(editor.panes.drag.is_none());
            assert_eq!(editor.buffer.rope().to_string(), source);
        });
        let row = visual.debug_bounds("outline-heading-0").unwrap();
        visual.simulate_mouse_move(
            row.origin + point(px(20.), px(15.)),
            None,
            Default::default(),
        );
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
        let tooltip = visual
            .debug_bounds(
                "tooltip:完整的长标题 Long heading with enough text to overflow a narrow outline",
            )
            .unwrap();
        assert!(tooltip.size.width > text.size.width);
        assert!(tooltip.size.height <= px(30.));
        visual.update(|_, cx| theme::set_mode(theme::ThemeMode::Light, cx));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        assert_eq!(
            visual.debug_bounds("outline-card").unwrap().size.width,
            after.size.width
        );
        visual.update(|window, _| window.remove_window());
    }

    #[test]
    fn resizing_keeps_both_panes_usable_and_preserves_preference() {
        assert_eq!(PaneLayout::clamp(0., 1000.), 140.);
        assert_eq!(PaneLayout::clamp(9999., 1000.), 744.);
        let layout = PaneLayout::default();
        assert_eq!(layout.width(px(440.)), px(184.));
        assert_eq!(layout.width(px(480.)), px(224.));
        assert_eq!(layout.width(px(1000.)), px(224.));
    }
}
