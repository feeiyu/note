use crate::RetiredImages;
use gpui::RenderImage;
use i18n::Message;
use image::ImageFormat;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const MAX_IMAGE_FILE_BYTES: usize = 16 * 1024 * 1024;

/// Files eligible for a local image tab. The loader still validates their bytes.
pub fn is_image_path(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("svg")
            || extension.eq_ignore_ascii_case("img")
            || ImageFormat::from_extension(extension).is_some_and(supports_raster)
    })
}

fn supports_raster(format: ImageFormat) -> bool {
    matches!(
        format,
        ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::Gif
            | ImageFormat::WebP
            | ImageFormat::Bmp
            | ImageFormat::Ico
    )
}

#[derive(Clone)]
pub struct LoadedImage {
    pub image: Arc<RenderImage>,
    pub natural: (u32, u32),
}

struct Entry {
    path: PathBuf,
    token: Arc<()>,
    result: Option<Result<LoadedImage, Message>>,
}

/// A bounded, viewport-driven local image cache. At most one job is active.
#[derive(Default)]
pub struct ImageCache {
    entries: Vec<Entry>,
    visible: HashSet<PathBuf>,
    running: Option<Arc<()>>,
}

/// Opaque ticket tied to a particular cache entry, not just a reusable path.
#[derive(Clone)]
pub struct ImageJob {
    path: PathBuf,
    token: Arc<()>,
}

impl ImageJob {
    pub fn run(&self) -> Result<LoadedImage, Message> {
        load_image(&self.path)
    }
}

impl ImageCache {
    pub fn begin_frame(&mut self) {
        self.visible.clear();
    }

    /// `Ok(None)` means loading. Errors are cached until eviction or clearing.
    pub fn request(
        &mut self,
        destination: &str,
        document: Option<&Path>,
        retired: &mut RetiredImages,
    ) -> Result<Option<LoadedImage>, Message> {
        let path = resolve_image(destination, document)?;
        self.visible.insert(path.clone());
        if !self.entries.iter().any(|entry| entry.path == path) {
            if self.entries.len() >= 16 {
                if let Some(index) = self
                    .entries
                    .iter()
                    .position(|entry| !self.visible.contains(&entry.path))
                {
                    let old = self.entries.remove(index);
                    if let Some(Ok(image)) = old.result {
                        retired.retire(image.image);
                    }
                } else {
                    return Err(Message::new("media.too_many"));
                }
            }
            self.entries.push(Entry {
                path: path.clone(),
                token: Arc::new(()),
                result: None,
            });
        }
        self.entries
            .iter()
            .find(|entry| entry.path == path)
            .and_then(|entry| entry.result.clone())
            .transpose()
    }

    pub fn next_job(&mut self) -> Option<ImageJob> {
        if self.running.is_some() {
            return None;
        }
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.result.is_none() && self.visible.contains(&entry.path))?;
        self.running = Some(entry.token.clone());
        Some(ImageJob {
            path: entry.path.clone(),
            token: entry.token.clone(),
        })
    }

    /// Returns whether the current cache changed. Late completions cannot fill
    /// a new entry admitted at the same path or reset a newer in-flight job.
    pub fn finish(
        &mut self,
        job: ImageJob,
        result: Result<LoadedImage, Message>,
        retired: &mut RetiredImages,
    ) -> bool {
        let active = self
            .running
            .as_ref()
            .is_some_and(|token| Arc::ptr_eq(token, &job.token));
        if active {
            self.running = None;
            if let Some(entry) = self
                .entries
                .iter_mut()
                .find(|entry| Arc::ptr_eq(&entry.token, &job.token))
            {
                entry.result = Some(result);
                return true;
            }
        }
        if let Ok(image) = result {
            retired.retire(image.image);
        }
        false
    }

    pub fn clear(&mut self, retired: &mut RetiredImages) {
        for entry in self.entries.drain(..) {
            if let Some(Ok(image)) = entry.result {
                retired.retire(image.image);
            }
        }
        self.visible.clear();
        // A dispatched job still occupies the slot until its completion.
        // Clearing must not create a second concurrent decoder.
    }
}

