//! Embedded image insertion and bounded, off-thread raster preparation.
use super::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, Weak},
};

const CACHE_PIXELS: usize = 16_000_000;
const MAX_DISPLAY_SIDE: u32 = 2048;

#[derive(Clone, PartialEq)]
struct Key {
    max_side: u32,
    width: f64,
    height: f64,
    angle: f64,
    opacity: f64,
    scale: [f64; 2],
    crop: Option<drawing::ImageCrop>,
    roundness: Option<drawing::Roundness>,
}

#[derive(Clone, Default)]
pub(crate) struct Cache(Rc<RefCell<State>>);

#[derive(Default)]
struct State {
    scene: Weak<Scene>,
    sources: HashMap<String, Source>,
    entries: HashMap<String, Rendered>,
    last_used: HashMap<String, u64>,
    clock: u64,
    display_limit: u32,
    running: bool,
    app: Option<AsyncApp>,
}

type Decoded = Result<Arc<image::RgbaImage>, ()>;
type Rendered = (Key, Arc<serde_json::Value>, Option<Arc<RenderImage>>);

struct Source {
    // Identity changes only when the embedded resource changes, not when an
    // element moves or its display parameters change.
    resource: Arc<serde_json::Value>,
    decoded: Option<Decoded>,
    last_used: u64,
}

impl State {
    fn sync(&mut self, scene: &Arc<Scene>) -> Vec<Arc<RenderImage>> {
        if self.scene.ptr_eq(&Arc::downgrade(scene)) {
            return Vec::new();
        }
        self.scene = Arc::downgrade(scene);
        let images: HashMap<_, _> = scene
            .elements
            .iter()
            .filter_map(|e| match &e.kind {
                ElementKind::Image(image) => Some((e.id.as_str(), image.file_id.as_deref()?)),
                _ => None,
            })
            .collect();
        let referenced: HashSet<_> = images.values().copied().collect();
        self.sources
            .retain(|id, _| referenced.contains(id.as_str()) && scene.files.contains_key(id));
        for id in referenced {
            let Some(resource) = scene.files.get(id) else {
                continue;
            };
            if self
                .sources
                .get(id)
                .is_none_or(|source| source.resource.as_ref() != resource)
            {
                self.sources.insert(
                    id.to_owned(),
                    Source {
                        resource: Arc::new(resource.clone()),
                        decoded: None,
                        last_used: 0,
                    },
                );
            }
        }
        self.last_used
            .retain(|id, _| images.contains_key(id.as_str()));
        let mut retired = Vec::new();
        self.entries.retain(|id, (_, resource, image)| {
            let valid = images
                .get(id.as_str())
                .and_then(|id| self.sources.get(*id))
                .is_some_and(|source| Arc::ptr_eq(&source.resource, resource));
            if !valid && let Some(image) = image {
                retired.push(image.clone());
            }
            valid
        });
        retired
    }

    // Bound shared source pixels separately from per-element display rasters.
    fn trim(&mut self) -> Vec<Arc<RenderImage>> {
        let decoded = self
            .sources
            .iter()
            .filter_map(|(id, source)| {
                let image = source.decoded.as_ref()?.as_ref().ok()?;
                Some((source.last_used, id.clone(), image.as_raw().len() / 4))
            })
            .collect();
        for id in evictions(decoded) {
            self.sources.get_mut(&id).unwrap().decoded = None;
        }
        let rendered = self
            .entries
            .iter()
            .filter_map(|(id, (_, _, image))| {
                let pixels = image.as_ref()?.as_bytes(0)?.len() / 4;
                Some((
                    self.last_used.get(id).copied().unwrap_or_default(),
                    id.clone(),
                    pixels,
                ))
            })
            .collect();
        evictions(rendered)
            .into_iter()
            .filter_map(|id| self.entries.remove(&id)?.2)
            .collect()
    }

    fn finish(
        &mut self,
        id: String,
        file_id: &str,
        key: Key,
        resource: Arc<serde_json::Value>,
        decoded: Decoded,
        image: Option<Arc<RenderImage>>,
    ) -> Option<Arc<RenderImage>> {
        self.running = false;
        let source = self.sources.get_mut(file_id)?;
        if !Arc::ptr_eq(&source.resource, &resource) {
            return None;
        }
        source.decoded = Some(decoded);
        // A completed job may outlive the element that requested it.
        if !self.scene.upgrade().is_some_and(|scene| {
            scene.elements.iter().any(|e| e.id == id
            && matches!(&e.kind, ElementKind::Image(i) if i.file_id.as_deref() == Some(file_id)))
        }) {
            return None;
        }
        self.entries
            .insert(id, (key, resource, image))
            .and_then(|(_, _, old)| old)
    }
}

