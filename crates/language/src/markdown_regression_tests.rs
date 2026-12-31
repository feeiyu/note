use super::*;

#[test]
fn bounded_context_never_reads_a_closer_as_an_opener() {
    for (lines, within_budget) in [(80, true), (MAX_BLOCK_ROWS, false)] {
        let source = format!("```text\n{}```\n\n- item", "body\n".repeat(lines));
        let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
        let row = lines + 3;
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let (expected, _) = block_context_raw(&tree, &snapshot, row);
        assert!(!expected.in_fence);
        let viewport = Viewport::new(row..row + 1, 0);
        let context = local_block_context(&snapshot, row);
        let preview = local_preview(
            &snapshot,
            &viewport,
            &mut markdown_parser(),
            &mut Highlighter::new(),
        );
        for block in [&context, &preview[0].block] {
            assert!(!block.in_fence);
            assert_eq!(block.unverified, !within_budget);
        }
        let (known_fence, _) = block_context_raw(&tree, &snapshot, lines);
        let anchored = local_block_contexts_with_fences(
            &snapshot,
            row..row + 1,
            16,
            std::iter::once(&known_fence),
        );
        assert!(!anchored[0].unverified);
        assert!(!anchored[0].in_fence);
        assert_eq!(anchored[0].list_depth, 1);
    }
}

