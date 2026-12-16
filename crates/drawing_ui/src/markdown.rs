//! Host-supplied Markdown editing. The drawing crate never depends on `editor`.
//! Source snapshots are transport values, not a second editable text buffer.
use super::*;
use std::{
    cell::{RefCell, RefMut},
    collections::HashMap,
    rc::Rc,
};

pub trait MarkdownContent {
    fn view(&self) -> AnyView;
    fn set_editable(&self, editable: bool, cx: &mut App);
    fn set_zoom(&self, zoom: f64, cx: &mut App);
    fn set_paper_color(&self, color: u32, cx: &mut App);
    fn set_text_color(&self, color: u32, cx: &mut App);
    fn set_font_size(&self, font_size: f64, cx: &mut App);
    fn set_canvas_bounds(&self, bounds: Bounds<Pixels>, cx: &mut App);
    fn focus(&self, cx: &App) -> FocusHandle;
    /// The caret offset in the Markdown source, measured in UTF-8 bytes.
    fn caret_offset(&self, cx: &App) -> usize;
    fn restore_caret(&self, offset: usize, cx: &mut App);
    fn place_initial_caret(&self, position: Point<Pixels>, cx: &mut App);
    fn source(&self) -> String;
    fn composing(&self, cx: &App) -> bool;
    fn busy(&self, cx: &App) -> bool;
    fn status_summary(&self, cx: &App) -> Option<String>;
    fn has_preview_control(&self, position: Point<Pixels>, cx: &App) -> bool;
    fn click_preview_control(
        &self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<PreviewClick>;
    fn media_overlay(&self, cx: &App) -> Option<MediaOverlay>;
    fn dismiss_media_overlay(&self, cx: &mut App);
    fn height(&self, width: f64, window: &mut Window, cx: &mut App) -> f64;
    fn paint(&self, bounds: Bounds<Pixels>, zoom: f64, window: &mut Window, cx: &mut App);
}

pub enum PreviewClick {
    Handled,
    /// Updated source for a single drawing transaction, not an editor draft.
    TaskToggled(String),
    /// The clicked block was resolved in the preview. Run after entering the
    /// note, which clears the preview's hit-test layout.
    EditSource(Box<dyn FnOnce(&mut App)>),
}

pub struct MediaOverlay {
    pub view: AnyView,
    pub focus: FocusHandle,
}

pub struct MarkdownProvider(
    pub fn(&str, Option<PathBuf>, bool, &mut App) -> Rc<dyn MarkdownContent>,
);
impl Global for MarkdownProvider {}

pub(crate) fn enabled(cx: &App) -> bool {
    settings::get(cx).sticky_note_markdown && cx.has_global::<MarkdownProvider>()
}

fn paper_color(container: &Element, scene: &Scene, background: Option<&str>) -> u32 {
    let color = drawing::color::parse(sticky_note::background(
        background.unwrap_or(&container.style.background_color),
    ))
    .unwrap_or([255, 223, 107, 255]);
    let canvas = drawing::color::parse(&scene.settings.background_color).unwrap_or([255; 4]);
    let alpha = color[3] as f64 / 255. * container.style.opacity / 100.;
    (0..3).fold(0, |rgb, channel| {
        (rgb << 8)
            | (canvas[channel] as f64 * (1. - alpha) + color[channel] as f64 * alpha).round() as u32
    })
}

fn text_color(element: &Element, paper: u32, opacity: f64) -> u32 {
    let color = drawing::color::parse(sticky_note::ink(&element.style.stroke_color))
        .unwrap_or([30, 30, 30, 255]);
    let alpha = f64::from(color[3]) / 255. * opacity / 100.;
    (0..3).fold(0, |rgb, channel| {
        let background = (paper >> (16 - channel * 8)) & 0xff;
        (rgb << 8)
            | (f64::from(background) * (1. - alpha) + f64::from(color[channel]) * alpha).round()
                as u32
    })
}

/// Match GPUI's authored-length snapping (half pixels toward zero) before
/// either immediate canvas painting or mounting the interactive element.
fn screen_bounds(
    geometry: &Geometry,
    view: Viewport,
    canvas: Bounds<Pixels>,
    scale: f32,
) -> Bounds<Pixels> {
    let snap = |value: Pixels| {
        let device = f32::from(value) * scale;
        px(device.signum() * (device.abs() - 0.5).ceil() / scale)
    };
    let local = view.to_screen([geometry.x, geometry.y], canvas) - canvas.origin;
    Bounds::new(
        canvas.origin + point(snap(local.x), snap(local.y)),
        size(
            snap(px((geometry.width * view.zoom) as f32)),
            snap(px((geometry.height * view.zoom) as f32)),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::{Geometry, Viewport, screen_bounds};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn text_bounds_snap_like_the_mounted_editor_at_each_device_scale() {
        let geometry = Geometry {
            x: 10.5,
            y: -10.5,
            width: 100.5,
            height: 60.5,
        };
        let canvas = Bounds::new(point(px(40.), px(60.)), size(px(800.), px(600.)));
        let view = Viewport {
            offset: [0., 0.],
            zoom: 1.,
        };
        assert_eq!(
            screen_bounds(&geometry, view, canvas, 1.),
            Bounds::new(point(px(50.), px(50.)), size(px(100.), px(60.)))
        );
        assert_eq!(
            screen_bounds(&geometry, view, canvas, 2.),
            Bounds::new(point(px(50.5), px(49.5)), size(px(100.5), px(60.5)))
        );
    }
}

pub(crate) fn create(
    source: &str,
    path: Option<PathBuf>,
    editable: bool,
    cx: &mut App,
) -> Option<Rc<dyn MarkdownContent>> {
    let factory = cx.try_global::<MarkdownProvider>()?.0;
    Some(factory(source, path, editable, cx))
}

struct Entry {
    source: String,
    path: Option<PathBuf>,
    content: Rc<dyn MarkdownContent>,
    clip: Option<Bounds<Pixels>>,
}

impl Entry {
    fn has_control(&self, position: Point<Pixels>, cx: &App) -> bool {
        self.clip.is_some_and(|clip| clip.contains(&position))
            && self.content.has_preview_control(position, cx)
    }
}

/// Only visible labels are retained; previews and the canvas use the same painter.
#[derive(Clone, Default)]
pub(crate) struct Cache(Rc<RefCell<HashMap<String, Entry>>>);

pub(crate) fn sticky_notes<'a>(scene: &'a Scene, cx: &App) -> HashMap<&'a str, &'a Element> {
    if !enabled(cx) {
        return HashMap::new();
    }
    scene
        .elements
        .iter()
        .filter(|element| matches!(element.kind, ElementKind::StickyNote { .. }))
        .map(|element| (element.id.as_str(), element))
        .collect()
}

/// Shared scene and canvas coordinates for painting embedded Markdown.
pub(crate) struct PaintContext<'a> {
    pub scene: &'a Scene,
    pub sticky_notes: &'a HashMap<&'a str, &'a Element>,
    pub path: Option<&'a Path>,
    pub view: Viewport,
    pub bounds: Bounds<Pixels>,
}

impl Cache {
    pub fn retain(&self, visible: &HashSet<String>) {
        self.0.borrow_mut().retain(|id, _| visible.contains(id));
    }

