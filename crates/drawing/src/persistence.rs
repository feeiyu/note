//! Blocking file I/O; UI hosts must dispatch this off the UI thread.
//! Successful save means same-directory replacement after syncing the file,
//! not a guarantee against power loss of the directory entry.
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};

use crate::{
    Error, Limits, Scene,
    file_format::{self, Container},
};

pub fn read(path: &Path, limits: Limits) -> Result<Scene, Error> {
    Ok(
        file_format::decode_shared(path, std::sync::Arc::new(read_bytes(path, limits)?), limits)?
            .scene,
    )
}

/// Keep the exact bytes as a disk baseline, including formatting changes.
pub fn read_bytes(path: &Path, limits: Limits) -> Result<Vec<u8>, Error> {
    regular_target(path, false)?;
    let file = File::open(path).map_err(|error| Error::io(path, error))?;
    let metadata = file.metadata().map_err(|error| Error::io(path, error))?;
    if !metadata.is_file() {
        return Err(Error::invalid(
            path.display().to_string(),
            "expected regular file",
        ));
    }
    if metadata.len() > limits.file_bytes as u64 {
        return Err(Error::limit("file bytes", limits.file_bytes));
    }
    // Bound the actual read as well: metadata may be stale if another writer grows it.
    let mut bytes = Vec::new();
    file.take((limits.file_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| Error::io(path, error))?;
    if bytes.len() > limits.file_bytes {
        return Err(Error::limit("file bytes", limits.file_bytes));
    }
    Ok(bytes)
}

/// Validate/encode before touching the destination. Create the temporary file in
/// the same directory, preserve permissions, sync, and replace it atomically.
/// Capture the current file as both a container template and a disk baseline.
/// Editors with an earlier acknowledged baseline must use `save_checked` or
/// `save_with_container` instead.
/// Leaf symlinks are rejected rather than replaced.
pub fn save(scene: &Scene, path: &Path, limits: Limits) -> Result<(), Error> {
    let baseline = disk_bytes(path, limits)?;
    save_checked(scene, path, limits, baseline.as_deref()).map(|_| ())
}

/// Optimistic conflict detection, checked before writing and before replacement.
/// This is not an OS-wide compare-and-swap against uncooperative external writers.
pub fn save_checked(
    scene: &Scene,
    path: &Path,
    limits: Limits,
    baseline: Option<&[u8]>,
) -> Result<Vec<u8>, Error> {
    let container = baseline
        .map(|bytes| match file_format::decode(path, bytes, limits) {
            Ok(loaded) => Ok(loaded.container),
            // This API permits replacing explicitly acknowledged non-JSON
            // contents. There is no recoverable scene baseline in that case.
            // Valid JSON with unsupported data must not silently lose records.
            Err(Error::Json(_)) if !file_format::is_markdown(path) => Ok(Container::Json),
            Err(error) => Err(error),
        })
        .transpose()?
        .unwrap_or_default();
    save_with_container(scene, &container, path, limits, baseline)
}

/// Save As uses the source container, independently of the destination baseline.
pub fn save_with_container(
    scene: &Scene,
    container: &Container,
    path: &Path,
    limits: Limits,
    baseline: Option<&[u8]>,
) -> Result<Vec<u8>, Error> {
    let bytes = file_format::encode(path, scene, container, limits)?;
    write_bytes(bytes, path, limits, baseline)
}

pub fn disk_bytes(path: &Path, limits: Limits) -> Result<Option<Vec<u8>>, Error> {
    match read_bytes(path, limits) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn check_baseline(path: &Path, limits: Limits, expected: Option<&[u8]>) -> Result<(), Error> {
    if disk_bytes(path, limits)?.as_deref() != expected {
        return Err(Error::Conflict {
            path: path.to_owned(),
        });
    }
    Ok(())
}

fn write_bytes(
    bytes: Vec<u8>,
    path: &Path,
    limits: Limits,
    expected: Option<&[u8]>,
) -> Result<Vec<u8>, Error> {
    check_baseline(path, limits, expected)?;
    let metadata = regular_target(path, true)?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary =
        tempfile::NamedTempFile::new_in(parent).map_err(|error| Error::io(path, error))?;
    if let Some(metadata) = metadata {
        temporary
            .as_file()
            .set_permissions(metadata.permissions())
            .map_err(|error| Error::io(path, error))?;
    }
    temporary
        .write_all(&bytes)
        .map_err(|error| Error::io(path, error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| Error::io(path, error))?;
    regular_target(path, true)?;
    check_baseline(path, limits, expected)?;
    if expected.is_none() {
        // A new file must not overwrite a path created after the baseline check.
        temporary.persist_noclobber(path).map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                Error::Conflict {
                    path: path.to_owned(),
                }
            } else {
                Error::io(path, error.error)
            }
        })?;
    } else {
        temporary
            .persist(path)
            .map_err(|error| Error::io(path, error.error))?;
    }
    Ok(bytes)
}

fn regular_target(path: &Path, allow_missing: bool) -> Result<Option<fs::Metadata>, Error> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(Some(metadata)),
        Ok(_) => Err(Error::invalid(
            path.display().to_string(),
            "expected regular file, not directory/symlink/device",
        )),
        Err(error) if allow_missing && error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::io(path, error)),
    }
}
