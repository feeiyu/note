use crate::RetiredImages;
use ::mermaid::{Diagram, OperationControl, Palette};
use gpui::RenderImage;
use std::{collections::VecDeque, ops::Range, sync::Arc};

#[derive(Clone, PartialEq, Eq)]
struct Key {
    source: Arc<str>,
    palette: Palette,
}

#[derive(Clone)]
pub struct DiagramImage {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    pub vector: Arc<::mermaid::Vector>,
}

impl DiagramImage {
    pub fn from_raster(raster: ::mermaid::Raster) -> Self {
        let buffer =
            image::RgbaImage::from_raw(raster.width, raster.height, raster.pixels).unwrap();
        Self {
            image: Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
            width: raster.logical_width,
            height: raster.logical_height,
            vector: raster.vector,
        }
    }
}

struct Entry {
    key: Key,
    control: OperationControl,
    dispatched: bool,
    result: Option<Result<DiagramImage, i18n::Message>>,
    fallback: Option<DiagramImage>,
}

struct Location {
    lines: Range<usize>,
    key: Key,
}

/// Content/theme-keyed cache with bounded last-good previews.
#[derive(Default)]
pub struct MermaidCache {
    font_family: Option<Arc<str>>,
    entries: VecDeque<Entry>,
    requested: Vec<Key>,
    locations: VecDeque<Location>,
}

#[derive(Clone)]
pub struct DiagramJob {
    key: Key,
    font_family: Option<Arc<str>>,
    control: OperationControl,
}

impl DiagramJob {
    /// Run off the UI thread; renderer panics become displayable errors.
    pub fn run(&self) -> Result<DiagramImage, i18n::Message> {
        // Only the cancellation handle is shared. A failed renderer is never reused.
        let control = std::panic::AssertUnwindSafe(&self.control);
        let key = &self.key;
        let family = self.font_family.as_deref();
        std::panic::catch_unwind(move || {
            ::mermaid::render_with_control(&key.source, key.palette, family, (*control).clone())
        })
        .unwrap_or_else(|_| Err(i18n::Message::new("media.renderer_failed")))
        .map(DiagramImage::from_raster)
    }
}

#[derive(Clone)]
pub enum DiagramView {
    Image(DiagramImage),
    Updating(DiagramImage),
    Message(String),
}

fn diagram_palette(theme: &theme::Theme) -> Palette {
    Palette {
        dark: theme.is_dark,
        background: theme.code_block,
        surface: theme.panel,
        container: theme.button,
        warning: theme.warning,
        danger: theme.danger,
        text: theme.text,
        border: theme.border,
        accents: theme.diagram_accents,
    }
}

/// Use the light document palette on paper regardless of the window theme.
pub fn print_diagram_svg(source: &str, family: &str) -> Option<String> {
    std::panic::catch_unwind(|| {
        ::mermaid::render_svg_with_font(source, diagram_palette(&theme::LIGHT), Some(family))
    })
    .ok()?
    .ok()
}

fn pending_view(fallback: Option<DiagramImage>) -> DiagramView {
    fallback
        .map(DiagramView::Updating)
        .unwrap_or_else(|| DiagramView::Message(i18n::t!("media.rendering").into()))
}

impl MermaidCache {
    pub fn set_font_family(&mut self, family: &str, retired: &mut RetiredImages) {
        if self.font_family.as_deref() != Some(family) {
            self.clear(retired);
            self.font_family = Some(family.into());
        }
    }

    pub fn begin_frame(&mut self) {
        self.requested.clear();
    }

