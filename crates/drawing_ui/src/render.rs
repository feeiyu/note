use super::*;
use drawing::{FontFamily, geometry, relations};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) const EXCALIFONT: &[u8] = include_bytes!("../../../assets/Excalifont-Regular.ttf");

struct DrawingFonts;
impl Global for DrawingFonts {}

pub(crate) fn register_fonts(cx: &mut App) {
    // Adding a font invalidates GPUI's text layout cache, so only register
    // once per app, whether a Markdown preview or the editor opens first.
    if !cx.has_global::<DrawingFonts>() {
        if let Err(error) = cx
            .text_system()
            .add_fonts(vec![std::borrow::Cow::Borrowed(EXCALIFONT)])
        {
            eprintln!("Could not register Excalifont: {error}");
        }
        cx.set_global(DrawingFonts);
    }
}

pub(crate) fn font_family(family: FontFamily) -> &'static str {
    // Fall back for display only. Never rewrite an imported font ID.
    match family {
        FontFamily::Excalifont => "Excalifont",
        FontFamily::Cascadia if cfg!(target_os = "macos") => "Menlo",
        FontFamily::Cascadia if cfg!(target_os = "windows") => "Consolas",
        FontFamily::Cascadia => "Liberation Mono",
        _ if cfg!(target_os = "macos") => "Helvetica",
        _ if cfg!(target_os = "windows") => "Arial",
        _ => "Liberation Sans",
    }
}

pub(crate) fn color(value: &str, opacity: impl Into<f64>) -> Hsla {
    let [r, g, b, a] = drawing::color::parse(value).unwrap_or([30, 30, 30, 255]);
    let mut color: Hsla = rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)).into();
    color.a = f32::from(a) / 255. * opacity.into() as f32 / 100.;
    color
}

pub(crate) fn shape(
    text: &str,
    family: FontFamily,
    font_size: f32,
    color: Hsla,
    window: &Window,
) -> ShapedLine {
    window.text_system().shape_line(
        text.to_owned().into(),
        px(font_size),
        &[TextRun {
            len: text.len(),
            font: font(font_family(family)),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }],
        None,
    )
}

/// Use the selected Excalidraw family's hhea metrics, not the metrics
/// of whichever fallback font happens to shape a line. Keep the alphabetic
/// baseline stable for Latin, CJK and mixed lines, in every text painter.
pub(crate) fn text_baseline(family: FontFamily, font_size: Pixels, line_height: Pixels) -> Pixels {
    line_height / 2. + font_size * family.baseline_offset() as f32
}

pub(crate) fn text_paint_origin(
    line: &ShapedLine,
    family: FontFamily,
    origin: Point<Pixels>,
    line_height: Pixels,
) -> Point<Pixels> {
    let native_baseline = (line_height - line.ascent - line.descent) / 2. + line.ascent;
    origin
        + point(
            px(0.),
            text_baseline(family, line.font_size, line_height) - native_baseline,
        )
}

pub(crate) fn measure(element: &mut Element, window: &Window) {
    if let ElementKind::Text(text) = &mut element.kind {
        if text.container_id.is_none() && !text.options.auto_resize {
            // Fixed-width text reflows vertically without resizing its box.
            wrap(text, element.geometry.width, window);
        } else {
            element.geometry.width = text
                .displayed()
                .split('\n')
                .map(|line| {
                    f32::from(
                        shape(
                            line,
                            text.font_family,
                            text.font_size as f32,
                            rgb(0).into(),
                            window,
                        )
                        .width,
                    ) as f64
                })
                .fold(1., f64::max);
        }
        element.geometry.height =
            text.displayed().split('\n').count() as f64 * text.font_size * text.line_height();
    }
}

