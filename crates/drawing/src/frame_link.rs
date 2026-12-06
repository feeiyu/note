//! Persistent Markdown destinations use the official frame ID, not its title.
use crate::{Error, file_format};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use std::path::{Path, PathBuf};

const FRAGMENT: &str = "#frame=";
const PATH_ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'.')
    .remove(b'-')
    .remove(b'_')
    .remove(b'~');
const ID_ESCAPE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'~');

/// The clipboard's plain text remains Excalidraw's editable element JSON.
/// This metadata supplies the original file and frame to Note when pasting.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClipboardFrame {
    NoteFrame { source: Option<FrameLink> },
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameLink {
    /// Decoded, UTF-8 local path. Resolution is relative to the consuming note.
    pub path: String,
    pub id: String,
}

impl FrameLink {
    pub fn for_file(path: &Path, id: String) -> Option<Self> {
        let link = Self {
            path: std::path::absolute(path).ok()?.to_str()?.to_owned(),
            id,
        };
        link.is_file_source().then_some(link)
    }

    pub fn is_file_source(&self) -> bool {
        Path::new(&self.path).is_absolute() && self.is_valid()
    }

    fn is_valid(&self) -> bool {
        file_format::is_drawing(Path::new(&self.path))
            && !self.path.contains('\0')
            && !self.id.trim().is_empty()
            && self.id.len() <= 128
            && !self.id.chars().any(char::is_control)
    }

    pub fn parse(destination: &str) -> Result<Option<Self>, Error> {
        let Some((file, id)) = destination.rsplit_once(FRAGMENT) else {
            return Ok(None);
        };
        if file_format::is_drawing(Path::new(destination))
            || !file_format::is_drawing(Path::new(file))
        {
            return Ok(None);
        }
        let invalid = || Error::invalid("frame reference", "invalid path or frame ID");
        let decode = |text: &str| {
            percent_decode_str(text)
                .decode_utf8()
                .ok()
                .map(std::borrow::Cow::into_owned)
        };
        let link = Self {
            path: decode(file).ok_or_else(invalid)?,
            id: decode(id).ok_or_else(invalid)?,
        };
        link.is_valid().then_some(Some(link)).ok_or_else(invalid)
    }

    pub fn destination(&self, document: Option<&Path>) -> String {
        let file = PathBuf::from(&self.path);
        let relative = document
            .and_then(Path::parent)
            .and_then(|parent| file.strip_prefix(parent).ok())
            .filter(|path| !path.as_os_str().is_empty());
        let path = relative.and_then(Path::to_str).unwrap_or(&self.path);
        #[cfg(windows)]
        let normalized;
        #[cfg(windows)]
        let path = if relative.is_some() || file.is_relative() {
            normalized = path.replace('\\', "/");
            normalized.as_str()
        } else {
            path
        };
        let prefix = if relative.is_some() { "./" } else { "" };
        format!(
            "{prefix}{}{FRAGMENT}{}",
            utf8_percent_encode(path, PATH_ESCAPE),
            utf8_percent_encode(&self.id, ID_ESCAPE)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_and_frame_id_round_trip_independent_of_the_title() {
        let root = Path::new(if cfg!(windows) { r"C:\notes" } else { "/notes" });
        let path = root.join("图 [1] #% .excalidraw.md");
        let link = FrameLink::for_file(&path, "stable frame#id".into()).unwrap();
        let absolute = link.destination(None);
        assert!(!absolute.contains(['[', ']', ' ', '|']));
        assert_eq!(FrameLink::parse(&absolute).unwrap(), Some(link));
        let reference = FrameLink::parse(&absolute).unwrap().unwrap();
        let relative = reference.destination(Some(&root.join("note.md")));
        assert!(relative.starts_with("./"));
        let decoded = FrameLink::parse(&relative).unwrap().unwrap();
        assert_eq!(root.join(decoded.path), path);
        assert_eq!(decoded.id, "stable frame#id");
        assert!(FrameLink::parse("diagram.excalidraw#frame=").is_err());
        assert_eq!(FrameLink::parse("diagram.excalidraw").unwrap(), None);
    }
}
