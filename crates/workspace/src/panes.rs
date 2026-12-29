//! Central pane tree. Tab IDs remain stable across moves. The tree controls
//! geometry only, so changing layout never reconstructs an editor.
mod render;
mod session;
#[cfg(test)]
mod tests;

use super::*;
pub(super) use session::Layout;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(super) type PaneId = usize;
pub(super) const EMPTY: usize = usize::MAX;

/// A local slot in the target pane, before the source tab has been removed.
pub(super) struct TabDestination {
    pub pane: PaneId,
    pub insertion: usize,
    pub pinned: bool,
    pub keep_empty: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub(super) enum Direction {
    Left,
    Right,
    Up,
    Down,
}
use Direction::*;

impl Direction {
    fn horizontal(self) -> bool {
        matches!(self, Left | Right)
    }
    fn after(self) -> bool {
        matches!(self, Right | Down)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub(super) enum PaneAction {
    Split(Direction),
    Focus(Direction),
    Join,
    Maximize,
}
use PaneAction::*;

pub(super) const ACTIONS: &[(PaneAction, &str, &[&str])] = &[
    (
        Split(Right),
        "pane.split_right",
        &["ctrl-\\", "cmd-\\", "ctrl-k right", "cmd-k right"],
    ),
    (
        Split(Down),
        "pane.split_down",
        &["ctrl-k down", "cmd-k down"],
    ),
    (
        Split(Left),
        "pane.split_left",
        &["ctrl-k left", "cmd-k left"],
    ),
    (Split(Up), "pane.split_up", &["ctrl-k up", "cmd-k up"]),
    (
        Focus(Right),
        "pane.focus_right",
        &["ctrl-k ctrl-right", "cmd-k cmd-right"],
    ),
    (
        Focus(Down),
        "pane.focus_down",
        &["ctrl-k ctrl-down", "cmd-k cmd-down"],
    ),
    (
        Focus(Left),
        "pane.focus_left",
        &["ctrl-k ctrl-left", "cmd-k cmd-left"],
    ),
    (
        Focus(Up),
        "pane.focus_up",
        &["ctrl-k ctrl-up", "cmd-k cmd-up"],
    ),
    (Maximize, "pane.maximize", &[]),
    (Join, "pane.join", &[]),
];

pub(super) fn init(cx: &mut App) {
    settings::shortcuts::register(
        cx,
        ACTIONS.iter().map(|&(action, label, keys)| {
            settings::shortcuts::Shortcut::new(label, action, Some("Workspace"), keys)
        }),
    );
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) enum Node {
    Pane(PaneId),
    Axis {
        horizontal: bool,
        children: Vec<(f32, Node)>,
    },
}

impl Node {
    fn split(&mut self, old: PaneId, new: PaneId, direction: Direction) -> bool {
        let horizontal = direction.horizontal();
        match self {
            Self::Pane(id) if *id == old => {
                let mut children = vec![(1., Self::Pane(old)), (1., Self::Pane(new))];
                if !direction.after() {
                    children.reverse();
                }
                *self = Self::Axis {
                    horizontal,
                    children,
                };
                true
            }
            Self::Pane(_) => false,
            Self::Axis {
                horizontal: axis,
                children,
            } => {
                if *axis == horizontal
                    && let Some(index) = children.iter().position(|(_, n)| *n == Self::Pane(old))
                {
                    children.insert(
                        index + usize::from(direction.after()),
                        (1., Self::Pane(new)),
                    );
                    for (weight, _) in children {
                        *weight = 1.;
                    }
                    return true;
                }
                children
                    .iter_mut()
                    .any(|(_, n)| n.split(old, new, direction))
            }
        }
    }

    fn remove(&mut self, id: PaneId) -> bool {
        let Self::Axis { children, .. } = self else {
            return false;
        };
        if let Some(index) = children.iter().position(|(_, n)| *n == Self::Pane(id)) {
            children.remove(index);
            if children.len() == 1 {
                *self = children.pop().unwrap().1;
            } else {
                for (weight, _) in children {
                    *weight = 1.;
                }
            }
            true
        } else {
            children.iter_mut().any(|(_, n)| n.remove(id))
        }
    }

    fn children_at(&mut self, path: &[usize]) -> Option<&mut [(f32, Node)]> {
        let Self::Axis { children, .. } = self else {
            return None;
        };
        if let Some((index, rest)) = path.split_first() {
            children.get_mut(*index)?.1.children_at(rest)
        } else {
            Some(children)
        }
    }

    fn visit(&self, bounds: Bounds<Pixels>, f: &mut impl FnMut(PaneId, Bounds<Pixels>)) {
        match self {
            Self::Pane(id) => f(*id, bounds),
            Self::Axis {
                horizontal,
                children,
            } => {
                let total = children.iter().map(|(w, _)| w).sum::<f32>();
                let mut child = bounds;
                for (weight, node) in children {
                    if *horizontal {
                        child.size.width = bounds.size.width * (*weight / total);
                        node.visit(child, f);
                        child.origin.x += child.size.width;
                    } else {
                        child.size.height = bounds.size.height * (*weight / total);
                        node.visit(child, f);
                        child.origin.y += child.size.height;
                    }
                }
            }
        }
    }
}

pub(super) struct Pane {
    pub selected: Option<usize>,
    pub tabs: ScrollHandle,
    pub pinned: ScrollHandle,
}

impl Default for Pane {
    fn default() -> Self {
        Self {
            selected: None,
            tabs: ScrollHandle::new(),
            pinned: ScrollHandle::new(),
        }
    }
}

struct Resize {
    path: Vec<usize>,
    index: usize,
    horizontal: bool,
    start: Point<Pixels>,
    scale: f32,
    minimum: f32,
    first: f32,
    second: f32,
}

pub(super) struct Panes {
    root: Node,
    pub entries: BTreeMap<PaneId, Pane>,
    pub active: PaneId,
    next: PaneId,
    zoom: bool,
    drag: Option<Resize>,
    hover: divider::Hover,
}

impl Default for Panes {
    fn default() -> Self {
        Self {
            root: Node::Pane(0),
            entries: BTreeMap::from([(0, Pane::default())]),
            active: 0,
            next: 1,
            zoom: false,
            drag: None,
            hover: divider::Hover::default(),
        }
    }
}

impl Panes {
    pub(super) fn cancel_drag(&mut self) {
        self.drag = None;
        self.hover = divider::Hover::default();
    }

    fn insert(&mut self, target: PaneId, direction: Direction) -> PaneId {
        let id = self.next;
        self.next += 1;
        assert!(self.root.split(target, id, direction));
        self.entries.insert(id, Pane::default());
        self.zoom = false;
        self.cancel_drag();
        id
    }

    fn neighbor(&self, from: PaneId, direction: Direction) -> Option<PaneId> {
        let mut rectangles = Vec::new();
        self.root.visit(
            Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(1000.))),
            &mut |id, b| rectangles.push((id, b)),
        );
        let origin = rectangles.iter().find(|(id, _)| *id == from)?.1;
        let score = |b: Bounds<Pixels>| {
            let gap = match direction {
                Left => origin.left() - b.right(),
                Right => b.left() - origin.right(),
                Up => origin.top() - b.bottom(),
                Down => b.top() - origin.bottom(),
            };
            let (cross, center) = if direction.horizontal() {
                (
                    b.top().max(origin.top()) - b.bottom().min(origin.bottom()),
                    (b.center().y - origin.center().y).abs(),
                )
            } else {
                (
                    b.left().max(origin.left()) - b.right().min(origin.right()),
                    (b.center().x - origin.center().x).abs(),
                )
            };
            (gap >= px(-0.01) && cross < px(0.)).then_some((gap, center))
        };
        rectangles
            .into_iter()
            .filter_map(|(id, b)| Some((score(b)?, id)))
            .min()
            .map(|(_, id)| id)
    }

