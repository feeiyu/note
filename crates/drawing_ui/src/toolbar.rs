//! Floating creation tools and shared drawing chrome.
use super::*;
use std::{hash::BuildHasher, time::Duration};
use ui::{Icon, u};

/// Scoped Excalidraw UI colors; never applied to the scene's saved colors.
#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub surface: u32,
    pub control: u32,
    pub hover: u32,
    pub selected: u32,
    pub foreground: u32,
    pub selected_foreground: u32,
    pub muted: u32,
    pub border: u32,
    pub accent: u32,
    pub binding: u32,
    pub binding_midpoint: u32,
    pub slider: u32,
    pub invalid: u32,
    pub checker: [u32; 2],
}

impl Palette {
    pub fn for_theme(theme: &theme::Theme) -> Self {
        if theme.is_dark {
            Self {
                surface: 0x232329,
                control: 0x2e2d39,
                hover: 0x2e2d39,
                selected: 0x403e6a,
                foreground: 0xe3e3e8,
                selected_foreground: 0xe0dfff,
                muted: 0xa8a5b5,
                border: 0x46444f,
                accent: 0xb8b5ff,
                binding: 0x68b6f0,
                binding_midpoint: 0xededed,
                slider: 0x7773d8,
                invalid: 0xff8787,
                checker: [0x3c3b43, 0x56545f],
            }
        } else {
            Self {
                surface: 0xffffff,
                control: 0xf6f6f9,
                hover: 0xf1f0ff,
                selected: 0xe0dfff,
                foreground: 0x1b1b1f,
                selected_foreground: 0x030064,
                muted: 0x767680,
                border: 0xe9e9ee,
                accent: 0x6965db,
                binding: 0x6abdfc,
                binding_midpoint: 0x414141,
                slider: 0xc5c2ff,
                invalid: 0xe03131,
                checker: [0xffffff, 0xd6d6dc],
            }
        }
    }
}

pub(super) struct ToolTip(pub SharedString);

impl Render for ToolTip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        div()
            .id("drawing-tool-tooltip")
            .debug_selector(|| "drawing-tool-tooltip".into())
            .font(ui::font(cx))
            .px(u(8.))
            .py(u(4.))
            .rounded(u(6.))
            .bg(rgb(theme.menu))
            .text_color(rgb(theme.text))
            .text_size(u(12.))
            .max_w(
                (window.viewport_size().width - ui::scaled(16., cx))
                    .max(px(0.))
                    .min(ui::scaled(320., cx)),
            )
            .shadow_md()
            .child(self.0.clone())
    }
}

impl Tool {
    fn in_more_menu(self) -> bool {
        matches!(
            self,
            Self::Frame
                | Self::Embeddable
                | Self::DrawToShape
                | Self::Laser
                | Self::Bucket
                | Self::Lasso
        )
    }
}