pub fn resolve_image(destination: &str, document: Option<&Path>) -> Result<PathBuf, Message> {
    // No network requests, data URLs or file URL interpretation in this phase.
    if destination.contains("://") || destination.starts_with("data:") {
        return Err(Message::new("media.remote"));
    }
    let path = Path::new(destination);
    if path.is_absolute() {
        return Ok(path.to_owned());
    }
    let parent = document
        .and_then(Path::parent)
        .ok_or_else(|| Message::new("media.save_first"))?;
    Ok(parent.join(path))
}

/// Load and downsample off the UI thread, preserving the natural dimensions.
pub fn load_image(path: &Path) -> Result<LoadedImage, Message> {
    let (mut pixels, natural) = load_image_pixels(path)?;
    // RenderImage expects unpremultiplied BGRA, not image's RGBA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(LoadedImage {
        image: Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
        natural,
    })
}

/// Bounded, straight RGBA pixels and natural dimensions. PDF and screen
/// rendering must apply the same file limits and SVG resource policy.
pub fn load_image_pixels(path: &Path) -> Result<(image::RgbaImage, (u32, u32)), Message> {
    use std::io::Read;
    let read_error = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::NotFound => {
            Message::new("media.not_found").arg("path", path.display().to_string())
        }
        std::io::ErrorKind::PermissionDenied => {
            Message::new("media.permission").arg("path", path.display().to_string())
        }
        _ => Message::new("media.read_failed")
            .arg("path", path.display().to_string())
            .arg("error", error.to_string()),
    };
    if !std::fs::metadata(path).map_err(&read_error)?.is_file() {
        return Err(Message::new("media.regular_file"));
    }
    let file = std::fs::File::open(path).map_err(&read_error)?;
    let metadata = file.metadata().map_err(&read_error)?;
    if !metadata.is_file() || metadata.len() > MAX_IMAGE_FILE_BYTES as u64 {
        return Err(Message::new("media.file_limit"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(&read_error)?;
    let (decoded, natural) = if std::str::from_utf8(&bytes).is_ok_and(|text| {
        text.trim_start_matches('\u{feff}')
            .trim_start()
            .starts_with('<')
    }) {
        decode_svg(&bytes)?
    } else {
        let (decoded, _) = decode_image(&bytes)?;
        let natural = (decoded.width(), decoded.height());
        (decoded, natural)
    };
    let pixels = if natural.0 > 1600 || natural.1 > 1600 {
        decoded.thumbnail(1600, 1600)
    } else {
        decoded
    }
    .into_rgba8();
    Ok((pixels, natural))
}

/// SVG previews are rasterized off-thread. Never resolve external files, URLs,
/// data images or scripts, even when the SVG lives beside the document.
fn decode_svg(bytes: &[u8]) -> Result<(image::DynamicImage, (u32, u32)), Message> {
    use resvg::{tiny_skia, usvg};
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(Message::new("media.svg_limit"));
    }
    let options = usvg::Options {
        fontdb: mermaid::svg_font_database(),
        font_family: "IBM Plex Sans".into(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree =
        usvg::Tree::from_data(bytes, &options).map_err(|_| Message::new("media.decode_failed"))?;
    let width = tree.size().width();
    let height = tree.size().height();
    if width > 8192. || height > 8192. {
        return Err(Message::new("media.invalid_size"));
    }
    let scale = (1600. / width).min(1600. / height).min(1.);
    let (w, h) = (
        (width * scale).ceil() as u32,
        (height * scale).ceil() as u32,
    );
    let mut pixmap =
        tiny_skia::Pixmap::new(w, h).ok_or_else(|| Message::new("media.allocation"))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut pixels = pixmap.take();
    // tiny-skia uses premultiplied RGBA; the shared upload path expects straight RGBA.
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = (u32::from(*channel) * 255 + alpha / 2)
                .checked_div(alpha)
                .unwrap_or(0)
                .min(255) as u8;
        }
    }
    let pixels =
        image::RgbaImage::from_raw(w, h, pixels).ok_or_else(|| Message::new("media.allocation"))?;
    Ok((
        image::DynamicImage::ImageRgba8(pixels),
        (width.ceil() as u32, height.ceil() as u32),
    ))
}

/// Preview and imports share raster resource limits. Never trust MIME.
pub fn decode_image(bytes: &[u8]) -> Result<(image::DynamicImage, ImageFormat), Message> {
    use std::io::Cursor;
    if bytes.len() > MAX_IMAGE_FILE_BYTES {
        return Err(Message::new("media.too_large"));
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| Message::new("media.unknown_format"))?;
    let format = reader
        .format()
        .ok_or_else(|| Message::new("media.unknown_format"))?;
    if !supports_raster(format) {
        return Err(Message::new("media.decode_failed"));
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|_| Message::new("media.decode_failed"))?;
    if decoded.width() == 0 || decoded.height() == 0 {
        return Err(Message::new("media.invalid_size"));
    }
    Ok((decoded, format))
}

#[cfg(test)]
mod tests {
    use super::{ImageCache, LoadedImage, RetiredImages};
    use gpui::RenderImage;
    use std::{path::Path, sync::Arc};

    #[test]
    fn local_previews_accept_bmp_ico_and_sniff_img_contents() {
        let dir = tempfile::tempdir().unwrap();
        let pixels = image::RgbaImage::from_pixel(32, 16, image::Rgba([255, 20, 0, 255]));
        for (name, encoding) in [
            ("picture.BMP", image::ImageFormat::Bmp),
            ("picture.ico", image::ImageFormat::Ico),
            ("picture.IMG", image::ImageFormat::Png),
            ("picture.png", image::ImageFormat::Png),
        ] {
            let path = dir.path().join(name);
            pixels.save_with_format(&path, encoding).unwrap();
            assert!(super::is_image_path(&path));
            assert_eq!(super::load_image(&path).unwrap().natural, (32, 16));
        }
    }

    #[test]
    fn svg_preview_decodes_content_and_preserves_natural_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vector.svg");
        std::fs::write(&path, r#"<svg xmlns="http://www.w3.org/2000/svg" width="3200" height="1200"><rect width="3200" height="1200" fill="red" fill-opacity=".5"/></svg>"#).unwrap();
        let loaded = super::load_image(&path).unwrap();
        assert_eq!(loaded.natural, (3200, 1200));
        let (image, _) = super::decode_svg(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!((image.width(), image.height()), (1600, 600));
        let pixel = image.to_rgba8().get_pixel(0, 0).0;
        assert_eq!(&pixel[..3], &[255, 0, 0]);
        assert!((127..=128).contains(&pixel[3]));
        let (sample, natural) = super::decode_svg(include_bytes!(
            "../../../tests/fixtures/markdown-basics.svg"
        ))
        .unwrap();
        assert_eq!(natural, (160, 60));
        assert!(
            sample.to_rgba8().pixels().any(|pixel| {
                pixel.0[0] > 240 && pixel.0[1] > 240 && pixel.0[2] > 240 && pixel.0[3] == 255
            }),
            "the SVG's white text must not disappear when Times New Roman is unavailable"
        );
    }

    #[test]
    fn svg_rejects_invalid_or_oversized_input_and_does_not_load_external_images() {
        assert!(super::decode_svg(b"<svg").is_err());
        assert!(super::decode_svg(&vec![b' '; 2 * 1024 * 1024 + 1]).is_err());
        assert!(
            super::decode_svg(
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="1"/>"#
            )
            .is_err()
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("private.png");
        image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]))
            .save(&path)
            .unwrap();
        for href in [
            path.display().to_string(),
            format!("file://{}", path.display()),
            "https://example.com/private.png".into(),
            "data:image/png;base64,iVBORw0KGgo=".into(),
        ] {
            let source = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="{href}" width="10" height="10"/></svg>"#
            );
            let (image, _) = super::decode_svg(source.as_bytes()).unwrap();
            assert!(
                image.to_rgba8().pixels().all(|pixel| pixel.0[3] == 0),
                "{href}"
            );
        }
    }

    fn picture() -> LoadedImage {
        LoadedImage {
            image: Arc::new(RenderImage::new(vec![image::Frame::new(
                image::RgbaImage::new(1, 1),
            )])),
            natural: (1, 1),
        }
    }

    #[test]
    fn visible_entries_are_bounded_and_completed_images_are_reused() {
        let mut cache = ImageCache::default();
        let mut retired = RetiredImages::default();
        let document = Some(Path::new("/notes/note.md"));
        for n in 0..16 {
            assert!(
                cache
                    .request(&format!("{n}.png"), document, &mut retired)
                    .unwrap()
                    .is_none()
            );
        }
        assert!(
            cache
                .request("overflow.png", document, &mut retired)
                .is_err()
        );
        assert_eq!(cache.entries.len(), 16);
        let job = cache.next_job().unwrap();
        assert!(cache.next_job().is_none());
        let image = picture();
        let id = image.image.id;
        assert!(cache.finish(job, Ok(image), &mut retired));
        assert_eq!(
            cache
                .request("0.png", document, &mut retired)
                .unwrap()
                .unwrap()
                .image
                .id,
            id
        );
        cache.begin_frame();
        assert!(cache.next_job().is_none());
        cache.request("0.png", document, &mut retired).unwrap();
        assert!(
            cache.next_job().is_none(),
            "completed entry requires no job"
        );
        cache.request("next.png", document, &mut retired).unwrap();
        assert_eq!(cache.entries.len(), 16);
    }

    #[test]
    fn clearing_and_eviction_reject_stale_path_results_without_parallel_loads() {
        for clear in [false, true] {
            let mut cache = ImageCache::default();
            let mut retired = RetiredImages::default();
            let document = Some(Path::new("/notes/note.md"));
            cache.request("old.png", document, &mut retired).unwrap();
            let old = cache.next_job().unwrap();
            if clear {
                cache.clear(&mut retired);
            } else {
                cache.begin_frame();
                for n in 0..16 {
                    cache
                        .request(&format!("{n}.png"), document, &mut retired)
                        .unwrap();
                }
                cache.begin_frame();
            }
            cache.request("old.png", document, &mut retired).unwrap();
            assert!(cache.next_job().is_none());
            let stale_image = picture();
            let weak = Arc::downgrade(&stale_image.image);
            assert!(!cache.finish(old.clone(), Ok(stale_image), &mut retired));
            assert!(
                weak.upgrade().is_some(),
                "orphan result goes through image retirement"
            );
            assert!(
                cache
                    .request("old.png", document, &mut retired)
                    .unwrap()
                    .is_none()
            );
            let new = cache.next_job().unwrap();
            assert!(!cache.finish(old, Err("stale".into()), &mut retired));
            assert!(cache.next_job().is_none());
            assert!(cache.finish(new, Err("current".into()), &mut retired));
            assert_eq!(
                cache
                    .request("old.png", document, &mut retired)
                    .err()
                    .map(|error| error.to_string())
                    .as_deref(),
                Some("current")
            );
        }
    }

    #[test]
    fn clear_retires_ready_images_instead_of_dropping_them() {
        let mut cache = ImageCache::default();
        let mut retired = RetiredImages::default();
        cache
            .request("a.png", Some(Path::new("/n.md")), &mut retired)
            .unwrap();
        let job = cache.next_job().unwrap();
        let image = picture();
        let weak = Arc::downgrade(&image.image);
        cache.finish(job, Ok(image), &mut retired);
        cache.clear(&mut retired);
        assert!(weak.upgrade().is_some());
        assert!(cache.entries.is_empty());
    }
}