    pub fn request(
        &mut self,
        diagram: &Diagram,
        theme: &theme::Theme,
        retired: &mut RetiredImages,
    ) -> DiagramView {
        let key = Key {
            source: diagram.source.clone(),
            palette: diagram_palette(theme),
        };
        if !self.requested.contains(&key) {
            self.requested.push(key.clone());
        }
        let fallback = self
            .locations
            .iter()
            .find(|location| location.lines == diagram.lines)
            .and_then(|location| self.entries.iter().find(|entry| entry.key == location.key))
            .filter(|entry| entry.key.palette == key.palette)
            .and_then(|entry| match &entry.result {
                Some(Ok(image)) => Some(image.clone()),
                None => entry.fallback.clone(),
                _ => None,
            });
        self.locations
            .retain(|location| location.lines.start != diagram.lines.start);
        if self.locations.len() >= 8 {
            self.locations.pop_front();
        }
        self.locations.push_back(Location {
            lines: diagram.lines.clone(),
            key: key.clone(),
        });
        if let Some(index) = self.entries.iter().position(|e| e.key == key) {
            let mut entry = self.entries.remove(index).unwrap();
            if entry.result.is_none() && entry.fallback.is_none() {
                // A prefetched key may now be the visible revision of an
                // edited diagram. Its previous picture belongs to this location.
                entry.fallback = fallback;
            }
            let view = match &entry.result {
                Some(Ok(image)) => DiagramView::Image(image.clone()),
                Some(Err(error)) => {
                    DiagramView::Message(i18n::t!("media.diagram_failed", error = error))
                }
                None => pending_view(entry.fallback.clone()),
            };
            self.entries.push_back(entry);
            return view;
        }
        if self.entries.len() >= 8 {
            let index = self
                .entries
                .iter()
                .position(|e| !self.requested.contains(&e.key))
                .unwrap_or(0);
            retire_entry(self.entries.remove(index).unwrap(), retired);
        }
        self.enqueue(key, fallback.clone());
        pending_view(fallback)
    }

    // Warm the content cache only. Off-screen diagrams must not displace a
    // frame request or change the last-good image for an edited location.
    pub fn prefetch(
        &mut self,
        diagram: &Diagram,
        theme: &theme::Theme,
        retired: &mut RetiredImages,
    ) {
        let key = Key {
            source: diagram.source.clone(),
            palette: diagram_palette(theme),
        };
        if self.requested.contains(&key) {
            return;
        }
        if !self.entries.iter().any(|e| e.key == key) {
            if self.entries.len() >= 8 {
                let Some(i) = self
                    .entries
                    .iter()
                    .position(|e| !self.requested.contains(&e.key))
                else {
                    return;
                };
                retire_entry(self.entries.remove(i).unwrap(), retired);
            }
            self.enqueue(key.clone(), None);
        }
        self.requested.push(key);
    }

    fn enqueue(&mut self, key: Key, fallback: Option<DiagramImage>) {
        self.entries.push_back(Entry {
            key,
            control: OperationControl::new(),
            dispatched: false,
            result: None,
            fallback,
        });
    }

    /// Preserve identity only across edits inside a fence, not its delimiters.
    pub fn rebase(&mut self, edit: &text::InputEdit) {
        let delta = edit.new_end_position.row as isize - edit.old_end_position.row as isize;
        self.locations.retain_mut(|location| {
            if edit.old_end_position.row < location.lines.start {
                location.lines.start = location.lines.start.saturating_add_signed(delta);
                location.lines.end = location.lines.end.saturating_add_signed(delta);
                true
            } else if edit.start_position.row > location.lines.start
                && edit.old_end_position.row < location.lines.end - 1
            {
                location.lines.end = location.lines.end.saturating_add_signed(delta);
                true
            } else {
                edit.start_position.row >= location.lines.end
            }
        });
        self.requested.clear();
    }

    pub fn next_job(&mut self) -> Option<DiagramJob> {
        self.next_job_in(0..usize::MAX)
    }

    pub fn request_count(&self) -> usize {
        self.requested.len()
    }

    pub fn next_job_in(&mut self, requests: Range<usize>) -> Option<DiagramJob> {
        let index = self
            .requested
            .iter()
            .skip(requests.start)
            .take(requests.len())
            .find_map(|key| {
                self.entries
                    .iter()
                    .position(|e| !e.dispatched && e.result.is_none() && &e.key == key)
            })?;
        let entry = &mut self.entries[index];
        entry.dispatched = true;
        Some(DiagramJob {
            key: entry.key.clone(),
            font_family: self.font_family.clone(),
            control: entry.control.clone(),
        })
    }

