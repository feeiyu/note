//! Software ink replay for the pixel under the cursor and small overview
//! sprites. Both use the canvas paths, before any selection UI or chrome.
use super::*;
use chrono::Datelike;
use drawing::{frames, geometry, relations};
use resvg::tiny_skia as sk;

struct Sample {
    pixel: sk::Pixmap,
    point: geometry::Point,
    scale: f64,
}

pub(super) fn rasterize(
    element: &Element,
    scale: f64,
    offset: [f64; 2],
    width: u32,
    height: u32,
) -> Option<RenderImage> {
    // `point` is the scene position of the first device pixel's center.
    let mut sample = Sample {
        pixel: sk::Pixmap::new(width, height)?,
        point: [
            element.geometry.x + (0.5 - offset[0]) / scale,
            element.geometry.y + (0.5 - offset[1]) / scale,
        ],
        scale,
    };
    render::shape_ink(element, None, |ink, color| sample.shape(ink, color, 1.));
    // GPUI consumes straight-alpha BGRA, not premultiplied RGBA.
    let image = image::RgbaImage::from_fn(width, height, |x, y| {
        let p = sample.pixel.pixels()[(y * width + x) as usize].demultiply();
        image::Rgba([p.blue(), p.green(), p.red(), p.alpha()])
    });
    Some(RenderImage::new(vec![image::Frame::new(image)]))
}

impl Sample {
    fn paint(color: Hsla, opacity: f32) -> sk::Paint<'static> {
        let c = Rgba::from(color);
        let mut paint = sk::Paint::default();
        let channel = |v: f32| (v * 255.).round() as u8;
        paint.set_color_rgba8(
            channel(c.r),
            channel(c.g),
            channel(c.b),
            channel(c.a * opacity),
        );
        paint
    }

    fn shape(&mut self, ink: render::Ink<'_>, color: Hsla, opacity: f32) {
        if color.a == 0. {
            return;
        }
        let mut builder = sk::PathBuilder::new();
        let mut add = |vertices: &[geometry::Point]| {
            for (i, &[x, y]) in vertices.iter().enumerate() {
                let x = ((x - self.point[0]) * self.scale + 0.5) as f32;
                let y = ((y - self.point[1]) * self.scale + 0.5) as f32;
                if i == 0 {
                    builder.move_to(x, y);
                } else {
                    builder.line_to(x, y);
                }
            }
            if vertices.len() > 2 && vertices.first() == vertices.last() {
                builder.close();
            }
        };
        let stroke = match ink {
            render::Ink::Fill(points) => {
                add(points);
                None
            }
            render::Ink::Stroke(paths, width) => {
                for path in paths {
                    add(path);
                }
                Some(sk::Stroke {
                    width: (width * self.scale) as f32,
                    line_cap: sk::LineCap::Round,
                    line_join: sk::LineJoin::Round,
                    ..Default::default()
                })
            }
        };
        let Some(path) = builder.finish() else { return };
        let paint = Self::paint(color, opacity);
        if let Some(stroke) = stroke {
            self.pixel
                .stroke_path(&path, &paint, &stroke, sk::Transform::identity(), None);
        } else {
            self.pixel.fill_path(
                &path,
                &paint,
                sk::FillRule::EvenOdd,
                sk::Transform::identity(),
                None,
            );
        }
    }

    fn text(
        &mut self,
        e: &Element,
        opacity: f32,
        paths: &mut rotated_text::Cache,
        window: &Window,
    ) {
        let paint = Self::paint(
            render::color(&e.style.stroke_color, e.style.opacity),
            opacity,
        );
        let origin =
            geometry::rotate_point([e.geometry.x, e.geometry.y], geometry::center(e), e.angle);
        let (sin, cos) = e.angle.sin_cos();
        let cos = (cos * self.scale) as f32;
        let sin = (sin * self.scale) as f32;
        let transform = sk::Transform::from_row(
            cos,
            sin,
            -sin,
            cos,
            ((origin[0] - self.point[0]) * self.scale + 0.5) as f32,
            ((origin[1] - self.point[1]) * self.scale + 0.5) as f32,
        );
        for path in paths.paths(e, window) {
            self.pixel
                .fill_path(path, &paint, sk::FillRule::EvenOdd, transform, None);
        }
    }
}