#[test]
fn appending_an_empty_sibling_does_not_restyle_existing_list_items() {
    for (items, bullets) in [
        ("- fdf\n  - fdf\n  - ", vec!["•", "◦", "◦"]),
        (
            "- 中文\n  - 中文\n    - child\n    - ",
            vec!["•", "◦", "▪", "▪"],
        ),
        ("> - fdf\n>   - fdf\n>   - ", vec!["•", "◦", "◦"]),
        ("10. fdf\n    - fdf\n    - ", vec!["10.", "◦", "◦"]),
        ("- fdf\n  - \n  - ", vec!["•", "◦", "◦"]),
    ] {
        for eol in ["\n", "\r\n"] {
            for tail in ["", "\n"] {
                for body in ["", "x"] {
                    let source = format!("{items}{body}{tail}").replace('\n', eol);
                    let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
                    let tree = parse(&mut markdown_parser(), &snapshot, None);
                    let viewport = Viewport::new(0..snapshot.rope.len_lines(), 0);
                    let full = render_rows(&tree, &snapshot, &viewport, &mut Highlighter::new());
                    let local = local_block_contexts(&snapshot, viewport.lines.clone(), 16);
                    let preview = local_preview(
                        &snapshot,
                        &viewport,
                        &mut markdown_parser(),
                        &mut Highlighter::new(),
                    );
                    for (row, &expected) in bullets.iter().enumerate() {
                        for context in [&full[row].block, &local[row], &preview[row].block] {
                            let projection = Projection::for_editor(
                                &line_window(&snapshot, row, 0),
                                false,
                                context,
                                row == 2,
                            );
                            assert_eq!(
                                projection.bullet.as_deref(),
                                Some(expected),
                                "{source:?} row={row}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn setext_at_eof_matches_terminated_and_local_contexts() {
    for marker in ["=", "==", "---"] {
        for eol in ["\n", "\r\n"] {
            for tail in ["", eol] {
                let source = format!("hello{eol}{marker}{tail}");
                let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
                let tree = parse(&mut markdown_parser(), &snapshot, None);
                let viewport = Viewport::new(0..snapshot.rope.len_lines(), 0);
                let full = render_rows(&tree, &snapshot, &viewport, &mut Highlighter::new());
                let local = local_block_contexts(&snapshot, viewport.lines.clone(), 16);
                for row in 0..2 {
                    assert_eq!(
                        full[row].block.heading,
                        if marker == "---" { 2 } else { 1 },
                        "{source:?}"
                    );
                    assert_eq!(full[row].block.setext_underline_row, Some(1));
                    assert_eq!(full[row].block.heading, local[row].heading);
                }
            }
        }
    }
}

#[test]
fn empty_nested_list_markers_keep_their_depth_before_typing() {
    for eol in ["\n", "\r\n"] {
        for (before, row, bullet) in [
            ("- hello\n  - ", 1, "◦"),
            ("- hello\n  - child\n    - ", 2, "▪"),
            ("> - hello\n>   - ", 1, "◦"),
            ("10. hello\n    - ", 1, "◦"),
        ] {
            for tail in ["", "\n", "\n- next"] {
                for body in ["", "d"] {
                    let source = format!("{before}{body}{tail}").replace('\n', eol);
                    let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
                    let tree = parse(&mut markdown_parser(), &snapshot, None);
                    assert_eq!(
                        block_context(&tree, &snapshot, row - 1).0.heading,
                        0,
                        "{source:?}"
                    );
                    for context in [
                        block_context(&tree, &snapshot, row).0,
                        local_block_context(&snapshot, row),
                    ] {
                        let line = line_window(&snapshot, row, 0);
                        for active in [false, true] {
                            let projection = Projection::for_editor(&line, false, &context, active);
                            assert_eq!(projection.bullet.as_deref(), Some(bullet), "{source:?}");
                            assert_eq!(projection.rich.text, body);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn list_body_padding_does_not_change_child_depth() {
    for gap in [" ", "  ", "    ", "       ", "\t\t"] {
        for quote in ["", "> "] {
            let source = format!("{quote}- {gap}item\n{quote}  - subitem\n{quote}    - grandchild");
            let rows = project_document(&source);
            for (row, bullet, depth) in [(0, "•", 1), (1, "◦", 2), (2, "▪", 3)] {
                assert_eq!(rows[row].bullet.as_deref(), Some(bullet), "{source:?}");
                assert_eq!(rows[row].rich.block.list_depth, depth, "{source:?}");
            }
        }
    }
}

#[test]
fn list_separator_whitespace_never_becomes_visible_code() {
    for gap in [" ", "     ", "\t", "\t\t", " \t \t "] {
        let source = format!("- hello\n-{gap}fdsf\n\n# end\n");
        let rows = project_document(&source);
        assert!(!rows[1].rich.code, "{source:?}");
        assert_eq!(rows[1].bullet.as_deref(), Some("•"));
        assert_eq!(rows[1].rich.text, format!("{}fdsf", &gap[1..]));
        assert_eq!(rows[1].display_to_source(0), 2);
        assert!(
            !rows[2].rich.code,
            "the separator must not leave an empty code background"
        );
    }
    let rows = project_document("```\n-     code\n```\n\n    - code\n");
    assert_eq!(rows[1].rich.text, "-     code");
    assert!(rows[1].rich.code);
    // A standalone indented code line must not become a list merely because
    // its code happens to start with a dash.
    assert!(rows[4].rich.code);
}

#[test]
fn chained_list_markers_render_each_level_and_map_back_to_source() {
    for (source, expected, body) in [
        ("- - - abc", "◦ ▪ abc", "abc"),
        ("- * + 中文", "◦ ▪ 中文", "中文"),
        ("- - **bold**", "◦ bold", "bold"),
    ] {
        let rows = project_document(source);
        let p = &rows[0];
        assert_eq!(p.bullet.as_deref(), Some("•"), "{source}");
        assert_eq!(p.rich.text, expected);
        assert_eq!(
            p.source_to_display(source.find(body).unwrap()),
            p.rich.text.find(body).unwrap()
        );
        let first = body.chars().next().unwrap().len_utf8();
        assert_eq!(
            p.display_to_source(p.rich.text.find(body).unwrap() + first),
            source.find(body).unwrap() + first
        );
        assert_eq!(p.glyphs[0].source.start, 2);
    }
}

#[test]
fn empty_quote_rows_keep_depth_and_caret_mapping() {
    for eol in ["\n", "\r\n"] {
        for (source, row, depth, remaining) in [
            ("> first\n> \n> last", 1, 1, ""),
            ("> **hello**\n>\n> - item", 1, 1, ""),
            ("> > first\n> >\n> > last", 1, 2, "> "),
            ("> \n> first", 0, 1, ""),
            ("> first\n> ", 1, 1, ""),
            ("> first\n> \n", 1, 1, ""),
            ("> first\n> > nested\n> > \n> > last", 2, 2, "> "),
            ("> first\n>> nested\n>>> \n>>> last", 2, 3, ">> "),
            ("> first\n> \t\n> last", 1, 1, ""),
            ("> first\n>   > \n>   > last", 1, 2, ">   "),
        ] {
            let source = source.replace('\n', eol);
            let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
            let tree = parse(&mut markdown_parser(), &snapshot, None);
            let contexts = [
                block_context(&tree, &snapshot, row).0,
                local_block_context(&snapshot, row),
            ];
            let line = line_window(&snapshot, row, 0);
            for context in contexts {
                assert_eq!(context.quote_depth, depth, "{source:?}");
                for active in [false, true] {
                    let p = Projection::for_editor(&line, false, &context, active);
                    assert!(p.rich.text.is_empty(), "{source:?}");
                    assert!(p.quote);
                    assert_eq!(p.quote_depth, depth);
                    assert_eq!(p.display_to_source(0), line.len());
                    assert_eq!(p.source_to_display(line.len()), 0);
                }
                let edit = newline_edit(&line, line.len(), &context, eol);
                let mut edited = line.clone();
                edited.replace_range(edit.range, &edit.text);
                assert_eq!(edited, remaining, "Enter exits only the innermost quote");
            }
        }
    }
}

#[test]
fn extra_indent_in_a_list_keeps_the_alert_gap_and_border() {
    for (source, parent_depth) in [
        ("- item \n    > [!NOTE]\n    > hello", 0),
        ("> - item\n>     > [!NOTE]\n>     > hello\n", 1),
    ] {
        let rows = project_document(source);
        assert_eq!(
            rows[1].rich.block.flow.before,
            RowBoundary::BlockGap {
                left: BlockKind::List,
                right: BlockKind::Quote,
                quote_depth: parent_depth,
            }
        );
        assert_eq!(rows[2].rich.block.flow.before, RowBoundary::None);
        assert_eq!(rows[1].alert, Some(AlertKind::Note));
        assert_eq!(rows[2].alert, Some(AlertKind::Note));
    }
}

#[test]
fn indented_blank_after_a_list_quote_separates_siblings() {
    for (source, depth) in [
        (
            "- item \n    > [!NOTE]\n    > hello\n    \n- item \n  > [!NOTE]\n  > hello",
            0,
        ),
        (
            "-    item\n    > [!NOTE]\n    > hello\n    \n- item\n  > [!NOTE]\n  > hello",
            0,
        ),
        (
            "> - item\n>   > [!NOTE]\n>   > hello\n>   \n> - next\n>   > [!TIP]\n>   > body\n",
            1,
        ),
    ] {
        let rows = project_document(source);
        let blank = &rows[3];
        assert_eq!(blank.quote_depth, depth, "{source:?}");
        assert_eq!(blank.alert, None);
        assert!(blank.rich.block.block_separator());
        assert_eq!(
            rows[4].rich.block.flow.before,
            RowBoundary::ListGap { quote_depth: depth }
        );
        assert_eq!(rows[2].alert, Some(AlertKind::Note));
        assert_eq!(rows[6].rich.block.flow.quote_start, Some(5));
    }
}

#[test]
fn trailing_blank_quote_rows_keep_the_alert_border() {
    for ending in ["", "\n", "\n\n> ordinary"] {
        let source = format!("> [!NOTE]\n> \n> hello\n> \n> {ending}");
        let rows = project_document(&source);
        for (index, row) in rows[..5].iter().enumerate() {
            assert_eq!(row.quote_depth, 1, "{source:?}, row {index}");
            assert_eq!(row.alert, Some(AlertKind::Note), "{source:?}, row {index}");
        }
        assert!(rows[5..].iter().all(|row| row.alert.is_none()));
    }
}

#[test]
fn unspaced_quote_openers_and_nonempty_unspaced_text_stay_literal() {
    for eol in ["\n", "\r\n"] {
        for (line, text, depth) in [
            (">\t", ">\t", 0),
            (">text", ">text", 0),
            ("> >", ">", 1),
            (">   >", ">", 1),
            ("> >\t", ">\t", 1),
        ] {
            let source = format!("> first{eol}{line}{eol}> last");
            let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
            let tree = parse(&mut markdown_parser(), &snapshot, None);
            for context in [
                block_context(&tree, &snapshot, 1).0,
                local_block_context(&snapshot, 1),
                BlockContext {
                    quote_depth: 3,
                    ..Default::default()
                },
            ] {
                for active in [false, true] {
                    let p = Projection::for_editor(line, false, &context, active);
                    assert_eq!(p.rich.text, text, "{line:?}");
                    assert_eq!(p.quote_depth, depth, "{line:?}");
                    assert_eq!(p.display_to_source(p.rich.text.len()), line.len());
                }
                let edit = newline_edit(line, line.len(), &context, eol);
                assert_eq!(edit.range, line.len()..line.len());
                assert_eq!(
                    edit.text,
                    format!("{eol}{}", BlockPrefix::parse(line).quote_prefix(line))
                );
            }
        }
    }
}

#[test]
fn empty_quote_fix_preserves_unfinished_markers_literal_text_and_code() {
    for source in [">", ">\n", ">text", "> >"] {
        let rows = project_document(source);
        let expected = if source == "> >" {
            ">"
        } else {
            source.trim_end()
        };
        assert_eq!(rows[0].rich.text, expected);
    }
    for source in ["> first\n>text", "> first\n>>", "> first\n> >text"] {
        let rows = project_document(source);
        assert!(rows[1].rich.text.starts_with('>'), "{source:?}");
    }
    for (source, row, expected) in [
        ("```\n>\n```\n", 1, ">"),
        ("```\n>> example\n```\n", 1, ">> example"),
        ("> ```\n> >> example\n> ```\n", 1, ">> example"),
        ("> ```\n> >\n> ```\n", 1, ">"),
        ("    >\n", 0, ">"),
    ] {
        assert_eq!(project_document(source)[row].rich.text, expected);
    }
    let stale = BlockContext {
        quote_depth: 2,
        ..Default::default()
    };
    assert_eq!(
        Projection::for_editor("> >literal", false, &stale, true)
            .rich
            .text,
        ">literal"
    );
}

fn project_document(source: &str) -> Vec<Projection> {
    let snapshot = text::Buffer::new(text::Rope::from_str(source)).snapshot();
    let tree = parse(&mut markdown_parser(), &snapshot, None);
    render_rows(
        &tree,
        &snapshot,
        &Viewport::new(0..snapshot.rope.len_lines(), 0),
        &mut Highlighter::new(),
    )
    .into_iter()
    .enumerate()
    .map(|(row, rich)| {
        Projection::for_editor(
            &line_window(&snapshot, row, 0),
            rich.code,
            &rich.block,
            false,
        )
    })
    .collect()
}

#[test]
fn setext_and_indented_code_keep_source_mapping() {
    let rows = project_document(
        "Title\n=====\n\nSubtitle\n---\n\n    code\n        nested\n\n- one\n  - two\n    - three\n",
    );
    assert_eq!(rows[0].heading, 1);
    assert_eq!(rows[3].heading, 2);
    assert!(!rows[4].rule);
    assert!(rows[1].rich.text.is_empty());
    assert_eq!(rows[6].rich.text, "code");
    assert_eq!(rows[6].display_to_source(0), 4);
    assert_eq!(rows[7].rich.text, "    nested");
    assert_eq!(rows[9].bullet.as_deref(), Some("•"));
    assert_eq!(rows[10].bullet.as_deref(), Some("◦"));
    assert_eq!(rows[11].bullet.as_deref(), Some("▪"));
}

#[test]
fn references_resolve_outside_the_current_line_and_definitions_stay_visible() {
    let rows = project_document(
        "[Example][ref] [ref][] [missing][other]\n\n[ref]: https://example.com \"title\"\n",
    );
    assert_eq!(rows[0].rich.text, "Example ref [missing][other]");
    assert_eq!(rows[0].links.len(), 2);
    assert_eq!(rows[0].links[0].external_url(), Some("https://example.com"));
    assert_eq!(rows[2].rich.text, "[ref]: https://example.com \"title\"");
    let definitions = Definitions::parse("[REF]: https://example.com\n");
    let p = Projection::inline_with_definitions("**[table][ref]**", &definitions);
    assert_eq!(p.rich.text, "table");
    assert_eq!(p.links.len(), 1);
}

#[test]
fn chinese_list_labels_ending_in_punctuation_are_bold_without_a_space() {
    for (label, rest) in [
        (
            "选中单元格：",
            "从一个单元格拖到另一个单元格，即可选中一片矩形区域。",
        ),
        (
            "选中整行或整列：",
            "点击行或列的灰色手柄。按住 Shift 可以扩大选区。",
        ),
    ] {
        let body = format!("**{label}**{rest}");
        let list = format!("- {body}");
        let rows = project_document(&list);
        let cell = Projection::inline(&body);
        let preview = inline_preview(&body);
        for rich in [&rows[0].rich, &cell.rich, &preview] {
            assert_eq!(rich.text, format!("{label}{rest}"));
            let bold: Vec<_> = rich
                .spans
                .iter()
                .filter(|s| s.style == Style::Bold)
                .map(|s| &rich.text[s.bytes.clone()])
                .collect();
            assert_eq!(bold, [label]);
        }
        assert_eq!(rows[0].display_to_source(0), "- **".len());
        assert_eq!(
            Projection::clear_formats(&body, 2..2 + label.len()),
            format!("{label}{rest}")
        );
    }
    let literal = Projection::markdown("`**标签：**正文`", false);
    assert_eq!(literal.rich.text, "**标签：**正文");
    assert!(!literal.rich.spans.iter().any(|s| s.style == Style::Bold));
}

#[test]
fn emphasis_html_and_autolinks_share_prose_and_table_rules() {
    for source in ["***both***", "**_both_**", "<b><em>both</em></b>"] {
        for p in [
            Projection::markdown(source, false),
            Projection::inline(source),
        ] {
            assert_eq!(p.rich.text, "both", "{source}");
            for style in [Style::Bold, Style::Italic] {
                assert!(
                    p.rich
                        .spans
                        .iter()
                        .any(|s| s.style == style && s.bytes == (0..4)),
                    "{source}: {style:?}"
                );
            }
        }
    }
    for p in [
        Projection::markdown("A<br>B <u>中</u>", false),
        Projection::inline("A<br>B <u>中</u>"),
    ] {
        assert_eq!(p.rich.text, "A\nB 中");
        assert_eq!(p.glyphs[1].source, 1..5);
        assert!(p.rich.spans.iter().any(|s| s.style == Style::Underline));
    }
    for p in [
        Projection::markdown("URL https://example.com/a(b). `https://code.test`", false),
        Projection::inline("URL https://example.com/a(b). `https://code.test`"),
    ] {
        assert_eq!(p.links.len(), 1);
        assert_eq!(p.links[0].external_url(), Some("https://example.com/a(b)"));
        assert_eq!(
            &p.rich.text[p.links[0].display.clone()],
            "https://example.com/a(b)"
        );
    }
    assert_eq!(
        Projection::markdown(r"\<b>literal\</b>", false).rich.text,
        "<b>literal</b>"
    );
    assert!(
        Projection::markdown("<script>alert(1)</script>", false)
            .rich
            .text
            .contains("<script>")
    );
}

#[test]
fn footnotes_have_numbered_references_and_return_targets() {
    let rows = project_document("Text[^n].\n\n[^n]: **note**\n");
    assert_eq!(rows[0].rich.text, "Text¹.");
    assert_eq!(rows[0].links[0].source_row, Some(2));
    assert_eq!(rows[2].rich.text, "¹ note");
    assert_eq!(rows[2].links[0].source_row, Some(0));
}

#[test]
fn document_definitions_outside_the_viewport_refresh_after_edits() {
    let mut buffer = text::Buffer::new(text::Rope::from_str(&format!(
        "[label][ref] and note[^n]\n{}\n[ref]: https://before.test\n\n[^n]: body\n",
        "\n".repeat(400),
    )));
    let mut highlighter = Highlighter::new();
    let viewport = Viewport::new(0..1, 0);
    for url in ["https://before.test", "https://after.test"] {
        if url.contains("after") {
            let source = buffer.rope().to_string();
            let byte = source.find("https://before.test").unwrap();
            buffer.replace(byte..byte + "https://before.test".len(), url);
        }
        let snapshot = buffer.snapshot();
        let tree = parse(&mut markdown_parser(), &snapshot, None);
        let rows = render_rows(&tree, &snapshot, &viewport, &mut highlighter);
        let p = Projection::for_editor(&line_window(&snapshot, 0, 0), false, &rows[0].block, false);
        assert_eq!(p.links[0].external_url(), Some(url));
        assert_eq!(p.rich.text, "label and note¹");
        assert!(p.links[1].source_row.unwrap() > 400);
    }
}

#[test]
fn preview_footnote_addresses_are_absolute_and_reveal_preserves_nested_styles() {
    let source = format!("{}Text[^n]\n\n[^n]: note\n", "\n".repeat(100));
    let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
    let contexts = local_block_contexts(&snapshot, 100..103, 16);
    let p = Projection::for_editor("Text[^n]", false, &contexts[0], false);
    assert_eq!(p.links[0].source_row, Some(102));
    let p = Projection::for_editor("[^n]: note", false, &contexts[2], false);
    assert_eq!(p.links[0].source_row, Some(100));

    let source = "***both*** and [link](https://example.com)";
    let p = Projection::markdown(source, false).reveal_inline(source, source.find("link").unwrap());
    for style in [Style::Bold, Style::Italic] {
        assert!(
            p.rich
                .spans
                .iter()
                .any(|span| span.bytes == (0..4) && span.style == style)
        );
    }
    for glyph in p.glyphs {
        assert!(source.is_char_boundary(glyph.source.start));
        assert!(source.is_char_boundary(glyph.source.end));
    }
}

#[test]
fn shared_manual_fixture_keeps_core_rendering_contracts() {
    let source = include_str!("../../../tests/fixtures/markdown-basics.md");
    let rows = project_document(source);
    for (number, line) in source.lines().enumerate() {
        let p = &rows[number];
        match line {
            "Setext heading" => assert_eq!(p.heading, 1),
            "Setext subheading" => assert_eq!(p.heading, 2),
            "    indented code" => assert_eq!(p.rich.text, "indented code"),
            "换行 HTML: A<br>B" => assert_eq!(p.rich.text, "换行 HTML: A\nB"),
            "脚注文字[^1]。" => assert_eq!(p.rich.text, "脚注文字¹。"),
            _ => {}
        }
    }
}

#[test]
fn unpaired_or_escaped_html_tags_are_not_hidden() {
    for (source, expected) in [
        ("<b>literal", "<b>literal"),
        ("<b>literal `</b>`", "<b>literal </b>"),
        (r"<b>literal \</b>", "<b>literal </b>"),
        ("<b><i>x</b></i>", "<b><i>x</b></i>"),
    ] {
        for p in [
            Projection::markdown(source, false),
            Projection::inline(source),
        ] {
            assert_eq!(p.rich.text, expected, "{source}");
        }
    }
}

#[test]
fn footnotes_follow_first_reference_order_even_when_definitions_come_first() {
    let rows = project_document("[^a]: Alpha\n\n[^b]: Beta\n\nFirst[^b], second[^a], again[^b].\n");
    assert_eq!(rows[4].rich.text, "First¹, second², again¹.");
    assert_eq!(rows[0].rich.text, "² Alpha");
    assert_eq!(rows[2].rich.text, "¹ Beta");
}
#[test]
fn structural_list_ranges_include_lazy_continuations_and_grow_past_the_window() {
    for eol in ["\n", "\r\n"] {
        for (source, row, expected) in [
            ("- one\n- two\nlazy\n  - child\n- end".to_owned(), 1, 1..4),
            ("- one\n- two\n\nparagraph".to_owned(), 1, 1..3),
            (
                format!("- one\n- two\n{}- end", "lazy\n".repeat(600)),
                1,
                1..602,
            ),
            (
                "> - one\n> - two\n>   continued\n> - end".to_owned(),
                1,
                1..3,
            ),
        ] {
            let snapshot =
                text::Buffer::new(text::Rope::from_str(&source.replace('\n', eol))).snapshot();
            assert_eq!(
                list_indent(&snapshot, row, false).map(|plan| plan.rows),
                Some(expected),
                "{source:?}"
            );
        }
    }
}
