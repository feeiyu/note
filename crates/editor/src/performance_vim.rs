//! Headless Vim benchmark. Measure the editor handlers separately from the
//! next explicit GPUI draw so expensive planning cannot hide in a frame total.
use super::ms;
use crate::{Editor, basic_shortcut_tests::focused_editor, vim::Mode};
use gpui::{
    Entity, EntityInputHandler, IntoElement, KeyDownEvent, Keystroke, VisualTestContext, point, px,
    size,
};
use std::time::{Duration, Instant};

fn draw(editor: &Entity<Editor>, visual: &mut VisualTestContext) {
    visual.draw(point(px(0.), px(0.)), size(px(900.), px(500.)), |_, _| {
        editor.clone().into_any_element()
    });
}

fn indexed_editor<'a>(
    cx: &'a mut gpui::TestAppContext,
    source: &str,
    source_mode: bool,
) -> (Entity<Editor>, &'a mut VisualTestContext) {
    let (editor, visual) = focused_editor(cx, source, |e| {
        e.source_mode = source_mode;
        e.vim.set_mode(Some(Mode::Normal));
    });
    visual.simulate_resize(size(px(900.), px(500.)));
    let deadline = Instant::now() + Duration::from_secs(30);
    while !visual.update(|_, cx| {
        editor.update(cx, |e, cx| {
            e.poll_analysis(cx);
            e.outline_revision == Some(e.buffer.snapshot().revision) && e.analysis.is_some()
        })
    }) {
        assert!(Instant::now() < deadline, "document index timeout");
        std::thread::sleep(Duration::from_millis(5));
    }
    draw(&editor, visual);
    (editor, visual)
}

fn event(key: &'static str) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held: false,
        prefer_character_input: false,
    }
}

fn measure(
    editor: &Entity<Editor>,
    visual: &mut VisualTestContext,
    key: &'static str,
    typing: bool,
) -> (f64, f64, f64) {
    let event = event(key);
    let (dispatch, latency) = visual.update(|window, cx| {
        editor.update(cx, |e, cx| {
            let start = Instant::now();
            e.key_down(&event, window, cx);
            if typing {
                e.replace_text_in_range(None, key, window, cx);
            }
            let dispatch = ms(start.elapsed());
            // Include the worker and publication in the latency,
            // even if the test scheduler hasn't run the worker yet.
            e.finish_lines(cx);
            (dispatch, ms(start.elapsed()))
        })
    });
    let start = Instant::now();
    draw(editor, visual);
    (dispatch, latency, ms(start.elapsed()))
}