impl DrawingEditor {
    pub(crate) fn sample_color(&mut self, position: Point<Pixels>, window: &Window) -> u32 {
        let scale = window.scale_factor();
        let center = position.map(|p| px(((f32::from(p) * scale).floor() + 0.5) / scale));
        let point = self.viewport.to_scene(center, self.bounds);
        let mut sample = Sample {
            pixel: sk::Pixmap::new(1, 1).unwrap(),
            point,
            scale: self.viewport.zoom * f64::from(scale),
        };
        let scene = self.document.scene();
        let [r, g, b, a] =
            drawing::color::parse(&scene.settings.background_color).unwrap_or([255; 4]);
        sample.pixel.fill(sk::Color::from_rgba8(r, g, b, a));
        let frames = frames::index(scene);
        let labels = relations::label_index(scene);
        for e in &scene.elements {
            let rect = geometry::bounds(e);
            let margin = 32. + 1. / sample.scale;
            if point[0] < rect.x - margin
                || point[0] > rect.x + rect.width + margin
                || point[1] < rect.y - margin
                || point[1] > rect.y + rect.height + margin
            {
                continue;
            }
            let mut opacity = 1.;
            if let Some(frame) = e.frame_id().and_then(|id| frames.get(id)) {
                if !geometry::contains(&frame.geometry, point) {
                    continue;
                }
                opacity = (frame.style.opacity / 100.) as f32;
            }
            match e.kind {
                ElementKind::Image(_) => {
                    if geometry::contains(&rect, point)
                        && let Some([r, g, b, a]) = self.images.sample(
                            &e.id,
                            (point[0] - rect.x) / rect.width,
                            (point[1] - rect.y) / rect.height,
                        )
                    {
                        let mut paint = sk::Paint::default();
                        paint.set_color_rgba8(r, g, b, (f32::from(a) * opacity).round() as u8);
                        sample.pixel.fill_rect(
                            sk::Rect::from_xywh(0., 0., 1., 1.).unwrap(),
                            &paint,
                            sk::Transform::identity(),
                            None,
                        );
                    }
                }
                ElementKind::Text(_) => {
                    if geometry::contains(&rect, point) {
                        sample.text(e, opacity, &mut self.paint_cache.text, window);
                    }
                }
                ElementKind::Frame { .. } | ElementKind::MagicFrame { .. } => {
                    if geometry::contains(&rect, point) {
                        let width = 2. / self.viewport.zoom.max(1.);
                        let mut border = geometry::outline(e);
                        let center = geometry::center(e);
                        for p in &mut border {
                            for i in 0..2 {
                                p[i] += (center[i] - p[i]).signum() * width / 2.;
                            }
                        }
                        sample.shape(
                            render::Ink::Stroke(&[border], width),
                            render::color(&e.style.stroke_color, e.style.opacity),
                            opacity,
                        );
                    }
                }
                _ => {
                    render::shape_ink(e, labels.get(e.id.as_str()).copied(), |ink, color| {
                        sample.shape(ink, color, opacity)
                    });
                    if matches!(e.kind, ElementKind::StickyNote { .. })
                        && let Some(label) =
                            sticky_note::footer(e, chrono::Local::now().year(), window)
                    {
                        sample.text(&label, opacity, &mut self.paint_cache.text, window);
                    }
                }
            }
        }
        let color = sample.pixel.pixels()[0].demultiply();
        u32::from_be_bytes([0, color.red(), color.green(), color.blue()])
    }
}
