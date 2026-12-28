//! Canvas-relative chrome geometry, in logical UI units (not scene coordinates).
//! Both the full panel and compact popovers use the same property controls.
use super::*;
use properties::Property;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ColorSession {
    pub property: Property,
    pub targets: HashSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Popup {
    MoreTools,
    Color(ColorSession),
    Link(String),
    FrameName(String),
    Stroke,
    Text,
    Actions,
    StartHead,
    EndHead,
    Zoom,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ChromeLayout {
    pub compact: bool,
    pub width: f32,
    pub height: f32,
    pub margin: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PopoverBounds {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub max_height: f32,
}

impl ChromeLayout {
    pub fn new(size: Size<Pixels>, scale: f32) -> Self {
        let width = (f32::from(size.width) / scale).max(0.);
        let height = (f32::from(size.height) / scale).max(0.);
        Self {
            compact: width < 960. || height < 420.,
            width,
            height,
            margin: 16_f32.min(width / 8.).min(height / 8.),
        }
    }

    pub fn panel_height(self) -> f32 {
        (self.height - 76. - 64.).max(0.)
    }

    /// Position the icon beside the visible portion of a selection, in logical UI units.
    pub(super) fn selection_properties_position(
        self,
        min: Point<f32>,
        max: Point<f32>,
    ) -> Option<Point<f32>> {
        const BUTTON: f32 = 36.;
        const GAP: f32 = 14.;
        let margin = self.margin.min(8.);
        // Leave the creation toolbar and viewport controls clear.
        let top = 68.;
        let right = self.width - margin - BUTTON;
        let bottom = self.height - 64. - BUTTON;
        if right < margin
            || bottom < top
            || max.x < 0.
            || max.y < 0.
            || min.x > self.width
            || min.y > self.height
        {
            return None;
        }

        let centered_x = (min.x + (max.x - min.x - BUTTON) / 2.).clamp(margin, right);
        let x = (max.x - BUTTON).clamp(margin, right);
        let y = (max.y - BUTTON).clamp(top, bottom);
        [
            // The rotation handle extends above the selection outline.
            point(centered_x, min.y - 32. - BUTTON),
            point(x, max.y + GAP),
            point(max.x + GAP, y),
            point(min.x - GAP - BUTTON, y),
        ]
        .into_iter()
        .find(|p| (margin..=right).contains(&p.x) && (top..=bottom).contains(&p.y))
        // A selection can fill the canvas. Keep the entry inside its visible corner.
        .or(Some(point(x, y)))
    }

    pub fn popover(self) -> PopoverBounds {
        let width = 197_f32.min((self.width - self.margin * 2.).max(0.));
        let preferred: f32 = if self.compact { 72. } else { 223. };
        let left = preferred.min((self.width - self.margin - width).max(self.margin));
        // Short canvases may overlay the tools; the header/close button remains
        // within the canvas, while the body scrolls rather than clipping controls.
        let top = if self.height < 360. { self.margin } else { 76. };
        PopoverBounds {
            left,
            top,
            width,
            max_height: (self.height - top - self.margin).max(0.),
        }
    }

    pub(super) fn frame_name_popover(self, anchor: Point<f32>) -> PopoverBounds {
        let mut bounds = self.popover();
        const GAP: f32 = 8.;
        // Header, input, save button, and the card's spacing.
        const HEIGHT: f32 = 134.;
        let above = anchor.y - HEIGHT - GAP;
        let last_top = (self.height - self.margin - HEIGHT).max(self.margin);
        let last_left = (self.width - self.margin - bounds.width).max(self.margin);
        bounds.left = anchor.x.clamp(self.margin, last_left);
        bounds.top = if above >= self.margin {
            above.min(last_top)
        } else {
            (anchor.y + GAP).clamp(self.margin, last_top)
        };
        bounds.max_height = (self.height - bounds.top - self.margin).max(0.);
        bounds
    }
}

impl DrawingEditor {
    pub(crate) fn chrome_layout(&self, cx: &App) -> ChromeLayout {
        ChromeLayout::new(self.bounds.size, ui::scale(cx))
    }

    pub(crate) fn color_property(&self) -> Option<Property> {
        match &self.popup {
            Some(Popup::Color(session)) => Some(session.property),
            _ => None,
        }
    }

    pub(crate) fn compact_rail_bounds(
        &self,
        p: &properties::Properties,
        cx: &App,
    ) -> Bounds<Pixels> {
        let layout = self.chrome_layout(cx);
        let count = [
            p.stroke.available(),
            p.fill.available(),
            p.has_stroke_controls(),
            p.font_size.available(),
            !self.selected.is_empty() && self.text.is_none(),
        ]
        .into_iter()
        .filter(|visible| *visible)
        .count();
        let height = (count as f32 * 40. + 10.)
            .min(layout.panel_height().max(50.))
            .min((layout.height - 76. - layout.margin).max(0.));
        Bounds::new(
            self.bounds.origin + point(ui::scaled(layout.margin, cx), ui::scaled(76., cx)),
            size(ui::scaled(50., cx), ui::scaled(height, cx)),
        )
    }

    /// Cancel transient UI without stealing focus from another tab or window.
    pub(crate) fn clear_popup(&mut self, cx: &mut Context<Self>) {
        if self.popup.take().is_some() {
            self.cancel_gesture();
            cx.notify();
        }
    }

    pub(crate) fn dismiss_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_popup(cx);
        self.focus_text_or_canvas(window, cx);
    }

    pub(crate) fn focus_text_or_canvas(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self
            .text
            .as_ref()
            .and_then(|edit| edit.markdown.as_ref())
            .map_or_else(|| self.focus.clone(), |markdown| markdown.focus(cx));
        window.focus(&focus, cx);
    }

    fn popup_available(&self, popup: &Popup) -> bool {
        self.editable()
            && match popup {
                Popup::Color(session) => match session.property {
                    Property::Stroke | Property::Fill => self.property_available(session.property),
                    _ => false,
                },
                Popup::Stroke => {
                    self.property_available(Property::Width)
                        || self.property_available(Property::Roundness)
                        || self.property_available(Property::FillStyle)
                }
                Popup::Link(id) => self.selected.len() == 1 && self.selected.contains(id),
                Popup::FrameName(id) => self.single_frame().is_some_and(|e| e.id == *id),
                Popup::Text => self.property_available(Property::FontSize),
                Popup::Actions => !self.selected.is_empty() && self.text.is_none(),
                Popup::StartHead => self.property_available(Property::StartHead),
                Popup::EndHead => self.property_available(Property::EndHead),
                Popup::Zoom | Popup::MoreTools => true,
            }
    }

    pub(crate) fn open_section(
        &mut self,
        popup: Popup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popup.as_ref() == Some(&popup) {
            self.dismiss_popup(window, cx);
            return;
        }
        if !self.popup_available(&popup) {
            return;
        }
        let editing_text = popup == Popup::Text && self.text.is_some();
        if !editing_text {
            self.finish_text(window, cx);
            if self.text.is_some() {
                return;
            }
        }
        self.clear_popup(cx);
        self.cancel_gesture();
        // Reopening an uncommon head must show its selected option.
        let properties = self.properties();
        let head = match &popup {
            Popup::StartHead => Some(&properties.start_head),
            Popup::EndHead => Some(&properties.end_head),
            _ => None,
        };
        self.head_options_expanded = matches!(head, Some(properties::Value::Common(head))
            if !matches!(head, drawing::Arrowhead::None | drawing::Arrowhead::Arrow
                | drawing::Arrowhead::Triangle | drawing::Arrowhead::TriangleOutline));
        // The zoom menu lives in the workspace status bar. Keep keyboard
        // events (including Escape) in the drawing while it is open.
        let keep_editor_focus = editing_text || popup == Popup::Zoom;
        self.popup = Some(popup);
        self.popup_scroll.set_offset(point(px(0.), px(0.)));
        if keep_editor_focus {
            self.focus_text_or_canvas(window, cx);
        } else {
            window.focus(&self.popup_focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn focus_after_property(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(
            if matches!(
                self.popup,
                Some(
                    Popup::Stroke
                        | Popup::Text
                        | Popup::Actions
                        | Popup::StartHead
                        | Popup::EndHead
                )
            ) {
                &self.popup_focus
            } else {
                &self.focus
            },
            cx,
        );
    }

    pub(crate) fn sync_chrome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(popup) = &self.popup
            && (!self.popup_available(popup)
                || (matches!(popup, Popup::Stroke | Popup::Text | Popup::Actions)
                    && !self.chrome_layout(cx).compact))
        {
            let owns_focus = self.popup_focus.contains_focused(window, cx)
                || self.property_input.read(cx).focus.is_focused(window);
            self.clear_popup(cx);
            if owns_focus {
                window.focus(&self.focus, cx);
            }
        }
    }

    /// Popovers own Escape and editing keys. They must not delete/move the
    /// selection or change creation tools while a control is being edited.
    pub(crate) fn popup_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(popup) = &self.popup else {
            return false;
        };
        if self.property_input.read(cx).focus.is_focused(window) {
            // PropertyInput handles commands; printable keys must reach its input handler.
            return true;
        }
        if *popup == Popup::Text && self.text.is_some() && event.keystroke.key != "escape" {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.dismiss_popup(window, cx),
            "enter" if matches!(popup, Popup::StartHead | Popup::EndHead) => {
                self.dismiss_popup(window, cx);
            }
            "tab"
                if matches!(
                    popup,
                    Popup::Color(_) | Popup::Link(_) | Popup::FrameName(_)
                ) =>
            {
                window.focus(&self.property_input.read(cx).focus.clone(), cx);
            }
            "enter"
                if matches!(
                    popup,
                    Popup::Color(_) | Popup::Link(_) | Popup::FrameName(_)
                ) =>
            {
                self.property_input.update(cx, |input, cx| {
                    window.focus(&input.focus, cx);
                    input.submit(cx);
                });
            }
            _ if matches!(popup, Popup::StartHead | Popup::EndHead) => {
                self.head_picker_key(event, window, cx);
            }
            _ => {}
        }
        cx.stop_propagation();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::ChromeLayout;
    use gpui::{point, px, size};

    #[test]
    fn layout_is_canvas_relative_scale_aware_and_bounds_popovers() {
        for scale in [0.75, 1., 1.25, 1.5, 2.] {
            for (w, h) in [(1200., 900.), (900., 700.), (400., 300.), (240., 180.)] {
                let layout = ChromeLayout::new(size(px(w * scale), px(h * scale)), scale);
                assert_eq!(layout.compact, w < 960. || h < 420.);
                let popup = layout.popover();
                assert!(popup.left >= 0. && popup.top >= 0.);
                assert!(popup.left + popup.width <= w);
                assert!(popup.top + popup.max_height <= h);
            }
        }
    }

    #[test]
    fn frame_name_popup_stays_near_the_frame_and_inside_the_canvas() {
        let layout = ChromeLayout::new(size(px(750.), px(450.)), 1.5);
        let above = layout.frame_name_popover(point(210., 200.));
        assert_eq!(above.left, 210.);
        assert!(above.top < 200.);
        let near_corner = layout.frame_name_popover(point(490., 20.));
        assert!(near_corner.top > 20.);
        assert!(near_corner.left < 490.);
        assert!(near_corner.left + near_corner.width <= layout.width);
        assert!(near_corner.top + near_corner.max_height <= layout.height);
    }
}
