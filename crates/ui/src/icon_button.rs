use crate::Icon;
use gpui::{prelude::*, *};

pub const ICON_BUTTON_SIZE: f32 = 20.;

struct Tip(SharedString);
impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tooltip_label(self.0.clone(), window, cx)
    }
}

pub fn tooltip_label(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) -> Div {
    let text = text.into();
    tooltip_container(text.clone(), window, cx).child(text)
}

/// Shared tooltip chrome for plain and styled labels.
pub fn tooltip_container(text: SharedString, window: &mut Window, cx: &mut App) -> Div {
    crate::configure(window, cx);
    let theme = theme::theme(cx);
    div()
        .debug_selector(|| format!("tooltip:{text}"))
        .font(crate::font(cx))
        .max_w(window.viewport_size().width - px(16.))
        .whitespace_normal()
        .px_2()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(rgb(theme.border))
        .bg(rgb(theme.menu))
        .text_color(rgb(theme.text))
        .text_size(crate::u(12.))
        .shadow_md()
}

pub fn text_tooltip(text: impl Into<SharedString>, cx: &mut App) -> AnyView {
    cx.new(|_| Tip(text.into())).into()
}

/// A compact icon button with themed selection, disabled styling and a tooltip.
/// The host attaches its action and must omit or guard it when disabled.
pub fn icon_button(
    id: impl Into<SharedString>,
    kind: Icon,
    tooltip: &'static str,
    selected: bool,
    disabled: bool,
    theme: &theme::Theme,
) -> Stateful<Div> {
    styled_icon_button(
        id.into(),
        kind,
        move |_| tooltip.into(),
        selected,
        disabled,
        false,
        theme,
    )
}

/// Transparent panel switcher; selection is conveyed by the icon color.
pub fn panel_button(
    id: &'static str,
    kind: Icon,
    tooltip: impl Fn(&App) -> SharedString + 'static,
    selected: bool,
    theme: &theme::Theme,
) -> Stateful<Div> {
    styled_icon_button(id.into(), kind, tooltip, selected, false, true, theme)
}

/// A background-free action button for dense rows with dynamic IDs.
pub fn compact_icon_button(
    id: impl Into<SharedString>,
    kind: Icon,
    tooltip: impl Into<SharedString>,
    disabled: bool,
    theme: &theme::Theme,
) -> Stateful<Div> {
    let hover = rgb(theme.hover);
    let color = rgb(if disabled { theme.muted } else { theme.text }).into();
    let tooltip = tooltip.into();
    button(
        id.into(),
        kind.element(color),
        move |_| tooltip.clone(),
        22.,
        disabled,
    )
    .when(!disabled, |el| el.hover(move |style| style.bg(hover)))
}

/// A low-emphasis row action. Selection colors the glyph; the background
/// is transparent until hovered.
pub fn subtle_icon_button(
    id: impl Into<SharedString>,
    kind: Icon,
    tooltip: impl Into<SharedString>,
    selected: bool,
    disabled: bool,
    theme: &theme::Theme,
) -> Stateful<Div> {
    let theme = *theme;
    let tooltip = tooltip.into();
    let color =
        Hsla::from(rgb(if selected { theme.accent } else { theme.muted })).opacity(if disabled {
            0.35
        } else if selected {
            1.
        } else {
            0.80
        });
    button(
        id.into(),
        kind.element(color)
            .size(crate::u(if kind == Icon::FileDiff { 14. } else { 12. })),
        move |_| tooltip.clone(),
        18.,
        disabled,
    )
    .when(!disabled, |el| {
        el.hover(move |s| s.bg(theme.toggle_background(selected, true).unwrap()))
    })
}

fn styled_icon_button(
    id: SharedString,
    kind: Icon,
    tooltip: impl Fn(&App) -> SharedString + 'static,
    selected: bool,
    disabled: bool,
    transparent: bool,
    theme: &theme::Theme,
) -> Stateful<Div> {
    let theme = *theme;
    let color = Hsla::from(rgb(if selected { theme.accent } else { theme.text }))
        .opacity(if disabled { 0.35 } else { 1. });
    button(id, kind.element(color), tooltip, ICON_BUTTON_SIZE, disabled).when(!transparent, |el| {
        el.when_some(theme.toggle_background(selected, false), |el, color| {
            el.bg(color)
        })
        .when(!disabled, |el| {
            el.hover(move |style| style.bg(theme.toggle_background(selected, true).unwrap()))
        })
    })
}

fn button(
    id: SharedString,
    glyph: impl IntoElement,
    tooltip: impl Fn(&App) -> SharedString + 'static,
    size: f32,
    disabled: bool,
) -> Stateful<Div> {
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .size(crate::u(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::u(3.))
        .cursor(if disabled {
            CursorStyle::Arrow
        } else {
            CursorStyle::PointingHand
        })
        .tooltip(move |_, cx| text_tooltip(tooltip(cx), cx))
        .child(glyph)
}