/// Reflow labels after a text/style/size edit, never during a document save.
/// Width is constrained to the shape's inscribed text area; height grows if
/// needed rather than losing text. The caller synchronizes relationships after
/// all geometry changes, keeping reflow and positioning in one transaction.
pub(crate) fn layout_labels(
    scene: &mut Scene,
    affected: &HashSet<String>,
    sticky_markdown: bool,
    window: &Window,
) {
    for index in 0..scene.elements.len() {
        let element = &scene.elements[index];
        if !affected.contains(&element.id)
            && !element
                .container_id()
                .is_some_and(|id| affected.contains(id))
        {
            continue;
        }
        let Some(id) = scene.elements[index].container_id().map(str::to_owned) else {
            measure(&mut scene.elements[index], window);
            continue;
        };
        let Some(container) = scene.elements.iter().position(|e| e.id == id) else {
            continue;
        };
        if matches!(
            scene.elements[container].kind,
            ElementKind::StickyNote { .. }
        ) {
            super::sticky_note::layout(scene, container, index, sticky_markdown, window);
            continue;
        }
        let area = relations::text_area(&scene.elements[container]);
        let ElementKind::Text(text) = &mut scene.elements[index].kind else {
            continue;
        };
        wrap(text, area.width, window);
        measure(&mut scene.elements[index], window);
        if matches!(scene.elements[container].kind, ElementKind::Arrow { .. }) {
            continue;
        }
        let label = scene.elements[index].geometry.clone();
        let factor = match scene.elements[container].kind {
            ElementKind::Ellipse => std::f64::consts::FRAC_1_SQRT_2,
            ElementKind::Diamond => 0.5,
            _ => 1.,
        };
        let g = &mut scene.elements[container].geometry;
        g.width = g.width.max((label.width + 10.) / factor);
        g.height = g.height.max((label.height + 10.) / factor);
    }
}

pub(crate) fn wrap(text: &mut Text, max_width: f64, window: &Window) {
    let mut output = String::new();
    // Font and size are constant for this pass. Repeated words/graphemes must
    // not allocate and enter the text shaper once per occurrence.
    let mut advances = std::collections::HashMap::new();
    let mut advance = |value: &str| {
        if let Some(width) = advances.get(value) {
            return *width;
        }
        let width = f32::from(
            shape(
                value,
                text.font_family,
                text.font_size as f32,
                rgb(0).into(),
                window,
            )
            .width,
        ) as f64;
        advances.insert(value.to_owned(), width);
        width
    };
    // Use break opportunities at words/whitespace; split oversized words
    // by grapheme so CJK and emoji are never cut at a UTF-8 boundary.
    for (paragraph, source) in text.text.split('\n').enumerate() {
        if paragraph > 0 {
            output.push('\n');
        }
        let mut width = 0.;
        for word in source.split_word_bounds() {
            let word_width = advance(word);
            if width > 0. && width + word_width > max_width && !word.trim().is_empty() {
                output.push('\n');
                width = 0.;
            }
            for grapheme in word.graphemes(true) {
                let advance = advance(grapheme);
                if width > 0. && width + advance > max_width {
                    output.push('\n');
                    width = 0.;
                }
                output.push_str(grapheme);
                width += advance;
            }
        }
    }
    text.wrapped_text = (output != text.text).then_some(output);
}