impl DrawingEditor {
    pub(crate) fn tool_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::for_theme(&theme::theme(cx));
        let disabled = !self.editable();
        let layout = self.chrome_layout(cx);
        let open = self.popup == Some(Popup::MoreTools);
        let active = if self.space_pan {
            Tool::Hand
        } else {
            self.tool
        };
        let divider = || {
            div()
                .flex_none()
                .w(u(1.))
                .h(u(24.))
                .mx(u(2.))
                .bg(rgb(palette.hover))
        };
        let card = div()
            .id("drawing-tools")
            .debug_selector(|| "drawing-tools".into())
            .occlude()
            .flex()
            .items_center()
            .gap(u(4.))
            .p(u(4.))
            .max_w_full()
            .min_w_0()
            .rounded(u(8.))
            .bg(rgb(palette.surface))
            .font(ui::font(cx))
            .shadow(vec![
                BoxShadow {
                    color: rgba(0x0000002b).into(),
                    offset: point(px(0.), px(0.)),
                    blur_radius: ui::scaled(1., cx),
                    spread_radius: px(0.),
                    inset: false,
                },
                BoxShadow {
                    color: rgba(0x00000014).into(),
                    offset: point(px(0.), px(0.)),
                    blur_radius: ui::scaled(3., cx),
                    spread_radius: px(0.),
                    inset: false,
                },
                BoxShadow {
                    color: rgba(0x0000000d).into(),
                    offset: point(px(0.), ui::scaled(7., cx)),
                    blur_radius: ui::scaled(14., cx),
                    spread_radius: px(0.),
                    inset: false,
                },
            ])
            // The card, including its padding/divider, owns pointer input. The
            // transparent centering wrapper must not occlude the rest of the canvas.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
        // Keep the menu trigger reachable even when the tool strip scrolls.
        let mut tools = div()
            .id("drawing-tool-strip")
            .flex()
            .items_center()
            .gap(u(4.))
            .min_w_0()
            .overflow_x_scroll()
            .child(
                tool_button(
                    "drawing-tool-lock",
                    if self.tool_locked {
                        Icon::Lock
                    } else {
                        Icon::Unlock
                    },
                    format!("{} — Q", i18n::t!("drawing.tool_lock")),
                    None,
                    self.tool_locked,
                    disabled,
                    palette,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.clear_popup(cx);
                    this.toggle_tool_lock(window, cx);
                    cx.stop_propagation();
                })),
            )
            .child(divider());
        for tool in Tool::ALL.into_iter().filter(|tool| !tool.in_more_menu()) {
            let (tooltip, badge) = match tool.shortcut() {
                Some((letter, number)) => {
                    let badge = letter.to_uppercase();
                    let mut tooltip = format!("{} — {badge}", tool.label());
                    if let Some(number) = number {
                        tooltip.push_str(&format!(" / {number}"));
                    }
                    (tooltip, (!layout.compact).then_some(badge))
                }
                None => (tool.label().into(), None),
            };
            tools = tools.child(
                tool_button(
                    tool.key(),
                    tool.icon(),
                    tooltip,
                    badge,
                    active == tool,
                    disabled,
                    palette,
                )
                .debug_selector(move || format!("drawing-tool-{}", tool.key()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change_tool(tool, window, cx);
                    cx.stop_propagation();
                })),
            );
        }
        let more = tool_button(
            "drawing-more-tools",
            if active.in_more_menu() {
                active.icon()
            } else {
                Icon::DrawingMore
            },
            i18n::t!("drawing.more_tools").into(),
            None,
            open || active.in_more_menu(),
            disabled,
            palette,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.open_section(Popup::MoreTools, window, cx);
            cx.stop_propagation();
        }));
        div()
            .absolute()
            .top(u(16.))
            .left_0()
            .right_0()
            .px(u(16.))
            .flex()
            .justify_center()
            .when(open, |bar| {
                // Dismiss on canvas clicks without drawing through the menu.
                // Toolbar clicks above this shield still switch tools directly.
                bar.child(
                    div()
                        .absolute()
                        .top(u(-16.))
                        .left_0()
                        .w_full()
                        .h(u(layout.height))
                        .occlude()
                        .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                            this.dismiss_popup(window, cx);
                            cx.stop_propagation();
                        }))
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| this.clear_popup(cx))),
                )
            })
            .child(
                div()
                    .id("drawing-toolbar-anchor")
                    .relative()
                    .min_w_0()
                    .max_w_full()
                    .child(card.child(tools).child(divider()).child(more))
                    .when(open, |anchor| anchor.child(self.more_tools(palette, cx))),
            )
    }

    fn more_tools(&self, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let layout = self.chrome_layout(cx);
        let mut theme = theme::theme(cx);
        theme.hover = palette.hover;
        theme.menu_selected = palette.selected;
        let mut menu = ui::icon_menu("drawing-tools-menu", cx)
            .absolute()
            .top(u(52.))
            .right_0()
            .max_w(u((layout.width - 32.).max(0.)))
            .max_h(u((layout.height - 68. - layout.margin).max(0.)))
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.popup_scroll)
            .track_focus(&self.popup_focus);
        menu = menu.child(
            ui::icon_menu_item(
                "drawing-insert-image",
                Icon::Image,
                i18n::t!("drawing.image"),
                "9",
                false,
                &theme,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.dismiss_popup(window, cx);
                this.insert_image_file(window, cx);
                cx.stop_propagation();
            })),
        );
        for tool in Tool::ALL.into_iter().filter(|tool| tool.in_more_menu()) {
            menu = menu.child(
                ui::icon_menu_item(
                    format!("drawing-tool-{}", tool.key()),
                    tool.icon(),
                    tool.label(),
                    tool.shortcut()
                        .map(|(key, _)| key.to_uppercase().replace("SHIFT-", "Shift+"))
                        .unwrap_or_default(),
                    self.tool == tool,
                    &theme,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change_tool(tool, window, cx);
                    cx.stop_propagation();
                })),
            );
        }
        menu
    }

    pub(crate) fn selection_properties_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.workspace_properties_visible != Some(false)
            || !self.editable()
            || self.selected.is_empty()
            || self.gesture.is_some()
            || self.text.is_some()
            || self.popup.is_some()
        {
            return None;
        }
        let selection = self.selection_bounds()?;
        let scale = ui::scale(cx);
        let local = |x, y| {
            let p = self.viewport.to_screen([x, y], self.bounds) - self.bounds.origin;
            point(f32::from(p.x) / scale, f32::from(p.y) / scale)
        };
        let position = self.chrome_layout(cx).selection_properties_position(
            local(selection.x, selection.y),
            local(
                selection.x + selection.width,
                selection.y + selection.height,
            ),
        )?;
        // Moving the viewport keeps the same animation; a different selection fades in afresh.
        let mut ids: Vec<_> = self.selected.iter().collect();
        ids.sort_unstable();
        let animation_id = self.selected.hasher().hash_one(ids);
        let palette = Palette::for_theme(&theme::theme(cx));
        let button = tool_button(
            "drawing-show-properties",
            Icon::SlidersHorizontal,
            i18n::t!("drawing.show_tools").into(),
            None,
            false,
            false,
            palette,
        )
        .absolute()
        .left(u(position.x))
        .top(u(position.y))
        .occlude()
        .bg(rgb(palette.surface))
        .border_1()
        .border_color(rgb(palette.border))
        .shadow_md()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_move(|_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|_, _, _, cx| {
            cx.emit(DrawingEvent::ShowProperties);
            cx.stop_propagation();
        }));
        Some(
            button
                .with_animation(
                    ("drawing-show-properties-fade", animation_id),
                    Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                    |button, progress| button.opacity(progress),
                )
                .into_any_element(),
        )
    }
}

