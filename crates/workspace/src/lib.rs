//! Window-level composition of document tabs and native window controls.
mod app_menu;
mod command_palette;
mod commands;
#[cfg(test)]
mod comments_tests;
mod compare;
mod divider;
mod docks;
mod document_history;
mod document_view;
mod export_pdf;
mod file_finder;
mod file_icons;
mod fs_watch;
mod image_view;
pub mod local_history;
mod macos;
mod markdown_link;
mod navigation;
mod panes;
mod project_actions;
mod project_panel;
mod project_search;
mod project_search_panel;
mod prompt;
mod review;
pub mod review_protocol;
mod session;
mod tab_menu;
mod timeline;
mod title_bar;
mod update_indicator;
mod workspace;
use ui::{platform_window, window_frame, window_icon};

pub use commands::{BuildInfo, CheckForUpdates, InstallReviewSkill};
pub use macos::init_macos;
pub use prompt::install_prompt_renderer;
pub use review::ReviewOwner;
pub use session::{Session, data_directory};
pub use update_indicator::UpdateIndicator;
pub use workspace::Workspace;

use document_view::{DocumentKind, DocumentView};
use editor::{Editor, EditorEvent};
use gpui::*;
use std::path::PathBuf;
