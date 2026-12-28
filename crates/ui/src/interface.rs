//! Shared UI units, following Zed's rem-based UI sizing. Never change platform
//! scale_factor: display DPI and event coordinates remain owned by GPUI.
use gpui::{App, Font, IntoElement, Pixels, Rems, RenderOnce, SharedString, Window, px, rems};

/// Shared baseline height for dock headers and the document tab strip.
pub const PANEL_HEADER_HEIGHT: f32 = 35.;

/// Convert a baseline (100%, 13px UI font) dimension into scalable UI units.
pub fn u(value: f32) -> Rems {
    rems(value / 16.)
}

pub fn scale(cx: &App) -> f32 {
    settings::get(cx).interface.scale()
}

/// Canvas geometry and hit regions use pixels calculated from the same scale.
pub fn scaled(value: f32, cx: &App) -> Pixels {
    px(value * scale(cx))
}

/// Center single-line menu text against icons without moving the row's hitbox.
pub fn menu_label(text: impl Into<SharedString>) -> impl IntoElement {
    MenuLabel(text.into())
}

#[derive(IntoElement)]
struct MenuLabel(SharedString);

impl RenderOnce for MenuLabel {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        use gpui::{div, prelude::*};

        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let system = window.text_system();
        let offset = if self.0.is_ascii() {
            // Keep Latin labels and key hints on a consistent capital-letter
            // baseline, even for faces with large descenders.
            let font = system.resolve_font(&style.font());
            let cap = system.cap_height(font, size);
            if cap > px(0.) {
                (cap - system.ascent(font, size) + system.descent(font, size).abs()) / 2.
            } else {
                px(0.)
            }
        } else {
            // GPUI may center the line using the requested font even when a
            // fallback supplies the glyphs. Recompute the line's baseline
            // from the actual faces, including mixed-language labels.
            let line =
                system.layout_line(self.0.clone(), size, &[style.to_run(self.0.len())], None);
            let mut ascent = px(0.);
            let mut descent = px(0.);
            for run in &line.runs {
                ascent = ascent.max(system.ascent(run.font_id, size));
                descent = descent.max(system.descent(run.font_id, size).abs());
            }
            (ascent - descent - (line.ascent - line.descent)) / 2.
        };
        div().relative().top(offset).child(self.0)
    }
}

/// Keep consecutive highlights two UI pixels apart without introducing dead
/// pointer zones or changing row heights, scroll offsets or submenu anchors.
pub fn menu_item(
    theme: &theme::Theme,
    selected: bool,
) -> impl FnOnce(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    use gpui::{prelude::*, rgb};
    move |row| {
        let row = row
            .cursor_pointer()
            .border_y(u(1.))
            .border_color(rgb(theme.menu));
        if selected {
            row.bg(rgb(theme.menu_selected))
        } else {
            row.hover(|style| style.bg(rgb(theme.hover)))
        }
    }
}

/// File-tree and drawing command menus share appearance and input isolation.
/// The host supplies positioning, focus and dismissal.
pub fn icon_menu(id: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    use gpui::{MouseButton, div, prelude::*, rgb};

    let theme = theme::theme(cx);
    div()
        .id(id)
        .debug_selector(move || id.into())
        .occlude()
        .w(u(248.))
        .p(u(4.))
        .rounded(u(8.))
        .shadow_md()
        .font(font(cx))
        .text_size(u(13.))
        .text_color(rgb(theme.text))
        .bg(rgb(theme.menu))
        .border_1()
        .border_color(rgb(theme.border))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
}

pub fn icon_menu_item(
    id: impl Into<SharedString>,
    icon: crate::Icon,
    label: impl Into<SharedString>,
    shortcut: impl Into<SharedString>,
    selected: bool,
    theme: &theme::Theme,
) -> gpui::Stateful<gpui::Div> {
    use gpui::{div, prelude::*, rgb};

    let id = id.into();
    div()
        .id(id.clone())
        .debug_selector(|| id.to_string())
        .h(u(28.))
        .px(u(8.))
        .rounded(u(4.))
        .flex_none()
        .flex()
        .items_center()
        .gap(u(8.))
        .map(menu_item(theme, selected))
        .child(
            div()
                .size(u(16.))
                .flex_none()
                .debug_selector(|| format!("{id}-icon"))
                .child(icon.element(rgb(theme.muted).into())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .debug_selector(|| format!("{id}-label"))
                .child(menu_label(label)),
        )
        .child(
            div()
                .flex_none()
                .text_size(u(12.))
                .text_color(rgb(theme.muted))
                .debug_selector(|| format!("{id}-shortcut"))
                .child(menu_label(shortcut)),
        )
}

pub fn font(cx: &App) -> Font {
    gpui::font(settings::get(cx).interface.ui_font_family.clone())
}

pub fn configure(window: &mut Window, cx: &App) {
    window.set_rem_size(scaled(16., cx));
}

pub fn card_layout(cx: &App) -> bool {
    settings::get(cx).interface.card_layout
}

/// Shared outer spacing for all workspace panes, in baseline UI units.
pub fn panel_padding(cx: &App) -> f32 {
    if card_layout(cx) { 5. } else { 0. }
}

/// Card surroundings and window chrome share the original title-bar color.
pub fn workspace_background(theme: &theme::Theme, cx: &App) -> u32 {
    if card_layout(cx) {
        theme.title_bar
    } else {
        theme.workspace_background
    }
}

/// Workspace panes keep a border in both layouts. Cards add rounded corners
/// and use outer spacing supplied by their parent.
pub fn panel(theme: &theme::Theme, background: u32, cx: &App) -> gpui::Div {
    use gpui::{Styled, prelude::*, rgb};
    gpui::div()
        .bg(rgb(background))
        .overflow_hidden()
        .border_1()
        .border_color(if card_layout(cx) {
            gpui::Hsla::from(rgb(theme.border)).opacity(0.55)
        } else {
            rgb(theme.border).into()
        })
        .when(card_layout(cx), |panel| panel.rounded(u(8.)))
}
