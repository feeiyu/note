//! GPUI-independent Excalidraw element model and bounded file I/O.
//!
//! Model I/O covers the pinned upstream schema; native editing remains a subset.
//! Editor I/O fails closed: unsupported content is never presented as editable.
//! Content history and geometry live here; native interaction lives in drawing_ui.
pub mod bucket;
pub mod color;
mod document;
mod element;
mod error;
pub mod excalidraw;
pub mod file_format;
pub mod frame_link;
pub mod frames;
pub mod freehand;
pub mod geometry;
pub mod images;
mod json;
pub mod linear;
pub mod links;
mod lz;
mod model_validation;
pub mod persistence;
pub mod relations;
mod scene;
mod validation;

pub use document::{Document, Snapshot};
pub use element::*;
pub use error::Error;
pub use model_validation::validate_model;
pub use scene::{Scene, SceneSettings};
/// Backward-compatible name for the native editing gate, not model validation.
pub use validation::validate_editable as validate;
pub use validation::{FONT_SIZE_RANGE, Limits, STROKE_WIDTH_RANGE, validate_editable};
