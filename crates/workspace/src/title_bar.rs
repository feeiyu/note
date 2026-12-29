//! Client-side window controls follow Zed's PlatformTitleBar: drag hit area,
//! platform window gestures and native minimize/zoom, not simulated window state.
use super::window_icon::{WindowIcon, icon, window_button};
use super::{file_icons, *};
use crate::document_view::DocumentRef;
use gpui::prelude::*;

const TAB_MAX_WIDTH: f32 = 240.;
const TAB_GAP: f32 = 0.;
const TAB_CLOSE_HOVER_GROUP: &str = "tab-close-button";
const TITLE_BAR_HEIGHT: f32 = 34.;
const APP_ICON_SIZE: f32 = 24.;
const APP_ICON_INSET: f32 = (TITLE_BAR_HEIGHT - APP_ICON_SIZE) / 2.;

/// SVG bounds relative to the workspace, shared with the onboarding handoff.
pub(super) fn app_icon_bounds(cx: &App) -> Bounds<Pixels> {
    let side = ui::scaled(16., cx);
    let inset = ui::scaled(APP_ICON_INSET + (APP_ICON_SIZE - 16.) / 2., cx);
    Bounds::new(point(inset, inset), size(side, side))
}

#[derive(Clone)]
pub(super) struct DraggedTab {
    pub workspace: EntityId,
    pub id: usize,
    name: String,
    file_icon: ui::Icon,
    dirty: bool,
    pub pinned: bool,
    size: Size<Pixels>,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        div()
            .debug_selector(|| "dragged-tab-preview".into())
            .w(self.size.width)
            .h(self.size.height)
            .flex()
            .items_center()
            .px_2()
            .gap_2()
            .when(ui::card_layout(cx), |tab| tab.rounded_t(ui::u(8.)))
            .bg(rgb(theme.background))
            .text_color(rgb(theme.text))
            .text_size(ui::u(12.))
            .child(self.file_icon.element(rgb(theme.muted).into()))
            .child(
                div()
                    .flex_shrink_1()
                    .min_w_0()
                    .truncate()
                    .child(self.name.clone()),
            )
            .child(tab_action_slot(self.pinned, self.dirty, None, theme))
    }
}

impl Workspace {
    pub fn update_indicator(&self) -> Entity<UpdateIndicator> {
        self.update_indicator.clone()
    }

    fn tab_scroll_position(&self, index: usize) -> (&ScrollHandle, usize) {
        let tab = &self.tabs[index];
        let entry = &self.panes.entries[&tab.pane];
        let local = self.tabs[..index]
            .iter()
            .filter(|t| t.pane == tab.pane && t.pinned == tab.pinned)
            .count();
        (
            if tab.pinned {
                &entry.pinned
            } else {
                &entry.tabs
            },
            local,
        )
    }

    pub(super) fn scroll_to_tab(&self, index: usize) {
        if index < self.tabs.len() {
            let (scroll, local) = self.tab_scroll_position(index);
            scroll.scroll_to_item(local);
        }
    }

