//! Client decorations: a themed one-pixel frame and compositor resize handles.
//! Server-decorated windows keep their native frame.
use gpui::prelude::*;
use gpui::*;

// Keep native macOS controls over our own draggable title bar, as in Zed.
const MAC_INSET: Pixels = px(9.);

pub fn mac_title_height(window: &Window) -> Pixels {
    (window.rem_size() * 1.75).max(px(34.))
}

pub fn mac_title_padding(window: &Window) -> Pixels {
    if window.is_fullscreen() || window.is_simple_fullscreen() {
        px(8.)
    } else {
        px(78.)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, gpui::Action)]
#[action(namespace = window, no_json)]
pub enum WindowCommand {
    Minimize,
    Zoom,
    Close,
}

pub fn double_click(window: &Window) {
    if cfg!(target_os = "macos") {
        window.titlebar_double_click();
    } else if !cfg!(target_os = "windows") {
        window.zoom_window();
    }
}

pub fn window_options(title: impl Into<SharedString>) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            traffic_light_position: cfg!(target_os = "macos")
                .then_some(point(MAC_INSET, MAC_INSET)),
        }),
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        window_decorations: Some(if cfg!(target_os = "macos") {
            WindowDecorations::Server
        } else {
            WindowDecorations::Client
        }),
        window_background: if cfg!(target_os = "linux") {
            WindowBackgroundAppearance::Transparent
        } else {
            WindowBackgroundAppearance::Opaque
        },
        ..crate::app_window_options()
    }
}

const INSET: f32 = 8.;
const CORNER_RADIUS: Pixels = px(6.);
const BORDER_WIDTH: Pixels = px(1.);

#[derive(Clone, Copy, Default)]
struct Edges {
    top: bool,
    bottom: bool,
    left: bool,
    right: bool,
}

impl Edges {
    fn for_window(decorations: Decorations, maximized: bool, fullscreen: bool) -> Self {
        match decorations {
            Decorations::Client { tiling } if !maximized && !fullscreen => Self {
                top: !tiling.top,
                bottom: !tiling.bottom,
                left: !tiling.left,
                right: !tiling.right,
            },
            _ => Self::default(),
        }
    }

    fn any(self) -> bool {
        self.top || self.bottom || self.left || self.right
    }

    fn corners(self) -> Corners<Pixels> {
        let radius = |rounded| if rounded { CORNER_RADIUS } else { px(0.) };
        Corners {
            top_left: radius(self.top && self.left),
            top_right: radius(self.top && self.right),
            bottom_left: radius(self.bottom && self.left),
            bottom_right: radius(self.bottom && self.right),
        }
    }

    fn border_widths(self) -> gpui::Edges<Pixels> {
        let width = |visible| if visible { BORDER_WIDTH } else { px(0.) };
        gpui::Edges {
            top: width(self.top),
            bottom: width(self.bottom),
            left: width(self.left),
            right: width(self.right),
        }
    }
}

fn content_insets(border: gpui::Edges<Pixels>, corners: Corners<Pixels>) -> gpui::Edges<Pixels> {
    // GPUI only clips children to a rectangle. Leave enough room on the
    // sides that meet a round corner so the content cannot paint over its arc.
    gpui::Edges {
        top: border.top.max(corners.top_left.max(corners.top_right) / 2.),
        bottom: border
            .bottom
            .max(corners.bottom_left.max(corners.bottom_right) / 2.),
        left: border
            .left
            .max(corners.top_left.max(corners.bottom_left) / 2.),
        right: border
            .right
            .max(corners.top_right.max(corners.bottom_right) / 2.),
    }
}

pub fn frame(content: impl IntoElement, background: Rgba, window: &mut Window, cx: &App) -> Div {
    let theme = theme::theme(cx);
    let decorations = window.window_decorations();
    let edges = Edges::for_window(decorations, window.is_maximized(), window.is_fullscreen());
    // The platform applies tiled/fullscreen edge constraints to this nominal
    // inset. Keep it stable across maximize/restore to avoid geometry churn.
    window.set_client_inset(px(if matches!(decorations, Decorations::Client { .. }) {
        INSET
    } else {
        0.
    }));
    let corners = edges.corners();
    let border = edges.border_widths();
    let padding = content_insets(border, corners);
    let body = div()
        .size_full()
        .relative()
        .when(!edges.any(), |body| body.bg(background))
        .when(edges.any(), |body| {
            body.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let corners = corners.clamp_radii_for_quad_size(bounds.size);
                        if edges.top && edges.bottom && edges.left && edges.right {
                            window.paint_drop_shadows(
                                bounds,
                                corners,
                                &[BoxShadow {
                                    inset: false,
                                    color: rgba(0x00000066).into(),
                                    offset: point(px(0.), px(0.)),
                                    blur_radius: px(4.),
                                    spread_radius: px(0.),
                                }],
                            );
                        }
                        // Paint the border with the background so the outer
                        // edge is antialiased only once.
                        window.paint_quad(
                            fill(bounds, background)
                                .corner_radii(corners)
                                .border_widths(border)
                                .border_color(rgb(theme.border)),
                        );
                    },
                )
                .absolute()
                .inset_0(),
            )
        })
        .pt(padding.top)
        .pb(padding.bottom)
        .pl(padding.left)
        .pr(padding.right)
        .child(div().size_full().overflow_hidden().child(content));
    div()
        .relative()
        .size_full()
        .when(edges.top, |el| el.pt(px(INSET)))
        .when(edges.bottom, |el| el.pb(px(INSET)))
        .when(edges.left, |el| el.pl(px(INSET)))
        .when(edges.right, |el| el.pr(px(INSET)))
        .child(body)
        .when(edges.any(), |el| {
            el.children(
                [
                    (ResizeEdge::Top, edges.top),
                    (ResizeEdge::Bottom, edges.bottom),
                    (ResizeEdge::Left, edges.left),
                    (ResizeEdge::Right, edges.right),
                    (ResizeEdge::TopLeft, edges.top && edges.left),
                    (ResizeEdge::TopRight, edges.top && edges.right),
                    (ResizeEdge::BottomLeft, edges.bottom && edges.left),
                    (ResizeEdge::BottomRight, edges.bottom && edges.right),
                ]
                .into_iter()
                .filter(|(_, enabled)| *enabled)
                .map(|(edge, _)| resize_handle(edge, edges)),
            )
        })
}

