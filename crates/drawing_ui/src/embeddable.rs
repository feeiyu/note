//! An Excalidraw web embed is an inert, editable URL card in Note.
use super::*;
use regex::Regex;
use std::sync::LazyLock;

pub(crate) fn normalize(input: &str) -> Option<String> {
    if input.len() > 16 * 1024 {
        return None;
    }
    let input = input.trim();
    if input.is_empty() {
        return Some(String::new());
    }
    // Retain only the URL, never the pasted markup or its other attributes.
    static IFRAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)^<iframe\b[^>]*?\ssrc\s*=\s*["']([^"']+)["']"#).unwrap()
    });
    let link = if input.starts_with('<') {
        IFRAME.captures(input)?[1].replace("&amp;", "&")
    } else {
        drawing::links::normalize(input)?
    };
    drawing::links::web_url(&link).ok().map(Into::into)
}

pub(crate) fn default_geometry([x, y]: [f64; 2]) -> Geometry {
    Geometry {
        x,
        y,
        width: 560.,
        height: 315.,
    }
}

pub(crate) fn from_clipboard(text: &str) -> Option<Scene> {
    let text = text.trim();
    // Only the explicit link editor accepts bare hosts. Ordinary clipboard
    // text and serialized scenes must not be interpreted as domain names.
    if !text.starts_with('<') && !text.contains("://") {
        return None;
    }
    let link = normalize(text)?;
    let mut card = Element::new("embed", default_geometry([0., 0.]), ElementKind::Embeddable);
    card.style.roundness = drawing::Roundness::for_kind(&card.kind);
    card.attributes.link = Some(link);
    Some(Scene {
        elements: vec![card],
        ..Scene::default()
    })
}

pub(crate) fn paint_caption(
    element: &Element,
    view: Viewport,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let title = element
        .attributes
        .link
        .as_deref()
        .filter(|link| drawing::links::web_url(link).is_ok())
        .unwrap_or(i18n::t!("drawing.embeddable"));
    // Keep the single-line caption upright inside rotated cards.
    let g = &element.geometry;
    let [width, height] = if element.angle == 0. {
        [g.width, g.height]
    } else {
        [g.width.min(g.height) * 0.7; 2]
    };
    let font_size = (width / 16.).min(height / 4.).min(18.) * view.zoom;
    if font_size < 5. {
        return;
    }
    let size = px(font_size.min(36.) as f32);
    let font = font(render::font_family(drawing::FontFamily::Helvetica));
    let stroke = if drawing::color::is_transparent(&element.style.stroke_color) {
        "#1e1e1e"
    } else {
        &element.style.stroke_color
    };
    let mut wrapper = cx.text_system().line_wrapper(font.clone(), size);
    let runs = [TextRun {
        len: title.len(),
        font,
        color: render::color(stroke, element.style.opacity),
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let (title, runs) = wrapper.truncate_line(
        title.to_owned().into(),
        px((width * view.zoom * 0.92) as f32),
        "…",
        &runs,
        TruncateFrom::End,
    );
    let line = window.text_system().shape_line(title, size, &runs, None);
    let center = view.to_screen(drawing::geometry::center(element), bounds);
    let height = size * 1.5;
    let origin = center - point(line.width / 2., height / 2.);
    let _ = line.paint(origin, height, gpui::TextAlign::Left, None, window, cx);
}

impl DrawingEditor {
    pub(crate) fn single_embed(&self) -> Option<&Element> {
        if self.selected.len() != 1 {
            return None;
        }
        self.scene()
            .elements
            .iter()
            .find(|e| e.is_embed() && self.selected.contains(&e.id))
    }
}
