use super::selection::{Control, ResizeHandle, SelectionFrame};
use super::*;
use drawing::{frames, geometry, relations};
use std::sync::Arc;
use text::selection_endpoints;
use ui::content_zoom::{self, Zoom};

#[derive(Clone, Copy)]
pub enum CanvasCommand {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Deselect,
}

fn pan_cursor(dragging: bool) -> CursorStyle {
    if cfg!(target_os = "windows") {
        // GPUI's Windows backend renders OpenHand and ClosedHand as arrows.
        CursorStyle::PointingHand
    } else if dragging {
        CursorStyle::ClosedHand
    } else {
        CursorStyle::OpenHand
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    Select,
    Lasso,
    Hand,
    Rectangle,
    Ellipse,
    Diamond,
    Line,
    Arrow,
    FreeDraw,
    Text,
    StickyNote,
    Frame,
    DrawToShape,
    Eraser,
    Laser,
    Embeddable,
    Bucket,
}
impl Tool {
    pub const ALL: [Self; 17] = [
        Self::Hand,
        Self::Select,
        Self::Rectangle,
        Self::Diamond,
        Self::Ellipse,
        Self::Arrow,
        Self::Line,
        Self::FreeDraw,
        Self::Text,
        Self::StickyNote,
        Self::Eraser,
        Self::Frame,
        Self::Embeddable,
        Self::DrawToShape,
        Self::Laser,
        Self::Bucket,
        Self::Lasso,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Lasso => "lasso",
            Self::Hand => "hand",
            Self::Rectangle => "rectangle",
            Self::Ellipse => "ellipse",
            Self::Diamond => "diamond",
            Self::Line => "line",
            Self::Arrow => "arrow",
            Self::FreeDraw => "freedraw",
            Self::Text => "text",
            Self::StickyNote => "stickynote",
            Self::Frame => "frame",
            Self::DrawToShape => "draw-to-shape",
            Self::Eraser => "eraser",
            Self::Laser => "laser",
            Self::Embeddable => "embeddable",
            Self::Bucket => "bucket",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Select => i18n::t!("drawing.select"),
            Self::Lasso => i18n::t!("drawing.lasso"),
            Self::Hand => i18n::t!("drawing.hand"),
            Self::Rectangle => i18n::t!("drawing.rectangle"),
            Self::Ellipse => i18n::t!("drawing.ellipse"),
            Self::Diamond => i18n::t!("drawing.diamond"),
            Self::Line => i18n::t!("drawing.line"),
            Self::Arrow => i18n::t!("drawing.arrow"),
            Self::FreeDraw => i18n::t!("drawing.freedraw"),
            Self::Text => i18n::t!("drawing.text"),
            Self::StickyNote => i18n::t!("drawing.stickynote"),
            Self::Frame => i18n::t!("drawing.frame"),
            Self::DrawToShape => i18n::t!("drawing.draw_to_shape"),
            Self::Eraser => i18n::t!("drawing.eraser"),
            Self::Laser => i18n::t!("drawing.laser"),
            Self::Embeddable => i18n::t!("drawing.embeddable"),
            Self::Bucket => i18n::t!("drawing.bucket"),
        }
    }

    /// One registry drives badges, tooltips and keyboard routing.
    pub fn shortcut(self) -> Option<(&'static str, Option<&'static str>)> {
        Some(match self {
            Self::Hand => ("h", None),
            Self::Select => ("v", Some("1")),
            Self::Lasso => return None,
            Self::Rectangle => ("r", Some("2")),
            Self::Diamond => ("d", Some("3")),
            Self::Ellipse => ("o", Some("4")),
            Self::Arrow => ("a", Some("5")),
            Self::Line => ("l", Some("6")),
            Self::FreeDraw => ("p", Some("7")),
            Self::Text => ("t", Some("8")),
            Self::StickyNote => ("n", None),
            Self::Frame => ("f", None),
            Self::DrawToShape => ("shift-x", None),
            Self::Eraser => ("e", Some("0")),
            Self::Laser => ("k", None),
            Self::Embeddable => return None,
            Self::Bucket => ("b", None),
        })
    }

    pub fn from_shortcut(key: &str, shift: bool) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| {
            tool.shortcut()
                .is_some_and(|(letter, number)| match letter.strip_prefix("shift-") {
                    Some(letter) => shift && key.eq_ignore_ascii_case(letter),
                    None => !shift && (key == letter || number == Some(key)),
                })
        })
    }

    pub fn is_selection(self) -> bool {
        matches!(self, Self::Select | Self::Lasso)
    }

    pub fn icon(self) -> ui::Icon {
        match self {
            Self::Hand => ui::Icon::DrawingHand,
            Self::Select => ui::Icon::DrawingSelect,
            Self::Lasso => ui::Icon::DrawingLasso,
            Self::Rectangle => ui::Icon::DrawingRectangle,
            Self::Diamond => ui::Icon::DrawingDiamond,
            Self::Ellipse => ui::Icon::DrawingEllipse,
            Self::Arrow => ui::Icon::DrawingArrow,
            Self::Line => ui::Icon::DrawingLine,
            Self::FreeDraw => ui::Icon::Rename,
            Self::DrawToShape => ui::Icon::DrawingRecognize,
            Self::Text => ui::Icon::DrawingText,
            Self::StickyNote => ui::Icon::DrawingStickyNote,
            Self::Frame => ui::Icon::DrawingFrame,
            Self::Eraser => ui::Icon::DrawingEraser,
            Self::Laser => ui::Icon::DrawingLaser,
            Self::Embeddable => ui::Icon::DrawingEmbed,
            Self::Bucket => ui::Icon::DrawingBucket,
        }
    }
}

pub(crate) enum Gesture {
    DrawToShape(crate::draw_to_shape::Sketch),
    Pointer(pointer::Stroke),
    Bucket([f64; 2]),
    Flowchart(crate::flowchart::Draft),
    Lasso {
        points: Vec<[f64; 2]>,
        original: Arc<HashSet<String>>,
        additive: bool,
        work: Box<crate::lasso_work::Work>,
    },
    FreeDraw {
        id: String,
        points: Vec<[f64; 2]>,
    },
    Create {
        start: [f64; 2],
        id: String,
        start_binding: Option<drawing::PointBinding>,
    },
    Path(PathDraft),
    PathControl {
        id: String,
        control: Control,
    },
    Move {
        start: [f64; 2],
        copy: Option<Box<MoveCopy>>,
    },
    Resize {
        start: [f64; 2],
        frame: SelectionFrame,
        handle: ResizeHandle,
    },
    Rotate {
        start_angle: f64,
        frame: SelectionFrame,
    },
    Endpoint {
        id: String,
        start: bool,
    },
    Marquee {
        start: [f64; 2],
        current: [f64; 2],
        original: Arc<HashSet<String>>,
    },
    Pan {
        start: Point<Pixels>,
        offset: [f64; 2],
    },
    TextSelection {
        clicks: usize,
        seed: std::ops::Range<usize>,
    },
}

pub(crate) struct MoveCopy {
    scene: Scene,
    selection: HashSet<String>,
}

impl Gesture {
    pub(crate) fn moving(start: [f64; 2]) -> Self {
        Self::Move { start, copy: None }
    }
}

/// Confirmed vertices plus the current constrained tip are the draft authority.
/// The scene preview is derived from these values, including on commit.
pub(crate) struct PathDraft {
    id: String,
    points: Vec<[f64; 2]>,
    tip: [f64; 2],
    modifiers: Modifiers,
    start_binding: Option<drawing::PointBinding>,
}

impl PathDraft {
    pub(crate) fn tip(&self) -> [f64; 2] {
        self.tip
    }

    fn update(&mut self, point: [f64; 2], modifiers: gpui::Modifiers, confirm: bool) {
        let last = *self.points.last().unwrap();
        self.tip = path_tip(last, point, modifiers);
        self.modifiers = modifiers;
        if confirm
            && self.points.len() < drawing::linear::MAX_POINTS - 1
            && drawing::linear::distance(last, self.tip) > 1e-8
        {
            self.points.push(self.tip);
        }
    }

