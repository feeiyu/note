//! Bucket and eyedropper lifetimes differ: the bucket remains a tool after
//! each fill, but the eyedropper temporarily takes over pointer input without
//! clearing the current tool, selection, or color popup.
use super::*;
use properties::{Change, Property};
use std::{borrow::Cow, time::Duration};

pub(crate) const PICKS: [&str; 5] = ["#ffffff", "#ffc9c9", "#b2f2bb", "#a5d8ff", "#ffec99"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Shortcut,
    Palette,
    HeldAlt,
}

pub(crate) struct Picker {
    property: Property,
    mode: Mode,
    down: bool,
    preview: Option<(Change, HashSet<String>)>,
}

impl Picker {
    fn new(property: Property, mode: Mode) -> Self {
        Self {
            property,
            mode,
            down: false,
            preview: None,
        }
    }

    fn change(&self, alt: bool, color: String) -> Change {
        if (self.property == Property::Stroke) ^ (self.mode == Mode::Shortcut && alt) {
            Change::Stroke(color)
        } else {
            Change::Fill(color)
        }
    }

    pub(crate) fn apply_preview(&self, element: &mut Cow<'_, Element>) {
        if let Some((change, targets)) = &self.preview
            && targets.contains(&element.id)
        {
            change.apply(element.to_mut(), false);
        }
    }
}

impl DrawingEditor {
    pub(crate) fn bucket_color(&self) -> &str {
        if drawing::color::is_transparent(&self.style.background_color) {
            PICKS[2]
        } else {
            &self.style.background_color
        }
    }

    fn fill_region(&mut self, point: [f64; 2], cx: &mut Context<Self>) {
        self.bucket_notice = None;
        let mut scene = self.document.scene().clone();
        let mut style = self.style.clone();
        style.background_color = self.bucket_color().into();
        match drawing::bucket::fill(&mut scene, point, &style, new_id()) {
            Ok(true) => {
                // Geometry already resolved group/frame membership.
                self.commit_prepared(scene, cx);
            }
            Ok(false) => {}
            Err(reason) => {
                let message = match reason {
                    drawing::bucket::Failure::Open => i18n::t!("drawing.bucket_open"),
                    drawing::bucket::Failure::TooComplex => i18n::t!("drawing.bucket_complex"),
                };
                let timer = cx.background_executor().timer(Duration::from_secs(3));
                let task = cx.spawn(async move |editor, cx| {
                    timer.await;
                    editor
                        .update(cx, |this, cx| {
                            this.bucket_notice = None;
                            cx.notify();
                        })
                        .ok();
                });
                self.bucket_notice = Some((message, task));
            }
        }
    }

