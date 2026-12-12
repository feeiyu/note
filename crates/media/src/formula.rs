//! Viewport-driven, bounded LaTeX rendering: RaTeX → standalone SVG → GPUI image.
use crate::RetiredImages;
use gpui::{DevicePixels, RenderImage, SvgRenderer, SvgSize, size};
use ratex_layout::{LayoutOptions, layout, to_display_list};
use ratex_svg::{SvgColorSyntax, SvgOptions, render_to_svg_with_color_syntax};
use ratex_types::{color::Color, math_style::MathStyle};
use std::{collections::VecDeque, sync::Arc};

const MAX_ENTRIES: usize = 64;
const MAX_SOURCE_BYTES: usize = 4 * 1024;
const MAX_ITEMS: usize = 4096;
const MAX_SVG_BYTES: usize = 2 * 1024 * 1024;
const MAX_RASTER_SIDE: f64 = 1600.;
const MAX_RASTER_AREA: f64 = 256. * 1024.;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    source: Arc<str>,
    font_size: u8,
    color: u32,
    style: MathStyle,
}

#[derive(Clone)]
pub struct FormulaImage {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
}

pub enum FormulaView {
    Ready(FormulaImage),
    Pending,
    Failed,
    Unavailable,
}

/// Ready (or failed) results can outlive a scroll or an edit. The key is the
/// entire render input, never a source position that can now mean something else.
#[derive(Default)]
pub struct FormulaCache {
    visible: Vec<Key>,
    entries: VecDeque<(Key, Option<FormulaImage>)>,
    running: Vec<FormulaJob>,
}

#[derive(Clone)]
pub struct FormulaJob {
    key: Key,
    token: Arc<()>,
}

impl FormulaCache {
    pub fn begin_frame(&mut self) {
        self.visible.clear();
    }

    pub fn request(&mut self, source: &str, font_size: u8, color: u32) -> FormulaView {
        self.request_style(source, font_size, color, MathStyle::Display)
    }

    pub fn request_inline(&mut self, source: &str, font_size: u8, color: u32) -> FormulaView {
        self.request_style(source, font_size, color, MathStyle::Text)
    }

    fn request_style(
        &mut self,
        source: &str,
        font_size: u8,
        color: u32,
        style: MathStyle,
    ) -> FormulaView {
        if source.len() > MAX_SOURCE_BYTES {
            return FormulaView::Unavailable;
        }
        let matches = |key: &Key| {
            key.font_size == font_size
                && key.color == color
                && key.style == style
                && key.source.as_ref() == source
        };
        if !self.visible.iter().any(matches) {
            if self.visible.len() == MAX_ENTRIES {
                // A viewport larger than the cache must not evict its own
                // renders and keep scheduling the same work every frame.
                return FormulaView::Unavailable;
            }
            self.visible.push(Key {
                source: source.into(),
                font_size,
                color,
                style,
            });
        }
        let Some(index) = self.entries.iter().position(|(key, _)| matches(key)) else {
            return FormulaView::Pending;
        };
        let entry = self.entries.remove(index).unwrap();
        let view = entry.1.as_ref().map_or(FormulaView::Failed, |image| {
            FormulaView::Ready(image.clone())
        });
        self.entries.push_back(entry);
        view
    }

    pub fn next_job(&mut self) -> Option<FormulaJob> {
        self.next_job_in(0..usize::MAX)
    }

    pub fn request_count(&self) -> usize {
        self.visible.len()
    }

    pub fn next_job_in(&mut self, requests: std::ops::Range<usize>) -> Option<FormulaJob> {
        let key = self
            .visible
            .iter()
            .skip(requests.start)
            .take(requests.len())
            .find(|key| {
                !self.running.iter().any(|job| &job.key == *key)
                    && !self.entries.iter().any(|(cached, _)| cached == *key)
            })?
            .clone();
        let job = FormulaJob {
            key,
            token: Arc::new(()),
        };
        self.running.push(job.clone());
        Some(job)
    }

    pub fn finish(
        &mut self,
        job: FormulaJob,
        result: Option<FormulaImage>,
        retired: &mut RetiredImages,
    ) -> bool {
        let Some(index) = self
            .running
            .iter()
            .position(|j| Arc::ptr_eq(&j.token, &job.token))
        else {
            if let Some(image) = result {
                retired.retire(image.image);
            }
            return false;
        };
        self.running.swap_remove(index);
        if !self.visible.contains(&job.key) {
            // Never evict a current request in favor of an offscreen result.
            if let Some(image) = result {
                retired.retire(image.image);
            }
            return false;
        }
        if self.entries.len() == MAX_ENTRIES {
            // An uncached visible key implies at least one offscreen entry.
            let index = self
                .entries
                .iter()
                .position(|(key, _)| !self.visible.contains(key))
                .expect("visible requests are bounded by cache capacity");
            if let Some((_, Some(evicted))) = self.entries.remove(index) {
                retired.retire(evicted.image);
            }
        }
        self.entries.push_back((job.key, result));
        true
    }

