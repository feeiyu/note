//! Shared block-prefix rules for projection, caret placement and Enter.
//! All offsets are UTF-8 bytes in one bounded source line.
use std::ops::Range;

pub(super) fn is_blank_byte(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl AlertKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ListMarker {
    pub range: Range<usize>,
    pub number: Option<u64>,
    pub delimiter: char,
}

impl ListMarker {
    pub(super) fn delimiter_end(&self, source: &str) -> usize {
        let marker = source[self.range.clone()].trim_end_matches([' ', '\t']);
        self.range.start + marker.len()
    }
}

/// Source indentation and marker of the innermost item, including `- - item`.
pub struct ListItemPrefix<'a> {
    source: &'a str,
    outer: usize,
    marker: ListMarker,
    pub(super) content_start: usize,
    task: bool,
}

impl ListItemPrefix<'_> {
    /// Nesting depends on the marker plus one separator, not body padding.
    /// `continuation` still keeps all padding for visual text alignment.
    pub(super) fn marker_columns(&self) -> usize {
        self.source[self.outer..self.marker.delimiter_end(self.source)]
            .bytes()
            .map(markdown_columns)
            .sum::<usize>()
            + 1
    }

    /// Only the first space or tab after the delimiter belongs to the marker.
    pub(super) fn body_padding(&self) -> Range<usize> {
        self.marker.delimiter_end(self.source) + 1..self.marker.range.end
    }

    fn indentation(&self, end: usize) -> String {
        let mut indent = self.source[..self.outer].to_owned();
        indent.extend(
            self.source[self.outer..end]
                .bytes()
                .map(|b| if b == b'\t' { '\t' } else { ' ' }),
        );
        indent
    }

    /// Task checkboxes are content, not part of the Markdown indentation.
    pub fn continuation(&self) -> String {
        self.indentation(self.marker.range.end)
    }

    pub fn sibling(&self) -> String {
        let mut next = self.indentation(self.marker.range.start);
        if let Some(number) = self.marker.number {
            next.push_str(&(number + 1).to_string());
        }
        next.push(self.marker.delimiter);
        next.push(' ');
        if self.task {
            next.push_str("[ ] ");
        }
        next
    }
}

pub(super) fn markdown_columns(byte: u8) -> usize {
    if byte == b'\t' { 4 } else { 1 }
}

#[derive(Clone, Debug, Default)]
pub struct BlockPrefix {
    pub content_start: usize,
    pub quote_markers: Vec<Range<usize>>,
    pub indent: usize,
    pub list: Option<ListMarker>,
    pub task: Option<(Range<usize>, bool)>,
    pub heading: Option<Range<usize>>,
    pub alert: Option<(Range<usize>, AlertKind)>,
}

