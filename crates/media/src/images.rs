use crate::RetiredImages;
use gpui::RenderImage;
use i18n::Message;
use image::ImageFormat;
use reqwest::blocking::Client;
use std::{
    collections::VecDeque,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use url::Url;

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
    pub is_svg: bool,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum ImageSource {
    Local(PathBuf),
    Remote(Url),
}

impl ImageSource {
    pub fn resolve(destination: &str, document: Option<&Path>) -> Result<Self, Message> {
        if let Some((scheme, _)) = destination.split_once("://")
            && (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        {
            let mut url = Url::parse(destination).map_err(|_| Message::new("media.invalid_url"))?;
            if !url.username().is_empty() || url.password().is_some() {
                return Err(Message::new("media.invalid_url"));
            }
            // Fragments are not part of an HTTP request; query strings are.
            url.set_fragment(None);
            Ok(Self::Remote(url))
        } else {
            resolve_image(destination, document).map(Self::Local)
        }
    }
}

struct Entry {
    source: ImageSource,
    token: Arc<()>,
    dispatched: bool,
    result: Option<Result<LoadedImage, Message>>,
}

/// Encoded responses outlive decoded previews. Scrolling can evict a GPU
/// image without discarding its download or retrying a broken link.
type Response = Result<Arc<[u8]>, Message>;

#[derive(Default)]
struct Downloads {
    recent: VecDeque<(Url, Response)>,
    bytes: usize,
}

impl Downloads {
    fn get(&mut self, url: &Url) -> Option<Response> {
        let index = self.recent.iter().position(|(key, _)| key == url)?;
        let entry = self.recent.remove(index)?;
        let result = entry.1.clone();
        self.recent.push_back(entry);
        Some(result)
    }

    fn insert(&mut self, url: Url, response: Response) {
        let len = |r: &Response| r.as_ref().map_or(0, |b| b.len());
        self.bytes += len(&response);
        self.recent.push_back((url, response));
        while self.bytes > 64 * 1024 * 1024 || self.recent.len() > 512 {
            self.bytes -= len(&self.recent.pop_front().unwrap().1);
        }
    }
}

/// A bounded, viewport-driven image cache. Dispatch limits belong to the host.
#[derive(Default)]
pub struct ImageCache {
    svg_font: Option<Arc<str>>,
    downloads: Arc<Mutex<Downloads>>,
    entries: Vec<Entry>,
    // Frame order: on-screen requests first, then nearest prefetch requests.
    requested: Vec<ImageSource>,
}

/// Opaque ticket tied to a particular cache entry, not just a reusable path.
#[derive(Clone)]
pub struct ImageJob {
    svg_font: Option<Arc<str>>,
    downloads: Arc<Mutex<Downloads>>,
    source: ImageSource,
    token: Arc<()>,
}

impl ImageJob {
    pub fn run(&self) -> Result<LoadedImage, Message> {
        match &self.source {
            ImageSource::Local(path) => load_image_with_font(path, self.svg_font.as_deref()),
            ImageSource::Remote(url) => {
                let cached = self.downloads.lock().unwrap().get(url);
                let bytes = match cached {
                    Some(result) => result?,
                    None => {
                        let result = download_image(url).map(Arc::<[u8]>::from);
                        self.downloads
                            .lock()
                            .unwrap()
                            .insert(url.clone(), result.clone());
                        result?
                    }
                };
                render_image(&bytes, self.svg_font.as_deref())
            }
        }
    }
}

impl ImageCache {
    /// An expanded SVG follows subsequent decodes of the same attachment.
    pub fn svg_source(&self, image: &LoadedImage) -> Option<ImageSource> {
        if !image.is_svg {
            return None;
        }
        self.entries.iter().find_map(|entry| {
            let loaded = entry.result.as_ref()?.as_ref().ok()?;
            Arc::ptr_eq(&image.image, &loaded.image).then(|| entry.source.clone())
        })
    }

    pub fn cached_image(&self, source: &ImageSource) -> Option<LoadedImage> {
        self.entries
            .iter()
            .find(|entry| &entry.source == source)?
            .result
            .as_ref()?
            .as_ref()
            .ok()
            .cloned()
    }

    pub fn set_svg_font(&mut self, family: &str, retired: &mut RetiredImages) {
        if self.svg_font.as_deref() != Some(family) {
            // Identify SVG by content, not by the path or URL. Keep ordinary
            // rasters, downloads and in-flight requests across font changes.
            for entry in &mut self.entries {
                if let Some(Ok(image)) =
                    entry.result.take_if(|r| r.as_ref().is_ok_and(|i| i.is_svg))
                {
                    retired.retire(image.image);
                }
            }
            self.svg_font = Some(family.into());
        }
    }

    pub fn begin_frame(&mut self) {
        self.requested.clear();
    }

    /// `Ok(None)` means loading. Errors are cached until eviction or clearing.
    pub fn request(
        &mut self,
        destination: &str,
        document: Option<&Path>,
        retired: &mut RetiredImages,
    ) -> Result<Option<LoadedImage>, Message> {
        let source = ImageSource::resolve(destination, document)?;
        if !self.entries.iter().any(|entry| entry.source == source) {
            if self.entries.len() >= 16 {
                if let Some(index) = self
                    .entries
                    .iter()
                    .position(|entry| !self.requested.contains(&entry.source))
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
                source: source.clone(),
                token: Arc::new(()),
                dispatched: false,
                result: None,
            });
        }
        if !self.requested.contains(&source) {
            self.requested.push(source.clone());
        }
        self.entries
            .iter()
            .find(|entry| entry.source == source)
            .and_then(|entry| entry.result.clone())
            .transpose()
    }

    pub fn next_job(&mut self) -> Option<ImageJob> {
        self.next_job_in(0..usize::MAX)
    }

    pub fn request_count(&self) -> usize {
        self.requested.len()
    }

    pub fn next_job_in(&mut self, requests: std::ops::Range<usize>) -> Option<ImageJob> {
        let index = self
            .requested
            .iter()
            .skip(requests.start)
            .take(requests.len())
            .find_map(|source| {
                self.entries
                    .iter()
                    .position(|e| !e.dispatched && e.result.is_none() && &e.source == source)
            })?;
        let entry = &mut self.entries[index];
        entry.dispatched = true;
        Some(ImageJob {
            svg_font: self.svg_font.clone(),
            downloads: self.downloads.clone(),
            source: entry.source.clone(),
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
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.dispatched && Arc::ptr_eq(&e.token, &job.token))
        {
            entry.dispatched = false;
            if job.svg_font != self.svg_font
                && let Ok(image) = &result
                && image.is_svg
            {
                retired.retire(image.image.clone());
                // Leave the entry ready for redispatch with the current font.
                return true;
            }
            entry.result = Some(result);
            return true;
        }
        if let Ok(image) = result {
            retired.retire(image.image);
        }
        false
    }

    pub fn clear(&mut self, retired: &mut RetiredImages) {
        self.downloads = Default::default();
        for entry in self.entries.drain(..) {
            if let Some(Ok(image)) = entry.result {
                retired.retire(image.image);
            }
        }
        self.requested.clear();
    }
}

/// Local-only resolution for disk-backed assets, including drawings and print.
pub fn resolve_image(destination: &str, document: Option<&Path>) -> Result<PathBuf, Message> {
    if destination.contains("://")
        || destination
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
    {
        return Err(Message::new("media.not_file_path"));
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
    load_image_with_font(path, None)
}

pub fn load_image_with_font(path: &Path, svg_font: Option<&str>) -> Result<LoadedImage, Message> {
    render_image(&read_image_file(path)?, svg_font)
}

fn render_image(bytes: &[u8], svg_font: Option<&str>) -> Result<LoadedImage, Message> {
    let is_svg = looks_like_svg(bytes);
    let (mut pixels, natural) = decode_pixels(bytes, is_svg, svg_font)?;
    // RenderImage expects unpremultiplied BGRA, not image's RGBA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(LoadedImage {
        image: Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
        natural,
        is_svg,
    })
}

pub fn download_image(url: &Url) -> Result<Vec<u8>, Message> {
    static CLIENT: LazyLock<Result<Client, Message>> = LazyLock::new(|| {
        Client::builder()
            .redirect(reqwest::redirect::Policy::limited(5))
            .referer(false)
            .user_agent(concat!("Note-media/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(download_error)
    });
    let response = CLIENT
        .as_ref()
        .map_err(Clone::clone)?
        .get(url.clone())
        .timeout(Duration::from_secs(15))
        .send()
        .and_then(|response| response.error_for_status())
        .map_err(download_error)?;
    read_image_bytes(response, "media.too_large", |error| {
        Message::new("media.download_failed").arg("error", error.to_string())
    })
}

fn download_error(error: reqwest::Error) -> Message {
    Message::new("media.download_failed").arg("error", error.without_url().to_string())
}

/// Bounded, straight RGBA pixels and natural dimensions. PDF and screen
/// rendering must apply the same file limits and SVG resource policy.
pub fn load_image_pixels(path: &Path) -> Result<(image::RgbaImage, (u32, u32)), Message> {
    load_image_pixels_with_font(path, None)
}

pub fn load_image_pixels_with_font(
    path: &Path,
    svg_font: Option<&str>,
) -> Result<(image::RgbaImage, (u32, u32)), Message> {
    let bytes = read_image_file(path)?;
    decode_pixels(&bytes, looks_like_svg(&bytes), svg_font)
}

/// Shared bounded file read for preview and import. Callers validate the content.
pub fn read_image_file(path: &Path) -> Result<Vec<u8>, Message> {
    let read_error = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::NotFound => {
            Message::new("media.not_found").arg("path", i18n::display_path(path))
        }
        std::io::ErrorKind::PermissionDenied => {
            Message::new("media.permission").arg("path", i18n::display_path(path))
        }
        _ => Message::new("media.read_failed")
            .arg("path", i18n::display_path(path))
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
    read_image_bytes(file, "media.file_limit", read_error)
}

// Bound the actual stream, including decompressed HTTP bodies and files that grew after stat.
fn read_image_bytes(
    reader: impl Read,
    limit_error: &'static str,
    read_error: impl FnOnce(std::io::Error) -> Message,
) -> Result<Vec<u8>, Message> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_IMAGE_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(read_error)?;
    if bytes.len() > MAX_IMAGE_FILE_BYTES {
        return Err(Message::new(limit_error));
    }
    Ok(bytes)
}

pub(super) fn looks_like_svg(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| {
        text.trim_start_matches('\u{feff}')
            .trim_start()
            .starts_with('<')
    })
}

fn decode_pixels(
    bytes: &[u8],
    is_svg: bool,
    svg_font: Option<&str>,
) -> Result<(image::RgbaImage, (u32, u32)), Message> {
    let (decoded, natural) = if is_svg {
        decode_svg_with_font(bytes, svg_font)?
    } else {
        let (decoded, _) = decode_image(bytes)?;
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
pub(super) fn decode_svg(bytes: &[u8]) -> Result<(image::DynamicImage, (u32, u32)), Message> {
    decode_svg_with_font(bytes, None)
}

fn decode_svg_with_font(
    bytes: &[u8],
    family: Option<&str>,
) -> Result<(image::DynamicImage, (u32, u32)), Message> {
    use resvg::{tiny_skia, usvg};
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(Message::new("media.svg_limit"));
    }
    let options = mermaid::svg_options(family);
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
    for pixel in pixels.as_chunks_mut::<4>().0 {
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
            is_svg: false,
            image: Arc::new(RenderImage::new(vec![image::Frame::new(
                image::RgbaImage::new(1, 1),
            )])),
            natural: (1, 1),
        }
    }

    #[test]
    fn changing_svg_font_redecodes_only_vector_images_including_late_results() {
        let mut cache = ImageCache::default();
        let mut retired = RetiredImages::default();
        let document = Some(Path::new("/notes/note.md"));
        cache.set_svg_font("First", &mut retired);
        for name in ["photo.png", "vector.img", "late.svg"] {
            cache.request(name, document, &mut retired).unwrap();
        }
        let photo = cache.next_job().unwrap();
        let vector = cache.next_job().unwrap();
        let late = cache.next_job().unwrap();
        let svg = || LoadedImage {
            is_svg: true,
            ..picture()
        };
        cache.finish(photo, Ok(picture()), &mut retired);
        cache.finish(vector, Ok(svg()), &mut retired);
        cache.set_svg_font("Second", &mut retired);
        cache.finish(late, Ok(svg()), &mut retired);
        assert!(
            cache
                .request("photo.png", document, &mut retired)
                .unwrap()
                .is_some()
        );
        for name in ["vector.img", "late.svg"] {
            assert!(
                cache
                    .request(name, document, &mut retired)
                    .unwrap()
                    .is_none()
            );
            assert_eq!(
                cache.next_job().unwrap().svg_font.as_deref(),
                Some("Second")
            );
        }
        assert!(cache.next_job().is_none());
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
        assert!(cache.next_job().is_some(), "distinct images can overlap");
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
    fn dispatch_follows_current_frame_order_not_cache_insertion_order() {
        let mut cache = ImageCache::default();
        let mut retired = RetiredImages::default();
        let doc = Some(Path::new("/notes/note.md"));
        cache.request("ahead.png", doc, &mut retired).unwrap();
        cache.begin_frame();
        cache.request("visible.png", doc, &mut retired).unwrap();
        cache.request("ahead.png", doc, &mut retired).unwrap();
        let job = cache.next_job().unwrap();
        cache.finish(job, Ok(picture()), &mut retired);
        assert!(
            cache
                .request("visible.png", doc, &mut retired)
                .unwrap()
                .is_some()
        );
        assert!(
            cache
                .request("ahead.png", doc, &mut retired)
                .unwrap()
                .is_none()
        );
        cache.begin_frame();
        assert!(cache.next_job().is_none());
    }

    #[test]
    fn clearing_and_eviction_reject_stale_path_results_during_parallel_loads() {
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
            let new = cache.next_job().unwrap();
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
