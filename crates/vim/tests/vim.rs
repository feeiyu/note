use ::vim::{Command, InsertPosition, Key, Mode, Motion, Occurrences, Operator, Vim};
use text::Rope;

fn enabled(mode: Mode) -> Vim {
    let mut vim = Vim::default();
    vim.set_mode(Some(mode));
    vim
}

fn key(vim: &mut Vim, key: &str) -> Command {
    vim.key(Key {
        key,
        shift: false,
        shortcut: false,
    })
}

#[test]
fn multicursor_g_keys_are_modal_and_keep_counts() {
    let mut vim = enabled(Mode::Normal);
    for (stroke, action) in [
        ("a", Occurrences::All),
        ("l", Occurrences::Add { backward: false }),
        ("L", Occurrences::Add { backward: true }),
        (">", Occurrences::Skip { backward: false }),
        ("<", Occurrences::Skip { backward: true }),
    ] {
        assert_eq!(key(&mut vim, "g"), Command::Consumed);
        assert_eq!(
            key(&mut vim, stroke),
            Command::SelectOccurrences {
                action,
                count: None
            }
        );
    }
    for mode in [Mode::Visual, Mode::VisualLine] {
        vim.set_mode(Some(mode));
        assert_eq!(key(&mut vim, "3"), Command::Consumed);
        assert_eq!(key(&mut vim, "g"), Command::Consumed);
        assert_eq!(
            key(&mut vim, "l"),
            Command::SelectOccurrences {
                action: Occurrences::Add { backward: false },
                count: Some(3)
            }
        );
        for (stroke, edge) in [("i", InsertPosition::First), ("a", InsertPosition::End)] {
            assert_eq!(key(&mut vim, "g"), Command::Consumed);
            assert_eq!(
                vim.key(Key {
                    key: stroke,
                    shift: true,
                    shortcut: false
                }),
                Command::InsertOnSelectedLines(edge),
            );
        }
        assert_eq!(key(&mut vim, "I"), Command::Insert(InsertPosition::Cursor));
        assert_eq!(key(&mut vim, "A"), Command::Insert(InsertPosition::After));
    }
    vim.set_mode(Some(Mode::Normal));
    for stroke in ["I", "A"] {
        assert_eq!(key(&mut vim, "g"), Command::Consumed);
        assert_eq!(key(&mut vim, stroke), Command::Consumed);
    }
    assert_eq!(key(&mut vim, "d"), Command::Consumed);
    assert_eq!(key(&mut vim, "g"), Command::Consumed);
    assert_eq!(key(&mut vim, "a"), Command::Consumed);
    assert_eq!(key(&mut vim, "i"), Command::Insert(InsertPosition::Cursor));
}

#[test]
fn visual_indent_keys_counts_and_text_objects() {
    use ::vim::{EditAction, Object};
    for mode in [Mode::Visual, Mode::VisualLine] {
        let mut vim = enabled(mode);
        for (stroke, outdent) in [(">", false), ("<", true)] {
            assert_eq!(key(&mut vim, "2"), Command::Consumed);
            for count in [2, 1] {
                assert_eq!(
                    key(&mut vim, stroke),
                    Command::Edit {
                        action: EditAction::Indent { outdent },
                        count,
                    }
                );
            }
        }
        key(&mut vim, "i");
        assert_eq!(
            key(&mut vim, "<"),
            Command::SelectObject {
                object: Object::Pair('<', '>'),
                around: false,
                count: 1,
            }
        );
        assert_eq!(key(&mut vim, "g"), Command::Consumed);
        assert_eq!(
            key(&mut vim, ">"),
            Command::SelectOccurrences {
                action: Occurrences::Skip { backward: false },
                count: None,
            }
        );
    }
    for mode in [Mode::Normal, Mode::Insert, Mode::Replace] {
        let mut vim = enabled(mode);
        for stroke in ["<", ">"] {
            assert_eq!(
                key(&mut vim, stroke),
                if mode == Mode::Normal {
                    Command::Consumed
                } else {
                    Command::PassThrough
                }
            );
        }
    }
}

#[test]
fn counts_prefixes_and_document_lines() {
    let mut vim = enabled(Mode::Normal);
    assert_eq!(
        key(&mut vim, "0"),
        Command::Move {
            motion: Motion::Start,
            count: 1
        }
    );
    for digit in ["1", "0"] {
        assert_eq!(key(&mut vim, digit), Command::Consumed);
    }
    assert_eq!(
        key(&mut vim, "j"),
        Command::Move {
            motion: Motion::Down,
            count: 10
        }
    );
    for k in ["5", "g"] {
        assert_eq!(key(&mut vim, k), Command::Consumed);
    }
    assert_eq!(
        key(&mut vim, "g"),
        Command::Move {
            motion: Motion::Line(4),
            count: 5
        }
    );
    assert_eq!(
        key(&mut vim, "G"),
        Command::Move {
            motion: Motion::Line(usize::MAX),
            count: 1
        }
    );
    key(&mut vim, "5");
    assert_eq!(
        key(&mut vim, "G"),
        Command::Move {
            motion: Motion::Line(4),
            count: 5
        }
    );
    for _ in 0..30 {
        key(&mut vim, "9");
    }
    assert_eq!(
        key(&mut vim, "l"),
        Command::Move {
            motion: Motion::Right,
            count: 100_000
        }
    );
    assert_eq!(
        key(&mut vim, "l"),
        Command::Move {
            motion: Motion::Right,
            count: 1
        }
    );
}

