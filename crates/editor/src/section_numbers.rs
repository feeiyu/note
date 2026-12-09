//! One numbering index for the outline and rendered document. It never edits
//! Markdown or adds bytes to a heading's source/display projection.
use super::*;
use std::fmt::Write as _;

pub(super) struct SectionNumbers {
    labels: Vec<(usize, String)>,
    depth: u8,
}

impl SectionNumbers {
    fn from_outline(outline: &[Heading], depth: u8) -> Self {
        let mut labels = Vec::new();
        let mut ancestors: Vec<(usize, usize)> = Vec::with_capacity(usize::from(depth));
        for heading in outline {
            if !(1..=usize::from(depth)).contains(&heading.level) {
                continue;
            }
            // A skipped level is not a section. Attach to the nearest actual
            // ancestor, and continue that parent's sibling count.
            let mut previous_sibling = 0;
            while ancestors
                .last()
                .is_some_and(|&(level, _)| level >= heading.level)
            {
                previous_sibling = ancestors.pop().unwrap().1;
            }
            ancestors.push((heading.level, previous_sibling + 1));
            let mut label = String::new();
            for (depth, (_, number)) in ancestors.iter().enumerate() {
                if depth > 0 {
                    label.push('.');
                }
                write!(label, "{number}").unwrap();
            }
            labels.push((heading.line, label));
        }
        Self { labels, depth }
    }

    /// Keep the existing labels for headings that survived the edit, in order.
    pub(super) fn rebase_rows(&mut self, rows: impl Iterator<Item = (usize, usize)>) {
        let mut rows = rows.peekable();
        self.labels.retain_mut(|(row, _)| {
            while rows.next_if(|(old, _)| *old < *row).is_some() {}
            let Some((_, mapped)) = rows.next_if(|(old, _)| *old == *row) else {
                return false;
            };
            *row = mapped;
            true
        });
    }

    pub(super) fn clear(&mut self) {
        self.labels.clear();
    }

    fn at(&self, row: usize) -> Option<&str> {
        self.labels
            .binary_search_by_key(&row, |(line, _)| *line)
            .ok()
            .map(|index| self.labels[index].1.as_str())
    }
}

impl Editor {
    pub(super) fn toggle_section_numbers(&mut self, cx: &mut Context<Self>) {
        self.section_numbers = if self.section_numbers.is_some() {
            None
        } else {
            Some(SectionNumbers::from_outline(
                &self.outline,
                settings::get(cx).section_number_depth,
            ))
        };
        if !self.source_mode {
            // A prefix can make a heading wrap. Reuse the width-change path,
            // which reflows without revealing the caret.
            self.layout_width = None;
        }
        cx.notify();
    }

    pub(super) fn refresh_section_numbers(&mut self, cx: &App) {
        self.update_section_numbers(settings::get(cx).section_number_depth);
    }

    pub(super) fn sync_section_number_depth(&mut self, cx: &App) {
        let depth = settings::get(cx).section_number_depth;
        if let Some(numbers) = &self.section_numbers
            && numbers.depth != depth
        {
            self.update_section_numbers(depth);
        }
    }

    fn update_section_numbers(&mut self, depth: u8) {
        let Some(numbers) = &mut self.section_numbers else {
            return;
        };
        let updated = SectionNumbers::from_outline(&self.outline, depth);
        if !self.source_mode && numbers.labels != updated.labels {
            self.layout_width = None;
        }
        *numbers = updated;
    }

    pub(super) fn section_number(&self, row: usize) -> Option<&str> {
        self.section_numbers.as_ref()?.at(row)
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, SectionNumbers};
    use gpui::{Context, IntoElement, TestAppContext, point, px, size};
    use language::Heading;
    use std::time::{Duration, Instant};

    #[test]
    fn numbering_counts_real_ancestors_and_skips_deeper_headings() {
        let outline: Vec<_> = [2, 3, 4, 3, 2, 1, 3, 2, 3, 3, 5, 1, 2, 6]
            .into_iter()
            .enumerate()
            .map(|(line, level)| Heading {
                line,
                level,
                title: String::new(),
                ..Default::default()
            })
            .collect();
        let numbers = SectionNumbers::from_outline(&outline, 3);
        assert_eq!(
            (0..outline.len())
                .map(|row| numbers.at(row))
                .collect::<Vec<_>>(),
            [
                Some("1"),
                Some("1.1"),
                None,
                Some("1.2"),
                Some("2"),
                Some("3"),
                Some("3.1"),
                Some("3.2"),
                Some("3.2.1"),
                Some("3.2.2"),
                None,
                Some("4"),
                Some("4.1"),
                None,
            ]
        );
    }

