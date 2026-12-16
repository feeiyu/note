//! Source ranges whose language overrides the enclosing fence. Both typing
//! and coloring must agree, including when the explicit language is unknown.
use crate::{FenceMarker, code::indent_language};
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

pub(super) struct Region<'a> {
    pub body: Range<usize>,
    pub info: &'a str,
}

pub(super) fn regions<'a>(source: &'a str, info: &str) -> Vec<Region<'a>> {
    match indent_language(info) {
        Some("markdown") => fences(source),
        Some("html" | "vue") => scripts(source),
        _ => Vec::new(),
    }
}

fn fences(source: &str) -> Vec<Region<'_>> {
    let mut result = Vec::new();
    let mut opening: Option<(FenceMarker, Region)> = None;
    let mut start = 0;
    for line in source.split_inclusive('\n') {
        if let Some(marker) = FenceMarker::parse(line.trim_end()) {
            if let Some((open, _)) = &opening {
                if marker.character == open.character
                    && marker.end - marker.start >= open.end - open.start
                    && marker.info.is_empty()
                {
                    let (_, mut region) = opening.take().unwrap();
                    region.body.end = start;
                    result.push(region);
                }
            } else {
                let info = line[marker.info.clone()]
                    .split_whitespace()
                    .next()
                    .unwrap_or("");
                opening = Some((
                    marker,
                    Region {
                        body: start + line.len()..source.len(),
                        info,
                    },
                ));
            }
        }
        start += line.len();
    }
    if let Some((_, region)) = opening {
        result.push(region);
    }
    result
}

fn scripts(source: &str) -> Vec<Region<'_>> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)<!--.*?(?:-->|\z)|<(script|style)\b(?:[^"'><]|"[^"]*"|'[^']*')*>"#)
            .unwrap()
    });
    static LANG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)"[^"]*"|'[^']*'|\slang\s*=\s*["']?([^\s"'>]+)"#).unwrap()
    });
    static SCRIPT_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</script\s*>").unwrap());
    static STYLE_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</style\s*>").unwrap());
    let mut result = Vec::new();
    let mut pos = 0;
    while let Some(tag) = TAG.captures_at(source, pos) {
        let opening = tag.get(0).unwrap();
        pos = opening.end();
        if tag.get(1).is_none() || opening.as_str().ends_with("/>") {
            continue;
        }
        let (end, default) = if tag[1].eq_ignore_ascii_case("script") {
            (&*SCRIPT_END, "javascript")
        } else {
            (&*STYLE_END, "css")
        };
        let info = LANG
            .captures_iter(opening.as_str())
            .find_map(|attrs| attrs.get(1))
            .map_or(default, |m| m.as_str());
        let close = end.find_at(source, pos);
        result.push(Region {
            body: pos..close.map_or(source.len(), |m| m.start()),
            info,
        });
        pos = close.map_or(source.len(), |m| m.end());
    }
    result
}