    fn window_title(&self, cx: &App) -> String {
        let tab = self.tabs.iter().find(|tab| tab.id == self.active);
        let editor = tab.map(|tab| tab.editor.read(cx));
        let path = editor
            .and_then(|editor| editor.path())
            .or_else(|| tab.and_then(|tab| tab.requested_path.as_deref()));
        let mut parts = Vec::new();
        if let Some(editor) = editor {
            let name = path
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| editor.display_name());
            parts.push(format!(
                "{}{name}",
                if editor.is_dirty() { "● " } else { "" }
            ));
        }
        if let Some(root) = self.folders.title_root(path) {
            parts.push(
                root.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| i18n::display_path(root)),
            );
        }
        parts.push("Note".into());
        parts.join(" - ")
    }

    pub(crate) fn title_bar(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = theme::theme(cx);
        let onboarding = self.entry_page() == Some(onboarding::Page::FirstRun);
        let updating = self.update_indicator.read(cx).visible();
        let mac = self.macos.as_ref();
        let padding = window_frame::mac_title_padding(window);
        div()
            .id("title-bar")
            .debug_selector(|| "title-bar".into())
            .relative()
            .h(if mac.is_some() {
                window_frame::mac_title_height(window)
            } else {
                ui::scaled(TITLE_BAR_HEIGHT, cx)
            })
            .flex_none()
            .flex()
            .items_center()
            .bg(rgb(if onboarding {
                theme.background
            } else {
                theme.title_bar
            }))
            .when(cfg!(target_os = "windows"), |bar| {
                bar.window_control_area(WindowControlArea::Drag)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|workspace, _, _, _| {
                    workspace.window_drag_pending = true;
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|workspace, _, _, _| {
                    workspace.window_drag_pending = false;
                }),
            )
            .on_mouse_down_out(cx.listener(|workspace, _, _, _| {
                workspace.window_drag_pending = false;
            }))
            .on_mouse_move(
                cx.listener(|workspace, event: &MouseMoveEvent, window, cx| {
                    if workspace.window_drag_pending
                        && event.dragging()
                        && !cfg!(target_os = "windows")
                    {
                        workspace.window_drag_pending = false;
                        super::platform_window::start_move(window, cx);
                    } else if !event.dragging() {
                        workspace.window_drag_pending = false;
                    }
                }),
            )
            .on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window_frame::double_click(window);
                }
            })
            .on_mouse_down(MouseButton::Right, |event, window, _| {
                window.show_window_menu(event.position);
            })
            .when(mac.is_some(), |bar| bar.pl(padding))
            .when(!onboarding && mac.is_none(), |bar| {
                bar.child(
                    div()
                        .id("window-title")
                        .w(ui::scaled(TITLE_BAR_HEIGHT, cx))
                        .flex_none()
                        .h_full()
                        .flex()
                        .items_center()
                        .pl(ui::scaled(APP_ICON_INSET, cx))
                        .text_size(ui::u(12.))
                        .text_color(rgb(theme.muted))
                        .child(self.title_bar_app_menu(APP_ICON_SIZE, window, cx)),
                )
            })
            .when(onboarding || !updating, |bar| {
                bar.child(div().flex_1().h_full())
            })
            .when(!onboarding, |bar| {
                bar.child(
                    div()
                        .id("workspace-window-title")
                        .debug_selector(|| "workspace-window-title".into())
                        // Normally center across the whole window. When an update is
                        // ready, let the title shrink around the button and controls.
                        .when(!updating, |title| {
                            let inset = if mac.is_some() {
                                padding
                            } else {
                                ui::scaled(160., cx)
                            };
                            title.absolute().left(inset).right(inset)
                        })
                        .when(updating, |title| title.flex_1().min_w_0())
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(ui::u(12.))
                        .text_color(rgb(theme.muted))
                        .when(mac.is_some(), |title| {
                            title
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(ui::u(13.))
                                .when(window.is_window_active(), |title| {
                                    title.text_color(rgb(theme.text))
                                })
                        })
                        .child(div().min_w_0().truncate().child(
                            mac.map_or_else(|| self.window_title(cx), |mac| mac.title.clone()),
                        )),
                )
            })
            .child(self.update_indicator.clone())
            .when(mac.is_none(), |bar| {
                bar.children(self.window_controls(window, cx))
            })
    }

    fn file_tab(
        &self,
        index: usize,
        position: usize,
        local_index: usize,
        active_index: Option<usize>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = theme::theme(cx);
        let cards = ui::card_layout(cx);
        // Tint each hovered surface separately so the close target stands out
        // from the tab, even in themes where `hover` and `tab_bar` match.
        let inactive_hover_tint = rgb(theme.text).opacity(0.08);
        let tab = &self.tabs[index];
        let id = tab.id;
        let pinned = tab.pinned;
        let pane = tab.pane;
        let group: SharedString = format!("file-tab-{id}").into();
        let editor = tab.editor.read(cx);
        let active = active_index == Some(position);
        let dirty = editor.is_dirty();
        let reveal_close_on_hover = match (active, dirty) {
            (true, false) => None,
            (false, true) => Some(TAB_CLOSE_HOVER_GROUP.into()),
            _ => Some(group.clone()),
        };
        let close_hover = if active {
            rgb(theme.hover)
        } else {
            inactive_hover_tint
        };
        let path = editor.path().or(tab.requested_path.as_deref());
        let name = path
            .and_then(|p| p.file_name())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| editor.display_name());
        let file_icon = file_icons::for_document(editor, path);
        let workspace_id = cx.entity_id();
        let drag = DraggedTab {
            workspace: workspace_id,
            id,
            name: name.clone(),
            file_icon,
            dirty,
            pinned,
            size: Size::default(),
        };
        let owner = cx.entity().downgrade();
        let entry = &self.panes.entries[&pane];
        let scroll = if pinned {
            entry.pinned.clone()
        } else {
            entry.tabs.clone()
        };
        div()
            .id(("file-tab", id))
            .group(group)
            .debug_selector(move || format!("file-tab-{id}"))
            .relative()
            .max_w(ui::u(match editor {
                DocumentRef::Compare(view) if view.history_origin().is_some() => 480.,
                DocumentRef::Compare(_) | DocumentRef::Snapshot(_) => 380.,
                _ => TAB_MAX_WIDTH,
            }))
            .map(|tab| match editor {
                DocumentRef::Snapshot(view) => {
                    let title = view.tooltip();
                    tab.tooltip(move |_, cx| ui::text_tooltip(title.clone(), cx))
                }
                DocumentRef::Compare(view) => {
                    let title = view.tab_tooltip();
                    tab.tooltip(move |_, cx| ui::text_tooltip(title.clone(), cx))
                }
                _ => tab,
            })
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .px_2()
            .gap_2()
            .when(cards, |tab| tab.rounded_t(ui::u(8.)))
            .text_color(rgb(if active { theme.text } else { theme.muted }))
            .when(active, |tab| tab.bg(rgb(theme.background)))
            .when(!active, |tab| {
                tab.hover(|style| style.bg(inactive_hover_tint))
            })
            .when(
                cards && active_index.is_some_and(|active| active + 1 == position),
                |tab| tab.child(active_tab_foot(true, theme.background)),
            )
            .when(cards && active_index == Some(position + 1), |tab| {
                tab.child(active_tab_foot(false, theme.background))
            })
            .cursor_pointer()
            .on_drag(drag, move |drag, _, window, cx| {
                let mut preview = drag.clone();
                preview.size = scroll.bounds_for_item(local_index).unwrap().size;
                let _ = owner.update(cx, |workspace, cx| {
                    workspace.activate(drag.id, window, cx);
                });
                cx.new(|_| preview)
            })
            .can_drop(move |value, _, _| {
                value
                    .downcast_ref::<DraggedTab>()
                    .is_some_and(|drag| drag.workspace == workspace_id && drag.id != id)
            })
            .child(tab_insertion_line(workspace_id, Some(id), theme))
            .on_drop(
                cx.listener(move |workspace, drag: &DraggedTab, window, cx| {
                    let (scroll, local_index) = workspace.tab_scroll_position(index);
                    let after = tab_drop_after(scroll, local_index, window.mouse_position().x);
                    workspace.transfer_tab(
                        drag.id,
                        panes::TabDestination {
                            pane,
                            insertion: position + usize::from(after),
                            pinned,
                            keep_empty: false,
                        },
                        window,
                        cx,
                    );
                }),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |workspace, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    workspace.open_tab_menu(id, event.position, window, cx);
                }),
            )
            .child(
                div()
                    .flex_none()
                    .size(ui::u(16.))
                    .debug_selector(move || format!("tab-icon-{id}-{}", file_icon.path()))
                    .child(file_icon.element(rgb(theme.muted).into())),
            )
            .child(
                div()
                    .debug_selector(move || format!("tab-label-{id}"))
                    .flex_shrink_1()
                    .min_w_0()
                    .truncate()
                    .text_size(ui::u(12.))
                    .map(|label| match editor {
                        DocumentRef::Compare(view) => {
                            if let Some((file, suffix)) = view.review_title() {
                                return label
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(div().min_w_0().truncate().child(file.to_owned()))
                                    .child(div().flex_none().child(suffix));
                            }
                            let [left, right] = view.tab_parts().map(|(file, suffix)| {
                                div()
                                    .flex()
                                    .min_w_0()
                                    .items_center()
                                    .child(div().min_w_0().truncate().child(file))
                                    .when(!suffix.is_empty(), |side| {
                                        side.child(div().flex_none().child(suffix))
                                    })
                            });
                            label
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(left)
                                .child(div().flex_none().child("↔"))
                                .child(right)
                        }
                        _ => label.child(name),
                    }),
            )
            .child(
                tab_action_slot(pinned, dirty, reveal_close_on_hover, theme)
                    .id((if pinned { "unpin-tab" } else { "close-tab" }, id))
                    .group(TAB_CLOSE_HOVER_GROUP)
                    .debug_selector(move || {
                        if pinned {
                            format!("unpin-tab-{id}")
                        } else {
                            format!("close-tab-{id}")
                        }
                    })
                    .when(pinned, |button| {
                        button.tooltip(|_, cx| ui::text_tooltip(i18n::t!("tabs.unpin"), cx))
                    })
                    .rounded_md()
                    .hover(|style| style.bg(close_hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        cx.stop_propagation();
                        if pinned {
                            workspace.toggle_pin(id, cx);
                        } else {
                            workspace.close_tab(id, window, cx);
                        }
                    })),
            )
            .on_click(cx.listener(move |workspace, _, window, cx| {
                cx.stop_propagation();
                workspace.activate(id, window, cx)
            }))
    }

    /// Tabs belong to the document column, not the draggable title bar.
    pub(super) fn tab_bar(
        &self,
        pane: panes::PaneId,
        edges: Edges<bool>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = theme::theme(cx);
        let cards = ui::card_layout(cx);
        let indices = self.pane_indices(pane);
        let entry = &self.panes.entries[&pane];
        let active_index = indices
            .iter()
            .position(|i| Some(self.tabs[*i].id) == entry.selected);
        let pinned = self.pinned_count(pane);
        let all_pinned = pinned == indices.len();
        div()
            .id("file-tabs")
            .debug_selector(|| "file-tabs".into())
            .h(ui::u(ui::PANEL_HEADER_HEIGHT))
            .flex_none()
            .flex()
            .min_w_0()
            .bg(rgb(theme.tab_bar))
            .when(cards && edges.top && edges.left, |bar| {
                bar.rounded_tl(ui::u(7.))
            })
            .when(cards && edges.top && edges.right, |bar| {
                bar.rounded_tr(ui::u(7.))
            })
            .on_click(
                cx.listener(move |workspace, event: &ClickEvent, window, cx| {
                    if workspace.panes.active != pane {
                        workspace.focus_pane(pane, window, cx);
                    }
                    if event.click_count() == 2 {
                        workspace.add_tab(None, window, cx);
                    }
                }),
            )
            .when(pinned > 0, |bar| {
                bar.child(
                    div()
                        .id("pinned-tabs")
                        .h_full()
                        .min_w_0()
                        // Keep ordinary tabs reachable even when many tabs are pinned.
                        .max_w(relative(if all_pinned { 1. } else { 0.5 }))
                        .flex()
                        .gap(ui::u(TAB_GAP))
                        .overflow_x_scroll()
                        .track_scroll(&entry.pinned)
                        .children(
                            (0..pinned).map(|i| self.file_tab(indices[i], i, i, active_index, cx)),
                        ),
                )
            })
            .child(
                div()
                    .id("unpinned-tabs")
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap(ui::u(TAB_GAP))
                    .overflow_x_scroll()
                    .track_scroll(&entry.tabs)
                    .children(
                        (pinned..indices.len())
                            .map(|i| self.file_tab(indices[i], i, i - pinned, active_index, cx)),
                    )
                    // Keep blank space reachable even when the tabs overflow.
                    .child(
                        div()
                            .id("tab-bar-empty")
                            .group("tab-bar-empty")
                            .relative()
                            .debug_selector(|| "tab-bar-empty".into())
                            .min_w(ui::u(48.))
                            .h_full()
                            .flex_1()
                            .flex_shrink_0()
                            .when(
                                cards && active_index.is_some_and(|i| i + 1 == indices.len()),
                                |blank| blank.child(active_tab_foot(true, theme.background)),
                            )
                            .can_drop({
                                let workspace_id = cx.entity_id();
                                move |value, _, _| {
                                    value
                                        .downcast_ref::<DraggedTab>()
                                        .is_some_and(|drag| drag.workspace == workspace_id)
                                }
                            })
                            .child(tab_insertion_line(cx.entity_id(), None, theme))
                            .on_drop(cx.listener(
                                move |workspace, drag: &DraggedTab, window, cx| {
                                    workspace.transfer_tab(
                                        drag.id,
                                        panes::TabDestination {
                                            pane,
                                            insertion: usize::MAX,
                                            pinned: false,
                                            keep_empty: false,
                                        },
                                        window,
                                        cx,
                                    );
                                },
                            )),
                    ),
            )
    }

    fn window_controls(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = theme::theme(cx);
        let maximized = window.is_maximized();
        if !cfg!(target_os = "macos")
            && !window.is_fullscreen()
            && (cfg!(target_os = "windows")
                || matches!(window.window_decorations(), Decorations::Client { .. }))
        {
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::u(12.))
                    .px(ui::u(12.))
                    .flex_none()
                    .child(
                        window_button(
                            "minimize",
                            WindowIcon::Minimize,
                            WindowControlArea::Min,
                            theme,
                        )
                        .on_click(|_, window, cx| {
                            cx.stop_propagation();
                            window.minimize_window();
                        }),
                    )
                    .child(
                        window_button(
                            "maximize",
                            if maximized {
                                WindowIcon::Restore
                            } else {
                                WindowIcon::Maximize
                            },
                            WindowControlArea::Max,
                            theme,
                        )
                        .on_click(|_, window, cx| {
                            cx.stop_propagation();
                            window.zoom_window();
                            cx.refresh_windows();
                        }),
                    )
                    .child(
                        window_button("close", WindowIcon::Close, WindowControlArea::Close, theme)
                            .on_click(cx.listener(|editor, _, window, cx| {
                                cx.stop_propagation();
                                editor.request_close(window, cx);
                            })),
                    )
                    .into_any_element(),
            )
        } else {
            None
        }
    }
}

