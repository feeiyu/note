use super::*;
use text::Buffer;

fn cursor(rope: &Rope, range: Range<usize>, mode: Option<Mode>, reversed: bool) -> Cursor {
    Cursor {
        endpoints: Endpoints::from_range(rope, range.clone(), mode, reversed),
        range,
    }
}

#[test]
fn directed_ranges_round_trip_across_graphemes_and_crlf() {
    let rope = Rope::from_str("甲e\u{301}👩‍💻\r\n乙");
    assert_eq!(grapheme_start(&rope, 2), 1);
    assert_eq!(grapheme_start(&rope, 5), 3);
    let mut vim = Vim::default();
    for (mode, range, last) in [
        (None, 0..6, 6),
        (Some(Mode::Visual), 0..6, 3),
        (Some(Mode::VisualLine), 0..8, 6),
        (Some(Mode::VisualBlock), 0..6, 3),
        (Some(Mode::VisualBlock), 6..6, 6),
    ] {
        vim.set_mode(mode);
        for reversed in [true, false] {
            let e = Endpoints::from_range(&rope, range.clone(), mode, reversed);
            assert_eq!(e.range(&vim, &rope), range);
            assert_eq!(if reversed { e.anchor } else { e.head }, last);
        }
    }
}

#[test]
fn merging_keeps_reversed_primary_and_adjacent_carets_in_document_order() {
    let rope = Rope::from_str("abcde👩‍💻fghi");
    let mode = Some(Mode::Visual);
    let mut ids = CursorIds::default();
    let mut primary = cursor(&rope, 3..5, mode, true);
    primary.endpoints.goal = Some(4);
    let (first, rest) = ids
        .normalize(
            &rope,
            mode,
            vec![
                primary,
                cursor(&rope, 8..9, mode, false),
                cursor(&rope, 0..1, mode, false),
                cursor(&rope, 1..4, mode, false),
                cursor(&rope, 4..8, mode, false),
            ],
        )
        .unwrap();
    assert_eq!(
        (first.id, first.anchor, first.head, first.goal),
        (2, 5, 1, None)
    );
    assert_eq!(ids.primary(), first.id);
    assert_eq!(
        rest.iter().map(|c| c.range.clone()).collect::<Vec<_>>(),
        [0..1, 8..9]
    );
    assert_eq!(ids.reserve(8191), 7);
    let caret = |at| cursor(&rope, at..at, None, false);
    let mut older = caret(8);
    older.endpoints.id = rest[0].endpoints.id;
    older.endpoints.goal = Some(7);
    let (head, rest) = ids
        .normalize(&rope, None, vec![caret(1), caret(8), older.clone()])
        .unwrap();
    assert_eq!(head.id, 8198);
    assert_eq!(rest, [older]);
    assert!(ids.normalize(&rope, None, Vec::new()).is_none());
    assert_eq!(ids.primary(), head.id);
}

#[test]
fn dense_structural_edits_track_original_cursors_not_edit_count() {
    let rows = 10_000;
    let edits = (0..rows).map(|i| replace(3 * i..3 * i, "中 ")).collect();
    // Several source rows per cursor, including a reversed primary at EOF.
    let tracked = (0..rows)
        .rev()
        .step_by(2)
        .map(|i| Endpoints {
            id: i as u64 + 1,
            anchor: 3 * i + 3,
            head: 3 * i,
            goal: None,
        })
        .collect();
    let plan = plan_edits(edits, std::iter::empty(), Some(tracked)).unwrap();
    assert_eq!(plan.edits.len(), rows);
    assert_eq!(plan.endpoints.len(), rows / 2);
    for (e, i) in plan.endpoints.iter().zip((0..rows).rev().step_by(2)) {
        assert_eq!(e.id, i as u64 + 1);
        assert_eq!(e.head, 5 * i + 2);
        assert_eq!(e.anchor, (5 * i + 7).min(rows * 5));
    }
}

#[test]
fn history_records_head_before_anchor_and_restores_with_fresh_ids() {
    let rope = Rope::from_str("abcdef");
    let selection = cursor_selection((4, 3), [cursor(&rope, 0..2, None, true)].into_iter());
    let restored = restore_selection(selection.clone(), 6, false);
    assert_eq!(
        restored[0],
        Endpoints {
            anchor: 3,
            ..Endpoints::caret(4)
        }
    );
    assert_eq!(
        restored[1],
        Endpoints {
            anchor: 2,
            ..Endpoints::caret(0)
        }
    );
    assert_eq!(
        restore_selection(selection, 3, true),
        [Endpoints::caret(3), Endpoints::caret(0)]
    );
}

fn replace(range: Range<usize>, text: &str) -> CursorEdit {
    CursorEdit::replace(range, text.into())
}