    fn entry(
        &self,
        id: &str,
        source: &str,
        path: Option<&Path>,
        cx: &mut App,
    ) -> Option<RefMut<'_, Entry>> {
        let mut entries = self.0.borrow_mut();
        if entries
            .get(id)
            .is_none_or(|entry| entry.source != source || entry.path.as_deref() != path)
        {
            let path = path.map(Path::to_path_buf);
            let content = create(source, path.clone(), false, cx)?;
            entries.insert(
                id.to_owned(),
                Entry {
                    source: source.to_owned(),
                    path,
                    content,
                    clip: None,
                },
            );
        }
        Some(RefMut::map(entries, |entries| entries.get_mut(id).unwrap()))
    }

    /// Measure the rendered Markdown before label layout picks a minimum paper height.
    /// A resize preview may reuse the previous frame at the same width and font size.
    /// Commits must pass `None` to measure again with currently available media.
    pub fn measure_labels(
        &self,
        scene: &mut Scene,
        affected: &HashSet<String>,
        path: Option<&Path>,
        previous_preview: Option<&Scene>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for index in 0..scene.elements.len() {
            let label = &scene.elements[index];
            if !affected.contains(&label.id)
                && !label.container_id().is_some_and(|id| affected.contains(id))
            {
                continue;
            }
            let ElementKind::Text(text) = &label.kind else {
                continue;
            };
            let Some(note) = sticky_note::owner(label, scene) else {
                continue;
            };
            let width = drawing::relations::text_area(note).width;
            let font_size = text.options.base_font_size.unwrap_or(text.font_size);
            let measured = previous_preview
                .and_then(|previous| previous.elements.get(index))
                .filter(|old| {
                    old.id == label.id
                        && old.geometry.width == width
                        && matches!(&old.kind, ElementKind::Text(text) if text.font_size == font_size)
                });
            scene.elements[index].geometry.height = if let Some(old) = measured {
                old.geometry.height
            } else {
                let Some(entry) = self.entry(&label.id, &text.text, path, cx) else {
                    continue;
                };
                let content = entry.content.clone();
                drop(entry);
                content.set_font_size(font_size, cx);
                content.height(width, window, cx)
            };
        }
    }