impl BlockPrefix {
    pub fn parse(source: &str) -> Self {
        let bytes = source.as_bytes();
        let mut result = Self::default();
        let mut offset = 0;
        loop {
            while matches!(bytes.get(offset), Some(b' ' | b'\t')) {
                result.indent += markdown_columns(bytes[offset]);
                offset += 1;
            }
            // A compact run shares its final separator: ">>> text" has
            // three levels, but an unfinished ">>" must remain editable.
            let count = bytes[offset..].iter().take_while(|&&b| b == b'>').count();
            if count == 0 || bytes.get(offset + count) != Some(&b' ') {
                break;
            }
            for level in 1..=count {
                let start = offset;
                offset += 1 + usize::from(level == count);
                result.quote_markers.push(start..offset);
            }
        }
        let marker_start = offset;
        let mut number = None;
        let delimiter = match bytes.get(offset) {
            Some(b'-' | b'*' | b'+') => {
                offset += 1;
                Some(bytes[marker_start] as char)
            }
            Some(b'0'..=b'9') => {
                while bytes.get(offset).is_some_and(u8::is_ascii_digit) {
                    offset += 1;
                }
                if offset - marker_start <= 9 && matches!(bytes.get(offset), Some(b'.' | b')')) {
                    number = source[marker_start..offset].parse().ok();
                    offset += 1;
                    Some(bytes[offset - 1] as char)
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(delimiter) = delimiter
            && matches!(bytes.get(offset), Some(b' ' | b'\t'))
        {
            while matches!(bytes.get(offset), Some(b' ' | b'\t')) {
                offset += 1;
            }
            result.list = Some(ListMarker {
                range: marker_start..offset,
                number,
                delimiter,
            });
            if source[offset..].starts_with("[ ]")
                || source[offset..].starts_with("[x]")
                || source[offset..].starts_with("[X]")
            {
                let end = offset + 3;
                if end == source.len() || matches!(bytes.get(end), Some(b' ' | b'\t')) {
                    result.task = Some((offset..end, bytes[offset + 1] != b' '));
                    offset = end;
                    while matches!(bytes.get(offset), Some(b' ' | b'\t')) {
                        offset += 1;
                    }
                }
            }
        } else {
            offset = marker_start;
        }
        let heading_start = offset;
        while bytes.get(offset) == Some(&b'#') {
            offset += 1;
        }
        if (1..=6).contains(&(offset - heading_start))
            && (offset == source.len() || matches!(bytes.get(offset), Some(b' ' | b'\t')))
        {
            while matches!(bytes.get(offset), Some(b' ' | b'\t')) {
                offset += 1;
            }
            result.heading = Some(heading_start..offset);
        } else {
            offset = heading_start;
        }
        result.content_start = offset;
        if !result.quote_markers.is_empty()
            && source[offset..].starts_with("[!")
            && let Some(end) = source[offset..].find(']')
        {
            let kind = match source[offset + 2..offset + end]
                .to_ascii_uppercase()
                .as_str()
            {
                "NOTE" => Some(AlertKind::Note),
                "TIP" => Some(AlertKind::Tip),
                "IMPORTANT" => Some(AlertKind::Important),
                "WARNING" => Some(AlertKind::Warning),
                "CAUTION" => Some(AlertKind::Caution),
                _ => None,
            };
            if let Some(kind) = kind {
                result.alert = Some((offset..offset + end + 1, kind));
            }
        }
        result
    }

    /// Consume the same completed inline list chain for rendering and editing.
    /// Returned markers exclude the outer marker and retain source byte ranges.
    pub fn nested_lists(&mut self, source: &str) -> Vec<ListMarker> {
        let mut nested = Vec::new();
        while self.list.is_some() && self.task.is_none() && self.heading.is_none() {
            let offset = self.content_start;
            let mut next = Self::parse(&source[offset..]);
            if next.list.is_none() || !next.quote_markers.is_empty() {
                break;
            }
            let marker = next.list.as_mut().unwrap();
            marker.range = marker.range.start + offset..marker.range.end + offset;
            nested.push(marker.clone());
            next.content_start += offset;
            if let Some((range, _)) = &mut next.task {
                *range = range.start + offset..range.end + offset;
            }
            if let Some(range) = &mut next.heading {
                *range = range.start + offset..range.end + offset;
            }
            *self = next;
        }
        nested
    }

    pub fn quote_prefix<'a>(&self, source: &'a str) -> &'a str {
        &source[..self.quote_markers.last().map(|r| r.end).unwrap_or(0)]
    }

    /// Both the body and the closer continue the opening line's container.
    /// A list marker on the opener becomes padding, not another list item.
    pub(super) fn fence_continuation<'a>(&self, source: &'a str) -> std::borrow::Cow<'a, str> {
        if let Some(item) = self.list_item(source) {
            item.continuation().into()
        } else {
            source[..self.content_start].into()
        }
    }

    /// Width of the continuation's padding without constructing it for
    /// every code row. List marker characters each become one space.
    pub(super) fn fence_indent(&self, source: &str) -> usize {
        self.indent
            + self.list.as_ref().map_or(0, |marker| {
                source[marker.range.clone()]
                    .bytes()
                    .map(markdown_columns)
                    .sum::<usize>()
            })
    }

    pub(super) fn outer_quote_indent(&self, source: &str) -> usize {
        self.quote_markers.first().map_or(0, |marker| {
            source[..marker.start].bytes().map(markdown_columns).sum()
        })
    }

    pub fn list_item<'a>(&self, source: &'a str) -> Option<ListItemPrefix<'a>> {
        let outer = self.list.as_ref()?.range.start;
        let mut inner = self.clone();
        inner.nested_lists(source);
        Some(ListItemPrefix {
            source,
            outer,
            marker: inner.list?,
            content_start: inner.content_start,
            task: inner.task.is_some(),
        })
    }

    /// Count quote levels only on a line with no other syntax. An empty
    /// list item, task or heading still has a marker after the quote prefix.
    pub fn blank_quote_depth(&self, source: &str) -> Option<usize> {
        source[self.quote_prefix(source).len()..]
            .bytes()
            .all(is_blank_byte)
            .then_some(self.quote_markers.len())
    }

    pub(super) fn ends_in_bare_quote(&self, source: &str) -> bool {
        source[self.quote_prefix(source).len()..].trim_start_matches([' ', '\t']) == ">"
    }

    /// A final `>` needs no space to separate blocks in an existing quote.
    /// Only consume it at a confirmed depth: a newly typed opener stays visible.
    pub fn in_quote(mut self, source: &str, depth: usize) -> Self {
        if depth == self.quote_markers.len() + 1 && self.ends_in_bare_quote(source) {
            self.quote_markers.push(source.len() - 1..source.len());
            self.content_start = source.len();
        }
        self
    }

    pub(super) fn quote_depth_at(&self, node_column: usize) -> Option<usize> {
        // Tree-sitter includes optional indentation in the quote node, but
        // our markers start at `>`. Only whitespace can precede the next
        // marker within a parsed quote prefix.
        self.quote_markers
            .iter()
            .position(|marker| marker.start >= node_column)
            .map(|level| level + 1)
    }

    /// Byte offset of code after its Markdown container. Additional whitespace
    /// belongs to the code, not the container. `self` must describe `source`.
    pub fn code_body_start(&self, source: &str, context: &BlockContext) -> usize {
        let mut start = self
            .quote_markers
            .iter()
            .take(context.quote_depth)
            .next_back()
            .map_or(0, |r| r.end);
        if context.indented_code {
            start += text::indent_prefix_bytes(&source[start..], 4, 4);
        } else if context.in_fence {
            let mut columns = Self::parse(&source[..start]).indent;
            while columns < context.fence_indent
                && matches!(source.as_bytes().get(start), Some(b' ' | b'\t'))
            {
                let width = if source.as_bytes()[start] == b'\t' {
                    4
                } else {
                    1
                };
                if columns + width > context.fence_indent {
                    break;
                }
                columns += width;
                start += 1;
            }
        }
        start
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FenceMarker {
    pub start: usize,
    pub end: usize,
    pub character: u8,
    pub info: Range<usize>,
}

impl FenceMarker {
    pub fn parse(source: &str) -> Option<Self> {
        let prefix = BlockPrefix::parse(source);
        // Heading text is not a block container that a fence can continue.
        if prefix.heading.is_some() {
            return None;
        }
        let start = prefix.content_start;
        let character = *source.as_bytes().get(start)?;
        if !matches!(character, b'`' | b'~') {
            return None;
        }
        let count = source.as_bytes()[start..]
            .iter()
            .take_while(|&&b| b == character)
            .count();
        if count < 3 {
            return None;
        }
        let end = start + count;
        if character == b'`' && source[end..].contains('`') {
            return None;
        }
        let info_start = end + source[end..].len() - source[end..].trim_start().len();
        Some(Self {
            start,
            end,
            character,
            info: info_start..source.trim_end().len().max(info_start),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FenceRole {
    Open,
    Close,
}

#[derive(Clone, Debug, Default)]
pub struct BlockContext {
    pub flow: crate::BlockFlow,
    /// A bounded parse could not establish whether this row is inside code.
    pub unverified: bool,
    pub quote_depth: usize,
    pub list_depth: usize,
    /// Source row of the marker for this item or its indented text continuation.
    pub list_item: Option<usize>,
    /// Largest displayed digit count in a multi-item ordered list, or zero.
    pub ordered_list_digits: usize,
    pub heading: u8,
    pub heading_underline: bool,
    /// Absolute row of the Setext underline, also present on its heading text.
    pub setext_underline_row: Option<usize>,
    pub indented_code: bool,
    /// Shared document definitions, resolved on the language worker, never by painting.
    pub definitions: std::sync::Arc<crate::Definitions>,
    pub footnote_definition: Option<String>,
    pub alert: Option<AlertKind>,
    pub fence: Option<FenceRole>,
    /// Unlike CommonMark's EOF recovery, an unfinished fence is not styled as
    /// a block covering the rest of the document in the editing surface.
    pub closed_fence: bool,
    pub in_fence: bool,
    /// Absolute source rows, including both delimiters. Lets the presentation
    /// retain a proven block even when a bounded preview omits its opening.
    pub fence_lines: Option<Range<usize>>,
    /// Layout indentation shared by every row of a fenced block, in columns.
    pub fence_indent: usize,
    pub table: Option<crate::TableInfo>,
    /// A bare `$$` on a top-level prose row is eligible for pairing on Enter.
    pub math_fence_delimiter: bool,
}

impl BlockContext {
    pub fn block_separator(&self) -> bool {
        self.flow.before == crate::RowBoundary::Separator
            && !self.unverified
            && !self.in_fence
            && self.table.is_none()
    }

    pub(crate) fn unverified() -> Self {
        Self {
            unverified: true,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineEdit {
    /// UTF-8 byte range relative to the input source, not the replacement.
    pub range: Range<usize>,
    pub text: String,
    /// Caret byte offset within inserted text (paired fences stop in the body).
    pub caret: usize,
}

impl LineEdit {
    pub(crate) fn replace(range: Range<usize>, text: String) -> Self {
        Self {
            range,
            caret: text.len(),
            text,
        }
    }
}

pub fn newline_edit(source: &str, cursor: usize, context: &BlockContext, eol: &str) -> LineEdit {
    newline_with_prefix(source, BlockPrefix::parse(source), cursor, context, eol)
}

pub(super) fn newline_with_prefix(
    source: &str,
    prefix: BlockPrefix,
    cursor: usize,
    context: &BlockContext,
    eol: &str,
) -> LineEdit {
    let mut prefix = prefix.in_quote(source, context.quote_depth);
    if context.in_fence && context.closed_fence {
        prefix.quote_markers.truncate(context.quote_depth);
    }
    if context.fence == Some(FenceRole::Open)
        && !context.closed_fence
        && let Some(fence) = FenceMarker::parse(source)
        && cursor == source.len()
    {
        let container = prefix.fence_continuation(source);
        let ticks = &source[fence.start..fence.end];
        let text = format!("{eol}{container}{eol}{container}{ticks}");
        return LineEdit {
            range: cursor..cursor,
            caret: eol.len() + container.len(),
            text,
        };
    }
    // Do not auto-list inside code. Quotes still need their outer marker.
    if !(context.in_fence && context.closed_fence) && cursor >= prefix.content_start {
        if let Some(item) = prefix.list_item(source) {
            if source[item.content_start..].trim().is_empty() {
                let text = format!("{eol}{}", item.indentation(item.marker.range.start));
                return LineEdit {
                    range: item.marker.range.start..source.len(),
                    caret: text.len(),
                    text,
                };
            }
            let text = format!("{eol}{}", item.sibling());
            return LineEdit {
                range: cursor..cursor,
                caret: text.len(),
                text,
            };
        }
        if let Some(last) = prefix.quote_markers.last()
            && prefix.blank_quote_depth(source).is_some()
        {
            // Preserve the separator shared by the remaining compact prefix.
            let separator = if source[..last.start].ends_with('>') {
                " "
            } else {
                ""
            };
            return LineEdit {
                range: last.start..source.len(),
                text: separator.into(),
                caret: separator.len(),
            };
        }
    }
    let text = format!("{eol}{}", prefix.quote_prefix(source));
    LineEdit {
        range: cursor..cursor,
        caret: text.len(),
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_body_start_preserves_code_whitespace_and_container_boundaries() {
        for (source, indented_code, in_fence, fence_indent, expected) in [
            ("  value", false, false, 0, 0),
            ("  \tvalue", false, true, 2, 2),
            (" \tvalue", false, true, 2, 1),
            (" \tvalue", true, true, 0, 2),
            (">   \tvalue", false, true, 2, 4),
            ("  >   value", false, true, 4, 6),
            ("  > \tvalue", false, true, 2, 4),
            (">  \tvalue", true, true, 0, 4),
            ("", false, true, 2, 0),
            ("  中文", false, true, 2, 2),
        ] {
            let context = BlockContext {
                indented_code,
                in_fence,
                fence_indent,
                quote_depth: BlockPrefix::parse(source).quote_markers.len(),
                ..Default::default()
            };
            let start = BlockPrefix::parse(source).code_body_start(source, &context);
            assert_eq!(start, expected, "{source:?}");
            let projection = crate::Projection::for_editor(source, true, &context, false);
            assert_eq!(projection.prefix_end, start);
            assert_eq!(projection.rich.text, source[start..]);
        }
    }

    #[test]
    fn nested_prefixes_and_empty_items_have_a_real_caret() {
        for (source, depth, indent, start) in [
            ("- ", 0, 0, 2),
            ("*", 0, 0, 0),
            ("12. ", 0, 0, 4),
            ("> - ", 1, 0, 4),
            (">   2) text", 1, 2, 7),
            ("> > * [x] 中文", 2, 0, 10),
        ] {
            let p = BlockPrefix::parse(source);
            assert_eq!(
                (p.quote_markers.len(), p.indent, p.content_start),
                (depth, indent, start),
                "{source}"
            );
        }
    }
    #[test]
    fn list_markers_require_following_whitespace() {
        for marker in ["*", "-", "+", "1.", "12)"] {
            for container in ["", "  ", "> ", "> > "] {
                let source = format!("{container}{marker}");
                let prefix = BlockPrefix::parse(&source);
                assert!(prefix.list.is_none(), "{source}");
                assert_eq!(prefix.content_start, container.len(), "{source}");
                let edit = newline_edit(&source, source.len(), &BlockContext::default(), "\n");
                assert_eq!(edit.range, source.len()..source.len(), "{source}");
                assert_eq!(edit.text, format!("\n{}", prefix.quote_prefix(&source)));
                for whitespace in [" ", "\t"] {
                    let completed = format!("{source}{whitespace}");
                    let prefix = BlockPrefix::parse(&completed);
                    assert!(prefix.list.is_some(), "{completed}");
                    assert_eq!(prefix.content_start, completed.len());
                }
            }
        }
    }
    #[test]
    fn enter_continues_lists_quotes_and_exits_empty_containers() {
        for (source, inserted, range) in [
            ("- one", "\n- ", 5..5),
            ("* one", "\n* ", 5..5),
            ("9. nine", "\n10. ", 7..7),
            ("2) two", "\n3) ", 6..6),
            ("> quote", "\n> ", 7..7),
            ("> > nested", "\n> > ", 10..10),
            (">   2. two", "\n>   3. ", 10..10),
            ("> - [x] task", "\n> - [ ] ", 12..12),
            ("> - ", "\n> ", 2..4),
            ("> ", "", 0..2),
            ("> > ", "", 2..4),
        ] {
            let edit = newline_edit(source, source.len(), &BlockContext::default(), "\n");
            assert_eq!(
                (edit.text.as_str(), edit.range),
                (inserted, range),
                "{source}"
            );
        }
    }
    #[test]
    fn fences_are_paired_as_one_edit_and_quotes_are_preserved() {
        let context = BlockContext {
            fence: Some(FenceRole::Open),
            in_fence: true,
            ..Default::default()
        };
        let edit = newline_edit("> ```rust", 9, &context, "\r\n");
        assert_eq!(edit.text, "\r\n> \r\n> ```");
        assert_eq!(edit.caret, 4);
        for (source, continuation, marker) in [
            ("  ```", "  ", "```"),
            (">   ~~~~rust", ">   ", "~~~~"),
            ("  >   ```rust", "  >   ", "```"),
            ("> 12. ```", ">     ", "```"),
        ] {
            let edit = newline_edit(source, source.len(), &context, "\r\n");
            assert_eq!(
                edit.text,
                format!("\r\n{continuation}\r\n{continuation}{marker}")
            );
            assert_eq!(edit.caret, 2 + continuation.len());
        }
        let code = BlockContext {
            in_fence: true,
            closed_fence: true,
            ..Default::default()
        };
        assert_eq!(newline_edit("- not a list", 12, &code, "\n").text, "\n");
        assert!(FenceMarker::parse("```rust").is_some());
        assert!(FenceMarker::parse("`inline`").is_none());
        assert!(FenceMarker::parse("> # ```rust").is_none());
        assert_eq!(
            BlockPrefix::parse("> [!warning]").alert.unwrap().1,
            AlertKind::Warning
        );
    }
}