fn tab_action_slot(
    pinned: bool,
    dirty: bool,
    reveal_close_on_hover: Option<SharedString>,
    theme: theme::Theme,
) -> Div {
    let slot = div()
        .size(ui::u(24.))
        .flex_none()
        .relative()
        .flex()
        .items_center()
        .justify_center();
    if pinned {
        return slot
            .child(ui::Icon::Pin.element(rgb(theme.muted).into()))
            .when(dirty, |slot| {
                slot.child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .size(ui::u(5.))
                        .rounded_full()
                        .bg(rgb(theme.text)),
                )
            });
    }
    // Both symbols share one hit target. Only their visibility changes on hover.
    slot.when(dirty, |slot| {
        slot.child(
            div()
                .size(ui::u(6.))
                .rounded_full()
                .bg(rgb(theme.text))
                .when_some(reveal_close_on_hover.clone(), |dot, group| {
                    dot.group_hover(group, |style| style.opacity(0.))
                }),
        )
    })
    .when(!dirty || reveal_close_on_hover.is_some(), |slot| {
        slot.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .when_some(reveal_close_on_hover, |close, group| {
                    close
                        .opacity(0.)
                        .group_hover(group, |style| style.opacity(1.))
                })
                .child(icon(WindowIcon::Close, theme.muted)),
        )
    })
}

