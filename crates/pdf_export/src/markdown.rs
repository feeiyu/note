use i18n::Message;
use language::{DisplayMath, ImageEmbed};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag};
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
};
use text::Snapshot;
use typst::foundations::{Array, Bytes, Dict, IntoValue, Value, dict};

pub(super) fn body(
    snapshot: &Snapshot,
    document: Option<&Path>,
    typography: &settings::Typography,
) -> Result<Array, Message> {
    if snapshot.rope.len_bytes() > 16 * 1024 * 1024 {
        return Err(Message::new("pdf.limit"));
    }
    let source = snapshot.rope.to_string();
    let mut reader = Reader {
        snapshot,
        document,
        typography,
        source: &source,
        images: HashMap::new(),
        asset_bytes: 0,
        event_count: 0,
    };
    let options = language::INLINE_STYLE_OPTIONS
        | Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH;
    let mut events = Parser::new_ext(&source, options).into_offset_iter();
    reader
        .children(&mut events, 0, false)
        .map(|v| v.into_iter().collect())
}

struct Reader<'a> {
    snapshot: &'a Snapshot,
    document: Option<&'a Path>,
    typography: &'a settings::Typography,
    source: &'a str,
    images: HashMap<PathBuf, (Bytes, Dict, u32)>,
    asset_bytes: usize,
    event_count: usize,
}

impl<'a> Reader<'a> {
    fn lines(&self, range: &Range<usize>) -> Range<usize> {
        let rope = &self.snapshot.rope;
        rope.byte_to_line(range.start)..rope.byte_to_line(range.end.saturating_sub(1)) + 1
    }