fn evictions(mut entries: Vec<(u64, String, usize)>) -> Vec<String> {
    let mut total: usize = entries.iter().map(|e| e.2).sum();
    let mut result = Vec::new();
    if total > CACHE_PIXELS {
        entries.sort_unstable_by_key(|e| e.0);
        for (_, id, pixels) in entries {
            result.push(id);
            total -= pixels;
            if total <= CACHE_PIXELS {
                break;
            }
        }
    }
    result
}

fn viewport(view: Viewport, bounds: Bounds<Pixels>) -> Geometry {
    let top = view.to_scene(bounds.origin, bounds);
    let bottom = view.to_scene(bounds.bottom_right(), bounds);
    Geometry {
        x: top[0],
        y: top[1],
        width: bottom[0] - top[0],
        height: bottom[1] - top[1],
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(app) = &self.app {
            let entries = std::mem::take(&mut self.entries);
            app.spawn(async move |cx| {
                cx.update(|cx| {
                    for (_, _, image) in entries.into_values() {
                        if let Some(image) = image {
                            cx.drop_image(image, None);
                        }
                    }
                    cx.refresh_windows();
                });
            })
            .detach();
        }
    }
}

impl Cache {
    /// The cached raster already includes crop, rotation, flips and opacity.
    /// Match GPUI's texture sampling instead of decoding the source again.
    pub(crate) fn sample(&self, id: &str, u: f64, v: f64) -> Option<[u8; 4]> {
        let state = self.0.borrow();
        let (_, _, image) = state.entries.get(id)?;
        let Some(image) = image else {
            return Some([255, 221, 221, 255]);
        };
        let size = image.size(0);
        let (w, h) = (usize::from(size.width), usize::from(size.height));
        let data = image.as_bytes(0)?;
        let x = (u * w as f64 - 0.5).clamp(0., (w - 1) as f64);
        let y = (v * h as f64 - 0.5).clamp(0., (h - 1) as f64);
        let mut pixel = [0.; 4];
        for (row, dy) in [(y.floor(), 1. - y.fract()), (y.ceil(), y.fract())] {
            for (col, dx) in [(x.floor(), 1. - x.fract()), (x.ceil(), x.fract())] {
                let offset = 4 * (row as usize * w + col as usize);
                for c in 0..4 {
                    pixel[c] += f64::from(data[offset + c]) * dx * dy;
                }
            }
        }
        pixel.swap(0, 2);
        Some(pixel.map(|v| v.round() as u8))
    }

    pub fn begin_frame(
        &self,
        scene: &Arc<Scene>,
        view: Viewport,
        bounds: Bounds<Pixels>,
        cx: &mut App,
    ) {
        let mut state = self.0.borrow_mut();
        state.app = Some(cx.to_async());
        let retired = state.sync(scene);
        // Don't evict and recreate visible textures in a loop. Share the
        // display budget between images currently on screen.
        let visible = viewport(view, bounds);
        let count = if !state.sources.is_empty() {
            scene
                .elements
                .iter()
                .filter(|e| {
                    matches!(e.kind, ElementKind::Image(_))
                        && drawing::geometry::overlaps(&visible, &drawing::geometry::bounds(e), 0.)
                })
                .count()
        } else {
            0
        };
        state.display_limit = MAX_DISPLAY_SIDE
            .min(((CACHE_PIXELS / count.max(1)) as f64).sqrt() as u32)
            .max(1);
        if !retired.is_empty() {
            cx.refresh_windows();
        }
        for image in retired {
            cx.drop_image(image, None);
        }
    }