fn tab_drop_after(scroll: &ScrollHandle, index: usize, x: Pixels) -> bool {
    scroll
        .bounds_for_item(index)
        .is_some_and(|bounds| x >= bounds.center().x + scroll.offset().x)
}

/// Paint above the tab without changing its layout or rounded surface.
fn tab_insertion_line(
    workspace: EntityId,
    target: Option<usize>,
    theme: theme::Theme,
) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .opacity(0.)
        .can_drop(move |value, _, _| {
            value
                .downcast_ref::<DraggedTab>()
                .is_some_and(|drag| drag.workspace == workspace && Some(drag.id) != target)
        })
        .drag_over::<DraggedTab>(|style, _, _, _| style.opacity(1.))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let right = target.is_some() && window.mouse_position().x >= bounds.center().x;
                    let x = if right {
                        bounds.right() - px(2.)
                    } else {
                        bounds.left()
                    };
                    window.paint_quad(fill(
                        Bounds::new(point(x, bounds.top()), size(px(2.), bounds.size.height)),
                        rgb(theme.accent),
                    ));
                },
            )
            .size_full(),
        )
}

/// Draw the active tab's concave corner above the neighboring item's
/// background, without covering that background outside the curve.
fn active_tab_foot(active_on_left: bool, color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let (edge, tip) = if active_on_left {
                (bounds.left(), bounds.right())
            } else {
                (bounds.right(), bounds.left())
            };
            let mut path = PathBuilder::fill();
            path.move_to(point(edge, bounds.top()));
            path.arc_to(
                point(bounds.size.width, bounds.size.height),
                px(0.),
                false,
                !active_on_left,
                point(tip, bounds.bottom()),
            );
            path.line_to(point(edge, bounds.bottom()));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .absolute()
    .bottom_0()
    .size(ui::u(8.))
    .when(active_on_left, |corner| corner.left_0())
    .when(!active_on_left, |corner| corner.right_0())
}

#[cfg(test)]
mod tests {
    fn hover_update(visual: &mut gpui::VisualTestContext, selector: &'static str) {
        let center = visual.debug_bounds(selector).unwrap().center();
        visual.simulate_mouse_move(center, None, Default::default());
        visual.run_until_parked();
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
    }