    fn vertices(&self) -> Vec<[f64; 2]> {
        let mut points = self.points.clone();
        if drawing::linear::distance(*points.last().unwrap(), self.tip) > 1e-8 {
            points.push(self.tip);
        }
        points
    }
}

pub(crate) fn rectangle(a: [f64; 2], b: [f64; 2]) -> Geometry {
    Geometry {
        x: a[0].min(b[0]),
        y: a[1].min(b[1]),
        width: (b[0] - a[0]).abs(),
        height: (b[1] - a[1]).abs(),
    }
}

/// Snap in 15-degree steps, retaining the dominant pointer axis. In particular,
/// nearly horizontal/vertical drags keep their x/y extent rather than length.
fn constrained_endpoint(start: [f64; 2], point: [f64; 2]) -> [f64; 2] {
    let dx = point[0] - start[0];
    let dy = point[1] - start[1];
    let step = std::f64::consts::PI / 12.;
    let angle = (dy.atan2(dx) / step).round() * step;
    let (sin, cos) = angle.sin_cos();
    let length = if cos.abs() >= sin.abs() {
        dx / cos
    } else {
        dy / sin
    };
    [start[0] + length * cos, start[1] + length * sin]
}

pub(crate) fn path_tip(start: [f64; 2], point: [f64; 2], modifiers: Modifiers) -> [f64; 2] {
    if modifiers.shift {
        constrained_endpoint(start, point)
    } else {
        point
    }
}

impl DrawingEditor {
    pub(crate) fn visual_selection(&self) -> &HashSet<String> {
        match &self.gesture {
            Some(Gesture::Move {
                copy: Some(copy), ..
            }) => &copy.selection,
            _ => &self.selected,
        }
    }

    fn new_path(
        &self,
        id: String,
        points: &[[f64; 2]],
        modifiers: Modifiers,
        start_binding: Option<drawing::PointBinding>,
    ) -> Element {
        let kind = if self.tool == Tool::Arrow {
            let binding = |p| {
                binding::suggest(
                    self.document.scene(),
                    p,
                    self.viewport.zoom,
                    self.arrow_type,
                    modifiers,
                )
                .map(|suggestion| suggestion.binding())
            };
            ElementKind::Arrow {
                points: Vec::new(),
                elbow: (self.arrow_type == drawing::ArrowType::Elbow).then(Default::default),
                heads: self.arrowheads,
                start_binding,
                end_binding: binding(*points.last().unwrap()),
            }
        } else {
            ElementKind::Line {
                points: Vec::new(),
                properties: Default::default(),
            }
        };
        let mut element =
            self.new_styled_element(id, rectangle(points[0], *points.last().unwrap()), kind);
        if self.tool == Tool::Arrow {
            element.style.background_color = "transparent".into();
            element.style.roundness =
                (self.arrow_type == drawing::ArrowType::Curved).then_some(drawing::Roundness {
                    kind: 2,
                    value: None,
                });
        }
        drawing::linear::set_vertices(&mut element, points);
        element
    }