    fn has_preview_control(&self, position: Point<Pixels>, cx: &App) -> bool {
        self.0
            .borrow()
            .values()
            .any(|entry| entry.has_control(position, cx))
    }

    fn preview_control_at(
        &self,
        label: &Element,
        path: Option<&Path>,
        position: Point<Pixels>,
        cx: &App,
    ) -> Option<Rc<dyn MarkdownContent>> {
        let ElementKind::Text(text) = &label.kind else {
            return None;
        };
        text.container_id.as_ref()?;
        let entries = self.0.borrow();
        let entry = entries.get(&label.id)?;
        (entry.path.as_deref() == path
            && entry.has_control(position, cx)
            && entry.source == text.text)
            .then(|| entry.content.clone())
    }

    pub fn begin_edit(
        &self,
        id: &str,
        source: &str,
        path: Option<PathBuf>,
        cx: &mut App,
    ) -> Option<Rc<dyn MarkdownContent>> {
        if let Some(entry) = self.0.borrow_mut().remove(id)
            && entry.source == source
            && entry.path == path
        {
            entry.content.set_editable(true, cx);
            return Some(entry.content);
        }
        create(source, path, true, cx)
    }

    pub fn end_edit(
        &self,
        id: String,
        path: Option<PathBuf>,
        content: Rc<dyn MarkdownContent>,
        cx: &mut App,
    ) {
        content.set_editable(false, cx);
        self.0.borrow_mut().insert(
            id,
            Entry {
                source: content.source(),
                path,
                content,
                clip: None,
            },
        );
    }

    pub fn paint(
        &self,
        element: &Element,
        context: PaintContext<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let PaintContext {
            scene,
            sticky_notes,
            path,
            view,
            bounds,
        } = context;
        let ElementKind::Text(text) = &element.kind else {
            return false;
        };
        let Some(container) = element.container_id().and_then(|id| sticky_notes.get(id)) else {
            return false;
        };
        let area = drawing::relations::text_area(container);
        let area = screen_bounds(&area, view, bounds, window.scale_factor());
        let clip = area
            .intersect(&bounds)
            .intersect(&window.content_mask().bounds);
        let Some(mut entry) = self.entry(&element.id, &text.text, path, cx) else {
            return false;
        };
        entry.clip = (!clip.is_empty()).then_some(clip);
        let content = entry.content.clone();
        drop(entry);
        let paper = paper_color(container, scene, None);
        content.set_text_color(text_color(element, paper, element.style.opacity), cx);
        content.set_font_size(text.options.base_font_size.unwrap_or(text.font_size), cx);
        content.set_paper_color(paper, cx);
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            content.paint(area, view.zoom, window, cx);
        });
        true
    }
}

impl DrawingEditor {
    pub(crate) fn markdown_preview_control_at(
        &self,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &App,
    ) -> Option<(&Element, Rc<dyn MarkdownContent>)> {
        if !self.sticky_markdown
            || !self.editable()
            || self.tool != Tool::Select
            || self.space_pan
            || modifiers.number_of_modifiers() != 0
            || self.gesture.is_some()
            || self.opacity.is_some()
            || !self.markdown.has_preview_control(position, cx)
        {
            return None;
        }
        let point = self.viewport.to_scene(position, self.bounds);
        let control_at = |element: &Element| {
            self.markdown
                .preview_control_at(element, self.path(), position, cx)
        };
        // Keep the canvas's stacking order, but use the actual button position
        // for screen-aligned Markdown on rotated paper.
        let label =
            self.selection_hit_with(point, false, |element| control_at(element).is_some())?;
        if self.show_selection_controls()
            && self
                .selection_frame()
                .is_some_and(|frame| frame.hit(point, self.viewport.zoom).is_some())
        {
            return None;
        }
        Some((
            sticky_note::owner(label, self.document.scene())?,
            control_at(label)?,
        ))
    }

