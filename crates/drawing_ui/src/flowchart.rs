//! Keyboard flowchart drafts share the pointer preview/commit lifecycle.
use super::*;
use drawing::{BindMode, BindingAnchor, FixedAnchor, PointBinding, geometry, relations};
use std::{borrow::Cow, collections::HashMap};

const NODE_GAP: f64 = 100.;
const PREVIEW_OPACITY: f64 = 0.2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        match key {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            _ => None,
        }
    }
}

pub(crate) struct Draft {
    direction: Direction,
    nodes: Vec<(String, String)>,
    cross_start: Option<f64>,
}

fn connected_nodes<'a>(scene: &'a Scene, root: &'a str) -> HashSet<&'a str> {
    let mut neighbors: HashMap<&str, Vec<&str>> = HashMap::new();
    for element in &scene.elements {
        if let ElementKind::Arrow {
            start_binding: Some(start),
            end_binding: Some(end),
            ..
        } = &element.kind
        {
            neighbors
                .entry(&start.element_id)
                .or_default()
                .push(&end.element_id);
            neighbors
                .entry(&end.element_id)
                .or_default()
                .push(&start.element_id);
        }
    }
    let mut visited = HashSet::from([root]);
    let mut queue = vec![root];
    while let Some(id) = queue.pop() {
        for &neighbor in neighbors.get(id).into_iter().flatten() {
            if visited.insert(neighbor) {
                queue.push(neighbor);
            }
        }
    }
    visited.remove(root);
    visited
}