    pub fn clear(&mut self, retired: &mut RetiredImages) {
        for (_, entry) in self.entries.drain(..) {
            if let Some(image) = entry {
                retired.retire(image.image);
            }
        }
        self.visible.clear();
        self.running.clear();
    }
}

impl FormulaJob {
    /// Run off the UI thread. Parse errors and upstream panics leave the
    /// original Markdown source visible instead of producing a preview.
    pub fn run(&self, renderer: &SvgRenderer) -> Option<FormulaImage> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| render(&self.key, renderer)))
            .ok()
            .flatten()
    }
}

/// Standalone vector output before screen rasterization. Invalid/oversized
/// formulae (including parser panics) can be displayed as their source.
pub fn formula_svg(source: &str, font_size: u8, color: u32) -> Option<(String, f64, f64)> {
    if source.len() > MAX_SOURCE_BYTES {
        return None;
    }
    std::panic::catch_unwind(|| formula_vector(source, font_size, color, MathStyle::Display))
        .ok()
        .flatten()
        .map(|v| (v.svg, v.width, v.height))
}

struct FormulaVector {
    svg: String,
    width: f64,
    height: f64,
    baseline: f64,
}

fn formula_vector(
    source: &str,
    font_size: u8,
    color: u32,
    style: MathStyle,
) -> Option<FormulaVector> {
    let ast = ratex_parser::parse(source).ok()?;
    let component = |shift| ((color >> shift) & 0xffu32) as f32 / 255.;
    let options = LayoutOptions::default()
        .with_style(style)
        .with_color(Color::new(component(16), component(8), component(0), 1.));
    let list = to_display_list(&layout(&ast, &options));
    if list.items.is_empty() || list.items.len() > MAX_ITEMS {
        return None;
    }
    let font_size = f64::from(font_size);
    let padding = 3.;
    let width = list.width * font_size + 2. * padding;
    let height = (list.height + list.depth) * font_size + 2. * padding;
    if !width.is_finite() || !height.is_finite() || width < 1. || height < 1. {
        return None;
    }
    let svg = render_to_svg_with_color_syntax(
        &list,
        &SvgOptions {
            font_size,
            padding,
            stroke_width: 1.,
            embed_glyphs: true,
            ..Default::default()
        },
        SvgColorSyntax::Rgb,
    );
    if svg.len() > MAX_SVG_BYTES {
        return None;
    }
    Some(FormulaVector {
        svg,
        width,
        height,
        baseline: list.height * font_size + padding,
    })
}