    pub fn paint(
        &self,
        element: &Element,
        view: Viewport,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let ElementKind::Image(image) = &element.kind else {
            return;
        };
        let rect = drawing::geometry::bounds(element);
        if !drawing::geometry::overlaps(&rect, &viewport(view, bounds), 0.) {
            return;
        }
        let destination = Bounds::new(
            view.to_screen([rect.x, rect.y], bounds),
            size(
                px((rect.width * view.zoom) as f32),
                px((rect.height * view.zoom) as f32),
            ),
        );
        let placeholder = |window: &mut Window| {
            window.paint_quad(
                fill(destination, rgba(0xffddddff))
                    .border_widths(px(1.))
                    .border_color(rgb(0xcc3333)),
            );
        };
        let Some(file_id) = &image.file_id else {
            return placeholder(window);
        };
        let mut state = self.0.borrow_mut();
        let screen_side =
            rect.width.max(rect.height) * view.zoom * f64::from(window.scale_factor());
        let key = Key {
            max_side: (screen_side.ceil().clamp(1., MAX_DISPLAY_SIDE as f64) as u32)
                .next_power_of_two()
                .min(state.display_limit),
            width: element.geometry.width,
            height: element.geometry.height,
            angle: element.angle,
            opacity: element.style.opacity,
            scale: image.scale,
            crop: image.crop.clone(),
            roundness: element.style.roundness,
        };
        state.clock += 1;
        let now = state.clock;
        state.last_used.insert(element.id.clone(), now);
        let Some(source) = state.sources.get_mut(file_id) else {
            return placeholder(window);
        };
        source.last_used = now;
        let source = &state.sources[file_id];
        if let Some((cached, _, image)) =
            state.entries.get(&element.id).filter(|(k, resource, _)| {
                // A Markdown document can show the same scene at two zoom
                // levels. Keep drawing the existing texture during upgrades.
                let mut requested = key.clone();
                requested.max_side = k.max_side;
                *k == requested && Arc::ptr_eq(resource, &source.resource)
            })
        {
            if let Some(image) = image {
                window
                    .paint_image(
                        destination,
                        destination,
                        Corners::default(),
                        image.clone(),
                        0,
                        false,
                    )
                    .ok();
            } else {
                // Corrupt payloads must not become invisible selectable objects.
                placeholder(window);
            }
            if cached.max_side >= key.max_side && cached.max_side <= state.display_limit {
                return;
            }
        }
        if !state.running {
            let resource = source.resource.clone();
            let decoded = source.decoded.clone();
            state.running = true;
            let cache = Rc::downgrade(&self.0);
            let task_key = key.clone();
            let task_resource = resource.clone();
            let file_id = file_id.clone();
            let id = element.id.clone();
            let task =
                cx.background_spawn(async move { prepare(&task_key, &task_resource, decoded) });
            cx.spawn(async move |cx| {
                let (decoded, image) = task.await;
                let Some(cache) = cache.upgrade() else { return };
                cx.update(|cx| {
                    let mut state = cache.borrow_mut();
                    if let Some(old) = state.finish(id, &file_id, key, resource, decoded, image) {
                        cx.drop_image(old, None);
                    }
                    for old in state.trim() {
                        cx.drop_image(old, None);
                    }
                    cx.refresh_windows();
                });
            })
            .detach();
        }
    }
}

fn prepare(
    key: &Key,
    resource: &serde_json::Value,
    decoded: Option<Decoded>,
) -> (Decoded, Option<Arc<RenderImage>>) {
    let svg = resource["mimeType"] == "image/svg+xml";
    let decoded = decoded
        .filter(|result| {
            !svg || !result
                .as_ref()
                .is_ok_and(|image| image.width().max(image.height()) < key.max_side)
        })
        .unwrap_or_else(|| {
            if svg {
                return svg_raster(resource, key.max_side).map(Arc::new).ok_or(());
            }
            drawing::images::ImageData::from_resource(resource)
                .and_then(|image| image.decode())
                .map(|image| Arc::new(image.into_rgba8()))
                .map_err(|_| ())
        });
    let image = decoded
        .as_ref()
        .ok()
        .and_then(|source| raster(key, source))
        .map(Arc::new);
    (decoded, image)
}