    pub(crate) fn new_styled_element(
        &self,
        id: String,
        geometry: Geometry,
        kind: ElementKind,
    ) -> Element {
        // Preview and commit reuse the same ID, so the paper/ink never jumps
        // between drag frames. Persist the seed, rather than hashing on paint.
        let seed = id.bytes().fold(2_166_136_261_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
        });
        let mut element = Element::new(id, geometry, kind);
        element.style = self.style.clone();
        let rounded = match element.kind {
            ElementKind::Rectangle | ElementKind::Embeddable => self.rectangle_rounded,
            ElementKind::Diamond if self.tool == Tool::DrawToShape => self.rectangle_rounded,
            _ => self.style.roundness.is_some(),
        };
        element.style.roundness = drawing::Roundness::for_kind(&element.kind).filter(|_| rounded);
        element.metadata.seed = (seed & 0x7fff_ffff).max(1);
        element
    }

    fn path_scene(&self, draft: &PathDraft) -> Option<Scene> {
        let points = draft.vertices();
        if points.len() < 2 {
            return None;
        }
        let mut scene = self.document.scene().clone();
        scene.elements.push(self.new_path(
            draft.id.clone(),
            &points,
            draft.modifiers,
            draft.start_binding.clone(),
        ));
        relations::sync(&mut scene);
        Some(self.prepare_scene(scene))
    }

    fn update_path(&mut self, point: [f64; 2], modifiers: gpui::Modifiers, confirm: bool) {
        if let Some(Gesture::Path(draft)) = &mut self.gesture {
            draft.update(point, modifiers, confirm);
        }
        if let Some(Gesture::Path(draft)) = &self.gesture {
            self.preview = self.path_scene(draft);
        }
    }

    fn finish_path(&mut self, cx: &mut Context<Self>) {
        if let Some(Gesture::Path(draft)) = self.gesture.take() {
            if let Some(scene) = self.preview.take().or_else(|| self.path_scene(&draft)) {
                self.set_selection(HashSet::from([draft.id]));
                self.commit_prepared(scene, cx);
                self.finish_creation();
            }
            cx.notify();
        }
    }

    /// Hover and selection must agree, including labels and existing selection.
    pub(crate) fn selection_hit(
        &self,
        point: [f64; 2],
        allow_frame_interior: bool,
    ) -> Option<&Element> {
        self.selection_hit_with(point, allow_frame_interior, |_| false)
    }

    pub(crate) fn selection_hit_with(
        &self,
        point: [f64; 2],
        allow_frame_interior: bool,
        extra_hit: impl Fn(&Element) -> bool,
    ) -> Option<&Element> {
        let scene = self.document.scene();
        let labeled: HashSet<_> = scene
            .elements
            .iter()
            .filter_map(Element::container_id)
            .collect();
        let frames = frames::index(scene);
        scene.elements.iter().rev().find(|element| {
            if element
                .frame_id()
                .and_then(|id| frames.get(id))
                .is_some_and(|frame| !geometry::contains(&frame.geometry, point))
            {
                return false;
            }
            let selected = self.selected.contains(&element.id);
            extra_hit(element)
                || (element.is_frame() && frame::title_hit(element, point, self.viewport.zoom))
                || geometry::hit_with_interior(
                    element,
                    point,
                    5. / self.viewport.zoom,
                    (selected && (allow_frame_interior || !element.is_frame()))
                        || labeled.contains(element.id.as_str()),
                )
        })
    }

    pub(crate) fn canvas_cursor(&self, position: Point<Pixels>) -> CursorStyle {
        if !self.editable() {
            return CursorStyle::Arrow;
        }
        if self.picker.is_some() {
            return CursorStyle::Crosshair;
        }
        match &self.gesture {
            Some(Gesture::Pan { .. }) => return pan_cursor(true),
            Some(Gesture::Resize { frame, handle, .. }) => {
                return Control::Resize(*handle).cursor(frame.angle);
            }
            Some(Gesture::Rotate { .. }) => return CursorStyle::PointingHand,
            Some(
                Gesture::Lasso { .. }
                | Gesture::Move { .. }
                | Gesture::Endpoint { .. }
                | Gesture::PathControl { .. },
            ) => {
                return CursorStyle::Crosshair;
            }
            _ => {}
        }
        if self.space_pan || self.tool == Tool::Hand {
            return pan_cursor(false);
        }
        if self.show_selection_controls()
            && let Some(frame) = self.selection_frame()
            && let Some(control) = frame.hit(
                self.viewport.to_scene(position, self.bounds),
                self.viewport.zoom,
            )
        {
            return control.cursor(frame.angle);
        }
        if self.text.is_some() || self.tool == Tool::Text {
            return CursorStyle::IBeam;
        }
        if self.tool != Tool::Select {
            return CursorStyle::Crosshair;
        }
        let point = self.viewport.to_scene(position, self.bounds);
        if let Some(frame) = self.selection_frame()
            && let Some(control) = frame.hit(point, self.viewport.zoom)
        {
            return control.cursor(frame.angle);
        }
        if self.gesture.is_none()
            && (self.selection_hit(point, true).is_some() || self.multi_selection_contains(point))
        {
            // Use the same cursor when hovering a movable element as when dragging it.
            CursorStyle::Crosshair
        } else {
            CursorStyle::Arrow
        }
    }

    pub(crate) fn cancel_gesture(&mut self) {
        self.picker = None;
        self.pending_resize = None;
        if let Some(Gesture::Marquee { original, .. } | Gesture::Lasso { original, .. }) =
            self.gesture.take()
        {
            self.set_selection(Arc::unwrap_or_clone(original));
        }
        self.opacity = None;
        self.preview = None;
    }

    pub(crate) fn binding_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.color_modifiers(event.modifiers, cx) {
            return;
        }
        self.finish_flowchart(event.modifiers, cx);
        // A stationary pointer must not leave a blue snap marker or a binding
        // preview behind when Alt/Shift changes.
        if matches!(
            self.gesture,
            Some(
                Gesture::Create { .. }
                    | Gesture::Path(_)
                    | Gesture::Endpoint { .. }
                    | Gesture::Marquee { .. }
                    | Gesture::Lasso { .. }
            )
        ) || (event.modifiers.alt && matches!(self.gesture, Some(Gesture::Move { .. })))
        {
            self.mouse_move(
                &MouseMoveEvent {
                    position: window.mouse_position(),
                    modifiers: event.modifiers,
                    ..Default::default()
                },
                window,
                cx,
            );
        } else {
            cx.notify();
        }
    }

    pub(crate) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable() || !matches!(event.button, MouseButton::Left | MouseButton::Middle) {
            return;
        }
        window.focus(&self.focus, cx);
        cx.stop_propagation();
        if self.color_mouse_down(event, cx) {
            return;
        }
        if event.button == MouseButton::Middle || self.tool == Tool::Hand || self.space_pan {
            if matches!(
                self.gesture,
                Some(
                    Gesture::DrawToShape(_)
                        | Gesture::FreeDraw { .. }
                        | Gesture::Move { .. }
                        | Gesture::Lasso { .. }
                )
            ) {
                self.cancel_gesture();
            }
            self.gesture = Some(Gesture::Pan {
                start: event.position,
                offset: self.viewport.offset,
            });
            cx.notify();
            return;
        }
        if let Some(edit) = &mut self.text {
            let clicks = event.click_count;
            if let Some(range) = edit.pointer_range(event.position, clicks, false) {
                edit.finish_composition();
                let seed = if event.modifiers.shift {
                    edit.anchor..edit.anchor
                } else {
                    range.clone()
                };
                (edit.anchor, edit.cursor) = selection_endpoints(&seed, &range);
                self.gesture = Some(Gesture::TextSelection { clicks, seed });
                cx.notify();
                return;
            }
            self.finish_text(window, cx);
            if self.text.is_some() {
                return;
            }
        }
        if event.button == MouseButton::Left
            && self.click_markdown_preview_control(event, window, cx)
        {
            return;
        }
        let point = self.viewport.to_scene(event.position, self.bounds);
        if matches!(self.gesture, Some(Gesture::Path(_))) {
            self.update_path(point, event.modifiers, event.click_count != 2);
            if event.click_count == 2 {
                self.finish_path(cx);
            }
            cx.notify();
            return;
        }
        // Resolve a missed release before the next press starts another sketch.
        self.finish_draw_to_shape(cx);
        self.cancel_gesture();
        if self.tool == Tool::DrawToShape && event.click_count != 2 {
            self.set_selection(HashSet::new());
            self.gesture = Some(Gesture::DrawToShape(crate::draw_to_shape::Sketch::new(
                point,
            )));
            cx.notify();
            return;
        }
        if matches!(self.tool, Tool::Eraser | Tool::Laser) {
            self.begin_pointer_stroke(point, cx);
            return;
        }
        // A selected frame can be dragged by its body, without intercepting
        // double-click editing or Shift selection of its members.
        let allow_frame_interior =
            self.tool.is_selection() && event.click_count != 2 && !event.modifiers.shift;
        let hit = self.selection_hit(point, allow_frame_interior).cloned();
        if self.begin_lasso(event, point, hit.as_ref()) {
            cx.notify();
            return;
        }
        if self.crop_edit.is_some() {
            if let Some(frame) = self.selection_frame()
                && let Some(Control::Resize(handle)) = frame.hit(point, self.viewport.zoom)
            {
                self.gesture = Some(Gesture::Resize {
                    start: point,
                    frame,
                    handle,
                });
                cx.notify();
                return;
            }
            if hit
                .as_ref()
                .is_some_and(|e| self.crop_edit.as_ref().is_some_and(|(id, _)| e.id == *id))
            {
                self.gesture = Some(Gesture::moving(point));
                return;
            }
            self.crop_edit = None;
        }
        if self.tool == Tool::Select
            && event.click_count == 2
            && let Some(frame) = hit.as_ref().filter(|e| e.is_frame())
        {
            self.set_selection(HashSet::from([frame.id.clone()]));
            self.edit_frame_name(window, cx);
            return;
        }
        if self.tool == Tool::Select
            && event.click_count == 2
            && let Some(embed) = hit
                .as_ref()
                .filter(|e| matches!(e.kind, ElementKind::Embeddable))
        {
            self.set_selection(HashSet::from([embed.id.clone()]));
            self.edit_link(window, cx);
            return;
        }
        if self.tool == Tool::Select
            && event.click_count == 2
            && let Some(image) = hit
                .as_ref()
                .filter(|e| matches!(e.kind, ElementKind::Image(_)))
        {
            self.set_selection(HashSet::from([image.id.clone()]));
            self.toggle_crop(cx);
            return;
        }
        if self.tool == Tool::Select
            && event.click_count == 2
            && let Some(line) = hit
                .as_ref()
                .filter(|e| matches!(e.kind, ElementKind::Line { .. }))
        {
            self.set_selection(relations::selection(
                self.document.scene(),
                &HashSet::from([line.id.clone()]),
            ));
            self.begin_path_edit(cx);
            return;
        }
        let text_target = self
            .document
            .scene()
            .elements
            .iter()
            .rev()
            .find(|e| {
                e.is_text_container()
                    && e.frame_id()
                        .and_then(|id| frames::find(self.document.scene(), id))
                        .is_none_or(|frame| geometry::contains(&frame.geometry, point))
                    && geometry::hit_with_interior(e, point, 5. / self.viewport.zoom, true)
            })
            .cloned();
        if self.tool == Tool::DrawToShape && event.modifiers.alt {
            self.start_text(None, point, cx);
        } else if matches!(self.tool, Tool::Text | Tool::DrawToShape)
            || (self.tool == Tool::Select
                && event.click_count == 2
                && (text_target.is_some()
                    || hit.is_none()
                    || hit
                        .as_ref()
                        .is_some_and(|e| matches!(e.kind, ElementKind::Text(_)))))
        {
            let existing = hit.filter(|e| matches!(e.kind, ElementKind::Text(_)));
            if let Some(target) = existing.or(text_target) {
                self.edit_text_target(
                    target,
                    point,
                    (event.click_count == 2).then_some(event.position),
                    cx,
                );
            } else {
                self.start_text(None, point, cx);
            }
        } else if self.tool.is_selection() {
            if let Some(frame) = self.selection_frame()
                && let Some(control) = frame.hit(point, self.viewport.zoom)
            {
                if event.modifiers.alt
                    && matches!(control, Control::Vertex(_) | Control::Segment(_))
                {
                    let mut scene = self.document.scene().clone();
                    if let Some(e) = scene
                        .elements
                        .iter_mut()
                        .find(|e| Some(&e.id) == frame.root.as_ref())
                    {
                        match control {
                            Control::Vertex(index) => {
                                let mut points = drawing::linear::vertices(e);
                                let polygon = drawing::linear::is_polygon(e);
                                if polygon && points.len() <= 4 {
                                    return;
                                }
                                points.remove(index);
                                if polygon && index == 0 {
                                    *points.last_mut().unwrap() = points[0];
                                }
                                drawing::linear::set_vertices(e, &points);
                            }
                            Control::Segment(index) => {
                                if let ElementKind::Arrow {
                                    elbow: Some(routing),
                                    ..
                                } = &mut e.kind
                                    && let Some(segments) = &mut routing.fixed_segments
                                {
                                    segments.retain(|s| s.index != index);
                                }
                                let ends = drawing::linear::endpoints(e).unwrap();
                                drawing::linear::route_elbow(e, ends, [None, None], true);
                            }
                            _ => {}
                        }
                    }
                    relations::sync(&mut scene);
                    self.commit(scene, cx);
                    return;
                }
                self.gesture = Some(match control {
                    Control::Resize(handle) => Gesture::Resize {
                        start: point,
                        frame,
                        handle,
                    },
                    Control::Rotate => Gesture::Rotate {
                        start_angle: frame.pointer_angle(point),
                        frame,
                    },
                    Control::Endpoint(start) => Gesture::Endpoint {
                        id: frame.root.expect("endpoint controls have one linear root"),
                        start,
                    },
                    control @ (Control::Vertex(_)
                    | Control::Insert(_)
                    | Control::Segment(_)
                    | Control::Label) => Gesture::PathControl {
                        id: frame.root.expect("path controls have one linear root"),
                        control,
                    },
                });
                cx.notify();
                return;
            }
            // Lasso leaves only the existing selection to drag here.
            if self.tool == Tool::Lasso
                || (!event.modifiers.shift && self.multi_selection_contains(point))
            {
                self.gesture = Some(Gesture::moving(point));
            } else if let Some(element) = hit {
                let hit_selection = relations::selection(
                    self.document.scene(),
                    &HashSet::from([element.id.clone()]),
                );
                let mut selected = self.selected.clone();
                if event.modifiers.shift {
                    if hit_selection.iter().all(|id| selected.contains(id)) {
                        selected.retain(|id| !hit_selection.contains(id));
                    } else {
                        selected.extend(hit_selection);
                    }
                } else if !selected.contains(&element.id) {
                    selected = hit_selection;
                }
                self.set_selection(selected);
                if self.selected.contains(&element.id) {
                    self.gesture = Some(Gesture::moving(point));
                }
            } else {
                let original = self.selected.clone();
                if !event.modifiers.shift {
                    self.set_selection(HashSet::new());
                }
                self.gesture = Some(Gesture::Marquee {
                    start: point,
                    current: point,
                    original: original.into(),
                });
            }
        } else if self.tool == Tool::FreeDraw {
            self.gesture = Some(Gesture::FreeDraw {
                id: new_id(),
                points: vec![point],
            });
            self.update_freehand(point, true);
        } else {
            // The initial press owns the start binding. Later modifier changes
            // belong to the moving tip, including during click-created paths.
            let start_binding = if self.tool == Tool::Arrow {
                binding::suggest(
                    self.document.scene(),
                    point,
                    self.viewport.zoom,
                    self.arrow_type,
                    event.modifiers,
                )
                .map(|suggestion| suggestion.binding())
            } else {
                None
            };
            self.gesture = Some(Gesture::Create {
                start: point,
                id: new_id(),
                start_binding,
            });
        }
        cx.notify();
    }

    fn resizing_sticky(&self) -> bool {
        let Some(Gesture::Resize { frame, .. }) = &self.gesture else {
            return false;
        };
        frame.root.as_ref().is_some_and(|id| {
            self.document
                .scene()
                .elements
                .iter()
                .any(|e| &e.id == id && matches!(e.kind, ElementKind::StickyNote { .. }))
        })
    }

    pub(crate) fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.resizing_sticky() {
            let scheduled = self.pending_resize.replace(event.clone()).is_some();
            if !scheduled {
                let editor = cx.weak_entity();
                window.on_next_frame(move |window, cx| {
                    let _ = editor.update(cx, |editor, cx| {
                        if let Some(event) = editor.pending_resize.take()
                            && matches!(editor.gesture, Some(Gesture::Resize { .. }))
                        {
                            editor.process_mouse_move(&event, window, cx, false);
                        }
                    });
                });
            }
            return;
        }
        self.process_mouse_move(event, window, cx, true);
    }

    fn process_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
        precise_resize: bool,
    ) {
        let point = self.viewport.to_scene(event.position, self.bounds);
        if matches!(self.gesture, Some(Gesture::Pointer(_))) {
            self.update_pointer_stroke(point, event.modifiers.alt, cx);
            cx.notify();
            return;
        }
        if self.picker.is_some() || matches!(self.gesture, Some(Gesture::Bucket(_))) {
            cx.notify();
            return;
        }
        if matches!(self.gesture, Some(Gesture::Flowchart(_))) {
            return;
        }
        if self.move_lasso(point, event.modifiers, cx) {
            return;
        }
        if let Some(Gesture::DrawToShape(sketch)) = &mut self.gesture {
            if sketch.sample(point, self.viewport.zoom, false) {
                cx.notify();
            }
            return;
        }
        if matches!(self.gesture, Some(Gesture::FreeDraw { .. })) {
            self.update_freehand(point, false);
            cx.notify();
            return;
        }
        if matches!(self.gesture, Some(Gesture::Path(_))) {
            self.update_path(point, event.modifiers, false);
            cx.notify();
            return;
        }
        let Some(gesture) = &mut self.gesture else {
            // Cursor requests are resolved while painting the canvas hitbox.
            cx.notify();
            return;
        };
        match gesture {
            Gesture::Pan { start, offset } => {
                self.viewport.offset = [
                    offset[0] + f32::from(event.position.x - start.x) as f64,
                    offset[1] + f32::from(event.position.y - start.y) as f64,
                ];
                cx.notify();
                return;
            }
            Gesture::TextSelection { clicks, seed } => {
                if let Some(edit) = &mut self.text
                    && let Some(range) = edit.pointer_range(event.position, *clicks, true)
                {
                    (edit.anchor, edit.cursor) = selection_endpoints(seed, &range);
                }
                cx.notify();
                return;
            }
            Gesture::Marquee {
                start,
                current,
                original,
            } => {
                *current = point;
                let area = rectangle(*start, point);
                let mut selected = if event.modifiers.shift {
                    original.as_ref().clone()
                } else {
                    HashSet::new()
                };
                let scene = self.document.scene();
                for e in &scene.elements {
                    let b = geometry::bounds(e);
                    if b.x >= area.x
                        && b.y >= area.y
                        && b.x + b.width <= area.x + area.width
                        && b.y + b.height <= area.y + area.height
                    {
                        selected.insert(e.id.clone());
                    }
                }
                self.set_selection(relations::selection(scene, &selected));
                cx.notify();
                return;
            }
            _ => {}
        }
        // Start the copy only after a drag, not on Alt-click. Keep its IDs
        // stable through the preview and latch the copy until mouse-up.
        if self.crop_edit.is_none()
            && let Some(Gesture::Move { start, copy }) = &mut self.gesture
        {
            let offset = [point[0] - start[0], point[1] - start[1]];
            if copy.is_none()
                && event.modifiers.alt
                && !event.modifiers.control
                && !event.modifiers.platform
                && offset[0].hypot(offset[1]) * self.viewport.zoom >= 2.
            {
                let source = relations::extract(self.document.scene(), &self.selected);
                if !source.elements.is_empty() {
                    let scene = relations::duplicate_with_offset(&source, [0., 0.], new_id);
                    let selection = scene
                        .elements
                        .iter()
                        .filter(|e| e.frame_id().is_none())
                        .map(|e| e.id.clone())
                        .collect();
                    *copy = Some(Box::new(MoveCopy { scene, selection }));
                }
            }
            if let Some(copy) = copy {
                let mut copied = copy.scene.clone();
                for element in &mut copied.elements {
                    geometry::transform(element, [0., 0.], [1., 1.], offset);
                }
                relations::sync(&mut copied);
                let mut scene = self.document.scene().clone();
                scene.elements.extend(copied.elements);
                scene.files.extend(copied.files);
                self.preview = Some(self.prepare_scene(scene));
                cx.notify();
                return;
            }
            if offset == [0., 0.] {
                self.preview = None;
                cx.notify();
                return;
            }
        }
        // Viewport, text selection and marquee gestures never copy scene data.
        let mut scene = self.document.scene().clone();
        let gesture = self.gesture.as_ref().unwrap();
        match gesture {
            Gesture::Pan { .. }
            | Gesture::Pointer(_)
            | Gesture::Bucket(_)
            | Gesture::Flowchart(_)
            | Gesture::Lasso { .. }
            | Gesture::TextSelection { .. }
            | Gesture::Marquee { .. }
            | Gesture::DrawToShape(_)
            | Gesture::FreeDraw { .. }
            | Gesture::Path(_) => {
                unreachable!()
            }
            Gesture::Create {
                start,
                id,
                start_binding,
            } => {
                let point = if matches!(self.tool, Tool::Line | Tool::Arrow) {
                    path_tip(*start, point, event.modifiers)
                } else {
                    point
                };
                let mut geometry = rectangle(*start, point);
                if event.modifiers.shift && !matches!(self.tool, Tool::Line | Tool::Arrow) {
                    let side = geometry.width.max(geometry.height);
                    geometry = rectangle(
                        *start,
                        [
                            start[0] + (point[0] - start[0]).signum() * side,
                            start[1] + (point[1] - start[1]).signum() * side,
                        ],
                    );
                }
                let extent = if matches!(self.tool, Tool::Frame | Tool::Embeddable) {
                    geometry.width.min(geometry.height)
                } else {
                    geometry.width.hypot(geometry.height)
                };
                if extent < 2. / self.viewport.zoom {
                    self.preview = None;
                    cx.notify();
                    return;
                }
                let element = if matches!(self.tool, Tool::Line | Tool::Arrow) {
                    self.new_path(
                        id.clone(),
                        &[*start, point],
                        event.modifiers,
                        start_binding.clone(),
                    )
                } else {
                    let kind = match self.tool {
                        Tool::Rectangle => ElementKind::Rectangle,
                        Tool::Ellipse => ElementKind::Ellipse,
                        Tool::Diamond => ElementKind::Diamond,
                        Tool::StickyNote => ElementKind::sticky_note(geometry.height.max(75.)),
                        Tool::Frame => ElementKind::Frame { name: None },
                        Tool::Embeddable => ElementKind::Embeddable,
                        _ => return,
                    };
                    geometry.width = geometry.width.max(1.);
                    geometry.height = geometry.height.max(1.);
                    let mut element = if self.tool == Tool::Frame {
                        frames::new(id.clone(), geometry)
                    } else {
                        self.new_styled_element(id.clone(), geometry, kind)
                    };
                    if self.tool == Tool::StickyNote {
                        super::sticky_note::prepare(&mut element);
                    }
                    element
                };
                scene.elements.push(element);
            }
            Gesture::Move { start, .. } => {
                if let Some((id, _)) = &self.crop_edit {
                    if let Some(element) = scene.elements.iter_mut().find(|e| &e.id == id) {
                        let center = geometry::center(element);
                        let a = geometry::rotate_point(*start, center, -element.angle);
                        let b = geometry::rotate_point(point, center, -element.angle);
                        drawing::images::pan_crop(element, [b[0] - a[0], b[1] - a[1]]);
                    }
                } else {
                    relations::transform_roots(
                        &mut scene,
                        &self.selected,
                        [0., 0.],
                        [1., 1.],
                        [point[0] - start[0], point[1] - start[1]],
                    );
                }
            }
            Gesture::PathControl { id, control } => {
                if *control == Control::Label {
                    if let Some(arrow) = scene.elements.iter().find(|e| e.id == *id) {
                        let fraction = drawing::linear::nearest_fraction(arrow, point);
                        if let Some(label) = scene
                            .elements
                            .iter_mut()
                            .find(|e| e.container_id() == Some(id.as_str()))
                            && let ElementKind::Text(text) = &mut label.kind
                        {
                            text.label_position = Some(fraction);
                        }
                    }
                } else if let Some(e) = scene.elements.iter_mut().find(|e| e.id == *id) {
                    match *control {
                        Control::Segment(index) => drawing::linear::move_segment(e, index, point),
                        Control::Vertex(index) | Control::Insert(index) => {
                            let mut points = drawing::linear::vertices(e);
                            if matches!(control, Control::Insert(_)) {
                                if points.len() >= drawing::linear::point_limit(e) {
                                    return;
                                }
                                points.insert(index, point);
                            } else {
                                points[index] = point;
                                if drawing::linear::is_polygon(e) && index == 0 {
                                    *points.last_mut().unwrap() = point;
                                }
                            }
                            drawing::linear::set_vertices(e, &points);
                        }
                        _ => {}
                    }
                }
            }
            Gesture::Endpoint { id, start } => {
                if let Some(index) = scene.elements.iter().position(|e| e.id == *id)
                    && let Some(old) = drawing::linear::endpoints(&scene.elements[index])
                {
                    let point = path_tip(old[usize::from(*start)], point, event.modifiers);
                    let binding = binding::suggest(
                        &scene,
                        point,
                        self.viewport.zoom,
                        scene.elements[index].arrow_type(),
                        event.modifiers,
                    )
                    .map(|suggestion| suggestion.binding());
                    let e = &mut scene.elements[index];
                    if let ElementKind::Arrow {
                        start_binding,
                        end_binding,
                        ..
                    } = &mut e.kind
                    {
                        if *start {
                            *start_binding = binding;
                        } else {
                            *end_binding = binding;
                        }
                    }
                    geometry::set_endpoints(
                        e,
                        if *start { point } else { old[0] },
                        if *start { old[1] } else { point },
                    );
                }
            }
            Gesture::Resize {
                start,
                frame,
                handle,
            } => {
                if let Some((id, natural)) = &self.crop_edit {
                    if let Some(element) = scene.elements.iter_mut().find(|e| &e.id == id) {
                        let center = geometry::center(element);
                        let a = geometry::rotate_point(*start, center, -element.angle);
                        let b = geometry::rotate_point(point, center, -element.angle);
                        drawing::images::crop(
                            element,
                            *natural,
                            handle.direction(),
                            [b[0] - a[0], b[1] - a[1]],
                        );
                    }
                } else {
                    frame.resize(
                        &mut scene,
                        &self.selected,
                        *handle,
                        *start,
                        point,
                        event.modifiers.shift,
                    );
                }
                let note_bounds: Vec<_> = scene
                    .elements
                    .iter()
                    .filter(|e| {
                        self.selected.contains(&e.id)
                            && matches!(e.kind, ElementKind::StickyNote { .. })
                    })
                    .map(|e| (e.id.clone(), e.geometry.height))
                    .collect();
                if precise_resize || !super::sticky_note::scale_preview(&mut scene, frame, *handle)
                {
                    if self.sticky_markdown {
                        self.markdown.measure_labels(
                            &mut scene,
                            &self.selected,
                            self.path.as_deref(),
                            if precise_resize {
                                None
                            } else {
                                self.preview.as_ref()
                            },
                            window,
                            cx,
                        );
                    }
                    render::layout_labels(&mut scene, &self.selected, self.sticky_markdown, window);
                }
                // Reflow can change the requested height. Keep the resize
                // gesture's opposite edge fixed, in the paper's local axes.
                let direction = handle.direction();
                let anchor = if direction[1] < 0. {
                    1.
                } else if direction[1] == 0. && event.modifiers.shift {
                    0.5
                } else {
                    0.
                };
                for (id, height) in note_bounds {
                    if let Some(note) = scene.elements.iter_mut().find(|e| e.id == id) {
                        let delta = height - note.geometry.height;
                        // Shift the rotated center, then go back to the unrotated origin.
                        let offset = geometry::rotate_point(
                            [0., (anchor - 0.5) * delta],
                            [0., 0.],
                            note.angle,
                        );
                        note.geometry.x += offset[0];
                        note.geometry.y += offset[1] + delta / 2.;
                    }
                }
            }
            Gesture::Rotate { start_angle, frame } => {
                let mut angle = frame.pointer_angle(point) - *start_angle;
                if event.modifiers.shift {
                    let step = std::f64::consts::PI / 12.;
                    angle = ((frame.angle + angle) / step).round() * step - frame.angle;
                }
                relations::rotate_roots(&mut scene, &self.selected, frame.center(), angle);
            }
        }
        relations::sync(&mut scene);
        self.preview = Some(self.prepare_scene(scene));
        cx.notify();
    }

    fn update_freehand(&mut self, point: [f64; 2], final_sample: bool) {
        let Some(Gesture::FreeDraw { id, points }) = &mut self.gesture else {
            return;
        };
        let last = *points.last().unwrap();
        let distance = (point[0] - last[0]).hypot(point[1] - last[1]);
        if distance > 0. && (final_sample || distance >= 1. / self.viewport.zoom) {
            if points.len() < drawing::freehand::MAX_POINTS {
                points.push(point);
            } else {
                // Keep the release position without growing an unbounded gesture.
                *points.last_mut().unwrap() = point;
            }
        }
        let mut element = drawing::freehand::element(id.clone(), points);
        element.style = self.style.clone();
        element.style.roundness = None;
        element.style.roughness = 0.;
        element.style.stroke_style = drawing::StrokeStyle::Solid;
        let mut scene = self.document.scene().clone();
        scene.elements.push(element);
        self.preview = Some(self.prepare_scene(scene));
    }

    pub(crate) fn mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.gesture, Some(Gesture::Pointer(_))) {
            if event.button == MouseButton::Left {
                self.finish_pointer_stroke(event, cx);
            }
            return;
        }
        if self.color_mouse_up(event, window, cx) {
            return;
        }
        let moving = matches!(self.gesture, Some(Gesture::Move { .. }));
        if moving && event.button != MouseButton::Left {
            return;
        }
        let copying = matches!(self.gesture, Some(Gesture::Move { copy: Some(_), .. }));
        let creating_box = matches!(self.tool, Tool::Frame | Tool::Embeddable)
            && matches!(self.gesture, Some(Gesture::Create { .. }));
        if self.resizing_sticky() || copying || creating_box {
            // Flush the release position even if its final move was not observed.
            self.pending_resize = None;
            self.process_mouse_move(
                &MouseMoveEvent {
                    position: event.position,
                    modifiers: event.modifiers,
                    pressed_button: Some(event.button),
                },
                window,
                cx,
                true,
            );
        }
        if matches!(self.gesture, Some(Gesture::Flowchart(_))) {
            return;
        }
        if let Some(Gesture::DrawToShape(sketch)) = &mut self.gesture {
            if event.button == MouseButton::Left {
                sketch.sample(
                    self.viewport.to_scene(event.position, self.bounds),
                    self.viewport.zoom,
                    true,
                );
                self.finish_draw_to_shape(cx);
            }
            return;
        }
        if self.finish_lasso(event, cx) {
            return;
        }
        if matches!(self.gesture, Some(Gesture::FreeDraw { .. })) {
            if event.button != MouseButton::Left {
                return;
            }
            self.update_freehand(self.viewport.to_scene(event.position, self.bounds), true);
            self.gesture = None;
            if let Some(scene) = self.preview.take() {
                self.commit_prepared(scene, cx);
            }
            // Like Excalidraw, keep the pen active for the next stroke.
            cx.notify();
            return;
        }
        if matches!(self.gesture, Some(Gesture::Path(_))) {
            return;
        }
        if moving {
            let Some(Gesture::Move { copy, .. }) = self.gesture.take() else {
                unreachable!()
            };
            if let Some(scene) = self.preview.take()
                && self.commit_prepared(scene, cx)
                && let Some(copy) = copy
            {
                self.set_selection(copy.selection);
            }
            cx.notify();
            return;
        }
        if self.preview.is_none()
            && matches!(self.tool, Tool::Line | Tool::Arrow)
            && (self.tool == Tool::Line || self.arrow_type != drawing::ArrowType::Elbow)
            && let Some(Gesture::Create {
                start,
                id,
                start_binding,
            }) = &self.gesture
        {
            self.gesture = Some(Gesture::Path(PathDraft {
                points: vec![*start],
                tip: *start,
                modifiers: event.modifiers,
                id: id.clone(),
                start_binding: start_binding.clone(),
            }));
            cx.notify();
            return;
        }
        let embed = self.tool == Tool::Embeddable;
        if embed
            && self.preview.is_none()
            && let Some(Gesture::Create { start, id, .. }) = &self.gesture
        {
            let element = self.new_styled_element(
                id.clone(),
                embeddable::default_geometry(*start),
                ElementKind::Embeddable,
            );
            let mut scene = self.document.scene().clone();
            scene.elements.push(element);
            self.preview = Some(self.prepare_scene(scene));
        }
        if self.tool == Tool::StickyNote
            && self.preview.is_none()
            && let Some(Gesture::Create { start, id, .. }) = &self.gesture
        {
            let mut element = self.new_styled_element(
                id.clone(),
                Geometry {
                    x: start[0],
                    y: start[1],
                    width: 250.,
                    height: 250.,
                },
                ElementKind::sticky_note(250.),
            );
            super::sticky_note::prepare(&mut element);
            let mut scene = self.document.scene().clone();
            scene.elements.push(element);
            self.preview = Some(self.prepare_scene(scene));
        }
        let sticky = self.tool == Tool::StickyNote;
        let created = if let Some(Gesture::Create { id, .. }) = &self.gesture {
            if self.tool == Tool::Frame
                && let Some(scene) = &mut self.preview
            {
                frames::capture(scene, id);
            }
            self.set_selection(HashSet::from([id.clone()]));
            true
        } else {
            false
        };
        self.gesture = None;
        if sticky
            && created
            && let Some(scene) = &mut self.preview
        {
            for note in scene
                .elements
                .iter_mut()
                .filter(|e| self.selected.contains(&e.id))
            {
                note.metadata.created = Some(chrono::Utc::now().timestamp_millis().max(0) as u64);
            }
        }
        if let Some(scene) = self.preview.take()
            && self.commit_prepared(scene, cx)
            && created
        {
            self.finish_creation();
            if embed {
                self.edit_link(window, cx);
            }
            if sticky
                && !self.tool_locked
                && let Some(element) = self
                    .document
                    .scene()
                    .elements
                    .iter()
                    .find(|e| self.selected.contains(&e.id))
                    .cloned()
            {
                self.start_bound_text(
                    element,
                    self.viewport.to_scene(event.position, self.bounds),
                    cx,
                );
                window.focus(&self.focus, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.gesture.is_some() {
            return;
        }
        let delta = event.delta.pixel_delta(px(24.));
        if event.modifiers.control || event.modifiers.platform {
            // GPUI deltas describe content movement: positive Y scrolls toward the top.
            self.viewport.zoom_at(
                event.position,
                self.bounds,
                (f32::from(delta.y) as f64 * 0.01).exp(),
            );
        } else {
            self.viewport.offset[0] += f32::from(delta.x) as f64;
            self.viewport.offset[1] += f32::from(delta.y) as f64;
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        self.cancel_gesture();
        self.path_edit = None;
        self.crop_edit = None;
        if redo {
            self.document.redo();
        } else {
            self.document.undo();
        }
        self.selected
            .retain(|id| self.document.scene().elements.iter().any(|e| &e.id == id));
        cx.notify();
    }

    pub(crate) fn canvas_key_context(&self, window: &Window, cx: &App) -> KeyContext {
        let mut context = KeyContext::default();
        context.add("Drawing");
        // The embedded editor leaves document zoom to the host. Its search
        // fields and media viewer keep their own keyboard handling.
        let focused = match self.text.as_ref().and_then(|edit| edit.markdown.as_ref()) {
            Some(markdown) => markdown.focus(cx).is_focused(window),
            None => {
                self.focus.is_focused(window)
                    && self.text.as_ref().is_none_or(|edit| {
                        sticky_note::owner(&edit.element, self.document.scene()).is_some()
                    })
            }
        };
        if focused
            && self.editable()
            && self.gesture.is_none()
            && self.opacity.is_none()
            && matches!(self.popup, None | Some(Popup::Text))
        {
            context.add(content_zoom::CONTEXT);
        }
        context
    }

    pub(crate) fn zoom_canvas(&mut self, zoom: Zoom) {
        let factor = match zoom {
            Zoom::In => 1.25,
            Zoom::Out => 0.8,
        };
        self.viewport
            .zoom_at(self.bounds.center(), self.bounds, factor);
    }

    pub(crate) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.color_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.popup_key(event, window, cx) {
            return;
        }
        let key = &event.keystroke;
        let command = key.modifiers.control || key.modifiers.platform;
        if command && key.modifiers.alt && key.key == "n" {
            return;
        }
        if command {
            match key.key.as_str() {
                "s" => {
                    self.save(key.modifiers.shift, window, cx);
                    cx.stop_propagation();
                    return;
                }
                "w" => {
                    self.finish_text(window, cx);
                    cx.emit(DrawingEvent::Close);
                    cx.stop_propagation();
                    return;
                }
                "n" => {
                    cx.emit(DrawingEvent::New);
                    cx.stop_propagation();
                    return;
                }
                "o" => {
                    cx.emit(DrawingEvent::Open);
                    cx.stop_propagation();
                    return;
                }
                "tab" => {
                    cx.emit(DrawingEvent::Cycle(if key.modifiers.shift {
                        -1
                    } else {
                        1
                    }));
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        if !self.editable() {
            return;
        }
        if self.opacity.is_some() && key.key == "escape" {
            self.cancel_gesture();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if key.key == "enter" && matches!(self.gesture, Some(Gesture::Path(_))) {
            self.finish_path(cx);
            cx.stop_propagation();
            return;
        }
        if self.text.is_none()
            && self.opacity.is_none()
            && self.picker.is_none()
            && self.crop_edit.is_none()
            && self.tool == Tool::Select
            && (self.gesture.is_none() || matches!(self.gesture, Some(Gesture::Flowchart(_))))
            && command
            && !key.modifiers.shift
            && !key.modifiers.alt
            && let Some(direction) = crate::flowchart::Direction::from_key(&key.key)
        {
            self.extend_flowchart(direction, cx);
            cx.stop_propagation();
            return;
        }
        // Tool changes finish recognized sketches and cancel pending lassos.
        if !command
            && !key.modifiers.alt
            && self.text.is_none()
            && self.opacity.is_none()
            && matches!(
                self.gesture,
                None | Some(
                    Gesture::Lasso { .. }
                        | Gesture::DrawToShape(_)
                        | Gesture::Pointer(_)
                        | Gesture::Bucket(_)
                )
            )
        {
            if !key.modifiers.shift && key.key == "9" {
                self.finish_draw_to_shape(cx);
                self.insert_image_file(window, cx);
                cx.stop_propagation();
                return;
            }
            if let Some(tool) = Tool::from_shortcut(&key.key, key.modifiers.shift) {
                let tool = if tool == Tool::Eraser && self.tool == Tool::Eraser {
                    self.before_eraser
                } else {
                    tool
                };
                self.change_tool(tool, window, cx);
                cx.stop_propagation();
                return;
            }
            if !key.modifiers.shift
                && key.key == "q"
                && matches!(self.gesture, None | Some(Gesture::Lasso { .. }))
            {
                self.toggle_tool_lock(window, cx);
                cx.stop_propagation();
                return;
            }
        }
        // Allow tool changes above, but don't edit the picker's preview targets.
        if self.picker.is_some() {
            cx.stop_propagation();
            return;
        }
        if command && key.key == "v" {
            self.finish_draw_to_shape(cx);
        }
        if (self.gesture.is_some() || self.opacity.is_some()) && key.key != "escape" {
            return;
        }
        if self.text.is_some() {
            self.text_key(event, window, cx);
            return;
        }
        if self.crop_edit.is_some() && matches!(key.key.as_str(), "enter" | "escape") {
            self.cancel_gesture();
            self.crop_edit = None;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if !command
            && !key.modifiers.alt
            && key.modifiers.shift
            && matches!(key.key.as_str(), "h" | "v" | "H" | "V")
        {
            self.arrange(
                if key.key.eq_ignore_ascii_case("h") {
                    "flip-horizontal"
                } else {
                    "flip-vertical"
                },
                cx,
            );
            cx.stop_propagation();
            return;
        }
        match key.key.as_str() {
            "enter" if !command && !key.modifiers.alt && !key.modifiers.shift => {
                if self.single_frame().is_some() {
                    self.edit_frame_name(window, cx);
                    cx.stop_propagation();
                    return;
                }
                let mut roots = self.document.scene().elements.iter().filter(|element| {
                    self.selected.contains(&element.id) && element.container_id().is_none()
                });
                let target = roots.next().cloned();
                if roots.next().is_none()
                    && let Some(target) = target
                {
                    let point = geometry::center(&target);
                    if matches!(target.kind, ElementKind::Line { .. }) {
                        self.begin_path_edit(cx);
                    } else if matches!(target.kind, ElementKind::Embeddable) {
                        self.edit_link(window, cx);
                    } else {
                        self.edit_text_target(target, point, None, cx);
                    }
                }
            }
            "escape" => {
                let selection_draft = matches!(
                    self.gesture,
                    Some(
                        Gesture::Lasso { .. }
                            | Gesture::Flowchart(_)
                            | Gesture::Move { copy: Some(_), .. }
                    )
                );
                self.cancel_gesture();
                self.space_pan = false;
                self.tool = if self.tool == Tool::Eraser {
                    self.before_eraser
                } else {
                    Tool::Select
                };
                if self.path_edit.take().is_none() && !selection_draft {
                    self.set_selection(HashSet::new());
                }
            }
            "space" if !command && !key.modifiers.alt => self.space_pan = true,
            "z" | "y" | "a" | "c" | "x" | "v" if command => {
                self.run_canvas_command(
                    match key.key.as_str() {
                        "z" if !key.modifiers.shift => CanvasCommand::Undo,
                        "z" | "y" => CanvasCommand::Redo,
                        "a" => CanvasCommand::SelectAll,
                        "c" => CanvasCommand::Copy,
                        "x" => CanvasCommand::Cut,
                        _ => CanvasCommand::Paste,
                    },
                    window,
                    cx,
                );
            }
            "d" if command => {
                self.paste_scene(
                    relations::extract(self.document.scene(), &self.selected),
                    window,
                    cx,
                );
            }
            "g" if command => self.arrange(
                if key.modifiers.shift {
                    "ungroup"
                } else {
                    "group"
                },
                cx,
            ),
            "]" if command => self.arrange(
                if key.modifiers.shift {
                    "front"
                } else {
                    "forward"
                },
                cx,
            ),
            "[" if command => self.arrange(
                if key.modifiers.shift {
                    "back"
                } else {
                    "backward"
                },
                cx,
            ),
            "r" if command => self.arrange(
                if key.modifiers.shift {
                    "rotate-left"
                } else {
                    "rotate-right"
                },
                cx,
            ),
            "backspace" | "delete" => self.delete_selection(cx),
            "left" | "right" | "up" | "down" if !command && !key.modifiers.alt => {
                let distance = if key.modifiers.shift { 10. } else { 1. };
                let delta = match key.key.as_str() {
                    "left" => [-distance, 0.],
                    "right" => [distance, 0.],
                    "up" => [0., -distance],
                    _ => [0., distance],
                };
                let mut scene = self.document.scene().clone();
                relations::transform(&mut scene, &self.selected, [0., 0.], [1., 1.], delta);
                self.commit(scene, cx);
            }
            // GPUI Linux folds Shift into punctuation and clears the modifier.
            // Other platforms/test events can retain Shift + the digit.
            "1" | "!"
                if !command && !key.modifiers.alt && (key.modifiers.shift || key.key == "!") =>
            {
                self.fit()
            }
            "2" | "@"
                if !command && !key.modifiers.alt && (key.modifiers.shift || key.key == "@") =>
            {
                self.fit_selection()
            }
            "0" | ")"
                if !command && !key.modifiers.alt && (key.modifiers.shift || key.key == ")") =>
            {
                self.viewport
                    .zoom_at(self.bounds.center(), self.bounds, 1. / self.viewport.zoom)
            }
            "0" if command && !key.modifiers.alt => self.fit(),
            "+" | "=" if !command => self.zoom_canvas(Zoom::In),
            "-" if !command => self.zoom_canvas(Zoom::Out),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub fn can_run_canvas_command(&self) -> bool {
        self.editable()
            && self.text.is_none()
            && self.gesture.is_none()
            && self.opacity.is_none()
            && self.picker.is_none()
    }

    pub fn run_canvas_command(
        &mut self,
        command: CanvasCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_run_canvas_command() {
            return;
        }
        match command {
            CanvasCommand::Undo => self.history(false, cx),
            CanvasCommand::Redo => self.history(true, cx),
            CanvasCommand::Deselect => self.set_selection(HashSet::new()),
            CanvasCommand::SelectAll => {
                let selection = self
                    .document
                    .scene()
                    .elements
                    .iter()
                    .filter(|e| e.frame_id().is_none())
                    .map(|e| e.id.clone())
                    .collect();
                self.set_selection(selection);
            }
            CanvasCommand::Copy | CanvasCommand::Cut => {
                if self.selected.is_empty() {
                    return;
                }
                let cut = matches!(command, CanvasCommand::Cut);
                let source = self.document.scene();
                let scene = if cut {
                    relations::extract_for_cut(source, &self.selected)
                } else {
                    relations::extract(source, &self.selected)
                };
                let bytes = match drawing::excalidraw::encode_clipboard(&scene, Limits::default()) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        self.error = Some(error.to_string());
                        cx.notify();
                        return;
                    }
                };
                let text = String::from_utf8(bytes).unwrap();
                let item = if !cut && let Some(frame) = self.frame_clipboard() {
                    ClipboardItem::new_string_with_json_metadata(text, frame)
                } else {
                    ClipboardItem::new_string(text)
                };
                cx.write_to_clipboard(item);
                if cut {
                    self.delete_selection(cx);
                }
            }
            CanvasCommand::Paste => {
                let Some(item) = cx.read_from_clipboard() else {
                    return;
                };
                if let Some(image) = item.entries().iter().find_map(|entry| match entry {
                    ClipboardEntry::Image(image) => Some(image),
                    _ => None,
                }) {
                    self.paste_image(image.bytes(), cx);
                    return;
                }
                let Some(text) = item.text() else {
                    return;
                };
                if let Some(embed) = embeddable::from_clipboard(&text) {
                    self.paste_scene(embed, window, cx);
                    return;
                }
                let copied =
                    match drawing::excalidraw::decode_clipboard(text.as_bytes(), Limits::default())
                    {
                        Ok(scene) => scene,
                        Err(error) => {
                            self.error = Some(error.to_string());
                            cx.notify();
                            return;
                        }
                    };
                self.paste_scene(copied, window, cx);
            }
        }
        cx.notify();
    }

    fn paste_scene(&mut self, copied: Scene, window: &Window, cx: &mut Context<Self>) {
        if copied.elements.is_empty() {
            return;
        }
        let mut copied = relations::duplicate(&copied, new_id);
        if let Some(bounds) = geometry::union(copied.elements.iter()) {
            let pointer = window.mouse_position();
            let position = if self.bounds.contains(&pointer) {
                pointer
            } else {
                self.bounds.center()
            };
            let target = self.viewport.to_scene(position, self.bounds);
            let offset = [
                target[0] - (bounds.x + bounds.width / 2.),
                target[1] - (bounds.y + bounds.height / 2.),
            ];
            for element in &mut copied.elements {
                geometry::transform(element, [0., 0.], [1., 1.], offset);
            }
            relations::sync(&mut copied);
        }
        let mut scene = self.document.scene().clone();
        let selection = copied
            .elements
            .iter()
            .filter(|e| e.frame_id().is_none())
            .map(|e| e.id.clone())
            .collect();
        scene.elements.extend(copied.elements);
        scene.files.extend(copied.files);
        if self.commit(scene, cx) {
            if self.tool == Tool::DrawToShape {
                self.tool = Tool::Select;
            }
            self.set_selection(selection);
        }
    }

    pub(crate) fn key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_flowchart(event.keystroke.modifiers, cx);
        if event.keystroke.key == "space" && self.space_pan {
            self.space_pan = false;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn delete_selection(&mut self, cx: &mut Context<Self>) {
        let mut scene = self.document.scene().clone();
        relations::remove(&mut scene, &self.selected);
        self.commit(scene, cx);
    }

    pub(crate) fn arrange(&mut self, action: &str, cx: &mut Context<Self>) {
        if matches!(action, "rotate-left" | "rotate-right") && !self.rotation_allowed() {
            return;
        }
        let mut scene = self.document.scene().clone();
        match action {
            "flip-horizontal" | "flip-vertical" => {
                drawing::images::flip(&mut scene, &self.selected, action == "flip-vertical")
            }
            "reset-crop" => {
                for element in &mut scene.elements {
                    if self.selected.contains(&element.id) {
                        drawing::images::uncrop(element);
                    }
                }
                relations::sync(&mut scene);
            }
            "align-left"
            | "align-center"
            | "align-right"
            | "align-top"
            | "align-middle"
            | "align-bottom"
            | "distribute-horizontal"
            | "distribute-vertical" => {
                self.arrange_selection(&mut scene, action);
            }
            "group" => relations::group(&mut scene, &self.selected, new_id()),
            "ungroup" => relations::ungroup(&mut scene, &self.selected),
            "front" | "back" => relations::layer(&mut scene, &self.selected, action == "front"),
            "forward" | "backward" => {
                relations::layer_step(&mut scene, &self.selected, action == "forward")
            }
            "delete" => relations::remove(&mut scene, &self.selected),
            "duplicate" => {
                let copied =
                    relations::duplicate(&relations::extract(&scene, &self.selected), new_id);
                self.set_selection(
                    copied
                        .elements
                        .iter()
                        .filter(|e| e.frame_id().is_none())
                        .map(|e| e.id.clone())
                        .collect(),
                );
                scene.elements.extend(copied.elements);
                scene.files.extend(copied.files);
            }
            "rotate-left" | "rotate-right" => relations::rotate(
                &mut scene,
                &self.selected,
                std::f64::consts::PI / if action == "rotate-left" { -12. } else { 12. },
            ),
            "unbind" => {
                for e in &mut scene.elements {
                    if self.selected.contains(&e.id)
                        && let ElementKind::Arrow {
                            start_binding,
                            end_binding,
                            ..
                        } = &mut e.kind
                    {
                        *start_binding = None;
                        *end_binding = None;
                    }
                }
            }
            _ => return,
        }
        self.commit(scene, cx);
    }
}