fn render(key: &Key, renderer: &SvgRenderer) -> Option<FormulaImage> {
    let FormulaVector {
        svg,
        width,
        height,
        baseline,
    } = formula_vector(&key.source, key.font_size, key.color, key.style)?;
    let scale = 2.0_f64
        .min(MAX_RASTER_SIDE / width.max(height))
        .min((MAX_RASTER_AREA / (width * height)).sqrt());
    let pixels = |side: f64| DevicePixels((side * scale).floor().max(1.) as i32);
    let svg = renderer.parse_svg(svg.as_bytes()).ok()?;
    let image = renderer
        .render_parsed(
            &svg,
            SvgSize::ExactSize(size(pixels(width), pixels(height))),
        )
        .ok()?;
    let (pixels, _) = image.as_bytes(0)?.as_chunks::<4>();
    if !pixels.iter().any(|pixel| pixel[3] != 0) {
        return None;
    }
    Some(FormulaImage {
        image,
        width: width as f32,
        height: height as f32,
        baseline: baseline as f32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_raster_is_visible_transparent_theme_colored_and_bounded() {
        let renderer = SvgRenderer::new(Arc::new(()));
        let mut key = Key {
            source: r"\frac{\sqrt{x^2 + 1}}{2} + \begin{bmatrix}1&2\\3&4\end{bmatrix}".into(),
            font_size: 18,
            color: 0x4bd872,
            style: MathStyle::Display,
        };
        let result = render(&key, &renderer).unwrap();
        let (pixels, _) = result.image.as_bytes(0).unwrap().as_chunks::<4>();
        assert!(pixels.iter().any(|p| p[3] == 0));
        assert!(pixels.contains(&[0x72, 0xd8, 0x4b, 255]));
        key.source = r"\rule{100em}{100em}".into();
        let image = render(&key, &renderer).unwrap().image;
        let size = image.size(0);
        assert!(f64::from(i32::from(size.width).max(i32::from(size.height))) <= MAX_RASTER_SIDE);
        assert!(image.as_bytes(0).unwrap().len() / 4 <= MAX_RASTER_AREA as usize);
    }

    #[test]
    fn formula_cache_reuses_identical_results_and_caches_failures() {
        let renderer = SvgRenderer::new(Arc::new(()));
        let mut cache = FormulaCache::default();
        let mut retired = RetiredImages::default();
        let valid = r"\frac{1}{2}";
        assert!(matches!(cache.request(valid, 18, 0), FormulaView::Pending));
        assert!(matches!(cache.request(valid, 18, 0), FormulaView::Pending));
        let job = cache.next_job().unwrap();
        assert!(cache.next_job().is_none());
        let image = job.run(&renderer).unwrap();
        assert!(cache.finish(job, Some(image.clone()), &mut retired));
        cache.begin_frame();
        assert!(
            matches!(cache.request(valid, 18, 0), FormulaView::Ready(ready) if ready.image == image.image)
        );
        assert!(matches!(
            cache.request(valid, 18, 0xffffff),
            FormulaView::Pending
        ));
        assert!(matches!(cache.request(valid, 20, 0), FormulaView::Pending));
        assert!(matches!(
            cache.request(&"x".repeat(MAX_SOURCE_BYTES + 1), 18, 0),
            FormulaView::Unavailable
        ));

        // An offscreen result may finish after a new frame. It cannot replace
        // the new request or block its render job.
        let old = cache.next_job().unwrap();
        cache.begin_frame();
        assert!(matches!(
            cache.request(r"\frac", 18, 0),
            FormulaView::Pending
        ));
        assert!(!cache.finish(old.clone(), old.run(&renderer), &mut retired));
        let job = cache.next_job().unwrap();
        assert!(job.run(&renderer).is_none());
        assert!(cache.finish(job, None, &mut retired));
        assert!(matches!(
            cache.request(r"\frac", 18, 0),
            FormulaView::Failed
        ));
        assert!(cache.next_job().is_none());
    }

    #[test]
    fn parallel_completions_are_keyed_and_a_clear_rejects_old_tickets() {
        let mut cache = FormulaCache::default();
        let mut retired = RetiredImages::default();
        for tex in ["x", "y", "z", "w"] {
            cache.request(tex, 16, 0);
        }
        let mut jobs = (0..4)
            .map(|_| cache.next_job().unwrap())
            .collect::<Vec<_>>();
        assert!(cache.next_job().is_none());
        let first = jobs.remove(0);
        for job in jobs.into_iter().rev() {
            let tex = job.key.source.clone();
            assert!(cache.finish(job, None, &mut retired));
            assert!(matches!(cache.request(&tex, 16, 0), FormulaView::Failed));
        }
        cache.clear(&mut retired);
        cache.request("x", 16, 0);
        let replacement = cache.next_job().unwrap();
        assert!(!cache.finish(first, None, &mut retired));
        assert!(matches!(cache.request("x", 16, 0), FormulaView::Pending));
        assert!(cache.next_job().is_none());
        assert!(cache.finish(replacement, None, &mut retired));
    }

    #[test]
    fn formula_cache_keeps_the_current_working_set_with_more_than_capacity_visible() {
        let mut cache = FormulaCache::default();
        let mut retired = RetiredImages::default();
        for i in 0..MAX_ENTRIES {
            assert!(matches!(
                cache.request(&i.to_string(), 14, 0),
                FormulaView::Pending
            ));
        }
        assert!(matches!(
            cache.request("extra", 14, 0),
            FormulaView::Unavailable
        ));
        for i in 0..MAX_ENTRIES {
            let job = cache.next_job().unwrap();
            assert_eq!(job.key.source.as_ref(), i.to_string());
            cache.finish(job, None, &mut retired);
        }
        assert!(cache.next_job().is_none());
        cache.begin_frame();
        cache.request("0", 14, 0);
        cache.request("new", 14, 0);
        let job = cache.next_job().unwrap();
        assert_eq!(job.key.source.as_ref(), "new");
        cache.finish(job, None, &mut retired);
        assert_eq!(cache.entries.len(), MAX_ENTRIES);
        assert!(cache.next_job().is_none());
    }
}