    pub fn finish(
        &mut self,
        job: DiagramJob,
        result: Result<DiagramImage, i18n::Message>,
        retired: &mut RetiredImages,
    ) -> bool {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.dispatched && e.control.shares_scope(&job.control))
        {
            entry.dispatched = false;
            if let Some(image) = entry.fallback.take() {
                retired.retire(image.image);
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
        for entry in self.entries.drain(..) {
            retire_entry(entry, retired);
        }
        self.requested.clear();
        self.locations.clear();
    }
}

fn retire_entry(entry: Entry, retired: &mut RetiredImages) {
    if entry.dispatched {
        entry.control.cancel();
    }
    if let Some(Ok(image)) = entry.result {
        retired.retire(image.image);
    }
    if let Some(image) = entry.fallback {
        retired.retire(image.image);
    }
}

#[cfg(test)]
mod tests {
    use super::{Diagram, DiagramView, MermaidCache, RetiredImages};
    use text::{Buffer, Rope};

    #[test]
    fn gallery_renders_in_both_editor_themes() {
        let gallery = include_str!("../../../tests/fixtures/mermaid.md");
        for block in gallery.split("```mermaid\n").skip(1) {
            let (source, _) = block.split_once("```").unwrap();
            for theme in [&theme::LIGHT, &theme::DARK] {
                let raster = ::mermaid::render(source, super::diagram_palette(theme))
                    .unwrap_or_else(|e| panic!("dark={}: {source}: {e}", theme.is_dark));
                assert!(
                    raster.pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0),
                    "{source}"
                );
            }
        }
    }

    fn diagram() -> Diagram {
        Diagram {
            lines: 0..4,
            bytes: 0..20,
            content_start: 3,
            source: "flowchart LR\nA-->B".into(),
        }
    }

    fn render(cache: &mut MermaidCache, retired: &mut RetiredImages) -> gpui::ImageId {
        let job = cache.next_job().unwrap();
        let result = job.run();
        let id = result.as_ref().unwrap().image.id;
        assert!(cache.finish(job, result, retired));
        id
    }

    #[test]
    fn font_change_cancels_old_diagram_jobs_and_updates_prefetch() {
        let mut cache = MermaidCache::default();
        let mut retired = RetiredImages::default();
        let d = diagram();
        cache.set_font_family("First", &mut retired);
        cache.request(&d, &theme::DARK, &mut retired);
        let old = cache.next_job().unwrap();
        cache.set_font_family("First", &mut retired);
        assert!(!old.control.is_cancelled());
        cache.set_font_family("Second", &mut retired);
        assert!(old.control.is_cancelled());
        cache.prefetch(&d, &theme::DARK, &mut retired);
        assert_eq!(
            cache.next_job().unwrap().font_family.as_deref(),
            Some("Second")
        );
        assert!(!cache.finish(old, Err("stale".into()), &mut retired));
    }

    #[test]
    fn cache_is_content_and_theme_keyed_and_bounded() {
        let mut cache = MermaidCache::default();
        let mut retired = RetiredImages::default();
        let mut d = diagram();
        cache.request(&d, &theme::DARK, &mut retired);
        d.lines = 10..14;
        cache.request(&d, &theme::DARK, &mut retired);
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(
            cache.entries.back().unwrap().key.palette.background,
            theme::DARK.code_block
        );
        cache.request(&d, &theme::LIGHT, &mut retired);
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(
            cache.entries.back().unwrap().key.palette.background,
            theme::LIGHT.code_block
        );
        for n in 0..30 {
            d.source = format!("flowchart LR\nA-->B{n}").into();
            cache.request(&d, &theme::DARK, &mut retired);
        }
        assert_eq!(cache.entries.len(), 8);
        assert!(cache.locations.len() <= 8);
        cache.begin_frame();
        assert!(cache.requested.is_empty());
    }

    #[test]
    fn theme_change_does_not_show_an_old_theme_fallback() {
        let mut cache = MermaidCache::default();
        let mut retired = RetiredImages::default();
        let d = diagram();
        cache.request(&d, &theme::DARK, &mut retired);
        render(&mut cache, &mut retired);
        assert!(matches!(
            cache.request(&d, &theme::LIGHT, &mut retired),
            DiagramView::Message(_)
        ));
        assert!(cache.entries.back().unwrap().fallback.is_none());
    }

