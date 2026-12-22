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