#[test]
fn overlaps_keep_first_replacement_but_merge_deletions_and_primary_id() {
    let edits = vec![
        replace(5..8, "lost"),
        replace(4..6, "甲"),
        replace(4..6, "also lost"),
        replace(1..3, ""),
        replace(0..2, ""),
        replace(8..8, ""),
        replace(8..8, "👩‍💻"),
    ];
    let plan = plan_edits(edits, 10.., None).unwrap();
    assert_eq!(plan.primary, 1..2);
    assert_eq!(plan.additional, [0..0, 4..7]);
    assert_eq!(
        plan.endpoints
            .iter()
            .map(|e| (e.id, e.head))
            .collect::<Vec<_>>(),
        [(10, 2), (14, 0), (15, 7)]
    );
    let mut buffer = Buffer::new(Rope::from_str("abcdefgh"));
    buffer.replace_batch(
        plan.edits
            .iter()
            .map(|e| (e.range.clone(), e.text.as_str())),
        None,
    );
    assert_eq!(buffer.rope().to_string(), "d甲gh👩‍💻");
    assert!(buffer.undo());
    assert_eq!(buffer.rope().to_string(), "abcdefgh");
    assert!(buffer.redo());
    assert_eq!(buffer.rope().to_string(), "d甲gh👩‍💻");
}

#[test]
fn adjacent_deletions_merge_per_run_preserving_primary_and_oldest_carets() {
    let edits = [8..10, 0..2, 2..4, 6..8, 10..11]
        .map(|range| replace(range, ""))
        .into();
    let plan = plan_edits(edits, [9, 5, 3, 1, 2].into_iter(), None).unwrap();
    assert_eq!(
        plan.edits
            .iter()
            .map(|e| e.range.clone())
            .collect::<Vec<_>>(),
        [6..11, 0..4]
    );
    assert_eq!(plan.primary, 2..2);
    assert_eq!(plan.additional, std::slice::from_ref(&(0..0)));
    assert_eq!(
        plan.endpoints
            .iter()
            .map(|e| (e.id, e.head))
            .collect::<Vec<_>>(),
        [(9, 2), (3, 0)]
    );
}

#[test]
fn empty_edits_distinguish_no_action_selection_only_and_mixed_batches() {
    assert!(plan_edits(Vec::new(), 1.., None).is_none());
    assert!(plan_edits(vec![replace(1..1, "")], 1.., None).is_none());
    let select = || {
        let mut edit = replace(2..2, "");
        edit.selection_after = Some(2..5);
        edit
    };
    let plan = plan_edits(vec![select()], 1.., None).unwrap();
    assert!(plan.edits.is_empty());
    assert_eq!((plan.endpoints[0].anchor, plan.endpoints[0].head), (2, 5));
    let plan = plan_edits(
        vec![
            select(),
            CursorEdit::with_caret(0..1, "中文".into(), 99),
            CursorEdit::with_caret(4..6, "e\u{301}!".into(), 2),
        ],
        1..,
        None,
    )
    .unwrap();
    assert_eq!(plan.edits.len(), 2);
    assert_eq!(plan.primary, 3..3);
    assert_eq!(plan.additional, [0..2, 5..8]);
    assert_eq!((plan.endpoints[0].anchor, plan.endpoints[0].head), (3, 8));
    assert_eq!(plan.endpoints[1].head, 2);
    assert_eq!(plan.endpoints[2].head, 7);
}

#[test]
fn tracked_positions_match_sequential_right_to_left_replacements_at_every_boundary() {
    let edits = vec![
        replace(3..5, ""),
        replace(1..3, "中文🙂"),
        replace(5..5, "A"),
        replace(9..10, "e\u{301}"),
    ];
    let endpoints = (0..=12)
        .map(|i| Endpoints {
            id: i as u64 + 1,
            anchor: 12 - i,
            head: i,
            goal: Some(i),
        })
        .collect();
    let plan = plan_edits(edits, [1].into_iter(), Some(endpoints)).unwrap();
    // Reference mapping applies each actual edit, including adjacent edits
    // and an insertion exactly at the end of a deletion.
    let reference = |mut pos: usize| {
        for edit in &plan.edits {
            if pos >= edit.range.start {
                pos = edit.range.start
                    + edit.text.chars().count()
                    + pos.saturating_sub(edit.range.end);
            }
        }
        pos
    };
    assert_eq!(plan.endpoints.len(), 13);
    for (i, e) in plan.endpoints.iter().enumerate() {
        assert_eq!(e.id, i as u64 + 1);
        assert_eq!((e.anchor, e.head), (reference(12 - i), reference(i)));
        assert_eq!(e.goal, None);
    }
}