fn raster(key: &Key, source: &image::RgbaImage) -> Option<RenderImage> {
    let (sin, cos) = key.angle.sin_cos();
    let width = key.width * cos.abs() + key.height * sin.abs();
    let height = key.width * sin.abs() + key.height * cos.abs();
    // Only pixels inside the crop contribute to its natural resolution.
    let fraction = key.crop.as_ref().map_or(1., |crop| {
        (crop.width / crop.natural_width) * (crop.height / crop.natural_height)
    });
    let pixels = f64::from(source.width()) * f64::from(source.height()) * fraction;
    let scale =
        (f64::from(key.max_side) / width.max(height)).min((pixels / (width * height)).sqrt());
    let w = (width * scale).ceil().clamp(1., f64::from(key.max_side)) as u32;
    let h = (height * scale).ceil().clamp(1., f64::from(key.max_side)) as u32;
    let mut output = image::RgbaImage::new(w, h);
    for (x, y, pixel) in output.enumerate_pixels_mut() {
        let dx = (f64::from(x) + 0.5) / f64::from(w) * width - width / 2.;
        let dy = (f64::from(y) + 0.5) / f64::from(h) * height - height / 2.;
        let local = [cos * dx + sin * dy, -sin * dx + cos * dy];
        let u = local[0] / key.width + 0.5;
        let v = local[1] / key.height + 0.5;
        if (0. ..1.).contains(&u) && (0. ..1.).contains(&v) {
            let radius = key
                .roundness
                .map_or(0., |r| r.radius(key.width.min(key.height)))
                .min(key.width.min(key.height) / 2.);
            let q = [
                local[0].abs() - key.width / 2. + radius,
                local[1].abs() - key.height / 2. + radius,
            ];
            let coverage = if radius == 0. {
                1.
            } else {
                let distance = q[0].max(0.).hypot(q[1].max(0.)) + q[0].max(q[1]).min(0.) - radius;
                (0.5 - distance * scale).clamp(0., 1.)
            };
            let u = if key.scale[0] < 0. { 1. - u } else { u };
            let v = if key.scale[1] < 0. { 1. - v } else { v };
            let (u, v) = key.crop.as_ref().map_or((u, v), |crop| {
                (
                    (crop.x + u * crop.width) / crop.natural_width,
                    (crop.y + v * crop.height) / crop.natural_height,
                )
            });
            let mut p = image::imageops::sample_bilinear(
                source,
                u.clamp(0., 1.) as f32,
                v.clamp(0., 1.) as f32,
            )?;
            p.0.swap(0, 2); // GPUI expects straight-alpha BGRA.
            p.0[3] = (f64::from(p.0[3]) * key.opacity / 100. * coverage).round() as u8;
            *pixel = p;
        }
    }
    Some(RenderImage::new(vec![image::Frame::new(output)]))
}

/// Static SVG only. Parse plain XML (no compressed input or DTD), reject
/// external and nested images, and bound the output before allocating.
fn svg_raster(resource: &serde_json::Value, side: u32) -> Option<image::RgbaImage> {
    let bytes = drawing::images::svg_bytes(resource).ok()?;
    let doc = usvg::roxmltree::Document::parse_with_options(
        std::str::from_utf8(&bytes).ok()?,
        usvg::roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 50_000,
            ..Default::default()
        },
    )
    .ok()?;
    let options = usvg::Options {
        fontdb: rotated_text::fonts().clone(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_xmltree(&doc, &options).ok()?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = side as f32 / width.max(height);
    if !scale.is_finite() {
        return None;
    }
    let dimension = |n: f32| (n * scale).ceil().clamp(1., side as f32) as u32;
    let (w, h) = (dimension(width), dimension(height));
    let mut raster = resvg::tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut raster.as_mut(),
    );
    let mut bytes = raster.take();
    for p in bytes.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        for channel in &mut p[..3] {
            *channel = (u32::from(*channel) * 255 + a / 2)
                .checked_div(a)
                .unwrap_or(0)
                .min(255) as u8;
        }
    }
    image::RgbaImage::from_raw(w, h, bytes)
}

impl DrawingEditor {
    pub(crate) fn single_image(&self) -> Option<&Element> {
        if self.selected.len() != 1 {
            return None;
        }
        self.scene()
            .elements
            .iter()
            .find(|e| self.selected.contains(&e.id) && matches!(e.kind, ElementKind::Image(_)))
    }

