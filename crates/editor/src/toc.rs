//! An inline view of the document outline. The marker is one editable source
//! row regardless of how many headings it displays.
use super::*;

pub(super) struct Toc {
    headings: Arc<Vec<Heading>>,
    pub bounds: Bounds<Pixels>,
    content: Bounds<Pixels>,
    entry_height: Pixels,
    visible_labels: Vec<Label>,
}

struct Label {
    // The empty TOC hint has no navigation target.
    heading_row: Option<usize>,
    origin: Point<Pixels>,
    text: ShapedLine,
}

impl Label {
    fn hit_bounds(&self, entry_height: Pixels) -> Bounds<Pixels> {
        let height = (self.text.ascent + self.text.descent).min(entry_height);
        Bounds::new(
            self.origin + point(px(0.), (entry_height - height) / 2.),
            size(self.text.width, height),
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum TocHit {
    Heading(usize),
    Block(usize),
}

impl Editor {
    pub(super) fn layout_toc(
        &self,
        row: usize,
        source: &str,
        block: &language::BlockContext,
        origin: Point<Pixels>,
        width: Pixels,
        entry_height: Pixels,
    ) -> Option<Box<Toc>> {
        if self.source_mode
            || self.embedded.is_some()
            || self.preview_edit_mode_at(row).is_some()
            || !block.flow.paragraph
            || block.unverified
            || block.in_fence
            || block.indented_code
            || block.quote_depth != 0
            || block.list_depth != 0
            || !is_marker(source)
        {
            return None;
        }
        let start = self.buffer.rope().line_to_char(row);
        let end = self.line_end(row);
        // An ASCII marker must occupy the entire logical line, not just a
        // visible chunk of a much longer one.
        if end - start != source.len() {
            return None;
        }
        let padding = (entry_height / 3.).min(width / 4.);
        let bounds = Bounds::new(
            origin,
            size(
                width,
                entry_height * self.outline.len().max(1) as f32 + padding * 2.,
            ),
        );
        Some(Box::new(Toc {
            content: bounds.inset(padding),
            bounds,
            headings: self.outline.clone(),
            entry_height,
            visible_labels: Vec::new(),
        }))
    }

    pub(super) fn is_toc_preview(&self, row: usize) -> bool {
        self.painted.iter().any(|r| r.row == row && r.toc.is_some())
    }

    pub(super) fn toc_hit(&self, position: Point<Pixels>) -> Option<TocHit> {
        if self.source_mode || !self.bounds?.contains(&position) {
            return None;
        }
        self.painted.iter().find_map(|row| {
            let toc = row.toc.as_ref()?;
            if !toc.bounds.contains(&position) || !Arc::ptr_eq(&toc.headings, &self.outline) {
                return None;
            }
            if !toc.content.contains(&position) {
                return Some(TocHit::Block(row.row));
            }
            Some(
                toc.visible_labels
                    .iter()
                    .find(|label| label.hit_bounds(toc.entry_height).contains(&position))
                    .and_then(|label| label.heading_row)
                    .map_or(TocHit::Block(row.row), TocHit::Heading),
            )
        })
    }

    pub(super) fn click_toc(
        &mut self,
        hit: TocHit,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match hit {
            TocHit::Heading(row) => self.jump_to_heading(row, window, cx),
            TocHit::Block(row) => {
                self.clear_multi_cursor();
                self.anchor = self.buffer.rope().line_to_char(row);
                // A preview in Normal mode is a caret target, like an image.
                // Keep `i` available instead of entering Visual on a click.
                self.cursor = if self.vim.mode() == Some(vim::Mode::Normal) {
                    self.anchor
                } else {
                    self.line_end(row)
                };
                self.adopt_host_selection();
                self.cursor_set_changed(false, cx);
                if clicks == 2 {
                    self.edit_preview_at_caret(settings::PreviewEditTrigger::DoubleClick, cx);
                }
            }
        }
    }
}

fn is_marker(source: &str) -> bool {
    let marker = source.trim_start_matches(' ');
    source.len() - marker.len() < 4
        && marker
            .trim_end_matches([' ', '\t'])
            .eq_ignore_ascii_case("[TOC]")
}

impl Toc {
    fn entry_bounds(&self, index: usize) -> Bounds<Pixels> {
        let depth = self
            .headings
            .get(index)
            .map_or(0, |h| h.level.saturating_sub(1));
        let indent = (self.entry_height * 0.65 * depth as f32).min(self.content.size.width / 2.);
        Bounds::new(
            self.content.origin + point(indent, self.entry_height * index as f32),
            size(self.content.size.width - indent, self.entry_height),
        )
    }

    pub(super) fn layout_labels(
        &mut self,
        editor: &Editor,
        viewport: Bounds<Pixels>,
        window: &Window,
        cx: &App,
    ) {
        let clip = self.content.intersect(&viewport);
        if clip.is_empty() {
            return;
        }
        // A TOC can span many screens. Only shape titles intersecting this one.
        let first = ((clip.top() - self.content.top()) / self.entry_height).floor() as usize;
        let end = ((clip.bottom() - self.content.top()) / self.entry_height).ceil() as usize;
        let font = font(editor.typography.buffer_font_family.clone());
        let font_size = px(f32::from(editor.typography.buffer_font_size));
        let theme = editor.document_theme(cx);
        let mut wrapper = cx.text_system().line_wrapper(font.clone(), font_size);
        self.visible_labels = (first..end.min(self.headings.len().max(1)))
            .map(|index| {
                let heading = self.headings.get(index);
                let bounds = self.entry_bounds(index);
                let title: SharedString = heading.map_or_else(
                    || i18n::t!("editor.toc_empty").into(),
                    |heading| {
                        match editor.section_number(heading.line) {
                            Some(number) => format!("{number} {}", heading.title),
                            None if heading.title.is_empty() => "#".repeat(heading.level),
                            None => heading.title.clone(),
                        }
                        .into()
                    },
                );
                let runs = [TextRun {
                    len: title.len(),
                    font: font.clone(),
                    color: rgb(if heading.is_some() {
                        theme.accent
                    } else {
                        theme.muted
                    })
                    .into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }];
                let (title, runs) =
                    wrapper.truncate_line(title, bounds.size.width, "…", &runs, TruncateFrom::End);
                let text = window
                    .text_system()
                    .shape_line(title, font_size, &runs, None);
                Label {
                    heading_row: heading.map(|h| h.line),
                    origin: bounds.origin,
                    text,
                }
            })
            .collect();
    }

    pub(super) fn paint(
        &self,
        selected: bool,
        theme: &theme::Theme,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(
            Some(ContentMask {
                bounds: self.content,
            }),
            |window| {
                for label in &self.visible_labels {
                    label
                        .text
                        .paint(
                            label.origin,
                            self.entry_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .ok();
                }
            },
        );
        if selected {
            self.paint_selection_border(theme, window);
        }
    }

    fn paint_selection_border(&self, theme: &theme::Theme, window: &mut Window) {
        let dash = px(4.);
        let period = dash + px(6.);
        let b = self.bounds;
        let stroke = px(1.);
        let clip = window.content_mask().bounds;
        for (edge, horizontal) in [
            (Bounds::new(b.origin, size(b.size.width, stroke)), true),
            (
                Bounds::new(
                    point(b.left(), b.bottom() - stroke),
                    size(b.size.width, stroke),
                ),
                true,
            ),
            (Bounds::new(b.origin, size(stroke, b.size.height)), false),
            (
                Bounds::new(
                    point(b.right() - stroke, b.top()),
                    size(stroke, b.size.height),
                ),
                false,
            ),
        ] {
            let visible = edge.intersect(&clip);
            if visible.is_empty() {
                continue;
            }
            // Keep the pattern anchored to the TOC, but only draw visible dashes
            // when its vertical edges span many screens.
            let (start, end) = if horizontal {
                (visible.left() - edge.left(), visible.right() - edge.left())
            } else {
                (visible.top() - edge.top(), visible.bottom() - edge.top())
            };
            for i in (start / period).floor() as usize..(end / period).ceil() as usize {
                let offset = period * i as f32;
                let segment = if horizontal {
                    Bounds::new(edge.origin + point(offset, px(0.)), size(dash, stroke))
                } else {
                    Bounds::new(edge.origin + point(px(0.), offset), size(stroke, dash))
                };
                window.paint_quad(fill(segment.intersect(&edge), rgb(theme.muted)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, TocHit};
    use crate::basic_shortcut_tests::focused_editor;
    use gpui::{
        CursorStyle, Entity, IntoElement, TestAppContext, VisualTestContext, point, px, size,
    };
    use std::time::{Duration, Instant};

    fn draw_indexed(editor: &Entity<Editor>, visual: &mut VisualTestContext) {
        editor.update(visual, |e, cx| {
            e.request_analysis(false);
            let revision = e.buffer.snapshot().revision;
            let deadline = Instant::now() + Duration::from_secs(5);
            while e.outline_revision != Some(revision) {
                e.poll_analysis(cx);
                assert!(Instant::now() < deadline, "waiting for heading index");
                std::thread::yield_now();
            }
        });
        let size = size(px(960.), px(1000.));
        visual.simulate_resize(size);
        visual.draw(point(px(0.), px(0.)), size, |_, _| {
            editor.clone().into_any_element()
        });
    }

    #[gpui::test]
    fn toc_uses_real_headings_and_clicks_the_second_duplicate(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = concat!(
            "[tOc]\r\n# 文档\r\n\r\n**同名**\r\n---\r\n\r\n### [同名](/other)\r\n",
            "```md\r\n# 伪标题\r\n[TOC]\r\n```\r\n\r\n    [TOC]\r\n",
            "\r\n> [TOC]\r\n\r\n- [TOC]\r\n\r\n行内 [TOC]\r\n",
            "\r\n`[TOC]`\r\n\r\n\\[TOC]\r\n",
        );
        let (editor, visual) = focused_editor(cx, source, |e| e.source_mode = false);
        draw_indexed(&editor, visual);
        let target = editor.read_with(visual, |e, _| {
            let rows: Vec<_> = e.painted.iter().filter(|r| r.toc.is_some()).collect();
            assert_eq!(rows.len(), 1);
            let toc = rows[0].toc.as_ref().unwrap();
            // Even a caret on the marker must not add a source line above the TOC.
            assert!(rows[0].is_preview());
            assert_eq!(toc.bounds, rows[0].bounds);
            assert_eq!(
                toc.headings
                    .iter()
                    .map(|h| (h.title.as_str(), h.line, h.level))
                    .collect::<Vec<_>>(),
                [("文档", 1, 1), ("同名", 3, 2), ("同名", 6, 3)]
            );
            assert!(toc.entry_bounds(0).left() < toc.entry_bounds(1).left());
            assert!(toc.entry_bounds(1).left() < toc.entry_bounds(2).left());
            assert_eq!(
                e.toc_hit(toc.visible_labels[1].hit_bounds(toc.entry_height).center()),
                Some(TocHit::Heading(3))
            );
            let target = toc.visible_labels[2].hit_bounds(toc.entry_height).center();
            assert_eq!(e.surface_cursor(target), CursorStyle::PointingHand);
            target
        });
        visual.simulate_click(target, Default::default());
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().char_to_line(e.cursor), 6);
            assert!(e.selection().is_empty());
            assert_eq!(e.buffer.rope().to_string(), source);
            assert!(!e.is_dirty());
        });
        editor.update(visual, |e, cx| e.toggle_mode(cx));
        visual.simulate_keystrokes("ctrl-home");
        draw_indexed(&editor, visual);
        editor.read_with(visual, |e, _| {
            assert!(e.source_mode);
            assert!(e.painted.iter().all(|r| r.toc.is_none()));
            assert_eq!(e.painted[0].projection.rich.text, "[tOc]");
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }

    #[gpui::test]
    fn whitespace_selects_the_marker_not_a_heading(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "# Intro\r\n\r\n [tOc] \r\n\r\n### Nested title";
        let (editor, visual) = focused_editor(cx, source, |e| e.source_mode = false);
        draw_indexed(&editor, visual);
        let (indent, trailing, title) = editor.read_with(visual, |e, _| {
            let toc = e.painted.iter().find_map(|r| r.toc.as_ref()).unwrap();
            let bounds = toc.visible_labels[1].hit_bounds(toc.entry_height);
            let y = bounds.center().y;
            let indent = point(bounds.left() - px(2.), y);
            let trailing = point(bounds.right() + px(2.), y);
            for blank in [indent, trailing] {
                assert_eq!(e.toc_hit(blank), Some(TocHit::Block(2)));
                assert_eq!(e.surface_cursor(blank), CursorStyle::Arrow);
            }
            (indent, trailing, bounds.center())
        });
        for blank in [indent, trailing] {
            visual.simulate_click(blank, Default::default());
            editor.read_with(visual, |e, _| {
                assert_eq!(e.buffer.rope().slice(e.selection()).to_string(), " [tOc] ");
                assert_eq!(e.toc_hit(title), Some(TocHit::Heading(4)));
                assert!(!e.is_dirty());
            });
            visual.update(|window, cx| {
                let scale = window.scale_factor();
                let row = editor
                    .read(cx)
                    .painted
                    .iter()
                    .find(|r| r.toc.is_some())
                    .unwrap();
                assert_eq!(row.toc.as_ref().unwrap().bounds, row.bounds);
                let bounds = row.bounds.scale(scale);
                let mut top = window
                    .painted_quads()
                    .into_iter()
                    .filter(|quad| {
                        quad.bounds.top() == bounds.top()
                            && quad.bounds.size.height == px(1.).scale(scale)
                            && quad.background == gpui::rgb(theme::theme(cx).muted).into()
                    })
                    .map(|quad| quad.bounds)
                    .collect::<Vec<_>>();
                top.sort_by_key(|b| b.left());
                assert_eq!(top[0].left(), bounds.left());
                assert_eq!(top[0].size.width, px(4.).scale(scale));
                assert_eq!(top[1].left() - top[0].right(), px(6.).scale(scale));
            });
        }
        visual.simulate_keystrokes("backspace");
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), source.replace(" [tOc] ", ""))
        });
        visual.simulate_keystrokes("ctrl-z");
        draw_indexed(&editor, visual);
        visual.simulate_click(title, Default::default());
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().char_to_line(e.cursor), 4);
            assert!(e.selection().is_empty());
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }

    #[gpui::test]
    fn selected_toc_opens_editable_source_only_on_explicit_triggers(cx: &mut TestAppContext) {
        use crate::vim::Mode;
        use gpui::{MouseButton, MouseDownEvent, MouseUpEvent};
        use settings::PreviewEditTrigger::{DoubleClick, Enter, VimI};

        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let source = "before\n[tOc]\n# Heading\n";
        for trigger in [Enter, DoubleClick, VimI] {
            for enabled in [false, true] {
                cx.update(|cx| {
                    settings::update(cx, |s| s.preview_edit.triggers.set(trigger, enabled))
                });
                let (editor, visual) = focused_editor(cx, source, |e| {
                    e.vim.set_mode((trigger == VimI).then_some(Mode::Normal));
                });
                draw_indexed(&editor, visual);
                let p = editor.read_with(visual, |e, _| {
                    let toc = e.painted.iter().find_map(|r| r.toc.as_ref()).unwrap();
                    let entry = toc.entry_bounds(0);
                    assert!(entry.top() > toc.bounds.top() && entry.left() > toc.bounds.left());
                    assert!(
                        entry.bottom() < toc.bounds.bottom() && entry.right() < toc.bounds.right()
                    );
                    let p = toc.bounds.origin + point(px(1.), px(1.));
                    assert_eq!(e.toc_hit(p), Some(TocHit::Block(1)));
                    p
                });
                visual.simulate_click(p, Default::default());
                editor.read_with(visual, |e, _| {
                    assert!(e.is_toc_preview(1));
                    if trigger == VimI {
                        assert_eq!(e.vim.mode(), Some(Mode::Normal));
                    } else {
                        assert_eq!(e.buffer.rope().slice(e.selection()).to_string(), "[tOc]");
                    }
                });
                match trigger {
                    Enter => visual.simulate_keystrokes("enter"),
                    VimI => visual.simulate_keystrokes("i"),
                    DoubleClick => {
                        visual.simulate_event(MouseDownEvent {
                            button: MouseButton::Left,
                            position: p,
                            click_count: 2,
                            ..Default::default()
                        });
                        visual.simulate_event(MouseUpEvent {
                            button: MouseButton::Left,
                            position: p,
                            click_count: 2,
                            ..Default::default()
                        });
                    }
                    _ => unreachable!(),
                }
                draw_indexed(&editor, visual);
                editor.read_with(visual, |e, _| {
                    assert_eq!(e.buffer.rope().to_string(), source);
                    assert!(!e.is_dirty() && !e.source_mode);
                    assert_eq!(e.is_toc_preview(1), !enabled, "{trigger:?}");
                    if enabled {
                        let row = e.painted.iter().find(|r| r.row == 1).unwrap();
                        assert!(!row.is_preview());
                        assert_eq!(row.projection.rich.text, "[tOc]");
                        assert!(e.selection().is_empty());
                        if trigger == VimI {
                            assert_eq!(e.vim.mode(), Some(Mode::Insert));
                        }
                    }
                });
                if enabled {
                    visual.simulate_input(" ");
                    visual.simulate_keystrokes("down");
                    draw_indexed(&editor, visual);
                    editor.read_with(visual, |e, _| {
                        assert!(e.is_toc_preview(1));
                        assert_eq!(
                            e.buffer.rope().to_string(),
                            source.replace("[tOc]", " [tOc]")
                        );
                    });
                }
                visual.update(|window, _| window.remove_window());
            }
        }
    }

    #[gpui::test]
    fn toc_updates_after_typing_and_undo_without_expansion_in_source(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = "[TOC]\n\n新章节";
        let (editor, visual) = focused_editor(cx, source, |e| {
            e.source_mode = false;
            e.cursor = e.buffer.rope().line_to_char(2);
            e.anchor = e.cursor;
        });
        draw_indexed(&editor, visual);
        let check_empty = |e: &Editor| {
            let row = &e.painted[0];
            let toc = row.toc.as_ref().unwrap();
            assert!(row.is_preview());
            assert_eq!(toc.bounds, row.bounds);
            assert!(toc.headings.is_empty());
            let label = &toc.visible_labels[0];
            assert_eq!(label.text.text.as_ref(), i18n::t!("editor.toc_empty"));
            assert_eq!(
                e.toc_hit(label.hit_bounds(toc.entry_height).center()),
                Some(TocHit::Block(0))
            );
        };
        editor.read_with(visual, |e, _| check_empty(e));
        visual.simulate_input("# ");
        draw_indexed(&editor, visual);
        editor.read_with(visual, |e, _| {
            let row = &e.painted[0];
            let toc = row.toc.as_ref().unwrap();
            assert_eq!(toc.bounds, row.bounds);
            assert_eq!(toc.headings[0].title, "新章节");
            assert_eq!(e.buffer.rope().to_string(), "[TOC]\n\n# 新章节");
        });
        visual.simulate_keystrokes("ctrl-z ctrl-z");
        draw_indexed(&editor, visual);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.buffer.rope().to_string(), source);
            check_empty(e);
        });
    }

    #[gpui::test]
    fn scroll_within_a_tall_toc_and_reveal_a_folded_target(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let source = format!("[TOC]\n# Root\n{}", "## Repeated\n".repeat(128));
        let (editor, visual) = focused_editor(cx, &source, |e| e.source_mode = false);
        draw_indexed(&editor, visual);
        editor.update(visual, |e, cx| e.toggle_section(0, cx));
        draw_indexed(&editor, visual);
        editor.update(visual, |e, cx| {
            assert!(e.section_folded(1));
            let toc = e.painted[0].toc.as_ref().unwrap();
            e.scroll_vertical(f32::from(toc.entry_height * 95.));
            cx.notify();
        });
        draw_indexed(&editor, visual);
        let target = editor.read_with(visual, |e, _| {
            let toc = e.painted[0].toc.as_ref().unwrap();
            let label = toc
                .visible_labels
                .iter()
                .find(|l| l.heading_row == Some(101))
                .unwrap();
            let target = label.hit_bounds(toc.entry_height).center();
            assert!(!e.bounds.unwrap().contains(&toc.entry_bounds(0).center()));
            assert_eq!(e.toc_hit(target), Some(TocHit::Heading(101)));
            target
        });
        visual.simulate_click(target, Default::default());
        editor.read_with(visual, |e, _| {
            assert!(!e.section_folded(1));
            assert_eq!(e.buffer.rope().char_to_line(e.cursor), 101);
            assert_eq!(e.buffer.rope().to_string(), source);
        });
    }
}