    pub(super) fn remove(&mut self, id: PaneId) {
        if self.entries.len() == 1 {
            return;
        }
        if self.active == id {
            self.active = [Right, Left, Down, Up]
                .into_iter()
                .find_map(|d| self.neighbor(id, d))
                .unwrap_or_else(|| *self.entries.keys().find(|i| **i != id).unwrap());
        }
        self.entries.remove(&id);
        self.root.remove(id);
        self.cancel_drag();
        if self.entries.len() == 1 {
            self.zoom = false;
        }
    }

    fn resize(&mut self, event: ui::DragEvent) -> bool {
        let Some(drag) = &self.drag else { return false };
        if let ui::DragEvent::Move(position) = event {
            let delta = if drag.horizontal {
                position.x - drag.start.x
            } else {
                position.y - drag.start.y
            };
            let total = drag.first + drag.second;
            let min = drag.minimum.min(total / 2.);
            let first = (drag.first + f32::from(delta) * drag.scale).clamp(min, total - min);
            if let Some(children) = self.root.children_at(&drag.path) {
                children[drag.index].0 = first;
                children[drag.index + 1].0 = total - first;
            }
        } else {
            self.drag = None;
        }
        true
    }
}

impl Workspace {
    pub(super) fn pane_indices(&self, pane: PaneId) -> Vec<usize> {
        self.tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| (t.pane == pane).then_some(i))
            .collect()
    }

    pub(super) fn pinned_count(&self, pane: PaneId) -> usize {
        self.tabs
            .iter()
            .filter(|t| t.pane == pane && t.pinned)
            .count()
    }

    pub(super) fn focus_pane(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.panes.entries.get(&pane) else {
            return;
        };
        if let Some(id) = entry.selected {
            self.activate(id, window, cx);
        } else {
            self.deactivate_current(window, cx);
            self.panes.active = pane;
            self.active = EMPTY;
            self.folders.select_one(None);
            self.focus_workspace(window, cx);
            cx.notify();
        }
    }