#[test]
fn input_gating_shortcuts_and_mode_reset() {
    let mut vim = Vim::default();
    assert!(vim.accepts_text());
    assert_eq!(key(&mut vim, "x"), Command::PassThrough);
    assert_eq!(key(&mut vim, "f6"), Command::SetMode(Some(Mode::Normal)));
    vim.set_mode(Some(Mode::Normal));
    assert!(!vim.accepts_text());
    for mode in [Mode::Normal, Mode::Visual, Mode::VisualLine] {
        vim.set_mode(Some(mode));
        assert_eq!(key(&mut vim, "unknown"), Command::Consumed);
        key(&mut vim, "5");
        key(&mut vim, "g");
        assert_eq!(
            vim.key(Key {
                key: "f",
                shift: false,
                shortcut: true
            }),
            Command::PassThrough
        );
        assert_eq!(key(&mut vim, "g"), Command::Consumed);
        assert_eq!(
            key(&mut vim, "g"),
            Command::Move {
                motion: Motion::Line(0),
                count: 1
            }
        );
    }
    key(&mut vim, "3");
    key(&mut vim, "g");
    assert_eq!(key(&mut vim, "escape"), Command::Escape);
    vim.set_mode(Some(Mode::Normal));
    assert_eq!(key(&mut vim, "g"), Command::Consumed);
    assert_eq!(
        key(&mut vim, "g"),
        Command::Move {
            motion: Motion::Line(0),
            count: 1
        }
    );
    assert_eq!(key(&mut vim, "i"), Command::Insert(InsertPosition::Cursor));
    vim.set_mode(Some(Mode::Insert));
    assert!(vim.accepts_text());
    assert_eq!(key(&mut vim, "v"), Command::PassThrough);
    assert_eq!(key(&mut vim, "escape"), Command::Escape);
    assert_eq!(key(&mut vim, "f6"), Command::SetMode(None));
}

#[test]
fn visual_commands_and_shifted_keys() {
    let mut vim = enabled(Mode::Normal);
    assert_eq!(key(&mut vim, "v"), Command::SetMode(Some(Mode::Visual)));
    vim.set_mode(Some(Mode::Visual));
    assert_eq!(
        vim.key(Key {
            key: "v",
            shift: true,
            shortcut: false
        }),
        Command::SetMode(Some(Mode::VisualLine))
    );
    vim.set_mode(Some(Mode::VisualLine));
    assert_eq!(key(&mut vim, "V"), Command::SetMode(Some(Mode::Normal)));
    assert_eq!(key(&mut vim, "o"), Command::SwapEnds);
    for (k, operator) in [
        ("y", Operator::Yank),
        ("d", Operator::Delete),
        ("x", Operator::Delete),
        ("c", Operator::Change),
    ] {
        assert_eq!(key(&mut vim, k), Command::Operate(operator));
    }
    vim.set_mode(Some(Mode::Visual));
    assert_eq!(key(&mut vim, "x"), Command::Operate(Operator::Delete));
    vim.set_mode(Some(Mode::Normal));
    for (k, position) in [
        ("i", InsertPosition::Cursor),
        ("a", InsertPosition::After),
        ("I", InsertPosition::First),
        ("A", InsertPosition::End),
    ] {
        assert_eq!(key(&mut vim, k), Command::Insert(position));
    }
}

#[test]
fn pending_keys_are_per_document() {
    let mut first = enabled(Mode::Normal);
    let mut second = enabled(Mode::Normal);
    key(&mut first, "5");
    key(&mut first, "g");
    assert_eq!(key(&mut second, "g"), Command::Consumed);
    assert_eq!(
        key(&mut second, "g"),
        Command::Move {
            motion: Motion::Line(0),
            count: 1
        }
    );
    assert_eq!(
        key(&mut first, "g"),
        Command::Move {
            motion: Motion::Line(4),
            count: 5
        }
    );
}

