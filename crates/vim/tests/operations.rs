use text::Rope;
use vim::{Command, EditAction, Key, Mode, Motion, Object, Operator, Target, Vim, operation_range};

fn keys(keys: &[&str]) -> Command {
    let mut vim = Vim::default();
    vim.set_mode(Some(Mode::Normal));
    let mut result = Command::Consumed;
    for key in keys {
        result = vim.key(Key {
            key,
            shift: false,
            shortcut: false,
        });
    }
    result
}

#[test]
fn visual_indent_preserves_text_endings_and_tab_columns() {
    for (source, width, count, outdent, expected) in [
        ("α\nβ", 2, 2, false, "    α\n    β"),
        (
            "a\r\n\r\n \r\nb\r\n",
            2,
            1,
            false,
            "  a\r\n\r\n \r\n  b\r\n",
        ),
        ("\tα\n \tβ\n  γ\nδ", 4, 1, true, "α\nβ\nγ\nδ"),
        (" \t\tα", 4, 1, true, "\tα"),
        (" \t\tα", 4, 2, true, "α"),
        (" \t \tα", 3, 2, true, "α"),
        ("   \n\t\r\n", 2, 1, true, " \n\r\n"),
        ("", 4, 1, false, ""),
        ("a\n", 4, 1, false, "    a\n"),
        ("> quote\n- list", 2, 1, false, "  > quote\n  - list"),
    ] {
        let rope = Rope::from_str(source);
        let plan = vim::IndentOperation::new(&rope, 0..rope.len_lines(), width, count, outdent);
        assert_eq!(plan.range, 0..rope.len_chars());
        assert_eq!(plan.replacement, expected, "{source:?}");
    }
    let rope = Rope::from_str("before\nα\r\nβ\r\nafter");
    let plan = vim::IndentOperation::new(&rope, 1..3, 2, 1, false);
    assert_eq!(rope.slice(plan.range).to_string(), "α\r\nβ\r\n");
    assert_eq!(plan.replacement, "  α\r\n  β\r\n");
}

#[test]
fn operator_counts_and_cancellation() {
    assert_eq!(
        keys(&["2", "d", "3", "w"]),
        Command::Edit {
            action: EditAction::Operator {
                operator: Operator::Delete,
                target: Target::Motion(Motion::Word {
                    backward: false,
                    end: false,
                    big: false,
                })
            },
            count: 6,
        }
    );
    assert_eq!(
        keys(&["3", "y", "y"]),
        Command::Edit {
            action: EditAction::Operator {
                operator: Operator::Yank,
                target: Target::Lines
            },
            count: 3,
        }
    );
    assert_eq!(
        keys(&["c", "i", "w"]),
        Command::Edit {
            action: EditAction::Operator {
                operator: Operator::Change,
                target: Target::Object {
                    object: Object::Word { big: false },
                    around: false,
                }
            },
            count: 1,
        }
    );
    assert_eq!(keys(&["d", "z"]), Command::Consumed);
    assert_eq!(keys(&["g", "x"]), Command::Consumed);
    assert_eq!(
        keys(&["r", "3"]),
        Command::Edit {
            action: EditAction::Replace('3'),
            count: 1
        }
    );
}

#[test]
fn operator_motion_boundaries() {
    for (source, cursor, operator, target, count, expected, linewise) in [
        (
            "one two",
            0,
            Operator::Delete,
            Target::Motion(Motion::Word {
                backward: false,
                end: false,
                big: false,
            }),
            1,
            "one ",
            false,
        ),
        (
            "one two",
            0,
            Operator::Change,
            Target::Motion(Motion::Word {
                backward: false,
                end: false,
                big: false,
            }),
            1,
            "one",
            false,
        ),
        (
            "one! two",
            2,
            Operator::Change,
            Target::Motion(Motion::Word {
                backward: false,
                end: false,
                big: false,
            }),
            1,
            "e",
            false,
        ),
        (
            "one\r\ntwo",
            0,
            Operator::Delete,
            Target::Motion(Motion::Word {
                backward: false,
                end: false,
                big: false,
            }),
            1,
            "one",
            false,
        ),
        (
            "one two",
            4,
            Operator::Delete,
            Target::Motion(Motion::Word {
                backward: false,
                end: false,
                big: false,
            }),
            1,
            "two",
            false,
        ),
        (
            "one two",
            4,
            Operator::Delete,
            Target::Motion(Motion::Word {
                backward: false,
                end: true,
                big: false,
            }),
            1,
            "two",
            false,
        ),
        (
            "ab\ncd\nlast",
            1,
            Operator::Delete,
            Target::Motion(Motion::Down),
            1,
            "ab\ncd\n",
            true,
        ),
        (
            "ab\r\ncd",
            1,
            Operator::Change,
            Target::Motion(Motion::End),
            1,
            "b",
            false,
        ),
        (
            "a👩‍💻e\u{301}z",
            1,
            Operator::Delete,
            Target::Characters { backward: false },
            2,
            "👩‍💻e\u{301}",
            false,
        ),
    ] {
        let rope = Rope::from_str(source);
        let (range, actual_linewise) =
            operation_range(&rope, cursor, operator, target, count).unwrap();
        assert_eq!(
            rope.slice(range).to_string(),
            expected,
            "{source:?} {target:?}"
        );
        assert_eq!(actual_linewise, linewise);
    }
}

#[test]
fn text_objects_words_quotes_pairs_and_paragraphs() {
    for (source, cursor, object, around, count, expected) in [
        ("one two", 1, Object::Word { big: false }, false, 1, "one"),
        ("one two", 5, Object::Word { big: false }, true, 1, " two"),
        ("a.b c", 1, Object::Word { big: true }, false, 1, "a.b"),
        (
            "say \"a\\\"b\" now",
            6,
            Object::Quote('"'),
            false,
            1,
            "a\\\"b",
        ),
        ("say \"a\" now", 0, Object::Quote('"'), true, 1, "\"a\""),
        ("a(b(c)d)e", 4, Object::Pair('(', ')'), false, 1, "c"),
        ("a(b(c)d)e", 4, Object::Pair('(', ')'), true, 2, "(b(c)d)"),
        (
            "one\ntwo\n\nthree",
            1,
            Object::Paragraph,
            false,
            1,
            "one\ntwo\n",
        ),
        (
            "one\ntwo\n\nthree",
            1,
            Object::Paragraph,
            true,
            1,
            "one\ntwo\n\n",
        ),
    ] {
        let rope = Rope::from_str(source);
        let range = object.range(&rope, cursor, around, count).unwrap();
        assert_eq!(rope.slice(range).to_string(), expected);
    }
    assert!(
        Object::Pair('(', ')')
            .range(&Rope::from_str("plain"), 0, false, 1)
            .is_none()
    );
}
