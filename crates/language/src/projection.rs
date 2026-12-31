//! A rendered line with a reversible mapping back to Markdown byte ranges.
//! Hidden syntax is not part of the caret's visual movement or deletion.
use crate::highlight::{self, Inline};
use crate::{AlertKind, BlockContext, BlockPrefix, FenceMarker, RichLine, Span, Style};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// Byte range with a one-to-one display mapping for a conservative subset
/// of lines: plain ASCII text, optionally following an ATX heading marker.
/// Callers still have to rule out enclosing blocks such as media previews.
pub fn plain_text_body(line: &str) -> Option<Range<usize>> {
    let line = line.trim_end_matches(['\r', '\n']);
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return None;
    }
    let hashes = rest.bytes().take_while(|&byte| byte == b'#').count();
    let body = match hashes {
        0 => rest,
        1..=6 => rest[hashes..].strip_prefix(' ')?,
        _ => return None,
    };
    (body
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && body
            .as_bytes()
            .last()
            .is_some_and(u8::is_ascii_alphanumeric)
        && body
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b' '))
    .then(|| line.len() - body.len()..line.len())
}

fn list_bullet(marker: &crate::blocks::ListMarker, depth: usize) -> String {
    marker
        .number
        .map(|n| format!("{n}{}", marker.delimiter))
        .unwrap_or_else(|| {
            match depth {
                2 => "◦",
                3.. => "▪",
                _ => "•",
            }
            .into()
        })
}

fn paired_html_openings(events: &[(Event<'_>, Range<usize>)]) -> std::collections::HashSet<usize> {
    let mut openings = std::collections::HashSet::new();
    let mut stack = Vec::new();
    for (event, range) in events {
        let (Event::InlineHtml(text) | Event::Html(text)) = event else {
            continue;
        };
        let tag = text.to_ascii_lowercase();
        let name = tag
            .trim_start_matches("</")
            .trim_start_matches('<')
            .trim_end_matches('>');
        if !matches!(name, "b" | "strong" | "i" | "em" | "u" | "s" | "del") {
            continue;
        }
        if tag.starts_with("</") {
            if let Some((open, byte)) = stack.pop() {
                if open == name {
                    openings.insert(byte);
                } else {
                    stack.clear();
                }
            }
        } else {
            stack.push((name.to_owned(), range.start));
        }
    }
    openings
}

#[derive(Clone, Debug)]
pub struct Link {
    pub display: Range<usize>,
    pub destination: String,
    pub source_row: Option<usize>,
}

impl Link {
    /// Only explicitly supported external protocols are handed to the OS.
    pub fn external_url(&self) -> Option<&str> {
        external_url(&self.destination)
    }
}

/// Ranges of automatically linked text, shared with inline extensions so
/// delimiters in an actual URL never change its destination.
pub(super) fn bare_urls(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut from = 0;
    std::iter::from_fn(move || {
        while let Some(relative) = text.as_bytes()[from..]
            .windows(4)
            .position(|bytes| bytes.eq_ignore_ascii_case(b"http"))
        {
            let start = from + relative;
            from = start + 4;
            let scheme = ["https://", "http://"].into_iter().find(|s| {
                text[start..]
                    .get(..s.len())
                    .is_some_and(|p| p.eq_ignore_ascii_case(s))
            });
            let Some(scheme) = scheme else { continue };
            if text[..start].ends_with(char::is_alphanumeric) {
                continue;
            }
            let mut end = text[start..]
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '；' | '，' | '。')
                })
                .map_or(text.len(), |n| start + n);
            while end > start {
                let url = &text[start..end];
                let last = url.chars().next_back().unwrap();
                if matches!(last, '.' | ',' | ';' | ':' | '!' | '?')
                    || (last == ')' && url.matches(')').count() > url.matches('(').count())
                    || (last == ']' && url.matches(']').count() > url.matches('[').count())
                {
                    end -= last.len_utf8();
                } else {
                    break;
                }
            }
            from = end;
            if end > start + scheme.len() {
                return Some(start..end);
            }
        }
        None
    })
}

/// The same destinations may be opened by the editor or linked from a PDF.
pub fn external_url(destination: &str) -> Option<&str> {
    let (scheme, _) = destination.split_once(':')?;
    (["http", "https", "mailto"]
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s))
        && !destination.chars().any(char::is_control))
    .then_some(destination)
}

#[derive(Clone, Debug)]
pub struct Glyph {
    pub display: Range<usize>,
    pub source: Range<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Projection {
    pub rich: RichLine,
    pub glyphs: Vec<Glyph>,
    pub heading: u8,
    pub bullet: Option<String>,
    /// Source byte before the rendered list marker, a separate caret stop.
    pub bullet_start: Option<usize>,
    pub quote: bool,
    pub quote_depth: usize,
    /// Columns before the first `>`, excluding indentation inside the quote.
    pub outer_quote_indent: usize,
    pub indent: usize,
    pub alert: Option<AlertKind>,
    /// Only the rendered title gets an icon, not the body or editable marker.
    pub alert_title: bool,
    pub rule: bool,
    pub fence: bool,
    /// Paint-only hint: never participates in text or caret mapping.
    pub placeholder: Option<&'static str>,
    pub prefix_end: usize,
    pub task: Option<(Range<usize>, bool)>,
    pub links: Vec<Link>,
    /// Source ranges including both delimiters. Keep ordinary text and its
    /// byte mapping until the renderer has a successful inline preview.
    pub inline_math: Vec<Range<usize>>,
    /// Table image spans and their resolved destinations. Source ranges remain
    /// stable when revealing an adjacent inline construct shifts display bytes.
    pub cell_images: Vec<(Range<usize>, String)>,
    // A table break is a single editable newline, even within revealed markup.
    has_cell_breaks: bool,
    formats: Vec<Range<usize>>,
}

fn is_html_break(tag: &str) -> bool {
    ["<br>", "<br/>", "<br />"]
        .iter()
        .any(|s| tag.eq_ignore_ascii_case(s))
}

impl Projection {
    /// Reserve one em for a painted checkbox, independent of its checked state.
    pub const TASK_CELL: &'static str = "\u{2003}";

    /// Local source bytes covered by the painted rule, not its container prefix.
    /// The rule terminates the projected row and is mapped by its final glyph.
    pub fn rule_source(&self) -> Option<&Range<usize>> {
        if !self.rule {
            return None;
        }
        self.glyphs.last().map(|g| &g.source)
    }

    /// Source bytes, display bytes, and TeX used for an inline preview.
    /// Prefetch and paint must use the same projected text as their cache key.
    pub fn inline_formulae(&self) -> impl Iterator<Item = (&Range<usize>, Range<usize>, &str)> {
        let mut glyphs = self.glyphs.iter().peekable();
        self.inline_math.iter().filter_map(move |range| {
            while glyphs.next_if(|g| g.source.end <= range.start).is_some() {}
            let start = glyphs.peek()?.display.start;
            let display = start..start + range.len();
            let tex = self
                .rich
                .text
                .get(display.clone())?
                .strip_prefix('$')?
                .strip_suffix('$')?;
            Some((range, display, tex))
        })
    }

    /// Inline-only Markdown for table cells. A sentinel prevents leading '#',
    /// '-' or '>' from being interpreted as a paragraph-level block.
    pub fn inline(source: &str) -> Self {
        Self::inline_with_definitions(source, &crate::Definitions::default())
    }

    pub fn inline_with_definitions(source: &str, definitions: &crate::Definitions) -> Self {
        Self::project_cell(source, definitions, |_| {})
    }

    /// Project the heading's first line without revealing editing syntax. Keep
    /// the ATX marker in the parser input so closing hashes and literal `C#`
    /// are distinguished by Markdown rather than by trimming characters.
    pub(crate) fn heading_label(source: &str, definitions: &crate::Definitions) -> RichLine {
        let mut result = Self::default();
        result.append_inline(
            source,
            &definitions.inline_source(source),
            0,
            definitions,
            Some(0),
            |_| {},
        );
        let mut rich = result.rich;
        // Outline rows and TOC links are single-line labels, including <br>.
        if rich.text.contains(['\r', '\n']) {
            rich.text = rich.text.replace(['\r', '\n'], " ");
        }
        rich.spans.retain(|span| span.style != Style::Text);
        rich
    }

    fn project_cell(
        source: &str,
        definitions: &crate::Definitions,
        on_text: impl FnMut(&Range<usize>),
    ) -> Self {
        // Separate the sentinel from the source: an adjacent letter changes
        // delimiter flanking rules for **+240**, __bold__, and similar spans.
        const PREFIX: &str = "x ";
        let wrapped = definitions.inline_source(&format!("{PREFIX}{source}"));
        let mut result = Self::default();
        result.append_inline(
            source,
            &wrapped,
            -(PREFIX.len() as isize),
            definitions,
            None,
            on_text,
        );
        result.has_cell_breaks = result.rich.text.contains('\n');
        let trailing = source.trim_end_matches([' ', '\t']).len();
        if trailing < source.len()
            && result
                .glyphs
                .last()
                .is_none_or(|g| g.source.end <= trailing)
        {
            result.append(
                &source[trailing..],
                trailing..source.len(),
                source,
                Style::Text,
            );
        }
        result
    }