    pub(crate) fn click_markdown_preview_control(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((note, content)) =
            self.markdown_preview_control_at(event.position, event.modifiers, cx)
        else {
            return false;
        };
        match content.click_preview_control(event.position, window, cx) {
            Some(PreviewClick::Handled) => {
                if content.media_overlay(cx).is_some() {
                    self.markdown_preview_inspector = Some(content);
                    cx.notify();
                }
            }
            Some(PreviewClick::TaskToggled(source)) => {
                let mut scene = self.document.scene().clone();
                let Some(ElementKind::Text(text)) = scene
                    .elements
                    .iter_mut()
                    .find(|e| e.container_id() == Some(note.id.as_str()))
                    .map(|e| &mut e.kind)
                else {
                    return false;
                };
                text.text = source;
                // Both states occupy the same checkbox cell. Only the plain
                // text projection needs rewrapping, not the paper geometry.
                render::wrap(text, drawing::relations::text_area(note).width, window);
                self.commit_prepared(scene, cx);
            }
            Some(PreviewClick::EditSource(open)) => {
                let point = self.viewport.to_scene(event.position, self.bounds);
                self.start_bound_text(note.clone(), point, cx);
                open(cx);
            }
            None => return false,
        }
        true
    }

    /// Workspace status for the active Markdown draft, not cached previews.
    pub fn status_summary(&self, cx: &App) -> Option<String> {
        self.text.as_ref()?.markdown.as_ref()?.status_summary(cx)
    }

    /// Use the host's modal layer, not the clipped editing surface.
    pub fn markdown_media_overlay(&self, cx: &App) -> Option<MediaOverlay> {
        self.text
            .as_ref()
            .and_then(|edit| edit.markdown.as_ref())
            .and_then(|content| content.media_overlay(cx))
            .or_else(|| self.markdown_preview_inspector.as_ref()?.media_overlay(cx))
    }

    /// A workspace-hosted viewer has already moved focus out of the canvas.
    /// Switching tabs must still finish its draft, just like any other edit.
    pub fn dismiss_markdown_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(content) = self.markdown_preview_inspector.take() {
            content.dismiss_media_overlay(cx);
        }
        if self.markdown_media_overlay(cx).is_some() {
            self.finish_text(window, cx);
        }
    }

    /// Mount the editor inside the note's text area, leaving the canvas usable.
    pub(crate) fn markdown_overlay(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let edit = self.text.as_ref()?;
        let content = edit.markdown.as_ref()?.clone();
        let container = self
            .document
            .scene()
            .elements
            .iter()
            .find(|element| Some(element.id.as_str()) == edit.element.container_id())?;
        let paper = paper_color(
            container,
            self.document.scene(),
            edit.sticky_background.as_deref(),
        );
        content.set_paper_color(paper, cx);
        let opacity = self.draft_opacity().unwrap_or(edit.element.style.opacity);
        content.set_text_color(text_color(&edit.element, paper, opacity), cx);
        if let ElementKind::Text(text) = &edit.element.kind {
            content.set_font_size(text.options.base_font_size.unwrap_or(text.font_size), cx);
        }
        // Text measurements describe content, not the viewport. Both preview
        // and editing use the paper's entire body, including after a resize.
        let area = drawing::relations::text_area(container);
        let area = screen_bounds(&area, self.viewport, self.bounds, window.scale_factor());
        let origin = area.origin - self.bounds.origin;
        let zoom = self.viewport.zoom;
        content.set_zoom(zoom, cx);
        content.set_canvas_bounds(self.bounds.intersect(&window.content_mask().bounds), cx);
        Some(
            div()
                .id("sticky-markdown-editor")
                .debug_selector(|| "sticky-markdown-editor".into())
                .absolute()
                .left(origin.x)
                .top(origin.y)
                .w(area.size.width)
                .h(area.size.height)
                // The canvas already paints the paper. Keep the editor
                // transparent so translucent paper is composited only once.
                .overflow_hidden()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(content.view())
                .into_any_element(),
        )
    }
}
