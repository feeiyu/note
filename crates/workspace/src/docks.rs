//! One active panel per side. Panel placement is persisted in settings; open
//! state and preferred widths belong to this window, not individual tabs.
use super::*;
use gpui::prelude::*;
use settings::PanelPosition;

const DIVIDER: f32 = 6.;

#[derive(Clone, Copy, Debug, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub(super) enum DockShortcut {
    ToggleSide(PanelPosition),
    Show(Panel),
}

fn toggle_shortcut_id(side: PanelPosition) -> &'static str {
    match side {
        PanelPosition::Left => "workspace.toggle_left_dock",
        PanelPosition::Right => "workspace.toggle_right_dock",
    }
}

pub(super) fn init(cx: &mut App) {
    use DockShortcut::*;
    use settings::shortcuts::Shortcut;
    let workspace = Some("Workspace");
    settings::shortcuts::register(
        cx,
        [
            Shortcut::new(
                toggle_shortcut_id(PanelPosition::Left),
                ToggleSide(PanelPosition::Left),
                workspace,
                &["ctrl-shift-b", "cmd-shift-b"],
            ),
            Shortcut::new(
                toggle_shortcut_id(PanelPosition::Right),
                ToggleSide(PanelPosition::Right),
                workspace,
                &["ctrl-shift-r", "cmd-shift-r"],
            ),
            Shortcut::new(
                Panel::Project.show_label(),
                Show(Panel::Project),
                workspace,
                &["ctrl-shift-e", "cmd-shift-e"],
            ),
            Shortcut::new(
                Panel::Outline.show_label(),
                Show(Panel::Outline),
                workspace,
                &["ctrl-shift-o", "cmd-shift-o"],
            ),
            Shortcut::new(
                Panel::Comments.show_label(),
                Show(Panel::Comments),
                workspace,
                &["ctrl-shift-c", "cmd-shift-c"],
            ),
            Shortcut::new(
                Panel::Timeline.show_label(),
                Show(Panel::Timeline),
                workspace,
                &["ctrl-shift-t", "cmd-shift-t"],
            ),
            Shortcut::new(
                Panel::DrawingTools.show_label(),
                Show(Panel::DrawingTools),
                workspace,
                &["ctrl-shift-i", "cmd-shift-i"],
            ),
        ],
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Panel {
    Project,
    Search,
    Outline,
    DrawingTools,
    Comments,
    Timeline,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DockDocument {
    Markdown,
    Compare,
    Drawing,
    Other,
}

impl DockDocument {
    pub(super) fn of(document: Option<&DocumentView>, cx: &App) -> Self {
        match document {
            Some(DocumentView::Text(editor)) if editor.read(cx).is_markdown() => Self::Markdown,
            Some(DocumentView::Compare(_)) => Self::Compare,
            Some(DocumentView::Drawing(_)) => Self::Drawing,
            _ => Self::Other,
        }
    }
}

impl Panel {
    // Keep this in index order: dock positions are indexed by panel.
    const ALL: [Self; 6] = [
        Self::Project,
        Self::Search,
        Self::Outline,
        Self::DrawingTools,
        Self::Comments,
        Self::Timeline,
    ];

    fn index(self) -> usize {
        self as usize
    }

    fn button_order(
        side: PanelPosition,
        order: &settings::StatusBarPanelOrder,
    ) -> [Self; Self::ALL.len()] {
        let preferred = match side {
            PanelPosition::Left => &order.left,
            PanelPosition::Right => &order.right,
        };
        let mut panels = Self::ALL;
        // Stable sort keeps unlisted panels in their original order, except
        // that search defaults to the end of the left group.
        panels.sort_by_key(|panel| {
            let name = match panel {
                Self::Project => "project",
                Self::Search => "search",
                Self::Outline => "outline",
                Self::DrawingTools => "drawing_tools",
                Self::Comments => "comments",
                Self::Timeline => "timeline",
            };
            match preferred.iter().position(|id| id == name) {
                Some(index) => index,
                None if side == PanelPosition::Left && *panel == Self::Search => {
                    preferred.len() + 1
                }
                None => preferred.len(),
            }
        });
        panels
    }

    fn position(self, settings: &settings::Settings) -> PanelPosition {
        match self {
            Self::Project => settings.project_panel.dock,
            Self::Search => settings.search_panel.dock,
            Self::Outline => settings.outline_panel.dock,
            Self::DrawingTools => settings.drawing_tools_panel.dock,
            Self::Comments => settings.comments_panel.dock,
            Self::Timeline => settings.timeline_panel.dock,
        }
    }

    fn button(self) -> &'static str {
        match self {
            Self::Project => "toggle-project-panel",
            Self::Search => "toggle-project-search",
            Self::Outline => "toggle-outline-panel",
            Self::DrawingTools => "toggle-drawing-tools",
            Self::Comments => "toggle-comments",
            Self::Timeline => "toggle-timeline",
        }
    }

    fn show_label(self) -> &'static str {
        match self {
            Self::Project => "workspace.show_files",
            Self::Search => "project_search.title",
            Self::Outline => "workspace.show_outline",
            Self::DrawingTools => "drawing.show_tools",
            Self::Comments => "workspace.show_comments",
            Self::Timeline => "workspace.show_timeline",
        }
    }

    pub(super) fn available(self, kind: DockDocument) -> bool {
        match self {
            Self::Project | Self::Search => true,
            Self::Outline | Self::Timeline => {
                matches!(kind, DockDocument::Markdown | DockDocument::Compare)
            }
            Self::Comments => kind == DockDocument::Markdown,
            Self::DrawingTools => kind == DockDocument::Drawing,
        }
    }
}

fn side_index(side: PanelPosition) -> usize {
    match side {
        PanelPosition::Left => 0,
        PanelPosition::Right => 1,
    }
}

pub(super) struct Docks {
    positions: [PanelPosition; Panel::ALL.len()],
    sides: [SideDock; 2],
    focus: [FocusHandle; 2],
    drag: Option<(Panel, PanelPosition, Pixels, f32)>,
    menu: Option<Panel>,
    hovered: Option<Panel>,
    hover_visible: Option<Panel>,
    hover_task: Option<Task<()>>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct SideDock {
    width: f32,
    open: bool,
    // Drawing tools can replace the regular selection, but never open a closed side.
    selected: Option<Panel>,
    prefer_tools: bool,
}

impl SideDock {
    fn new(width: f32) -> Self {
        Self {
            width,
            open: false,
            selected: None,
            prefer_tools: true,
        }
    }

    fn restore_width(&mut self, width: f32) {
        if width.is_finite() && width > 0. {
            self.width = width.clamp(140., 10_000.);
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub(super) enum DockState {
    Current {
        sides: [SideDock; 2],
    },
    Legacy {
        widths: [f32; 2],
        active: [Option<Panel>; 2],
        search_width: Option<f32>,
        drawing_tools_width: Option<f32>,
        drawing_tools_open: Option<bool>,
        comments_width: Option<f32>,
    },
}

impl Docks {
    pub fn snapshot(&self) -> DockState {
        DockState::Current { sides: self.sides }
    }

    pub fn restore(&mut self, state: DockState) {
        match state {
            DockState::Current { sides } => {
                for (index, saved) in sides.into_iter().enumerate() {
                    let dock = &mut self.sides[index];
                    dock.restore_width(saved.width);
                    dock.open = saved.open;
                    dock.prefer_tools = saved.prefer_tools;
                    dock.selected = saved
                        .selected
                        .filter(|panel| side_index(self.positions[panel.index()]) == index);
                }
            }
            DockState::Legacy {
                widths: [project, outline],
                active,
                search_width,
                drawing_tools_width,
                drawing_tools_open,
                comments_width,
            } => {
                // Old sessions stored a width per panel. Prefer the active
                // panel's width, or the first saved width on a closed side.
                let saved_width = |panel| match panel {
                    Panel::Project => Some(project),
                    Panel::Outline => Some(outline),
                    Panel::Search => search_width,
                    Panel::DrawingTools => drawing_tools_width,
                    Panel::Comments => comments_width,
                    Panel::Timeline => None,
                };
                for (index, dock) in self.sides.iter_mut().enumerate() {
                    let on_side =
                        |panel: &Panel| side_index(self.positions[panel.index()]) == index;
                    dock.selected = active.into_iter().rev().flatten().find(on_side);
                    dock.open = dock.selected.is_some();
                    let width = dock
                        .selected
                        .into_iter()
                        .chain(Panel::ALL.into_iter().filter(on_side))
                        .find_map(saved_width);
                    if let Some(width) = width {
                        dock.restore_width(width);
                    }
                }
                self.dock_mut(Panel::DrawingTools).prefer_tools =
                    drawing_tools_open.unwrap_or(true);
            }
        }
        self.cancel_drag();
    }

    pub fn new(cx: &mut App) -> Self {
        let settings = settings::get(cx);
        let mut docks = Self {
            positions: Panel::ALL.map(|panel| panel.position(settings)),
            sides: [SideDock::new(240.), SideDock::new(300.)],
            focus: [cx.focus_handle(), cx.focus_handle()],
            drag: None,
            menu: None,
            hovered: None,
            hover_visible: None,
            hover_task: None,
        };
        docks.show(Panel::Project, false);
        docks
    }

    fn dock_mut(&mut self, panel: Panel) -> &mut SideDock {
        &mut self.sides[side_index(self.positions[panel.index()])]
    }

    pub(super) fn drawing_tools_visible(&self) -> bool {
        self.visible_panel(
            self.positions[Panel::DrawingTools.index()],
            DockDocument::Drawing,
        ) == Some(Panel::DrawingTools)
    }

    fn panel_tooltip(&self, panel: Panel, visible: bool) -> impl Fn(&App) -> SharedString + use<> {
        use settings::shortcuts::{display, hint};
        let side = self.positions[panel.index()];
        let label = if visible {
            match panel {
                Panel::Project => "workspace.close_files",
                Panel::Search => "project_search.hide",
                Panel::Outline => "workspace.close_outline",
                Panel::DrawingTools => "drawing.close_tools",
                Panel::Comments => "workspace.close_comments",
                Panel::Timeline => "workspace.close_timeline",
            }
        } else {
            panel.show_label()
        };
        move |cx| {
            let keys = if visible {
                hint(toggle_shortcut_id(side), cx)
            } else if panel == Panel::Search {
                Some(display(super::project_search_panel::SHORTCUT))
            } else {
                hint(label, cx)
            };
            let text = i18n::t!(label);
            match keys {
                Some(keys) => format!("{text} · {keys}").into(),
                None => text.into(),
            }
        }
    }

    fn visible_panel(&self, side: PanelPosition, kind: DockDocument) -> Option<Panel> {
        if !self.sides[side_index(side)].open {
            return None;
        }
        self.preferred_panel(side, kind)
    }

    fn preferred_panel(&self, side: PanelPosition, kind: DockDocument) -> Option<Panel> {
        let dock = &self.sides[side_index(side)];
        if kind == DockDocument::Drawing
            && dock.prefer_tools
            && self.positions[Panel::DrawingTools.index()] == side
        {
            return Some(Panel::DrawingTools);
        }
        // An unavailable selection (e.g. outline on an image tab) should not
        // collapse the side or overwrite the selection for the original tab.
        dock.selected
            .into_iter()
            .chain(Panel::ALL)
            .find(|panel| self.positions[panel.index()] == side && panel.available(kind))
    }

    pub(super) fn show(&mut self, panel: Panel, is_drawing: bool) {
        let dock = self.dock_mut(panel);
        dock.open = true;
        if panel == Panel::DrawingTools {
            dock.prefer_tools = true;
        } else {
            dock.selected = Some(panel);
            if is_drawing {
                dock.prefer_tools = false;
            }
        }
        self.dismiss();
    }

    fn close(&mut self, panel: Panel) {
        self.dock_mut(panel).open = false;
        self.dismiss();
    }

    pub(super) fn is_panel_visible(&self, panel: Panel, kind: DockDocument) -> bool {
        self.visible_panel(self.positions[panel.index()], kind) == Some(panel)
    }

    pub(super) fn toggle(&mut self, panel: Panel, kind: DockDocument) {
        if self.is_panel_visible(panel, kind) {
            self.close(panel);
        } else {
            self.show(panel, kind == DockDocument::Drawing);
        }
    }

    pub fn cancel_drag(&mut self) {
        self.drag = None;
        self.hovered = None;
        self.hover_visible = None;
        self.hover_task = None;
    }

    pub fn dismiss(&mut self) {
        self.cancel_drag();
        self.menu = None;
    }

    pub fn sync(&mut self, kind: DockDocument, cx: &App) {
        let settings = settings::get(cx);
        let positions = Panel::ALL.map(|panel| panel.position(settings));
        if positions == self.positions {
            return;
        }
        // Resolve both sides before moving anything, including the regular
        // selection temporarily covered by drawing tools.
        let moved = [PanelPosition::Left, PanelPosition::Right].map(|side| {
            let visible = self.visible_panel(side, kind);
            let dock = &mut self.sides[side_index(side)];
            let leaving = |panel: &Panel| positions[panel.index()] != side;
            let selected = dock.selected.take_if(|panel| leaving(panel));
            if !dock.open {
                return None;
            }
            if let Some(panel) = visible.filter(leaving) {
                dock.open = dock.selected.is_some();
                return Some(panel);
            }
            selected
        });
        self.positions = positions;
        for panel in moved.into_iter().flatten() {
            self.show(panel, kind == DockDocument::Drawing);
        }
        self.cancel_drag();
    }

    // Each dock is limited to half the space remaining after reserving the
    // document. This keeps both sides usable even when both are open.
    fn width(&self, side: PanelPosition, available: Pixels, scale: f32) -> Pixels {
        px(clamp_width(
            self.sides[side_index(side)].width * scale,
            f32::from(available),
            scale,
        ))
    }
}

fn clamp_width(width: f32, available: f32, scale: f32) -> f32 {
    let max = ((available - 260. * scale) / 2. - DIVIDER * scale).max(0.);
    width.clamp((140. * scale).min(max), max)
}

impl Workspace {
    pub(super) fn dock_shortcut(
        &mut self,
        action: &DockShortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.entry_page().is_some() {
            return;
        }
        let kind = self.menu_panels(cx);
        let was_immersive = self.exit_immersive(cx);
        let side = match *action {
            DockShortcut::ToggleSide(side) => {
                if self.docks.preferred_panel(side, kind).is_none() {
                    return;
                }
                let dock = &mut self.docks.sides[side_index(side)];
                dock.open = was_immersive || !dock.open;
                self.docks.dismiss();
                side
            }
            DockShortcut::Show(panel) => {
                if !panel.available(kind) || self.docks.is_panel_visible(panel, kind) {
                    return;
                }
                self.docks.show(panel, kind == DockDocument::Drawing);
                self.docks.positions[panel.index()]
            }
        };
        // Don't leave keyboard focus in a panel that is about to disappear.
        if self.docks.focus[side_index(side)].contains_focused(window, cx) {
            self.focus_workspace(window, cx);
        }
        cx.notify();
    }

    #[cfg(feature = "benchmarks")]
    pub fn benchmark_document(
        &mut self,
        comments_open: bool,
        cx: &mut Context<Self>,
    ) -> Entity<Editor> {
        self.docks.close(Panel::Project);
        if comments_open {
            self.docks.show(Panel::Comments, false);
        }
        cx.notify();
        self.active_menu_document().unwrap().text().unwrap().clone()
    }

    pub(super) fn open_project_panel(&mut self) {
        self.docks
            .show(Panel::Project, self.active_drawing().is_some());
    }

    pub(super) fn dock(
        &mut self,
        side: PanelPosition,
        document: Option<&DocumentView>,
        kind: DockDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel = self.docks.visible_panel(side, kind)?;
        let width = self
            .docks
            .width(side, window.viewport_size().width, ui::scale(cx));
        let padding = ui::scaled(ui::panel_padding(cx), cx);
        let card_width = (width - padding).max(px(0.));
        let wrap_card = |card| {
            div()
                .w(width)
                .h_full()
                .when(side == PanelPosition::Left, |panel| panel.pl(padding))
                .when(side == PanelPosition::Right, |panel| panel.pr(padding))
                .child(card)
                .into_any_element()
        };
        let content = match panel {
            Panel::Project => self.project_panel(width, window, cx).into_any_element(),
            Panel::Search => wrap_card(self.project_search_panel(card_width, window, cx)),
            Panel::Timeline => wrap_card(self.timeline_panel(card_width, cx)),
            Panel::Outline => wrap_card(match document? {
                DocumentView::Text(editor) => {
                    editor.update(cx, |editor, cx| editor.outline_panel(card_width, cx))
                }
                DocumentView::Compare(view) => {
                    view.update(cx, |view, cx| view.outline_panel(card_width, cx))
                }
                _ => return None,
            }),
            Panel::Comments => wrap_card(document?.text()?.update(cx, |editor, cx| {
                editor.comments_panel(card_width, window, cx)
            })),
            Panel::DrawingTools => wrap_card(
                document?
                    .drawing()?
                    .update(cx, |editor, cx| editor.tools_panel(card_width, cx)),
            ),
        };
        Some(
            div()
                .id(match side {
                    PanelPosition::Left => "left-dock",
                    PanelPosition::Right => "right-dock",
                })
                .track_focus(&self.docks.focus[side_index(side)])
                .debug_selector(move || {
                    match side {
                        PanelPosition::Left => "left-dock",
                        PanelPosition::Right => "right-dock",
                    }
                    .into()
                })
                .flex()
                .h_full()
                .flex_none()
                .relative()
                .child(div().h_full().child(content))
                .into_any_element(),
        )
    }

    /// Overlay handles after all cards: a left handle occupies editor padding
    /// and must not be painted underneath the editor's background.
    pub(super) fn dock_handles(
        &self,
        kind: DockDocument,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        [PanelPosition::Left, PanelPosition::Right]
            .into_iter()
            .filter_map(|side| {
                let panel = self.docks.visible_panel(side, kind)?;
                let width = self
                    .docks
                    .width(side, window.viewport_size().width, ui::scale(cx));
                Some(self.dock_divider(panel, side, width, cx).into_any_element())
            })
            .collect()
    }

    fn dock_divider(
        &self,
        panel: Panel,
        side: PanelPosition,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = theme::theme(cx);
        let entity = cx.entity().downgrade();
        let id = match panel {
            Panel::Project => "project-divider",
            Panel::Search => "project-search-divider",
            Panel::Outline => "pane-divider",
            Panel::DrawingTools => "drawing-tools-divider",
            Panel::Comments => "comments-divider",
            Panel::Timeline => "timeline-divider",
        };
        let gap = ui::panel_padding(cx);
        let hit_width = if gap > 0. { gap } else { DIVIDER };
        let offset = width - ui::scaled(if gap > 0. { 0. } else { DIVIDER / 2. }, cx);
        div()
            .id(id)
            .debug_selector(move || id.into())
            .group(id)
            .absolute()
            .top_0()
            .when(side == PanelPosition::Left, |divider| divider.left(offset))
            .when(side == PanelPosition::Right, |divider| {
                divider.right(offset)
            })
            .w(ui::u(hit_width))
            .h_full()
            .py(ui::u(gap))
            .flex()
            .justify_center()
            .flex_none()
            .cursor(CursorStyle::ResizeLeftRight)
            .on_hover(cx.listener(move |workspace, hovered: &bool, _, cx| {
                if (*hovered && workspace.docks.hovered == Some(panel))
                    || (!*hovered && workspace.docks.hovered != Some(panel))
                {
                    return;
                }
                workspace.docks.hover_task = None;
                workspace.docks.hover_visible = None;
                workspace.docks.hovered = hovered.then_some(panel);
                if *hovered {
                    workspace.docks.hover_task = Some(cx.spawn(async move |workspace, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(250))
                            .await;
                        workspace
                            .update(cx, |workspace, cx| {
                                if workspace.docks.hovered == Some(panel) {
                                    workspace.docks.hover_visible = Some(panel);
                                    cx.notify();
                                }
                            })
                            .ok();
                    }));
                }
                cx.notify();
            }))
            .child(
                div()
                    .debug_selector(move || format!("{id}-line"))
                    .w(px(1.))
                    .h_full()
                    .bg(rgb(theme.accent))
                    .opacity(
                        if self.docks.drag.is_some_and(|drag| drag.0 == panel)
                            || self.docks.hover_visible == Some(panel)
                        {
                            1.
                        } else {
                            0.
                        },
                    ),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |workspace, event: &MouseDownEvent, _, cx| {
                    workspace.docks.drag = Some((panel, side, event.position.x, f32::from(width)));
                    workspace.docks.menu = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        ui::observe_drag(window, entity, |workspace, event, window, cx| {
                            let Some((_, side, start, width)) = workspace.docks.drag else {
                                return false;
                            };
                            if let ui::DragEvent::Move(pos) = event {
                                let delta = f32::from(pos.x - start)
                                    * if side == PanelPosition::Left { 1. } else { -1. };
                                let scale = ui::scale(cx);
                                let width = clamp_width(
                                    width + delta,
                                    f32::from(window.viewport_size().width),
                                    scale,
                                ) / scale;
                                workspace.docks.sides[side_index(side)].width = width;
                            } else {
                                workspace.docks.drag = None;
                            }
                            true
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
    }

    pub(super) fn status_bar(
        &self,
        document: Option<&DocumentView>,
        kind: DockDocument,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = theme::theme(cx);
        let summary = document.and_then(|document| document.read(cx).status_summary(cx));
        let drawing = document.and_then(DocumentView::drawing);
        let buttons = |side, cx: &mut Context<Self>| {
            let mut buttons = Vec::new();
            for panel in Panel::button_order(side, &settings::get(cx).status_bar_panel_order) {
                if self.docks.positions[panel.index()] != side || !panel.available(kind) {
                    continue;
                }
                let visible = self.docks.visible_panel(side, kind) == Some(panel);
                buttons.push(
                    ui::panel_button(
                        panel.button(),
                        match panel {
                            Panel::Project => ui::Icon::Folder,
                            Panel::Search => ui::Icon::Search,
                            Panel::Outline => ui::Icon::ListTree,
                            Panel::DrawingTools => ui::Icon::SlidersHorizontal,
                            Panel::Comments => ui::Icon::MessageCircle,
                            Panel::Timeline => ui::Icon::History,
                        },
                        self.docks.panel_tooltip(panel, visible),
                        visible,
                        &theme,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|workspace, _, window, cx| {
                            // Let the dock change decide where search input focus goes.
                            if workspace.project_search.has_focus(window, cx)
                                || matches!(workspace.active_menu_document(),
                                    Some(DocumentView::Compare(view)) if view.read(cx).focus.is_focused(window))
                            {
                                window.prevent_default();
                            }
                        }),
                    )
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        if panel == Panel::Search && !visible {
                            workspace.show_project_search(
                                &super::project_search_panel::ShowProjectSearch,
                                window,
                                cx,
                            );
                        } else {
                            workspace.docks.toggle(panel, kind);
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |workspace, _, _, cx| {
                            workspace.docks.menu = Some(panel);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                );
            }
            buttons
        };
        div()
            .id("status-bar")
            .debug_selector(|| "status-bar".into())
            .h(ui::u(30.))
            .w_full()
            .flex_none()
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .text_size(ui::u(11.))
            .bg(rgb(ui::workspace_background(&theme, cx)))
            .text_color(rgb(theme.muted))
            .children(buttons(PanelPosition::Left, cx))
            .child(
                div()
                    .when(summary.is_some(), |summary| {
                        summary.debug_selector(|| "status-bar-summary".into())
                    })
                    .flex_1()
                    .min_w_0()
                    .text_right()
                    .truncate()
                    .children(summary),
            )
            .children(drawing.map(|view| view.update(cx, |e, cx| e.status_zoom(window, cx))))
            .children(buttons(PanelPosition::Right, cx))
            .into_any_element()
    }

    pub(super) fn panel_menu(
        &self,
        kind: DockDocument,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel = self.docks.menu?;
        if !panel.available(kind) {
            return None;
        }
        let theme = theme::theme(cx);
        let side = self.docks.positions[panel.index()];
        Some(
            div()
                .id("panel-position-menu")
                .debug_selector(|| "panel-position-menu".into())
                .absolute()
                .bottom(ui::u(32.))
                .occlude()
                .w(ui::u(168.))
                .p(ui::u(4.))
                .rounded(ui::u(8.))
                .text_size(ui::u(13.))
                .text_color(rgb(theme.text))
                .when(side == PanelPosition::Left, |menu| menu.left(ui::u(4.)))
                .when(side == PanelPosition::Right, |menu| menu.right(ui::u(4.)))
                .bg(rgb(theme.menu))
                .border_1()
                .border_color(rgb(theme.border))
                .shadow_md()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|workspace, _, _, cx| {
                    workspace.docks.menu = None;
                    cx.notify();
                }))
                .children([PanelPosition::Left, PanelPosition::Right].map(|target| {
                    let id = if target == PanelPosition::Left {
                        "move-panel-left"
                    } else {
                        "move-panel-right"
                    };
                    div()
                        .id(id)
                        .debug_selector(move || id.into())
                        .h(ui::u(28.))
                        .px(ui::u(8.))
                        .rounded(ui::u(4.))
                        .map(ui::menu_item(&theme, side == target))
                        .flex()
                        .items_center()
                        .gap(ui::u(8.))
                        .child(
                            div()
                                .size(ui::u(16.))
                                .flex_none()
                                .debug_selector(move || format!("{id}-icon"))
                                .child(
                                    match target {
                                        PanelPosition::Left => ui::Icon::PanelLeft,
                                        PanelPosition::Right => ui::Icon::PanelRight,
                                    }
                                    .element(rgb(theme.muted).into()),
                                ),
                        )
                        .child(div().flex_1().child(ui::menu_label(match target {
                            PanelPosition::Left => i18n::t!("workspace.dock_left"),
                            PanelPosition::Right => i18n::t!("workspace.dock_right"),
                        })))
                        .child(
                            div()
                                .size(ui::u(16.))
                                .flex_none()
                                .when(side == target, |mark| {
                                    mark.debug_selector(move || format!("{id}-checked"))
                                        .child(ui::Icon::Check.element(rgb(theme.muted).into()))
                                }),
                        )
                        .on_click(cx.listener(move |workspace, _, _, cx| {
                            cx.stop_propagation();
                            settings::update(cx, |settings| match panel {
                                Panel::Project => settings.project_panel.dock = target,
                                Panel::Search => settings.search_panel.dock = target,
                                Panel::Outline => settings.outline_panel.dock = target,
                                Panel::DrawingTools => settings.drawing_tools_panel.dock = target,
                                Panel::Comments => settings.comments_panel.dock = target,
                                Panel::Timeline => settings.timeline_panel.dock = target,
                            });
                            workspace.docks.sync(kind, cx);
                            if settings::error(cx).is_none() {
                                workspace.docks.menu = None;
                            }
                            cx.notify();
                        }))
                }))
                .children(settings::error(cx).map(|error| div().p_2().child(error.to_owned())))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{DockDocument, Panel, PanelPosition, Workspace, clamp_width};
    use gpui::{MouseButton, TestAppContext, point, px, size};

    #[gpui::test]
    fn hovering_panel_buttons_shows_the_effective_click_shortcut(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| {
                s.language = settings::Language::English;
                s.key_bindings = serde_json::from_str(
                    r#"{"workspace.toggle_left_dock":"f8","workspace.toggle_right_dock":"f9",
                        "workspace.show_files":"ctrl-k e","workspace.show_comments":null,
                        "drawing.show_tools":"f7"}"#,
                )
                .unwrap();
            });
        });
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_resize(size(px(1200.), px(800.)));
        visual.run_until_parked();
        let hover = |visual: &mut gpui::VisualTestContext, panel: Panel, tip: &'static str| {
            let center = visual.debug_bounds(panel.button()).unwrap().center();
            visual.simulate_mouse_move(center, None, Default::default());
            visual.run_until_parked();
            visual
                .executor()
                .advance_clock(std::time::Duration::from_secs(1));
            visual.run_until_parked();
            assert!(visual.debug_bounds(tip).is_some(), "missing {tip}");
        };
        hover(visual, Panel::Project, "tooltip:Close file panel · F8");
        hover(
            visual,
            Panel::Search,
            if cfg!(target_os = "macos") {
                "tooltip:Find in Files · Cmd-Shift-F"
            } else {
                "tooltip:Find in Files · Ctrl-Shift-F"
            },
        );
        hover(
            visual,
            Panel::Outline,
            if cfg!(target_os = "macos") {
                "tooltip:Open outline panel · Cmd-Shift-O"
            } else {
                "tooltip:Open outline panel · Ctrl-Shift-O"
            },
        );
        hover(
            visual,
            Panel::Timeline,
            if cfg!(target_os = "macos") {
                "tooltip:Open timeline panel · Cmd-Shift-T"
            } else {
                "tooltip:Open timeline panel · Ctrl-Shift-T"
            },
        );
        hover(visual, Panel::Comments, "tooltip:Open comments panel");
        visual.simulate_keystrokes("f8 f9");
        hover(visual, Panel::Project, "tooltip:Open file panel · Ctrl-K E");
        hover(visual, Panel::Comments, "tooltip:Close comments panel · F9");
        workspace.update_in(visual, |w, window, cx| w.add_drawing(None, window, cx));
        hover(
            visual,
            Panel::DrawingTools,
            "tooltip:Show element properties · F7",
        );
        visual.simulate_keystrokes("ctrl-shift-i");
        assert!(visual.debug_bounds("drawing-tools-panel").is_none());
        visual.simulate_keystrokes("f7");
        assert!(visual.debug_bounds("drawing-tools-panel").is_some());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn dock_shortcuts_toggle_sides_but_only_open_named_panels(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_resize(size(px(1200.), px(800.)));
        visual.run_until_parked();
        visual.simulate_keystrokes("ctrl-shift-r");
        assert!(visual.debug_bounds("comments-card").is_some());
        visual.simulate_keystrokes("ctrl-shift-o ctrl-shift-o");
        assert!(visual.debug_bounds("outline-card").is_some());
        assert!(!visual.did_prompt_for_paths());
        visual.simulate_keystrokes("ctrl-shift-b");
        assert!(visual.debug_bounds("left-dock").is_none());
        assert!(visual.debug_bounds("comments-card").is_some());
        visual.simulate_keystrokes("ctrl-shift-r ctrl-shift-b");
        assert!(visual.debug_bounds("right-dock").is_none());
        assert!(visual.debug_bounds("outline-card").is_some());
        visual.simulate_keystrokes("ctrl-shift-c ctrl-shift-c");
        assert!(visual.debug_bounds("comments-card").is_some());
        visual.simulate_keystrokes("ctrl-shift-t ctrl-shift-t");
        assert!(visual.debug_bounds("timeline-card").is_some());
        assert!(visual.debug_bounds("outline-card").is_none());
        assert!(visual.debug_bounds("comments-card").is_some());
        visual.simulate_keystrokes("ctrl-shift-e ctrl-shift-e");
        assert!(visual.debug_bounds("project-panel").is_some());
        workspace.update_in(visual, |w, window, cx| {
            window.focus(w.folders.focus.as_ref().unwrap(), cx);
        });
        visual.simulate_keystrokes("ctrl-shift-b");
        assert!(visual.debug_bounds("left-dock").is_none());
        visual.simulate_keystrokes("ctrl-shift-b");
        assert!(visual.debug_bounds("project-panel").is_some());

        workspace.update_in(visual, |w, window, cx| w.add_drawing(None, window, cx));
        visual.simulate_keystrokes("ctrl-shift-o ctrl-shift-c ctrl-shift-r");
        assert!(visual.debug_bounds("drawing-tools-panel").is_some());
        assert!(visual.debug_bounds("right-dock").is_none());
        visual.simulate_keystrokes("ctrl-shift-e");
        assert!(visual.debug_bounds("project-panel").is_some());
        visual.simulate_keystrokes("ctrl-shift-i ctrl-shift-i");
        assert!(visual.debug_bounds("drawing-tools-panel").is_some());
        visual.simulate_keystrokes("ctrl-tab");
        assert!(visual.debug_bounds("comments-card").is_some());
        visual.simulate_keystrokes("ctrl-shift-b ctrl-shift-i");
        assert!(visual.debug_bounds("left-dock").is_none());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn dock_shortcuts_follow_placement_and_live_key_overrides(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"outline_panel":{"dock":"right"},"key_bindings":{
                "workspace.show_outline":"ctrl-k o","workspace.toggle_right_dock":null
            }}"#,
        )
        .unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(path, cx);
        });
        let (_, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_resize(size(px(1200.), px(800.)));
        visual.run_until_parked();
        visual.simulate_keystrokes("ctrl-shift-o");
        assert!(visual.debug_bounds("right-dock").is_none());
        visual.simulate_keystrokes("ctrl-k o");
        assert!(visual.debug_bounds("outline-card").is_some());
        assert!(visual.debug_bounds("project-panel").is_some());
        visual.simulate_keystrokes("ctrl-shift-r");
        assert!(visual.debug_bounds("outline-card").is_some());
        visual.update(|_, cx| settings::update(cx, |s| s.key_bindings.clear()));
        visual.simulate_keystrokes("ctrl-shift-r");
        assert!(visual.debug_bounds("right-dock").is_none());
        visual.simulate_keystrokes("ctrl-shift-o");
        assert!(visual.debug_bounds("outline-card").is_some());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn search_follows_document_tools_on_the_left_by_default(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_resize(size(px(1200.), px(800.)));
        visual.run_until_parked();
        let project = visual.debug_bounds("toggle-project-panel").unwrap();
        let outline = visual.debug_bounds("toggle-outline-panel").unwrap();
        let search = visual.debug_bounds("toggle-project-search").unwrap();
        assert!(project.right() < outline.left() && outline.right() < search.left());

        workspace.update_in(visual, |w, window, cx| w.add_drawing(None, window, cx));
        visual.run_until_parked();
        let tools = visual.debug_bounds("toggle-drawing-tools").unwrap();
        let search = visual.debug_bounds("toggle-project-search").unwrap();
        assert!(tools.right() < search.left());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn panel_buttons_follow_each_sides_order_when_moved(cx: &mut TestAppContext) {
        let config = tempfile::tempdir().unwrap();
        let path = config.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"status_bar_panel_order":{
                "left":["comments","future","search","outline","search"],
                "right":["comments","search"]
            }}"#,
        )
        .unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (_, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_resize(size(px(1200.), px(800.)));
        visual.run_until_parked();
        let search = visual.debug_bounds("toggle-project-search").unwrap();
        let outline = visual.debug_bounds("toggle-outline-panel").unwrap();
        let project = visual.debug_bounds("toggle-project-panel").unwrap();
        let comments = visual.debug_bounds("toggle-comments").unwrap();
        assert!(search.right() < outline.left() && outline.right() < project.left());
        assert!(project.right() < px(600.) && comments.left() > px(600.));

        visual.simulate_mouse_down(search.center(), MouseButton::Right, Default::default());
        visual.simulate_mouse_up(search.center(), MouseButton::Right, Default::default());
        let target = visual.debug_bounds("move-panel-right").unwrap().center();
        visual.simulate_click(target, Default::default());
        visual.run_until_parked();
        let comments = visual.debug_bounds("toggle-comments").unwrap();
        let search = visual.debug_bounds("toggle-project-search").unwrap();
        assert!(comments.right() < search.left());
        let saved: settings::Settings =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(saved.search_panel.dock, PanelPosition::Right);
        assert_eq!(saved.status_bar_panel_order.right, ["comments", "search"]);
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn each_side_stays_closed_across_tab_types_and_restore(cx: &mut TestAppContext) {
        let config = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(config.path().join("settings.json"), cx);
            for side in [PanelPosition::Left, PanelPosition::Right] {
                settings::update(cx, |settings| {
                    settings.outline_panel.dock = side;
                    settings.drawing_tools_panel.dock = side;
                });
                let mut docks = super::Docks::new(cx);
                let other = if side == PanelPosition::Left {
                    Panel::Comments
                } else {
                    Panel::Project
                };
                docks.show(other, false);
                docks.show(Panel::Outline, false);
                assert!(docks.drawing_tools_visible());
                docks.toggle(Panel::DrawingTools, DockDocument::Drawing);
                assert_eq!(docks.visible_panel(side, DockDocument::Drawing), None);
                assert_eq!(docks.visible_panel(side, DockDocument::Markdown), None);
                assert!(docks.is_panel_visible(other, DockDocument::Markdown));

                let mut restored = super::Docks::new(cx);
                restored.restore(docks.snapshot());
                assert_eq!(restored.visible_panel(side, DockDocument::Markdown), None);
                assert!(!restored.drawing_tools_visible());
                restored.toggle(Panel::DrawingTools, DockDocument::Drawing);
                assert!(restored.is_panel_visible(Panel::Outline, DockDocument::Markdown));
                restored.toggle(Panel::Outline, DockDocument::Markdown);
                assert!(!restored.drawing_tools_visible());
                assert!(restored.is_panel_visible(other, DockDocument::Markdown));
            }
        });
    }

    #[gpui::test]
    fn restore_validates_side_widths_and_migrates_active_panels(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut docks = super::Docks::new(cx);
            let mut sides = docks.sides;
            sides[0].width = f32::NAN;
            sides[1].width = -10.;
            docks.restore(super::DockState::Current { sides });
            assert_eq!(docks.sides.map(|dock| dock.width), [240., 300.]);

            let legacy_state = r#"{"widths":[320,275],"active":["Project","Outline"]}"#;
            docks.restore(serde_json::from_str(legacy_state).unwrap());
            // Both panels default to the same side: only one stays active.
            assert_eq!(docks.sides[0].width, 275.);
            assert!(docks.is_panel_visible(Panel::Outline, DockDocument::Markdown));
            assert!(!docks.sides[1].open);

            let legacy_state = r#"{"widths":[320,275],"active":["Search","Comments"],
                "search_width":360,"comments_width":410,"drawing_tools_open":false}"#;
            docks.restore(serde_json::from_str(legacy_state).unwrap());
            assert_eq!(docks.sides.map(|dock| dock.width), [360., 410.]);
            assert!(docks.is_panel_visible(Panel::Search, DockDocument::Drawing));
            assert!(docks.is_panel_visible(Panel::Comments, DockDocument::Markdown));

            let closed = r#"{"widths":[320,275],"active":[null,null],"comments_width":410}"#;
            docks.restore(serde_json::from_str(closed).unwrap());
            assert_eq!(docks.sides.map(|dock| dock.width), [320., 410.]);
            assert!(!docks.drawing_tools_visible());
            assert!(!docks.sides[1].open);
        });
    }

    #[gpui::test]
    fn one_panel_per_side_and_right_click_moves_persist(cx: &mut TestAppContext) {
        let config = tempfile::tempdir().unwrap();
        let path = config.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (workspace, visual) = cx.add_window_view(Workspace::with_empty_document);
        visual.simulate_resize(size(px(1200.), px(800.)));
        visual.run_until_parked();
        assert!(visual.debug_bounds("project-panel").is_some());
        let blank = visual.debug_bounds("directory-entries").unwrap().center();
        visual.simulate_mouse_down(blank, MouseButton::Right, Default::default());
        visual.simulate_mouse_up(blank, MouseButton::Right, Default::default());
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.folders.menu.is_none());
            assert!(workspace.docks.menu.is_none());
        });
        let outline = visual
            .debug_bounds("toggle-outline-panel")
            .unwrap()
            .center();
        visual.simulate_click(outline, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("outline-card").is_some());
        let blank = visual.debug_bounds("outline-card").unwrap().center();
        visual.simulate_mouse_down(blank, MouseButton::Right, Default::default());
        visual.simulate_mouse_up(blank, MouseButton::Right, Default::default());
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert!(workspace.docks.menu.is_none());
        });
        let button = visual
            .debug_bounds("toggle-project-panel")
            .unwrap()
            .center();
        visual.simulate_click(button, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("project-panel").is_some());
        assert!(visual.debug_bounds("outline-card").is_none());
        let card = visual.debug_bounds("directory-card").unwrap();
        let document = visual.debug_bounds("document-group").unwrap();
        let divider = visual.debug_bounds("project-divider").unwrap();
        let line = visual.debug_bounds("project-divider-line").unwrap();
        assert_eq!(document.left() - card.right(), px(5.));
        assert_eq!(line.size.width, px(1.));
        assert_eq!(line.center().x, (card.right() + document.left()) / 2.);
        visual.simulate_mouse_move(divider.center(), None, Default::default());
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert_eq!(workspace.docks.hover_visible, None);
        });
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(200));
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert_eq!(workspace.docks.hover_visible, None);
        });
        // Moving within the handle must not restart the delay.
        visual.simulate_mouse_move(
            divider.center() + point(px(0.), px(10.)),
            None,
            Default::default(),
        );
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(100));
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert_eq!(workspace.docks.hover_visible, Some(Panel::Project));
        });
        visual.simulate_mouse_move(button, None, Default::default());
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, _| {
            assert_eq!(workspace.docks.hover_visible, None);
        });
        visual.simulate_mouse_down(button, MouseButton::Right, Default::default());
        visual.simulate_mouse_up(button, MouseButton::Right, Default::default());
        visual.run_until_parked();
        let menu = visual.debug_bounds("panel-position-menu").unwrap();
        assert_eq!(menu.size.width, px(168.));
        for (id, icon_id) in [
            ("move-panel-left", "move-panel-left-icon"),
            ("move-panel-right", "move-panel-right-icon"),
        ] {
            let row = visual.debug_bounds(id).unwrap();
            let icon = visual.debug_bounds(icon_id).unwrap();
            assert_eq!(row.size.height, px(28.));
            assert_eq!(icon.size, size(px(16.), px(16.)));
            assert_eq!(icon.left() - row.left(), px(8.));
            assert_eq!(icon.center().y, row.center().y);
        }
        assert!(visual.debug_bounds("move-panel-left-checked").is_some());
        assert!(visual.debug_bounds("move-panel-right-checked").is_none());
        let target = visual.debug_bounds("move-panel-right").unwrap().center();
        visual.simulate_click(target, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("panel-position-menu").is_none());
        workspace.read_with(visual, |workspace, cx| {
            assert!(
                workspace
                    .docks
                    .is_panel_visible(Panel::Project, DockDocument::Markdown)
            );
            assert_eq!(settings::get(cx).project_panel.dock, PanelPosition::Right);
        });
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("\"right\"")
        );
        let button = visual
            .debug_bounds("toggle-outline-panel")
            .unwrap()
            .center();
        visual.simulate_click(button, Default::default());
        visual.run_until_parked();
        let project = visual.debug_bounds("project-panel").unwrap();
        let outline = visual.debug_bounds("outline-card").unwrap();
        let document = visual.debug_bounds("editor-card").unwrap();
        let status = visual.debug_bounds("status-bar").unwrap();
        assert!(outline.right() < document.left());
        assert!(project.left() > document.right());
        assert!(status.left() <= outline.left());
        assert!(status.right() >= project.right());
        assert!(status.top() >= project.bottom());

        // A right dock grows when its left divider is dragged to the left.
        let start = visual.debug_bounds("project-divider").unwrap().center();
        visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(
            start - point(px(50.), px(0.)),
            MouseButton::Left,
            Default::default(),
        );
        visual.simulate_mouse_up(
            start - point(px(500.), px(0.)),
            MouseButton::Left,
            Default::default(),
        );
        visual.run_until_parked();
        assert_eq!(
            visual.debug_bounds("project-panel").unwrap().size.width,
            project.size.width + px(50.)
        );

        // Moving an active panel into an occupied dock replaces that panel.
        let button = visual
            .debug_bounds("toggle-project-panel")
            .unwrap()
            .center();
        visual.simulate_mouse_down(button, MouseButton::Right, Default::default());
        visual.simulate_mouse_up(button, MouseButton::Right, Default::default());
        assert!(visual.debug_bounds("move-panel-left-checked").is_none());
        assert!(visual.debug_bounds("move-panel-right-checked").is_some());
        let target = visual.debug_bounds("move-panel-left").unwrap().center();
        visual.simulate_click(target, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("project-panel").is_some());
        assert!(visual.debug_bounds("outline-card").is_none());
        assert!(visual.debug_bounds("right-dock").is_none());
        visual.update(|window, _| window.remove_window());
    }

    #[test]
    fn scaled_widths_leave_room_for_the_document() {
        for scale in [1., 1.5, 2.] {
            assert_eq!(clamp_width(0., 1200. * scale, scale), 140. * scale);
            assert_eq!(clamp_width(9999., 1200. * scale, scale), 464. * scale);
            assert_eq!(clamp_width(240. * scale, 260. * scale, scale), 0.);
        }
    }
}