    fn append_table_code(&mut self, text: &str, range: Range<usize>, source: &str) {
        let Some(offset) = source[range.clone()]
            .find(text)
            .filter(|_| text.contains("\\|"))
        else {
            self.append(text, range, source, Style::Code);
            return;
        };
        let base = range.start + offset;
        let display_start = self.rich.text.len();
        let mut chars = text.char_indices().peekable();
        while let Some((offset, ch)) = chars.next() {
            let (ch, bytes) = if ch == '\\' && chars.peek().is_some_and(|(_, c)| *c == '|') {
                chars.next();
                ('|', base + offset..base + offset + 2)
            } else {
                (ch, base + offset..base + offset + ch.len_utf8())
            };
            let start = self.rich.text.len();
            self.rich.text.push(ch);
            self.glyphs.push(Glyph {
                display: start..self.rich.text.len(),
                source: bytes,
            });
        }
        self.rich.spans.push(Span {
            bytes: display_start..self.rich.text.len(),
            style: Style::Code,
        });
    }

    pub fn plain(source: &str, code: bool) -> Self {
        let mut result = Self::default();
        result.rich.code = code;
        result.append(source, 0..source.len(), source, Style::Text);
        result
    }

    /// Keep source glyphs literal while still painting an enclosing quote.
    pub fn container_text(source: &str, context: &BlockContext) -> Self {
        let prefix = BlockPrefix::parse(source);
        let start = prefix.quote_prefix(source).len();
        let mut result = Self::with_quote(source, &prefix, context);
        result.indent = result.outer_quote_indent;
        result.prefix_end = start;
        result.append(&source[start..], start..source.len(), source, Style::Text);
        result
    }

    /// Until confirmation, the delimiter is literal text at the same
    /// position as the first tick. Layout already accounts for indentation.
    pub fn fence_draft(source: &str, context: &BlockContext, dim: Option<Range<usize>>) -> Self {
        let mut prefix = BlockPrefix::parse(source);
        let mut result = Self::with_quote(source, &prefix, context);
        result.indent = prefix.indent;
        result.apply_list_markers(source, &mut prefix, context.list_depth);
        result.append_list_body_spaces(source, &prefix);
        let mut from = prefix.content_start;
        if let Some(dim) = dim {
            result.append(&source[dim.clone()], dim.clone(), source, Style::Comment);
            from = dim.end;
        }
        result.append(&source[from..], from..source.len(), source, Style::Text);
        result
    }

    /// Map syntax highlighting from the source onto the visible code, including expanded tabs.
    pub fn apply_code_spans(&mut self, spans: &[Span]) {
        self.rich.spans = spans
            .iter()
            .filter_map(|span| {
                let bytes = self.source_to_display(span.bytes.start)
                    ..self.source_to_display(span.bytes.end);
                (!bytes.is_empty()).then_some(Span {
                    bytes,
                    style: span.style,
                })
            })
            .collect();
    }

    /// Shape Tabs as spaces while retaining a single source-character
    /// boundary. Native text shapers do not provide consistent Tab geometry.
    pub fn expand_tabs(&mut self, width: usize) {
        if !self.rich.text.contains('\t') {
            return;
        }
        let width = width.max(1);
        let mut offsets = vec![0; self.rich.text.len() + 1];
        let mut text = String::new();
        let mut column = 0;
        for (byte, ch) in self.rich.text.char_indices() {
            offsets[byte] = text.len();
            if ch == '\t' {
                let spaces = width - column % width;
                text.push_str(&" ".repeat(spaces));
                column += spaces;
            } else {
                text.push(ch);
                column = if ch == '\n' { 0 } else { column + 1 };
            }
            offsets[byte + ch.len_utf8()] = text.len();
        }
        for glyph in &mut self.glyphs {
            glyph.display = offsets[glyph.display.start]..offsets[glyph.display.end];
        }
        for span in &mut self.rich.spans {
            span.bytes = offsets[span.bytes.start]..offsets[span.bytes.end];
        }
        self.rich.text = text;
    }

    pub fn markdown(source: &str, code: bool) -> Self {
        Self::for_editor(source, code, &BlockContext::default(), false)
    }

    fn with_quote(source: &str, prefix: &BlockPrefix, context: &BlockContext) -> Self {
        let mut result = Self {
            quote_depth: context.quote_depth.max(prefix.quote_markers.len()),
            outer_quote_indent: prefix.outer_quote_indent(source),
            ..Self::default()
        };
        if source[prefix.content_start..].starts_with('>') {
            result.quote_depth = prefix.quote_markers.len();
        }
        result.quote = result.quote_depth > 0;
        result.alert = prefix
            .alert
            .as_ref()
            .map(|(_, kind)| *kind)
            .or(context.alert)
            .filter(|_| result.quote);
        result.rich.block = context.clone();
        result
    }

    /// Measure the structural prefix, including an inline chain such as `- - `.
    /// Only a text continuation follows editable spaces in the item's body.
    pub fn list_markers(source: &str, depth: usize, include_body_spaces: bool) -> Self {
        let mut prefix = BlockPrefix::parse(source);
        let mut result = Self {
            indent: prefix.indent,
            outer_quote_indent: prefix.outer_quote_indent(source),
            ..Default::default()
        };
        result.apply_list_markers(source, &mut prefix, depth);
        if include_body_spaces {
            result.append_list_body_spaces(source, &prefix);
        }
        result
    }

    fn append_list_body_spaces(&mut self, source: &str, prefix: &BlockPrefix) {
        // Only one separator belongs to list syntax; additional whitespace
        // is editable body text and also contributes to hanging alignment.
        if prefix.heading.is_none()
            && let Some(marker) = &prefix.list
        {
            let separator = prefix
                .task
                .as_ref()
                .map_or_else(|| marker.delimiter_end(source), |(range, _)| range.end);
            let end = prefix.content_start;
            let visible = (separator + 1).min(end);
            if visible < end {
                self.prefix_end = visible;
                self.append(&source[visible..end], visible..end, source, Style::Text);
            }
        }
    }

    fn apply_list_markers(&mut self, source: &str, prefix: &mut BlockPrefix, depth: usize) {
        let outer = prefix.list.clone();
        self.bullet_start = outer.as_ref().map(|list| list.range.start);
        let nested = prefix.nested_lists(source);
        let outer_depth = depth.saturating_sub(nested.len()).max(1);
        self.bullet = outer
            .as_ref()
            .map(|marker| list_bullet(marker, outer_depth));
        self.prefix_end = prefix.content_start;
        self.task = prefix.task.clone();
        if prefix.task.is_some() && nested.is_empty() {
            self.bullet = Some(Self::TASK_CELL.into());
        }
        for (index, marker) in nested.iter().enumerate() {
            let task = (index + 1 == nested.len())
                .then_some(prefix.task.as_ref())
                .flatten();
            let (text, range) = if let Some((range, _)) = task {
                // Reserve a mapped cell for the inline checkbox painted by the editor.
                (Self::TASK_CELL.into(), range.clone())
            } else {
                (
                    list_bullet(marker, outer_depth + index + 1),
                    marker.range.start..marker.delimiter_end(source) + 1,
                )
            };
            // Keep the separator mapped for motion and deletion, but let layout
            // size it as a gap, not as a space in the user's text.
            self.append(&format!("{text} "), range, source, Style::ListMarker);
        }
    }

    pub fn for_editor(source: &str, code: bool, context: &BlockContext, active: bool) -> Self {
        Self::project_row(source, code, context, active, |_| {})
    }

