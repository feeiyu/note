//! Blocking I/O for one co-located, versioned sidecar. Never write Markdown.
use super::{Review, invalid};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const LIMIT: usize = 4 * 1024 * 1024;
const SUFFIX: &str = ".comments.json";
pub type Baseline = Option<[u8; 32]>;

pub fn has_markdown_extension(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ["md", "markdown", "mdx"]
            .iter()
            .any(|markdown| ext.eq_ignore_ascii_case(markdown))
    })
}

pub fn path_for(document: &Path) -> PathBuf {
    let mut path = document.as_os_str().to_owned();
    path.push(SUFFIX);
    path.into()
}

/// Remove the reserved suffix; the caller applies its document-kind routing
/// (for instance, Note routes a whiteboard ending in `.excalidraw.md` separately).
pub fn document_for(path: &Path) -> Option<PathBuf> {
    path.file_name()?
        .as_encoded_bytes()
        .strip_suffix(SUFFIX.as_bytes())?;
    Some(path.with_extension("").with_extension(""))
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => Ok(Some(m)),
        Ok(_) => Err(invalid(
            "comment file must be a regular file, not a directory or link",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn bytes(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let Some(m) = metadata(path)? else {
        return Ok(None);
    };
    if m.len() > LIMIT as u64 {
        return Err(invalid("comment file exceeds 4 MiB"));
    }
    let mut result = Vec::new();
    fs::File::open(path)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut result)?;
    if result.len() > LIMIT {
        return Err(invalid("comment file exceeds 4 MiB"));
    }
    Ok(Some(result))
}

pub fn read(path: &Path) -> io::Result<(Review, Baseline)> {
    let Some(bytes) = bytes(path)? else {
        return Ok((Review::default(), None));
    };
    Ok((decode(&bytes)?, Some(Sha256::digest(bytes).into())))
}

pub fn decode(bytes: &[u8]) -> io::Result<Review> {
    if bytes.len() > LIMIT {
        return Err(invalid("comment file exceeds 4 MiB"));
    }
    let review: Review = serde_json::from_slice(bytes)?;
    review.validate()?;
    Ok(review)
}

pub fn encode(review: &Review) -> io::Result<String> {
    review.validate()?;
    let mut data = serde_json::to_string_pretty(review)?;
    data.push('\n');
    if data.len() > LIMIT {
        return Err(invalid("comment file exceeds 4 MiB"));
    }
    Ok(data)
}

pub(crate) fn check_baseline(path: &Path, expected: Baseline) -> io::Result<()> {
    if bytes(path)?.map(|b| Sha256::digest(b).into()) != expected {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "comments changed on disk; reload before retrying",
        ));
    }
    Ok(())
}

pub fn write(path: &Path, review: &Review, expected: Baseline) -> io::Result<Baseline> {
    let data = encode(review)?;
    let mut temp = tempfile::NamedTempFile::new_in(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?;
    if let Some(m) = metadata(path)? {
        temp.as_file().set_permissions(m.permissions())?;
    }
    temp.write_all(data.as_bytes())?;
    temp.as_file().sync_all()?;
    check_baseline(path, expected)?;
    if expected.is_some() {
        temp.persist(path)
    } else {
        temp.persist_noclobber(path)
    }
    .map_err(|e| e.error)?;
    Ok(Some(Sha256::digest(data).into()))
}
