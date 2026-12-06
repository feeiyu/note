use crate::decode_image;
use i18n::Message;
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

/// Deletes the unaccepted import on drop. Commit only after the host verifies
/// that the document and insertion position still match the paste request.
pub struct Attachment {
    file: NamedTempFile,
}

impl Attachment {
    pub fn path(&self) -> &Path {
        self.file.path()
    }

    /// Retain the file for document references, including undo/redo.
    pub fn commit(self) -> Result<PathBuf, String> {
        self.file
            .keep()
            .map(|(_, path)| path)
            .map_err(|error| error.to_string())
    }
}

/// Sniff actual bytes, not the clipboard MIME label. Must run off the UI thread.
pub fn prepare_attachment(document: &Path, bytes: &[u8]) -> Result<Attachment, Message> {
    let (_, format) = decode_image(bytes)?;
    let extension = match format {
        image::ImageFormat::Png => ".png",
        image::ImageFormat::Jpeg => ".jpg",
        image::ImageFormat::Gif => ".gif",
        image::ImageFormat::WebP => ".webp",
        _ => return Err(Message::new("media.supported_formats")),
    };
    let directory = document
        .parent()
        .ok_or_else(|| Message::new("media.no_parent"))?
        .join("assets");
    match std::fs::create_dir(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => {
            return Err(Message::new("media.create_directory").arg("error", error.to_string()));
        }
    }
    let metadata = std::fs::symlink_metadata(&directory)
        .map_err(|error| Message::new("media.inspect_directory").arg("error", error.to_string()))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(Message::new("media.assets_directory"));
    }
    let mut file = tempfile::Builder::new()
        .prefix("image-")
        .suffix(extension)
        .tempfile_in(directory)
        .map_err(|error| Message::new("media.create_attachment").arg("error", error.to_string()))?;
    file.write_all(bytes)
        .map_err(|error| Message::new("media.write_image").arg("error", error.to_string()))?;
    file.as_file()
        .sync_all()
        .map_err(|error| Message::new("media.save_image").arg("error", error.to_string()))?;
    Ok(Attachment { file })
}