    fn project_row(
        source: &str,
        code: bool,
        context: &BlockContext,
        active: bool,
        on_text: impl FnMut(&Range<usize>),
    ) -> Self {
        let prefix = BlockPrefix::parse(source).in_quote(source, context.quote_depth);
        let mut result = Self::with_quote(source, &prefix, context);
        result.indent = prefix.indent;
        result.prefix_end = prefix.content_start;
        result.heading = context.heading;
        if context.heading_underline {
            if active {
                result.append(source, 0..source.len(), source, Style::Comment);
            }
            result.heading = 0;
            return result;
        }
        if let Some(fence) = FenceMarker::parse(source)
            && (!context.in_fence || context.fence.is_some())
        {
            result.fence = true;
            result.rich.code = true;
            if context.in_fence {
                result.indent = context.fence_indent;
            }
            result.prefix_end = fence.end;
            if context.fence == Some(crate::FenceRole::Close) {
                return result;
            }
            result.prefix_end = fence.info.start;
            if fence.info.is_empty() {
                result.placeholder = Some("Text");
            } else {
                result.append(
                    &source[fence.info.clone()],
                    fence.info,
                    source,
                    Style::Comment,
                );
            }
            return result;
        }
        if code {
            result.quote_depth = context.quote_depth;
            result.quote = result.quote_depth > 0;
            if !result.quote {
                result.outer_quote_indent = 0;
            }
            let start = prefix.code_body_start(source, context);
            // Only hidden container whitespace contributes layout indentation.
            // The retained code whitespace is already measured by text shaping.
            result.indent = if context.indented_code {
                result.outer_quote_indent
            } else if context.in_fence {
                context.fence_indent
            } else {
                BlockPrefix::parse(&source[..start]).indent
            };
            result.rich.code = true;
            result.prefix_end = start;
            result.append(&source[start..], start..source.len(), source, Style::Text);
            return result;
        }
        // Consume complete inline list prefixes, but leave an unfinished
        // marker (e.g. "- *") visible until its separator is typed.
        let mut prefix = prefix;
        result.apply_list_markers(source, &mut prefix, context.list_depth);
        if let Some(heading) = &prefix.heading {
            // Keep an unfinished ATX marker visible while typing. Markdown
            // accepts bare hashes as an empty heading, but hiding them before
            // the separating whitespace gives the user no input feedback.
            if source[heading.clone()].bytes().all(|b| b == b'#') {
                result.prefix_end = heading.start;
                result.append(
                    &source[heading.clone()],
                    heading.clone(),
                    source,
                    Style::Text,
                );
                return result;
            }
            result.heading = source[heading.clone()]
                .bytes()
                .take_while(|b| *b == b'#')
                .count() as u8;
        }
        let mut start = prefix.content_start;
        result.append_list_body_spaces(source, &prefix);
        if let Some(name) = &context.footnote_definition
            && let Some(end) = source[start..].find("]:")
        {
            let end = start + end + 2;
            result.append_footnote(name, start..end, source, &context.definitions, true);
            start = end + source[end..].len() - source[end..].trim_start_matches([' ', '\t']).len();
            result.append(&source[end..start], end..start, source, Style::Text);
        }
        // Keep the ATX marker as parser context: parsing only the heading body
        // would reinterpret text such as "1. title" as a new block-level list.
        let mut parse_start = prefix.heading.as_ref().map_or(start, |range| range.start);
        if let Some((range, kind)) = &prefix.alert {
            if active {
                result.append(
                    &source[start..],
                    start..source.len(),
                    source,
                    Style::Heading,
                );
                return result;
            }
            result.alert_title = true;
            let title = source[range.end..].trim_start_matches([' ', '\t']);
            if title.is_empty() {
                result.append(kind.label(), range.clone(), source, Style::Text);
                return result;
            }
            start = source.len() - title.len();
            result.prefix_end = start;
            // The closing bracket keeps titles such as "# topic" or "---"
            // inline. Only text from `start` onward is displayed.
            parse_start = range.end - 1;
        }
        let parse_source = context.definitions.inline_source(&source[parse_start..]);
        if !result.append_inline(
            source,
            &parse_source,
            parse_start as isize,
            &context.definitions,
            Some(start),
            on_text,
        ) {
            return result;
        }
        // Definitions remain editable rather than becoming blank rows.
        if result.rich.text.is_empty() && source.trim_start().starts_with('[') {
            result.append(source, 0..source.len(), source, Style::Comment);
        }
        // Paragraph trailing whitespace is also a real insertion position.
        // Omitting it moves the next keystroke before the newly typed space.
        let trailing = source.trim_end_matches([' ', '\t']).len();
        if active && result.heading > 0 {
            // Closing ATX hashes are syntax to the parser, but must remain
            // visible on the editing line (including the empty "# #" case).
            let hashes = source[..trailing].trim_end_matches('#').len();
            if hashes < trailing
                && hashes >= start
                && source[..hashes].ends_with([' ', '\t'])
                && result.glyphs.last().is_none_or(|g| g.source.end <= hashes)
            {
                let from = result.glyphs.last().map_or(start, |g| g.source.end);
                // Preserve only whitespace before the closing marker, not any
                // hidden inline delimiters belonging to the preceding text.
                let from = source[from..hashes].trim_end_matches([' ', '\t']).len() + from;
                result.append(
                    &source[from..trailing],
                    from..trailing,
                    source,
                    Style::Heading,
                );
            }
        }
        if trailing < source.len()
            && trailing >= prefix.content_start
            && result
                .glyphs
                .last()
                .is_none_or(|g| g.source.end <= trailing)
        {
            result.append(
                &source[trailing..],
                trailing..source.len(),
                source,
                Style::Text,
            );
        }
        result
    }

    /// Reveal the outer inline construct touching the caret, keeping all other
    /// text rendered and preserving source coordinates for editing.
    pub fn reveal_inline(self, source: &str, cursor: usize) -> Self {
        // A typeset formula is a selectable object. Moving the caret onto
        // it must not expose either its delimiters or an enclosing format.
        if self.inline_math.iter().any(|r| r.contains(&cursor)) {
            return self;
        }
        // A cell image is its own focus target even inside a link. Keep its
        // source mapping for editing failed images; a ready raster occupies
        // this entire span until its explicit edit session starts.
        if let Some(range) = self
            .cell_images
            .iter()
            .find_map(|(range, _)| range.contains(&cursor).then(|| range.clone()))
        {
            return self.reveal_source_range(source, range);
        }
        let Some(range) = self
            .formats
            .iter()
            .filter(|range| range.start <= cursor && cursor <= range.end)
            // A shared edge belongs to the run on the left, just like
            // display_to_source. Closing it here would send a right arrow
            // back inside its hidden delimiters. Still prefer outer spans.
            .max_by_key(|range| (range.start < cursor, range.len()))
            .cloned()
        else {
            return self;
        };
        self.reveal_source_range(source, range)
    }

    /// Render this exact source span literally, retaining the source mapping
    /// and inline media on either side. The editor owns the active edit range
    /// so temporarily incomplete syntax remains editable as text.
    pub fn reveal_source_range(mut self, source: &str, range: Range<usize>) -> Self {
        if self.has_cell_breaks && is_html_break(&source[range.clone()]) {
            return self;
        }
        let old = self.clone();
        let start = old.source_to_display(range.start);
        let end = old.source_to_display(range.end);
        self.rich.text.clear();
        self.rich.spans.clear();
        self.glyphs.clear();
        for glyph in old.glyphs.iter().filter(|glyph| glyph.display.end <= start) {
            let style = old
                .rich
                .spans
                .iter()
                .rev()
                .find(|span| {
                    span.bytes.start <= glyph.display.start && span.bytes.end >= glyph.display.end
                })
                .map_or(Style::Text, |span| span.style);
            self.append(
                &old.rich.text[glyph.display.clone()],
                glyph.source.clone(),
                source,
                style,
            );
        }
        let style = old
            .rich
            .spans
            .iter()
            .find(|span| {
                span.style != Style::Code && span.bytes.start <= start && span.bytes.end > start
            })
            .map_or(Style::Text, |span| span.style);
        // Use parser ranges so literal `<br/>` inside code stays literal.
        // Enclosing links and emphasis may include both code and cell breaks.
        let mut from = range.start;
        for code in &old.formats {
            if code.start < from || code.end > range.end {
                continue;
            }
            let raw = &source[code.clone()];
            if self.has_cell_breaks && is_html_break(raw) {
                self.append(&source[from..code.start], from..code.start, source, style);
                self.append("\n", code.clone(), source, style);
                from = code.end;
                continue;
            }
            let ticks = raw.bytes().take_while(|&b| b == b'`').count();
            if ticks == 0 || raw.len() <= 2 * ticks || !raw.ends_with(&raw[..ticks]) {
                continue;
            }
            let body = code.start + ticks..code.end - ticks;
            for (bytes, style) in [
                (from..code.start, style),
                (code.start..body.start, Style::CodeDelimiter),
                (body.clone(), Style::Code),
                (body.end..code.end, Style::CodeDelimiter),
            ] {
                self.append(&source[bytes.clone()], bytes, source, style);
            }
            // Splitting the revealed run must not drop its enclosing weight,
            // emphasis or link on the code itself.
            if style != Style::Text {
                let base = self.rich.text.len() - ticks - body.len();
                self.add_style_span(Span {
                    bytes: base..base + body.len(),
                    style,
                });
            }
            from = code.end;
        }
        self.append(&source[from..range.end], from..range.end, source, style);
        // Keep nested styles on their original text as well. Exposing syntax
        // changes visibility and coordinates, not the construct's appearance.
        for span in old.rich.spans.iter().filter(|span| {
            span.style != style
                && span.style != Style::Code
                && span.bytes.start < end
                && span.bytes.end > start
        }) {
            let mut glyphs = old.glyphs.iter().filter(|glyph| {
                glyph.display.start >= span.bytes.start
                    && glyph.display.end <= span.bytes.end
                    && glyph.source.start >= range.start
                    && glyph.source.end <= range.end
            });
            if let Some(first) = glyphs.next() {
                let last = glyphs.next_back().unwrap_or(first);
                self.rich.spans.push(Span {
                    bytes: self.source_to_display(first.source.start)
                        ..self.source_to_display(last.source.end),
                    style: span.style,
                });
            }
        }
        let shift = self.rich.text.len() as isize - end as isize;
        for glyph in old.glyphs.iter().filter(|glyph| glyph.display.start >= end) {
            let style = old
                .rich
                .spans
                .iter()
                .rev()
                .find(|span| {
                    span.bytes.start <= glyph.display.start && span.bytes.end >= glyph.display.end
                })
                .map_or(Style::Text, |span| span.style);
            self.append(
                &old.rich.text[glyph.display.clone()],
                glyph.source.clone(),
                source,
                style,
            );
        }
        self.formats
            .retain(|format| format.end <= range.start || format.start >= range.end);
        // Attribute spans may overlap (bold + italic + link). Copy all of them
        // on untouched text, not just whichever span happened to be last.
        for span in &old.rich.spans {
            if span.bytes.start < start {
                self.add_style_span(Span {
                    bytes: span.bytes.start..span.bytes.end.min(start),
                    style: span.style,
                });
            }
            if span.bytes.end > end {
                self.add_style_span(Span {
                    bytes: span.bytes.start.max(end).saturating_add_signed(shift)
                        ..span.bytes.end.saturating_add_signed(shift),
                    style: span.style,
                });
            }
        }
        for link in &mut self.links {
            if link.display.start >= end {
                link.display.start = link.display.start.saturating_add_signed(shift);
                link.display.end = link.display.end.saturating_add_signed(shift);
            } else if link.display.end > start {
                link.display = start..end.saturating_add_signed(shift);
            }
        }
        self
    }

