//! Shared, scale-aware preview controls. The host executes the returned action.
use gpui::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewButton {
    Edit,
    Open,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PreviewOpen {
    Unavailable,
    Expand,
    Drawing,
}

impl PreviewOpen {
    fn presentation(self) -> (ui::Icon, Option<&'static str>) {
        match self {
            Self::Unavailable => (ui::Icon::Maximize, None),
            Self::Expand => (ui::Icon::Maximize, Some("media.expand_preview")),
            Self::Drawing => (ui::Icon::ArrowUpRight, Some("media.open_drawing")),
        }
    }
}

pub struct PreviewControls {
    pub bounds: Bounds<Pixels>,
    pub open: PreviewOpen,
    /// Images and drawings have arbitrary colors; Mermaid already has a themed surface.
    pub backdrop: bool,
    /// Requested UI scale; reduced when the preview is too small for the toolbar.
    pub ui_scale: f32,
}

impl PreviewControls {
    const BUTTONS: [PreviewButton; 2] = [PreviewButton::Edit, PreviewButton::Open];

    fn scale(&self) -> f32 {
        (f32::from(self.bounds.size.width) / 56.)
            .min(f32::from(self.bounds.size.height) / 32.)
            .clamp(0., self.ui_scale)
    }

    fn presentation(&self, button: PreviewButton) -> (ui::Icon, bool) {
        match button {
            PreviewButton::Edit => (ui::Icon::PreviewCode, true),
            PreviewButton::Open => {
                let (icon, tooltip) = self.open.presentation();
                (icon, tooltip.is_some())
            }
        }
    }

    /// Hit regions and message keys for buttons that can be used.
    pub fn tooltip_targets(
        &self,
        edit_label: &'static str,
    ) -> impl Iterator<Item = (Bounds<Pixels>, &'static str)> {
        [
            (PreviewButton::Edit, Some(edit_label)),
            (PreviewButton::Open, self.open.presentation().1),
        ]
        .into_iter()
        .filter_map(|(button, label)| Some((self.button_bounds(button), label?)))
    }

    pub fn button_bounds(&self, button: PreviewButton) -> Bounds<Pixels> {
        let offset = match button {
            PreviewButton::Edit => 50.,
            PreviewButton::Open => 26.,
        };
        let scale = self.scale();
        Bounds::new(
            point(
                self.bounds.right() - px(offset * scale),
                self.bounds.top() + px(6. * scale),
            ),
            size(px(20. * scale), px(20. * scale)),
        )
    }

    pub fn button_at(&self, position: Point<Pixels>) -> Option<PreviewButton> {
        if !self.bounds.contains(&position) {
            return None;
        }
        Self::BUTTONS.into_iter().find(|&button| {
            self.presentation(button).1 && self.button_bounds(button).contains(&position)
        })
    }

    fn toolbar_bounds(&self) -> Bounds<Pixels> {
        let scale = self.scale();
        Bounds::new(
            self.button_bounds(PreviewButton::Edit).origin - point(px(2. * scale), px(2. * scale)),
            size(px(48. * scale), px(24. * scale)),
        )
    }

    pub fn paint(&self, hovered: bool, window: &mut Window, cx: &mut App) {
        if !hovered {
            return;
        }
        let theme = theme::theme(cx);
        if self.backdrop {
            let scale = self.scale();
            let bounds = self.toolbar_bounds();
            let quad = fill(bounds, rgb(theme.modal))
                .corner_radii(px(4. * scale))
                .border_widths(px(scale))
                .border_color(rgb(theme.border));
            window.with_content_mask(
                Some(ContentMask {
                    bounds: self.bounds,
                }),
                |window| {
                    window.paint_drop_shadows(
                        bounds,
                        quad.corner_radii,
                        &[BoxShadow {
                            inset: false,
                            color: rgba(0x00000033).into(),
                            offset: point(px(0.), px(scale)),
                            blur_radius: px(3. * scale),
                            spread_radius: px(0.),
                        }],
                    );
                    window.paint_quad(quad);
                },
            );
        }
        for button in Self::BUTTONS {
            let bounds = self.button_bounds(button);
            let (icon, enabled) = self.presentation(button);
            if enabled && bounds.contains(&window.mouse_position()) {
                window.paint_quad(
                    fill(bounds, rgb(theme.button_hover)).corner_radii(px(4. * self.scale())),
                );
            }
            let color = rgb(if enabled { theme.text } else { theme.muted }).into();
            let scale = self.scale();
            window
                .paint_svg(
                    Bounds::new(
                        bounds.origin + point(px(2. * scale), px(2. * scale)),
                        size(px(16. * scale), px(16. * scale)),
                    ),
                    icon.path().into(),
                    None,
                    TransformationMatrix::default(),
                    color,
                    cx,
                )
                .ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PreviewButton, PreviewControls, PreviewOpen};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn controls_keep_edit_left_of_open_in_each_open_state() {
        let mut controls = PreviewControls {
            bounds: Bounds::new(point(px(100.), px(100.)), size(px(400.), px(200.))),
            open: PreviewOpen::Expand,
            backdrop: false,
            ui_scale: 1.,
        };
        let edit = controls.button_bounds(PreviewButton::Edit);
        let open = controls.button_bounds(PreviewButton::Open);
        assert!(edit.right() < open.left());
        assert_eq!(open.right(), controls.bounds.right() - px(6.));
        for (state, icon, open_label) in [
            (
                PreviewOpen::Expand,
                ui::Icon::Maximize,
                Some("media.expand_preview"),
            ),
            (
                PreviewOpen::Drawing,
                ui::Icon::ArrowUpRight,
                Some("media.open_drawing"),
            ),
            (PreviewOpen::Unavailable, ui::Icon::Maximize, None),
        ] {
            controls.open = state;
            let enabled = open_label.is_some();
            assert_eq!(controls.presentation(PreviewButton::Open), (icon, enabled));
            assert_eq!(controls.button_at(edit.center()), Some(PreviewButton::Edit));
            assert_eq!(
                controls.button_at(open.center()),
                enabled.then_some(PreviewButton::Open)
            );
            let mut tooltips = controls.tooltip_targets("media.edit_link");
            assert_eq!(tooltips.next(), Some((edit, "media.edit_link")));
            assert_eq!(tooltips.next(), open_label.map(|label| (open, label)));
            assert_eq!(tooltips.next(), None);
        }
    }

    #[test]
    fn interface_zoom_scales_paint_and_hit_regions_together() {
        let mut controls = PreviewControls {
            bounds: Bounds::new(point(px(100.), px(100.)), size(px(400.), px(200.))),
            open: PreviewOpen::Expand,
            backdrop: true,
            ui_scale: 2.,
        };
        let button = controls.button_bounds(PreviewButton::Open);
        assert_eq!(button.size, size(px(40.), px(40.)));
        assert_eq!(
            controls.button_at(button.center()),
            Some(PreviewButton::Open)
        );
        controls.bounds.size = size(px(30.), px(20.));
        let button = controls.button_bounds(PreviewButton::Open);
        assert!(controls.bounds.contains(&button.bottom_right()));
        assert_eq!(
            controls.button_at(button.center()),
            Some(PreviewButton::Open)
        );
    }

    #[test]
    fn tiny_previews_keep_both_controls_inside_the_image() {
        for dimensions in [(20., 10.), (1., 1.), (40., 300.)] {
            let controls = PreviewControls {
                bounds: Bounds::new(
                    point(px(10.), px(20.)),
                    size(px(dimensions.0), px(dimensions.1)),
                ),
                open: PreviewOpen::Expand,
                backdrop: true,
                ui_scale: 1.,
            };
            let toolbar = controls.toolbar_bounds();
            assert!(controls.bounds.contains(&toolbar.origin));
            assert!(controls.bounds.contains(&toolbar.bottom_right()));
            for button in PreviewControls::BUTTONS {
                let bounds = controls.button_bounds(button);
                assert!(controls.bounds.contains(&bounds.origin));
                assert!(controls.bounds.contains(&bounds.bottom_right()));
                assert_eq!(controls.button_at(bounds.center()), Some(button));
            }
        }
    }

    #[test]
    fn backdrop_preserves_hit_targets_and_has_readable_theme_colors() {
        let mut controls = PreviewControls {
            bounds: Bounds::new(point(px(100.), px(100.)), size(px(240.), px(120.))),
            open: PreviewOpen::Expand,
            backdrop: false,
            ui_scale: 1.,
        };
        let edit = controls.button_bounds(PreviewButton::Edit);
        let open = controls.button_bounds(PreviewButton::Open);
        controls.backdrop = true;
        assert_eq!(edit, controls.button_bounds(PreviewButton::Edit));
        assert_eq!(open, controls.button_bounds(PreviewButton::Open));
        assert_eq!(controls.toolbar_bounds().size, size(px(48.), px(24.)));
        fn luminance(rgb: u32) -> f64 {
            [16, 8, 0]
                .into_iter()
                .zip([0.2126, 0.7152, 0.0722])
                .map(|(shift, weight)| {
                    let c = ((rgb >> shift) & 255) as f64 / 255.;
                    weight
                        * if c <= 0.04045 {
                            c / 12.92
                        } else {
                            ((c + 0.055) / 1.055).powf(2.4)
                        }
                })
                .sum()
        }
        for theme in [&theme::DARK, &theme::LIGHT] {
            let text = luminance(theme.text);
            for background in [theme.modal, theme.button_hover] {
                let background = luminance(background);
                assert!((text.max(background) + 0.05) / (text.min(background) + 0.05) >= 4.5);
            }
        }
    }
}
