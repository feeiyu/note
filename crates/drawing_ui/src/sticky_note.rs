//! Sticky paper policy. Stored geometry and text remain ordinary scene elements.
use super::*;
use chrono::{Datelike, Local};
use drawing::StickyNoteFont;

pub(crate) const DEFAULT_FONT: StickyNoteFont = StickyNoteFont {
    size: properties::SMALL_FONT_SIZE,
    fixed: false,
};

pub(crate) fn empty_font(note: &Element) -> Option<StickyNoteFont> {
    match note.kind {
        ElementKind::StickyNote { empty_font, .. } => Some(empty_font.unwrap_or(DEFAULT_FONT)),
        _ => None,
    }
}

pub(crate) fn label_font(text: &Text) -> StickyNoteFont {
    StickyNoteFont {
        size: text.options.base_font_size.unwrap_or(text.font_size),
        fixed: text.options.fixed_font_size,
    }
}

/// Official getStickyNoteFooter policy: local calendar date, fixed English
/// month, no year for this year or a body narrower than 80 scene units.
pub(crate) fn footer_text(element: &Element, current_year: i32) -> Option<String> {
    if !matches!(element.kind, ElementKind::StickyNote { .. })
        || element.geometry.width < 75.
        || element.geometry.height < 75.
    {
        return None;
    }
    let millis = i64::try_from(element.metadata.created?).ok()?;
    let date = chrono::DateTime::from_timestamp_millis(millis)?.with_timezone(&Local);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut text = format!("{} {}", date.day(), MONTHS[date.month0() as usize]);
    if date.year() != current_year && element.geometry.width - 32. >= 80. {
        text.push_str(&format!(" {}", date.year()));
    }
    Some(text)
}

/// A paint-only label: never inserted into the scene, selection or history.
pub(crate) fn footer(element: &Element, current_year: i32, window: &Window) -> Option<Element> {
    let text = footer_text(element, current_year)?;
    let mut label = Element::new(
        "",
        Geometry {
            x: 0.,
            y: 0.,
            width: 1.,
            height: 15.,
        },
        ElementKind::Text(Text {
            text,
            font_family: drawing::FontFamily::Helvetica,
            font_size: 12.,
            align: TextAlign::Right,
            vertical_align: Default::default(),
            label_position: None,
            container_id: None,
            wrapped_text: None,
            options: Default::default(),
        }),
    );
    render::measure(&mut label, window);
    let g = &element.geometry;
    let baseline = f32::from(render::text_baseline(
        drawing::FontFamily::Helvetica,
        px(12.),
        px(15.),
    )) as f64;
    label.geometry.x = g.x + g.width - 16. - label.geometry.width;
    label.geometry.y = g.y + g.height - 14. - baseline;
    let center = drawing::geometry::rotate_point(
        drawing::geometry::center(&label),
        drawing::geometry::center(element),
        element.angle,
    );
    label.geometry.x = center[0] - label.geometry.width / 2.;
    label.geometry.y = center[1] - label.geometry.height / 2.;
    label.angle = element.angle;
    label.style.stroke_color = ink(&element.style.stroke_color).into();
    label.style.opacity = element.style.opacity;
    Some(label)
}

pub(crate) fn paint_footer(
    element: &Element,
    view: Viewport,
    bounds: Bounds<Pixels>,
    cache: &mut rotated_text::Cache,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(label) = footer(element, Local::now().year(), window) else {
        return;
    };
    if label.angle == 0. {
        render::paint_element(&label, None, view, bounds, window, cx);
    } else {
        cache.paint(&label, view, bounds, window);
    }
}

pub(crate) fn background(color: &str) -> &str {
    if drawing::color::is_transparent(color) {
        "#ffdf6b"
    } else {
        color
    }
}

pub(crate) fn ink(color: &str) -> &str {
    if drawing::color::is_transparent(color) {
        "#1e1e1e"
    } else {
        color
    }
}

