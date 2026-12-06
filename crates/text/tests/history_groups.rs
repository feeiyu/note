use text::{Buffer, EditSpan, Rope};

#[test]
fn a_batch_has_the_same_parser_edits_and_history_as_sequential_edits() {
    let source = "甲\r\none\nβ\nlast";
    let mut batch = Buffer::new(Rope::from_str(source));
    let mut sequential = Buffer::new(Rope::from_str(source));
    batch.begin_group();
    sequential.begin_group();
    // The enclosing insert session already has history when this batch begins.
    assert_eq!(batch.replace(1..1, "!"), sequential.replace(1..1, "!"));
    for edits in [
        vec![(10..11, "🙂\r\n"), (4..7, "二"), (0..1, "")],
        vec![(4..4, "xy"), (0..0, "z")],
    ] {
        let expected: Vec<_> = edits
            .iter()
            .cloned()
            .map(|(range, value)| sequential.replace(range, value))
            .collect();
        assert_eq!(batch.replace_batch(edits, None), expected);
        assert_eq!(batch.rope(), sequential.rope());
    }
    let expected = batch.rope().clone();
    assert_eq!(batch.undo_edit(), sequential.undo_edit());
    assert_eq!(batch.rope().to_string(), source);
    assert!(batch.undo_edit().is_none());
    assert_eq!(batch.redo_edit(), sequential.redo_edit());
    assert_eq!(batch.rope(), &expected);
}

#[test]
fn grouped_history_keeps_the_primary_and_additional_carets() {
    use text::SelectionState;
    let mut buffer = Buffer::new(Rope::from_str("abc\nabc"));
    let before = SelectionState::Multiple {
        primary: (5, 5),
        additional: vec![(1, 1)],
    };
    let after = SelectionState::Multiple {
        primary: (7, 7),
        additional: vec![(2, 2)],
    };
    buffer.begin_group();
    buffer.replace_with_selections(5..5, "x", Some(before.clone()));
    buffer.replace(1..1, "x");
    assert_eq!(
        buffer.undo_with_selections(Some(after.clone())).unwrap().1,
        Some(before.clone())
    );
    assert_eq!(buffer.rope().to_string(), "abc\nabc");
    assert_eq!(
        buffer.redo_with_selections(Some(before)).unwrap().1,
        Some(after)
    );
    assert_eq!(buffer.rope().to_string(), "axbc\naxbc");
}

#[test]
fn history_maps_disjoint_and_overlapping_edits_in_application_order() {
    let mut buffer = Buffer::new(Rope::from_str("one\n甲\nlast"));
    buffer.begin_group();
    let mut forward = buffer.replace_batch([(6..10, "z"), (0..3, "longer")], None);
    forward.push(buffer.replace(1..3, "日"));
    let after = buffer.rope().clone();
    let (undo, _) = buffer.undo_with_selections(None).unwrap();
    assert_eq!(buffer.rope().to_string(), "one\n甲\nlast");
    assert_eq!(
        undo.spans().collect::<Vec<_>>(),
        forward
            .iter()
            .rev()
            .map(|edit| EditSpan {
                start_byte: edit.start_byte,
                old_end_byte: edit.new_end_byte,
                new_end_byte: edit.old_end_byte,
            })
            .collect::<Vec<_>>(),
    );
    let (redo, _) = buffer.redo_with_selections(None).unwrap();
    assert_eq!(buffer.rope(), &after);
    assert!(redo.spans().eq(forward.iter().map(EditSpan::from)));
}

#[test]
fn grouped_edits_undo_and_redo_as_one_transaction() {
    for edits in [
        vec![(2..4, "中文"), (0..1, "xx"), (5..6, "")],
        vec![(0..6, ""), (0..0, "one"), (3..3, "\r\n"), (5..5, "two")],
        vec![(2..2, "XYZ"), (1..7, "q"), (3..3, "r")],
    ] {
        let mut buffer = Buffer::new(Rope::from_str("abcdef"));
        buffer.begin_group();
        for (range, text) in edits {
            buffer.replace(range, text);
        }
        buffer.end_group();
        let final_text = buffer.rope().to_string();
        let final_rope = buffer.rope().clone();
        let edit = buffer.undo_edit().unwrap();
        assert_eq!(buffer.rope().to_string(), "abcdef");
        assert_eq!(
            edit.old_end_position,
            text::point(&final_rope, edit.old_end_byte)
        );
        assert_eq!(
            edit.new_end_position,
            text::point(buffer.rope(), edit.new_end_byte)
        );
        assert!(buffer.undo_edit().is_none());
        assert!(buffer.redo());
        assert_eq!(buffer.rope().to_string(), final_text);
    }
}
