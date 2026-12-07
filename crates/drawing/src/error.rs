use std::{fmt, io, path::PathBuf};

/// Import errors distinguish invalid data from valid features not yet supported.
#[derive(Debug)]
pub enum Error {
    Json(serde_json::Error),
    Invalid { path: String, reason: String },
    Unsupported { path: String, reason: String },
    Limit { path: String, maximum: usize },
    Io { path: PathBuf, source: io::Error },
    Conflict { path: PathBuf },
}

impl Error {
    pub(crate) fn invalid(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Invalid {
            path: path.into(),
            reason: reason.into(),
        }
    }

    pub(crate) fn unsupported(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Unsupported {
            path: path.into(),
            reason: reason.into(),
        }
    }

    pub(crate) fn limit(path: impl Into<String>, maximum: usize) -> Self {
        Self::Limit {
            path: path.into(),
            maximum,
        }
    }

    pub(crate) fn io(path: &std::path::Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(error) => write!(f, "invalid Excalidraw JSON: {error}"),
            Self::Invalid { path, reason } => write!(f, "invalid {path}: {reason}"),
            Self::Unsupported { path, reason } => write!(f, "unsupported {path}: {reason}"),
            Self::Limit { path, maximum } => write!(f, "{path} exceeds limit {maximum}"),
            Self::Io { path, source } => write!(f, "{}: {source}", i18n::display_path(path)),
            Self::Conflict { path } => write!(
                f,
                "{}: changed on disk; reload or explicitly keep local changes before saving",
                i18n::display_path(path)
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(error) => Some(error),
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}