pub(crate) fn prepare(element: &mut Element) {
    element.geometry.width = element.geometry.width.max(75.);
    element.geometry.height = element.geometry.height.max(75.);
    element.style.background_color = background(&element.style.background_color).into();
    element.style.stroke_color = ink(&element.style.stroke_color).into();
    element.style.fill_style = drawing::FillStyle::Solid;
}

pub(crate) fn owner<'a>(label: &Element, scene: &'a Scene) -> Option<&'a Element> {
    let id = label.container_id()?;
    scene
        .elements
        .iter()
        .find(|element| element.id == id && matches!(element.kind, ElementKind::StickyNote { .. }))
}

/// Corner drags preview the existing line breaks at the new scale. The final
/// release performs normal layout, so neither approximate metrics nor preview
/// line breaks become persisted state.
pub(crate) fn scale_preview(
    scene: &mut Scene,
    frame: &super::selection::SelectionFrame,
    handle: super::selection::ResizeHandle,
) -> bool {
    let direction = handle.direction();
    if direction[0] == 0. || direction[1] == 0. {
        return false;
    }
    let Some(note) = scene.elements.iter().find(|e| {
        Some(&e.id) == frame.root.as_ref() && matches!(e.kind, ElementKind::StickyNote { .. })
    }) else {
        return false;
    };
    let id = note.id.clone();
    let scale = note.geometry.width / frame.bounds.width;
    for element in &mut scene.elements {
        if element.container_id() != Some(id.as_str()) {
            continue;
        }
        if let ElementKind::Text(text) = &mut element.kind {
            text.font_size = (text.font_size * scale).clamp(1., 512.);
            element.geometry.width *= scale;
            // Height was already scaled by transform_roots.
        }
    }
    true
}

/// Search the official two-point font grid, always starting from the stored
/// ceiling rather than the previous fitted size. Deleting text restores size.
pub(crate) fn layout(
    scene: &mut Scene,
    container: usize,
    label: usize,
    markdown: bool,
    window: &Window,
) {
    let ElementKind::StickyNote { base_height, .. } = scene.elements[container].kind else {
        return;
    };
    let base_height = base_height.max(75.);
    let width = scene.elements[container].geometry.width.max(75.);
    let ElementKind::Text(text) = &mut scene.elements[label].kind else {
        return;
    };
    if markdown {
        // Markdown owns the displayed geometry. Keep the ordinary text
        // projection wrapped for readers that display the source as plain text.
        text.font_size = text.options.base_font_size.unwrap_or(text.font_size);
        render::wrap(text, (width - 32.).max(1.), window);
        let height = scene.elements[label].geometry.height.max(34.);
        scene.elements[label].geometry.width = (width - 32.).max(1.);
        scene.elements[container].geometry.height = base_height.max(height + 52.);
        return;
    }
    let ceiling = text
        .options
        .base_font_size
        .unwrap_or(text.font_size)
        .clamp(1., 512.);
    let minimum = if text.options.fixed_font_size {
        ceiling
    } else {
        ceiling.min(16.)
    };
    let steps = ((ceiling - minimum) / 2.).ceil() as usize;
    let mut low = 0;
    let mut high = steps;
    let mut fit = |step: usize| {
        let element = &mut scene.elements[label];
        let ElementKind::Text(text) = &mut element.kind else {
            unreachable!()
        };
        text.options.base_font_size = Some(ceiling);
        text.font_size = (ceiling - step as f64 * 2.).max(minimum);
        render::wrap(text, (width - 32.).max(1.), window);
        render::measure(element, window);
        element.geometry.height <= base_height - 52. && element.geometry.width <= width - 32.
    };
    while low < high {
        let mid = (low + high) / 2;
        if fit(mid) {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    fit(low);
    let height = scene.elements[label].geometry.height + 52.;
    scene.elements[container].geometry.width = width;
    scene.elements[container].geometry.height = base_height.max(height);
}
