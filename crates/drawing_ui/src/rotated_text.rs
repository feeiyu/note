//! GPUI's shaped-text paint API has no rotation. Convert rotated labels to
//! native vector paths with usvg's text shaper; no SVG file/resource is loaded.
//! Cache scene-local outlines, so panning/zooming/rotation do not reshape text.
use super::*;
use std::{
    collections::VecDeque,
    sync::{Arc, OnceLock},
};
use usvg::{
    Node,
    tiny_skia_path::{Path as VectorPath, PathSegment},
};

#[derive(PartialEq)]
struct Key {
    text: String,
    family: drawing::FontFamily,
    size: f64,
    line_height: f64,
    width: f64,
    align: TextAlign,
}

#[derive(Default)]
pub(crate) struct Cache {
    entries: VecDeque<(Key, Vec<VectorPath>)>,
}

impl Cache {
    pub(crate) fn paths(&mut self, element: &Element, window: &Window) -> &[VectorPath] {
        let ElementKind::Text(text) = &element.kind else {
            return &[];
        };
        let key = Key {
            text: text.displayed().to_owned(),
            family: text.font_family,
            size: text.font_size,
            line_height: text.line_height(),
            width: element.geometry.width,
            align: text.align,
        };
        let index = if let Some(index) = self.entries.iter().position(|(k, _)| *k == key) {
            index
        } else {
            let paths = outlines(&key, window);
            if self.entries.len() >= 8 {
                self.entries.pop_front();
            }
            self.entries.push_back((key, paths));
            self.entries.len() - 1
        };
        &self.entries[index].1
    }

    pub fn paint(
        &mut self,
        element: &Element,
        view: Viewport,
        bounds: Bounds<Pixels>,
        window: &mut Window,
    ) {
        let center = drawing::geometry::center(element);
        let convert = |p: usvg::tiny_skia_path::Point| {
            view.to_screen(
                drawing::geometry::rotate_point(
                    [
                        element.geometry.x + p.x as f64,
                        element.geometry.y + p.y as f64,
                    ],
                    center,
                    element.angle,
                ),
                bounds,
            )
        };
        for path in self.paths(element, window) {
            let mut builder = PathBuilder::fill();
            for segment in path.segments() {
                match segment {
                    PathSegment::MoveTo(p) => builder.move_to(convert(p)),
                    PathSegment::LineTo(p) => builder.line_to(convert(p)),
                    PathSegment::QuadTo(a, b) => builder.curve_to(convert(b), convert(a)),
                    PathSegment::CubicTo(a, b, c) => {
                        builder.cubic_bezier_to(convert(c), convert(a), convert(b))
                    }
                    PathSegment::Close => builder.close(),
                }
            }
            if let Ok(path) = builder.build() {
                window.paint_path(
                    path,
                    render::color(&element.style.stroke_color, element.style.opacity),
                );
            }
        }
    }
}

pub(crate) fn fonts() -> &'static Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut fonts = usvg::fontdb::Database::new();
        fonts.load_font_data(render::EXCALIFONT.to_vec());
        fonts.load_system_fonts();
        fonts.set_sans_serif_family(render::font_family(drawing::FontFamily::Helvetica));
        fonts.set_monospace_family(render::font_family(drawing::FontFamily::Cascadia));
        Arc::new(fonts)
    })
}

fn outlines(key: &Key, window: &Window) -> Vec<VectorPath> {
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}">"#,
        key.width.max(1.),
        key.size * key.line_height * key.text.split('\n').count() as f64
    );
    for (row, text) in key.text.split('\n').enumerate() {
        let line = render::shape(text, key.family, key.size as f32, rgb(0).into(), window);
        let spare = key.width - f32::from(line.width) as f64;
        let x = match key.align {
            TextAlign::Left => 0.,
            TextAlign::Center => spare / 2.,
            TextAlign::Right => spare,
        };
        let baseline = f32::from(render::text_baseline(
            key.family,
            px(key.size as f32),
            px((key.size * key.line_height) as f32),
        )) as f64;
        let escaped = text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .chars()
            .map(|c| if c.is_control() { '\u{fffd}' } else { c })
            .collect::<String>();
        svg.push_str(&format!(r#"<text xml:space="preserve" x="{x}" y="{}" font-family="{}" font-size="{}">{escaped}</text>"#,
            row as f64 * key.size * key.line_height + baseline, render::font_family(key.family), key.size));
    }
    svg.push_str("</svg>");
    let options = usvg::Options {
        fontdb: fonts().clone(),
        font_family: render::font_family(key.family).into(),
        ..Default::default()
    };
    let mut paths = Vec::new();
    if let Ok(tree) = usvg::Tree::from_str(&svg, &options) {
        collect(tree.root(), &mut paths);
    }
    paths
}

fn collect(group: &usvg::Group, paths: &mut Vec<VectorPath>) {
    for node in group.children() {
        match node {
            Node::Group(group) => collect(group, paths),
            Node::Text(text) => collect(text.flattened(), paths),
            Node::Path(path) => {
                if let Some(path) = path.data().clone().transform(path.abs_transform()) {
                    paths.push(path);
                }
            }
            Node::Image(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Key;
    use crate::{TextAlign, render};

    #[test]
    fn outline_cache_distinguishes_font_identity() {
        let sans = Key {
            text: "same text".into(),
            family: drawing::FontFamily::Helvetica,
            size: 20.,
            line_height: 1.25,
            width: 100.,
            align: TextAlign::Left,
        };
        let mono = Key {
            text: sans.text.clone(),
            family: drawing::FontFamily::Cascadia,
            ..sans
        };
        assert!(sans != mono);
        assert_ne!(
            render::font_family(sans.family),
            render::font_family(mono.family)
        );
        let spaced = Key {
            text: sans.text.clone(),
            line_height: 1.15,
            ..sans
        };
        assert!(spaced != sans);
    }
}