fn resize_handle(edge: ResizeEdge, edges: Edges) -> Div {
    let base = div().absolute();
    let (handle, cursor) = match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => (
            base.left(px(if edges.left { INSET } else { 0. }))
                .right(px(if edges.right { INSET } else { 0. }))
                .h(px(INSET))
                .map(|el| {
                    if edge == ResizeEdge::Top {
                        el.top_0()
                    } else {
                        el.bottom_0()
                    }
                }),
            CursorStyle::ResizeUpDown,
        ),
        ResizeEdge::Left | ResizeEdge::Right => (
            base.top(px(if edges.top { INSET } else { 0. }))
                .bottom(px(if edges.bottom { INSET } else { 0. }))
                .w(px(INSET))
                .map(|el| {
                    if edge == ResizeEdge::Left {
                        el.left_0()
                    } else {
                        el.right_0()
                    }
                }),
            CursorStyle::ResizeLeftRight,
        ),
        ResizeEdge::TopLeft => (
            base.top_0().left_0().size(px(INSET)),
            CursorStyle::ResizeUpLeftDownRight,
        ),
        ResizeEdge::TopRight => (
            base.top_0().right_0().size(px(INSET)),
            CursorStyle::ResizeUpRightDownLeft,
        ),
        ResizeEdge::BottomLeft => (
            base.bottom_0().left_0().size(px(INSET)),
            CursorStyle::ResizeUpRightDownLeft,
        ),
        ResizeEdge::BottomRight => (
            base.bottom_0().right_0().size(px(INSET)),
            CursorStyle::ResizeUpLeftDownRight,
        ),
    };
    handle
        .cursor(cursor)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            super::platform_window::start_resize(window, edge, cx);
            cx.stop_propagation();
        })
}

#[cfg(test)]
mod tests {
    use super::{BORDER_WIDTH, CORNER_RADIUS, Edges, content_insets};
    use gpui::{Corners, Decorations, Tiling, px};

    #[test]
    fn native_maximized_and_fullscreen_windows_have_no_extra_frame() {
        assert!(!Edges::for_window(Decorations::Server, false, false).any());
        let client = Decorations::Client {
            tiling: Tiling::default(),
        };
        assert!(Edges::for_window(client, false, false).any());
        assert!(!Edges::for_window(client, true, false).any());
        assert!(!Edges::for_window(client, false, true).any());
    }

    #[test]
    fn tiled_edges_do_not_get_borders_or_resize_handles() {
        let edges = Edges::for_window(
            Decorations::Client {
                tiling: Tiling {
                    top: true,
                    left: true,
                    ..Default::default()
                },
            },
            false,
            false,
        );
        assert!(!edges.top && !edges.left && edges.bottom && edges.right);
    }

    #[test]
    fn content_only_reserves_clearance_for_rounded_corners() {
        let window = |tiling| Edges::for_window(Decorations::Client { tiling }, false, false);
        let floating = window(Tiling::default());
        assert_eq!(floating.corners(), Corners::from(CORNER_RADIUS));
        assert_eq!(
            content_insets(floating.border_widths(), floating.corners()),
            gpui::Edges::from(CORNER_RADIUS / 2.)
        );

        let tiled = window(Tiling {
            top: true,
            left: true,
            ..Default::default()
        });
        let corners = tiled.corners();
        assert_eq!(
            corners,
            Corners {
                bottom_right: CORNER_RADIUS,
                ..Default::default()
            }
        );
        assert_eq!(
            content_insets(tiled.border_widths(), corners),
            gpui::Edges {
                bottom: CORNER_RADIUS / 2.,
                right: CORNER_RADIUS / 2.,
                ..Default::default()
            }
        );

        let straight = window(Tiling {
            top: true,
            bottom: true,
            ..Default::default()
        });
        assert_eq!(
            content_insets(straight.border_widths(), straight.corners()),
            gpui::Edges {
                left: BORDER_WIDTH,
                right: BORDER_WIDTH,
                ..Default::default()
            }
        );
        let native = Edges::for_window(Decorations::Server, false, false);
        assert_eq!(
            content_insets(native.border_widths(), native.corners()),
            gpui::Edges::from(px(0.))
        );
    }
}