    pub(super) fn pane_action_enabled(&self, action: PaneAction, cx: &App) -> bool {
        if self.entry_page().is_some() || self.immersive(cx) {
            return false;
        }
        match action {
            Split(_) => self.active_menu_document().is_some(),
            Focus(d) => self.panes.neighbor(self.panes.active, d).is_some(),
            Join | Maximize => self.panes.entries.len() > 1,
        }
    }

    pub(super) fn pane_action(
        &mut self,
        action: &PaneAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.pane_action_enabled(*action, cx) {
            return;
        }
        match *action {
            Split(direction) => {
                let target = self.panes.insert(self.panes.active, direction);
                if self
                    .active_menu_document()
                    .and_then(DocumentView::text)
                    .is_some()
                {
                    self.duplicate_text(self.active, target, window, cx);
                } else {
                    let destination = TabDestination {
                        pane: target,
                        insertion: 0,
                        pinned: self.is_tab_pinned(self.active),
                        keep_empty: true,
                    };
                    self.transfer_tab(self.active, destination, window, cx);
                }
            }
            Focus(direction) => {
                if let Some(target) = self.panes.neighbor(self.panes.active, direction) {
                    self.focus_pane(target, window, cx);
                }
            }
            Join => self.join_panes(window, cx),
            Maximize => {
                self.panes.zoom = !self.panes.zoom;
                self.panes.cancel_drag();
                self.focus_workspace(window, cx);
                cx.notify();
            }
        }
    }

    fn join_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.panes.active;
        let mut to_close = Vec::new();
        for tab in &mut self.tabs {
            tab.pane = target;
        }
        // Keep the focused view when a document occurs in several panes.
        // Never discard a view-local comment draft during a layout operation.
        let mut retained = BTreeMap::new();
        let mut pin = std::collections::HashSet::new();
        for tab in self
            .tabs
            .iter()
            .filter(|t| t.id == self.active)
            .chain(self.tabs.iter().filter(|t| t.id != self.active))
        {
            let keep = *retained.entry(tab.document).or_insert(tab.id);
            if keep != tab.id && !tab.editor.has_comment_draft(cx) && !tab.editor.close_pending(cx)
            {
                if tab.pinned {
                    pin.insert(keep);
                }
                to_close.push(tab.id);
            }
        }
        for tab in &mut self.tabs {
            tab.pinned |= pin.contains(&tab.id);
        }
        self.tabs.sort_by_key(|tab| !tab.pinned);
        self.panes.root = Node::Pane(target);
        self.panes.entries.retain(|id, _| *id == target);
        self.panes.zoom = false;
        self.panes.cancel_drag();
        for id in to_close {
            self.remove_tab(id, window, cx);
        }
        if let Some(id) = self.panes.entries[&target]
            .selected
            .or_else(|| self.tabs.first().map(|t| t.id))
        {
            self.activate(id, window, cx);
        }
    }

    pub(super) fn tab_departed(&mut self, pane: PaneId, id: usize, index: usize, keep_empty: bool) {
        let tabs = self.pane_indices(pane);
        if let Some(entry) = self.panes.entries.get_mut(&pane)
            && entry.selected == Some(id)
        {
            entry.selected = tabs
                .iter()
                .find(|i| **i >= index)
                .or_else(|| tabs.last())
                .map(|i| self.tabs[*i].id);
        }
        if tabs.is_empty() && !keep_empty {
            self.panes.remove(pane);
        }
    }

    pub(super) fn transfer_tab(
        &mut self,
        id: usize,
        destination: TabDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let TabDestination {
            pane: target,
            insertion,
            pinned,
            keep_empty,
        } = destination;
        let source = self.tabs[from].pane;
        if source != target
            && let Some(existing) = self
                .tabs
                .iter()
                .find(|t| t.pane == target && t.document == self.tabs[from].document)
        {
            let other = existing.id;
            if !self.tabs[from].editor.has_comment_draft(cx)
                && !self.tabs[from].editor.close_pending(cx)
            {
                self.remove_tab(id, window, cx);
            }
            self.activate(other, window, cx);
            return;
        }
        let mut tab = self.tabs.remove(from);
        if source != target {
            self.tab_departed(source, id, from, keep_empty);
        }
        tab.pane = target;
        tab.pinned = pinned;
        let indices = self.pane_indices(target);
        let slot = insertion.saturating_sub(usize::from(
            source == target
                && self.tabs[..from]
                    .iter()
                    .filter(|t| t.pane == source)
                    .count()
                    < insertion,
        ));
        let fixed = self.pinned_count(target);
        let slot = if pinned {
            slot.min(fixed)
        } else {
            slot.max(fixed)
        };
        let to = indices
            .get(slot)
            .copied()
            .unwrap_or_else(|| indices.last().map_or(self.tabs.len(), |i| i + 1));
        self.tabs.insert(to, tab);
        self.activate(id, window, cx);
    }
}