    pub(crate) fn toggle_palette_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(property) = self.color_property() {
            self.picker = self
                .picker
                .is_none()
                .then(|| Picker::new(property, Mode::Palette));
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(crate) fn color_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let m = key.modifiers;
        if !self.editable() || m.control || m.platform {
            return false;
        }
        if self.picker.is_some() && key.key == "escape" {
            self.picker = None;
            cx.notify();
            return true;
        }
        if self.color_property().is_some() && !m.alt && !m.shift && key.key == "i" {
            window.prevent_default();
            self.toggle_palette_picker(window, cx);
            return true;
        }
        if self.popup.is_some()
            || self.text.is_some()
            || self.gesture.is_some()
            || self.opacity.is_some()
            || self.space_pan
            || self.crop_edit.is_some()
            || m.alt
        {
            return false;
        }
        match (key.key.as_str(), m.shift) {
            ("b", false) if self.tool == Tool::Bucket && self.picker.is_none() => {
                let colors = &PICKS[1..];
                let next = colors
                    .iter()
                    .position(|c| *c == self.bucket_color())
                    .map_or(0, |i| (i + 1) % colors.len());
                self.style.background_color = colors[next].into();
            }
            ("i", false) | ("g" | "G" | "s" | "S", true) => {
                let property = if key.key.eq_ignore_ascii_case("s") {
                    Property::Stroke
                } else {
                    Property::Fill
                };
                self.picker = Some(Picker::new(property, Mode::Shortcut));
            }
            ("g" | "s", false) => {
                let property = if key.key == "s" {
                    Property::Stroke
                } else {
                    Property::Fill
                };
                if !self.property_available(property) {
                    return false;
                }
                self.open_color(property, window, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(crate) fn color_modifiers(&mut self, m: Modifiers, cx: &mut Context<Self>) -> bool {
        if let Some(picker) = &self.picker {
            if picker.mode == Mode::HeldAlt && !m.alt {
                self.picker = None;
            }
        } else if m.alt
            && !m.control
            && !m.platform
            && self.editable()
            && self.gesture.is_none()
            && self.opacity.is_none()
            && !self.space_pan
            && let Some(property) = self.color_property().or_else(|| {
                (self.tool == Tool::Bucket && self.popup.is_none()).then_some(Property::Fill)
            })
        {
            self.picker = Some(Picker::new(property, Mode::HeldAlt));
        } else {
            return false;
        }
        cx.notify();
        true
    }

    pub(crate) fn color_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.button != MouseButton::Left || self.space_pan {
            self.picker = None;
            return false;
        }
        if let Some(picker) = &mut self.picker {
            picker.down = true;
        } else if self.tool == Tool::Bucket {
            if event.modifiers.alt {
                let mut picker = Picker::new(Property::Fill, Mode::HeldAlt);
                picker.down = true;
                self.picker = Some(picker);
            } else {
                self.gesture = Some(Gesture::Bucket(
                    self.viewport.to_scene(event.position, self.bounds),
                ));
            }
        } else {
            return false;
        }
        cx.notify();
        true
    }

    /// Sample once per displayed frame, not once per mouse event. The cursor
    /// and the edit preview must always show the same unmodified scene color.
    pub(crate) fn preview_pick(&mut self, window: &Window) -> Option<u32> {
        self.picker.as_ref()?;
        let color = self.sample_color(window.mouse_position(), window);
        if let Some(picker) = &self.picker
            && picker.down
            && !self.selected.is_empty()
            && (self.tool.is_selection() || self.color_property().is_some())
            && self.text.is_none()
        {
            let change = picker.change(window.modifiers().alt, format!("#{color:06x}"));
            let targets = self.property_targets(change.property());
            self.picker.as_mut().unwrap().preview = Some((change, targets));
        }
        Some(color)
    }

    pub(crate) fn color_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.button != MouseButton::Left {
            return false;
        }
        if let Some(Gesture::Bucket(point)) = self.gesture {
            self.gesture = None;
            if self.editable() && self.tool == Tool::Bucket {
                self.fill_region(point, cx);
            }
            cx.notify();
            return true;
        }
        if !self.picker.as_ref().is_some_and(|p| p.down) {
            return false;
        }
        let picker = self.picker.take().unwrap();
        if self.editable() && self.bounds.contains(&event.position) {
            let color = format!("#{:06x}", self.sample_color(event.position, window));
            let change = picker.change(event.modifiers.alt, color.clone());
            if self.color_property().is_some() {
                self.apply_property(change, window, cx);
                self.property_input.update(cx, |input, cx| {
                    input.reset(property_input::InputMode::Color, &color, window, cx);
                });
            } else if self.tool.is_selection() && !self.selected.is_empty() {
                // A shortcut pick changes the selection, not the next tool's
                // defaults. Include bound text for stroke but not background.
                let targets = self.property_targets(change.property());
                let mut scene = self.document.scene().clone();
                for e in &mut scene.elements {
                    if targets.contains(&e.id) {
                        change.apply(e, false);
                    }
                }
                self.commit_prepared(scene, cx);
            } else {
                self.remember_property(&change);
            }
            if picker.mode == Mode::HeldAlt && event.modifiers.alt {
                self.picker = Some(Picker::new(picker.property, Mode::HeldAlt));
            }
        }
        cx.notify();
        true
    }

    pub(crate) fn paint_color_cursor(&self, sample: Option<u32>, window: &mut Window, cx: &App) {
        if !self.editable() || self.space_pan || matches!(self.gesture, Some(Gesture::Pan { .. })) {
            return;
        }
        let pointer = window.mouse_position();
        let (color, diameter) = if let Some(sample) = sample {
            (rgb(sample), 32.)
        } else if self.tool == Tool::Bucket {
            (render::color(self.bucket_color(), 100).to_rgb(), 14.)
        } else {
            return;
        };
        let diameter = ui::scaled(diameter, cx)
            .min(self.bounds.size.width)
            .min(self.bounds.size.height);
        let gap = ui::scaled(7., cx);
        let beside = |cursor: Pixels, start: Pixels, end: Pixels| {
            let p = if cursor + gap + diameter <= end {
                cursor + gap
            } else {
                cursor - gap - diameter
            };
            p.clamp(start, (end - diameter).max(start))
        };
        let origin = point(
            beside(pointer.x, self.bounds.left(), self.bounds.right()),
            beside(pointer.y, self.bounds.top(), self.bounds.bottom()),
        );
        let dark = color.r * 0.299 + color.g * 0.587 + color.b * 0.114 < 0.5;
        let bounds = Bounds::new(origin, size(diameter, diameter));
        window.paint_quad(
            fill(bounds, color)
                .corner_radii(diameter / 2.)
                .border_widths(px(1.))
                .border_color(rgb(if dark { 0xffffff } else { 0x222222 })),
        );
    }
}
