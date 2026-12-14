//! Local-first image transfers. Call `Request::prepare` and `Transfer::run`
//! on a worker. The host owns prompts, clipboard access and undoable edits.
mod plan;
mod upload;

use i18n::Message;
use language::ImageReference;
use plan::{Outcome, Plan};
use settings::ImageCopyMode;
use std::path::{Path, PathBuf};
pub use upload::{CommandUploader, ImageUploader, test_image};

fn is_drawing(destination: &str) -> bool {
    drawing::file_format::is_drawing(Path::new(destination))
        || !matches!(drawing::frame_link::FrameLink::parse(destination), Ok(None))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageAction {
    Upload(usize),
    Download(usize),
    UploadAll,
    DownloadAll,
    CopyPublished,
    ExportPublished,
    Check,
    Unused,
}

impl ImageAction {
    /// Choose the action for a rendered embed. The offset identifies this use,
    /// even if the same resource occurs elsewhere in the document.
    pub fn for_image(start: usize, destination: &str, document: Option<&Path>) -> Option<Self> {
        if is_drawing(destination) {
            return None;
        }
        match media::ImageSource::resolve(destination, document).ok()? {
            media::ImageSource::Local(_) => Some(Self::Upload(start)),
            media::ImageSource::Remote(_) => Some(Self::Download(start)),
        }
    }

    pub fn available(self, settings: &settings::Settings) -> bool {
        match self {
            Self::Upload(_) | Self::UploadAll | Self::CopyPublished | Self::ExportPublished => {
                match settings.image_uploader {
                    settings::ImageUploader::Disabled => false,
                    settings::ImageUploader::Picgo => !settings.picgo_path.trim().is_empty(),
                    settings::ImageUploader::Custom => {
                        !settings.image_upload_command.trim().is_empty()
                    }
                }
            }
            Self::Download(_) | Self::DownloadAll | Self::Check | Self::Unused => true,
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Upload(_) => "hosting.upload",
            Self::Download(_) => "hosting.download",
            Self::UploadAll => "hosting.upload_all",
            Self::DownloadAll => "hosting.download_all",
            Self::CopyPublished => "hosting.copy",
            Self::ExportPublished => "hosting.export",
            Self::Check => "hosting.check",
            Self::Unused => "hosting.unused",
        }
    }

    fn download(self) -> bool {
        matches!(self, Self::Download(_) | Self::DownloadAll)
    }

    fn publish(self) -> bool {
        matches!(self, Self::CopyPublished | Self::ExportPublished)
    }
}

pub fn uploader(settings: &settings::Settings) -> Result<Box<dyn ImageUploader>, Message> {
    use settings::ImageUploader::*;
    match settings.image_uploader {
        Disabled => Err(Message::new("hosting.disabled")),
        Picgo if settings.picgo_path.trim().is_empty() => {
            Err(Message::new("hosting.command_invalid"))
        }
        Picgo => Ok(Box::new(CommandUploader::picgo(&settings.picgo_path))),
        Custom => Ok(Box::new(CommandUploader::custom(
            &settings.image_upload_command,
        )?)),
    }
}

/// Shared by local paste/drop and downloading an existing image.
pub fn image_directory(
    document: &Path,
    settings: &settings::Settings,
    inserted_at: chrono::NaiveDateTime,
) -> Result<PathBuf, Message> {
    let template = match settings.image_copy_mode {
        ImageCopyMode::Current => ".",
        ImageCopyMode::Assets => "./assets",
        ImageCopyMode::DocumentAssets => "./${filename}.assets",
        ImageCopyMode::Custom => settings.image_custom_path.trim(),
    };
    let invalid = || Message::new("paste.invalid_path");
    // Substitute the stem last: a literal `${YYYYMMDD}` in a file name isn't a template.
    let mut directory = template.replace("${YYYYMMDD}", &inserted_at.format("%Y%m%d").to_string());
    if directory.contains("${filename}") {
        let stem = document
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(invalid)?;
        if matches!(stem, "." | "..") {
            return Err(invalid());
        }
        directory = directory.replace("${filename}", stem);
    }
    if directory.is_empty() || directory.contains(char::is_control) || directory.contains("://") {
        return Err(invalid());
    }
    let path = PathBuf::from(directory);
    if path.is_relative() && !path.starts_with(".") && !path.starts_with("..") {
        return Ok(Path::new(".").join(path));
    }
    Ok(path)
}

/// Captures the settings and unsaved source as of the user gesture.
pub struct Request {
    action: ImageAction,
    snapshot: text::Snapshot,
    document: Option<PathBuf>,
    directory: PathBuf,
    provider: Result<Box<dyn ImageUploader>, Message>,
}

pub enum Prepared {
    Empty,
    Review(Vec<PathBuf>),
    Ready(Box<Transfer>),
}

/// The inventory and provider shown for confirmation must be the ones used
/// by the transfer. Never rescan the document to choose files after consent.
pub struct Transfer {
    request: Request,
    plan: Plan,
    target: Option<PathBuf>,
    confirmation: Option<Message>,
}

pub struct Report {
    pub changes: Vec<(ImageReference, String)>,
    pub clipboard: Option<String>,
    pub completed: usize,
    pub failures: Vec<Message>,
    pub publishing: bool,
}

impl Request {
    pub fn new(
        action: ImageAction,
        snapshot: text::Snapshot,
        document: Option<PathBuf>,
        settings: &settings::Settings,
    ) -> Result<Self, Message> {
        let directory = if action.download() || action == ImageAction::Unused {
            let path = document
                .as_deref()
                .ok_or_else(|| Message::new("paste.save_first"))?;
            image_directory(path, settings, chrono::Local::now().naive_local())?
        } else {
            PathBuf::new()
        };
        Ok(Self {
            action,
            snapshot,
            document,
            directory,
            provider: uploader(settings),
        })
    }

    fn verify_destination(&self, target: Option<&Path>) -> Result<(), Message> {
        if self.action == ImageAction::ExportPublished {
            let target = target.ok_or_else(|| Message::new("hosting.export_failed"))?;
            if !target.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
            }) {
                return Err(Message::new("hosting.extension"));
            }
            if file_paths::same_save_target(self.document.as_deref(), target).unwrap_or(true) {
                return Err(Message::new("hosting.original"));
            }
        }
        Ok(())
    }

    pub fn prepare(self, target: Option<PathBuf>) -> Result<Prepared, Message> {
        self.verify_destination(target.as_deref())?;
        let action = self.action;
        let plan = Plan::scan(
            &self.snapshot.rope.to_string(),
            self.document.as_deref(),
            action,
        );
        if action == ImageAction::Unused {
            let document = self
                .document
                .as_deref()
                .ok_or_else(|| Message::new("paste.save_first"))?;
            return plan.unused(document, &self.directory).map(Prepared::Review);
        }
        if plan.groups.is_empty() && plan.failures.is_empty() && !action.publish() {
            return Ok(Prepared::Empty);
        }
        let confirmation = if plan.groups.is_empty() || matches!(action, ImageAction::Download(_)) {
            None
        } else {
            let message = if action.download() || action == ImageAction::Check {
                Message::new("hosting.network")
            } else {
                let provider = self.provider.as_ref().map_err(Clone::clone)?;
                Message::new("hosting.confirm").arg("name", provider.name())
            };
            Some(
                message
                    .arg("count", plan.groups.len().to_string())
                    .arg("paths", plan.inventory()),
            )
        };
        Ok(Prepared::Ready(Box::new(Transfer {
            request: self,
            plan,
            target,
            confirmation,
        })))
    }

    fn publish(&self, outcome: &Outcome, target: Option<&Path>) -> Result<Option<String>, Message> {
        self.verify_destination(target)?;
        let text = outcome.published(&self.snapshot);
        if self.action == ImageAction::CopyPublished {
            return Ok(Some(text));
        }
        let output = text::Snapshot {
            rope: text::Rope::from_str(&text),
            revision: 0,
        };
        text::save(
            &output,
            target.ok_or_else(|| Message::new("hosting.export_failed"))?,
        )
        .map_err(|_| Message::new("hosting.export_failed"))?;
        Ok(None)
    }
}

