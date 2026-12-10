//! A file-leading YAML mapping. Keep source coordinates alongside the display
//! values: opening or editing a property must never reserialize the document.
use std::ops::Range;
use text::Snapshot;
use tree_sitter::{Node, Parser};

pub const MAX_LINES: usize = 256;
const MAX_BYTES: usize = 16 * 1024;

pub struct Properties {
    pub lines: Range<usize>,
    pub fields: Vec<Field>,
    closing_byte: usize,
    indent: usize,
    eol: &'static str,
}

pub enum Value {
    Text(String),
    List { items: Vec<Item>, append: Insertion },
}

pub struct Field {
    pub key: String,
    pub value: Value,
    pub rows: Range<usize>,
    pub value_bytes: Range<usize>,
    pub source_only: bool,
}

pub fn list_property(key: &str) -> bool {
    matches!(key, "tags" | "aliases" | "cssclasses")
}

pub struct Item {
    pub label: String,
    pub value_bytes: Range<usize>,
    pub remove: Option<Range<usize>>,
    // Removing the last block-style item leaves an empty list, not YAML null.
    pub replacement: &'static str,
}

pub struct Insertion {
    pub byte: usize,
    style: ListStyle,
}

enum ListStyle {
    Flow {
        prefix: &'static str,
        suffix: &'static str,
    },
    Block {
        marker: String,
    },
}

impl Insertion {
    pub fn items<'a>(&self, values: impl IntoIterator<Item = &'a str>) -> Option<String> {
        let mut values = values.into_iter().map(string_literal);
        let first = values.next()?;
        let (prefix, separator, suffix) = match &self.style {
            ListStyle::Flow { prefix, suffix } => (*prefix, ", ", *suffix),
            ListStyle::Block { marker } => (marker.as_str(), marker.as_str(), ""),
        };
        let mut text = format!("{prefix}{first}");
        for item in values {
            text.push_str(separator);
            text.push_str(&item);
        }
        text.push_str(suffix);
        Some(text)
    }
}

/// Preserve ordinary labels; quote ambiguous scalars even in a flow sequence.
pub fn string_literal(text: &str) -> String {
    if text
        .chars()
        .all(|c| c.is_alphanumeric() || " _-.".contains(c))
        && !text.starts_with(['-', '.'])
        && serde_yaml::from_str::<serde_yaml::Value>(text).is_ok_and(|v| v.as_str() == Some(text))
    {
        text.into()
    } else {
        serde_json::to_string(text).expect("a string is serializable")
    }
}

fn display_value(text: &str) -> String {
    if text.starts_with(['"', '\''])
        && let Ok(value) = serde_yaml::from_str::<String>(text)
    {
        value
    } else {
        text.into()
    }
}

fn children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..node.named_child_count())
        .filter_map(move |i| node.named_child(i))
        .filter(|n| !n.is_extra())
}