impl DrawingEditor {
    pub(crate) fn flowchart_paint_element<'a>(
        &self,
        index: usize,
        element: &'a Element,
    ) -> Cow<'a, Element> {
        // The draft appends its nodes and arrows after all committed elements.
        // Fade only the paint copy so releasing the modifier commits full styles.
        if matches!(self.gesture, Some(Gesture::Flowchart(_)))
            && index >= self.document.scene().elements.len()
        {
            let mut element = element.clone();
            element.style.opacity *= PREVIEW_OPACITY;
            Cow::Owned(element)
        } else {
            Cow::Borrowed(element)
        }
    }

    pub(crate) fn extend_flowchart(&mut self, direction: Direction, cx: &mut Context<Self>) {
        let mut roots = self
            .document
            .scene()
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id) && e.container_id().is_none());
        let Some(parent) = roots
            .next()
            .filter(|e| e.is_shape() && !e.attributes.locked)
        else {
            return;
        };
        if roots.next().is_some() {
            return;
        }
        let parent = parent.clone();
        let mut draft = match self.gesture.take() {
            Some(Gesture::Flowchart(draft)) if draft.direction == direction => draft,
            _ => Draft {
                direction,
                nodes: Vec::new(),
                cross_start: None,
            },
        };
        draft.nodes.push((new_id(), new_id()));
        let horizontal = matches!(direction, Direction::Left | Direction::Right);
        let positive = matches!(direction, Direction::Right | Direction::Down);
        let g = &parent.geometry;
        let (primary, cross, extent, breadth) = if horizontal {
            (g.x, g.y, g.width, g.height)
        } else {
            (g.y, g.x, g.height, g.width)
        };
        let next = primary
            + if positive {
                extent + NODE_GAP
            } else {
                -extent - NODE_GAP
            };
        let total = draft.nodes.len() as f64 * (breadth + NODE_GAP) - NODE_GAP;
        let ideal = cross + (breadth - total) / 2.;
        // Find the nearest free cross-axis slot; avoid connected nodes rather
        // than stacking repeated branches on top of earlier committed ones.
        let connected = connected_nodes(self.document.scene(), &parent.id);
        let obstacles: Vec<_> = self
            .document
            .scene()
            .elements
            .iter()
            .filter(|e| e.is_bindable() && connected.contains(e.id.as_str()))
            .map(geometry::bounds)
            .filter_map(|b| {
                let (p, c, size, width) = if horizontal {
                    (b.x, b.y, b.width, b.height)
                } else {
                    (b.y, b.x, b.height, b.width)
                };
                (p < next + extent + NODE_GAP && p + size > next - NODE_GAP)
                    .then_some((c - NODE_GAP, c + width + NODE_GAP))
            })
            .collect();
        let free = |s: &f64| obstacles.iter().all(|&(a, b)| *s + total <= a || *s >= b);
        let nearest = |a: &f64, b: &f64| {
            (a - ideal)
                .abs()
                .total_cmp(&(b - ideal).abs())
                .then_with(|| b.total_cmp(a))
        };
        let anchored = std::iter::once(ideal)
            .chain(
                draft
                    .cross_start
                    .into_iter()
                    .flat_map(|s| [s, s - breadth - NODE_GAP]),
            )
            .filter(free)
            .min_by(nearest);
        let start = anchored.unwrap_or_else(|| {
            std::iter::once(ideal)
                .chain(obstacles.iter().flat_map(|&(a, b)| [a - total, b]))
                .filter(free)
                .min_by(nearest)
                .unwrap_or(ideal)
        });
        draft.cross_start = Some(start);
        let mut scene = self.document.scene().clone();
        for (i, (node_id, arrow_id)) in draft.nodes.iter().enumerate() {
            let c = start + i as f64 * (breadth + NODE_GAP);
            let mut node = Element::new(
                node_id.clone(),
                Geometry {
                    x: if horizontal { next } else { c },
                    y: if horizontal { c } else { next },
                    width: g.width,
                    height: g.height,
                },
                parent.kind.clone(),
            );
            node.style = parent.style.clone();
            if matches!(node.kind, ElementKind::StickyNote { .. }) {
                node.metadata.created = Some(chrono::Utc::now().timestamp_millis().max(0) as u64);
            }
            let anchor = if horizontal {
                [if positive { 1. } else { 0. }, 0.5]
            } else {
                [0.5, if positive { 1. } else { 0. }]
            };
            let opposite = [1. - anchor[0], 1. - anchor[1]];
            let binding = |id: String, fixed_point| PointBinding {
                element_id: id,
                anchor: BindingAnchor::Fixed(FixedAnchor {
                    fixed_point,
                    mode: BindMode::Orbit,
                }),
            };
            let mut arrow = Element::new(
                arrow_id.clone(),
                g.clone(),
                ElementKind::Arrow {
                    points: Vec::new(),
                    elbow: Some(Default::default()),
                    heads: drawing::Arrowheads {
                        start: drawing::Arrowhead::None,
                        end: self.arrowheads.end,
                    },
                    start_binding: Some(binding(parent.id.clone(), anchor)),
                    end_binding: Some(binding(node.id.clone(), opposite)),
                },
            );
            arrow.style = parent.style.clone();
            arrow.style.background_color = "transparent".into();
            arrow.style.roundness = None;
            let at = |e: &Element, p: [f64; 2]| {
                [
                    e.geometry.x + p[0] * e.geometry.width,
                    e.geometry.y + p[1] * e.geometry.height,
                ]
            };
            drawing::linear::set_vertices(&mut arrow, &[at(&parent, anchor), at(&node, opposite)]);
            scene.elements.extend([node, arrow]);
        }
        relations::sync(&mut scene);
        self.preview = Some(self.prepare_scene(scene));
        self.gesture = Some(Gesture::Flowchart(draft));
        cx.notify();
    }

    pub(crate) fn finish_flowchart(&mut self, modifiers: Modifiers, cx: &mut Context<Self>) {
        if modifiers.control
            || modifiers.platform
            || !matches!(self.gesture, Some(Gesture::Flowchart(_)))
        {
            return;
        }
        let Some(Gesture::Flowchart(draft)) = self.gesture.take() else {
            unreachable!()
        };
        if let Some(scene) = self.preview.take()
            && self.commit_prepared(scene, cx)
            && let Some((id, _)) = draft.nodes.first()
        {
            self.set_selection(HashSet::from([id.clone()]));
        }
        cx.notify();
    }
}