    fn wait_for_outline(editor: &mut Editor, cx: &mut Context<Editor>) {
        let revision = editor.buffer.snapshot().revision;
        let start = Instant::now();
        while editor.outline_revision != Some(revision) {
            editor.poll_analysis(cx);
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[gpui::test]
    fn section_numbering_toggle_updates_rendered_headings_without_editing(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let source = concat!(
            "# Root\n\n**章节**与 [`C#`](/guide)\n-------\n\n> ### Quoted\n\n#### Deep\n\n```md\n## Fake\n```\n",
            "\n##### Deeper\n###### Deepest\n",
        );
        let (editor, visual) = cx.add_window_view(|_, cx| Editor::with_contents(None, source, cx));
        let viewport = size(px(1000.), px(900.));
        visual.simulate_resize(viewport);
        editor.update(visual, |editor, cx| {
            editor.source_mode = false;
            editor.request_analysis(true);
            wait_for_outline(editor, cx);
        });
        let draw = |visual: &mut gpui::VisualTestContext| {
            visual.draw(point(px(0.), px(0.)), viewport, |_, _| {
                editor.clone().into_any_element()
            });
        };
        draw(visual);
        let button = visual.debug_bounds("outline-section-numbers").unwrap();
        let header = visual.debug_bounds("outline-header").unwrap();
        let before = visual.update(|_, cx| editor.read(cx).painted[0].origin);
        visual.simulate_click(button.center(), Default::default());
        editor.read_with(visual, |editor, _| {
            assert!(editor.section_numbers.is_none())
        });

        visual.simulate_mouse_move(header.center(), None, Default::default());
        draw(visual);
        visual.simulate_click(button.center(), Default::default());
        draw(visual);
        visual.update(|_, cx| {
            let editor = editor.read(cx);
            for (line, label) in [
                (0, Some("1")),
                (2, Some("1.1")),
                (5, Some("1.1.1")),
                (7, None),
            ] {
                assert_eq!(editor.section_number(line), label);
                let row = editor.painted.iter().find(|row| row.row == line).unwrap();
                assert_eq!(row.section_number.is_some(), label.is_some());
            }
            assert_eq!(editor.section_number(10), None);
            let row = &editor.painted[0];
            assert!(row.origin.x > before.x);
            assert_eq!(row.projection.rich.text, "Root");
            assert_eq!(row.index_at(before), "# ".len());
            assert_eq!(editor.buffer.rope().to_string(), source);
            assert!(!editor.is_dirty());
        });

        for (depth, labels) in [
            (6, [Some("1.1"), Some("1.1.1.1.1.1")]),
            (1, [None, None]),
            (3, [Some("1.1"), None]),
        ] {
            visual.update(|_, cx| settings::update(cx, |value| value.section_number_depth = depth));
            draw(visual);
            editor.read_with(visual, |editor, _| {
                assert_eq!(editor.section_number(0), Some("1"));
                for (line, label) in [2, 14].into_iter().zip(labels) {
                    assert_eq!(editor.section_number(line), label);
                    let row = editor.painted.iter().find(|row| row.row == line).unwrap();
                    assert_eq!(row.section_number.is_some(), label.is_some());
                }
                assert_eq!(editor.buffer.rope().to_string(), source);
                assert!(!editor.is_dirty());
            });
        }

        // Source mode keeps the outline numbered but shows the raw heading.
        editor.update(visual, |editor, cx| editor.toggle_mode(cx));
        draw(visual);
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.section_number(5), Some("1.1.1"));
            assert_eq!(editor.outline[1].title, "章节与 C#");
            assert_eq!(editor.painted[0].projection.rich.text, "# Root");
            assert!(
                editor
                    .painted
                    .iter()
                    .all(|row| row.section_number.is_none())
            );
        });
        editor.update(visual, |editor, cx| {
            editor.toggle_mode(cx);
            editor.replace(2..3, "r", cx);
            assert_eq!(editor.section_number(0), Some("1"));
            editor.replace(2..3, "R", cx);
            editor.replace(0..0, "# Earlier\n\n", cx);
            assert_eq!(editor.section_number(0), None);
            assert_eq!(editor.section_number(2), Some("1"));
            assert_eq!(editor.section_number(7), Some("1.1.1"));
            wait_for_outline(editor, cx);
            assert_eq!(editor.section_number(2), Some("2"));
            assert_eq!(editor.section_number(7), Some("2.1.1"));
        });
        draw(visual);
        visual.simulate_mouse_move(point(px(600.), px(300.)), None, Default::default());
        draw(visual);
        visual.simulate_click(button.center(), Default::default());
        draw(visual);
        editor.read_with(visual, |editor, _| {
            assert!(editor.section_numbers.is_none());
            assert!(
                editor
                    .painted
                    .iter()
                    .all(|row| row.section_number.is_none())
            );
            assert_eq!(
                editor.buffer.rope().to_string(),
                format!("# Earlier\n\n{source}")
            );
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn section_numbers_stay_visible_while_body_line_edits_are_parsed(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            Editor::with_contents(None, "# Root\n\nbody\n\nChild\n-----\n\n# Next\n", cx)
        });
        let viewport = size(px(800.), px(600.));
        visual.simulate_resize(viewport);
        editor.update(visual, |editor, cx| {
            editor.source_mode = false;
            wait_for_outline(editor, cx);
            editor.toggle_section_numbers(cx);
        });
        let frame = |visual: &mut gpui::VisualTestContext, rows: [usize; 3]| {
            visual.draw(point(px(0.), px(0.)), viewport, |_, _| {
                editor.clone().into_any_element()
            });
            editor.read_with(visual, |editor, _| {
                assert_eq!(
                    editor
                        .outline
                        .iter()
                        .map(|heading| (heading.line, editor.section_number(heading.line)))
                        .collect::<Vec<_>>(),
                    vec![
                        (rows[0], Some("1")),
                        (rows[1], Some("1.1")),
                        (rows[2], Some("2"))
                    ]
                );
                assert_eq!(
                    editor
                        .painted
                        .iter()
                        .filter(|row| row.section_number.is_some())
                        .map(|row| row.row)
                        .collect::<Vec<_>>(),
                    rows
                );
                rows.map(|line| {
                    editor
                        .painted
                        .iter()
                        .find(|row| row.row == line)
                        .unwrap()
                        .origin
                        .x
                })
            })
        };
        let origins = frame(visual, [0, 4, 7]);
        for (redo, rows) in [
            (None, [0, 5, 8]),
            (Some(false), [0, 4, 7]),
            (Some(true), [0, 5, 8]),
        ] {
            let width = editor.update(visual, |editor, cx| {
                if let Some(redo) = redo {
                    assert!(editor.history_step(redo, false, cx));
                } else {
                    let at = editor.buffer.rope().line_to_char(2) + 2;
                    editor.replace(at..at, "\n", cx);
                }
                assert_eq!(editor.outline_revision, None);
                editor.layout_width.unwrap()
            });
            assert_eq!(frame(visual, rows), origins);
            editor.update(visual, |editor, cx| {
                assert_eq!(editor.outline_revision, None);
                wait_for_outline(editor, cx);
                assert_eq!(editor.layout_width, Some(width));
            });
            assert_eq!(frame(visual, rows), origins);
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn joining_heading_lines_preserves_the_surviving_numbers(cx: &mut TestAppContext) {
        use gpui::AppContext;

        cx.update(theme::init);
        let editor =
            cx.new(|cx| Editor::with_contents(None, "#### Deep\n# Removed\n\n# Next\n", cx));
        editor.update(cx, |editor, cx| {
            wait_for_outline(editor, cx);
            editor.toggle_section_numbers(cx);
            assert_eq!(editor.section_number(1), Some("1"));
            assert_eq!(editor.section_number(3), Some("2"));

            // Merge a numbered heading into a heading outside the numbering depth.
            let at = editor.buffer.rope().line_to_char(1);
            editor.replace(at - 1..at, "", cx);
            assert_eq!(editor.outline.len(), 2);
            assert_eq!(editor.section_number(0), None);
            assert_eq!(editor.section_number(2), Some("2"));

            wait_for_outline(editor, cx);
            assert_eq!(editor.section_number(0), None);
            assert_eq!(editor.section_number(2), Some("1"));
        });
    }
}
