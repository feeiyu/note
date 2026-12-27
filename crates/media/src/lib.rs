//! Bounded media resources and presentation, independent of document mutations.
//! Hosts schedule jobs off the UI thread, accept their results on the UI thread,
//! and retain one shared image retirement queue for caches and displayed views.
mod attachment;
mod formula;
mod images;
mod inspector;
mod mermaid;
mod preview_controls;
mod retired;
mod scheduler;

pub use attachment::{Attachment, image_extension, prepare_attachment};
pub use formula::{FormulaCache, FormulaImage, FormulaJob, FormulaView, formula_svg};
pub use images::{
    ImageCache, ImageJob, ImageSource, LoadedImage, MAX_IMAGE_FILE_BYTES, decode_image,
    download_image, is_image_path, load_image, load_image_pixels, load_image_pixels_with_font,
    load_image_with_font, read_image_file, resolve_image,
};
pub use inspector::{DetailJob, Inspector, InspectorEvent, InspectorPlacement};
pub use mermaid::{DiagramImage, DiagramJob, DiagramView, MermaidCache, print_diagram_svg};
pub use preview_controls::{PreviewButton, PreviewControls, PreviewOpen};
pub use retired::RetiredImages;
pub use scheduler::{PreviewJob, PreviewQueue, PreviewScheduler, PreviewSlot};

/// Use the existing SVG font index, not a second scan of installed fonts.
/// Return the center above the baseline in ems, so one measurement works at
/// every size. Missing families and faces without Han glyphs keep native metrics.
pub fn ideograph_center(family: &str) -> Option<f32> {
    use resvg::usvg::fontdb::{Family, Query};
    use std::{cell::RefCell, collections::HashMap};

    thread_local! {
        static CENTERS: RefCell<HashMap<String, Option<f32>>> = RefCell::default();
    }
    CENTERS.with_borrow_mut(|cache| {
        if let Some(center) = cache.get(family) {
            return *center;
        }
        let fonts = &::mermaid::svg_options(None).fontdb;
        let id = fonts.query(&Query {
            families: &[Family::Name(family)],
            ..Default::default()
        });
        let center = id.and_then(|id| {
            fonts.with_face_data(id, |data, index| {
                let font = ttf_parser::Face::parse(data, index).ok()?;
                let bounds = font.glyph_bounding_box(font.glyph_index('中')?)?;
                let center = (f32::from(bounds.y_max) + f32::from(bounds.y_min))
                    / (2. * f32::from(font.units_per_em()));
                (0.0..=0.5).contains(&center).then_some(center)
            })?
        });
        cache.insert(family.to_owned(), center);
        center
    })
}
