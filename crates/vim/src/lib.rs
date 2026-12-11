//! Per-document Vim state, key interpretation and source-buffer motions.
//!
//! Positions and ranges are Unicode scalar (Rope char) offsets, not bytes or
//! UTF-16. The host owns editing, clipboard, IME and rendered-position mapping.
//! This crate has no dependency on GPUI or the editor.
mod block;
mod motion;
mod navigation;
mod operation;
mod state;
mod visual;

pub use block::{BlockPoint, VisualBlock};
pub use motion::{Motion, line_bounds, normal_position};
pub use operation::{EditAction, Object, Target, operation_range};
pub use state::{Command, InsertPosition, Key, Mode, Occurrences, SearchKind, Vim};
pub use visual::{IndentOperation, Operator, VisualOperation};
