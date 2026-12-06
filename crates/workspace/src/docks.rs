//! One active panel per side. Panel placement is persisted in settings; open
//! state and preferred widths belong to this window, not individual tabs.
use super::*;
use gpui::prelude::*;
use settings::PanelPosition;

const DIVIDER: f32 = 6.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Panel {
    Project,
    Search,
    Outline,
    DrawingTools,
    Comments,
}

impl Panel {
    const ALL: [Self; 5] = [
        Self::Project,
        Self::Search,
        Self::Outline,
        Self::DrawingTools,
        Self::Comments,
    ];

    fn index(self) -> usize {
        self as usize
    }

    fn position(self, settings: &settings::Settings) -> PanelPosition {
        match self {
            Self::Project => settings.project_panel.dock,
            Self::Search => settings.search_panel.dock,
            Self::Outline => settings.outline_panel.dock,
            Self::DrawingTools => settings.drawing_tools_panel.dock,
            Self::Comments => settings.comments_panel.dock,
        }
    }

    fn default_width(self) -> f32 {
        match self {
            Self::Project => 240.,
            Self::Search => default_search_width(),
            Self::Outline => 224.,
            Self::DrawingTools => default_drawing_tools_width(),
            Self::Comments => default_comments_width(),
        }
    }

    fn button(self) -> &'static str {
        match self {
            Self::Project => "toggle-project-panel",
            Self::Search => "toggle-project-search",
            Self::Outline => "toggle-outline-panel",
            Self::DrawingTools => "toggle-drawing-tools",
            Self::Comments => "toggle-comments",
        }
    }

    pub(super) fn available(self, is_markdown: bool, is_drawing: bool) -> bool {
        match self {
            Self::Project | Self::Search => true,
            Self::Outline | Self::Comments => is_markdown,
            Self::DrawingTools => is_drawing,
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
    active: [Option<Panel>; 2],
    drawing_tools_open: bool,
    widths: [f32; Panel::ALL.len()],
    drag: Option<(Panel, PanelPosition, Pixels, f32)>,
    menu: Option<Panel>,
    hovered: Option<Panel>,
    hover_visible: Option<Panel>,
    hover_task: Option<Task<()>>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct DockState {
    // Project and outline widths in the original session format, in logical UI units.
    widths: [f32; 2],
    active: [Option<Panel>; 2],
    #[serde(default = "default_search_width")]
    search_width: f32,
    #[serde(default = "default_drawing_tools_width")]
    drawing_tools_width: f32,
    #[serde(default = "default_drawing_tools_open")]
    drawing_tools_open: bool,
    #[serde(default = "default_comments_width")]
    comments_width: f32,
}

fn default_comments_width() -> f32 {
    300.
}

fn default_search_width() -> f32 {
    300.
}

fn default_drawing_tools_width() -> f32 {
    224.
}

fn default_drawing_tools_open() -> bool {
    true
}

impl Docks {
    pub fn snapshot(&self) -> DockState {
        DockState {
            widths: [
                self.widths[Panel::Project.index()],
                self.widths[Panel::Outline.index()],
            ],
            active: self.active,
            search_width: self.widths[Panel::Search.index()],
            drawing_tools_width: self.widths[Panel::DrawingTools.index()],
            drawing_tools_open: self.drawing_tools_open,
            comments_width: self.widths[Panel::Comments.index()],
        }
    }

    pub fn restore(&mut self, state: DockState) {
        let [project, outline] = state.widths;
        for (panel, saved) in [
            (Panel::Project, project),
            (Panel::Search, state.search_width),
            (Panel::Outline, outline),
            (Panel::DrawingTools, state.drawing_tools_width),
            (Panel::Comments, state.comments_width),
        ] {
            if saved.is_finite() && saved > 0. {
                self.widths[panel.index()] = saved.clamp(140., 10_000.);
            }
        }
        self.active = [None, None];
        self.drawing_tools_open = state.drawing_tools_open;
        // Use current settings for placement, preserving one panel per side.
        for panel in state.active.into_iter().flatten() {
            if panel != Panel::DrawingTools {
                self.open(panel);
            }
        }
        self.cancel_drag();
    }

    pub fn new(cx: &App) -> Self {
        let settings = settings::get(cx);
        let mut docks = Self {
            positions: Panel::ALL.map(|panel| panel.position(settings)),
            active: [None, None],
            drawing_tools_open: default_drawing_tools_open(),
            widths: Panel::ALL.map(Panel::default_width),
            drag: None,
            menu: None,
            hovered: None,
            hover_visible: None,
            hover_task: None,
        };
        docks.open(Panel::Project);
        docks
    }

    fn active_panel(&self, side: PanelPosition) -> Option<Panel> {
        self.active[side_index(side)]
    }

    fn visible(&self, panel: Panel) -> bool {
        self.active_panel(self.positions[panel.index()]) == Some(panel)
    }

    pub(super) fn drawing_tools_visible(&self) -> bool {
        self.visible_panel(self.positions[Panel::DrawingTools.index()], false, true)
            == Some(Panel::DrawingTools)
    }

    pub(super) fn show_drawing_tools(&mut self) {
        // Leave the regular dock active underneath so it returns when tools close.
        self.drawing_tools_open = true;
        self.dismiss();
    }

    fn visible_panel(
        &self,
        side: PanelPosition,
        is_markdown: bool,
        is_drawing: bool,
    ) -> Option<Panel> {
        // A drawing may temporarily use an occupied side without changing
        // the normal dock layout when returning to Markdown.
        if is_drawing
            && self.drawing_tools_open
            && self.positions[Panel::DrawingTools.index()] == side
        {
            return Some(Panel::DrawingTools);
        }
        self.active_panel(side)
            .filter(|panel| panel.available(is_markdown, is_drawing))
    }

    fn open(&mut self, panel: Panel) {
        self.active[side_index(self.positions[panel.index()])] = Some(panel);
        self.cancel_drag();
    }

    pub(super) fn show(&mut self, panel: Panel, is_drawing: bool) {
        if panel == Panel::DrawingTools {
            self.show_drawing_tools();
        } else {
            if is_drawing {
                self.hide_tools_on(self.positions[panel.index()]);
            }
            self.open(panel);
            self.menu = None;
        }
    }

    fn close(&mut self, panel: Panel) {
        if panel == Panel::DrawingTools {
            self.drawing_tools_open = false;
        } else if self.visible(panel) {
            self.active[side_index(self.positions[panel.index()])] = None;
        }
        self.dismiss();
    }

    fn hide_tools_on(&mut self, side: PanelPosition) {
        if self.positions[Panel::DrawingTools.index()] == side {
            self.drawing_tools_open = false;
        }
    }

    pub(super) fn is_panel_visible(
        &self,
        panel: Panel,
        is_markdown: bool,
        is_drawing: bool,
    ) -> bool {
        self.visible_panel(self.positions[panel.index()], is_markdown, is_drawing) == Some(panel)
    }

    pub(super) fn toggle(&mut self, panel: Panel, is_markdown: bool, is_drawing: bool) {
        if self.is_panel_visible(panel, is_markdown, is_drawing) {
            self.close(panel);
        } else {
            self.show(panel, is_drawing);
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

    pub fn sync(&mut self, cx: &App) {
        let settings = settings::get(cx);
        let positions = Panel::ALL.map(|panel| panel.position(settings));
        if positions != self.positions {
            let previous = self.positions;
            self.positions = positions;
            let active = std::mem::take(&mut self.active);
            // A moved active panel replaces the destination's current panel.
            for moved in [false, true] {
                for panel in active.into_iter().flatten() {
                    let index = panel.index();
                    if (previous[index] != positions[index]) == moved {
                        self.open(panel);
                    }
                }
            }
            self.drag = None;
        }
    }

    // Each dock is limited to half the space remaining after reserving the
    // document. This keeps both sides usable even when both are open.
    fn width(&self, panel: Panel, available: Pixels, scale: f32) -> Pixels {
        px(clamp_width(
            self.widths[panel.index()] * scale,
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
        markdown_editor: Option<&Entity<Editor>>,
        drawing_editor: Option<&Entity<drawing_ui::DrawingEditor>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel =
            self.docks
                .visible_panel(side, markdown_editor.is_some(), drawing_editor.is_some())?;
        let width = self
            .docks
            .width(panel, window.viewport_size().width, ui::scale(cx));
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
            Panel::Outline => wrap_card(
                markdown_editor?.update(cx, |editor, cx| editor.outline_panel(card_width, cx)),
            ),
            Panel::Comments => wrap_card(markdown_editor?.update(cx, |editor, cx| {
                editor.comments_panel(card_width, window, cx)
            })),
            Panel::DrawingTools => wrap_card(
                drawing_editor?.update(cx, |editor, cx| editor.tools_panel(card_width, cx)),
            ),
        };
        Some(
            div()
                .id(match side {
                    PanelPosition::Left => "left-dock",
                    PanelPosition::Right => "right-dock",
                })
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
        is_markdown: bool,
        is_drawing: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        [PanelPosition::Left, PanelPosition::Right]
            .into_iter()
            .filter_map(|side| {
                let panel = self.docks.visible_panel(side, is_markdown, is_drawing)?;
                let width = self
                    .docks
                    .width(panel, window.viewport_size().width, ui::scale(cx));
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
                        let moving = entity.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase != DispatchPhase::Capture {
                                return;
                            }
                            moving
                                .update(cx, |workspace, cx| {
                                    if let Some((panel, side, start, width)) = workspace.docks.drag
                                    {
                                        if event.dragging() {
                                            let delta = f32::from(event.position.x - start)
                                                * if side == PanelPosition::Left {
                                                    1.
                                                } else {
                                                    -1.
                                                };
                                            let scale = ui::scale(cx);
                                            workspace.docks.widths[panel.index()] = clamp_width(
                                                width + delta,
                                                f32::from(window.viewport_size().width),
                                                scale,
                                            ) / scale;
                                        } else {
                                            workspace.docks.drag = None;
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                })
                                .ok();
                        });
                        let releasing = entity.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase != DispatchPhase::Capture || event.button != MouseButton::Left
                            {
                                return;
                            }
                            releasing
                                .update(cx, |workspace, cx| {
                                    if workspace.docks.drag.take().is_some() {
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                })
                                .ok();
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
        is_markdown: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = theme::theme(cx);
        let summary = document.and_then(|document| document.read(cx).status_summary(cx));
        let drawing = document.and_then(DocumentView::drawing);
        let is_drawing = drawing.is_some();
        let buttons = |side, cx: &mut Context<Self>| {
            let mut buttons = Vec::new();
            for panel in Panel::ALL {
                if self.docks.positions[panel.index()] != side
                    || !panel.available(is_markdown, is_drawing)
                {
                    continue;
                }
                let visible =
                    self.docks.visible_panel(side, is_markdown, is_drawing) == Some(panel);
                buttons.push(
                    ui::panel_button(
                        panel.button(),
                        match panel {
                            Panel::Project => ui::Icon::Folder,
                            Panel::Search => ui::Icon::Search,
                            Panel::Outline => ui::Icon::ListTree,
                            Panel::DrawingTools => ui::Icon::SlidersHorizontal,
                            Panel::Comments => ui::Icon::MessageCircle,
                        },
                        match (panel, visible) {
                            (Panel::Project, true) => i18n::t!("workspace.close_files"),
                            (Panel::Project, false) => i18n::t!("workspace.show_files"),
                            (Panel::Search, true) => i18n::t!("project_search.hide"),
                            (Panel::Search, false) => i18n::t!("project_search.show"),
                            (Panel::Outline, true) => i18n::t!("workspace.close_outline"),
                            (Panel::Outline, false) => i18n::t!("workspace.show_outline"),
                            (Panel::DrawingTools, true) => i18n::t!("drawing.close_tools"),
                            (Panel::DrawingTools, false) => i18n::t!("drawing.show_tools"),
                            (Panel::Comments, _) => i18n::t!("comments.title"),
                        },
                        visible,
                        &theme,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|workspace, _, window, cx| {
                            // Let the dock change decide where search input focus goes.
                            if workspace.project_search.has_focus(window, cx) {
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
                            workspace.docks.toggle(panel, is_markdown, is_drawing);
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
        is_markdown: bool,
        is_drawing: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel = self.docks.menu?;
        if !panel.available(is_markdown, is_drawing) {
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
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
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
                        .cursor_pointer()
                        .hover(move |style| style.bg(rgb(theme.menu_selected)))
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
                        .child(div().flex_1().child(match target {
                            PanelPosition::Left => i18n::t!("workspace.dock_left"),
                            PanelPosition::Right => i18n::t!("workspace.dock_right"),
                        }))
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
                            });
                            workspace.docks.sync(cx);
                            let position = workspace.docks.positions[panel.index()];
                            if is_drawing
                                && panel != Panel::DrawingTools
                                && side != position
                                && workspace.docks.visible(panel)
                            {
                                workspace.docks.hide_tools_on(position);
                            }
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
    use super::{Panel, PanelPosition, Workspace, clamp_width};
    use gpui::{MouseButton, TestAppContext, point, px, size};

    #[gpui::test]
    fn restoring_invalid_widths_preserves_safe_defaults(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut docks = super::Docks::new(cx);
            let defaults = docks.snapshot();
            docks.restore(super::DockState {
                widths: [f32::NAN, -10.],
                active: [None, None],
                search_width: -1.,
                drawing_tools_width: f32::NAN,
                ..defaults.clone()
            });
            assert_eq!(
                docks.snapshot(),
                super::DockState {
                    active: [None, None],
                    ..defaults
                }
            );
            let legacy_state = r#"{"widths":[320,275],"active":["Project","Outline"]}"#;
            docks.restore(serde_json::from_str(legacy_state).unwrap());
            assert_eq!(docks.snapshot().widths, [320., 275.]);
            assert_eq!(docks.snapshot().search_width, super::default_search_width());
            assert_eq!(
                docks.snapshot().drawing_tools_width,
                super::default_drawing_tools_width()
            );
            assert!(docks.drawing_tools_open);
            // Both panels default to the same side: only one stays active.
            assert!(!docks.visible(Panel::Project));
            assert!(docks.visible(Panel::Outline));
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
            assert!(workspace.docks.visible(Panel::Project));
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
