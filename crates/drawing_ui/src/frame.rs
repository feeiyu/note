//! Frame controls and decorations. A frame's title is not an editable scene label.
use super::*;
use drawing::{
    frame_link::{ClipboardFrame, FrameLink},
    frames, geometry, relations,
};

const TITLE_HEIGHT: f32 = 17.5;
const TITLE_GAP: f32 = 3.;
const BORDER_WIDTH: Pixels = px(2.);
pub(crate) const DRAG_HIGHLIGHT: u32 = 0x0076ff;

pub(crate) fn screen_bounds(
    frame: &Element,
    view: Viewport,
    canvas: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let g = &frame.geometry;
    Bounds::new(
        view.to_screen([g.x, g.y], canvas),
        size(
            px((g.width * view.zoom) as f32),
            px((g.height * view.zoom) as f32),
        ),
    )
}

fn title(frame: &Element) -> Option<&str> {
    let (ElementKind::Frame { name } | ElementKind::MagicFrame { name }) = &frame.kind else {
        return None;
    };
    name.as_deref().filter(|name| !name.trim().is_empty())
}

pub(crate) fn title_hit(frame: &Element, point: [f64; 2], zoom: f64) -> bool {
    let g = &frame.geometry;
    let above = (g.y - point[1]) * zoom;
    title(frame).is_some()
        && point[0] >= g.x
        && point[0] <= g.x + g.width
        && (f64::from(TITLE_GAP)..=f64::from(TITLE_GAP + TITLE_HEIGHT)).contains(&above)
}

fn paint_border(bounds: Bounds<Pixels>, width: Pixels, color: Hsla, window: &mut Window) {
    window.paint_quad(
        fill(bounds, rgba(0x00000000))
            .corner_radii(
                px(8.)
                    .min(bounds.size.width / 2.)
                    .min(bounds.size.height / 2.),
            )
            .border_widths(width)
            .border_color(color),
    );
}

pub(crate) fn paint_drag_highlight(
    frame: &Element,
    view: Viewport,
    canvas: Bounds<Pixels>,
    window: &mut Window,
) {
    paint_border(
        screen_bounds(frame, view, canvas),
        BORDER_WIDTH,
        rgb(DRAG_HIGHLIGHT).into(),
        window,
    );
}

pub(crate) fn paint(
    frame: &Element,
    view: Viewport,
    canvas: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let bounds = screen_bounds(frame, view, canvas);
    paint_border(
        bounds,
        BORDER_WIDTH * (view.zoom as f32).min(1.),
        render::color(&frame.style.stroke_color, frame.style.opacity),
        window,
    );
    let Some(value) = title(frame) else {
        return;
    };
    let value = value.replace(char::is_control, " ");
    let color = if theme::theme(cx).is_dark {
        0xb5b5b5
    } else {
        0x767676
    };
    let title = Bounds::new(
        bounds.origin - point(px(0.), px(TITLE_HEIGHT + TITLE_GAP)),
        size(bounds.size.width, px(TITLE_HEIGHT)),
    );
    window.with_content_mask(Some(ContentMask { bounds: title }), |window| {
        let line = render::shape(
            &value,
            drawing::FontFamily::Helvetica,
            14.,
            rgb(color).into(),
            window,
        );
        let _ = line.paint(
            title.origin,
            title.size.height,
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );
    });
}

impl DrawingEditor {
    pub(crate) fn drag_frame_target(&self, pointer: [f64; 2]) -> Option<&Element> {
        if !matches!(self.gesture, Some(Gesture::Move { .. })) || self.crop_edit.is_some() {
            return None;
        }
        let scene = self.preview.as_ref()?;
        let selected = self.visual_selection();
        let mut target = None;
        // Like Excalidraw, use the topmost frame under the pointer, unless
        // the drag includes a frame itself. This is only a paint hint.
        for frame in scene.elements.iter().rev().filter(|e| e.is_frame()) {
            if selected.contains(&frame.id) {
                return None;
            }
            if target.is_none() && geometry::contains(&frame.geometry, pointer) {
                target = Some(frame);
            }
        }
        target
    }

    pub(crate) fn single_frame(&self) -> Option<&Element> {
        let scene = self.document.scene();
        if self.selected.len() != 1 {
            return None;
        }
        frames::find(scene, self.selected.iter().next()?)
    }

    pub(crate) fn frame_clipboard(&self) -> Option<ClipboardFrame> {
        let frame = self.single_frame()?;
        let source = self
            .external
            .baseline
            .as_ref()
            .and_then(|_| FrameLink::for_file(self.path()?, frame.id.clone()));
        Some(ClipboardFrame::NoteFrame { source })
    }

    pub(crate) fn edit_frame_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Element {
            id,
            kind: ElementKind::Frame { name } | ElementKind::MagicFrame { name },
            ..
        }) = self.single_frame()
        else {
            return;
        };
        let id = id.clone();
        let value = name
            .as_deref()
            .unwrap_or_default()
            .replace(char::is_control, " ");
        self.clear_popup(cx);
        self.cancel_gesture();
        self.popup = Some(Popup::FrameName(id));
        self.popup_scroll.set_offset(point(px(0.), px(0.)));
        self.property_input.update(cx, |input, cx| {
            input.reset(property_input::InputMode::FrameName, &value, window, cx);
        });
        cx.notify();
    }

    pub(crate) fn rename_frame(&mut self, id: &str, value: &str, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        let mut scene = self.document.scene().clone();
        if let Some(Element {
            kind: ElementKind::Frame { name } | ElementKind::MagicFrame { name },
            ..
        }) = scene.elements.iter_mut().find(|e| e.id == id)
        {
            *name = (!value.is_empty()).then(|| value.to_owned());
            self.commit(scene, cx);
        }
    }

    pub(crate) fn wrap_selection_in_frame(&mut self, cx: &mut Context<Self>) {
        let mut scene = self.document.scene().clone();
        let selected = relations::selection(&scene, &self.selected);
        let elements = scene.elements.iter().filter(|e| selected.contains(&e.id));
        if elements.clone().any(Element::is_frame) {
            return;
        }
        let Some(mut bounds) = geometry::union(elements) else {
            return;
        };
        bounds.x -= 16.;
        bounds.y -= 16.;
        bounds.width += 32.;
        bounds.height += 32.;
        let id = new_id();
        scene.elements.push(frames::new(id.clone(), bounds));
        frames::set_members(&mut scene, &selected, Some(&id));
        if self.commit(scene, cx) {
            self.tool = Tool::Select;
            self.set_selection(HashSet::from([id]));
        }
    }

    pub(crate) fn frame_children_action(&mut self, remove: bool, cx: &mut Context<Self>) {
        let Some(frame) = self.single_frame() else {
            return;
        };
        let scene = self.document.scene();
        let children = frames::children(scene, &frame.id)
            .map(|e| e.id.clone())
            .collect();
        if remove {
            let mut scene = scene.clone();
            frames::set_members(&mut scene, &children, None);
            self.commit(scene, cx);
        } else {
            self.set_selection(children);
            cx.notify();
        }
    }
}
