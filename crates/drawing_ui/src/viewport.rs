use gpui::{Bounds, Pixels, Point, point, px};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Viewport {
    pub offset: [f64; 2],
    pub zoom: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            offset: [32., 32.],
            zoom: 1.,
        }
    }
}

impl Viewport {
    pub fn to_screen(self, p: [f64; 2], bounds: Bounds<Pixels>) -> Point<Pixels> {
        bounds.origin
            + point(
                px((p[0] * self.zoom + self.offset[0]) as f32),
                px((p[1] * self.zoom + self.offset[1]) as f32),
            )
    }
    pub fn to_scene(self, p: Point<Pixels>, bounds: Bounds<Pixels>) -> [f64; 2] {
        let local = p - bounds.origin;
        [
            (f32::from(local.x) as f64 - self.offset[0]) / self.zoom,
            (f32::from(local.y) as f64 - self.offset[1]) / self.zoom,
        ]
    }
    pub fn zoom_at(&mut self, p: Point<Pixels>, bounds: Bounds<Pixels>, factor: f64) {
        let scene = self.to_scene(p, bounds);
        // A fitted read-only overview can start below the editor's 10% floor.
        self.zoom = (self.zoom * factor).clamp(self.zoom.min(0.1), 8.);
        let local = p - bounds.origin;
        self.offset = [
            f32::from(local.x) as f64 - scene[0] * self.zoom,
            f32::from(local.y) as f64 - scene[1] * self.zoom,
        ];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;
    #[test]
    fn zoom_keeps_pointer_over_same_scene_point() {
        let bounds = Bounds::new(point(px(100.), px(50.)), size(px(800.), px(600.)));
        let p = point(px(400.), px(300.));
        let mut view = Viewport::default();
        let before = view.to_scene(p, bounds);
        view.zoom_at(p, bounds, 2.);
        assert_eq!(before, view.to_scene(p, bounds));
        assert_eq!(view.to_screen(before, bounds), p);
    }
}