    #[gpui::test]
    fn update_notes_follow_language_changes_without_another_download(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            settings::update(cx, |s| s.language = settings::Language::SimplifiedChinese);
        });
        let (workspace, visual) = cx.add_window_view(super::Workspace::with_empty_document);
        let indicator = workspace.read_with(visual, |w, _| w.update_indicator());
        let body = include_str!("../../../docs/releases/v0.3.3-pre.md").replace('\n', "\r\n");
        indicator.update(visual, |view, cx| {
            view.downloading("0.3.3".into(), &body, cx)
        });
        hover_update(visual, "download-update");
        assert!(visual.debug_bounds("markdown-label:新增功能").is_some());
        assert!(visual.debug_bounds("markdown-label:New Features").is_none());
        indicator.update(visual, |view, cx| {
            view.offer(|_| panic!("unexpected install"), cx)
        });
        visual.update(|_, cx| settings::update(cx, |s| s.language = settings::Language::English));
        hover_update(visual, "install-update");
        assert!(visual.debug_bounds("markdown-label:New Features").is_some());
        assert!(visual.debug_bounds("markdown-label:新增功能").is_none());

        visual.update(|_, cx| {
            settings::update(cx, |s| s.language = settings::Language::SimplifiedChinese)
        });
        hover_update(visual, "install-update");
        assert!(visual.debug_bounds("markdown-label:问题修复").is_some());
        assert!(visual.debug_bounds("markdown-label:Bug Fixes").is_none());
        indicator.update(visual, |view, cx| {
            view.downloading("0.3.4".into(), "## Legacy notes", cx)
        });
        hover_update(visual, "download-update");
        assert!(visual.debug_bounds("markdown-label:Legacy notes").is_some());
        i18n::set_language(i18n::Language::System);
    }

    #[gpui::test]
    fn update_hover_renders_and_scrolls_the_selected_release(cx: &mut gpui::TestAppContext) {
        use gpui::*;
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(super::Workspace::with_empty_document);
        let indicator = workspace.read_with(visual, |w, _| w.update_indicator());
        let commit =
            "https://github.com/feeiyu/note/commit/777cc138c62884e38ffada6bc1ac0a426fb86c9a";
        let notes = format!(
            "## New Features\n\n- **Focus** [777cc13]({commit})\n- `Vim` [ignored](file:///tmp)\n\
             ## Bug Fixes\n{}\n## Improvements\n- Faster startup.",
            "- Fixed scrolling.\n".repeat(30)
        );
        indicator.update(visual, |view, cx| {
            view.downloading("1.2.3".into(), &notes, cx)
        });
        hover_update(visual, "download-update");
        indicator.update(visual, |view, cx| view.set_progress(65, cx));
        assert!(visual.debug_bounds("markdown-label:New Features").is_some());
        assert!(
            visual
                .debug_bounds("markdown-label:Focus 777cc13")
                .is_some()
        );
        indicator.update(visual, |view, cx| {
            view.offer(|_| panic!("hover installed update"), cx)
        });
        hover_update(visual, "install-update");
        let body = visual.debug_bounds("release-notes").unwrap();
        let visible = |visual: &mut VisualTestContext, selector| {
            visual
                .debug_bounds(selector)
                .is_some_and(|bounds| body.contains(&bounds.center()))
        };
        assert!(visible(visual, "markdown-label:New Features"));
        assert!(!visible(visual, "markdown-label:Faster startup."));
        let click_text = |visual: &mut VisualTestContext, selector, x| {
            let row = visual.debug_bounds(selector).unwrap();
            let position = point(row.left() + px(x), row.center().y);
            visual.simulate_mouse_move(position, None, Default::default());
            visual.simulate_click(position, Default::default());
        };
        click_text(visual, "markdown-label:Vim ignored", 44.);
        click_text(visual, "markdown-label:Focus 777cc13", 14.);
        assert_eq!(visual.opened_url(), None);
        click_text(visual, "markdown-label:Focus 777cc13", 52.);
        assert_eq!(visual.opened_url().as_deref(), Some(commit));
        assert!(visual.debug_bounds("install-update").is_some());
        visual.simulate_mouse_move(body.center(), None, Default::default());
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.simulate_event(ScrollEvent {
            position: body.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-1500.))),
            ..Default::default()
        });
        visual.run_until_parked();
        assert!(visible(visual, "markdown-label:Faster startup."));

        // A failed newer download must restore both the staged version and its notes.
        indicator.update(visual, |view, cx| {
            view.downloading("1.2.4".into(), "  ", cx)
        });
        hover_update(visual, "download-update");
        assert!(visual.debug_bounds("release-notes").is_none());
        indicator.update(visual, |view, cx| view.end_download(cx));
        hover_update(visual, "install-update");
        assert!(visual.debug_bounds("markdown-label:New Features").is_some());
    }

    #[gpui::test]
    fn staged_update_keeps_focus_and_installs_only_on_click(cx: &mut gpui::TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(super::Workspace::with_empty_document);
        assert!(visual.debug_bounds("install-update").is_none());
        let calls = Rc::new(Cell::new(0));
        let indicator = workspace.read_with(visual, |w, _| w.update_indicator());
        indicator.update(visual, |view, cx| {
            view.downloading("1.2.3".into(), "", cx);
            view.set_progress(45, cx);
        });
        let progress = visual.debug_bounds("download-update").unwrap().center();
        visual.simulate_click(progress, Default::default());
        assert!(visual.debug_bounds("install-update").is_none());
        assert!(visual.debug_bounds("dismiss-update").is_none());
        indicator.update(visual, |view, cx| view.preparing(cx));
        let preparing = visual.debug_bounds("prepare-update").unwrap().center();
        visual.simulate_click(preparing, Default::default());
        assert!(visual.debug_bounds("install-update").is_none());
        assert!(visual.debug_bounds("dismiss-update").is_none());
        indicator.update(visual, |view, cx| {
            let calls = calls.clone();
            view.offer(move |_| calls.set(calls.get() + 1), cx);
        });
        let dismiss = visual.debug_bounds("dismiss-update").unwrap().center();
        visual.simulate_click(dismiss, Default::default());
        assert!(visual.debug_bounds("install-update").is_none());
        indicator.update(visual, |view, cx| {
            assert_eq!(view.ready_version(), Some("1.2.3"));
            view.reveal(cx);
        });
        visual.simulate_input("still editing");
        visual.update(|window, cx| {
            assert!(!window.has_active_prompt());
            assert!(workspace.read(cx).is_dirty(cx));
        });
        assert_eq!(calls.get(), 0);
        let button = visual.debug_bounds("install-update").unwrap().center();
        visual.simulate_mouse_down(button, gpui::MouseButton::Left, Default::default());
        workspace.read_with(visual, |w, _| assert!(!w.window_drag_pending));
        visual.simulate_mouse_up(button, gpui::MouseButton::Left, Default::default());
        assert_eq!(calls.get(), 1);
        assert!(visual.debug_bounds("install-update").is_none());
    }

    #[gpui::test]
    fn pinned_tab_stays_visible_while_normal_tabs_scroll(cx: &mut gpui::TestAppContext) {
        use gpui::*;
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(super::Workspace::with_empty_document);
        visual.simulate_resize(size(px(800.), px(600.)));
        workspace.update_in(visual, |w, window, cx| {
            w.toggle_pin(0, cx);
            for _ in 0..18 {
                w.add_tab(None, window, cx);
            }
            w.activate(1, window, cx);
        });
        visual.run_until_parked();
        let pinned = visual.debug_bounds("file-tab-0").unwrap();
        workspace.update_in(visual, |w, window, cx| w.activate(18, window, cx));
        visual.run_until_parked();
        workspace.read_with(visual, |w, _| {
            assert!(w.panes.entries[&w.panes.active].tabs.offset().x < px(0.))
        });
        assert_eq!(visual.debug_bounds("file-tab-0"), Some(pinned));
        assert!(
            visual
                .debug_bounds("file-tabs")
                .unwrap()
                .contains(&pinned.center())
        );
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn dragging_tabs_reorders_without_replacing_editors(cx: &mut gpui::TestAppContext) {
        use gpui::*;
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            let mut workspace = super::Workspace::with_empty_document(window, cx);
            workspace.add_tab(None, window, cx);
            workspace.add_tab(None, window, cx);
            workspace.toggle_pin(0, cx);
            workspace
        });
        visual.simulate_resize(size(px(1200.), px(700.)));
        visual.simulate_input("unsaved");
        let editors = workspace.read_with(visual, |workspace, _| {
            workspace
                .tabs
                .iter()
                .map(|tab| (tab.id, tab.editor.clone()))
                .collect::<Vec<_>>()
        });
        for (source, target, fraction, active, pinned, expected) in [
            // Crossing the boundary can change pin state without changing the order.
            ("tab-label-1", "file-tab-0", 0.75, 1, 2, vec![0, 1, 2]),
            ("tab-label-1", "file-tab-2", 0.25, 1, 1, vec![0, 1, 2]),
            ("tab-label-0", "file-tab-2", 0.75, 0, 0, vec![1, 2, 0]),
            ("tab-label-0", "file-tab-1", 0.25, 0, 0, vec![0, 1, 2]),
            ("tab-label-1", "tab-bar-empty", 0.5, 1, 0, vec![0, 2, 1]),
            (
                "tab-label-0",
                "workspace-window-title",
                0.5,
                0,
                0,
                vec![0, 2, 1],
            ),
            ("tab-label-0", "file-tab-0", 0.5, 0, 0, vec![0, 2, 1]),
            ("tab-label-1", "file-tab-0", 0.75, 1, 0, vec![0, 1, 2]),
            ("tab-label-0", "file-tab-2", 0.25, 0, 0, vec![1, 0, 2]),
        ] {
            visual.run_until_parked();
            let start = visual.debug_bounds(source).unwrap().center();
            let bounds = visual.debug_bounds(target).unwrap();
            let end = point(
                bounds.left() + bounds.size.width * fraction,
                bounds.center().y,
            );
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position: start,
                click_count: 1,
                modifiers: Default::default(),
                first_mouse: false,
            });
            visual.simulate_mouse_move(
                start + point(px(8.), px(0.)),
                Some(MouseButton::Left),
                Default::default(),
            );
            visual.run_until_parked();
            let original = visual
                .debug_bounds(match active {
                    0 => "file-tab-0",
                    1 => "file-tab-1",
                    _ => "file-tab-2",
                })
                .unwrap();
            let preview = visual.debug_bounds("dragged-tab-preview").unwrap();
            assert_eq!(preview.size, original.size);
            workspace.read_with(visual, |workspace, _| assert_eq!(workspace.active, active));
            visual.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
            visual.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position: end,
                click_count: 1,
                modifiers: Default::default(),
            });
            visual.run_until_parked();
            workspace.read_with(visual, |workspace, cx| {
                assert_eq!(workspace.pinned_count(workspace.panes.active), pinned);
                assert_eq!(
                    workspace.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(),
                    expected
                );
                assert_eq!(workspace.active, active);
                for tab in &workspace.tabs {
                    assert_eq!(
                        tab.editor,
                        editors.iter().find(|(id, _)| *id == tab.id).unwrap().1
                    );
                }
                assert!(
                    workspace
                        .tabs
                        .iter()
                        .find(|tab| tab.id == 2)
                        .unwrap()
                        .editor
                        .read(cx)
                        .is_dirty()
                );
            });
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn centered_title_tracks_files_folders_and_empty_workspace(cx: &mut gpui::TestAppContext) {
        use gpui::*;
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first");
        let second = root.path().join("second");
        let nested = second.join("nested");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&nested).unwrap();
        let file = nested.join("example.md");
        std::fs::write(&file, "example").unwrap();
        let outside = root.path().join("outside.md");
        std::fs::write(&outside, "outside").unwrap();
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(super::Workspace::with_empty_document);
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.close_tab(workspace.active, window, cx);
                assert_eq!(workspace.window_title(cx), "Note");
                workspace.add_tab(None, window, cx);
                assert_eq!(workspace.window_title(cx), "Untitled-2 - Note");
                workspace.open_path(first, window, cx);
                assert_eq!(workspace.window_title(cx), "Untitled-2 - Note");
                workspace.open_path(outside, window, cx);
                assert_eq!(workspace.window_title(cx), "outside.md - Note");
                workspace.close_tab(workspace.active, window, cx);
                workspace.open_path(second, window, cx);
                workspace.open_path(file, window, cx);
                assert_eq!(workspace.window_title(cx), "example.md - second - Note");
                workspace.open_path(nested, window, cx);
                assert_eq!(workspace.window_title(cx), "example.md - nested - Note");
                workspace.close_tab(workspace.active, window, cx);
                assert_eq!(workspace.window_title(cx), "Untitled-2 - Note");
                workspace.close_tab(workspace.active, window, cx);
                assert_eq!(workspace.window_title(cx), "Note");
            });
        });
        for width in [480., 1200.] {
            visual.simulate_resize(size(px(width), px(700.)));
            visual.run_until_parked();
            let bar = visual.debug_bounds("title-bar").unwrap();
            let title = visual.debug_bounds("workspace-window-title").unwrap();
            assert_eq!(title.center().x, bar.center().x);
            assert!(title.left() >= bar.left());
            assert!(title.right() <= bar.right());
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn window_title_marks_only_the_active_documents_unsaved_changes(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(super::Workspace::with_empty_document);
        visual.simulate_keystrokes("ctrl-n");
        visual.simulate_input("unsaved");
        workspace.read_with(visual, |workspace, cx| {
            assert_eq!(workspace.window_title(cx), "● Untitled-2 - Note");
        });
        visual.simulate_keystrokes("ctrl-n");
        workspace.read_with(visual, |workspace, cx| {
            assert_eq!(workspace.window_title(cx), "Untitled-3 - Note");
        });
        visual.simulate_keystrokes("ctrl-w");
        workspace.read_with(visual, |workspace, cx| {
            assert_eq!(workspace.window_title(cx), "● Untitled-2 - Note");
        });
        visual.update(|window, _| window.remove_window());
    }

    #[cfg(not(target_os = "macos"))]
    #[gpui::test]
    fn app_icon_has_equal_top_and_left_insets(cx: &mut gpui::TestAppContext) {
        use gpui::*;
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (workspace, visual) =
            cx.add_window_view(|window, cx| super::Workspace::new(Vec::new(), window, cx));
        for scale in [100, 150, 200] {
            visual.update(|_, cx| {
                settings::update(cx, |value| value.interface.ui_scale = scale);
            });
            visual.draw(point(px(0.), px(0.)), size(px(1200.), px(700.)), |_, _| {
                workspace.clone().into_any_element()
            });
            let title = visual.debug_bounds("title-bar").unwrap();
            let icon = visual.debug_bounds("title-app-icon").unwrap();
            assert_eq!(icon.left() - title.left(), icon.top() - title.top());
            assert_eq!(icon.top() - title.top(), title.bottom() - icon.bottom());
            assert_eq!(
                icon.left() - title.left(),
                px(super::APP_ICON_INSET * scale as f32 / 100.)
            );
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn document_tabs_create_numbered_files_only_on_blank_double_click(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::*;
        cx.update(theme::init);
        let (workspace, visual) = cx.add_window_view(super::Workspace::with_empty_document);
        visual.simulate_resize(size(px(1200.), px(700.)));
        visual.run_until_parked();
        let title = visual.debug_bounds("title-bar").unwrap();
        let tabs = visual.debug_bounds("file-tabs").unwrap();
        assert!(tabs.top() >= title.bottom());
        assert!(visual.debug_bounds("open-settings").is_none());

        for (selector, clicks, count) in [
            ("tab-bar-empty", 1, 1),
            ("file-tab-0", 2, 1),
            ("tab-bar-empty", 2, 2),
            ("tab-bar-empty", 2, 3),
        ] {
            let position = visual.debug_bounds(selector).unwrap().center();
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count: clicks,
                modifiers: Default::default(),
                first_mouse: false,
            });
            visual.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position,
                click_count: clicks,
                modifiers: Default::default(),
            });
            visual.run_until_parked();
            workspace.read_with(visual, |workspace, cx| {
                assert_eq!(workspace.tabs.len(), count);
                if count > 1 {
                    let editor = workspace.tabs.last().unwrap().editor.read(cx);
                    assert_eq!(editor.display_name(), format!("Untitled-{count}"));
                    assert!(editor.path().is_none());
                    assert!(!editor.is_dirty());
                }
            });
        }
        visual.simulate_keystrokes("ctrl-w ctrl-n");
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, cx| {
            assert_eq!(
                workspace
                    .tabs
                    .last()
                    .unwrap()
                    .editor
                    .read(cx)
                    .display_name(),
                "Untitled-4"
            );
        });
        // With no folders or documents, welcome replaces the entire editor chrome.
        visual.simulate_keystrokes("ctrl-w ctrl-w ctrl-w");
        visual.run_until_parked();
        assert!(visual.debug_bounds("tab-bar-empty").is_none());
        assert!(visual.debug_bounds("welcome-page").is_some());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn tabs_follow_card_layout_in_nested_splits(cx: &mut gpui::TestAppContext) {
        use gpui::{Styled, px, size};
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (workspace, visual) = cx.add_window_view(super::Workspace::with_empty_document);
        visual.simulate_resize(size(px(1400.), px(900.)));
        visual.simulate_keystrokes("ctrl-k right ctrl-k down");
        for cards in [true, false, true] {
            visual.update(|_, cx| settings::update(cx, |s| s.interface.card_layout = cards));
            visual.run_until_parked();
            let left = visual.debug_bounds("editor-pane-0").unwrap();
            let top = visual.debug_bounds("editor-pane-1").unwrap();
            let bottom = visual.debug_bounds("editor-pane-2").unwrap();
            assert_eq!(left.right(), top.left());
            assert_eq!(left.right(), bottom.left());
            assert_eq!(top.bottom(), bottom.top());
            let column = visual.debug_bounds("split-divider-[]-1").unwrap();
            let row = visual.debug_bounds("split-divider-[1]-1").unwrap();
            assert_eq!(column.size.width, px(if cards { 5. } else { 6. }));
            assert!(column.left() < top.left() && column.right() > top.left());
            assert!(row.top() < bottom.top() && row.bottom() > bottom.top());
            workspace.update_in(visual, |workspace, _, cx| {
                let mut tab = workspace.file_tab(0, 0, 0, Some(0), cx);
                let corners = &tab.style().corner_radii;
                assert_eq!(corners.top_left.is_some(), cards);
                assert_eq!(corners.top_right.is_some(), cards);
            });
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn long_tab_names_stay_on_one_line_and_leave_room_for_close(cx: &mut gpui::TestAppContext) {
        use gpui::{px, size};
        let root = tempfile::tempdir().unwrap();
        let path = root
            .path()
            .join(format!("{}.md", "很长的文件名-long-name-".repeat(6)));
        std::fs::write(&path, "content").unwrap();
        cx.update(theme::init);
        let (workspace, visual) =
            cx.add_window_view(|window, cx| super::Workspace::new(vec![path], window, cx));
        visual.simulate_resize(size(px(1000.), px(600.)));
        visual.run_until_parked();
        let tab = visual.debug_bounds("file-tab-0").unwrap();
        let label = visual.debug_bounds("tab-label-0").unwrap();
        let close = visual.debug_bounds("close-tab-0").unwrap();
        assert_eq!(tab.size.width, px(super::TAB_MAX_WIDTH));
        assert!(label.size.height < tab.size.height);
        assert!(label.right() <= close.left());
        assert_eq!(close.size.width, px(24.));
        assert!(close.right() <= tab.right());
        visual.simulate_input("unsaved");
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, cx| assert!(workspace.is_dirty(cx)));
        assert_eq!(visual.debug_bounds("file-tab-0"), Some(tab));
        assert_eq!(visual.debug_bounds("tab-label-0"), Some(label));
        assert_eq!(visual.debug_bounds("close-tab-0"), Some(close));
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn tab_widths_follow_names_and_active_tabs_scroll_into_view(cx: &mut gpui::TestAppContext) {
        use gpui::{px, size};
        let root = tempfile::tempdir().unwrap();
        let paths: Vec<_> = [
            "a.md",
            "medium-length-name.md",
            "long-name-".repeat(20).as_str(),
        ]
        .iter()
        .map(|name| {
            let path = root.path().join(name);
            std::fs::write(&path, "content").unwrap();
            path
        })
        .collect();
        cx.update(theme::init);
        let (workspace, visual) =
            cx.add_window_view(|window, cx| super::Workspace::new(paths, window, cx));
        visual.simulate_resize(size(px(1000.), px(600.)));
        visual.run_until_parked();
        let short = visual.debug_bounds("file-tab-0").unwrap();
        let medium = visual.debug_bounds("file-tab-1").unwrap();
        let long = visual.debug_bounds("file-tab-2").unwrap();
        assert!(short.size.width < medium.size.width);
        assert!(medium.size.width < long.size.width);
        assert_eq!(long.size.width, px(super::TAB_MAX_WIDTH));

        visual.simulate_resize(size(px(400.), px(600.)));
        for (id, selector) in [(2, "file-tab-2"), (0, "file-tab-0"), (1, "file-tab-1")] {
            workspace.update_in(visual, |workspace, window, cx| {
                workspace.activate(id, window, cx);
            });
            visual.run_until_parked();
            let bar = visual.debug_bounds("file-tabs").unwrap();
            let tab = visual.debug_bounds(selector).unwrap();
            assert!(tab.left() >= bar.left());
            assert!(tab.right() <= bar.right());
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn tab_close_buttons_target_their_tab_and_protect_unsaved_edits(cx: &mut gpui::TestAppContext) {
        use gpui::{EntityInputHandler, px, size};
        cx.update(|cx| {
            theme::init(cx);
            crate::install_prompt_renderer(cx);
        });
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            let mut workspace = super::Workspace::with_empty_document(window, cx);
            workspace.add_tab(None, window, cx);
            workspace
        });
        visual.simulate_resize(size(px(1000.), px(600.)));
        visual.run_until_parked();
        visual.simulate_input("unsaved");
        let inactive_close = visual.debug_bounds("close-tab-0").unwrap().center();
        visual.simulate_mouse_move(inactive_close, None, Default::default());
        visual.simulate_click(inactive_close, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("close-tab-0").is_none());
        assert!(visual.debug_bounds("prompt-content").is_none());

        let dirty_close = visual.debug_bounds("close-tab-1").unwrap().center();
        visual.simulate_mouse_move(dirty_close, None, Default::default());
        visual.simulate_click(dirty_close, Default::default());
        assert!(visual.debug_bounds("prompt-content").is_some());
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        assert!(visual.debug_bounds("prompt-content").is_none());
        visual.update(|window, cx| {
            let workspace = workspace.read(cx);
            assert_eq!(workspace.tabs.len(), 1);
            assert_eq!(workspace.active, workspace.tabs[0].id);
            let editor = workspace.tabs[0].editor.clone();
            editor.text().unwrap().update(cx, |editor, cx| {
                assert_eq!(
                    editor.text_for_range(0..usize::MAX, &mut None, window, cx),
                    Some("unsaved".into())
                );
                assert!(editor.is_dirty());
            });
        });
        visual.update(|window, _| window.remove_window());
    }
}