#[test]
fn visual_line_ranges_cover_complete_logical_lines_in_both_directions() {
    let vim = enabled(Mode::VisualLine);
    for (text, anchor, cursor, expected) in [
        ("one\ntwo\nlast", 1, 5, 0..8),
        ("one\ntwo\nlast", 5, 1, 0..8),
        ("one\ntwo\nlast", 10, 10, 8..12),
        ("中\r\n\r\nlast", 0, 3, 0..5),
        ("one\n", 4, 4, 4..4),
        ("", 0, 0, 0..0),
    ] {
        assert_eq!(
            vim.selection(&Rope::from_str(text), anchor, cursor),
            Some(expected)
        );
    }
    let vim = enabled(Mode::Visual);
    let rope = Rope::from_str("👩‍💻e\u{301}");
    assert_eq!(vim.selection(&rope, 3, 0), Some(0..5));
}

#[test]
fn visual_operations_preserve_clipboard_and_line_endings() {
    let vim = enabled(Mode::VisualLine);
    for (text, cursor, operator, copied, range, replacement, mode) in [
        (
            "one\ntwo\nlast",
            9,
            Operator::Delete,
            "last",
            7..12,
            "",
            Mode::Normal,
        ),
        (
            "one\r\ntwo\r\nlast",
            11,
            Operator::Delete,
            "last",
            8..14,
            "",
            Mode::Normal,
        ),
        (
            "one\r\ntwo\r\nlast",
            6,
            Operator::Change,
            "two\r\n",
            5..10,
            "\r\n",
            Mode::Insert,
        ),
        (
            "one\ntwo\nlast",
            9,
            Operator::Change,
            "last",
            8..12,
            "",
            Mode::Insert,
        ),
        (
            "one\ntwo\nlast",
            5,
            Operator::Yank,
            "two\n",
            4..8,
            "",
            Mode::Normal,
        ),
        ("one\n", 4, Operator::Delete, "", 3..4, "", Mode::Normal),
        ("", 0, Operator::Delete, "", 0..0, "", Mode::Normal),
    ] {
        let rope = Rope::from_str(text);
        let plan = vim
            .visual_operation(&rope, cursor, cursor, operator)
            .unwrap();
        assert_eq!(rope.slice(plan.selection).to_string(), copied);
        assert_eq!(plan.range, range);
        assert_eq!(plan.replacement, replacement);
        assert_eq!(plan.next_mode, mode);
        assert!(plan.linewise);
    }
    let rope = Rope::from_str("abc");
    assert!(
        enabled(Mode::Normal)
            .visual_operation(&rope, 0, 0, Operator::Delete)
            .is_none()
    );
    let plan = enabled(Mode::Visual)
        .visual_operation(&rope, 2, 0, Operator::Change)
        .unwrap();
    assert_eq!(plan.range, 0..3);
    assert!(!plan.linewise);
}

#[test]
fn motions_cover_words_lines_counts_and_unicode() {
    let rope = Rope::from_str("  one,two 中文😀\r\nx\nabcdef\n");
    let dest = |motion: Motion, p, count| motion.destination(&rope, p, count, &mut None);
    assert_eq!(dest(Motion::First, 0, 1), 2);
    for (backward, end, big, start, count, expected) in [
        (false, false, false, 2, 2, 6),
        (false, false, true, 2, 1, 10),
        (false, true, false, 2, 1, 4),
        (true, false, false, 8, 1, 6),
    ] {
        assert_eq!(
            dest(Motion::Word { backward, end, big }, start, count),
            expected
        );
    }
    assert_eq!(dest(Motion::End, 0, 1), 12);
    assert_eq!(dest(Motion::Right, 12, 9), 12);
    assert_eq!(dest(Motion::Left, 15, 9), 15);
    let mut goal = None;
    let p = Motion::Down.destination(&rope, 5, 1, &mut goal);
    assert_eq!(p, 15);
    assert_eq!(Motion::Down.destination(&rope, p, 1, &mut goal), 22);
    for text in ["", "\n", "\r\n", "👩‍💻e\u{301}"] {
        let rope = Rope::from_str(text);
        for motion in [
            Motion::Left,
            Motion::Right,
            Motion::Up,
            Motion::Down,
            Motion::End,
            Motion::Word {
                backward: true,
                end: false,
                big: false,
            },
        ] {
            assert!(motion.destination(&rope, 0, 20, &mut None) <= rope.len_chars());
        }
    }
    let rope = Rope::from_str("👩‍💻e\u{301}");
    assert_eq!(Motion::Right.destination(&rope, 0, 1, &mut None), 3);
    assert_eq!(Motion::Right.destination(&rope, 3, 1, &mut None), 3);
    assert_eq!(Motion::End.destination(&rope, 0, 0, &mut None), 3);
}

#[test]
fn insertion_positions_use_graphemes_and_exclude_crlf() {
    let rope = Rope::from_str("  👩‍💻e\u{301}\r\n");
    assert_eq!(InsertPosition::Cursor.destination(&rope, 2), 2);
    assert_eq!(InsertPosition::After.destination(&rope, 2), 5);
    assert_eq!(InsertPosition::First.destination(&rope, 5), 2);
    assert_eq!(InsertPosition::End.destination(&rope, 2), 7);
    assert_eq!(InsertPosition::After.destination(&rope, 7), 7);
}
