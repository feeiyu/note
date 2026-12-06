use text::Rope;
use vim::{
    Command, EditAction, Key, Mode, Motion, Operator, SearchKind, Target, Vim, operation_range,
};

fn keys(vim: &mut Vim, keys: &[&str]) -> Command {
    keys.iter()
        .map(|key| {
            vim.key(Key {
                key,
                shift: false,
                shortcut: false,
            })
        })
        .last()
        .unwrap()
}

fn enabled() -> Vim {
    let mut vim = Vim::default();
    vim.set_mode(Some(Mode::Normal));
    vim
}

fn destination(motion: Motion, text: &str, cursor: usize, count: usize) -> usize {
    motion.destination(&Rope::from_str(text), cursor, count, &mut None)
}

#[test]
fn character_find_counts_unicode_and_line_boundaries() {
    let find = Motion::Find {
        character: '中',
        backward: false,
        till: false,
        repeat: false,
    };
    let text = "a中e\u{301}中z\r\n中";
    assert_eq!(destination(find, text, 0, 2), 4);
    assert_eq!(destination(find, text, 0, 3), 0);
    let till = Motion::Find {
        character: '中',
        backward: false,
        till: true,
        repeat: false,
    };
    assert_eq!(destination(till, text, 0, 2), 2);
    let backward = Motion::Find {
        character: '中',
        backward: true,
        till: true,
        repeat: false,
    };
    assert_eq!(destination(backward, text, 5, 2), 2);
}

#[test]
fn till_repeat_skips_stationary_match_and_reverse_keeps_original_direction() {
    let mut vim = enabled();
    assert_eq!(
        keys(&mut vim, &["t", "x"]),
        Command::Move {
            motion: Motion::Find {
                character: 'x',
                backward: false,
                till: true,
                repeat: false
            },
            count: 1,
        }
    );
    let Command::Move { motion, .. } = keys(&mut vim, &[";"]) else {
        panic!()
    };
    assert_eq!(destination(motion, "axbxczx", 0, 1), 2);
    assert_eq!(destination(motion, "axbxczx", 0, 2), 5);
    let Command::Move { motion, .. } = keys(&mut vim, &[","]) else {
        panic!()
    };
    assert_eq!(destination(motion, "axbxczx", 5, 1), 4);
    vim.set_mode(Some(Mode::Insert));
    vim.set_mode(Some(Mode::Normal));
    let Command::Move { motion, .. } = keys(&mut vim, &[";"]) else {
        panic!()
    };
    assert_eq!(destination(motion, "axbxczx", 2, 1), 5);
}

#[test]
fn find_operator_counts_failures_and_cancellation() {
    let mut vim = enabled();
    let command = keys(&mut vim, &["2", "d", "3", "f", "x"]);
    assert_eq!(
        command,
        Command::Edit {
            action: EditAction::Operator {
                operator: Operator::Delete,
                target: Target::Motion(Motion::Find {
                    character: 'x',
                    backward: false,
                    till: false,
                    repeat: false
                })
            },
            count: 6,
        }
    );
    let rope = Rope::from_str("a,x,b");
    let target = |till| {
        Target::Motion(Motion::Find {
            character: 'x',
            backward: false,
            till,
            repeat: false,
        })
    };
    assert_eq!(
        operation_range(&rope, 0, Operator::Delete, target(false), 1),
        Some((0..3, false))
    );
    assert_eq!(
        operation_range(&rope, 0, Operator::Delete, target(true), 1),
        Some((0..2, false))
    );
    assert_eq!(
        operation_range(&rope, 0, Operator::Change, target(false), 2),
        None
    );
    keys(&mut vim, &["d", "f"]);
    vim.set_mode(Some(Mode::Normal));
    assert_eq!(
        keys(&mut vim, &["w"]),
        Command::Move {
            motion: Motion::Word {
                backward: false,
                end: false,
                big: false
            },
            count: 1,
        }
    );
}

#[test]
fn matching_nested_pairs_scans_current_line_and_is_inclusive() {
    let text = "a (b [c]\n(d)) z";
    assert_eq!(destination(Motion::Matching, text, 0, 1), 12);
    assert_eq!(destination(Motion::Matching, text, 12, 1), 2);
    assert_eq!(destination(Motion::Matching, text, 5, 1), 7);
    assert_eq!(destination(Motion::Matching, text, 13, 1), 13);
    assert_eq!(
        operation_range(
            &Rope::from_str(text),
            2,
            Operator::Delete,
            Target::Motion(Motion::Matching),
            1
        ),
        Some((2..13, false))
    );
    assert_eq!(
        operation_range(
            &Rope::from_str("(bad"),
            0,
            Operator::Change,
            Target::Motion(Motion::Matching),
            1
        ),
        None
    );
}

#[test]
fn paragraphs_use_empty_source_lines_and_handle_crlf_and_counts() {
    let text = "one\r\n \r\ntwo\r\n\r\n\r\nthree\r\n\r\nfour";
    let rope = Rope::from_str(text);
    let forward = Motion::Paragraph { backward: false };
    assert_eq!(
        forward.destination(&rope, 0, 1, &mut None),
        rope.line_to_char(3)
    );
    assert_eq!(
        forward.destination(&rope, 0, 2, &mut None),
        rope.line_to_char(6)
    );
    let backward = Motion::Paragraph { backward: true };
    assert_eq!(
        backward.destination(&rope, rope.line_to_char(5), 1, &mut None),
        rope.line_to_char(4)
    );
    assert_eq!(
        backward.destination(&rope, rope.line_to_char(5), 2, &mut None),
        0
    );
}

#[test]
fn sentences_respect_punctuation_closers_and_empty_lines() {
    let text = "One.) Two! 'Three?'\r\nFour\n\nFive";
    let forward = Motion::Sentence { backward: false };
    assert_eq!(destination(forward, text, 0, 1), 6);
    assert_eq!(destination(forward, text, 0, 2), 11);
    assert_eq!(destination(forward, text, 0, 3), 21);
    assert_eq!(
        destination(Motion::Sentence { backward: true }, text, 23, 1),
        21
    );
    assert_eq!(destination(forward, "a.b c", 0, 1), 4);
}

#[test]
fn search_keys_preserve_operator_counts_and_direction() {
    let mut vim = enabled();
    assert_eq!(
        keys(&mut vim, &["2", "d", "3", "?"]),
        Command::Search {
            kind: SearchKind::Prompt,
            backward: true,
            count: 6,
            operator: Some(Operator::Delete),
        }
    );
    assert_eq!(
        keys(&mut vim, &["N"]),
        Command::Search {
            kind: SearchKind::Repeat,
            backward: true,
            count: 1,
            operator: None,
        }
    );
    vim.set_mode(Some(Mode::Visual));
    assert_eq!(
        keys(&mut vim, &["*"]),
        Command::Search {
            kind: SearchKind::Word,
            backward: false,
            count: 1,
            operator: None,
        }
    );
}

#[test]
fn percentage_is_distinct_from_matching_and_rejects_out_of_range() {
    let mut vim = enabled();
    assert_eq!(
        keys(&mut vim, &["5", "0", "%"]),
        Command::Move {
            motion: Motion::Percentage(50),
            count: 50,
        }
    );
    assert_eq!(destination(Motion::Percentage(50), "a\nb\nc\nd", 0, 1), 2);
    assert_eq!(destination(Motion::Percentage(101), "a\nb", 0, 1), 0);
}