fn only(node: Node<'_>) -> Option<Node<'_>> {
    let mut nodes = children(node);
    let child = nodes.next()?;
    nodes.next().is_none().then_some(child)
}

impl Properties {
    /// Insert before the closing delimiter without changing any existing rows.
    pub fn append_field(&self, key: &str, literal: &str) -> (usize, String) {
        (
            self.closing_byte,
            format!("{}{key}: {literal}{}", " ".repeat(self.indent), self.eol),
        )
    }

    pub fn parse(snapshot: &Snapshot) -> Option<Self> {
        Self::read(snapshot, true)
    }

    /// Block spacing needs the same acceptance rules as the card, but none of
    /// its labels, list items, or byte ranges for editing individual fields.
    pub(super) fn block_lines(snapshot: &Snapshot) -> Option<Range<usize>> {
        Self::read(snapshot, false).map(|header| header.lines)
    }

    fn read(snapshot: &Snapshot, collect_fields: bool) -> Option<Self> {
        let rope = &snapshot.rope;
        let delimiter = |row| {
            let line = rope.line(row);
            line.len_bytes() <= 5 && line.to_string().trim_end_matches(['\r', '\n']) == "---"
        };
        if !delimiter(0) {
            return None;
        }
        let close = (1..rope.len_lines().min(MAX_LINES))
            .take_while(|&row| rope.line_to_byte(row) <= MAX_BYTES)
            .find(|&row| delimiter(row))?;
        let base = rope.line_to_byte(1);
        let body = rope.byte_slice(base..rope.line_to_byte(close)).to_string();
        let mut result = Self {
            lines: 0..close + 1,
            fields: Vec::new(),
            closing_byte: rope.line_to_byte(close),
            indent: 0,
            eol: if body.ends_with("\r\n") || base == 5 {
                "\r\n"
            } else {
                "\n"
            },
        };
        // Keep the card editable after deleting its last property.
        if body
            .lines()
            .all(|l| l.trim().is_empty() || l.trim_start().starts_with('#'))
        {
            return Some(result);
        }
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_yaml::LANGUAGE.into())
            .ok()?;
        let tree = parser.parse(&body, None)?;
        let root = tree.root_node();
        if root.has_error() {
            return None;
        }
        let document = only(root)?;
        let block = only(document)?;
        let mapping = only(block)?;
        if mapping.kind() != "block_mapping" {
            return None;
        }
        result.indent = mapping.start_position().column;
        for pair in children(mapping) {
            let key = pair.child_by_field_name("key")?;
            let colon = (0..pair.child_count())
                .filter_map(|i| pair.child(i))
                .find(|c| c.kind() == ":")?;
            if !collect_fields {
                continue;
            }
            let key = display_value(&body[key.byte_range()]);
            let value = pair.child_by_field_name("value");
            let mut list = value
                .and_then(only)
                .and_then(|node| list(node, &body, base));
            if value.is_none() && list_property(&key) {
                list = Some(Value::List {
                    items: Vec::new(),
                    append: Insertion {
                        byte: base + colon.end_byte(),
                        style: ListStyle::Flow {
                            prefix: " [",
                            suffix: "]",
                        },
                    },
                });
            }
            let value_bytes = value.map_or(base + colon.end_byte()..base + colon.end_byte(), |v| {
                base + v.start_byte()..base + v.start_byte() + body[v.byte_range()].trim_end().len()
            });
            // Trailing standalone comments can belong to a list in the syntax tree.
            // Delete through the last data token's line, not the end of its container.
            let mut last = value.unwrap_or(colon);
            // A block scalar's body is part of the node's own byte span;
            // its only child can be the `|` or `>` indicator.
            while last.kind() != "block_scalar"
                && let Some(child) = (0..last.child_count())
                    .rev()
                    .filter_map(|i| last.child(i))
                    .find(|c| !c.is_extra())
            {
                last = child;
            }
            let end = base + last.start_byte() + body[last.byte_range()].trim_end().len();
            let rows = rope.line_to_byte(pair.start_position().row + 1)
                ..rope.line_to_byte(rope.byte_to_line(end.saturating_sub(1)) + 1);
            let raw = value.map_or("", |v| &body[v.byte_range()]);
            let source_only = list.is_none()
                && value.is_some_and(|v| {
                    !only(v).is_some_and(|n| {
                        matches!(
                            n.kind(),
                            "plain_scalar" | "single_quote_scalar" | "double_quote_scalar"
                        )
                    }) || raw.contains(['\n', '\r'])
                });
            result.fields.push(Field {
                key,
                value: list.unwrap_or_else(|| Value::Text(display_value(raw))),
                rows,
                value_bytes,
                source_only,
            });
        }
        Some(result)
    }
}

fn list(node: Node<'_>, text: &str, base: usize) -> Option<Value> {
    let flow = match node.kind() {
        "block_sequence" => false,
        "flow_sequence" => true,
        _ => return None,
    };
    let mut items = Vec::new();
    if node.named_child_count() > MAX_LINES {
        return None;
    }
    let nodes: Vec<_> = children(node).collect();
    for (i, &item) in nodes.iter().enumerate() {
        let label = if flow { item } else { only(item)? };
        // Nested collections, anchors and multiline values remain literal YAML.
        if !matches!(
            only(label)?.kind(),
            "plain_scalar" | "single_quote_scalar" | "double_quote_scalar"
        ) || item.start_position().row != item.end_position().row
        {
            return None;
        }
        let range = if flow {
            let after = nodes
                .get(i + 1)
                .map_or(node.end_byte() - 1, |n| n.start_byte());
            let before = if i == 0 {
                node.start_byte() + 1
            } else {
                nodes[i - 1].end_byte()
            };
            // Do not consume a neighbouring comment to remove a chip.
            let gap = |s: &str| s.trim().eq(",");
            if gap(&text[item.end_byte()..after]) {
                Some(item.start_byte()..after)
            } else if gap(&text[before..item.start_byte()]) {
                Some(before..item.end_byte())
            } else if nodes.len() == 1 {
                Some(item.byte_range())
            } else {
                None
            }
        } else {
            // Removing just the item preserves neighbouring whitespace/comments.
            Some(item.byte_range())
        };
        items.push(Item {
            label: display_value(&text[label.byte_range()]),
            value_bytes: base + label.start_byte()..base + label.end_byte(),
            remove: range.map(|r| base + r.start..base + r.end),
            replacement: if !flow && nodes.len() == 1 { "[]" } else { "" },
        });
    }
    let append = if flow {
        let end = node.end_byte() - 1;
        let prefix = if items.is_empty() || text[..end].trim_end().ends_with(',') {
            ""
        } else {
            ", "
        };
        Insertion {
            byte: base + end,
            style: ListStyle::Flow { prefix, suffix: "" },
        }
    } else {
        let last = nodes.last()?;
        let end = last.end_byte() + text[last.end_byte()..].find('\n')?;
        let end = end - usize::from(text[..end].ends_with('\r'));
        let eol = if text[end..].starts_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        Insertion {
            byte: base + end,
            style: ListStyle::Block {
                marker: format!("{eol}{}- ", " ".repeat(last.start_position().column)),
            },
        }
    };
    Some(Value::List { items, append })
}

