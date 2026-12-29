use super::*;
use crate::title_bar::DraggedTab;
use gpui::prelude::*;
use std::{cell::Cell, rc::Rc};

fn drop_target(
    mut bounds: Bounds<Pixels>,
    pos: Point<Pixels>,
) -> (Option<Direction>, Bounds<Pixels>) {
    let x = f32::from(pos.x - bounds.left()) / f32::from(bounds.size.width).max(1.);
    let y = f32::from(pos.y - bounds.top()) / f32::from(bounds.size.height).max(1.);
    let edge = [(x, Left), (1. - x, Right), (y, Up), (1. - y, Down)]
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|(distance, _)| *distance < 0.23)
        .map(|(_, d)| d);
    match edge {
        Some(Left | Right) => {
            bounds.size.width /= 2.;
            if edge == Some(Right) {
                bounds.origin.x += bounds.size.width;
            }
        }
        Some(Up | Down) => {
            bounds.size.height /= 2.;
            if edge == Some(Down) {
                bounds.origin.y += bounds.size.height;
            }
        }
        None => {}
    }
    (edge, bounds)
}

impl Workspace {
    pub(crate) fn pane_layout(
        &self,
        left: bool,
        right: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = theme::theme(cx);
        let edges = Edges::all(true);
        let panes = if self.panes.zoom {
            self.pane_view(self.panes.active, edges, cx)
        } else {
            self.render_node(&self.panes.root, &mut Vec::new(), edges, cx)
        };
        // The editor area has a single outer frame, even for nested splits.
        ui::panel(&theme, theme.background, cx)
            .when(left, |el| el.border_l_0())
            .when(right, |el| el.border_r_0())
            .id("document-group")
            .debug_selector(|| "document-group".into())
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(panes)
            .into_any_element()
    }

    fn render_node(
        &self,
        node: &Node,
        path: &mut Vec<usize>,
        edges: Edges<bool>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (horizontal, children) = match node {
            Node::Pane(id) => return self.pane_view(*id, edges, cx),
            Node::Axis {
                horizontal,
                children,
            } => (*horizontal, children),
        };
        let extent = Rc::new(Cell::new(0.0f32));
        let measured = extent.clone();
        let count = children.len();
        let owner = cx.weak_entity();
        let root = path.is_empty();
        let mut row = div()
            .size_full()
            .relative()
            .flex()
            .when(!horizontal, |d| d.flex_col())
            .child(
                canvas(
                    move |bounds, _, _| {
                        measured.set(f32::from(if horizontal {
                            bounds.size.width
                        } else {
                            bounds.size.height
                        }));
                    },
                    move |_, _, window, _| {
                        if root {
                            ui::observe_drag(window, owner, |w, e, _, _| w.panes.resize(e));
                        }
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            );
        for (i, (weight, child)) in children.iter().enumerate() {
            let mut outer = edges;
            if horizontal {
                outer.left &= i == 0;
                outer.right &= i + 1 == count;
            } else {
                outer.top &= i == 0;
                outer.bottom &= i + 1 == count;
            }
            path.push(i);
            let inner = self.render_node(child, path, outer, cx);
            path.pop();
            // Clip the pane contents, but let its resize handle straddle the seam.
            let mut slot = div()
                .relative()
                .flex_1()
                .flex_grow(*weight)
                .min_h_0()
                .min_w_0()
                .child(div().size_full().overflow_hidden().child(inner));
            if i > 0 {
                let path = path.clone();
                let extent = extent.clone();
                let label = format!("split-divider-{path:?}-{i}");
                let dragging = self
                    .panes
                    .drag
                    .as_ref()
                    .is_some_and(|drag| drag.path == path && drag.index == i - 1);
                let offset = ui::u(-divider::width(cx) / 2.);
                slot = slot.child(
                    self.panes
                        .hover
                        .handle(label, horizontal, dragging, |w| &mut w.panes.hover, cx)
                        .absolute()
                        .occlude()
                        .when(horizontal, |d| d.left(offset).top_0())
                        .when(!horizontal, |d| d.top(offset).left_0())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |w, e: &MouseDownEvent, _, cx| {
                                let Some(items) = w.panes.root.children_at(&path) else {
                                    return;
                                };
                                if e.click_count == 2 {
                                    for (weight, _) in items {
                                        *weight = 1.;
                                    }
                                    w.panes.drag = None;
                                } else {
                                    let pixels = extent.get().max(1.);
                                    let scale = items.iter().map(|(w, _)| w).sum::<f32>() / pixels;
                                    w.panes.drag = Some(Resize {
                                        path: path.clone(),
                                        index: i - 1,
                                        horizontal,
                                        start: e.position,
                                        scale,
                                        minimum: scale
                                            * ui::scale(cx)
                                            * if horizontal { 160. } else { 100. },
                                        first: items[i - 1].0,
                                        second: items[i].0,
                                    });
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                );
            }
            row = row.child(slot);
        }
        row.into_any_element()
    }

    fn pane_view(&self, pane: PaneId, edges: Edges<bool>, cx: &mut Context<Self>) -> AnyElement {
        let theme = theme::theme(cx);
        let document = self.panes.entries[&pane]
            .selected
            .and_then(|id| self.tabs.iter().find(|t| t.id == id));
        let owner = cx.entity_id();
        let area = Rc::new(Cell::new(Bounds::default()));
        let measured = area.clone();
        let preview = div()
            .absolute()
            .inset_0()
            .opacity(0.)
            .drag_over::<DraggedTab>(|style, _, _, _| style.opacity(1.))
            .child(
                canvas(
                    move |bounds, _, _| measured.set(bounds),
                    move |bounds, _, window, _| {
                        let (_, rect) = drop_target(bounds, window.mouse_position());
                        window.paint_quad(fill(rect, rgb(theme.accent).opacity(0.18)));
                    },
                )
                .size_full(),
            );
        let content = div()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .capture_any_mouse_down(cx.listener(move |w, _, window, cx| {
                if w.panes.active != pane {
                    w.focus_pane(pane, window, cx);
                }
            }))
            .when_some(document, |el, t| el.child(t.editor.element()))
            .when(document.is_none(), |el| {
                el.child(
                    div()
                        .id("empty-workspace")
                        .debug_selector(|| "empty-workspace".into())
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(theme.muted))
                        .child(i18n::t!("common.no_files")),
                )
            })
            .child(preview)
            .on_drop(cx.listener(move |w, drag: &DraggedTab, window, cx| {
                if drag.workspace != owner || !w.tabs.iter().any(|tab| tab.id == drag.id) {
                    return;
                }
                let (edge, _) = drop_target(area.get(), window.mouse_position());
                let destination = edge.map_or(pane, |d| w.panes.insert(pane, d));
                let keep_empty =
                    edge.is_some() && w.tabs.iter().any(|t| t.id == drag.id && t.pane == pane);
                w.transfer_tab(
                    drag.id,
                    TabDestination {
                        pane: destination,
                        insertion: usize::MAX,
                        pinned: drag.pinned,
                        keep_empty,
                    },
                    window,
                    cx,
                );
                cx.stop_propagation();
            }));
        div()
            .id(("editor-pane", pane))
            .debug_selector(move || format!("editor-pane-{pane}"))
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            // Each shared edge is drawn once by the pane to its right or below.
            .border_color(rgb(theme.border))
            .when(!edges.left, |el| el.border_l_1())
            .when(!edges.top, |el| el.border_t_1())
            .child(self.tab_bar(pane, edges, cx))
            .child(content)
            .into_any_element()
    }
}
