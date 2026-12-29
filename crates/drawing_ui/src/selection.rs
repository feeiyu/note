//! Selection controls share one coordinate frame for painting, hit testing and
//! transforms. A single root (including its label) uses its rotated local axes;
//! a multi-selection uses scene axes.
use super::*;
use drawing::{geometry, relations};

const BORDER_PADDING: f64 = 4.;
const SIDE_HIT_RADIUS: f64 = 4.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResizeHandle {
    NorthWest,
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
}

impl ResizeHandle {
    pub const ALL: [Self; 8] = [
        Self::NorthWest,
        Self::North,
        Self::NorthEast,
        Self::East,
        Self::SouthEast,
        Self::South,
        Self::SouthWest,
        Self::West,
    ];

    pub(crate) fn direction(self) -> [f64; 2] {
        match self {
            Self::NorthWest => [-1., -1.],
            Self::North => [0., -1.],
            Self::NorthEast => [1., -1.],
            Self::East => [1., 0.],
            Self::SouthEast => [1., 1.],
            Self::South => [0., 1.],
            Self::SouthWest => [-1., 1.],
            Self::West => [-1., 0.],
        }
    }

    fn corner(self) -> bool {
        let d = self.direction();
        d[0] != 0. && d[1] != 0.
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Control {
    Resize(ResizeHandle),
    Rotate,
    Endpoint(bool),
    Vertex(usize),
    Insert(usize),
    Segment(usize),
    Label,
}

impl Control {
    pub(crate) fn is_path_point(self) -> bool {
        matches!(
            self,
            Self::Endpoint(_) | Self::Vertex(_) | Self::Insert(_) | Self::Segment(_)
        )
    }

    pub(crate) fn hit_radius(self) -> f64 {
        if self.is_path_point() { 11. } else { 8. }
    }

    pub(crate) fn cursor(self, angle: f64) -> CursorStyle {
        match self {
            Self::Rotate => CursorStyle::PointingHand,
            Self::Endpoint(_)
            | Self::Vertex(_)
            | Self::Insert(_)
            | Self::Segment(_)
            | Self::Label => CursorStyle::Crosshair,
            Self::Resize(handle) => {
                let d = handle.direction();
                let direction = (d[1].atan2(d[0]) + angle) / std::f64::consts::FRAC_PI_4;
                match (direction.round() as i32).rem_euclid(4) {
                    0 => CursorStyle::ResizeLeftRight,
                    1 => CursorStyle::ResizeUpLeftDownRight,
                    2 => CursorStyle::ResizeUpDown,
                    _ => CursorStyle::ResizeUpRightDownLeft,
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SelectionFrame {
    pub bounds: Geometry,
    pub angle: f64,
    pub root: Option<String>,
    endpoints: Option<[[f64; 2]; 2]>,
    path_controls: Vec<(Control, [f64; 2])>,
    pub boxed: bool,
    pub editing: bool,
    fixed_segments: HashSet<usize>,
    member_borders: Vec<SelectionBorder>,
    rotatable: bool,
    proportional: bool,
    image: bool,
    cropping: bool,
}

#[derive(Clone, Debug)]
struct SelectionBorder {
    bounds: Geometry,
    angle: f64,
    padding: f64,
    grouped: bool,
}

#[derive(Default)]
pub(crate) struct SelectionBorderPaths {
    pub selection: Vec<Vec<[f64; 2]>>,
    pub groups: Vec<Vec<[f64; 2]>>,
}

fn border(bounds: &Geometry, angle: f64, padding: f64) -> [[f64; 2]; 5] {
    let Geometry {
        x,
        y,
        width,
        height,
    } = *bounds;
    let center = [x + width / 2., y + height / 2.];
    let left = x - padding;
    let right = x + width + padding;
    let top = y - padding;
    let bottom = y + height + padding;
    [
        [left, top],
        [right, top],
        [right, bottom],
        [left, bottom],
        [left, top],
    ]
    .map(|p| geometry::rotate_point(p, center, angle))
}

impl SelectionFrame {
    pub fn contains_multiple(&self, point: [f64; 2]) -> bool {
        self.root.is_none() && geometry::contains(&self.bounds, point)
    }

    pub fn center(&self) -> [f64; 2] {
        [
            self.bounds.x + self.bounds.width / 2.,
            self.bounds.y + self.bounds.height / 2.,
        ]
    }

    fn to_scene(&self, local: [f64; 2]) -> [f64; 2] {
        geometry::rotate_point(local, self.center(), self.angle)
    }

    pub fn outline(&self, zoom: f64) -> Vec<[f64; 2]> {
        if !self.boxed {
            return Vec::new();
        }
        border(&self.bounds, self.angle, self.border_padding() / zoom).to_vec()
    }

    fn border_padding(&self) -> f64 {
        if self.image { 0. } else { BORDER_PADDING }
    }

    pub fn controls(&self, zoom: f64) -> Vec<(Control, [f64; 2])> {
        let b = &self.bounds;
        let center = self.center();
        let spacing = if self.image {
            0.
        } else if self.endpoints.is_some() {
            12.
        } else {
            6.
        };
        let padding = spacing / zoom;
        let mut controls = Vec::new();
        if let Some(endpoints) = self.endpoints {
            controls.extend([
                (Control::Endpoint(true), endpoints[0]),
                (Control::Endpoint(false), endpoints[1]),
            ]);
        }
        controls.extend(self.path_controls.iter().copied());
        if self.boxed {
            for handle in ResizeHandle::ALL {
                // Desktop resizing uses the full border, not little midpoint
                // handles. Keep the separate image-crop controls unchanged.
                if !handle.corner()
                    && (!self.cropping || b.width * zoom < 40. || b.height * zoom < 40.)
                {
                    continue;
                }
                let d = handle.direction();
                controls.push((
                    Control::Resize(handle),
                    self.to_scene([
                        center[0] + d[0] * (b.width / 2. + padding),
                        center[1] + d[1] * (b.height / 2. + padding),
                    ]),
                ));
            }
            if self.rotatable {
                controls.push((
                    Control::Rotate,
                    self.to_scene([center[0], b.y - (spacing + 16.) / zoom]),
                ));
            }
        }
        controls
    }

    /// Multi-selection: individual outlines, group bounds, then the shared
    /// transform frame. Solo elements use just the solid frame.
    pub(crate) fn border_paths(
        &self,
        zoom: f64,
        visible: &Geometry,
        rotating: bool,
    ) -> SelectionBorderPaths {
        let mut paths = SelectionBorderPaths::default();
        if !self.boxed {
            return paths;
        }
        if self.root.is_some() {
            paths.selection.push(self.outline(zoom));
            return paths;
        }
        for member in &self.member_borders {
            // Keep the complete transform frame, but don't tessellate individual
            // outlines outside the clip. Rotated bounds are local, not world AABBs.
            if member.angle == 0.
                && !geometry::overlaps(&member.bounds, visible, (member.padding + 1.) / zoom)
            {
                continue;
            }
            let border = border(&member.bounds, member.angle, member.padding / zoom);
            if member.grouped {
                dash_border(&mut paths.groups, &border, visible, 8. / zoom, 4. / zoom);
            } else {
                paths.selection.push(border.to_vec());
            }
        }
        if !rotating {
            dash_border(
                &mut paths.selection,
                &self.outline(zoom),
                visible,
                2. / zoom,
                2. / zoom,
            );
        }
        paths
    }

    fn hit_side(&self, point: [f64; 2], zoom: f64) -> Option<Control> {
        if !self.boxed || self.cropping {
            return None;
        }
        let border = border(&self.bounds, self.angle, self.border_padding() / zoom);
        border
            .windows(2)
            .zip([
                ResizeHandle::North,
                ResizeHandle::East,
                ResizeHandle::South,
                ResizeHandle::West,
            ])
            .map(|(edge, handle)| (geometry::segment_distance(point, edge[0], edge[1]), handle))
            .filter(|(distance, _)| *distance * zoom <= SIDE_HIT_RADIUS + 1e-6)
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map(|(_, handle)| Control::Resize(handle))
    }

    pub(crate) fn point_radius(&self, control: Control) -> f32 {
        if self.editing && matches!(control, Control::Endpoint(_) | Control::Vertex(_)) {
            10.
        } else {
            5.
        }
    }

    pub(crate) fn phantom(&self, control: Control) -> bool {
        matches!(control, Control::Insert(_))
            || matches!(control, Control::Segment(index) if !self.fixed_segments.contains(&index))
    }

    pub fn hit(&self, point: [f64; 2], zoom: f64) -> Option<Control> {
        self.controls(zoom)
            .into_iter()
            .filter(|(control, p)| {
                let dx = (p[0] - point[0]).abs() * zoom;
                let dy = (p[1] - point[1]).abs() * zoom;
                if control.is_path_point() {
                    dx.hypot(dy) <= control.hit_radius()
                } else {
                    dx <= control.hit_radius() && dy <= control.hit_radius()
                }
            })
            .min_by(|(_, a), (_, b)| {
                let distance = |p: &[f64; 2]| (p[0] - point[0]).hypot(p[1] - point[1]);
                distance(a).total_cmp(&distance(b))
            })
            .map(|(control, _)| control)
            .or_else(|| self.hit_side(point, zoom))
    }

    pub fn pointer_angle(&self, point: [f64; 2]) -> f64 {
        let center = self.center();
        (point[1] - center[1]).atan2(point[0] - center[0])
    }

    pub fn resize(
        &self,
        scene: &mut Scene,
        selected: &HashSet<String>,
        handle: ResizeHandle,
        start: [f64; 2],
        current: [f64; 2],
        proportional: bool,
    ) {
        let start = geometry::rotate_point(start, self.center(), -self.angle);
        let current = geometry::rotate_point(current, self.center(), -self.angle);
        let d = handle.direction();
        let b = &self.bounds;
        let center = self.center();
        let anchor = [
            center[0] - d[0] * b.width / 2.,
            center[1] - d[1] * b.height / 2.,
        ];
        let mut scale = [
            (1. + d[0] * (current[0] - start[0]) / b.width.max(1.)).max(0.02),
            (1. + d[1] * (current[1] - start[1]) / b.height.max(1.)).max(0.02),
        ];
        let sticky_corner = handle.corner()
            && self.root.as_ref().is_some_and(|id| {
                scene
                    .elements
                    .iter()
                    .any(|e| &e.id == id && matches!(e.kind, ElementKind::StickyNote { .. }))
            });
        if proportional || self.proportional || sticky_corner {
            let factor = if d[0] == 0. {
                scale[1]
            } else if d[1] == 0. || (scale[0] - 1.).abs() >= (scale[1] - 1.).abs() {
                scale[0]
            } else {
                scale[1]
            };
            scale = [factor; 2];
        }
        if sticky_corner {
            let factor = scale[0].max(75. / b.width).max(75. / b.height);
            scale = [factor; 2];
        }
        relations::transform_roots(scene, selected, anchor, scale, [0., 0.]);
        // A single rotated root was scaled in local axes. Rotate its displaced
        // center back to scene axes to keep the opposite handle stationary.
        if self.angle != 0.
            && let Some(root) = self.root.as_ref()
            && let Some(element) = scene.elements.iter_mut().find(|e| &e.id == root)
        {
            let local = geometry::center(element);
            let world = self.to_scene(local);
            element.geometry.x += world[0] - local[0];
            element.geometry.y += world[1] - local[1];
        }
    }
}

fn dash_border(
    paths: &mut Vec<Vec<[f64; 2]>>,
    border: &[[f64; 2]],
    visible: &Geometry,
    dash: f64,
    gap: f64,
) {
    let step = dash + gap;
    let mut phase = 0.;
    for edge in border.windows(2) {
        let length = drawing::linear::distance(edge[0], edge[1]);
        if length == 0. {
            continue;
        }
        let mut start = 0_f64;
        let mut end = length;
        for (axis, min, max) in [
            (0, visible.x, visible.x + visible.width),
            (1, visible.y, visible.y + visible.height),
        ] {
            let direction = (edge[1][axis] - edge[0][axis]) / length;
            if direction == 0. {
                if edge[0][axis] < min || edge[0][axis] > max {
                    end = -1.;
                }
            } else {
                let a = (min - edge[0][axis]) / direction;
                let b = (max - edge[0][axis]) / direction;
                start = start.max(a.min(b));
                end = end.min(a.max(b));
            }
        }
        // Clip before generating dashes: a huge offscreen selection must
        // cost only viewport-sized work, without losing the dash phase.
        let mut offset = ((start + phase) / step).floor() * step - phase;
        while offset < end {
            let a = offset.max(start);
            let b = (offset + dash).min(end);
            if a < b {
                paths.push(
                    [a, b]
                        .map(|d| {
                            std::array::from_fn(|axis| {
                                edge[0][axis] + (edge[1][axis] - edge[0][axis]) * d / length
                            })
                        })
                        .to_vec(),
                );
            }
            offset += step;
        }
        phase = (phase + length) % step;
    }
}

impl DrawingEditor {
    pub(crate) fn show_selection_controls(&self) -> bool {
        self.text.is_none() && self.picker.is_none()
    }

    pub(crate) fn visible_selection_frame(&self) -> Option<SelectionFrame> {
        if self.show_selection_controls() {
            self.selection_frame()
        } else {
            None
        }
    }

    /// A group or a container with its label is one layout unit.
    pub(crate) fn arrangement_units(&self) -> impl Iterator<Item = &[Element]> {
        let scene = self.document.scene();
        relations::selection_units(scene)
            .map(|range| &scene.elements[range])
            .filter(|unit| unit.iter().any(|e| self.selected.contains(&e.id)))
    }

    pub(crate) fn arrange_selection(&self, scene: &mut Scene, action: &str) {
        let mut units: Vec<_> = self
            .arrangement_units()
            .filter_map(|unit| Some((unit, geometry::union(unit.iter())?)))
            .collect();
        let distribute = action.starts_with("distribute-");
        if units.len() < if distribute { 3 } else { 2 } {
            return;
        }
        let vertical = matches!(
            action,
            "align-top" | "align-middle" | "align-bottom" | "distribute-vertical"
        );
        let start = |b: &Geometry| if vertical { b.y } else { b.x };
        let size = |b: &Geometry| if vertical { b.height } else { b.width };
        let min = units
            .iter()
            .map(|(_, b)| start(b))
            .fold(f64::INFINITY, f64::min);
        let max = units
            .iter()
            .map(|(_, b)| start(b) + size(b))
            .fold(f64::NEG_INFINITY, f64::max);
        let gap = (max - min - units.iter().map(|(_, b)| size(b)).sum::<f64>())
            / (units.len() - 1) as f64;
        if distribute {
            units.sort_by(|(_, a), (_, b)| start(a).total_cmp(&start(b)));
        }
        let mut next = min;
        for (unit, bounds) in units {
            let target = match action {
                "align-left" | "align-top" => min,
                "align-center" | "align-middle" => (min + max - size(&bounds)) / 2.,
                "align-right" | "align-bottom" => max - size(&bounds),
                _ => next,
            };
            let delta = target - start(&bounds);
            if delta.abs() > 1e-9 {
                let ids = unit.iter().map(|e| e.id.clone()).collect();
                relations::transform_roots(
                    scene,
                    &ids,
                    [0., 0.],
                    [1., 1.],
                    if vertical { [0., delta] } else { [delta, 0.] },
                );
            }
            next += size(&bounds) + gap;
        }
        relations::sync_after(self.document.scene(), scene);
    }

    pub(crate) fn multi_selection_contains(&self, point: [f64; 2]) -> bool {
        self.selection_frame()
            .is_some_and(|frame| frame.contains_multiple(point))
    }

    pub(crate) fn set_selection(&mut self, mut selected: HashSet<String>) {
        if !selected.is_empty() {
            let locked = relations::locked_units(self.document.scene());
            selected.retain(|id| !locked.contains(id.as_str()));
        }
        if self.tool == Tool::Eraser && !selected.is_empty() {
            self.tool = Tool::Select;
        }
        self.selected = selected;
        self.reconcile_path_edit();
    }

    /// Selection and content transitions own mode invalidation, never painting.
    pub(crate) fn reconcile_path_edit(&mut self) {
        if self
            .crop_edit
            .as_ref()
            .is_some_and(|(id, _)| self.single_image().is_none_or(|e| e.id != *id))
        {
            self.crop_edit = None;
        }
        if self.path_edit.is_some()
            && self
                .single_editable_path()
                .is_none_or(|e| Some(&e.id) != self.path_edit.as_ref())
        {
            self.path_edit = None;
        }
    }

    pub(crate) fn single_editable_path(&self) -> Option<&Element> {
        let mut roots = self
            .scene()
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id) && e.container_id().is_none());
        let first = roots.next()?;
        (roots.next().is_none()
            && first.points().is_some()
            && first.arrow_type() != drawing::ArrowType::Elbow)
            .then_some(first)
    }

    pub(crate) fn begin_path_edit(&mut self, cx: &mut Context<Self>) {
        self.path_edit = self.single_editable_path().map(|e| e.id.clone());
        if self.path_edit.is_some() {
            self.tool = Tool::Select;
        }
        cx.notify();
    }

    pub(crate) fn selection_hitboxes(
        &self,
        frame: Option<&SelectionFrame>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
    ) -> Vec<(Hitbox, CursorStyle)> {
        if !self.tool.is_selection() || self.space_pan || self.gesture.is_some() || !self.editable()
        {
            return Vec::new();
        }
        let Some(frame) = frame else {
            return Vec::new();
        };
        frame
            .controls(self.viewport.zoom)
            .into_iter()
            .map(|(control, p)| {
                let center = self.viewport.to_screen(p, bounds);
                let radius = px(control.hit_radius() as f32);
                let hitbox = window.insert_hitbox(
                    Bounds::new(
                        center - point(radius, radius),
                        size(radius * 2., radius * 2.),
                    ),
                    HitboxBehavior::Normal,
                );
                (hitbox, control.cursor(frame.angle))
            })
            .collect()
    }

    pub(crate) fn rotation_allowed(&self) -> bool {
        if self
            .scene()
            .elements
            .iter()
            .any(|e| e.is_frame() && self.visual_selection().contains(&e.id))
        {
            return false;
        }
        if !self.sticky_markdown {
            return true;
        }
        let scene = self.document.scene();
        let mut selected = self.selected.clone();
        if let Some(owner) = self
            .text
            .as_ref()
            .and_then(|edit| edit.element.container_id())
        {
            selected.insert(owner.to_owned());
        }
        let selected = relations::selection(scene, &selected);
        !scene.elements.iter().any(|element| {
            matches!(element.kind, ElementKind::StickyNote { .. }) && selected.contains(&element.id)
        })
    }

    pub(crate) fn selection_frame(&self) -> Option<SelectionFrame> {
        let scene = self.scene();
        let selected = self.visual_selection();
        let editing_owner = self
            .text
            .as_ref()
            .and_then(|edit| edit.element.container_id());
        if selected.is_empty() && editing_owner.is_none() {
            return None;
        }
        let roots = scene.elements.iter().filter(|e| {
            (selected.contains(&e.id) || editing_owner == Some(e.id.as_str()))
                && e.container_id().is_none()
        });
        let mut probe = roots.clone();
        let first = probe.next()?;
        let single = probe.next().is_none().then_some(first);
        let mut member_borders = Vec::new();
        if single.is_none() {
            let mut groups = std::collections::HashMap::<_, Vec<_>>::new();
            for e in roots {
                if let Some(id) = e.group_ids.last() {
                    groups.entry(id).or_default().push(e);
                } else {
                    member_borders.push(SelectionBorder {
                        bounds: geometry::unrotated_bounds(e),
                        angle: e.angle,
                        padding: if matches!(e.kind, ElementKind::Image(_)) {
                            0.
                        } else {
                            BORDER_PADDING
                        },
                        grouped: false,
                    });
                }
            }
            member_borders.extend(groups.into_values().filter_map(|members| {
                Some(SelectionBorder {
                    bounds: geometry::union(members.into_iter())?,
                    angle: 0.,
                    padding: BORDER_PADDING,
                    grouped: true,
                })
            }));
        }
        let endpoints = single
            .filter(|e| !drawing::linear::is_polygon(e))
            .and_then(drawing::linear::endpoints);
        let editing = single.is_some_and(|e| {
            self.path_edit.as_ref() == Some(&e.id)
                && e.points().is_some()
                && e.arrow_type() != drawing::ArrowType::Elbow
        });
        let boxed = single.is_none_or(|e| {
            e.points().is_none_or(|points| {
                points.len() > 2
                    && e.arrow_type() != drawing::ArrowType::Elbow
                    && !editing
                    && !matches!(
                        self.gesture,
                        Some(Gesture::Endpoint { .. } | Gesture::PathControl { .. })
                    )
            })
        });
        let fixed_segments = match single.map(|e| &e.kind) {
            Some(ElementKind::Arrow {
                elbow: Some(routing),
                ..
            }) => routing
                .fixed_segments
                .iter()
                .flatten()
                .map(|s| s.index)
                .collect(),
            _ => HashSet::new(),
        };
        let mut path_controls = Vec::new();
        if let Some(element) = single.filter(|e| e.points().is_some()) {
            let points = drawing::linear::vertices(element);
            let elbow = element.arrow_type() == drawing::ArrowType::Elbow;
            if drawing::linear::is_polygon(element) {
                path_controls.push((Control::Vertex(0), points[0]));
            }
            for i in 1..points.len() {
                if !elbow && i < points.len() - 1 {
                    path_controls.push((Control::Vertex(i), points[i]));
                }
                let min_length = if elbow { 5. } else { 40. };
                if (elbow || editing || points.len() == 2)
                    && drawing::linear::distance(points[i - 1], points[i]) * self.viewport.zoom
                        >= min_length
                {
                    path_controls.push((
                        if elbow {
                            Control::Segment(i)
                        } else {
                            Control::Insert(i)
                        },
                        drawing::linear::midpoint(element, i),
                    ));
                }
            }
            if let Some(label) = relations::label(scene, &element.id) {
                path_controls.push((
                    Control::Label,
                    [
                        label.geometry.x + label.geometry.width / 2.,
                        label.geometry.y - 12. / self.viewport.zoom,
                    ],
                ));
            }
        }
        let oriented = single.filter(|e| e.points().is_none());
        Some(SelectionFrame {
            bounds: if let Some(e) = oriented {
                geometry::unrotated_bounds(e)
            } else {
                self.selection_bounds()?
            },
            angle: oriented.map_or(0., |e| e.angle),
            root: single.map(|e| e.id.clone()),
            endpoints,
            path_controls,
            boxed,
            editing,
            fixed_segments,
            member_borders,
            image: single.is_some_and(|e| matches!(e.kind, ElementKind::Image(_))),
            cropping: self.crop_edit.is_some(),
            rotatable: self.crop_edit.is_none() && self.rotation_allowed(),
            proportional: scene.elements.iter().any(|e| {
                selected.contains(&e.id)
                    && e.container_id().is_none()
                    && (matches!(e.kind, ElementKind::Text(_))
                        || (single.is_none() && e.angle != 0.))
            }),
        })
    }
}