    fn track_link(&mut self, event: &Event<'_>) {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => self.links.push(Link {
                display: self.rich.text.len()..self.rich.text.len(),
                destination: dest_url.to_string(),
                source_row: None,
            }),
            Event::End(TagEnd::Link) => {
                if let Some(link) = self.links.last_mut() {
                    link.display.end = self.rich.text.len();
                }
            }
            _ => {}
        }
    }

    /// Shared event handling. Only parser/source offsets and code-span escaping
    /// differ between prose and table cells.
    fn append_inline(
        &mut self,
        source: &str,
        parsed: &str,
        offset: isize,
        definitions: &crate::Definitions,
        body_start: Option<usize>,
        mut on_text: impl FnMut(&Range<usize>),
    ) -> bool {
        let mut styles = vec![if self.heading > 0 {
            Style::Heading
        } else {
            Style::Text
        }];
        let mut overlays = Vec::new();
        let mut html = Vec::new();
        let callback = |link: pulldown_cmark::BrokenLink<'_>| definitions.link(&link.reference);
        let mut options =
            crate::INLINE_STYLE_OPTIONS | Options::ENABLE_FOOTNOTES | Options::ENABLE_MATH;
        if body_start.is_some() {
            options |= Options::ENABLE_TASKLISTS;
        }
        let events: Vec<_> = Parser::new_with_broken_link_callback(parsed, options, Some(callback))
            .into_offset_iter()
            .collect();
        let openings = paired_html_openings(&events);
        let mut marks = Vec::new();
        let mut literal_block_end = 0;
        let body = body_start.unwrap_or(0) as isize;
        for (event, range) in highlight::events(parsed, events) {
            let from = range.start as isize + offset;
            let to = range.end as isize + offset;
            if to <= body || from >= source.len() as isize {
                continue;
            }
            let original_start = range.start;
            let range = from.max(body) as usize..(to as usize).min(source.len());
            if matches!(event, Inline::MarkStart) {
                self.formats.push(range.clone());
            }
            let Some(event) = event.into_markdown(&mut self.rich, &mut marks) else {
                continue;
            };
            self.track_link(&event);
            self.track_emphasis(&event, &mut overlays);
            match event {
                Event::Start(Tag::BlockQuote(_) | Tag::List(_))
                    if let Some(body_start) = body_start =>
                {
                    self.append(
                        &source[body_start..],
                        body_start..source.len(),
                        source,
                        Style::Text,
                    );
                    return false;
                }
                Event::Start(tag) => {
                    if body_start.is_none()
                        && let Tag::Image { dest_url, .. } = &tag
                        && !dest_url.is_empty()
                        && range.start >= literal_block_end
                    {
                        self.cell_images.push((range.clone(), dest_url.to_string()));
                        self.formats.push(range.clone());
                    }
                    if matches!(tag, Tag::Image { .. } | Tag::CodeBlock(_)) {
                        literal_block_end = literal_block_end.max(range.end);
                    }
                    let style = match tag {
                        Tag::Strong => Style::Bold,
                        Tag::Emphasis => Style::Italic,
                        Tag::Link { .. } => Style::Link,
                        _ => *styles.last().unwrap(),
                    };
                    if matches!(
                        tag,
                        Tag::Strong | Tag::Emphasis | Tag::Link { .. } | Tag::Strikethrough
                    ) {
                        self.formats.push(range);
                    }
                    styles.push(style);
                }
                Event::End(end) if styles.len() > 1 => {
                    // Even ![](url) needs a glyph to carry its width, click
                    // target and source mapping when the image is ready.
                    if end == TagEnd::Image
                        && self.cell_images.last().is_some_and(|(r, _)| *r == range)
                        && self
                            .glyphs
                            .last()
                            .is_none_or(|g| g.source.end <= range.start)
                    {
                        self.append("\u{fffc}", range, source, Style::Text);
                    }
                    styles.pop();
                }
                Event::Text(text) => {
                    let text = &text[(body - from).max(0) as usize..];
                    if range.start >= literal_block_end && *text == source[range.clone()] {
                        on_text(&range);
                    }
                    self.append_text(
                        text,
                        range,
                        source,
                        *styles.last().unwrap(),
                        !styles.contains(&Style::Link),
                    );
                }
                Event::InlineMath(_) | Event::DisplayMath(_) => {
                    let raw = &source[range.clone()];
                    if matches!(event, Event::InlineMath(_))
                        && range.start >= literal_block_end
                        && raw.starts_with('$')
                        && raw.ends_with('$')
                        && raw.len() > 2
                    {
                        self.inline_math.push(range.clone());
                    }
                    self.append(raw, range, source, *styles.last().unwrap());
                }
                Event::Code(text) => {
                    self.formats.push(range.clone());
                    if body_start.is_none() {
                        self.append_table_code(&text, range, source);
                    } else {
                        self.append(&text, range, source, Style::Code);
                    }
                }
                Event::InlineHtml(text) | Event::Html(text) => self.append_html(
                    &text,
                    range,
                    source,
                    *styles.last().unwrap(),
                    &mut html,
                    openings.contains(&original_start),
                ),
                Event::FootnoteReference(name) => {
                    self.append_footnote(&name, range, source, definitions, false)
                }
                Event::TaskListMarker(checked) if body_start.is_some() => {
                    self.task = Some((range, checked));
                    self.bullet = Some(Self::TASK_CELL.into());
                }
                Event::Rule if body_start.is_some() => {
                    // One invisible layout cell, painted at the full text width.
                    // Its two insertion boundaries enclose the entire spelling.
                    self.rule = true;
                    self.append(" ", range.start..source.len(), source, Style::Text);
                    return false;
                }
                _ => {}
            }
        }
        true
    }

    fn add_style_span(&mut self, span: Span) {
        if !span.bytes.is_empty()
            && !self.rich.spans.iter().any(|existing| {
                existing.style == span.style
                    && existing.bytes.start <= span.bytes.start
                    && existing.bytes.end >= span.bytes.end
            })
        {
            self.rich.spans.push(span);
        }
    }

    fn track_emphasis(&mut self, event: &Event<'_>, stack: &mut Vec<(TagEnd, Style, usize)>) {
        let entry = match event {
            Event::Start(Tag::Strong) => Some((TagEnd::Strong, Style::Bold)),
            Event::Start(Tag::Emphasis) => Some((TagEnd::Emphasis, Style::Italic)),
            Event::Start(Tag::Link { .. }) => Some((TagEnd::Link, Style::Link)),
            Event::Start(Tag::Strikethrough) => Some((TagEnd::Strikethrough, Style::Strikethrough)),
            _ => None,
        };
        if let Some((end, style)) = entry {
            stack.push((end, style, self.rich.text.len()));
        } else if let Event::End(end) = event
            && stack.last().is_some_and(|(expected, _, _)| expected == end)
        {
            let (_, style, start) = stack.pop().unwrap();
            self.add_style_span(Span {
                bytes: start..self.rich.text.len(),
                style,
            });
        }
    }

    fn append_html(
        &mut self,
        text: &str,
        range: Range<usize>,
        source: &str,
        style: Style,
        stack: &mut Vec<(String, usize, usize)>,
        paired: bool,
    ) {
        if is_html_break(text) {
            self.formats.push(range.clone());
            self.append("\n", range, source, style);
            return;
        }
        let tag = text.to_ascii_lowercase();
        let name = tag
            .trim_start_matches("</")
            .trim_start_matches('<')
            .trim_end_matches('>');
        let html_style = match name {
            "b" | "strong" => Some(Style::Bold),
            "i" | "em" => Some(Style::Italic),
            "u" => Some(Style::Underline),
            "s" | "del" => Some(Style::Strikethrough),
            _ => None,
        };
        if let Some(style) = html_style {
            if tag.starts_with("</") && stack.last().is_some_and(|(open, _, _)| open == name) {
                let (_, display, start) = stack.pop().unwrap();
                self.rich.spans.push(Span {
                    bytes: display..self.rich.text.len(),
                    style,
                });
                self.formats.push(start..range.end);
                return;
            } else if !tag.starts_with("</") && paired {
                stack.push((name.into(), self.rich.text.len(), range.start));
                return;
            }
        }
        // No HTML execution, resource loading or hidden unsupported elements.
        self.append(text, range, source, style);
    }

    fn append_footnote(
        &mut self,
        name: &str,
        range: Range<usize>,
        source: &str,
        definitions: &crate::Definitions,
        definition: bool,
    ) {
        let Some(note) = definitions.footnotes.get(name) else {
            self.append(&source[range.clone()], range, source, Style::Text);
            return;
        };
        let label: String = note
            .number
            .to_string()
            .chars()
            .map(|c| {
                ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'][c.to_digit(10).unwrap() as usize]
            })
            .collect();
        let start = self.rich.text.len();
        self.formats.push(range.clone());
        self.append(&label, range, source, Style::Link);
        self.links.push(Link {
            display: start..self.rich.text.len(),
            destination: String::new(),
            source_row: if definition {
                note.reference_row
            } else {
                note.definition_row
            },
        });
    }

    fn append_text(
        &mut self,
        text: &str,
        range: Range<usize>,
        source: &str,
        style: Style,
        autolink: bool,
    ) {
        if !autolink || source[range.clone()] != *text {
            self.append(text, range, source, style);
            return;
        }
        let mut from = 0;
        for Range { start, end } in bare_urls(text) {
            self.append(
                &text[from..start],
                range.start + from..range.start + start,
                source,
                style,
            );
            let display = self.rich.text.len();
            self.append(
                &text[start..end],
                range.start + start..range.start + end,
                source,
                Style::Link,
            );
            self.links.push(Link {
                display: display..self.rich.text.len(),
                destination: text[start..end].into(),
                source_row: None,
            });
            from = end;
        }
        self.append(&text[from..], range.start + from..range.end, source, style);
    }

    fn append(&mut self, text: &str, range: Range<usize>, source: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        let display_start = self.rich.text.len();
        self.rich.text.push_str(text);
        if let Some(previous) = self.rich.spans.last_mut()
            && previous.style == style
            && previous.bytes.end == display_start
        {
            previous.bytes.end = self.rich.text.len();
        } else {
            self.rich.spans.push(Span {
                bytes: display_start..self.rich.text.len(),
                style,
            });
        }
        let raw = &source[range.clone()];
        // Pulldown gives source offsets even for decoded entities and escapes.
        // Plain text and inline code commonly admit an exact substring mapping.
        let exact = if raw == text {
            Some(range.start)
        } else if style == Style::Code {
            raw.find(text).map(|relative| range.start + relative)
        } else {
            None
        };
        for (offset, ch) in text.char_indices() {
            self.glyphs.push(Glyph {
                display: display_start + offset..display_start + offset + ch.len_utf8(),
                source: exact
                    .map(|start| start + offset..start + offset + ch.len_utf8())
                    .unwrap_or(range.clone()),
            });
        }
    }

    /// Source covered by the actual glyphs, excluding any hidden markup just
    /// outside the displayed range. Insertion-point affinity is not suitable
    /// for selecting or deleting text at an inline formatting boundary.
    pub fn source_range_for_display(&self, display: Range<usize>) -> Option<Range<usize>> {
        if display.is_empty() {
            return None;
        }
        let start = self
            .glyphs
            .partition_point(|g| g.display.end <= display.start);
        let mut glyphs = self.glyphs[start..]
            .iter()
            .take_while(|g| g.display.start < display.end);
        let first = glyphs.next()?.source.clone();
        Some(glyphs.fold(first, |r, g| {
            r.start.min(g.source.start)..r.end.max(g.source.end)
        }))
    }

    /// Delete one displayed grapheme, returning bytes within this source
    /// projection. None leaves the host at a cell, block or window edge.
    pub fn grapheme_deletion(&self, at: usize, backward: bool) -> Option<Range<usize>> {
        let current = self.source_to_display(at);
        let text = text::Rope::from_str(&self.rich.text);
        let next = text::grapheme_boundary(&text, text.byte_to_char(current), !backward);
        let next = text.char_to_byte(next);
        self.source_range_for_display(current.min(next)..current.max(next))
    }

    /// Left affinity at a formatting boundary preserves the current style
    /// while typing at the end of a bold/link/code run.
    pub fn display_to_source(&self, byte: usize) -> usize {
        if byte == 0 {
            return self
                .glyphs
                .first()
                .map(|g| g.source.start)
                .unwrap_or(self.prefix_end);
        }
        self.glyphs
            .iter()
            .rev()
            .find(|g| g.display.end <= byte)
            .map(|g| g.source.end)
            .unwrap_or_else(|| {
                self.glyphs
                    .first()
                    .map(|g| g.source.start)
                    .unwrap_or(self.prefix_end)
            })
    }

    fn glyph_at_or_after(&self, byte: usize) -> Option<&Glyph> {
        self.glyphs.iter().find(|g| g.source.end > byte)
    }

    pub fn source_to_display(&self, byte: usize) -> usize {
        self.glyph_at_or_after(byte)
            .map(|g| g.display.start)
            .unwrap_or(self.rich.text.len())
    }

    /// A chained bullet and its separator can map to the same source range.
    /// Ending on the dash (Vim) or just after the separator (Shift+Right)
    /// highlights the same cell. A selection into the body keeps the gap.
    pub fn selection_display_end(&self, byte: usize) -> usize {
        let glyph = self.glyph_at_or_after(byte);
        let end = glyph.map_or(self.rich.text.len(), |g| g.display.start);
        if let Some(span) = self.rich.spans.first()
            && span.style == Style::ListMarker
            && end <= span.bytes.end
        {
            if let Some(g) = glyph
                && end < span.bytes.end
                && g.source.start < byte
            {
                return g.display.end;
            }
            if self.rich.text[..end].ends_with(' ') {
                return end - 1;
            }
        }
        end
    }

    /// Normalize a known source offset, not an ambiguous pointer hit. Hidden
    /// delimiters can separate two valid source stops at the same display x.
    /// Preserve the leading edge of the next glyph instead of jumping back
    /// into the previous run when its syntax closes during navigation.
    pub fn caret_source(&self, byte: usize) -> usize {
        match self.glyph_at_or_after(byte) {
            Some(glyph) if glyph.source.start == byte => byte,
            Some(glyph) => self.display_to_source(glyph.display.start),
            None => self.display_to_source(self.rich.text.len()),
        }
    }

    /// Validate the selection as its row or cell is projected. Ordinary paints
    /// don't need to retain a second index of text nodes alongside the glyphs.
    pub fn project_text_selection(
        source: &str,
        block: &BlockContext,
        bytes: Range<usize>,
    ) -> Option<(Self, Range<usize>)> {
        let text = source.get(bytes.clone())?;
        if text.is_empty() || text.trim() != text {
            return None;
        }
        let mut literal = false;
        let check = |r: &Range<usize>| literal |= r.start <= bytes.start && bytes.end <= r.end;
        let p = if block.table.is_some() {
            Self::project_cell(source, &block.definitions, check)
        } else {
            Self::project_row(source, false, block, false, check)
        };
        let display = p.source_to_display(bytes.start)..p.source_to_display(bytes.end);
        (literal
            && p.rich.text.get(display.clone()) == Some(text)
            && !p
                .links
                .iter()
                .any(|l| l.display.start < display.end && l.display.end > display.start))
        .then_some((p, display))
    }

    /// Clear inline text styling only in the requested source range. Formatting
    /// on either side is closed/reopened rather than silently clearing the
    /// entire surrounding run. Links, images, escapes and literal punctuation
    /// remain source text, not a lossy rendered-text serialization.
    pub fn clear_formats(source: &str, range: Range<usize>) -> String {
        let wrapped = format!("x {source}");
        let mut remove = vec![false; source.len()];
        let mut insert: std::collections::BTreeMap<usize, Vec<(usize, String)>> =
            std::collections::BTreeMap::new();
        let events = Parser::new_ext(&wrapped, crate::INLINE_STYLE_OPTIONS)
            .into_offset_iter()
            .collect();
        for (event, full) in highlight::events(&wrapped, events) {
            if full.start < 2 {
                continue;
            }
            let full = full.start - 2..full.end - 2;
            let raw = &source[full.clone()];
            let code = matches!(event, Inline::Markdown(Event::Code(_)));
            let count = match event {
                Inline::MarkStart | Inline::Markdown(Event::Start(Tag::Strong)) => 2,
                Inline::Markdown(Event::Start(Tag::Emphasis)) => 1,
                Inline::Markdown(Event::Start(Tag::Strikethrough)) => {
                    if raw.starts_with("~~") {
                        2
                    } else {
                        1
                    }
                }
                Inline::Markdown(Event::Code(_)) => raw.bytes().take_while(|b| *b == b'`').count(),
                _ => continue,
            };
            if count == 0 || full.len() < count * 2 {
                continue;
            }
            let content = full.start + count..full.end - count;
            let from = range.start.max(content.start);
            let to = range.end.min(content.end);
            if from >= to {
                continue;
            }
            // Code contents become Markdown text after removing backticks.
            // Escape syntax rather than accidentally introducing new styles.
            if code {
                for (offset, ch) in source[from..to].char_indices() {
                    if ch.is_ascii_punctuation() {
                        insert
                            .entry(from + offset)
                            .or_default()
                            .push((usize::MAX, "\\".to_owned()));
                    }
                }
            }
            let opening = &source[full.start..content.start];
            let closing = &source[content.end..full.end];
            if from == content.start {
                remove[full.start..content.start].fill(true);
            } else {
                insert
                    .entry(from)
                    .or_default()
                    .push((full.len(), closing.to_owned()));
            }
            if to == content.end {
                remove[content.end..full.end].fill(true);
            } else {
                insert
                    .entry(to)
                    .or_default()
                    .push((usize::MAX - full.len(), opening.to_owned()));
            }
        }
        let mut output = String::new();
        for (byte, ch) in source
            .char_indices()
            .chain(std::iter::once((source.len(), '\0')))
        {
            if let Some(markers) = insert.get_mut(&byte) {
                markers.sort_by_key(|(order, _)| *order);
                for (_, marker) in markers {
                    output.push_str(marker);
                }
            }
            if byte < source.len() && !remove[byte] {
                output.push(ch);
            }
        }
        output
    }

    /// Repair delimiters when an edit removes all or part of a formatted run.
    pub fn edit(&self, source: &str, range: Range<usize>, text: &str) -> (Range<usize>, String) {
        self.edit_inline(source, range, text, false)
    }

    /// An edit that enters Insert can retain a fully enclosed style for
    /// the text that will be typed next; deletion removes empty delimiters.
    pub fn edit_inline(
        &self,
        source: &str,
        mut range: Range<usize>,
        text: &str,
        keep_empty_format: bool,
    ) -> (Range<usize>, String) {
        let formats: Vec<_> = self
            .formats
            .iter()
            .filter_map(|full| {
                let mut glyphs = self
                    .glyphs
                    .iter()
                    .filter(|g| g.source.start >= full.start && g.source.end <= full.end);
                let first = glyphs.next()?;
                let end = glyphs
                    .next_back()
                    .map(|g| g.source.end)
                    .unwrap_or(first.source.end);
                Some((full.clone(), first.source.start..end))
            })
            .collect();
        for _ in 0..formats.len() {
            for (full, content) in &formats {
                if range.start <= content.start
                    && range.end >= content.end
                    && ((text.is_empty() && !keep_empty_format)
                        || range.start <= full.start
                        || range.end >= full.end)
                {
                    range.start = range.start.min(full.start);
                    range.end = range.end.max(full.end);
                }
            }
        }
        let mut close = Vec::new();
        let mut open = Vec::new();
        for (full, content) in &formats {
            if range.start > content.start && range.start <= content.end && range.end >= full.end {
                close.push((full.len(), &source[content.end..full.end]));
            }
            if range.start <= full.start && range.end >= content.start && range.end < content.end {
                open.push((full.len(), &source[full.start..content.start]));
            }
        }
        close.sort_by_key(|(len, _)| *len);
        open.sort_by_key(|(len, _)| std::cmp::Reverse(*len));
        let mut replacement = text.to_owned();
        for (_, delimiter) in close.into_iter().chain(open) {
            replacement.push_str(delimiter);
        }
        (range, replacement)
    }

    /// Translate visual deletion to the glyph's source, not to the neighboring
    /// caret boundary: the latter could accidentally delete hidden delimiters.
    pub fn deletion(&self, source_byte: usize, backward: bool) -> Option<Range<usize>> {
        let displayed = self.source_to_display(source_byte);
        if backward {
            self.glyphs
                .iter()
                .rev()
                .find(|g| g.display.end <= displayed)
                .map(|g| g.source.clone())
        } else {
            self.glyphs
                .iter()
                .find(|g| g.display.start >= displayed)
                .map(|g| g.source.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_tabs_expand_to_stops_without_changing_source_boundaries() {
        let source = "\tα\tz";
        let mut projection = Projection::plain(source, true);
        projection.expand_tabs(4);
        assert_eq!(projection.rich.text, "    α   z");
        assert_eq!(projection.source_to_display(1), 4);
        assert_eq!(projection.source_to_display(3), 6);
        assert_eq!(projection.source_to_display(4), 9);
        assert_eq!(projection.display_to_source(2), 0);
        assert_eq!(projection.display_to_source(4), 1);
        assert_eq!(projection.display_to_source(8), 3);
        assert_eq!(projection.display_to_source(9), 4);
        for (byte, _) in source
            .char_indices()
            .chain(std::iter::once((source.len(), '\0')))
        {
            assert_eq!(
                projection.display_to_source(projection.source_to_display(byte)),
                byte
            );
        }
        assert_eq!(projection.rich.spans[0].bytes, 0..10);
    }

    #[test]
    fn unfinished_list_body_markers_remain_visible() {
        for container in ["- ", "* ", "1. ", "> - ", "  - ", "- [ ] "] {
            for body in ["*", "-", "+", "1.", "2)"] {
                let source = format!("{container}{body}");
                let projection = Projection::markdown(&source, false);
                assert!(projection.bullet.is_some(), "{source:?}");
                assert_eq!(projection.rich.text, body, "{source:?}");
                assert_eq!(
                    projection.display_to_source(0),
                    container.len(),
                    "{source:?}"
                );
            }
        }
        let projection = Projection::markdown("- *emphasis*", false);
        assert_eq!(projection.rich.text, "emphasis");
        assert_eq!(
            Projection::markdown("- [ ] * text", false).rich.text,
            "* text"
        );
    }

    #[test]
    fn inline_math_keeps_source_offsets_in_prose_and_cells() {
        let src = r"**质能** $E=mc^2$ / $\frac{a}{b}$ / `$code$` / \$5 / $$block$$";
        for p in [Projection::markdown(src, false), Projection::inline(src)] {
            assert_eq!(
                p.inline_math
                    .iter()
                    .map(|r| &src[r.clone()])
                    .collect::<Vec<_>>(),
                ["$E=mc^2$", r"$\frac{a}{b}$"]
            );
            let ranges = p.inline_math.clone();
            let second = ranges[1].clone();
            let revealed = p.reveal_inline(src, src.find("mc").unwrap());
            assert_eq!(revealed.inline_math, ranges);
            let display = revealed.source_to_display(second.start);
            assert_eq!(
                &revealed.rich.text[display..display + second.len()],
                &src[second]
            );
        }
    }

    #[test]
    fn quotes_require_a_literal_space_after_the_marker_run() {
        for (source, depth, text) in [
            (">", 0, ">"),
            (">text", 0, ">text"),
            (">\ttext", 0, ">\ttext"),
            ("> ", 1, ""),
            ("> text", 1, "text"),
            ("> >", 1, ">"),
            ("> >text", 1, ">text"),
            ("> > text", 2, "text"),
            (">> text", 2, "text"),
            (">>>> 第四层", 4, "第四层"),
            ("> >> text", 3, "text"),
            (">>text", 0, ">>text"),
        ] {
            let projection = Projection::markdown(source, false);
            assert_eq!(projection.quote_depth, depth, "{source:?}");
            assert_eq!(projection.rich.text, text, "{source:?}");
            assert_eq!(projection.quote, depth > 0, "{source:?}");
        }
    }

    #[test]
    fn clear_inline_styles_preserves_literal_source_and_unselected_styles() {
        for (source, expected) in [
            ("**中文** *italic* ~~gone~~ `code`", "中文 italic gone code"),
            ("***nested***", "nested"),
            ("~~**nested**~~", "nested"),
            ("`**literal**`", r"\*\*literal\*\*"),
            (
                r"\*literal\* [link](https://example.com) a_b",
                r"\*literal\* [link](https://example.com) a_b",
            ),
            ("![image](a.png)", "![image](a.png)"),
        ] {
            assert_eq!(Projection::clear_formats(source, 0..source.len()), expected);
        }
        assert_eq!(
            Projection::clear_formats("**abcdef**", 4..6),
            "**ab**cd**ef**"
        );
        assert_eq!(
            Projection::clear_formats("**中文内容**", 2..8),
            "中文**内容**"
        );
        assert_eq!(Projection::clear_formats("**abcdef**", 4..4), "**abcdef**");
    }

    #[test]
    fn strikethrough_is_an_overlay_over_bold_in_prose_and_cells() {
        let source = "~~**中文**~~ plain";
        for projection in [
            Projection::inline(source),
            Projection::for_editor(source, false, &BlockContext::default(), false),
        ] {
            assert_eq!(projection.rich.text, "中文 plain");
            for style in [Style::Bold, Style::Strikethrough] {
                assert!(projection.rich.spans.iter().any(|span| {
                    span.style == style && &projection.rich.text[span.bytes.clone()] == "中文"
                }));
            }
        }
    }

    #[test]
    fn code_whitespace_is_not_also_layout_indentation() {
        for active in [false, true] {
            for whitespace in ["", " ", "    ", "        ", "\t", " \t "] {
                for container in ["", "> ", "  > ", "> > "] {
                    let source = format!("{container}{whitespace}let 中文 = 1;");
                    let p = Projection::for_editor(
                        &source,
                        true,
                        &BlockContext {
                            in_fence: true,
                            closed_fence: true,
                            fence_indent: if container == "  > " { 2 } else { 0 },
                            quote_depth: container.matches('>').count(),
                            ..Default::default()
                        },
                        active,
                    );
                    assert_eq!(p.rich.text, format!("{whitespace}let 中文 = 1;"));
                    assert_eq!(p.indent, if container == "  > " { 2 } else { 0 });
                    assert_eq!(p.quote_depth, container.matches('>').count());
                    assert!(p.rich.code);
                    for byte in 0..=p.rich.text.len() {
                        if p.rich.text.is_char_boundary(byte) {
                            assert_eq!(p.display_to_source(byte), container.len() + byte);
                            assert_eq!(p.source_to_display(container.len() + byte), byte);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn editing_a_cell_keeps_breaks_atomic_even_inside_revealed_markup() {
        for tag in ["<br/>", "<BR>", "<br />"] {
            let source = format!("甲{tag}乙");
            let start = "甲".len();
            let end = start + tag.len();
            for cursor in start..=end {
                let p = Projection::inline(&source).reveal_inline(&source, cursor);
                assert_eq!(p.rich.text, "甲\n乙");
                assert_eq!(p.display_to_source(start + 1), end);
                assert_eq!(p.grapheme_deletion(end, true), Some(start..end));
            }
        }
        let source = "**a<br/>`<br/>` _b_**";
        let p = Projection::inline(source).reveal_inline(source, 3);
        assert_eq!(p.rich.text, "**a\n`<br/>` _b_**");
        assert!(
            p.rich
                .spans
                .iter()
                .any(|span| span.style == Style::Italic && &p.rich.text[span.bytes.clone()] == "b")
        );
        let link = "[a<br/>b](url)";
        let p = Projection::inline(link).reveal_inline(link, 2);
        assert_eq!(&p.rich.text[p.links[0].display.clone()], "[a\nb](url)");
    }

    #[test]
    fn table_inline_projection_preserves_block_like_text_and_line_break_mapping() {
        let source = "# **中文**<br>next \\| cell ";
        let p = Projection::inline(source);
        assert_eq!(p.rich.text, "# 中文\nnext | cell ");
        assert_eq!(p.display_to_source(p.rich.text.len()), source.len());
        let newline = p.rich.text.find('\n').unwrap();
        assert_eq!(
            p.display_to_source(newline + 1),
            source.find("<br>").unwrap() + 4
        );
        let code = Projection::inline(r"`c\|d`");
        assert_eq!(code.rich.text, "c|d");
        assert_eq!(code.display_to_source(2), 4);
    }

    #[test]
    fn hides_syntax_and_maps_unicode_carets() {
        let source = "## **中文🦀** and `code`";
        let p = Projection::markdown(source, false);
        assert_eq!(p.rich.text, "中文🦀 and code");
        assert_eq!(p.heading, 2);
        assert_eq!(p.display_to_source(0), source.find('中').unwrap());
        for glyph in &p.glyphs {
            assert_eq!(p.source_to_display(glyph.source.start), glyph.display.start);
            assert!(source.is_char_boundary(glyph.source.start));
            assert!(source.is_char_boundary(glyph.source.end));
        }
    }

    #[test]
    fn bare_heading_markers_remain_visible_until_whitespace() {
        for level in 1..=6 {
            for container in ["", "> ", "- ", "> - "] {
                let hashes = "#".repeat(level);
                let source = format!("{container}{hashes}");
                for active in [false, true] {
                    let p =
                        Projection::for_editor(&source, false, &BlockContext::default(), active);
                    assert_eq!(p.rich.text, hashes, "{source}");
                    assert_eq!(p.heading, 0);
                    for byte in 0..=level {
                        assert_eq!(p.display_to_source(byte), container.len() + byte);
                        assert_eq!(p.source_to_display(container.len() + byte), byte);
                    }
                    for whitespace in [" ", "\t"] {
                        let completed = format!("{source}{whitespace}");
                        let p = Projection::for_editor(
                            &completed,
                            false,
                            &BlockContext::default(),
                            active,
                        );
                        assert_eq!(usize::from(p.heading), level);
                        assert_eq!(p.rich.text, "");
                        assert_eq!(p.display_to_source(0), completed.len());
                    }
                }
            }
        }
    }

    #[test]
    fn all_heading_levels_keep_the_same_projection_when_active() {
        for level in 1..=6 {
            for (body, visible) in [("", ""), ("中文", "中文"), ("**中文**", "中文")] {
                let source = format!("{} {body}", "#".repeat(level));
                let active = Projection::for_editor(&source, false, &BlockContext::default(), true);
                let inactive =
                    Projection::for_editor(&source, false, &BlockContext::default(), false);
                assert_eq!(active.rich.text, visible);
                assert_eq!(active.rich.text, inactive.rich.text);
                assert_eq!(usize::from(active.heading), level);
                assert!(active.display_to_source(0) > level);
                for byte in 0..=source.len() {
                    assert_eq!(
                        active.source_to_display(byte),
                        inactive.source_to_display(byte)
                    );
                }
                assert_eq!(Projection::plain(&source, false).rich.text, source);
            }
        }
    }

    #[test]
    fn rule_spelling_excludes_the_container_but_includes_trailing_spaces() {
        for (source, start) in [("---", 0), ("> ***  ", 2), ("1. ___", 3)] {
            let p = Projection::markdown(source, false);
            assert_eq!(p.rule_source(), Some(&(start..source.len())), "{source}");
            assert!(Projection::plain(source, false).rule_source().is_none());
        }
    }

    #[test]
    fn heading_content_is_not_reparsed_as_a_list_or_other_block() {
        for level in 1..=6 {
            for (body, text) in [
                ("1. header", "1. header"),
                ("12) header", "12) header"),
                ("- header", "- header"),
                ("* header", "* header"),
                ("> header", "> header"),
                ("---", "---"),
                ("# header", "# header"),
                ("1. **中文** and `code`", "1. 中文 and code"),
                ("1. header ##", "1. header"),
            ] {
                for (container, bullet, depth) in
                    [("", None, 0), ("> ", None, 1), ("2. ", Some("2."), 0)]
                {
                    let source = format!("{container}{} {body}", "#".repeat(level));
                    let p = Projection::markdown(&source, false);
                    assert_eq!(p.rich.text, text, "{source}");
                    assert_eq!(usize::from(p.heading), level, "{source}");
                    assert_eq!(p.bullet.as_deref(), bullet, "{source}");
                    assert_eq!(p.quote_depth, depth, "{source}");
                    assert!(!p.rule && p.task.is_none(), "{source}");
                    let content_start = container.len() + level + 1;
                    assert_eq!(p.display_to_source(0), content_start, "{source}");
                    for glyph in &p.glyphs {
                        assert_eq!(
                            p.source_to_display(glyph.source.start),
                            glyph.display.start,
                            "{source}"
                        );
                    }
                    assert_eq!(
                        p.deletion(content_start, false),
                        Some(content_start..content_start + 1)
                    );
                    let active =
                        Projection::for_editor(&source, false, &BlockContext::default(), true);
                    let expected = if body == "1. header ##" { body } else { text };
                    assert_eq!(active.rich.text, expected, "{source}");
                }
            }
        }
        let list = Projection::markdown("1. header", false);
        assert_eq!(list.rich.text, "header");
        assert_eq!(list.bullet.as_deref(), Some("1."));
        assert_eq!(list.heading, 0);
    }

    #[test]
    fn list_rendering_waits_for_a_separator() {
        for marker in ["*", "-", "+", "1.", "22)"] {
            for container in ["", "  ", "> ", "> > "] {
                for active in [false, true] {
                    let mut source = format!("{container}{marker}");
                    for separator in ["", " ", ""] {
                        source.truncate(container.len() + marker.len());
                        source.push_str(separator);
                        let p = Projection::for_editor(
                            &source,
                            false,
                            &BlockContext::default(),
                            active,
                        );
                        assert_eq!(p.bullet.is_some(), !separator.is_empty(), "{source:?}");
                        assert_eq!(p.rich.text, if separator.is_empty() { marker } else { "" });
                        assert_eq!(p.display_to_source(p.rich.text.len()), source.len());
                    }
                }
            }
        }
    }

    #[test]
    fn extra_list_body_spaces_are_visible_and_mapped() {
        for marker in ["-", "12.", "> -", "- [ ]", "- -"] {
            for body in ["item", "中文", ""] {
                let source = format!("{marker}    {body}");
                let p = Projection::markdown(&source, false);
                assert!(p.rich.text.contains("   "), "{source:?}: {:?}", p.rich.text);
                let start = marker.len() + 1;
                for offset in 0..=3 {
                    let display = p.source_to_display(start + offset);
                    assert_eq!(p.display_to_source(display), start + offset, "{source:?}");
                }
            }
        }
    }

    #[test]
    fn empty_prefix_carets_never_jump_before_markers() {
        for source in [
            "- ", "* ", "+ ", "1. ", "22) ", "> ", "> - ", ">   2. ", "> - [ ] ",
        ] {
            let p = Projection::markdown(source, false);
            assert!(p.rich.text.is_empty(), "{source:?}");
            assert_eq!(p.display_to_source(0), source.len(), "{source:?}");
            let mut edited = source.to_owned();
            edited.insert_str(p.display_to_source(0), "中文");
            assert_eq!(edited, format!("{source}中文"));
        }
        let nested = Projection::markdown(">   2. item", false);
        assert_eq!((nested.quote_depth, nested.indent), (1, 2));
        assert_eq!(nested.bullet.as_deref(), Some("2."));
        assert_eq!(nested.rich.text, "item");
    }

    #[test]
    fn typing_after_spaces_keeps_the_caret_after_the_spaces() {
        for prefix in ["", "- ", "> ", "> - ", ">   2. "] {
            let mut source = prefix.to_owned();
            let mut caret = source.len();
            for ch in "first word  last".chars() {
                let projection = Projection::markdown(&source, false);
                caret = projection.display_to_source(projection.source_to_display(caret));
                source.insert(caret, ch);
                caret += ch.len_utf8();
            }
            assert_eq!(source, format!("{prefix}first word  last"));
        }
    }

    #[test]
    fn fence_language_is_an_editable_source_range() {
        for active in [false, true] {
            let empty = Projection::for_editor("```", false, &BlockContext::default(), active);
            assert_eq!(empty.placeholder, Some("Text"));
            assert!(empty.rich.text.is_empty());
            assert!(empty.glyphs.is_empty());
            assert_eq!(empty.source_to_display(3), 0);
            assert_eq!(empty.display_to_source(0), 3);
            assert_eq!(empty.display_to_source(4), 3);
            let close = Projection::for_editor(
                "```",
                true,
                &BlockContext {
                    fence: Some(crate::FenceRole::Close),
                    in_fence: true,
                    closed_fence: true,
                    ..Default::default()
                },
                active,
            );
            assert!(close.rich.text.is_empty());
        }
        let p = Projection::markdown("```rust", false);
        assert_eq!(p.rich.text, "rust");
        assert_eq!(p.display_to_source(0), 3);
        let active = Projection::for_editor("```rust", false, &BlockContext::default(), true);
        assert_eq!(active.rich.text, "rust");
        assert_eq!(active.display_to_source(4), 7);
    }

    #[test]
    fn alert_titles_use_the_label_only_when_the_custom_title_is_empty() {
        for kind in [
            AlertKind::Note,
            AlertKind::Tip,
            AlertKind::Important,
            AlertKind::Warning,
            AlertKind::Caution,
        ] {
            let marker = format!("> [!{}]", kind.label());
            for suffix in ["", "  \t"] {
                let alert = Projection::markdown(&format!("{marker}{suffix}"), false);
                assert_eq!(alert.alert, Some(kind));
                assert!(alert.alert_title);
                assert_eq!(alert.rich.text, kind.label());
                assert_eq!(alert.source_range_for_display(0..1), Some(2..marker.len()));
            }
            let source = format!("{marker}  详情 **info**");
            let alert = Projection::markdown(&source, false);
            assert!(alert.alert_title);
            assert_eq!(alert.rich.text, "详情 info");
            assert_eq!(alert.display_to_source(0), marker.len() + 2);
            let info = source.find("info").unwrap();
            assert_eq!(alert.source_to_display(info), "详情 ".len());
            let active = Projection::for_editor(&source, false, &BlockContext::default(), true);
            assert!(!active.alert_title);
            assert_eq!(active.rich.text, &source[2..]);
        }
        for title in ["---", "# topic", "1. title"] {
            let alert = Projection::markdown(&format!("> [!warning] {title}"), false);
            assert_eq!(alert.rich.text, title);
            assert!(!alert.rule);
        }
    }

    #[test]
    fn deletion_does_not_eat_hidden_closing_delimiters() {
        let p = Projection::markdown("**bold** x", false);
        assert_eq!(p.rich.text, "bold x");
        assert_eq!(p.display_to_source(4), 6);
        assert_eq!(p.deletion(6, false), Some(8..9));
        assert_eq!(p.deletion(9, true), Some(8..9));
    }

    #[test]
    fn revealing_inline_source_preserves_styles_and_coalesces_untouched_runs() {
        let source = "**bold** *emphasis* `inline code` [link](https://zed.dev)";
        for (fragment, style) in [
            ("**bold**", Style::Bold),
            ("*emphasis*", Style::Italic),
            ("inline code", Style::Code),
            ("[link](https://zed.dev)", Style::Link),
        ] {
            let start = source.find(fragment).unwrap();
            let p = Projection::markdown(source, false).reveal_inline(source, start + 2);
            let display = p.rich.text.find(fragment).unwrap();
            assert!(p.rich.spans.iter().any(|span| {
                span.style == style
                    && span.bytes.start <= display
                    && span.bytes.end >= display + fragment.len()
            }));
            let code = p
                .rich
                .spans
                .iter()
                .filter(|span| span.style == Style::Code)
                .collect::<Vec<_>>();
            assert_eq!(code.len(), 1, "{fragment}");
        }
        let source = "**bold *italic* text**";
        let p = Projection::markdown(source, false).reveal_inline(source, 3);
        assert_eq!(p.rich.text, source);
        assert!(p.rich.spans.iter().any(
            |span| span.style == Style::Italic && &p.rich.text[span.bytes.clone()] == "italic"
        ));
    }

    #[test]
    fn revealed_code_only_dims_enclosing_delimiters() {
        for source in ["`git status`", "``a`b``", "```中``文```"] {
            let p = Projection::markdown(source, false).reveal_inline(source, 2);
            assert_eq!(p.rich.text, source);
            let ticks = source.len() - source.trim_start_matches('`').len();
            let end = source.len() - ticks;
            assert_eq!(
                p.rich
                    .spans
                    .iter()
                    .map(|s| (s.bytes.clone(), s.style))
                    .collect::<Vec<_>>(),
                [
                    (0..ticks, Style::CodeDelimiter),
                    (ticks..end, Style::Code),
                    (end..source.len(), Style::CodeDelimiter),
                ]
            );
            for (byte, _) in source.char_indices() {
                assert_eq!(p.display_to_source(byte), byte);
                assert_eq!(p.source_to_display(byte), byte);
            }
        }
        let source = "**`x` and ``a`b``**";
        let p = Projection::markdown(source, false).reveal_inline(source, 3);
        assert_eq!(p.rich.text, source);
        assert!(
            p.rich
                .spans
                .iter()
                .any(|span| span.style == Style::Bold && span.bytes.contains(&3))
        );
        assert_eq!(
            p.rich
                .spans
                .iter()
                .filter(|s| s.style == Style::Code)
                .map(|s| &p.rich.text[s.bytes.clone()])
                .collect::<Vec<_>>(),
            ["x", "a`b"]
        );
    }

    #[test]
    fn live_preview_reveals_only_the_caret_construct_and_keeps_source_mapping() {
        let source = "前 **bold** *emphasis* `code` [a link](https://zed.dev) 后";
        for fragment in [
            "**bold**",
            "*emphasis*",
            "`code`",
            "[a link](https://zed.dev)",
        ] {
            let start = source.find(fragment).unwrap();
            for cursor in [start, start + 1, start + fragment.len()] {
                let p = Projection::markdown(source, false).reveal_inline(source, cursor);
                assert!(
                    p.rich.text.contains(fragment),
                    "{fragment}: {}",
                    p.rich.text
                );
                for byte in start..start + fragment.len() {
                    assert_eq!(p.display_to_source(p.source_to_display(byte)), byte);
                }
                assert_eq!(
                    p.edit(source, start..start + 1, ""),
                    (start..start + 1, String::new())
                );
                assert_eq!(p.links[0].external_url(), Some("https://zed.dev"));
            }
        }
        let p = Projection::markdown(source, false).reveal_inline(source, source.len());
        assert_eq!(p.rich.text, "前 bold emphasis code a link 后");
        let nested = "**bold *italic***";
        let p = Projection::markdown(nested, false).reveal_inline(nested, 9);
        assert_eq!(p.rich.text, nested);
        let cell = Projection::inline("**中文**").reveal_inline("**中文**", 2);
        assert_eq!(cell.rich.text, "**中文**");
    }

    #[test]
    fn inline_signed_numbers_preserve_emphasis_and_source_mapping() {
        for (source, rendered, style, offset) in [
            ("**+240**", "+240", Style::Bold, 2),
            ("**-16**", "-16", Style::Bold, 2),
            ("**−16**", "−16", Style::Bold, 2),
            ("**+224**", "+224", Style::Bold, 2),
            ("__+240__", "+240", Style::Bold, 2),
            ("*+240*", "+240", Style::Italic, 1),
        ] {
            let p = Projection::inline(source);
            assert_eq!(p.rich.text, rendered, "{source}");
            assert!(
                p.rich
                    .spans
                    .iter()
                    .any(|span| { span.style == style && span.bytes == (0..rendered.len()) })
            );
            for (byte, _) in rendered.char_indices() {
                assert_eq!(p.display_to_source(byte), byte + offset, "{source}");
                assert_eq!(p.source_to_display(byte + offset), byte, "{source}");
            }
            assert_eq!(p.reveal_inline(source, offset).rich.text, source);
        }
        for source in ["# title", "- item", "> quote", " plain ", "", "   "] {
            assert_eq!(Projection::inline(source).rich.text, source);
        }
    }

    #[test]
    fn inline_styles_and_link_targets_survive_projection() {
        let source = "Try **bold**, *emphasis*, `inline code`, and [a link](https://zed.dev).";
        for p in [
            Projection::markdown(source, false),
            Projection::inline(source),
        ] {
            assert_eq!(p.rich.text, "Try bold, emphasis, inline code, and a link.");
            for (text, style) in [
                ("bold", Style::Bold),
                ("emphasis", Style::Italic),
                ("inline code", Style::Code),
                ("a link", Style::Link),
            ] {
                assert!(p.rich.spans.iter().any(|span| {
                    &p.rich.text[span.bytes.clone()] == text && span.style == style
                }));
            }
            assert_eq!(p.links.len(), 1);
            assert_eq!(&p.rich.text[p.links[0].display.clone()], "a link");
            assert_eq!(p.links[0].external_url(), Some("https://zed.dev"));
        }
        for source in [
            "[**中文** and `code`](https://zed.dev)",
            "[label](mailto:test@example.com)",
            "<https://zed.dev>",
        ] {
            for p in [
                Projection::markdown(source, false),
                Projection::inline(source),
            ] {
                assert_eq!(p.links.len(), 1);
                assert!(!p.links[0].display.is_empty());
                assert!(p.links[0].external_url().is_some());
            }
        }
        for url in [
            "javascript:alert",
            "file:///tmp/test",
            "./local.md",
            "#heading",
        ] {
            let p = Projection::markdown(&format!("[link]({url})"), false);
            assert_eq!(p.links.len(), 1);
            assert!(p.links[0].external_url().is_none());
        }
        assert!(
            Projection::markdown("`[link](https://zed.dev)`", false)
                .links
                .is_empty()
        );
        assert!(Projection::plain(source, false).links.is_empty());
    }

    #[test]
    fn entities_links_tasks_and_fences() {
        let source = r"[A](https://example.com) &amp; \*";
        let p = Projection::markdown(source, false);
        assert_eq!(p.rich.text, "A & *");
        let amp = p
            .glyphs
            .iter()
            .find(|g| &p.rich.text[g.display.clone()] == "&")
            .unwrap();
        assert_eq!(&source[amp.source.clone()], "&amp;");
        let task = Projection::markdown("- [x] Done", false);
        assert_eq!(task.rich.text, "Done");
        assert_eq!(task.bullet.as_deref(), Some(Projection::TASK_CELL));
        assert_eq!(task.display_to_source(0), 6);
        assert!(Projection::markdown("```rust", false).fence);
    }

    #[test]
    fn removing_visible_text_keeps_inline_markup_balanced() {
        let p = Projection::markdown("**b** x", false);
        assert_eq!(p.edit("**b** x", 2..3, ""), (0..5, "".into()));
        for (source, range, expected) in [
            ("**bold** plain", 4..11, "**bo**ain"),
            ("plain **bold**", 2..10, "pl**ld**"),
        ] {
            let p = Projection::markdown(source, false);
            let (range, replacement) = p.edit(source, range, "");
            let edited = format!(
                "{}{}{}",
                &source[..range.start],
                replacement,
                &source[range.end..]
            );
            assert_eq!(edited, expected);
        }
    }
}
