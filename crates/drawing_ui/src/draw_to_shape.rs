//! Draw-to-shape keeps both the trail and any tentative shape out of the
//! scene. Only finalizing a recognized sketch creates an editable element.
mod recognize;

use super::*;
use drawing::{ArrowType, BindMode, BindingAnchor, geometry, linear, relations};
use recognize::{Shape, recognize};

pub(crate) struct Sketch {
    id: String,
    pub(crate) points: Vec<[f64; 2]>,
    shape: Option<Shape>,
}

impl Sketch {
    pub(crate) fn new(start: [f64; 2]) -> Self {
        Self {
            id: new_id(),
            points: vec![start],
            shape: None,
        }
    }

    pub(crate) fn sample(&mut self, point: [f64; 2], zoom: f64, release: bool) -> bool {
        let distance = linear::distance(*self.points.last().unwrap(), point);
        if distance == 0. || (!release && distance * zoom < 1.) {
            return false;
        }
        // Preserve the whole gesture, including its start, on long drags.
        if self.points.len() >= 4096 {
            self.points = self.points.iter().step_by(2).copied().collect();
        }
        self.points.push(point);
        let shape = recognize(&self.points, zoom);
        // Don't flicker into a different preview while finishing the head.
        self.shape = if !release
            && matches!(self.shape, Some(Shape::Arrow(_)))
            && !matches!(shape, Some(Shape::Arrow(_)))
        {
            None
        } else {
            shape
        };
        true
    }

    pub(crate) fn preview(&self, editor: &DrawingEditor) -> Option<Element> {
        let shape = self.shape?;
        // Nearly every gesture starts as a line; show only the trail for it.
        if matches!(shape, Shape::Line(_)) {
            return None;
        }
        let mut element = self.element(editor, shape, false);
        element.style.opacity = 70.;
        Some(element)
    }

    fn element(&self, editor: &DrawingEditor, shape: Shape, bind: bool) -> Element {
        let kind = match shape {
            Shape::Rectangle => ElementKind::Rectangle,
            Shape::Diamond => ElementKind::Diamond,
            Shape::Ellipse => ElementKind::Ellipse,
            Shape::Line(end) | Shape::Arrow(end) => editor.sketch_path(
                [self.points[0], end],
                matches!(shape, Shape::Arrow(_)),
                bind,
            ),
        };
        let mut element =
            editor.new_styled_element(self.id.clone(), linear::point_bounds(&self.points), kind);
        if matches!(element.kind, ElementKind::Arrow { .. }) {
            element.style.background_color = "transparent".into();
        }
        if let Shape::Line(end) | Shape::Arrow(end) = shape {
            linear::set_vertices(&mut element, &[self.points[0], end]);
        }
        element
    }
}

impl DrawingEditor {
    pub(crate) fn finish_draw_to_shape(&mut self, cx: &mut Context<Self>) {
        // Consume before committing: a late mouse-up after switching tools
        // must not insert a second copy, even when there was no live preview.
        let Some(Gesture::DrawToShape(sketch)) = self
            .gesture
            .take_if(|g| matches!(g, Gesture::DrawToShape(_)))
        else {
            return;
        };
        cx.notify();
        let Some(shape) = sketch
            .shape
            .or_else(|| recognize(&sketch.points, self.viewport.zoom))
        else {
            return;
        };
        let mut element = sketch.element(self, shape, true);

        // Excalidraw requires the *whole sketch* to fit in the frame, not
        // just the center of the normalized or snapped element.
        let bounds = linear::point_bounds(&sketch.points);
        let mut scene = self.document.scene().clone();
        let frame = scene.elements.iter().position(|e| {
            e.is_frame()
                && geometry::contains(&e.geometry, [bounds.x, bounds.y])
                && geometry::contains(
                    &e.geometry,
                    [bounds.x + bounds.width, bounds.y + bounds.height],
                )
        });
        let arrow = matches!(element.kind, ElementKind::Arrow { .. });
        if let Some(index) = frame {
            element.attributes.frame_id = Some(scene.elements[index].id.clone());
            scene.elements.insert(index, element);
        } else {
            scene.elements.push(element);
        }
        if arrow {
            relations::sync_after(self.document.scene(), &mut scene);
        }
        self.commit_prepared(scene, cx);
    }

    fn sketch_path(&self, ends: [[f64; 2]; 2], arrow: bool, bind: bool) -> ElementKind {
        let [mut start_binding, mut end_binding] = ends.map(|point| {
            if !bind {
                return None;
            }
            binding::suggest(
                self.document.scene(),
                point,
                self.viewport.zoom,
                ArrowType::Straight,
                Modifiers::default(),
            )
            .map(|target| target.binding())
        });
        let same = start_binding.as_ref().map(|b| &b.element_id)
            == end_binding.as_ref().map(|b| &b.element_id);
        // Plain lines touching distinct targets (including target → blank)
        // are connectors. Lines within a shape or on blank canvas stay lines.
        if !arrow && same {
            return ElementKind::Line {
                points: Vec::new(),
                properties: Default::default(),
            };
        }
        let mut heads = self.arrowheads;
        if !arrow {
            heads.start = drawing::Arrowhead::None;
        }
        for binding in [&mut start_binding, &mut end_binding].into_iter().flatten() {
            if let BindingAnchor::Fixed(anchor) = &mut binding.anchor {
                anchor.mode = if same {
                    BindMode::Inside
                } else {
                    BindMode::Orbit
                };
            }
        }
        ElementKind::Arrow {
            points: Vec::new(),
            heads,
            elbow: None,
            start_binding,
            end_binding,
        }
    }
}