#[gpui::test]
#[ignore = "wall-clock Vim multicursor benchmark"]
fn vim_multicursor_paragraph(cx: &mut gpui::TestAppContext) {
    cx.update(theme::init);
    let (editor, visual) = focused_editor(cx, "first\nsecond", |e| {
        e.vim.set_mode(Some(Mode::Normal));
    });
    visual.simulate_resize(size(px(900.), px(500.)));
    visual.simulate_keystrokes("v i p g i");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.vim.mode(), Some(Mode::VisualLine));
        assert!(!e.has_multi_cursor());
    });
    visual.update(|window, _| window.remove_window());

    let filter = std::env::var("NOTE_VIM_CASE").ok();
    let mut ran = false;
    for (lines, count, source_mode) in [
        (1_000, 1_000, false),
        (10_000, 10_000, false),
        (100_000, 100_000, false),
        (100_000, 1_000, false),
        (100_000, 100_000, true),
    ] {
        let case = format!("{lines}-{count}-{source_mode}");
        if filter.as_ref().is_some_and(|name| name != &case) {
            continue;
        }
        ran = true;
        const LINE: &str = "alpha beta gamma delta";
        let document = |body: &str| {
            (0..lines)
                .map(|row| match row.cmp(&count) {
                    std::cmp::Ordering::Less => body,
                    std::cmp::Ordering::Equal => "",
                    std::cmp::Ordering::Greater => LINE,
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let source = document(LINE);
        let (editor, visual) = indexed_editor(cx, &source, source_mode);
        for (op, key, mode, column, prefix) in [
            ("v", "v", Mode::Visual, None, ""),
            ("i", "i", Mode::Visual, None, ""),
            ("p", "p", Mode::VisualLine, None, ""),
            ("g", "g", Mode::VisualLine, None, ""),
            ("I", "shift-i", Mode::Insert, Some(0), ""),
            ("type1", "z", Mode::Insert, Some(1), "z"),
            ("type2", "y", Mode::Insert, Some(2), "zy"),
            ("backspace", "backspace", Mode::Insert, Some(1), "z"),
            ("right", "right", Mode::Insert, Some(2), "z"),
            ("left", "left", Mode::Insert, Some(1), "z"),
            ("esc", "escape", Mode::Normal, Some(0), "z"),
            ("l", "l", Mode::Normal, Some(1), "z"),
            ("h", "h", Mode::Normal, Some(0), "z"),
            ("x", "x", Mode::Normal, Some(0), ""),
            // Moving up merges the first two carets at the top boundary.
            ("k", "k", Mode::Normal, Some(0), ""),
            ("j", "j", Mode::Normal, Some(0), ""),
            ("close", "escape", Mode::Normal, None, ""),
        ] {
            let (dispatch, latency, paint) =
                measure(&editor, visual, key, matches!(op, "type1" | "type2"));
            editor.read_with(visual, |e, _| {
                let rows = e.painted.len();
                println!("vim_bench {case} {op} {latency:.4} {paint:.4} {rows}");
                println!("vim_dispatch {case} {op} {dispatch:.4}");
                assert!(rows > 0);
                assert_eq!(e.vim.mode(), Some(mode), "{op}");
                let remaining = count - usize::from(matches!(op, "k" | "j"));
                assert_eq!(
                    e.unexpanded_heads().count() + e.explicit_cursors().len() + 1,
                    column.map_or(1, |_| remaining),
                    "{op}"
                );
                if let Some(col) = column {
                    let stride = LINE.len() + prefix.len() + 1;
                    let first = usize::from(op == "j");
                    assert_eq!(e.cursor, (first + remaining - 1) * stride + col, "{op}");
                    assert!(
                        e.unexpanded_heads()
                            .eq((first..first + remaining - 1).map(|row| row * stride + col)),
                        "{op}"
                    );
                }
                if matches!(op, "type1" | "type2" | "backspace" | "x") {
                    assert!(
                        *e.buffer.rope() == document(&format!("{prefix}{LINE}")),
                        "{op}"
                    );
                }
            });
        }
        visual.update(|window, _| window.remove_window());
    }
    assert!(ran, "unknown NOTE_VIM_CASE {filter:?}");
}

#[gpui::test]
#[ignore = "wall-clock Vim multicursor typing benchmark"]
fn vim_multicursor_typing(cx: &mut gpui::TestAppContext) {
    cx.update(theme::init);
    const ROWS: usize = 100_000;
    const KEYS: usize = 100;
    let source = "alpha beta gamma delta\n".repeat(ROWS);
    let (editor, visual) = indexed_editor(cx, &source, false);
    let append = std::env::var("NOTE_EDGE").as_deref() == Ok("append");
    visual.simulate_keystrokes(if append {
        "v i p g shift-a"
    } else {
        "v i p g shift-i"
    });
    editor.read_with(visual, |e, _| assert_eq!(e.caret_rows(), Some(0..ROWS)));
    let mut dispatches = Vec::new();
    let mut latencies = Vec::new();
    let mut frames = Vec::new();
    for _ in 0..KEYS {
        let (dispatch, latency, paint) = measure(&editor, visual, "z", true);
        dispatches.push(dispatch);
        latencies.push(latency);
        frames.push(latency + paint);
    }
    let typed = "z".repeat(KEYS);
    let line = if append {
        format!("alpha beta gamma delta{typed}\n")
    } else {
        format!("{typed}alpha beta gamma delta\n")
    };
    editor.read_with(visual, |e, _| {
        assert!(e.buffer.rope() == line.repeat(ROWS).as_str());
        assert_eq!(e.unexpanded_heads().count(), ROWS - 1);
    });
    println!(
        "vim_typing_ms dispatch={} committed={} with_draw={}",
        super::stats(dispatches),
        super::stats(latencies),
        super::stats(frames)
    );
}

#[gpui::test]
#[ignore = "wall-clock Vim start and end of line comparison"]
fn vim_multicursor_line_edges(cx: &mut gpui::TestAppContext) {
    cx.update(theme::init);
    const N: usize = 100_000;
    const LINE: &str = "alpha beta gamma delta";
    let source = vec![LINE; N].join("\n");
    for (case, append, raw, type_text) in [
        ("append", true, false, true),
        ("source", true, true, true),
        ("first", false, false, true),
        ("no_input", true, false, false),
    ] {
        let (editor, visual) = indexed_editor(cx, &source, raw);
        let mut inserted = 0;
        let mut col = if append { LINE.len() } else { 0 };
        let edge = if append { "shift-a" } else { "shift-i" };
        for key in [
            "v", "i", "p", "g", edge, "z", "y", "escape", "h", "l", "h", "l",
        ] {
            let typing = matches!(key, "z" | "y");
            if typing && !type_text {
                continue;
            }
            let (dispatch, done, paint) = measure(&editor, visual, key, typing);
            match key {
                "z" | "y" => {
                    inserted += 1;
                    col += 1;
                }
                "escape" | "h" => col -= 1,
                "l" => col += 1,
                _ => {}
            }
            editor.read_with(visual, |e, _| {
                println!("edge {case} {key} {dispatch:.4} {done:.4} {paint:.4}");
                assert!(!e.painted.is_empty());
                if !matches!(key, "v" | "i" | "p" | "g") {
                    assert_eq!(e.caret_rows(), Some(0..N));
                    assert!(e.explicit_cursors().is_empty());
                    assert_eq!(e.cursor, (N - 1) * (LINE.len() + inserted + 1) + col);
                    let mode = if matches!(key, "h" | "l" | "escape") {
                        Mode::Normal
                    } else {
                        Mode::Insert
                    };
                    assert_eq!(e.vim.mode(), Some(mode));
                }
            });
        }
        editor.read_with(visual, |e, _| {
            let line = if !type_text {
                LINE.to_string()
            } else if append {
                format!("{LINE}zy")
            } else {
                format!("zy{LINE}")
            };
            assert!(*e.buffer.rope() == vec![line.as_str(); N].join("\n"));
            assert!(
                e.unexpanded_heads()
                    .eq((0..N - 1).map(|i| i * (line.len() + 1) + col))
            );
        });
        visual.update(|window, _| window.remove_window());
    }

    // No draw or worker progress between keys. Escape must also publish both
    // pending insertions in this case, so measure it separately.
    let (editor, visual) = indexed_editor(cx, &source, false);
    visual.simulate_keystrokes("v i p g shift-a");
    let escape = event("escape");
    let elapsed = visual.update(|window, cx| {
        editor.update(cx, |e, cx| {
            for key in ["z", "y"] {
                e.key_down(&event(key), window, cx);
                e.replace_text_in_range(None, key, window, cx);
            }
            assert!(e.pending_lines.is_some());
            let start = Instant::now();
            e.key_down(&escape, window, cx);
            ms(start.elapsed())
        })
    });
    println!("vim_escape_pending_ms {elapsed:.4}");
    editor.read_with(visual, |e, _| {
        assert!(e.pending_lines.is_none());
        assert_eq!(e.vim.mode(), Some(Mode::Normal));
        assert_eq!(e.caret_rows(), Some(0..N));
        assert!(*e.buffer.rope() == vec![format!("{LINE}zy"); N].join("\n"));
        assert!(
            e.unexpanded_heads()
                .chain([e.cursor])
                .eq((0..N).map(|row| (row + 1) * (LINE.len() + 3) - 2))
        );
    });
}

#[gpui::test]
#[ignore = "wall-clock Vim append after real input and reinsertion"]
fn vim_multicursor_append_edits(cx: &mut gpui::TestAppContext) {
    cx.update(theme::init);
    let n = 100_000;
    const SAMPLE: &str =
        "fdsdfsafdsafafsafdsaffdsafsafdsaffdsafsafdsaffdsafsafdsafssssfdsfsfsffdsad";
    let hard_break = format!("{SAMPLE}  ");
    for (case, base, input, again) in [
        ("sample", hard_break.as_str(), "z", false),
        ("trimmed", SAMPLE, "z", false),
        ("space", "alpha beta", " ", false),
        ("reenter", "alpha beta", "z", true),
        ("punctuation", "alpha beta", ",", false),
        ("mixed", "记录 123: text", "中", false),
    ] {
        if std::env::var("NOTE_APPEND_CASE").is_ok_and(|filter| filter != case) {
            continue;
        }
        let source = vec![base; n].join("\n");
        let (editor, visual) = indexed_editor(cx, &source, false);
        let start = Instant::now();
        visual.simulate_keystrokes("v i p g shift-a");
        println!(
            "vim_entry {case} {:.4} {:?}",
            ms(start.elapsed()),
            editor.read_with(visual, |e, _| e.caret_rows())
        );
        if again {
            visual.simulate_input("q");
            visual.simulate_keystrokes("escape shift-a");
        }
        let start = Instant::now();
        visual.update(|window, cx| {
            editor.update(cx, |e, cx| {
                e.replace_text_in_range(None, input, window, cx);
                e.finish_lines(cx);
            })
        });
        let edit = ms(start.elapsed());
        draw(&editor, visual);
        let compact = editor.read_with(visual, |e, _| e.caret_rows().is_some());
        assert!(compact, "{case}");
        let (_, esc, esc_draw) = measure(&editor, visual, "escape", false);
        let (_, h, h_draw) = measure(&editor, visual, "h", false);
        let (_, l, l_draw) = measure(&editor, visual, "l", false);
        println!("vim_append {case} {compact} {edit:.4} {esc:.4} {h:.4} {l:.4}");
        println!("vim_append_draw {case} {esc_draw:.4} {h_draw:.4} {l_draw:.4}");
        let suffix = if again { "q" } else { "" };
        let line = format!("{base}{suffix}{input}");
        let stride = line.chars().count() + 1;
        editor.read_with(visual, |e, _| {
            assert!(*e.buffer.rope() == vec![line.as_str(); n].join("\n"));
            assert_eq!(e.cursor, e.buffer.rope().len_chars() - 1);
            assert!(e.unexpanded_heads().eq((1..n).map(|i| i * stride - 2)));
        });
        for (key, column) in [("0", 0), ("$", stride - 2)] {
            let (_, motion, paint) = measure(&editor, visual, key, false);
            println!("vim_jump {case} {key} {motion:.4} {paint:.4}");
            editor.read_with(visual, |e, _| {
                assert_eq!(e.caret_rows(), Some(0..n));
                assert_eq!(e.cursor, (n - 1) * stride + column);
                assert!(
                    e.unexpanded_heads()
                        .eq((0..n - 1).map(|i| i * stride + column))
                );
            });
        }
        visual.update(|window, _| window.remove_window());
    }
}

#[cfg(target_os = "linux")]
#[gpui::test]
#[ignore = "process memory, run in isolation"]
fn vim_multicursor_memory(cx: &mut gpui::TestAppContext) {
    fn sample(stage: &str, round: usize) {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let mib = |name: &str| {
            let line = status.lines().find(|l| l.starts_with(name)).unwrap();
            line.split_whitespace()
                .nth(1)
                .unwrap()
                .parse::<f64>()
                .unwrap()
                / 1024.
        };
        println!(
            "vim_mem {stage} {round} rss={:.1} anon={:.1}",
            mib("VmRSS:"),
            mib("RssAnon:"),
        );
    }
    cx.update(theme::init);
    let n = 100_000;
    let code = std::env::var_os("NOTE_MEMORY_CODE").is_some();
    let document = |rounds: usize| {
        use std::fmt::Write;
        let prefix = "z".repeat(6 * (rounds / 2));
        let suffix = "z".repeat(6 * rounds.div_ceil(2));
        let mut text = String::new();
        for row in 0..n {
            if row > 0 {
                text.push('\n');
            }
            text.push_str(&prefix);
            if code {
                write!(text, "unsigned long value{row};").unwrap();
            } else {
                text.push_str(
                    "fdsdfsafdsafafsafdsaffdsafsafdsaffdsafsafdsaffdsafsafdsafssssfdsfsfsffdsad  ",
                );
            }
            text.push_str(&suffix);
        }
        text
    };
    let source = document(0);
    let original_len = source.len();
    let (editor, visual) = indexed_editor(cx, &source, code);
    drop(source);
    let rounds = std::env::var("NOTE_MEMORY_ROUNDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(12);
    sample("opened", 0);
    visual.simulate_keystrokes("v i p g shift-a");
    for i in 1..=rounds {
        if i > 1 {
            visual.simulate_keystrokes(if i % 2 == 0 { "shift-i" } else { "shift-a" });
        }
        for _ in 0..6 {
            measure(&editor, visual, "z", true);
        }
        measure(&editor, visual, "escape", false);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.vim.mode(), Some(Mode::Normal));
            assert_eq!(e.caret_rows(), Some(0..n));
            assert_eq!(e.buffer.rope().len_bytes(), original_len + 6 * i * n);
        });
        visual.run_until_parked();
        sample("esc", i);
    }
    visual.simulate_keystrokes("escape g g shift-v shift-g d");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !visual.update(|_, cx| {
        editor.update(cx, |e, cx| {
            assert_eq!(e.buffer.rope().len_bytes(), 0);
            e.poll_analysis(cx);
            e.outline_revision == Some(e.buffer.snapshot().revision)
        })
    }) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    draw(&editor, visual);
    visual.run_until_parked();
    sample("deleted", rounds);
    visual.simulate_keystrokes("u");
    editor.read_with(visual, |e, _| {
        assert!(e.buffer.rope() == document(rounds).as_str());
    });
    visual.simulate_keystrokes("ctrl-r");
    visual.run_until_parked();
    editor.read_with(visual, |e, _| assert_eq!(e.buffer.rope().len_bytes(), 0));
}