#[cfg(test)]
mod tests {
    use super::*;
    use text::{Buffer, Rope};

    #[test]
    fn form_values_round_trip_in_flow_and_block_lists() {
        for s in [
            "alpha",
            "两个 词",
            "null",
            "false",
            "001",
            "x, y",
            "key: value",
            "#tag",
            "a\"b",
            "a\\b",
        ] {
            let literal = string_literal(s);
            for list in [format!("[{literal}]"), format!("\r\n    - {literal}")] {
                let src = format!("---\r\n  tags: {list}\r\n---\r\nbody");
                let p = Properties::parse(&Buffer::new(Rope::from_str(&src)).snapshot()).unwrap();
                let Value::List { items, .. } = &p.fields[0].value else {
                    panic!("not a list: {src}")
                };
                assert_eq!(items[0].label, s);
                let (pos, entry) = p.append_field("description", &literal);
                assert_eq!(&src[pos..], "---\r\nbody");
                assert!(entry.starts_with("  description: ") && entry.ends_with("\r\n"));
            }
        }
    }

    #[test]
    fn row_deletion_preserves_neighbours_and_an_empty_card() {
        for (value, extra) in [
            ("first # inline", ""),
            ("", ""),
            ("[a, b]", ""),
            ("\r\n  - one\r\n  - two # inline", ""),
            ("|\r\n  one\r\n  two", ""),
            ("{nested: text}", "\r\n# keep this"),
        ] {
            let src = format!("---\r\nbefore: a\r\nkey: {value}{extra}\r\nafter: b\r\n---");
            let mut out = src.clone();
            let p = Properties::parse(&Buffer::new(Rope::from_str(&src)).snapshot()).unwrap();
            out.replace_range(p.fields[1].rows.clone(), "");
            let expected = format!("---\r\nbefore: a{extra}\r\nafter: b\r\n---");
            assert_eq!(out, expected, "{src}");
        }
        assert!(
            Properties::parse(&Buffer::new(Rope::from_str("---\r\n---")).snapshot())
                .unwrap()
                .fields
                .is_empty()
        );
    }

    #[test]
    fn leading_yaml_only_and_edits_address_original_utf8_bytes() {
        let s = "---\r\ntitle: 中文\r\ntags:\r\n  - 测试\r\n  - two # keep\r\nmore: [one, two]\r\n---\r\n# 正文";
        let parse = |s: &str| {
            let snapshot = Buffer::new(Rope::from_str(s)).snapshot();
            let card = Properties::parse(&snapshot);
            assert_eq!(
                Properties::block_lines(&snapshot),
                card.as_ref().map(|card| card.lines.clone()),
                "{s}"
            );
            card
        };
        let p = parse(s).unwrap();
        assert_eq!(p.lines, 0..7);
        let Value::List { items, append } = &p.fields[1].value else {
            panic!()
        };
        assert_eq!(&s[items[0].remove.clone().unwrap()], "- 测试");
        assert!(s[append.byte..].starts_with("\r\nmore:"));
        assert_eq!(
            append.items(["新", "true"]).unwrap(),
            "\r\n  - 新\r\n  - \"true\""
        );
        let Value::List { items, .. } = &p.fields[2].value else {
            panic!()
        };
        assert_eq!(&s[items[0].remove.clone().unwrap()], "one, ");
        for invalid in [
            "body\n---\nx: y\n---",
            "---\nplain\n---",
            "---\na: b",
            "---\nx: [\n---",
        ] {
            assert!(parse(invalid).is_none());
        }
    }
}