fn tool_button(
    id: &'static str,
    icon: Icon,
    tip: String,
    badge: Option<String>,
    selected: bool,
    disabled: bool,
    palette: Palette,
) -> Stateful<Div> {
    let tip: SharedString = tip.into();
    let foreground = if selected {
        palette.selected_foreground
    } else {
        palette.foreground
    };
    div()
        .id(id)
        .debug_selector(move || id.into())
        .relative()
        .flex_none()
        .size(u(36.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(u(8.))
        .cursor(if disabled {
            CursorStyle::Arrow
        } else {
            CursorStyle::PointingHand
        })
        .when(disabled, |el| el.opacity(0.35))
        .when(selected, |el| el.bg(rgb(palette.selected)))
        .when(!disabled, |el| {
            el.hover(move |style| {
                style.bg(rgb(if selected {
                    palette.selected
                } else {
                    palette.hover
                }))
            })
        })
        .tooltip(move |_, cx| cx.new(|_| ToolTip(tip.clone())).into())
        .child(icon.element(rgb(foreground).into()))
        .when_some(badge, |el, badge| {
            el.child(
                div()
                    .absolute()
                    .bottom(u(2.))
                    .right(u(3.))
                    .text_size(u(9.))
                    .line_height(u(10.))
                    .text_color(rgb(if selected { foreground } else { palette.muted }))
                    .child(badge),
            )
        })
}
