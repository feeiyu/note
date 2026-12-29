//! Reuse small, screen-resolution shapes instead of rebuilding and binning
//! two vector paths per element on every pan. Never change document geometry.
use super::{Viewport, sample};
use drawing::{Element, ElementKind};
use gpui::{Bounds, Corners, Pixels, RenderImage, Window, point, px, size};
use std::{
    collections::{HashMap, hash_map::Entry},
    mem::Discriminant,
    sync::Arc,
};

// At most 2 MiB of CPU pixels per cache. A scene with many unique styles
// falls back to vectors instead of evicting a texture on every draw.
const MAX_SIDE: u32 = 32;
const MAX_ENTRIES: usize = 512;
const PHASES: f32 = 8.;

#[derive(Eq, PartialEq, Hash)]
struct Key {
    kind: Discriminant<ElementKind>,
    width: u64,
    height: u64,
    scale: u64,
    phase: [u8; 2],
    roundness: Option<(u8, Option<u64>)>,
    stroke_width: u64,
    stroke: [u8; 4],
    fill: [u8; 4],
    opacity: u64,
}

#[derive(Default)]
pub(crate) struct Cache {
    entries: HashMap<Key, (Arc<RenderImage>, bool)>,
}

impl Cache {
    pub fn begin_frame(&mut self) {
        self.entries.retain(|_, (_, used)| std::mem::take(used));
    }

    pub fn paint(
        &mut self,
        element: &Element,
        view: Viewport,
        bounds: Bounds<Pixels>,
        window: &mut Window,
    ) -> bool {
        let Some((area, image)) = self.sprite(element, view, bounds, window.scale_factor()) else {
            return false;
        };
        window
            .paint_image(area, area, Corners::default(), image, 0, false)
            .is_ok()
    }

    fn sprite(
        &mut self,
        element: &Element,
        view: Viewport,
        bounds: Bounds<Pixels>,
        dpi: f32,
    ) -> Option<(Bounds<Pixels>, Arc<RenderImage>)> {
        let style = &element.style;
        if view.zoom >= 1.
            || !matches!(
                element.kind,
                ElementKind::Rectangle | ElementKind::Ellipse | ElementKind::Diamond
            )
            || element.angle != 0.
            || style.roughness != 0.
            || style.fill_style != drawing::FillStyle::Solid
            || style.stroke_style != drawing::StrokeStyle::Solid
        {
            return None;
        }

        let g = &element.geometry;
        let scale = view.zoom * f64::from(dpi);
        let padding = (style.stroke_width * scale * 0.5).ceil();
        // An extra pixel holds the fractional position. GPUI snaps image
        // bounds to device pixels, so preserve that phase in the raster.
        let side = |v: f64| (v * scale + padding * 2. + 1.).ceil() as u32;
        let (w, h) = (side(g.width), side(g.height));
        if w.max(h) > MAX_SIDE {
            return None;
        }
        let position = view.to_screen([g.x, g.y], bounds);
        let device =
            [position.x, position.y].map(|p| (f32::from(p) * dpi * PHASES).round() / PHASES);
        let phase = device.map(|p| ((p - p.floor()) * PHASES) as u8);
        let key = Key {
            kind: std::mem::discriminant(&element.kind),
            width: g.width.to_bits(),
            height: g.height.to_bits(),
            scale: scale.to_bits(),
            phase,
            roundness: style.roundness.map(|r| (r.kind, r.value.map(f64::to_bits))),
            stroke_width: style.stroke_width.to_bits(),
            stroke: drawing::color::parse(&style.stroke_color)?,
            fill: drawing::color::parse(&style.background_color)?,
            opacity: style.opacity.to_bits(),
        };
        let full = self.entries.len() >= MAX_ENTRIES;
        let image = match self.entries.entry(key) {
            Entry::Occupied(entry) => {
                let (image, used) = entry.into_mut();
                *used = true;
                image.clone()
            }
            Entry::Vacant(entry) => {
                if full {
                    return None;
                }
                let offset = phase.map(|p| padding + f64::from(p) / f64::from(PHASES));
                let image = Arc::new(sample::rasterize(element, scale, offset, w, h)?);
                entry.insert((image.clone(), true));
                image
            }
        };
        let [x, y] = device.map(|p| px((p.floor() - padding as f32) / dpi));
        let area = Bounds::new(point(x, y), size(px(w as f32 / dpi), px(h as f32 / dpi)));
        Some((area, image))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use drawing::Geometry;

    fn rectangle() -> Element {
        let mut e = Element::new(
            "box",
            Geometry {
                x: -20.,
                y: 0.,
                width: 40.,
                height: 24.,
            },
            ElementKind::Rectangle,
        );
        e.style.background_color = "#ff000080".into();
        e
    }

    #[test]
    fn sprites_share_whole_pixel_translations_not_ink_or_subpixel_changes() {
        let mut cache = Cache::default();
        let mut e = rectangle();
        let view = Viewport {
            zoom: 0.25,
            offset: [0., 0.],
        };
        let mut sprite = |e: &Element, dpi| cache.sprite(e, view, Bounds::default(), dpi).unwrap();
        let (bounds, first) = sprite(&e, 1.);
        assert_eq!(bounds.origin.x, px(-6.));
        let pixels = first.as_bytes(0).unwrap();
        let center = (4 * first.size(0).width.0 as usize + 6) * 4;
        assert_eq!(&pixels[center..center + 4], &[0, 0, 255, 128]);
        assert_eq!(pixels[pixels.len() - 1], 0);

        e.id = "another".into();
        e.geometry.x += 40.;
        let (moved, next) = sprite(&e, 1.);
        assert_eq!(moved.origin.x, px(4.));
        assert!(Arc::ptr_eq(&first, &next));
        assert!(!Arc::ptr_eq(&first, &sprite(&e, 2.).1));
        e.geometry.x += 1.;
        assert!(!Arc::ptr_eq(&first, &sprite(&e, 1.).1));
        e.geometry.x -= 1.;
        e.style.background_color = "#00ff00".into();
        e.style.opacity = 50.;
        assert_eq!(
            &sprite(&e, 1.).1.as_bytes(0).unwrap()[center..center + 4],
            &[0, 255, 0, 128]
        );
        e.kind = ElementKind::Diamond;
        let diamond = sprite(&e, 1.).1;
        assert_eq!(
            diamond.as_bytes(0).unwrap()[4 * (diamond.size(0).width.0 as usize + 1) + 3],
            0
        );
    }

    #[test]
    fn overview_is_bounded_and_falls_back_to_vectors() {
        let mut cache = Cache::default();
        let mut e = rectangle();
        let mut view = Viewport {
            zoom: 0.25,
            ..Default::default()
        };
        let bounds = Bounds::default();
        assert!(cache.sprite(&e, view, bounds, 4.).is_none());
        e.style.roughness = 1.;
        assert!(cache.sprite(&e, view, bounds, 1.).is_none());
        e.style.roughness = 0.;
        e.angle = 0.1;
        assert!(cache.sprite(&e, view, bounds, 1.).is_none());
        e.angle = 0.;
        for i in 0..MAX_ENTRIES {
            e.style.stroke_color = format!("#{i:06x}");
            assert!(cache.sprite(&e, view, bounds, 1.).is_some());
        }
        view.zoom = 0.2;
        assert!(cache.sprite(&e, view, bounds, 1.).is_none());
        cache.begin_frame();
        cache.begin_frame();
        assert!(cache.entries.is_empty());
        assert!(cache.sprite(&e, view, bounds, 1.).is_some());
    }
}