pub(crate) fn path(
    vertices: &[[f64; 2]],
    view: Viewport,
    bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    let mut builder = PathBuilder::fill();
    for (i, &p) in vertices.iter().enumerate() {
        if i == 0 {
            builder.move_to(view.to_screen(p, bounds));
        } else {
            builder.line_to(view.to_screen(p, bounds));
        }
    }
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

pub(crate) fn paint_element(
    element: &Element,
    label: Option<&Element>,
    view: Viewport,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let stroke = color(&element.style.stroke_color, element.style.opacity);
    if let ElementKind::Text(text) = &element.kind {
        let line_height = px((text.font_size * text.line_height() * view.zoom) as f32);
        for (i, line) in text.displayed().split('\n').enumerate() {
            let shaped = shape(
                line,
                text.font_family,
                (text.font_size * view.zoom) as f32,
                stroke,
                window,
            );
            let spare = (element.geometry.width * view.zoom) as f32 - f32::from(shaped.width);
            let shift = match text.align {
                TextAlign::Left => 0.,
                TextAlign::Center => spare / 2.,
                TextAlign::Right => spare,
            };
            let origin = view.to_screen([element.geometry.x, element.geometry.y], bounds)
                + point(px(shift), line_height * i as f32);
            let _ = shaped.paint(
                text_paint_origin(&shaped, text.font_family, origin, line_height),
                line_height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
        }
        return;
    }
    shape_ink(element, label, |ink, color| match ink {
        Ink::Fill(vertices) => path(vertices, view, bounds, color, window),
        Ink::Stroke(paths, width) => paint_strokes(
            paths,
            view,
            bounds,
            (width * view.zoom) as f32,
            color,
            window,
        ),
    });
    if element.is_embed() {
        embeddable::paint_caption(element, view, bounds, window, cx);
    }
}

pub(crate) enum Ink<'a> {
    Fill(&'a [geometry::Point]),
    Stroke(&'a [Vec<geometry::Point>], f64),
}

/// Canvas painting and single-pixel sampling consume the very same paths,
/// in paint order, including rough outlines, hatching and arrow markers.
pub(crate) fn shape_ink(
    element: &Element,
    label: Option<&Element>,
    mut paint: impl FnMut(Ink<'_>, Hsla),
) {
    let stroke = color(&element.style.stroke_color, element.style.opacity);
    let vertices = geometry::outline(element);
    if matches!(element.kind, ElementKind::StickyNote { .. }) {
        let paper = super::rough::paper_contour(element, &vertices);
        let offset = geometry::rotate_point([3., 3.], [0., 0.], element.angle);
        let shadow: Vec<_> = paper
            .iter()
            .map(|p| [p[0] + offset[0], p[1] + offset[1]])
            .collect();
        paint(
            Ink::Fill(&shadow),
            color("#000000", element.style.opacity * 0.16),
        );
        paint(
            Ink::Fill(&paper),
            color(
                super::sticky_note::background(&element.style.background_color),
                element.style.opacity,
            ),
        );
        paint(
            Ink::Stroke(&[paper.into_owned()], 0.5),
            color("#000000", element.style.opacity * 0.08),
        );
        return;
    }
    let freehand = matches!(element.kind, ElementKind::FreeDraw(_));
    if !matches!(
        element.kind,
        ElementKind::Line { .. } | ElementKind::Arrow { .. }
    ) || drawing::linear::is_loop(element)
    {
        let fill = color(&element.style.background_color, element.style.opacity);
        if element.style.fill_style != drawing::FillStyle::Solid {
            paint(
                Ink::Stroke(
                    &geometry::hatch_paths(element),
                    element.style.stroke_width * 0.5,
                ),
                fill,
            );
        } else if freehand {
            paint(Ink::Fill(&drawing::freehand::fill_outline(element)), fill);
        } else {
            paint(Ink::Fill(&vertices), fill);
        }
    }
    if freehand {
        paint(Ink::Fill(&vertices), stroke);
        return;
    }
    let width = element.style.stroke_width
        + if element.style.stroke_style == drawing::StrokeStyle::Solid {
            0.
        } else {
            0.5
        };
    let mut segments = super::rough::stroke_paths(element, &vertices);
    if matches!(element.kind, ElementKind::Arrow { .. })
        && let Some(label) = label
    {
        segments = drawing::linear::outside_label(segments, &label.geometry);
    }
    for start in [false, true] {
        if let Some(head) = geometry::arrowhead_at(element, start) {
            segments.extend(super::rough::arrowhead_paths(element, head));
        } else {
            for marker in drawing::linear::markers(element, start) {
                if marker.filled {
                    paint(Ink::Fill(&marker.points), stroke);
                }
                segments.push(marker.points);
            }
        }
    }
    paint(Ink::Stroke(&segments, width), stroke);
}

/// One path for the shaft and heads, including round caps on
/// short dashes. Separate painted cap circles would darken translucent strokes.
fn paint_strokes(
    segments: &[Vec<[f64; 2]>],
    view: Viewport,
    bounds: Bounds<Pixels>,
    width: f32,
    color: Hsla,
    window: &mut Window,
) {
    let mut builder = PathBuilder::default().with_style(PathStyle::Stroke(gpui::StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    }));
    add_stroke_paths(&mut builder, segments, view, bounds);
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn add_stroke_paths(
    builder: &mut PathBuilder,
    segments: &[Vec<[f64; 2]>],
    view: Viewport,
    bounds: Bounds<Pixels>,
) {
    for segment in segments {
        let closed = segment.len() > 2 && segment.first() == segment.last();
        let vertices = if closed {
            &segment[..segment.len() - 1]
        } else {
            segment
        };
        for (i, &p) in vertices.iter().enumerate() {
            if i == 0 {
                builder.move_to(view.to_screen(p, bounds));
            } else {
                builder.line_to(view.to_screen(p, bounds));
            }
        }
        if closed {
            builder.close();
        }
    }
}

#[derive(Default)]
pub(crate) struct Cache {
    pub text: rotated_text::Cache,
    pub overview: overview::Cache,
}

/// Canvas and Markdown previews paint the same content with the same clipping
/// and binding relationships. A frame-only preview filters before painting.
pub(crate) struct ScenePainter<'a> {
    scene: &'a Scene,
    pending_erasure: Option<&'a relations::Selection>,
    labels: std::collections::HashMap<&'a str, &'a Element>,
    sticky_notes: std::collections::HashMap<&'a str, &'a Element>,
    frames: std::collections::HashMap<&'a str, &'a Element>,
    path: Option<&'a Path>,
    view: Viewport,
    bounds: Bounds<Pixels>,
}

impl<'a> ScenePainter<'a> {
    pub(crate) fn new(
        scene: &'a Scene,
        path: Option<&'a Path>,
        view: Viewport,
        bounds: Bounds<Pixels>,
        cx: &App,
    ) -> Self {
        Self {
            scene,
            pending_erasure: None,
            labels: relations::label_index(scene),
            sticky_notes: markdown::sticky_notes(scene, cx),
            frames: drawing::frames::index(scene),
            path,
            view,
            bounds,
        }
    }

    pub(crate) fn paint(
        &self,
        element: &Element,
        images: &images::Cache,
        markdown: &markdown::Cache,
        cache: &mut Cache,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let frame = element.frame_id().and_then(|id| self.frames.get(id));
        let mut opacity = frame.map_or(1., |frame| (frame.style.opacity / 100.) as f32);
        if self
            .pending_erasure
            .is_some_and(|ids| relations::pending_erasure(element, ids))
        {
            opacity *= 0.2;
        }
        if opacity == 0. {
            return false;
        }
        let mask = frame.map(|frame| ContentMask {
            bounds: frame::screen_bounds(frame, self.view, self.bounds),
        });
        let mut paint = |window: &mut Window, cx: &mut App| {
            if element.is_frame() {
                frame::paint(element, self.view, self.bounds, window, cx);
                return false;
            }
            if opacity == 1.
                && cache
                    .overview
                    .paint(element, self.view, self.bounds, window)
            {
                return false;
            }
            let is_markdown = markdown.paint(
                element,
                markdown::PaintContext {
                    scene: self.scene,
                    sticky_notes: &self.sticky_notes,
                    path: self.path,
                    view: self.view,
                    bounds: self.bounds,
                },
                window,
                cx,
            );
            if is_markdown {
                return true;
            } else if matches!(element.kind, ElementKind::Image(_)) {
                images.paint(element, self.view, self.bounds, window, cx);
            } else if matches!(element.kind, ElementKind::Text(_)) && element.angle != 0. {
                cache.text.paint(element, self.view, self.bounds, window);
            } else {
                paint_element(
                    element,
                    self.labels.get(element.id.as_str()).copied(),
                    self.view,
                    self.bounds,
                    window,
                    cx,
                );
            }
            if matches!(element.kind, ElementKind::StickyNote { .. }) {
                super::sticky_note::paint_footer(
                    element,
                    self.view,
                    self.bounds,
                    &mut cache.text,
                    window,
                    cx,
                );
            }
            false
        };
        window.with_content_mask(mask, |window| {
            if opacity == 1. {
                return paint(window, cx);
            }
            // Scope GPUI's opacity to these paints, including cached bitmaps,
            // without changing element styles or mounting a UI element.
            let mut painted_markdown = false;
            div().opacity(opacity).interactivity().paint(
                None,
                None,
                self.bounds,
                None,
                window,
                cx,
                |_, window, cx| painted_markdown = paint(window, cx),
            );
            painted_markdown
        })
    }
}

impl DrawingEditor {
    pub(crate) fn selection_bounds(&self) -> Option<Geometry> {
        let selected = self.visual_selection();
        geometry::union(
            self.scene()
                .elements
                .iter()
                .filter(|e| selected.contains(&e.id)),
        )
    }

    pub(crate) fn paint(
        &mut self,
        canvas_hovered: bool,
        selection: Option<&selection::SelectionFrame>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.bounds;
        let view = self.viewport;
        let sample = if canvas_hovered {
            self.preview_pick(window)
        } else {
            None
        };
        // Resizes/view changes invalidate the prepared lasso meshes, but never
        // run geometry work in the paint callback.
        self.schedule_lasso(cx);
        if let Some(edit) = &mut self.text {
            edit.prepare_layout(self.document.snapshot().scene, window);
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_quad(fill(
                bounds,
                color(&self.scene().settings.background_color, 100),
            ));
            let top = view.to_scene(bounds.origin, bounds);
            let bottom = view.to_scene(bounds.bottom_right(), bounds);
            let scene = self
                .opacity
                .as_ref()
                .and_then(|session| session.preview.as_ref())
                .or(self.preview.as_ref())
                .or_else(|| self.text.as_ref().and_then(TextEdit::preview_scene))
                .unwrap_or(self.document.scene());
            let mut painter = ScenePainter::new(scene, self.path.as_deref(), view, bounds, cx);
            self.paint_cache.overview.begin_frame();
            if let Some(Gesture::Pointer(pointer::Stroke::Eraser { pending, .. })) = &self.gesture {
                painter.pending_erasure = Some(pending);
            }
            // Gesture previews change geometry, not embedded resources. Use
            // the immutable document snapshot as the resource revision.
            self.images
                .begin_frame(&self.document.snapshot().scene, view, bounds, cx);
            let mut markdown_visible = HashSet::new();
            // Insert the temporary shape in paint order without materializing
            // a second scene. Frame clipping and opacity use the normal painter.
            let draft = self.box_preview(scene);
            let (below, above) = scene.elements.split_at(
                draft
                    .as_ref()
                    .map_or(scene.elements.len(), |(index, _)| *index),
            );
            let draft = draft.as_ref().map(|(_, element)| element);
            for (index, element) in below.iter().chain(draft).chain(above).enumerate() {
                if self
                    .text
                    .as_ref()
                    .is_some_and(|edit| edit.element.id == element.id)
                {
                    continue;
                }
                let b = geometry::bounds(element);
                if b.x + b.width + 32. < top[0]
                    || b.y + b.height + 32. < top[1]
                    || b.x - 32. > bottom[0]
                    || b.y - 32. > bottom[1]
                {
                    continue;
                }
                let mut paint_element_style = self.flowchart_paint_element(index, element);
                if let Some(picker) = &self.picker {
                    picker.apply_preview(&mut paint_element_style);
                }
                let element = paint_element_style.as_ref();
                if painter.paint(
                    element,
                    &self.images,
                    &self.markdown,
                    &mut self.paint_cache,
                    window,
                    cx,
                ) {
                    markdown_visible.insert(element.id.clone());
                }
            }
            self.markdown.retain(&markdown_visible);
            if canvas_hovered
                && self.picker.is_none()
                && let Some(suggestion) =
                    self.binding_suggestion(window.mouse_position(), window.modifiers())
            {
                let theme = theme::theme(cx);
                let palette = toolbar::Palette::for_theme(&theme);
                paint_strokes(
                    &[geometry::outline(suggestion.target)],
                    view,
                    bounds,
                    (suggestion.target.style.stroke_width.clamp(1.75, 4.) * view.zoom
                        / view.zoom.max(0.25)) as f32,
                    rgb(palette.binding).into(),
                    window,
                );
                for midpoint in suggestion.midpoints {
                    let position = view.to_screen(midpoint, bounds);
                    let mut color: Hsla = rgb(palette.binding_midpoint).into();
                    color.a = if theme.is_dark { 0.8 } else { 0.5 };
                    if suggestion.active == Some(midpoint) {
                        color = rgb(palette.binding).into();
                    }
                    window.paint_quad(
                        fill(
                            Bounds::new(position - point(px(4.), px(4.)), size(px(8.), px(8.))),
                            color,
                        )
                        .corner_radii(px(4.)),
                    );
                }
            }
            if canvas_hovered
                && let Some(frame) =
                    self.drag_frame_target(view.to_scene(window.mouse_position(), bounds))
            {
                frame::paint_drag_highlight(frame, view, bounds, window);
            }
            if let Some(frame) = selection {
                let theme = theme::theme(cx);
                let palette = toolbar::Palette::for_theme(&theme);
                let rotating = matches!(self.gesture, Some(Gesture::Rotate { .. }));
                let visible = interaction::rectangle(top, bottom);
                let paths = frame.border_paths(view.zoom, &visible, rotating);
                for (paths, color) in [
                    (
                        paths.groups,
                        if theme.is_dark { 0xffffff } else { 0x000000 },
                    ),
                    (paths.selection, palette.accent),
                ] {
                    if paths.is_empty() {
                        continue;
                    }
                    let mut outline = PathBuilder::stroke(px(1.));
                    add_stroke_paths(&mut outline, &paths, view, bounds);
                    if let Ok(path) = outline.build() {
                        window.paint_path(path, rgb(color));
                    }
                }
                let hovered =
                    if self.gesture.is_none() && self.tool.is_selection() && !self.space_pan {
                        frame.hit(view.to_scene(window.mouse_position(), bounds), view.zoom)
                    } else {
                        None
                    };
                for (control, position) in frame
                    .controls(view.zoom)
                    .into_iter()
                    .filter(|_| !rotating || frame.root.is_some())
                {
                    let position = view.to_screen(position, bounds);
                    if control.is_path_point() {
                        if hovered == Some(control) {
                            let mut highlight: Hsla = rgb(palette.accent).into();
                            highlight.a = 0.4;
                            window.paint_quad(
                                fill(
                                    Bounds::new(
                                        position - point(px(10.), px(10.)),
                                        size(px(20.), px(20.)),
                                    ),
                                    highlight,
                                )
                                .corner_radii(px(10.)),
                            );
                        }
                        let radius = px(frame.point_radius(control));
                        let area = Bounds::new(
                            position - point(radius, radius),
                            size(radius * 2., radius * 2.),
                        );
                        let phantom = frame.phantom(control);
                        let mut fill_color: Hsla = rgb(if phantom {
                            palette.accent
                        } else {
                            palette.surface
                        })
                        .into();
                        fill_color.a = if phantom { 0.4 } else { 0.9 };
                        window.paint_quad(fill(area, fill_color).corner_radii(radius));
                        if !phantom {
                            window.paint_quad(
                                outline(area, rgb(palette.accent), BorderStyle::Solid)
                                    .corner_radii(radius),
                            );
                        }
                        continue;
                    }
                    let area = Bounds::new(position - point(px(4.), px(4.)), size(px(8.), px(8.)));
                    let radius = if control == selection::Control::Rotate {
                        px(4.)
                    } else {
                        px(2.)
                    };
                    window.paint_quad(fill(area, rgb(palette.surface)).corner_radii(radius));
                    window.paint_quad(
                        outline(area, rgb(palette.accent), BorderStyle::Solid).corner_radii(radius),
                    );
                }
            }
            if let Some(Gesture::DrawToShape(sketch)) = &self.gesture {
                if let Some(element) = sketch.preview(self) {
                    paint_element(&element, None, view, bounds, window, cx);
                }
                // The document background is independent of the UI theme.
                let paper = color(&scene.settings.background_color, 100);
                let dark = if paper.a == 0. {
                    theme::theme(cx).is_dark
                } else {
                    paper.l < 0.5
                };
                let mut ink: Hsla = rgb(if dark { 0xffffff } else { 0 }).into();
                ink.a = 0.2;
                paint_strokes(
                    std::slice::from_ref(&sketch.points),
                    view,
                    bounds,
                    (self.style.stroke_width * 0.65 * view.zoom).clamp(1.25, 4.) as f32,
                    ink,
                    window,
                );
            }
            if let Some(Gesture::Lasso { work, .. }) = &self.gesture
                && let Some(mesh) = work.mesh(view, bounds)
            {
                use crate::lasso_visual;
                let stroke: Hsla = rgb(lasso_visual::color(theme::theme(cx).is_dark)).into();
                let mut fill_color = stroke;
                fill_color.a = lasso_visual::FILL_ALPHA;
                window.paint_path(mesh.fill.clone(), fill_color);
                window.paint_path(mesh.stroke.clone(), stroke);
            }
            if let Some(Gesture::Marquee { start, current, .. }) = &self.gesture {
                let area = interaction::rectangle(*start, *current);
                window.paint_quad(outline(
                    Bounds::new(
                        view.to_screen([area.x, area.y], bounds),
                        size(
                            px((area.width * view.zoom) as f32),
                            px((area.height * view.zoom) as f32),
                        ),
                    ),
                    rgb(0x4c82f7),
                    BorderStyle::Solid,
                ));
            }
            let draft_opacity = self.draft_opacity();
            if let Some(edit) = &mut self.text
                && edit.markdown.is_none()
            {
                edit.paint(view, bounds, draft_opacity, window, cx);
                window.invalidate_character_coordinates();
            }
            self.paint_pointer_tools(canvas_hovered, window, cx);
            if canvas_hovered {
                self.paint_color_cursor(sample, window, cx);
            }
        });
    }

    pub(crate) fn panel_action(
        &mut self,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_text(window, cx);
        if self.text.is_some() {
            return;
        }
        self.cancel_gesture();
        window.focus(&self.focus, cx);
        if !self.editable() {
            return;
        }
        match action {
            "crop" => {
                self.clear_popup(cx);
                self.toggle_crop(cx);
            }
            "link" => self.edit_link(window, cx),
            "open-link" => self.open_link(cx),
            "save-link" => self.property_input.update(cx, |input, cx| input.submit(cx)),
            "remove-link" => {
                if let Some(Popup::Link(id)) = &self.popup {
                    let id = id.clone();
                    self.set_link(&id, "", cx);
                }
                self.dismiss_popup(window, cx);
            }
            "edit-points" => self.begin_path_edit(cx),
            "wrap-frame" => self.wrap_selection_in_frame(cx),
            "rename-frame" => self.edit_frame_name(window, cx),
            "save-frame-name" => self.property_input.update(cx, |input, cx| input.submit(cx)),
            "select-frame-children" | "remove-frame-children" => {
                self.frame_children_action(action == "remove-frame-children", cx);
            }
            "align-left"
            | "align-center"
            | "align-right"
            | "align-top"
            | "align-middle"
            | "align-bottom"
            | "distribute-horizontal"
            | "distribute-vertical" => {
                self.arrange(action, cx);
            }
            "group" | "ungroup" | "front" | "back" | "forward" | "backward" | "rotate-left"
            | "rotate-right" | "unbind" | "duplicate" | "delete" | "flip-horizontal"
            | "flip-vertical" | "reset-crop" => {
                self.arrange(action, cx);
            }
            "fit" => {
                self.fit();
                cx.notify();
            }
            "fit-selection" => {
                self.fit_selection();
                cx.notify();
            }
            "reset-zoom" => {
                self.viewport
                    .zoom_at(self.bounds.center(), self.bounds, 1. / self.viewport.zoom);
                cx.notify();
            }
            "zoom-in" | "zoom-out" => {
                self.zoom_canvas(if action == "zoom-in" {
                    ui::content_zoom::Zoom::In
                } else {
                    ui::content_zoom::Zoom::Out
                });
                cx.notify();
            }
            _ => {}
        }
    }

    pub(crate) fn fit(&mut self) {
        if let Some(g) = geometry::union(self.scene().elements.iter()) {
            self.fit_bounds(g);
        }
    }

    pub(crate) fn fit_selection(&mut self) {
        if let Some(g) = self.selection_bounds() {
            self.fit_bounds(g);
        }
    }

    fn fit_bounds(&mut self, g: Geometry) {
        self.viewport.zoom = (((f32::from(self.bounds.size.width) - 64.).max(1.) as f64
            / g.width.max(1.))
        .min((f32::from(self.bounds.size.height) - 64.).max(1.) as f64 / g.height.max(1.)))
        .clamp(0.1, 8.);
        self.viewport.offset = [
            f32::from(self.bounds.size.width) as f64 / 2.
                - (g.x + g.width / 2.) * self.viewport.zoom,
            f32::from(self.bounds.size.height) as f64 / 2.
                - (g.y + g.height / 2.) * self.viewport.zoom,
        ];
    }
}