    fn children(
        &mut self,
        events: &mut impl Iterator<Item = (Event<'a>, Range<usize>)>,
        depth: usize,
        top_paragraph: bool,
    ) -> Result<Vec<Value>, Message> {
        if depth > 32 {
            return Err(Message::new("pdf.limit"));
        }
        let mut out = Vec::new();
        let mut html = Vec::new();
        while let Some((event, range)) = events.next() {
            // A short, markup-dense input can expand to many layout nodes.
            self.event_count += 1;
            if self.event_count > 250_000 {
                return Err(Message::new("pdf.limit"));
            }
            let literal = &self.source[range.clone()];
            let value = match event {
                Event::End(_) => break,
                Event::Start(tag) => {
                    let paragraph = depth == 0 && matches!(tag, Tag::Paragraph);
                    let children = self.children(events, depth + 1, paragraph)?;
                    self.element(tag, range, children, depth == 0)?
                }
                Event::Text(s) | Event::Html(s) => s.as_ref().into_value(),
                Event::InlineHtml(s) => {
                    let tag = s.to_ascii_lowercase();
                    if matches!(tag.as_str(), "<br>" | "<br/>" | "<br />") {
                        dict!("kind" => "break").into_value()
                    } else {
                        // Only matching, attribute-free pairs style text. Keep
                        // unmatched or unsupported HTML visible and inert.
                        let name = tag
                            .trim_start_matches("</")
                            .trim_start_matches('<')
                            .trim_end_matches('>');
                        let kind = match name {
                            "b" | "strong" => Some("strong"),
                            "i" | "em" => Some("emphasis"),
                            "s" | "del" => Some("strike"),
                            "u" => Some("underline"),
                            _ => None,
                        };
                        if let Some(kind) = kind {
                            if tag == format!("<{name}>") && html.len() < 32 {
                                html.push((name.to_owned(), out.len()));
                            } else if tag == format!("</{name}>")
                                && html.last().is_some_and(|(open, _)| open == name)
                            {
                                let (_, index) = html.pop().unwrap();
                                let inner = out.split_off(index + 1);
                                out[index] = group(kind, inner.into_iter().collect());
                                continue;
                            }
                        }
                        s.as_ref().into_value()
                    }
                }
                Event::Code(s) => code(&s, false, None),
                Event::SoftBreak => " ".into_value(),
                Event::HardBreak => dict!("kind" => "break").into_value(),
                Event::Rule => dict!("kind" => "rule").into_value(),
                Event::TaskListMarker(done) => if done { "[x] " } else { "[ ] " }.into_value(),
                Event::FootnoteReference(label) => {
                    dict!("kind" => "footnote", "label" => label.as_ref()).into_value()
                }
                Event::DisplayMath(_) if top_paragraph => {
                    let rows = self.lines(&range);
                    let svg = DisplayMath::in_paragraph(self.snapshot, rows.clone())
                        .into_iter()
                        .find(|m| m.lines == rows)
                        .and_then(|m| m.source(self.snapshot))
                        .and_then(|(tex, _)| media::formula_svg(&tex, 16, 0x202020));
                    if let Some((svg, _, _)) = svg {
                        self.vector(svg, literal)?
                    } else {
                        literal.into_value()
                    }
                }
                _ => literal.into_value(),
            };
            out.push(value);
        }
        Ok(out)
    }

    fn element(
        &mut self,
        tag: Tag<'_>,
        range: Range<usize>,
        children: Vec<Value>,
        top: bool,
    ) -> Result<Value, Message> {
        let literal = self.source[range.clone()].trim_end();
        if top
            && matches!(tag, Tag::Paragraph)
            && literal.starts_with("![[")
            && let Some(embed) = ImageEmbed::from_line(literal)
        {
            return self.image(embed, literal);
        }
        if let Tag::CodeBlock(kind) = tag {
            if top
                && matches!(&kind, CodeBlockKind::Fenced(lang) if lang.as_ref() == "mermaid")
                && let Some(diagram) =
                    mermaid::Diagram::from_lines(self.snapshot, self.lines(&range))
                && let Some(svg) =
                    media::print_diagram_svg(&diagram.source, self.typography.mermaid_family())
            {
                return self.vector(svg, "Mermaid");
            }
            let text: String = children
                .iter()
                .filter_map(|v| match v {
                    Value::Str(s) => Some(s.as_str()),
                    _ => None,
                })
                .collect();
            let lang = match &kind {
                CodeBlockKind::Fenced(s) => s.split_whitespace().next(),
                _ => None,
            };
            return Ok(code(text.strip_suffix('\n').unwrap_or(&text), true, lang));
        }
        let body: Array = children.into_iter().collect();
        Ok(match tag {
            Tag::Paragraph => group("paragraph", body),
            Tag::Heading { level, .. } => {
                dict!("kind" => "heading", "level" => level as i64, "body" => body).into_value()
            }
            Tag::BlockQuote(_) => group("quote", body),
            Tag::List(start) => {
                dict!("kind" => "list", "start" => start.map(|i| i as i64), "body" => body)
                    .into_value()
            }
            Tag::Table(align) => {
                let align: Array = align
                    .into_iter()
                    .map(|a| {
                        Value::Int(match a {
                            Alignment::Center => 1,
                            Alignment::Right => 2,
                            _ => 0,
                        })
                    })
                    .collect();
                dict!("kind" => "table", "align" => align, "body" => body).into_value()
            }
            Tag::TableHead => group("header", body),
            Tag::Emphasis => group("emphasis", body),
            Tag::Strong => group("strong", body),
            Tag::Strikethrough => group("strike", body),
            Tag::Link { dest_url, .. } if language::external_url(&dest_url).is_some() => {
                dict!("kind" => "link", "url" => dest_url.as_ref(), "body" => body).into_value()
            }
            Tag::FootnoteDefinition(label) => {
                dict!("kind" => "definition", "label" => label.as_ref(), "body" => body)
                    .into_value()
            }
            // Inline, remote and whiteboard embeds that aren't loaded in the
            // native document should not silently vanish in print.
            Tag::Image { .. } => {
                let rows = self.lines(&range);
                let rope = &self.snapshot.rope;
                if rows.len() == 1
                    && self.source[rope.line_to_byte(rows.start)..range.start]
                        .trim()
                        .is_empty()
                    && self.source[range.end..rope.line_to_byte(rows.end)]
                        .trim()
                        .is_empty()
                    && let Some(embed) = ImageEmbed::from_line(literal)
                {
                    return self.image(embed, literal);
                }
                literal.into_value()
            }
            _ => group("group", body),
        })
    }

    fn account(&mut self, bytes: usize) -> Result<(), Message> {
        self.asset_bytes += bytes;
        if self.asset_bytes > 64 * 1024 * 1024 {
            Err(Message::new("pdf.limit"))
        } else {
            Ok(())
        }
    }

    fn vector(&mut self, svg: String, alt: &str) -> Result<Value, Message> {
        self.account(svg.len())?;
        Ok(
            dict!("kind" => "image", "format" => "svg", "data" => Bytes::from_string(svg),
            "width" => Value::None, "height" => Value::None, "alt" => alt)
            .into_value(),
        )
    }

    fn image(&mut self, embed: ImageEmbed, literal: &str) -> Result<Value, Message> {
        let dest = &embed.destination;
        if dest.contains("://")
            || dest.starts_with("data:")
            || dest.starts_with("//")
            || dest.starts_with(r"\\")
            || !media::is_image_path(Path::new(dest))
        {
            return Ok(literal.into_value());
        }
        let image_error = |err: Message| {
            Message::new("pdf.image_failed")
                .arg("image", dest.as_str())
                .arg("error", err)
        };
        let path = media::resolve_image(dest, self.document).map_err(image_error)?;
        if !self.images.contains_key(&path) {
            let (rgba, (natural_width, _)) =
                media::load_image_pixels_with_font(&path, Some(self.typography.svg_family()))
                    .map_err(image_error)?;
            self.account(rgba.len())?;
            let format = dict!("encoding" => "rgba8", "width" => i64::from(rgba.width()), "height" => i64::from(rgba.height()));
            self.images.insert(
                path.clone(),
                (Bytes::new(rgba.into_raw()), format, natural_width),
            );
        }
        let (bytes, format, natural_width) = &self.images[&path];
        Ok(dict!("kind" => "image", "format" => format.clone(), "data" => bytes.clone(),
            "width" => i64::from(embed.width.unwrap_or(*natural_width)), "height" => embed.height.map(i64::from),
            "alt" => dest.as_str()).into_value())
    }
}

fn group(kind: &str, body: Array) -> Value {
    dict!("kind" => kind, "body" => body).into_value()
}

fn code(text: &str, block: bool, lang: Option<&str>) -> Value {
    dict!("kind" => "code", "text" => text, "block" => block, "lang" => lang).into_value()
}