#[gpui::test]
#[ignore = "wall-clock Vim line deletion benchmark"]
fn vim_line_deletion(cx: &mut gpui::TestAppContext) {
    cx.update(theme::init);
    for (rows, setup, key, multi) in [
        (10_000, "shift-v shift-g", "x", false),
        (10_000, "shift-v shift-g", "d", false),
        (10_000, "v i p g shift-i escape", "x", true),
        (10_000, "v i p g shift-i escape d", "d", true),
        (100_000, "v i p g shift-i escape", "x", true),
        (100_000, "v i p g shift-i escape d", "d", true),
    ] {
        let source = "alpha beta gamma delta\n".repeat(rows);
        let (editor, visual) = indexed_editor(cx, &source, false);
        visual.simulate_keystrokes(setup);
        editor.read_with(visual, |e, _| {
            assert_eq!(e.caret_rows(), multi.then_some(0..rows));
        });
        let (_, latency, paint) = measure(&editor, visual, key, false);
        println!("{rows} {setup} {key}: edit={latency:.3}ms paint={paint:.3}ms");
        editor.read_with(visual, |e, cx| {
            if multi && key == "x" {
                assert!(e.buffer.rope() == "lpha beta gamma delta\n".repeat(rows).as_str());
            } else {
                assert_eq!(e.buffer.rope().len_chars(), 0);
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), source);
                assert!(!e.has_multi_cursor());
            }
        });
        visual.update(|window, _| window.remove_window());
    }
}