    pub(crate) fn toggle_crop(&mut self, cx: &mut Context<Self>) {
        self.cancel_gesture();
        if self.crop_edit.take().is_none()
            && let Some(element) = self.single_image()
        {
            let ElementKind::Image(image) = &element.kind else {
                return;
            };
            let natural = image
                .crop
                .as_ref()
                .map(|crop| [crop.natural_width, crop.natural_height])
                .or_else(|| {
                    let resource = self.document.scene().files.get(image.file_id.as_ref()?)?;
                    let (w, h) = drawing::images::ImageData::from_resource(resource)
                        .ok()?
                        .dimensions();
                    Some([w as f64, h as f64])
                });
            if let Some(natural) = natural {
                self.crop_edit = Some((element.id.clone(), natural));
            }
            self.path_edit = None;
            self.tool = Tool::Select;
        }
        cx.notify();
    }

    pub(crate) fn insert_image_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_text(window, cx);
        self.cancel_gesture();
        if !self.editable() || self.text.is_some() {
            return;
        }
        window.focus(&self.focus, cx);
        let snapshot = self.document.snapshot();
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(i18n::t!("drawing.image").into()),
        });
        cx.spawn(async move |editor, cx| {
            let result = match dialog.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    let path = paths[0].clone();
                    cx.background_spawn(async move {
                        use std::io::Read;
                        if !std::fs::metadata(&path)
                            .map_err(|e| e.to_string())?
                            .is_file()
                        {
                            return Err("Expected a regular image file".to_owned());
                        }
                        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
                        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
                            return Err("Expected a regular image file".to_owned());
                        }
                        let mut bytes = Vec::new();
                        file.take(drawing::images::MAX_IMAGE_BYTES as u64 + 1)
                            .read_to_end(&mut bytes)
                            .map_err(|e| e.to_string())?;
                        Ok(bytes)
                    })
                    .await
                }
                Ok(Ok(None)) => return,
                error => Err(format!("{error:?}")),
            };
            editor
                .update(cx, |editor, cx| {
                    if !editor.editable()
                        || !Arc::ptr_eq(&snapshot.scene, &editor.document.snapshot().scene)
                    {
                        return;
                    }
                    match result {
                        Ok(bytes) => editor.paste_image(&bytes, cx),
                        Err(error) => {
                            editor.error = Some(error);
                            cx.notify();
                        }
                    }
                })
                .ok();
        })
        .detach();
    }

    pub(crate) fn paste_image(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        let result = (|| {
            let image = drawing::images::ImageData::parse(bytes)?;
            let (width, height) = image.dimensions();
            let id = new_id();
            let resource = image.resource(&id)?;
            let mut scene = self.document.scene().clone();
            scene.files.insert(id.clone(), resource);
            let center = self.viewport.to_scene(self.bounds.center(), self.bounds);
            let scale = (640. / f64::from(width.max(height))).min(1.);
            let (width, height) = (f64::from(width) * scale, f64::from(height) * scale);
            let element = Element::new(
                new_id(),
                Geometry {
                    x: center[0] - width / 2.,
                    y: center[1] - height / 2.,
                    width,
                    height,
                },
                ElementKind::Image(drawing::Image {
                    file_id: Some(id),
                    status: drawing::ImageStatus::Saved,
                    scale: [1., 1.],
                    crop: None,
                }),
            );
            let selected = HashSet::from([element.id.clone()]);
            scene.elements.push(element);
            Ok::<_, drawing::Error>((scene, selected))
        })();
        match result {
            Ok((scene, selected)) => {
                if self.commit(scene, cx) {
                    self.set_selection(selected);
                    self.tool = Tool::Select;
                }
            }
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Key, State, prepare};
    use gpui::{DevicePixels, size};
    use std::sync::Arc;

    fn raster(key: &Key, resource: &serde_json::Value) -> Option<Arc<gpui::RenderImage>> {
        prepare(key, resource, None).1
    }

    #[test]
    fn inline_svg_is_static_bounded_and_rerasterized_at_higher_zoom() {
        let source = serde_json::json!({
            "mimeType":"image/svg+xml",
            "dataURL":concat!("data:image/svg+xml;charset=utf-8,",
            "<svg xmlns='http://www.w3.org/2000/svg' width='100' height='5'>",
            "<rect width='50' height='5' fill='%23ff8000' fill-opacity='0.5'/>",
            "<image href='file:///not-a-drawing' x='50' width='50' height='5'/>",
            "<image href='https://example.invalid/x.png' x='50' width='50' height='5'/>",
            "<script>throw new Error()</script></svg>")
        });
        let mut key = Key {
            max_side: 128,
            width: 100.,
            height: 5.,
            angle: 0.,
            opacity: 100.,
            scale: [1., 1.],
            crop: None,
            roundness: None,
        };
        let (decoded, small) = prepare(&key, &source, None);
        assert_eq!(small.unwrap().size(0).width.0, 128);
        let decoded = decoded.unwrap();
        assert_eq!(decoded.get_pixel(10, 2).0, [255, 128, 0, 128]);
        assert_eq!(decoded.get_pixel(100, 2).0, [0; 4]);
        key.max_side = 2048;
        let (_, large) = prepare(&key, &source, Some(Ok(decoded)));
        assert_eq!(large.unwrap().size(0).width.0, 2048);
        for url in [
            "file:///tmp/image.svg",
            "https://example.invalid/x.svg",
            "data:image/svg+xml,<!DOCTYPE svg [<!ENTITY a 'test'>]><svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>",
        ] {
            assert!(
                raster(
                    &key,
                    &serde_json::json!({"mimeType":"image/svg+xml","dataURL":url})
                )
                .is_none()
            );
        }
    }

    #[test]
    fn cache_budget_retires_least_recent_pixels_first() {
        assert_eq!(
            super::evictions(vec![
                (7, "latest".into(), 8_000_000),
                (3, "old".into(), 6_000_000),
                (1, "oldest".into(), 4_000_000),
                (6, "recent".into(), 8_000_000)
            ]),
            ["oldest", "old"]
        );
    }

    #[test]
    fn cache_reuses_sources_and_rejects_late_replaced_or_deleted_resources() {
        let mut scene = drawing::Scene::default();
        scene
            .files
            .insert("asset".into(), serde_json::json!({"dataURL": "first"}));
        scene.elements.push(drawing::Element::new(
            "picture",
            drawing::Geometry {
                x: 0.,
                y: 0.,
                width: 8.,
                height: 4.,
            },
            drawing::ElementKind::Image(drawing::Image {
                file_id: Some("asset".into()),
                status: drawing::ImageStatus::Saved,
                scale: [1., 1.],
                crop: None,
            }),
        ));
        let original = Arc::new(scene);
        let key = Key {
            max_side: 1024,
            width: 8.,
            height: 4.,
            angle: 0.,
            opacity: 100.,
            scale: [1., 1.],
            crop: None,
            roundness: None,
        };
        let mut state = State::default();
        state.sync(&original);
        let token = state.sources["asset"].resource.clone();
        let decoded = Arc::new(image::RgbaImage::new(8, 4));
        state.finish(
            "picture".into(),
            "asset",
            key.clone(),
            token.clone(),
            Ok(decoded.clone()),
            None,
        );
        let mut moved = original.as_ref().clone();
        moved.elements[0].geometry.x = 100.;
        let moved = Arc::new(moved);
        state.sync(&moved);
        state.sync(&moved);
        assert!(Arc::ptr_eq(&token, &state.sources["asset"].resource));
        assert!(Arc::ptr_eq(
            &decoded,
            state.sources["asset"]
                .decoded
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
        ));

        let mut replaced = moved.as_ref().clone();
        replaced.files["asset"]["dataURL"] = "replacement".into();
        let replaced = Arc::new(replaced);
        state.sync(&replaced);
        assert!(state.entries.is_empty());
        state.running = true;
        state.finish(
            "picture".into(),
            "asset",
            key.clone(),
            token.clone(),
            Ok(decoded.clone()),
            None,
        );
        assert!(!state.running);
        assert!(state.sources["asset"].decoded.is_none());
        assert!(state.entries.is_empty());

        // Undo restores the bytes, but must not revive an obsolete job's identity.
        state.sync(&original);
        assert!(!Arc::ptr_eq(&token, &state.sources["asset"].resource));
        let current = state.sources["asset"].resource.clone();
        let mut deleted = original.as_ref().clone();
        deleted.elements.clear();
        let deleted = Arc::new(deleted);
        state.sync(&deleted);
        state.finish("picture".into(), "asset", key, current, Ok(decoded), None);
        assert!(state.entries.is_empty());
        let empty = Arc::new(drawing::Scene::default());
        state.sync(&empty);
        assert!(state.sources.is_empty());
    }

    #[test]
    fn display_changes_reuse_decoded_pixels_without_reading_resource() {
        let source = Arc::new(image::RgbaImage::from_pixel(
            8,
            4,
            image::Rgba([255, 0, 0, 255]),
        ));
        let mut key = Key {
            max_side: 1024,
            width: 8.,
            height: 4.,
            angle: 0.,
            opacity: 100.,
            scale: [1., 1.],
            crop: None,
            roundness: None,
        };
        for opacity in [100., 50.] {
            key.opacity = opacity;
            let (decoded, rendered) =
                prepare(&key, &serde_json::Value::Null, Some(Ok(source.clone())));
            assert!(Arc::ptr_eq(&source, &decoded.unwrap()));
            assert!(rendered.is_some());
        }
        let (decoded, rendered) = prepare(&key, &serde_json::Value::Null, Some(Err(())));
        assert!(decoded.is_err());
        assert!(rendered.is_none());
    }

    #[test]
    fn raster_preserves_color_alpha_rotation_and_bounds() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 4, image::Rgba([240, 80, 30, 128]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let resource = drawing::images::ImageData::parse(bytes.get_ref().as_slice())
            .unwrap()
            .resource("test")
            .unwrap();
        let mut key = Key {
            max_side: 1024,
            width: 8.,
            height: 4.,
            angle: 0.,
            opacity: 50.,
            scale: [1., 1.],
            crop: None,
            roundness: None,
        };
        let image = raster(&key, &resource).unwrap();
        assert_eq!(image.size(0), size(DevicePixels(8), DevicePixels(4)));
        let (pixels, _) = image.as_bytes(0).unwrap().as_chunks::<4>();
        assert!(pixels.iter().all(|p| *p == [30, 80, 240, 64]));
        key.angle = std::f64::consts::FRAC_PI_2;
        let rotated = raster(&key, &resource).unwrap();
        assert!(rotated.size(0).height.0 > rotated.size(0).width.0);
        key.width = 75_000.;
        key.height = 75_000.;
        let large = raster(&key, &resource).unwrap();
        assert!(large.size(0).width.0 <= 1024 && large.size(0).height.0 <= 1024);
        let mut invalid = resource;
        invalid["dataURL"] = "data:image/png;base64,AA==".into();
        assert!(raster(&key, &invalid).is_none());
    }

    #[test]
    fn raster_applies_crop_flip_and_roundness_to_pixels() {
        let mut source = image::RgbaImage::from_pixel(100, 80, image::Rgba([255, 0, 0, 255]));
        for (x, _, pixel) in source.enumerate_pixels_mut() {
            if x >= 50 {
                *pixel = image::Rgba([0, 0, 255, 255]);
            }
        }
        let mut bytes = std::io::Cursor::new(Vec::new());
        source
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let resource = drawing::images::ImageData::parse(bytes.get_ref().as_slice())
            .unwrap()
            .resource("test")
            .unwrap();
        let mut key = Key {
            max_side: 1024,
            width: 100.,
            height: 80.,
            angle: 0.,
            opacity: 100.,
            scale: [1., 1.],
            crop: None,
            roundness: None,
        };
        let original = raster(&key, &resource).unwrap();
        assert_eq!(&original.as_bytes(0).unwrap()[..4], &[0, 0, 255, 255]);
        key.scale = [-1., 1.];
        let flipped = raster(&key, &resource).unwrap();
        assert_eq!(&flipped.as_bytes(0).unwrap()[..4], &[255, 0, 0, 255]);
        key.crop = Some(drawing::ImageCrop {
            x: 50.,
            y: 0.,
            width: 50.,
            height: 80.,
            natural_width: 100.,
            natural_height: 80.,
        });
        key.width = 50.;
        let cropped = raster(&key, &resource).unwrap();
        let (pixels, _) = cropped.as_bytes(0).unwrap().as_chunks::<4>();
        assert!(pixels.iter().all(|p| *p == [255, 0, 0, 255]));
        key.roundness = Some(drawing::Roundness {
            kind: 3,
            value: None,
        });
        let rounded = raster(&key, &resource).unwrap();
        let pixels = rounded.as_bytes(0).unwrap();
        assert_eq!(pixels[3], 0);
        let center = (rounded.size(0).height.0 / 2 * rounded.size(0).width.0
            + rounded.size(0).width.0 / 2) as usize
            * 4;
        assert_eq!(pixels[center + 3], 255);
    }
}