impl Transfer {
    pub fn confirmation(&self) -> Option<&Message> {
        self.confirmation.as_ref()
    }

    pub fn references(&self) -> impl Iterator<Item = &ImageReference> {
        self.plan.groups.iter().flat_map(|(_, uses)| uses)
    }

    /// Only call after the user has accepted `confirmation`, if present.
    pub fn run(self) -> Result<Report, Message> {
        let request = self.request;
        let mut outcome = self.plan.run(
            request.action,
            request.provider.as_deref().ok(),
            request.document.as_deref(),
            &request.directory,
        );
        let publishing = request.action.publish();
        let clipboard = if publishing && outcome.failures.is_empty() {
            request.publish(&outcome, self.target.as_deref())?
        } else {
            None
        };
        if publishing {
            outcome.changes.clear();
        }
        Ok(Report {
            changes: outcome.changes,
            clipboard,
            completed: outcome.completed,
            failures: outcome.failures,
            publishing,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_publication_preserves_existing_export_and_never_returns_source_edits() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("draft.md");
        let export = dir.path().join("published.md");
        std::fs::write(&export, "previous").unwrap();
        let settings = settings::Settings::default();
        let request = |action| {
            let snapshot = text::Snapshot {
                rope: text::Rope::from_str("![missing](missing.png)"),
                revision: 42,
            };
            Request::new(action, snapshot, Some(source.clone()), &settings).unwrap()
        };
        assert!(
            request(ImageAction::ExportPublished)
                .prepare(Some(source.clone()))
                .is_err()
        );
        for (action, target) in [
            (ImageAction::CopyPublished, None),
            (ImageAction::ExportPublished, Some(export.clone())),
        ] {
            let Prepared::Ready(transfer) = request(action).prepare(target).unwrap() else {
                panic!("missing image must be reported");
            };
            let report = transfer.run().unwrap();
            assert_eq!(report.failures.len(), 1);
            assert!(report.clipboard.is_none() && report.changes.is_empty());
        }
        assert_eq!(std::fs::read_to_string(export).unwrap(), "previous");
    }
}
