//! Font-independent title-bar symbols, drawn in a consistent 16px vector grid.
use gpui::*;

#[derive(Clone, Copy)]
pub enum WindowIcon {
    Minimize,
    Maximize,
    Restore,
    Close,
    Plus,
}

pub fn window_button(
    id: &'static str,
    symbol: WindowIcon,
    area: WindowControlArea,
    theme: theme::Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(crate::u(20.))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(icon(symbol, theme.text))
        .window_control_area(area)
        .hover(move |style| style.bg(rgb(theme.hover)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

pub fn icon(kind: WindowIcon, color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let scale = f32::from(bounds.size.width) / 16.;
            let mut path = PathBuilder::stroke(px(1.2 * scale));
            let mut line = |points: &[(f32, f32)]| {
                for (index, &(x, y)) in points.iter().enumerate() {
                    let position = bounds.origin + point(px(x * scale), px(y * scale));
                    if index == 0 {
                        path.move_to(position);
                    } else {
                        path.line_to(position);
                    }
                }
            };
            match kind {
                WindowIcon::Minimize => line(&[(4., 8.), (12., 8.)]),
                WindowIcon::Maximize => line(&[
                    (4.5, 4.5),
                    (11.5, 4.5),
                    (11.5, 11.5),
                    (4.5, 11.5),
                    (4.5, 4.5),
                ]),
                WindowIcon::Restore => {
                    line(&[(3.5, 6.5), (9.5, 6.5), (9.5, 12.5), (3.5, 12.5), (3.5, 6.5)]);
                    line(&[(7., 5.), (7., 3.5), (12.5, 3.5), (12.5, 9.), (11., 9.)]);
                }
                WindowIcon::Close => {
                    line(&[(4.5, 4.5), (11.5, 11.5)]);
                    line(&[(11.5, 4.5), (4.5, 11.5)]);
                }
                WindowIcon::Plus => {
                    line(&[(3.5, 8.), (12.5, 8.)]);
                    line(&[(8., 3.5), (8., 12.5)]);
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .size(crate::u(16.))
    .flex_none()
}
