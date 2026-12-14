use crate::{
    decode_image,
    images::{decode_svg, looks_like_svg},
};
use i18n::Message;
use std::{
    io::Write,
    path::{Component, Path, PathBuf},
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

fn ensure_directory(directory: &Path) -> Result<(), Message> {
    std::fs::create_dir_all(directory)
        .map_err(|error| Message::new("media.create_directory").arg("error", error.to_string()))?;
    let metadata = std::fs::symlink_metadata(directory)
        .map_err(|error| Message::new("media.inspect_directory").arg("error", error.to_string()))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(Message::new("media.assets_directory"));
    }
    Ok(())
}

fn create_image_file(
    directory: &Path,
    inserted_at: chrono::NaiveDateTime,
    extension: &str,
) -> std::io::Result<NamedTempFile> {
    let stem = inserted_at.format("pasted-image-%Y%m%d%H%M%S").to_string();
    let mut name = stem.clone();
    let mut counter = 0;
    loop {
        // Reserve the name atomically, even when two editors import in the same second.
        match tempfile::Builder::new()
            .prefix(&name)
            .rand_bytes(0)
            .suffix(extension)
            .tempfile_in(directory)
        {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                counter += 1;
                name = format!("{stem}-{counter}");
            }
            result => return result,
        }
    }
}

pub fn image_extension(bytes: &[u8]) -> Result<&'static str, Message> {
    Ok(if looks_like_svg(bytes) {
        decode_svg(bytes)?;
        ".svg"
    } else {
        match decode_image(bytes)?.1 {
            image::ImageFormat::Png => ".png",
            image::ImageFormat::Jpeg => ".jpg",
            image::ImageFormat::Gif => ".gif",
            image::ImageFormat::WebP => ".webp",
            image::ImageFormat::Bmp => ".bmp",
            image::ImageFormat::Ico => ".ico",
            _ => return Err(Message::new("media.supported_formats")),
        }
    })
}

/// Sniff actual bytes, not the clipboard MIME label or source extension.
/// `target` is absolute or relative to the document. Run off the UI thread.
pub fn prepare_attachment(
    document: &Path,
    target: &Path,
    inserted_at: chrono::NaiveDateTime,
    bytes: &[u8],
) -> Result<Attachment, Message> {
    let extension = image_extension(bytes)?;
    let directory = if target.is_absolute() {
        let directory: PathBuf = target.components().collect();
        ensure_directory(&directory)?;
        directory
    } else {
        let mut directory = document
            .parent()
            .ok_or_else(|| Message::new("media.no_parent"))?
            .to_owned();
        // A document can come from an untrusted folder. Don't let a nested
        // assets symlink silently redirect a relative import elsewhere.
        for component in target.components() {
            match component {
                Component::CurDir => continue,
                Component::ParentDir => directory.push(".."),
                Component::Normal(name) => {
                    directory.push(name);
                    ensure_directory(&directory)?;
                }
                _ => return Err(Message::new("media.assets_directory")),
            }
        }
        directory
    };
    let mut file = create_image_file(&directory, inserted_at, extension)
        .map_err(|error| Message::new("media.create_attachment").arg("error", error.to_string()))?;
    file.write_all(bytes)
        .map_err(|error| Message::new("media.write_image").arg("error", error.to_string()))?;
    file.as_file()
        .sync_all()
        .map_err(|error| Message::new("media.save_image").arg("error", error.to_string()))?;
    Ok(Attachment { file })
}
