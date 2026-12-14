//! Standalone image embeds. Keep resource loading out of the language layer.
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// The entire use, not the definition: a reference definition may also serve
/// ordinary links, which should never be rewritten when transferring an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageReference {
    pub bytes: Range<usize>,
    pub destination: String,
    label: String,
    title: String,
    wiki_size: Option<String>,
}

impl ImageReference {
    pub fn replacement(&self, destination: &str, publish: bool) -> String {
        if !publish
            && let Some(size) = &self.wiki_size
            && !destination.contains(['[', ']', '|'])
        {
            return format!("![[{destination}{size}]]");
        }
        let escaped = destination
            .replace('\\', "\\\\")
            .replace('&', "\\&")
            .replace('<', "\\<")
            .replace('>', "\\>")
            .replace('|', "\\|");
        let path = if destination.contains([' ', '(', ')', '<', '>']) {
            format!("<{escaped}>")
        } else {
            escaped
        };
        let title = if self.title.is_empty() {
            String::new()
        } else {
            format!(
                " \"{}\"",
                self.title
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('&', "\\&")
                    .replace('|', "\\|")
            )
        };
        format!("{}({path}{title})", self.label)
    }
}

/// Use the document parser, including reference definitions and tables, so
/// strings in code, math, HTML blocks and front matter aren't transfer targets.
pub fn image_references(source: &str) -> Vec<ImageReference> {
    let options = crate::INLINE_STYLE_OPTIONS
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut images = Vec::new();
    let mut events = Parser::new_ext(source, options).into_offset_iter();
    while let Some((event, bytes)) = events.next() {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::MetadataBlock(_) | Tag::HtmlBlock) => {
                events.find(|(event, _)| matches!(event, Event::End(_)));
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                // The inner events include nested formatting and escaped `]`.
                let mut end = bytes.start + 2;
                for (event, span) in &mut events {
                    if matches!(event, Event::End(TagEnd::Image)) && span == bytes {
                        break;
                    }
                    end = end.max(span.end);
                }
                if !dest_url.is_empty() && source.as_bytes().get(end) == Some(&b']') {
                    images.push(ImageReference {
                        label: source[bytes.start..=end].to_owned(),
                        title: title.into_string(),
                        destination: dest_url.into_string(),
                        bytes,
                        wiki_size: None,
                    });
                }
            }
            Event::Text(_) if source[bytes.start..].starts_with("![[") => {
                let line = source[bytes.start..].split('\n').next().unwrap().trim_end();
                if source[..bytes.start]
                    .rsplit('\n')
                    .next()
                    .unwrap()
                    .trim()
                    .is_empty()
                    && let Some(embed) = ImageEmbed::obsidian(line)
                {
                    let size = line.rfind('|').map_or("", |i| &line[i..line.len() - 2]);
                    images.push(ImageReference {
                        bytes: bytes.start..bytes.start + line.len(),
                        destination: embed.destination,
                        label: "![]".into(),
                        title: String::new(),
                        wiki_size: Some(size.into()),
                    });
                }
            }
            _ => {}
        }
    }
    images
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageEmbed {
    pub destination: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl ImageEmbed {
    /// Recognize a complete, single-line embed, not prose, code or a partial
    /// long-line window. Obsidian dimensions are positive pixel values.
    fn obsidian(source: &str) -> Option<Self> {
        let source = source.trim();
        if source.contains(['\n', '\r']) {
            return None;
        }
        if let Some(body) = source.strip_prefix("![[")?.strip_suffix("]]") {
            let (destination, width, height) =
                if let Some((path, dimensions)) = body.rsplit_once('|') {
                    let (width, height) = if let Some((w, h)) = dimensions.split_once('x') {
                        (dimension(w)?, Some(dimension(h)?))
                    } else {
                        (dimension(dimensions)?, None)
                    };
                    (path, Some(width), height)
                } else {
                    (body, None, None)
                };
            if destination.trim().is_empty() || destination.contains(['[', ']']) {
                return None;
            }
            return Some(Self {
                destination: destination.trim().into(),
                width,
                height,
            });
        }
        None
    }

    pub fn from_line(source: &str) -> Option<Self> {
        Self::with_definitions(source, &crate::Definitions::default())
    }

    pub fn with_definitions(source: &str, definitions: &crate::Definitions) -> Option<Self> {
        let source = source.trim();
        if source.starts_with("![[") {
            return Self::obsidian(source);
        }
        if !source.starts_with("![") || source.contains(['\n', '\r']) {
            return None;
        }
        let resolve = |link: pulldown_cmark::BrokenLink<'_>| definitions.link(&link.reference);
        Parser::new_with_broken_link_callback(
            source,
            pulldown_cmark::Options::empty(),
            Some(resolve),
        )
        .into_offset_iter()
        .find_map(|(event, range)| {
            if let Event::Start(Tag::Image { dest_url, .. }) = event
                && range == (0..source.len())
                && !dest_url.is_empty()
            {
                Some(Self {
                    destination: dest_url.into_string(),
                    width: None,
                    height: None,
                })
            } else {
                None
            }
        })
    }

    /// Width-only embeds preserve aspect ratio. Explicit width and height
    /// use the requested rectangle. Shrink both axes together to fit the view.
    pub fn display_size(&self, natural: (u32, u32), available: f32) -> (f32, f32) {
        let width = self.width.unwrap_or(natural.0) as f32;
        let height = self.height.map_or_else(
            || width * natural.1 as f32 / natural.0.max(1) as f32,
            |height| height as f32,
        );
        let scale = (available.max(1.) / width).min(480. / height).min(1.);
        (width * scale, height * scale)
    }
}

fn dimension(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|value| *value > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_targets_are_uses_not_code_or_shared_definitions() {
        let source = "---\ntitle: ![x](bad)\n---\n\n`![x](bad)`\n\n```\n![[bad.png]]\n![x](bad)\n```\n\n![**图**](<a b.png> 'title')\n\n![[a.png|250]]\n\n| A |\n|---|\n| ![猫][id] |\n\n[link][id]\n\n[id]: a.png \"cat\"\n";
        let refs = image_references(source);
        assert_eq!(refs.len(), 3, "{refs:?}");
        assert_eq!(
            refs[0].replacement("x.png", false),
            "![**图**](x.png \"title\")"
        );
        assert_eq!(refs[1].replacement("x.png", false), "![[x.png|250]]");
        assert_eq!(refs[1].replacement("x.png", true), "![](x.png)");
        assert_eq!(&source[refs[2].bytes.clone()], "![猫][id]");
        assert_eq!(refs[2].replacement("x.png", true), "![猫](x.png \"cat\")");
    }

    #[test]
    fn supported_embeds() {
        for (source, width, height) in [
            ("![架构图](./assets/architecture.png)", None, None),
            ("![[./assets/architecture.png]]", None, None),
            ("![[./assets/architecture.png|200]]", Some(200), None),
            (
                "![[./assets/architecture.png|200x100]]",
                Some(200),
                Some(100),
            ),
        ] {
            let embed = ImageEmbed::from_line(source).unwrap();
            assert_eq!(embed.destination, "./assets/architecture.png");
            assert_eq!((embed.width, embed.height), (width, height));
        }
        assert_eq!(
            ImageEmbed::from_line("![图](<my image.png> \"title\")")
                .unwrap()
                .destination,
            "my image.png"
        );
    }

    #[test]
    fn standalone_and_cell_images_share_document_reference_resolution() {
        let definitions =
            crate::Definitions::parse("[Cat]: https://example.com/image?size=40 \"猫\"");
        for img in ["![照片][CAT]", "![Cat][]", "![cat]"] {
            let embed = ImageEmbed::with_definitions(img, &definitions).unwrap();
            assert_eq!(embed.destination, "https://example.com/image?size=40");
            let cell = format!("前 {img} 后 `![code][Cat]` ![missing][x]");
            let p = crate::Projection::inline_with_definitions(&cell, &definitions);
            let [(range, dest)] = &p.cell_images[..] else {
                panic!("expected only the resolved image")
            };
            assert_eq!(&cell[range.clone()], img);
            assert_eq!(dest, &embed.destination);
            let start = range.start;
            let revealed = p.reveal_inline(&cell, start);
            assert!(revealed.rich.text.contains(img));
            assert_eq!(
                revealed.cell_images.len(),
                1,
                "selection retains the preview target"
            );
        }
        assert!(ImageEmbed::with_definitions("![missing][x]", &definitions).is_none());
    }

    #[test]
    fn reject_partial_invalid_and_non_image_lines() {
        for source in [
            "`![[image.png]]`",
            "text ![a](a.png)",
            "![a](a.png) text",
            "![[a.png|0]]",
            "![[a.png|-2]]",
            "![[a.png|200x]]",
            "![[a.png|200x0]]",
            "![[a.png|4294967296]]",
            "![[a.png|caption]]",
            "![[a.png]",
            "![[]]",
            "![a][ref]",
            "![a](a.png)\ntext",
        ] {
            assert!(ImageEmbed::from_line(source).is_none(), "{source}");
        }
    }

    #[test]
    fn dimensions_and_viewport_limits() {
        let embed = ImageEmbed::from_line("![[a.png|200]]").unwrap();
        assert_eq!(embed.display_size((800, 400), 1000.), (200., 100.));
        let embed = ImageEmbed::from_line("![[a.png|200x100]]").unwrap();
        assert_eq!(embed.display_size((400, 800), 1000.), (200., 100.));
        assert_eq!(embed.display_size((400, 800), 100.), (100., 50.));
        let embed = ImageEmbed::from_line("![[a.png]]").unwrap();
        assert_eq!(embed.display_size((100, 2000), 1000.), (24., 480.));
    }
}
