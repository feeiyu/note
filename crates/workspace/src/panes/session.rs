use super::*;

// Serialized indices refer only to this checkpoint's document rows. In
// particular an untitled document has no path that could serve as a key.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Layout {
    root: Node,
    active: PaneId,
    zoom: bool,
    tabs: Vec<SavedTab>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct SavedTab {
    pane: PaneId,
    document: usize,
    pinned: bool,
    selected: bool,
    text: Option<TextView>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct TextView {
    cursor: usize,
    anchor: usize,
    source: bool,
    scroll: editor::ScrollPosition,
    folds: editor::OutlineFolds,
}

impl Workspace {
    pub(crate) fn pane_snapshot(
        &self,
        indices: &BTreeMap<usize, usize>,
        cx: &App,
    ) -> Option<Layout> {
        if self.panes.entries.len() == 1 && indices.len() == self.tabs.len() {
            return None;
        }
        let tabs = self
            .tabs
            .iter()
            .filter_map(|t| {
                let document = *indices.get(&t.document)?;
                let text = t.editor.text().map(|e| {
                    let e = e.read(cx);
                    let (cursor, anchor, source) = e.recovery_view();
                    TextView {
                        cursor,
                        anchor,
                        source,
                        scroll: e.recovery_scroll(),
                        folds: e.outline_folds(),
                    }
                });
                Some(SavedTab {
                    pane: t.pane,
                    document,
                    pinned: t.pinned,
                    selected: self.panes.entries[&t.pane].selected == Some(t.id),
                    text,
                })
            })
            .collect::<Vec<_>>();
        if tabs.is_empty() {
            return None;
        }
        let mut root = self.panes.root.clone();
        for &pane in self.panes.entries.keys() {
            if !tabs.iter().any(|t| t.pane == pane) && self.panes.entries[&pane].selected.is_some()
            {
                root.remove(pane);
            }
        }
        let active = if self.panes.entries[&self.panes.active].selected.is_none()
            || tabs.iter().any(|t| t.pane == self.panes.active)
        {
            self.panes.active
        } else {
            tabs[0].pane
        };
        Some(Layout {
            root,
            active,
            zoom: self.panes.zoom,
            tabs,
        })
    }

    pub(crate) fn restore_panes(
        &mut self,
        layout: Layout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut entries = BTreeMap::new();
        // Validate everything before moving a tab. A bad layout must never
        // prevent the flat list of recovered documents from opening.
        fn valid(node: &Node, entries: &mut BTreeMap<PaneId, Pane>) -> bool {
            match node {
                Node::Pane(id) => {
                    *id < usize::MAX / 2 && entries.insert(*id, Pane::default()).is_none()
                }
                Node::Axis { children, .. } => {
                    children.len() >= 2
                        && children.iter().all(|(weight, n)| {
                            weight.is_finite()
                                && *weight > 0.
                                && *weight <= children.len() as f32
                                && valid(n, entries)
                        })
                }
            }
        }
        if !valid(&layout.root, &mut entries) || !entries.contains_key(&layout.active) {
            return;
        }
        let mut seen = vec![false; self.tabs.len()];
        for t in &layout.tabs {
            if !entries.contains_key(&t.pane)
                || t.document >= self.tabs.len()
                || (seen[t.document] && self.tabs[t.document].editor.text().is_none())
            {
                return;
            }
            seen[t.document] = true;
        }
        if seen.contains(&false) {
            return;
        }
        let next = entries.keys().next_back().unwrap() + 1;
        self.panes = Panes {
            root: layout.root,
            active: layout.active,
            next,
            zoom: layout.zoom && entries.len() > 1,
            entries,
            drag: None,
            hover: divider::Hover::default(),
        };
        let ids = self.tabs.iter().map(|t| t.id).collect::<Vec<_>>();
        seen.fill(false);
        let mut order = BTreeMap::new();
        let mut selected = BTreeMap::new();
        for (position, saved) in layout.tabs.into_iter().enumerate() {
            let index = if std::mem::replace(&mut seen[saved.document], true) {
                self.duplicate_text(ids[saved.document], saved.pane, window, cx);
                self.tabs.len() - 1
            } else {
                saved.document
            };
            let tab = &mut self.tabs[index];
            tab.pane = saved.pane;
            tab.pinned = saved.pinned;
            order.insert(tab.id, position);
            if saved.selected {
                selected.insert(saved.pane, tab.id);
            }
            selected.entry(saved.pane).or_insert(tab.id);
            if let Some(view) = saved.text
                && let Some(e) = tab.editor.text()
            {
                e.update(cx, |e, cx| {
                    e.restore_view(view.cursor, view.anchor, view.source, cx);
                    e.restore_scroll(view.scroll, cx);
                    e.restore_outline_folds(view.folds);
                });
            }
        }
        self.tabs.sort_by_key(|t| (t.pane, !t.pinned, order[&t.id]));
        for (pane, id) in selected {
            self.panes.entries.get_mut(&pane).unwrap().selected = Some(id);
            if let Some(index) = self.tabs.iter().position(|t| t.id == id) {
                self.scroll_to_tab(index);
            }
        }
        self.focus_pane(layout.active, window, cx);
    }
}