    #[test]
    fn fallback_survives_body_edits_but_not_replaced_fences() {
        let mut buffer = Buffer::new(Rope::from_str(
            "intro\n```mermaid\nflowchart LR\nA-->B\n```\n",
        ));
        let mut cache = MermaidCache::default();
        let mut retired = RetiredImages::default();
        let d = Diagram::from_lines(&buffer.snapshot(), 1..5).unwrap();
        cache.request(&d, &theme::DARK, &mut retired);
        let old_id = render(&mut cache, &mut retired);
        let position = buffer.rope().line_to_char(3) + 5;
        cache.rebase(&buffer.replace(position..position, "C"));
        let d = Diagram::from_lines(&buffer.snapshot(), 1..5).unwrap();
        match cache.request(&d, &theme::DARK, &mut retired) {
            DiagramView::Updating(image) => assert_eq!(image.image.id, old_id),
            _ => panic!("last good image must remain available during body edits"),
        }
        cache.rebase(&buffer.replace(0..0, "\n"));
        assert_eq!(cache.locations[0].lines, 2..6);
        let start = buffer.rope().line_to_char(2);
        cache.rebase(&buffer.replace(start..start + 3, "~~~"));
        assert!(cache.locations.is_empty());
    }

    #[test]
    fn prefetch_yields_to_visible_diagrams_and_does_not_evict_frame_requests() {
        let mut cache = MermaidCache::default();
        let mut retired = RetiredImages::default();
        let mut d = diagram();
        cache.prefetch(&d, &theme::LIGHT, &mut retired);
        cache.begin_frame();
        d.source = "flowchart LR\nA-->Visible".into();
        cache.request(&d, &theme::LIGHT, &mut retired);
        let visible = d.source.clone();
        for n in 0..20 {
            d.source = format!("flowchart LR\nA-->Next{n}").into();
            cache.prefetch(&d, &theme::LIGHT, &mut retired);
        }
        let job = cache.next_job().unwrap();
        assert_eq!(job.key.source, visible);
        assert_eq!(cache.entries.len(), 8);
        assert_eq!(cache.locations.len(), 1);
        cache.finish(job, Err("error".into()), &mut retired);
        assert!(cache.next_job().unwrap().key.source.ends_with("Next0"));
    }

    #[test]
    fn scheduling_is_immediate_and_deduplicated() {
        let mut cache = MermaidCache::default();
        let mut retired = RetiredImages::default();
        let d = diagram();
        cache.request(&d, &theme::DARK, &mut retired);
        cache.begin_frame();
        assert!(cache.next_job().is_none());
        cache.request(&d, &theme::DARK, &mut retired);
        let job = cache.next_job().unwrap();
        assert!(cache.next_job().is_none());
        assert!(cache.finish(job, Err("broken".into()), &mut retired));
        match cache.request(&d, &theme::DARK, &mut retired) {
            DiagramView::Message(error) => assert!(error.contains("broken")),
            _ => panic!("error must be cached"),
        }
        assert!(cache.next_job().is_none());
    }

    #[test]
    fn clearing_or_eviction_rejects_late_results_for_readmitted_keys() {
        for clear in [false, true] {
            let mut cache = MermaidCache::default();
            let mut retired = RetiredImages::default();
            let d = diagram();
            cache.request(&d, &theme::DARK, &mut retired);
            let old = cache.next_job().unwrap();
            if clear {
                cache.clear(&mut retired);
            } else {
                for n in 0..8 {
                    let mut other = diagram();
                    other.source = format!("flowchart LR\nA-->B{n}").into();
                    cache.request(&other, &theme::DARK, &mut retired);
                }
            }
            cache.request(&d, &theme::DARK, &mut retired);
            let new = cache.next_job().unwrap();
            assert!(old.control.is_cancelled());
            assert!(!new.control.is_cancelled());
            assert!(!cache.finish(old.clone(), Err("stale".into()), &mut retired));
            assert!(!cache.finish(old, Err("duplicate".into()), &mut retired));
            assert!(cache.finish(new, Err("current".into()), &mut retired));
            match cache.request(&d, &theme::DARK, &mut retired) {
                DiagramView::Message(error) => assert!(error.contains("current")),
                _ => panic!("new result must win"),
            }
        }
    }
}
